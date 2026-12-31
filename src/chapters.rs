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
/// Всё, что стоит до первого заголовка.
const START: &str = "Начало книги";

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
        // Ненайденный заголовок пропускаем: следующий ищется дальше по тексту. Номера не в счёт:
        // в готовом тексте вместо «5» стоит «Глава пятая».
        let mut words = 0;
        let near = titles.iter().take_while(|t| {
            words += usize::from(t.1.contains(char::is_alphabetic));
            words <= 3
        });
        let own = key(line);
        let marked = if clean.is_empty() { None } else { near.take(300).position(|t| t.0 == own) };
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
    let mut found = without_lists(source, found);
    match found.first_mut() {
        Some(first) if source[..first.0].trim().is_empty() => first.0 = 0,
        _ => found.insert(0, (0, START.into())),
    }
    found
}

/// Знаков в главе без её заголовка.
fn body(source: &str, found: &[(usize, String)], i: usize) -> usize {
    let end = found.get(i + 1).map_or(source.len(), |f| f.0);
    let part = source[found[i].0..end].trim();
    part.split_once('\n').map_or(0, |(_, rest)| rest.trim().chars().count())
}

/// Сноски и строки оглавления — не главы, а «Часть первая» перед «Главой 1» — начало той же главы.
fn without_lists(source: &str, found: Vec<(usize, String)>) -> Vec<(usize, String)> {
    let sizes: Vec<usize> = (0..found.len()).map(|i| body(source, &found, i)).collect();
    let run = |from: usize, fits: &dyn Fn(usize) -> bool| (from..found.len()).take_while(|&i| fits(i)).count();
    let number = |i: usize| !found[i].1.contains(char::is_alphabetic);
    let keys: Vec<String> = found.iter().map(|f| key(&f.1)).collect();
    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut i = 0;
    while i < found.len() {
        // Новый счёт с единицы — уже другой список.
        let notes = run(i, &|j| number(j) && (j == i || keys[j] != "1"));
        if notes >= 4 {
            let mut inside = sizes[i..i + notes].to_vec();
            inside.sort_unstable();
            if inside[notes / 2] < 400 {
                if i + notes == found.len() && i > 0 && sizes[i - 1] > 0 {
                    kept.push((found[i].0, "Примечания".into()));
                }
                i += notes;
                continue;
            }
            kept.extend_from_slice(&found[i..i + notes]);
            i += notes;
            continue;
        }
        let small = run(i, &|i| sizes[i] < 150);
        let again = |j: usize| keys.iter().enumerate().any(|(k, own)| !(i..i + small).contains(&k) && *own == keys[j]);
        if small >= 4 && (i..i + small).filter(|&j| again(j)).count() * 2 >= small {
            kept.push((found[i].0, "Содержание".into()));
            // «Часть первая» сразу после оглавления — уже начало книги.
            i += (1..=small).rev().find(|n| again(i + n - 1)).unwrap_or(small);
            // Последняя строка оглавления — вместе с тем, что стоит перед первой главой.
            if i < found.len() && sizes[i] < 400 && keys[i + 1..].contains(&keys[i]) {
                i += 1;
            }
            continue;
        }
        let empty = run(i, &|i| sizes[i] == 0);
        if (1..4).contains(&empty) && i + empty < found.len() {
            let mut names: Vec<&str> = found[i..=i + empty].iter().map(|f| f.1.trim_end_matches(['.', ' '])).collect();
            names.dedup_by_key(|n| key(n));
            kept.push((found[i].0, names.join(". ")));
            i += empty + 1;
            continue;
        }
        kept.push(found[i].clone());
        i += 1;
    }
    kept
}

/// Короткая или служебная часть: в списках она бледнее. Решает человек, сама программа ничего не пропускает.
pub fn minor(name: &str, letters: usize) -> bool {
    let sound = crate::record::sound(letters).as_secs();
    let service = ["содержание", "оглавление", "примечания", "сноски", "аннотация", "библиография", "список литературы"];
    // Длинное «Начало книги» — это сама книга, в которой не нашлось заголовков.
    sound < 60 || service.contains(&no_yo(&name.trim_matches([' ', '.']).to_lowercase()).as_str()) || (name == START && sound < 120)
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

/// Готовая книга: из cache или подготовленная заново. None — остановлено.
/// `save` — положить в cache; очередь записи этого не делает, чтобы не вытеснить книги, которые читают.
pub fn prepare(root: &Path, book: &Path, source: &str, titles: &[String], save: bool, progress: &(dyn Fn(usize, usize) -> bool + Sync)) -> Result<Option<Ready>> {
    let path = place(root, source, titles);
    if let Some(ready) = std::fs::read(&path).ok().and_then(|d| serde_json::from_slice::<Ready>(&d).ok()) {
        return Ok(Some(ready));
    }
    // Словари живут только здесь: они занимают сотни мегабайт и растут от книги к книге, а открываются за треть секунды.
    let Some(ready) = Ready::make(&Prep::open(root)?, book, source, titles, progress) else { return Ok(None) };
    if ready.text.trim().is_empty() {
        bail!("В книге нет русского текста.");
    }
    if save {
        let _ = keep(&path, &ready);
    }
    Ok(Some(ready))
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
                let progress = |done, total| {
                    *mine.share.lock().unwrap() = done as f32 / total as f32;
                    !mine.stop.load(Ordering::Relaxed)
                };
                let Some(ready) = prepare(&root, &book, &source, &titles, true, &progress)? else { return Ok(None) };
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
    fn contents_notes_and_parts_are_not_chapters() {
        let body = "Текст главы. ".repeat(40);
        let list = "Глава первая\n\nГлава вторая\n\nГлава третья\n\nГлава четвёртая\n\n";
        let text = format!("{list}Часть первая\n\n{}", list.replace("\n\n", &format!("\n\n{body}\n\n")));
        let names = |text: &str, titles: &[&str]| -> Vec<String> {
            let titles: Vec<(String, String)> = titles.iter().map(|t| (t.to_string(), t.to_string())).collect();
            find(text, &titles).into_iter().map(|f| f.1).collect()
        };
        assert_eq!(names(&text, &[]), ["Содержание", "Часть первая. Глава первая", "Глава вторая", "Глава третья", "Глава четвёртая"]);
        let text = format!("Глава первая\n\n{body}\n\n1\n\nРаз.\n\n2\n\nДва.\n\n3\n\nТри.\n\n4\n\nЧетыре.");
        assert_eq!(names(&text, &["1", "2", "3", "4"]), ["Глава первая", "Примечания"]);
        let text = format!("Книга.\n\n1\n2\n3\n4\n\n1\n\n{body}\n\n2\n\n{body}\n\n3\n\n{body}\n\n4\n\n{body}");
        assert_eq!(names(&text, &["1", "2", "3", "4", "1", "2", "3", "4"]), ["Начало книги", "Глава 1", "Глава 2", "Глава 3", "Глава 4"]);
    }

    #[test]
    fn short_and_service_parts_are_minor() {
        assert!(minor("Начало книги", 900) && minor("ПРИМЕЧАНИЯ", 50_000) && minor("Эпиграф", 200));
        assert!(!minor("Начало книги", 50_000) && !minor("Послесловие", 9_000) && !minor("Глава первая", 9_000));
    }

    #[test]
    fn names_fit_windows() {
        assert_eq!(safe_name("Глава 1: «Кто? Где?»...", 60), "Глава 1 «Кто Где »");
        assert_eq!(title(Path::new("a/Ночь.fb2.zip")), "Ночь");
    }
}
