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

/// Главы идут в запись по порядку имён, как бы их ни выбрали.
pub fn sort(files: &mut [PathBuf]) {
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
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
    sort(&mut found);
    found
}

/// Файл записи: имя главы с расширением mp3.
pub fn target(folder: &Path, chapter: &Path) -> PathBuf {
    let mut name = chapter.file_stem().unwrap_or_default().to_owned();
    name.push(".mp3");
    folder.join(name)
}

/// Ошибка одной главы не прерывает остальные: книга может писаться всю ночь.
pub(crate) fn run(shared: &Shared, engine: &Engine, voice: &Voice, rules: &SpeechRules, files: &[PathBuf], folder: &Path, stop: &AtomicBool) -> Result<Report> {
    let _awake = Awake::new();
    std::fs::create_dir_all(folder).with_context(|| format!("Не создаётся папка {}", folder.display()))?;
    let mut report = Report::default();
    let name = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut books = Vec::new();
    for (index, path) in files.iter().enumerate() {
        match Book::open(path) {
            Ok(book) => {
                let source = book.text_from((0, 0)).0;
                books.push((index, path, text::letters(&source), source));
            }
            Err(error) => report.problems.push(format!("{}: {error:#}", name(path))),
        }
    }
    {
        let mut progress = shared.lock();
        progress.total = books.iter().map(|b| b.2).sum();
        progress.started = Some(Instant::now());
    }
    let mut before = 0;
    for (index, path, letters, source) in books {
        {
            let mut progress = shared.lock();
            progress.chapter = name(path);
            progress.number = (index + 1, files.len());
        }
        let write = || -> Result<bool> {
            if letters == 0 {
                bail!("в файле нет текста");
            }
            let mut mp3 = Mp3::create(&target(folder, path))?;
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
            Err(error) => report.problems.push(format!("{}: {error:#}", name(path))),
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
