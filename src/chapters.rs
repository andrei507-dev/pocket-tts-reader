//! Главы книги: поиск заголовков и подготовка всей книги в фоне. Готовое хранится в папке cache программы.
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::book::Book;
use crate::prep::util::{no_yo, rx, sub};
use crate::prep::{Prep, marks};
use crate::{plan, text};

/// Столько подготовленных книг и столько же копий сетевых хранится, старые удаляются.
const KEEP: usize = 40;

/// Одинаково ли читаются две строки: без ударений, знаков, регистра и «ё».
fn key(line: &str) -> String {
    no_yo(&text::plain(line).to_lowercase()).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Начала глав подготовленного текста и их названия. `titles` — заголовки из FB2 по порядку:
/// подготовленная строка и как она написана в книге.
pub fn find(source: &str, titles: &[(String, String)]) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut numbered = marks::numbered_chapters(source).into_iter().peekable();
    let titles: Vec<(String, &str)> = titles.iter().map(|t| (key(&t.0), t.1.as_str())).collect();
    let mut titles = &titles[..];
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let clean = text::plain(line).trim().to_owned();
        let number = numbered.next_if(|n| n.0 < at + line.len()).map(|n| format!("Глава {}", n.2));
        // Ненайденный заголовок пропускаем: следующий ищется дальше по тексту.
        let marked = if clean.is_empty() { None } else { titles.iter().take(3).position(|t| t.0 == key(line)) };
        let marked = marked.map(|n| {
            let name = titles[n].1.to_owned();
            titles = &titles[n + 1..];
            name
        });
        if plan::heading(line) {
            found.push((at, clean));
        } else if let Some(title) = number {
            found.push((at, title));
        } else if let Some(title) = marked {
            found.push((at, title));
        }
        at += line.len();
    }
    match found.first_mut() {
        Some(first) if source[..first.0].trim().is_empty() => first.0 = 0,
        _ => found.insert(0, (0, "Начало книги".into())),
    }
    found
}

rx!(FORBIDDEN, r#"[<>:"/\\|?*\x00-\x1f]"#);

pub fn safe_name(name: &str, limit: usize) -> String {
    let name = sub(&FORBIDDEN, name, |_| " ".into()).split_whitespace().collect::<Vec<_>>().join(" ");
    let edge = [' ', '.'];
    let name: String = name.trim_matches(edge).chars().take(limit).collect();
    let name = name.trim_end_matches(edge);
    if name.is_empty() { "Глава".into() } else { name.into() }
}

/// «Книга.fb2.zip» → «Книга».
pub fn title(path: &Path) -> String {
    let mut name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for end in [".zip", ".fb2", ".txt"] {
        if name.to_lowercase().ends_with(end) {
            name.truncate(name.len() - end.len());
        }
    }
    name
}

/// Подготовленная книга.
#[derive(Serialize, Deserialize)]
pub struct Ready {
    pub text: String,
    /// Где в тексте начинаются главы и как они называются.
    pub chapters: Vec<(usize, String)>,
}

impl Ready {
    /// None — остановлено.
    pub fn make(prep: &Prep, book: &Path, source: &str, titles: &[String], progress: &(dyn Fn(usize, usize) -> bool + Sync)) -> Option<Self> {
        let text = prep.run(source, progress)?;
        let mut chapters = find(&text, &prep.titles(titles));
        if chapters.len() == 1 {
            chapters[0].1 = title(book);
        }
        Some(Self { text, chapters })
    }
}

/// Место готовой книги в cache. Другой текст, словарь или версия программы — другое имя.
fn place(root: &Path, source: &str, titles: &[String]) -> PathBuf {
    let mut hash = DefaultHasher::new();
    (source, titles).hash(&mut hash);
    for name in ["custom_phrases.txt", "custom_stress.txt", "custom_translit.txt"] {
        std::fs::read(root.join(name)).unwrap_or_default().hash(&mut hash);
    }
    let program = std::env::current_exe().and_then(std::fs::metadata).ok();
    program.map(|m| (m.len(), m.modified().ok())).hash(&mut hash);
    root.join("cache").join(format!("{:016x}.json", hash.finish()))
}

/// Не сохранилось — не беда: в следующий раз книга подготовится заново.
fn keep(path: &Path, ready: &Ready) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let draft = path.with_extension("tmp");
    std::fs::write(&draft, serde_json::to_vec(ready)?)?;
    std::fs::rename(&draft, path)?;
    trim(folder)?;
    Ok(())
}

/// Оставляет в папке свежие файлы, самые старые удаляет.
pub fn trim(folder: &Path) -> std::io::Result<()> {
    let mut files: Vec<_> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|e| !["lock", "tmp"].iter().any(|x| e.path().extension().is_some_and(|own| own == *x)))
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(KEEP);
    files[..extra].iter().for_each(|f| drop(std::fs::remove_file(&f.1)));
    Ok(())
}

/// Подготовка книги в фоне.
pub struct Job {
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    share: Mutex<f32>,
    result: Mutex<Option<Result<Book>>>,
}

impl Job {
    /// `root` — папка программы со словарями, `source` — текст книги `book`.
    pub fn start(root: PathBuf, book: PathBuf, source: String, titles: Vec<String>) -> Self {
        let state = Arc::new(State::default());
        let mine = state.clone();
        std::thread::spawn(move || {
            let work = || -> Result<Option<Book>> {
                let path = place(&root, &source, &titles);
                let known = std::fs::read(&path).ok().and_then(|d| serde_json::from_slice::<Ready>(&d).ok());
                let ready = match known {
                    Some(ready) => ready,
                    None => {
                        let progress = |done, total| {
                            *mine.share.lock().unwrap() = done as f32 / total as f32;
                            !mine.stop.load(Ordering::Relaxed)
                        };
                        let Some(ready) = Ready::make(&Prep::open(&root)?, &book, &source, &titles, &progress) else { return Ok(None) };
                        if ready.text.trim().is_empty() {
                            bail!("В книге нет русского текста.");
                        }
                        let _ = keep(&path, &ready);
                        ready
                    }
                };
                Book::whole(&book, &source, &ready, titles).map(Some)
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Подготовка прервана ошибкой программы, подробности в reader_error.log")));
            *mine.result.lock().unwrap() = result.transpose();
        });
        Self { state }
    }

    pub fn share(&self) -> f32 {
        *self.state.share.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn take(&self) -> Option<Result<Book>> {
        self.state.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Открыли другую книгу: эта больше не нужна.
impl Drop for Job {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapters_and_notes_get_their_own_parts() {
        let text = "От +автора\n\nГлав+а п+ервая\n\nТекст.\n\nПерел+ёт\n\nТекст.\n\nПримеч+ания\n\n1. Сн+оска.";
        let titles = ["Глава первая", "Нет такой", "Перелет", "Примечания"].map(|t| (t.to_owned(), t.to_uppercase()));
        let names: Vec<String> = find(text, &titles).into_iter().map(|f| f.1).collect();
        assert_eq!(names, ["Начало книги", "Глава первая", "ПЕРЕЛЕТ", "ПРИМЕЧАНИЯ"]);
    }

    #[test]
    fn names_fit_windows() {
        assert_eq!(safe_name("Глава 1: «Кто? Где?»...", 60), "Глава 1 «Кто Где »");
        assert_eq!(title(Path::new("a/Ночь.fb2.zip")), "Ночь");
    }
}
