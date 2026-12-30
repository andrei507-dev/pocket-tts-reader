//! Чтение вслух: поток синтеза готовит фразы с запасом, звуковая карта забирает их из очереди.
use crate::{
    audio::RATE,
    engine::{Engine, Precision, Voice},
    plan, record,
    speech_rules::SpeechRules,
    text,
};
use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    collections::VecDeque,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

/// «Живее»: температура голоса из прежней программы на Python.
const TEMPERATURE: f32 = 0.70;
/// Насколько синтез опережает чтение.
const LEAD: f32 = 20.0;
/// С чего начинается звук: две фразы или столько секунд.
const START_PHRASES: usize = 2;
const START_SECONDS: f32 = 6.0;
/// При смене качества или голоса готовые фразы доигрывают, пока готовится новый звук.
const KEEP_SECONDS: f32 = 5.0;
/// Сколько модель остаётся в памяти без дела.
const KEEP_WARM: Duration = Duration::from_secs(3600);

#[derive(Clone, PartialEq)]
pub struct Setup {
    pub model: PathBuf,
    pub voice: PathBuf,
    pub precision: Precision,
}

struct Job {
    setup: Setup,
    text: Arc<str>,
    /// Сколько букв книги стоит до текста.
    base: usize,
    /// Сколько букв текста уже прочитано.
    done: usize,
    stop: Arc<AtomicBool>,
}

/// Что записывать.
pub enum Work {
    Chapters(Vec<record::Item>),
    /// Книги и папка программы со словарями.
    Books(Vec<record::Task>, PathBuf),
}

enum Message {
    Warm(Setup),
    Read(Job),
    Record { setup: Setup, work: Work, folder: PathBuf, stop: Arc<AtomicBool> },
}

struct Chunk {
    samples: Vec<f32>,
    /// Буквы книги [от, до), которые здесь звучат.
    letters: (usize, usize),
    number: (usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
}

#[derive(Default)]
struct State {
    chunks: VecDeque<Chunk>,
    /// Проигранные сэмплы первой фразы очереди.
    position: usize,
    active: bool,
    paused: bool,
    /// Копим запас: звук не идёт.
    gathering: bool,
    loading: bool,
    complete: bool,
    finished: bool,
    gain: f32,
    now: Option<((usize, usize), (usize, usize))>,
    played: u64,
    /// До какой буквы книги дочитано вместе со звучащей фразой.
    reached: usize,
    error: Option<String>,
}

impl State {
    fn seconds(&self) -> f32 {
        let total: usize = self.chunks.iter().map(|c| c.samples.len()).sum();
        total.saturating_sub(self.position) as f32 / RATE as f32
    }

    fn enough(&self) -> bool {
        self.complete || self.chunks.len() >= START_PHRASES || self.seconds() >= START_SECONDS
    }

