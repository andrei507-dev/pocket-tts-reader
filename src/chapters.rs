//! Книга → папка «… — для озвучки» с главами: поиск заголовков, запись файлов и подготовка в фоне.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};

use crate::prep::util::{no_yo, rx, sub};
use crate::prep::{Prep, marks};
use crate::links::Links;
use crate::{book, plan, text};

const SUFFIX: &str = " — для озвучки";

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

fn safe_name(name: &str, limit: usize) -> String {
    let name = sub(&FORBIDDEN, name, |_| " ".into()).split_whitespace().collect::<Vec<_>>().join(" ");
    let edge = [' ', '.'];
    let name: String = name.trim_matches(edge).chars().take(limit).collect();
    let name = name.trim_end_matches(edge);
    if name.is_empty() { "Глава".into() } else { name.into() }
}

/// «Книга.fb2.zip» → «Книга».
fn title(path: &Path) -> String {
    let mut name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for end in [".zip", ".fb2", ".txt"] {
        if name.to_lowercase().ends_with(end) {
            name.truncate(name.len() - end.len());
        }
    }
    name
}

/// Новая папка рядом с книгой; прежние не трогает: «…», «…_2», «…_3».
fn new_folder(book: &Path) -> Result<PathBuf> {
    let name = safe_name(title(book).trim_end_matches(SUFFIX), 70) + SUFFIX;
    let parent = book.parent().context("у книги нет папки")?;
    for i in 1.. {
        let folder = parent.join(if i == 1 { name.clone() } else { format!("{name}_{i}") });
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("Не создаётся папка {}", folder.display())),
        }
    }
    unreachable!()
}

/// Готовая книга на диске.
#[derive(Clone, Debug)]
pub struct Done {
    pub folder: PathBuf,
    pub first: PathBuf,
    pub count: usize,
}

/// Где в исходном тексте начинаются эти главы. None — у главы нет своего куска исходного текста.
fn originals<'a>(source: &'a str, ready: &str, starts: &[usize]) -> Option<Vec<&'a str>> {
    let plain = |t: &str| t.lines().map(text::plain).collect::<Vec<_>>();
    let links = Links::new(&plain(ready), &plain(source))?;
    // Сколько букв стоит до каждой строки исходного текста и где она начинается.
    let (mut lines, mut letters, mut at) = (Vec::new(), 0, 0);
    for line in source.split_inclusive('\n') {
        lines.push((letters, at));
        letters += text::letters(&text::plain(line));
        at += line.len();
    }
    let mut cuts = vec![0];
    for &start in &starts[1..] {
        let spoken = text::letters(&ready[..start]);
        let (letter, _) = links.shown(spoken, spoken + 1)?;
        cuts.push(lines[lines.partition_point(|l| l.0 <= letter) - 1].1);
    }
    cuts.push(source.len());
    cuts.windows(2).map(|c| source.get(c[0]..c[1]).filter(|t| !t.trim().is_empty())).collect()
}

/// `source` — исходный текст книги: он ляжет рядом с главами, чтобы показывать его на экране.
pub fn save(book: &Path, source: &str, ready: &str, titles: &[(String, String)]) -> Result<Done> {
    if ready.trim().is_empty() {
        bail!("В книге нет русского текста.");
    }
    let mut parts = find(ready, titles);
    if parts.len() == 1 {
        parts[0].1 = title(book);
    }
    let folder = new_folder(book)?;
    let shown = originals(source, ready, &parts.iter().map(|p| p.0).collect::<Vec<_>>());
    if shown.is_some() {
        std::fs::create_dir(folder.join(book::ORIGINALS)).context("Не создаётся папка с исходным текстом")?;
    }
    let ends = parts.iter().skip(1).map(|p| p.0).chain([ready.len()]).collect::<Vec<_>>();
    let mut files = Vec::new();
    for (i, ((start, name), end)) in parts.iter().zip(ends).enumerate() {
        let file = folder.join(format!("{:03} - {}.txt", i + 1, safe_name(name, 60)));
        let original = shown.as_ref().map_or(Ok(()), |s| std::fs::write(folder.join(book::ORIGINALS).join(file.file_name().unwrap()), s[i]));
        original.and_then(|()| std::fs::write(&file, &ready[*start..end]))
            .with_context(|| format!("Сохранены не все главы. Неполная папка: {}", folder.display()))?;
        files.push(file);
    }
    Ok(Done { first: files[0].clone(), count: files.len(), folder })
}

/// Подготовка книги в фоне.
pub struct Job {
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    share: Mutex<f32>,
    /// None внутри — остановлено человеком.
    result: Mutex<Option<Result<Option<Done>>>>,
}

impl Job {
    /// `root` — папка программы со словарями, `source` — текст книги `book`.
    pub fn start(root: PathBuf, book: PathBuf, source: String, titles: Vec<String>) -> Self {
        let state = Arc::new(State::default());
        let mine = state.clone();
        std::thread::spawn(move || {
            let work = || -> Result<Option<Done>> {
                let prep = Prep::open(&root)?;
                let ready = prep.run(&source, &|done, total| {
                    *mine.share.lock().unwrap() = done as f32 / total as f32;
                    !mine.stop.load(Ordering::Relaxed)
                });
                match ready.filter(|_| !mine.stop.load(Ordering::Relaxed)) {
                    Some(ready) => save(&book, &source, &ready, &prep.titles(&titles)).map(Some),
                    None => Ok(None),
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Подготовка прервана ошибкой программы, подробности в reader_error.log")));
            *mine.result.lock().unwrap() = Some(result);
        });
        Self { state }
    }

    pub fn share(&self) -> f32 {
        *self.state.share.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        self.state.stop.store(true, Ordering::Relaxed);
    }

    pub fn take(&self) -> Option<Result<Option<Done>>> {
        self.state.result.lock().unwrap_or_else(|e| e.into_inner()).take()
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
