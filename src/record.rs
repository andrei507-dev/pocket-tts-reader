//! Запись глав в MP3: что писать, ход записи и итог.
use crate::{
    authors,
    book::Book,
    chapters,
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
    /// Книга из очереди: номер, сколько всего и название.
    pub book: Option<(usize, usize, String)>,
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
    /// Дальше писать нельзя: нет места или пропала папка.
    pub broken: bool,
    pub problems: Vec<String>,
    /// Чем закончилась каждая книга очереди.
    pub books: Vec<String>,
    /// Сколько букв записывалось в секунду; 0 — записано слишком мало.
    pub pace: f32,
}

impl Report {
    pub(crate) fn ended(&self) -> bool {
        self.stopped || self.broken
    }
}

impl Progress {
    pub fn share(&self) -> f32 {
        self.letters as f32 / self.total.max(1) as f32
    }

    pub(crate) fn pace(&self) -> f32 {
        let passed = self.started.map_or(0.0, |s| s.elapsed().as_secs_f32());
        if passed >= 20.0 && self.letters >= 1000 { self.letters as f32 / passed } else { 0.0 }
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

/// Сколько глав уже записано в эту папку.
pub fn recorded(folder: &Path) -> usize {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    files.filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("mp3"))).count()
}

/// Папка книги и сколько глав в ней уже есть: обычная и внутри папки автора.
pub type Places = [(PathBuf, usize); 2];

/// Какая из двух папок нужна. Начатая книга продолжается там, где лежат её главы: иначе они записались бы ещё раз.
pub fn place(places: &Places, by_author: bool) -> &(PathBuf, usize) {
    let (wanted, other) = (&places[usize::from(by_author)], &places[usize::from(!by_author)]);
    if wanted.1 == 0 && other.1 > 0 { other } else { wanted }
}

/// Папка книги внутри папки автора; книга, которая уже лежит у этого автора, остаётся на месте.
pub fn with_author(base: &Path, folder: &Path, author: &authors::Shelf) -> PathBuf {
    let parent = folder.parent().unwrap_or(Path::new(""));
    let here = base.file_name().map(Path::new).unwrap_or(Path::new(""));
    match folder.file_name() {
        Some(name) if !authors::inside(here, author) && !authors::inside(parent, author) => parent.join(&author.name).join(name),
        _ => folder.into(),
    }
}

/// Имя файла главы без расширения.
pub fn chapter_name(index: usize, name: &str) -> String {
    format!("{:03} - {}", index + 1, chapters::safe_name(name, 60))
}

/// Букв в секунде звука, вместе с паузами.
const SPEECH: f32 = 11.0;
/// Байт MP3 в секунде звука, с запасом.
const BYTES: f32 = 8500.0;
/// Столько места на диске всегда остаётся свободным.
const SPARE: u64 = 200 << 20;

pub fn sound(letters: usize) -> Duration {
    Duration::from_secs_f32(letters as f32 / SPEECH)
}

pub fn size(letters: usize) -> u64 {
    (letters as f32 / SPEECH * BYTES) as u64
}

/// Свободное место там, где лежит папка; самой её может ещё не быть.
pub fn free(folder: &Path) -> Option<u64> {
    let folder = folder.ancestors().find(|f| f.is_dir())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(folder: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
        }
        let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        // SAFETY: строка с нулём в конце и число живут до конца вызова, остальные указатели можно не давать.
        let known = unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0;
        known.then_some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = folder;
        None
    }
}

/// Книга из очереди.
#[derive(Clone)]
pub struct Task {
    pub path: PathBuf,
    /// Как назвать книгу в итоге.
    pub name: String,
    /// Папка книги внутри папки записей.
    pub folder: PathBuf,
    pub letters: usize,
}

/// Глава, готовая к записи: номер, имя файла, букв, текст.
type Part = (usize, String, usize, String);

/// Сетевая папка могла пропасть: ждём её до пяти минут.
fn back(folder: &Path, shared: &Shared, stop: &AtomicBool) -> bool {
    let started = Instant::now();
    while !folder.is_dir() {
        if stop.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(300) {
            return false;
        }
        shared.lock().chapter = format!("нет связи с папкой {}, жду", folder.display());
        std::thread::sleep(Duration::from_secs(1));
    }
    true
}

/// Инструменты одной записи.
pub(crate) struct Tools<'a> {
    pub shared: &'a Shared,
    pub engine: &'a Engine,
    pub voice: &'a Voice,
    pub rules: &'a SpeechRules,
    pub stop: &'a AtomicBool,
}