    /// Следующий сэмпл для звуковой карты. Пауза и остановка — с плавным спадом, без щелчка.
    fn sample(&mut self) -> f32 {
        let target = if self.active && !self.paused && !self.gathering { 1.0 } else { 0.0 };
        let step = 1.0 / (RATE as f32 * 0.008);
        self.gain += (target - self.gain).clamp(-step, step);
        if self.gain <= 0.0 && target == 0.0 {
            if !self.active {
                self.chunks.clear();
                self.position = 0;
            }
            return 0.0;
        }
        let Some(chunk) = self.chunks.front() else {
            self.gain = 0.0;
            if self.complete {
                self.finished = self.active;
                self.active = false;
            } else {
                self.gathering = true;
            }
            return 0.0;
        };
        if self.position == 0 {
            self.now = Some((chunk.letters, chunk.number));
            self.reached = chunk.letters.1;
        }
        let value = chunk.samples.get(self.position).copied().unwrap_or(0.0);
        self.position += 1;
        self.played += 1;
        if self.position >= chunk.samples.len() {
            self.chunks.pop_front();
            self.position = 0;
        }
        value * self.gain
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    room: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Открытый звуковой выход.
struct Output {
    _stream: cpal::Stream,
    device: String,
    failed: Arc<AtomicBool>,
}

fn default_device() -> Option<(cpal::Device, String)> {
    let device = cpal::default_host().default_output_device()?;
    let id = device.id().ok()?.to_string();
    Some((device, id))
}

impl Output {
    fn open(shared: &Arc<Shared>) -> Result<Self> {
        let (device, id) = default_device().context("Не найдено устройство вывода звука")?;
        let channels = device.default_output_config().map_err(|e| anyhow!("Звук: {e}"))?.channels();
        // Частоту 24 кГц под карту пересчитывает сама Windows.
        let config = cpal::StreamConfig { channels, sample_rate: RATE, buffer_size: cpal::BufferSize::Default };
        let failed = Arc::new(AtomicBool::new(false));
        let (source, broken) = (shared.clone(), failed.clone());
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _: &_| {
                    let mut state = source.lock();
                    for frame in data.chunks_mut(channels as usize) {
                        frame.fill(state.sample());
                    }
                    drop(state);
                    source.room.notify_one();
                },
                move |error: cpal::Error| {
                    use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                    if !matches!(error.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                        broken.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(|e| anyhow!("Не открывается звук: {e}"))?;
        stream.play().map_err(|e| anyhow!("Не включается звук: {e}"))?;
        Ok(Self { _stream: stream, device: id, failed })
    }
}

/// Что показывать в окне.
pub struct View {
    pub status: Status,
    /// Буквы книги, которые сейчас звучат.
    pub letters: Option<(usize, usize)>,
    /// Номер фразы и всего фраз.
    pub number: Option<(usize, usize)>,
    pub played: f32,
}

pub enum Event {
    Finished,
    Failed(String),
}

pub struct Reader {
    shared: Arc<Shared>,
    send: mpsc::Sender<Message>,
    text: Arc<str>,
    base: usize,
    stop: Arc<AtomicBool>,
    output: Option<Output>,
    checked: Instant,
    pub(crate) silent: bool,
    recording: Arc<record::Shared>,
    record_stop: Arc<AtomicBool>,
}

impl Reader {
    /// `silent` — без звуковой карты: звук забирает `pull` (для проверок).
    pub fn new(runtime: PathBuf, rules: PathBuf, silent: bool) -> Self {
        let shared = Arc::new(Shared::default());
        let (send, receive) = mpsc::channel();
        let recording = Arc::<record::Shared>::default();
        let (worker, progress) = (shared.clone(), recording.clone());
        std::thread::spawn(move || work(&worker, &progress, &receive, &runtime, &rules));
        Self {
            shared,
            send,
            text: "".into(),
            base: 0,
            stop: Arc::default(),
            output: None,
            checked: Instant::now(),
            silent,
            recording,
            record_stop: Arc::default(),
        }
    }

    pub fn active(&self) -> bool {
        self.shared.lock().active
    }

    /// Записывает главы в MP3. Чтение вслух на это время останавливается.
    pub fn record(&mut self, setup: Setup, work: Work, folder: PathBuf) {
        self.stop();
        self.record_stop = Arc::default();
        *self.recording.lock() = match &work {
            Work::Chapters(items) => record::Progress { active: true, number: (1, items.len()), ..Default::default() },
            Work::Books(books, _) => {
                let book = books.first().map(|b| (1, books.len(), b.name.clone()));
                record::Progress { active: true, book, total: books.iter().map(|b| b.letters).sum(), ..Default::default() }
            }
        };
        let _ = self.send.send(Message::Record { setup, work, folder, stop: self.record_stop.clone() });
    }

    pub fn recording(&self) -> record::Progress {
        self.recording.lock().clone()
    }

    /// Итог законченной записи; отдаётся один раз.
    pub fn take_report(&self) -> Option<record::Report> {
        self.recording.lock().report.take()
    }

    pub fn stop_recording(&self) {
        self.record_stop.store(true, Ordering::Relaxed);
    }

    /// Загружает модель и голос заранее, чтобы F5 срабатывала сразу.
    pub fn warm(&self, setup: Setup) {
        let _ = self.send.send(Message::Warm(setup));
    }

    pub fn start(&mut self, setup: Setup, text: String, base: usize) -> Result<()> {
        self.cancel();
        if !self.silent && self.output.as_ref().is_none_or(|o| o.failed.load(Ordering::Relaxed)) {
            self.output = None;
            self.output = Some(Output::open(&self.shared)?);
        }
        (self.text, self.base) = (text.into(), base);
        *self.shared.lock() = State { active: true, gathering: true, loading: true, reached: base, ..State::default() };
        self.send_job(setup, 0);
        Ok(())
    }

    fn cancel(&mut self) {
        // Под замком: поток синтеза проверяет отмену перед тем, как добавить фразу.
        let _state = self.shared.lock();
        self.stop.store(true, Ordering::Relaxed);
        self.shared.room.notify_all();
    }

    fn send_job(&mut self, setup: Setup, done: usize) {
        self.stop = Arc::default();
        let job = Job { setup, text: self.text.clone(), base: self.base, done, stop: self.stop.clone() };
        let _ = self.send.send(Message::Read(job));
    }

    /// Новое качество или голос: звучащая фраза доигрывает, дальше — уже по-новому.
    pub fn change(&mut self, setup: Setup) {
        if !self.active() {
            return self.warm(setup);
        }
        self.cancel();
        let reached = {
            let mut state = self.shared.lock();
            let mut keep = 0;
            let mut samples = 0;
            while keep < state.chunks.len()
                && (keep == 0 || samples as f32 - (state.position as f32) < KEEP_SECONDS * RATE as f32)
            {
                samples += state.chunks[keep].samples.len();
                keep += 1;
            }
            state.chunks.truncate(keep);
            state.complete = false;
            state.loading = true;
            state.chunks.back().map_or(state.reached, |c| c.letters.1)
        };
        self.send_job(setup, reached - self.base);
    }

    pub fn toggle_pause(&mut self) {
        let mut state = self.shared.lock();
        if state.active {
            state.paused = !state.paused;
        }
    }

    pub fn stop(&mut self) {
        self.cancel();
        self.shared.lock().active = false;
    }

    pub fn view(&self) -> View {
        let state = self.shared.lock();
        let status = match () {
            () if !state.active => Status::Idle,
            () if state.paused => Status::Paused,
            () if state.gathering && state.loading => Status::Loading,
            () if state.gathering => Status::Buffering,
            () => Status::Playing,
        };
        View {
            status,
            letters: state.now.map(|n| n.0),
            number: state.now.map(|n| n.1),
            played: state.played as f32 / RATE as f32,
        }
    }

    /// Вызывается окном регулярно: следит за звуковым устройством и сообщает о конце чтения.
    pub fn poll(&mut self) -> Option<Event> {
        let (active, event) = {
            let mut state = self.shared.lock();
            let event = if let Some(error) = state.error.take() {
                state.active = false;
                Some(Event::Failed(error))
            } else {
                std::mem::take(&mut state.finished).then_some(Event::Finished)
            };
            (state.active, event)
        };
        if self.checked.elapsed() > Duration::from_secs(1) && !self.silent {
            self.checked = Instant::now();
            if !active {
                self.output = None; // без чтения звук не держим: ноутбук сможет уснуть
            } else if self.output.as_ref().is_none_or(|o| {
                o.failed.load(Ordering::Relaxed) || default_device().is_some_and(|(_, id)| id != o.device)
            }) {
                // Наушники подключили или отключили: продолжаем на новом устройстве.
                self.output = None;
                self.output = Output::open(&self.shared).ok();
            }
        }
        event
    }

    /// Забирает звук вместо звуковой карты.
    pub fn pull(&self, count: usize) -> Vec<f32> {
        let mut state = self.shared.lock();
        let samples = (0..count).map(|_| state.sample()).collect();
        drop(state);
        self.shared.room.notify_one();
        samples
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
        self.stop_recording();
    }
}

/// Загруженные модель и голос.
#[derive(Default)]
struct Warm {
    engine: Option<(PathBuf, Precision, Engine)>,
    voice: Option<(PathBuf, Voice)>,
    /// Образец голоса после кодировщика: общий для обоих качеств.
    prompt: Option<(PathBuf, PathBuf, Vec<f32>)>,
}

impl Warm {
    fn get(&mut self, runtime: &Path, setup: &Setup) -> Result<(&Engine, &Voice)> {
        if self.engine.as_ref().is_none_or(|(m, p, _)| *m != setup.model || *p != setup.precision) {
            (self.engine, self.voice) = (None, None); // сначала освобождаем память
            let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 4));
            let engine = Engine::load(runtime, &setup.model, setup.precision, threads)?;
            self.engine = Some((setup.model.clone(), setup.precision, engine));
        }
        let engine = &self.engine.as_ref().unwrap().2;
        if self.prompt.as_ref().is_none_or(|(m, v, _)| *m != setup.model || *v != setup.voice) {
            self.prompt = Some((setup.model.clone(), setup.voice.clone(), engine.encode_voice(&setup.voice)?));
        }
        if self.voice.as_ref().is_none_or(|(v, _)| *v != setup.voice) {
            self.voice = None;
            self.voice = Some((setup.voice.clone(), engine.prime(&self.prompt.as_ref().unwrap().2)?));
        }
        Ok((engine, &self.voice.as_ref().unwrap().1))
    }
}

fn work(shared: &Shared, progress: &record::Shared, receive: &mpsc::Receiver<Message>, runtime: &Path, rules: &Path) {
    let mut warm = Warm::default();
    loop {
        let message = match receive.recv_timeout(KEEP_WARM) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => {
                warm = Warm::default();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match message {
            // Ошибку покажет чтение: заранее пользователя не беспокоим.
            Message::Warm(setup) => {
                if std::panic::catch_unwind(AssertUnwindSafe(|| drop(warm.get(runtime, &setup).map(|_| ())))).is_err() {
                    warm = Warm::default();
                }
            }
            Message::Record { setup, work, folder, stop } => {
                let _awake = record::Awake::new();
                let rules = SpeechRules::load(rules);
                let mut report = record::Report::default();
                let step = |warm: &mut Warm, report: &mut record::Report, act: &mut dyn FnMut(&record::Tools, &mut record::Report) -> Result<()>| {
                    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        let (engine, voice) = warm.get(runtime, &setup).inspect_err(|_| report.broken = true)?;
                        act(&record::Tools { shared: progress, engine, voice, rules: &rules, stop: &stop }, report)
                    }));
                    result.unwrap_or_else(|_| {
                        *warm = Warm::default();
                        Err(anyhow!("внутренний сбой, подробности в reader_error.log"))
                    })
                };
                match work {
                    Work::Chapters(items) => {
                        let mut items = Some(items);
                        let result = step(&mut warm, &mut report, &mut |tools, report| tools.chapters(items.take().unwrap_or_default(), &folder, report));
                        report.problems.extend(result.err().map(|e| format!("{e:#}")));
                    }
                    Work::Books(books, root) => {
                        let (mut prep, count) = (None, books.len());
                        for (i, book) in books.iter().enumerate() {
                            let (old, letters) = {
                                let mut progress = progress.lock();
                                progress.book = Some((i + 1, count, book.name.clone()));
                                (report.problems.len(), progress.letters)
                            };
                            let result = step(&mut warm, &mut report, &mut |tools, report| tools.book(&root, &mut prep, book, &folder, report));
                            report.problems.extend(result.err().map(|e| format!("{e:#}")));
                            for problem in &mut report.problems[old..] {
                                *problem = format!("{} — {problem}", book.name);
                            }
                            if report.ended() {
                                break;
                            }
                            // Книга не прочиталась: её длину больше не ждём.
                            let mut progress = progress.lock();
                            if report.problems.len() > old && progress.letters == letters {
                                progress.total = progress.total.saturating_sub(book.letters);
                            }
                        }
                    }
                }
                report.stopped |= stop.load(Ordering::Relaxed);
                let mut progress = progress.lock();
                report.pace = progress.pace();
                progress.active = false;
                progress.report = Some(report);
            }
            Message::Read(job) => {
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| read(shared, &mut warm, runtime, rules, &job)));
                let result = result.unwrap_or_else(|_| {
                    warm = Warm::default();
                    Err(anyhow!("внутренний сбой синтеза, подробности в reader_error.log"))
                });
                if let Err(error) = result {
                    let mut state = shared.lock();
                    if !job.stop.load(Ordering::Relaxed) {
                        state.error = Some(format!("{error:#}"));
                    }
                }
            }
        }
    }
}

