//! Настройки и место в каждой книге: settings.json рядом с программой.
use crate::{book::Place, view::Colors};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub book: Option<String>,
    /// Папка, из которой в последний раз выбирали книгу.
    pub library: Option<String>,
    pub voice: Option<String>,
    /// Быстрое качество вместо полного.
    pub fast: bool,
    pub next_file: bool,
    /// Общая папка записей MP3; пусто — output рядом с программой.
    pub records: Option<String>,
    /// Папка автора, а в ней папки его книг.
    pub by_author: bool,
    /// Букв в секунду при последней записи в полном и быстром качестве, чтобы оценить время следующей.
    pub pace: [f32; 2],
    pub font: f32,
    pub colors: Colors,
    /// Окно рисует процессор, а не видеокарта.
    pub cpu: bool,
    pub window: Option<[f32; 2]>,
    pub places: BTreeMap<String, Place>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { book: None, library: None, voice: None, fast: false, next_file: true, records: None, by_author: false, pace: [0.0; 2], font: 20.0, colors: Colors::default(), cpu: false, window: None, places: BTreeMap::new() }
    }
}

/// Внутри папки программы путь хранится относительным, чтобы папку можно было переносить.
pub fn store(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned()
}

pub fn restore(root: &Path, value: &str) -> PathBuf {
    root.join(value)
}

pub fn key(root: &Path, book: &Path) -> String {
    store(root, book).to_lowercase()
}

impl Settings {
    /// Второе значение — предупреждение, если файл был повреждён.
    pub fn load(root: &Path) -> (Self, Option<String>) {
        let path = root.join("settings.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return Default::default() };
        match serde_json::from_str(&text) {
            Ok(settings) => (settings, None),
            Err(_) => {
                let spare = root.join("settings.повреждён.json");
                let _ = std::fs::rename(&path, &spare);
                (Self::default(), Some(format!("Файл настроек повреждён, сохранён как {}", spare.display())))
            }
        }
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        let draft = root.join("settings.json.tmp");
        std::fs::write(&draft, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(draft, root.join("settings.json"))
    }
}