impl Tools<'_> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Пишет главы. Ошибка одной не прерывает остальные; нехватка места или пропавшая папка прерывает всё.
    fn write(&self, parts: Vec<Part>, count: usize, folder: &Path, report: &mut Report) {
        let mut before = self.shared.lock().letters;
        self.shared.lock().started.get_or_insert_with(Instant::now);
        for (index, name, letters, source) in parts {
            {
                let mut progress = self.shared.lock();
                progress.chapter = name.clone();
                progress.number = (index + 1, count);
            }
            if free(folder).is_some_and(|f| f < size(letters) + SPARE) {
                report.problems.push(format!("{name}: на диске кончается место"));
                report.broken = true;
                return;
            }
            let write = || -> Result<bool> {
                if letters == 0 {
                    bail!("в файле нет текста");
                }
                let mut mp3 = Mp3::create(&target(folder, &name))?;
                let whole = render(self.engine, self.voice, self.rules, &source, 0, self.stop, |samples, (_, end), _| {
                    mp3.write(&samples)?;
                    self.shared.lock().letters = before + end;
                    Ok(true)
                })?;
                if whole {
                    mp3.finish()?;
                }
                Ok(whole)
            };
            let mut result = write();
            if result.is_err() && !folder.is_dir() {
                if back(folder, self.shared, self.stop) {
                    self.shared.lock().chapter = name.clone();
                    result = write();
                } else {
                    report.broken = !self.stopped();
                }
            }
            match result {
                Ok(true) => report.written += 1,
                Ok(false) => {}
                Err(error) => report.problems.push(format!("{name}: {error:#}")),
            }
            report.stopped = self.stopped();
            if report.ended() {
                return;
            }
            before += letters;
            self.shared.lock().letters = before;
        }
    }

    pub fn chapters(&self, items: Vec<Item>, folder: &Path, report: &mut Report) -> Result<()> {
        make(folder)?;
        let count = items.len();
        let mut parts = Vec::new();
        for (index, Item { name, source }) in items.into_iter().enumerate() {
            let source = match source {
                Source::Text(text) => Ok(text),
                Source::File(path) => Book::open(&path).map(|b| b.text_from((0, 0)).0),
            };
            match source {
                Ok(source) => parts.push((index, name, text::letters(&source), source)),
                Err(error) => report.problems.push(format!("{name}: {error:#}")),
            }
        }
        self.shared.lock().total = parts.iter().map(|p| p.2).sum();
        self.write(parts, count, folder, report);
        Ok(())
    }

    /// Книга из очереди: подготовить и записать главы, которых ещё нет.
    pub fn book(&self, root: &Path, task: &Task, base: &Path, report: &mut Report) -> Result<()> {
        if let Some(home) = task.path.parent()
            && !back(home, self.shared, self.stop)
        {
            report.broken = !self.stopped();
            bail!("нет доступа к папке {}", home.display());
        }
        self.shared.lock().chapter = "готовлю книгу".into();
        let book = Book::open(&task.path)?;
        let parts: Vec<(String, String)> = if book.ready {
            vec![(task.path.file_stem().unwrap_or_default().to_string_lossy().into(), book.text_from((0, 0)).0)]
        } else {
            let source = book.source();
            let Some(ready) = chapters::prepare(root, &task.path, &source, &book.titles, false, &|_, _| !self.stopped())? else {
                report.stopped = true;
                return Ok(());
            };
            let book = Book::whole(&task.path, &source, &ready, book.titles)?;
            book.chapters.iter().enumerate().map(|(i, c)| (chapter_name(i, &c.name), book.chapter_text(i).0)).collect()
        };
        // Готовая глава из отдельного файла лежит вместе с соседними, как при записи одной книги.
        let folder = if book.ready { base.join(task.folder.parent().unwrap_or(Path::new(""))) } else { base.join(&task.folder) };
        make(&folder)?;
        let parts: Vec<Part> = parts.into_iter().enumerate().map(|(i, (name, text))| (i, name, text::letters(&text), text)).filter(|p| p.2 > 0).collect();
        let count = parts.len();
        let parts: Vec<Part> = parts.into_iter().filter(|p| !target(&folder, &p.1).exists()).collect();
        {
            // Настоящая длина вместо оценки.
            let mut progress = self.shared.lock();
            progress.total = (progress.total + parts.iter().map(|p| p.2).sum::<usize>()).saturating_sub(task.letters);
        }
        let (start, before) = (count - parts.len(), report.written);
        if start < count {
            self.write(parts, count, &folder, report);
        }
        let written = report.written - before;
        report.books.push(match (start, written) {
            (_, 0) if start == count => format!("{}: уже была записана", task.name),
            _ if start + written == count => format!("{}: готова, глав: {count}", task.name),
            _ => format!("{}: не вся, глав {} из {count}", task.name, start + written),
        });
        Ok(())
    }
}

fn make(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).with_context(|| format!("Не создаётся папка {}", folder.display()))
}

/// Пока идёт запись, компьютер не засыпает сам. Экран гаснет как обычно.
pub(crate) struct Awake;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

impl Awake {
    pub fn new() -> Self {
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
