//! Запись глав в MP3: что писать, ход записи и итог.
use crate::{
    book::Book,
    engine::{Engine, Voice},
    mp3::Mp3,
    reader::render,
    speech_rules::SpeechRules,
    text,
};
use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Progress {
    pub active: bool,
    pub chapter: String,
    /// Номер главы и сколько глав всего.
    pub number: (usize, usize),
    pub(crate) letters: usize,
    pub(crate) total: usize,
    pub(crate) started: Option<Instant>,
    /// Итог: появляется один раз, когда запись закончилась.
    pub report: Option<Report>,
}

#[derive(Clone, Default)]
pub struct Report {
    pub written: usize,
    pub stopped: bool,
    pub problems: Vec<String>,
}

impl Progress {
    pub fn share(&self) -> f32 {
        self.letters as f32 / self.total.max(1) as f32
    }

    /// Сколько осталось; первые секунды оценки нет.
    pub fn left(&self) -> Option<Duration> {
        let passed = self.started?.elapsed();
        (passed.as_secs() >= 15 && self.letters > 0)
            .then(|| passed.mul_f64((self.total.saturating_sub(self.letters)) as f64 / self.letters as f64))
    }
}

#[derive(Default)]
pub struct Shared(Mutex<Progress>);

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, Progress> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Глава для записи.
#[derive(Clone)]
pub struct Item {
    /// Имя будущего файла без расширения.
    pub name: String,
    pub source: Source,
}

#[derive(Clone)]
pub enum Source {
    /// Отдельный файл с готовой главой.
    File(PathBuf),
    /// Текст главы для голоса.
    Text(String),
}

/// Все .txt папки по порядку имён.
pub fn chapters(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")))
        .collect();
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    found
}

/// Файл записи: имя главы с расширением mp3.
pub fn target(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.mp3"))
}

/// Ошибка одной главы не прерывает остальные: книга может писаться всю ночь.
pub(crate) fn run(shared: &Shared, engine: &Engine, voice: &Voice, rules: &SpeechRules, items: Vec<Item>, folder: &Path, stop: &AtomicBool) -> Result<Report> {
    let _awake = Awake::new();
    std::fs::create_dir_all(folder).with_context(|| format!("Не создаётся папка {}", folder.display()))?;
    let mut report = Report::default();
    let count = items.len();
    let mut books = Vec::new();
    for (index, Item { name, source }) in items.into_iter().enumerate() {
        let source = match source {
            Source::Text(text) => Ok(text),
            Source::File(path) => Book::open(&path).map(|b| b.text_from((0, 0)).0),
        };
        match source {
            Ok(source) => books.push((index, name, text::letters(&source), source)),
            Err(error) => report.problems.push(format!("{name}: {error:#}")),
        }
    }
    {
        let mut progress = shared.lock();
        progress.total = books.iter().map(|b| b.2).sum();
        progress.started = Some(Instant::now());
    }
    let mut before = 0;
    for (index, name, letters, source) in books {
        {
            let mut progress = shared.lock();
            progress.chapter = name.clone();
            progress.number = (index + 1, count);
        }
        let write = || -> Result<bool> {
            if letters == 0 {
                bail!("в файле нет текста");
            }
            let mut mp3 = Mp3::create(&target(folder, &name))?;
            let whole = render(engine, voice, rules, &source, 0, stop, |samples, (_, end), _| {
                mp3.write(&samples)?;
                shared.lock().letters = before + end;
                Ok(true)
            })?;
            if whole {
                mp3.finish()?;
            }
            Ok(whole)
        };
        match write() {
            Ok(true) => report.written += 1,
            Ok(false) => {}
            Err(error) => report.problems.push(format!("{name}: {error:#}")),
        }
        if stop.load(Ordering::Relaxed) {
            report.stopped = true;
            break;
        }
        before += letters;
        shared.lock().letters = before;
    }
    Ok(report)
}

/// Пока идёт запись, компьютер не засыпает сам. Экран гаснет как обычно.
struct Awake;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

impl Awake {
    fn new() -> Self {
        // SAFETY: функция Windows без указателей; ES_CONTINUOUS | ES_SYSTEM_REQUIRED.
        #[cfg(windows)]
        unsafe {
            SetThreadExecutionState(0x8000_0001);
        }
        Self
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: возвращает обычный режим сна.
        #[cfg(windows)]
        unsafe {
            SetThreadExecutionState(0x8000_0000);
        }
    }
}
