//! Книга из другой программы (Сортировщик) или из Проводника: `Pocket-TTS-Reader.exe [--read] КНИГА`.
//! Если окно уже открыто, книгу получает оно, второе не появляется.
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Letter {
    /// Пусто — только показать окно.
    pub book: Option<PathBuf>,
    /// Сразу начать чтение.
    pub read: bool,
}

/// Просьба из командной строки.
pub fn asked(args: impl Iterator<Item = std::ffi::OsString>) -> Letter {
    let mut letter = Letter::default();
    for arg in args {
        if arg == "--read" {
            letter.read = true;
        } else {
            letter.book = Some(std::path::absolute(&arg).unwrap_or(arg.into()));
        }
    }
    letter
}

fn near(root: &Path, name: &str) -> PathBuf {
    root.join("cache").join(name)
}

/// Замок окна: None — его держит другое окно.
fn lock(root: &Path) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(root.join("cache"))?;
    let file = File::options().write(true).create(true).truncate(false).open(near(root, "window.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Передаёт просьбу открытому окну. false — открытого окна нет или оно не отвечает.
pub fn deliver(root: &Path, letter: &Letter) -> bool {
    if !matches!(lock(root), Ok(None)) {
        return false;
    }
    let (path, draft) = (near(root, "letter"), near(root, "letter.tmp"));
    let text = serde_json::to_vec(letter).unwrap_or_default();
    if std::fs::write(&draft, text).and_then(|()| std::fs::rename(&draft, &path)).is_err() {
        return false;
    }
    allow_front();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
        if !path.exists() {
            return true;
        }
    }
    // Если удалить не вышло, просьбу забрали в последний миг.
    std::fs::remove_file(&path).is_err()
}

/// Windows выводит вперёд только окно той программы, которой это разрешили.
fn allow_front() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(process: u32) -> i32;
        }
        // SAFETY: функция принимает только число; u32::MAX — любая программа.
        unsafe { AllowSetForegroundWindow(u32::MAX) };
    }
}

/// Просьбы к этому окну.
pub struct Letters {
    receive: Receiver<Letter>,
    /// Держится, пока окно открыто.
    _lock: File,
}

impl Letters {
    /// None — просьбы уже принимает другое окно.
    pub fn listen(root: &Path, ctx: egui::Context) -> Option<Self> {
        let _lock = lock(root).ok()??;
        let path = near(root, "letter");
        let _ = std::fs::remove_file(&path); // осталась от прошлого раза
        let (send, receive) = channel();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            let Ok(text) = std::fs::read(&path) else { continue };
            if std::fs::remove_file(&path).is_err() {
                continue; // ещё занята, прочитаем в следующий раз
            }
            if send.send(serde_json::from_slice(&text).unwrap_or_default()).is_err() {
                return;
            }
            ctx.request_repaint();
        });
        Some(Self { receive, _lock })
    }

    pub fn last(&self) -> Option<Letter> {
        self.receive.try_iter().last()
    }
}

/// Записывает, где лежит программа: по этой записи её находит Сортировщик.
pub fn leave_address() {
    let (Some(base), Ok(exe)) = (std::env::var_os("APPDATA"), std::env::current_exe()) else { return };
    let folder = PathBuf::from(base).join("pocket-tts-reader");
    let (file, exe) = (folder.join("path.txt"), exe.to_string_lossy().into_owned());
    if std::fs::read_to_string(&file).ok().as_deref() != Some(&exe) {
        let _ = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(file, exe));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line() {
        let ask = |list: &[&str]| asked(list.iter().map(Into::into));
        assert_eq!(ask(&[]), Letter::default());
        assert_eq!(ask(&["--read", r"\\NAS\Книги\а б.fb2"]), Letter { book: Some(r"\\NAS\Книги\а б.fb2".into()), read: true });
        assert!(!ask(&["C:\\a.fb2"]).read);
    }

    #[test]
    fn second_window_hands_the_book_over() {
        let root = std::env::temp_dir().join(format!("reader-link-{}", std::process::id()));
        let letter = Letter { book: Some("C:\\a.fb2".into()), read: true };
        assert!(!deliver(&root, &letter), "окна ещё нет");
        let window = Letters::listen(&root, egui::Context::default()).unwrap();
        assert!(Letters::listen(&root, egui::Context::default()).is_none());
        assert!(deliver(&root, &letter));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(window.last(), Some(letter));
        drop(window);
        let _ = std::fs::remove_dir_all(root);
    }
}
