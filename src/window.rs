//! Окно программы: обычно его рисует видеокарта через OpenGL. Если OpenGL нет, рисует процессор.
//! Удалось ли обычное окно, видно по файлу cache\window.start: он есть, пока окно ещё не показалось.
use crate::{app::App, link::Letter, settings::Settings};
use eframe::egui;
use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    time::{Duration, Instant},
};

/// Ключ командной строки: рисовать без видеокарты.
pub const CPU: &str = "--cpu";
const NAME: &str = "Pocket-TTS Reader";

fn mark(root: &Path) -> PathBuf {
    root.join("cache").join("window.start")
}

/// Окно показалось: обычный способ работает.
pub fn shown(root: &Path) {
    let _ = std::fs::remove_file(mark(root));
}

/// Прошлый запуск оборвался, не успев показать окно.
fn broken(root: &Path) -> bool {
    mark(root).exists()
}

fn builder(settings: &Settings) -> egui::ViewportBuilder {
    let size = settings.window.filter(|s| s[0] >= 640.0 && s[1] >= 400.0).unwrap_or([1100.0, 780.0]);
    egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_inner_size(size)
        .with_min_inner_size([640.0, 400.0])
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default())
        .with_drag_and_drop(true)
}

/// Открывает окно и возвращается, когда его закрыли. `cpu` — так просили в командной строке.
pub fn run(root: PathBuf, cpu: bool, letter: Letter) {
    let (mut settings, mut warning) = Settings::load(&root);
    let crashed = broken(&root);
    if crashed && !settings.cpu {
        warning.get_or_insert("В прошлый раз окно не открылось, поэтому теперь его рисует процессор, без видеокарты. Вернуть обычный способ можно кнопкой «Вид».".into());
    }
    settings.cpu |= cpu || crashed;
    shown(&root);
    if settings.cpu {
        if let Err(error) = by_processor(&root, settings, warning, letter) {
            complain(&root, &format!("Не удалось открыть окно даже без видеокарты.\n\n{error}"));
        }
        return;
    }
    let _ = std::fs::create_dir_all(root.join("cache")).and_then(|()| std::fs::write(mark(&root), ""));
    #[cfg(windows)]
    watch_driver(&root);
    let options = eframe::NativeOptions { viewport: builder(&settings), ..Default::default() };
    let place = root.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eframe::run_native(NAME, options, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, place, settings, warning, letter)))))
    }));
    let error = match result {
        Ok(Ok(())) => return shown(&root), // могли закрыть раньше первого кадра
        Ok(Err(error)) => error.to_string(),
        Err(_) => "Внутренняя ошибка.".into(),
    };
    if !broken(&root) {
        return complain(&root, &format!("Программа остановилась из-за ошибки.\n\n{error}"));
    }
    log(&root, &format!("Обычное окно не открылось: {error}"));
    shown(&root); // причина известна, новому запуску метка не нужна
    if let Err(second) = again() {
        complain(&root, &format!("Не удалось открыть окно.\n\n{error}\n{second}"));
    }
}

/// Второе окно в том же процессе создать нельзя, поэтому программа запускается заново, уже без видеокарты.
fn again() -> std::io::Result<()> {
    std::process::Command::new(std::env::current_exe()?).args(std::env::args_os().skip(1)).arg(CPU).spawn().map(drop)
}

/// Неисправный драйвер роняет программу целиком. Пока окно не показалось, такое падение — тоже повод перейти на процессор.
#[cfg(windows)]
fn watch_driver(root: &Path) {
    use std::{ffi::c_void, sync::OnceLock};
    static MARK: OnceLock<PathBuf> = OnceLock::new();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(filter: extern "system" fn(*const c_void) -> i32) -> *const c_void;
    }
    extern "system" fn fallen(_: *const c_void) -> i32 {
        // Метку удаляем первой: если не вышло, перезапуска нет и по кругу программа не пойдёт.
        if MARK.get().is_some_and(|m| std::fs::remove_file(m).is_ok()) && again().is_ok() {
            return 1; // закрыться без сообщения Windows
        }
        0
    }
    let _ = MARK.set(mark(root));
    // SAFETY: обработчик — обычная функция программы, живёт до её конца.
    unsafe { SetUnhandledExceptionFilter(fallen) };
}

struct ByProcessor(App);

impl egui_software_backend::App for ByProcessor {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut SoftwareBackend) {
        self.0.frame(ui);
    }

    fn on_exit(&mut self, _: &egui::Context) {
        self.0.finish();
    }
}

fn by_processor(root: &Path, settings: Settings, warning: Option<String>, letter: Letter) -> Result<(), String> {
    let config = SoftwareBackendAppConfiguration::new().viewport_builder(builder(&settings));
    let mut start = Some((settings, warning, letter));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        egui_software_backend::run_app_with_software_backend(config, |ctx| {
            // Второй раз окно создаётся только на телефонах.
            let (settings, warning, letter) = start.take().unwrap_or_else(|| (Settings::load(root).0, None, Letter::default()));
            // Мигание курсора перерисовывало бы окно без остановки.
            ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
            let mut app = App::new(&ctx, root.to_path_buf(), settings, warning, letter);
            app.clock = Some(Clock::new(ctx));
            ByProcessor(app)
        })
    }));
    match result {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(_) => Err("Внутренняя ошибка.".into()),
    }
}

/// Перерисовка через заданное время. egui_software_backend 0.0.3 на request_repaint_after
/// перерисовывает сразу и так по кругу, отнимая процессор у голоса (issue 25).
pub struct Clock(Sender<Duration>);

impl Clock {
    fn new(ctx: egui::Context) -> Self {
        Self::call(move || ctx.request_repaint())
    }

    fn call(wake: impl Fn() + Send + 'static) -> Self {
        let (send, receive) = channel::<Duration>();
        std::thread::spawn(move || {
            while let Ok(delay) = receive.recv() {
                let mut at = Instant::now() + delay;
                loop {
                    match receive.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(delay) => at = at.min(Instant::now() + delay),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                wake();
            }
        });
        Self(send)
    }

    pub fn after(&self, delay: Duration) {
        let _ = self.0.send(delay);
    }
}

/// Журнал рядом с программой, а если туда нельзя писать — во временной папке.
pub fn log(root: &Path, text: &str) -> PathBuf {
    let name = "reader_error.log";
    let text = format!("{NAME} {}\r\n{}\r\n", env!("CARGO_PKG_VERSION"), text.replace('\n', "\r\n"));
    let path = root.join(name);
    if std::fs::write(&path, &text).is_ok() {
        return path;
    }
    let spare = std::env::temp_dir().join(name);
    let _ = std::fs::write(&spare, text);
    spare
}

fn complain(root: &Path, text: &str) {
    let log_path = [root.join("reader_error.log"), std::env::temp_dir().join("reader_error.log")];
    // Подробности сбоя уже записаны: не затираем их.
    let fresh = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(10)));
    let path = log_path.iter().find(|p| fresh(p)).cloned().unwrap_or_else(|| log(root, text));
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(NAME)
        .set_description(format!("{text}\n\nПодробности: {}", path.display()))
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicU32, Ordering}};

    #[test]
    fn clock_waits_and_joins_requests() {
        let count = Arc::new(AtomicU32::new(0));
        let clock = Clock::call({
            let count = count.clone();
            move || _ = count.fetch_add(1, Ordering::SeqCst)
        });
        for _ in 0..50 {
            clock.after(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