fn read(shared: &Shared, warm: &mut Warm, runtime: &Path, rules: &Path, job: &Job) -> Result<()> {
    let stopped = || job.stop.load(Ordering::Relaxed);
    if stopped() {
        return Ok(());
    }
    let (engine, voice) = warm.get(runtime, &job.setup)?;
    let rules = SpeechRules::load(rules);
    {
        let state = &mut shared.lock();
        if !stopped() {
            state.loading = false;
        }
    }
    render(engine, voice, &rules, &job.text, job.done, &job.stop, |samples, (from, to), number| {
        let mut state = shared.lock();
        if stopped() {
            return Ok(false);
        }
        state.chunks.push_back(Chunk { samples, letters: (job.base + from, job.base + to), number });
        if state.enough() {
            state.gathering = false;
        }
        while state.seconds() > LEAD && !stopped() {
            state = shared.room.wait_timeout(state, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
        }
        Ok(true)
    })?;
    let mut state = shared.lock();
    if !stopped() {
        state.complete = true;
        state.gathering = false;
    }
    Ok(())
}

/// Озвучивает текст фраза за фразой: звук с паузой, буквы текста [от, до) и номер фразы.
/// `done` — сколько букв пропустить. Возвращает false, если остановлено раньше конца.
pub(crate) fn render(
    engine: &Engine,
    voice: &Voice,
    rules: &SpeechRules,
    source: &str,
    done: usize,
    stop: &AtomicBool,
    mut sink: impl FnMut(Vec<f32>, (usize, usize), (usize, usize)) -> Result<bool>,
) -> Result<bool> {
    let units = plan::units(source);
    let total = units.len();
    let (mut at, mut previous_pause) = (0, 0);
    for (index, unit) in units.into_iter().enumerate() {
        let letters = (at, at + text::letters(&unit.text));
        at = letters.1;
        let before = std::mem::replace(&mut previous_pause, unit.pause);
        // Фразы делятся одинаково при любом качестве, поэтому прочитанные пропускаем целиком.
        if letters.1 <= done || letters.0 == letters.1 {
            continue;
        }
        let Some(speech) = engine.speak(voice, &rules.apply(&unit.text), TEMPERATURE, unit.seed, stop)? else {
            return Ok(false);
        };
        let samples = crate::sound::finish(speech.samples, before, unit.pause);
        if stop.load(Ordering::Relaxed) || !sink(samples, letters, (index + 1, total))? {
            return Ok(false);
        }
    }
    Ok(true)
}
