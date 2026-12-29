//! Окошко «Создать голос»: запись → лучший кусок → проба на слух → голос в списке.
use crate::{
    audio, chapters,
    reader::Status,
    voice::{RATE, Recording},
};
use anyhow::{Context, Result, anyhow};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// Чем проверяется голос.
pub const TRIAL: &str = "Н+очью в+ыпал п+ервый сн+ег, и ст+арый г+ород ст+ал т+ихим и св+етлым. \
Смотр+итель маяк+а просн+улся р+ано, постав+ил ч+айник и д+олго смотр+ел в окн+о.\n\
– Ты т+оже это в+идишь? – спрос+ил он соб+аку.";

type Slot = Arc<Mutex<Option<Result<(Arc<Recording>, PathBuf)>>>>;

#[derive(Default)]
pub struct Maker {
    folder: PathBuf,
    work: Option<Slot>,
    recording: Option<Arc<Recording>>,
    index: usize,
    /// Готовый образец этого варианта.
    ready: Option<PathBuf>,
    name: String,
    agreed: bool,
    trouble: Option<String>,
}

/// О чём окошко просит программу.
pub enum Act {
    Nothing,
    Browse,
    Play(PathBuf),
    Stop,
    Save(PathBuf, String),
    Close,
}

impl Maker {
    /// `folder` — для пробных образцов; прежние пробы удаляются.
    pub fn new(folder: PathBuf) -> Self {
        clear(&folder);
        Self { folder, ..Self::default() }
    }

    pub fn clear(&self) {
        clear(&self.folder);
    }

    pub fn open(&mut self, path: PathBuf) {
        (self.recording, self.index, self.agreed) = (None, 0, false);
        self.name = path.file_stem().map(|n| chapters::safe_name(&n.to_string_lossy(), 60)).unwrap_or_default();
        self.start(move || Recording::open(&path).map(Arc::new));
    }

    fn start(&mut self, recording: impl FnOnce() -> Result<Arc<Recording>> + Send + 'static) {
        (self.ready, self.trouble) = (None, None);
        let slot = Slot::default();
        self.work = Some(slot.clone());
        let (folder, index) = (self.folder.clone(), self.index);
        std::thread::spawn(move || {
            let make = || -> Result<_> {
                let recording = recording()?;
                let piece = recording.pieces.get(index).context("Вариантов больше нет")?;
                std::fs::create_dir_all(&folder)?;
                // Имя всегда новое: загруженный голос читалка узнаёт по имени файла.
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                let path = folder.join(format!("{now}.wav"));
                audio::write_voice(&path, &recording.make(piece), RATE)?;
                Ok((recording, path))
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make));
            *slot.lock().unwrap() = Some(result.unwrap_or_else(|_| Err(anyhow!("Не удалось разобрать эту запись, попробуйте другую."))));
        });
    }

    /// Образец только что готов: его пора озвучить.
    pub fn finished(&mut self) -> Option<PathBuf> {
        let result = self.work.as_ref()?.lock().unwrap().take()?;
        self.work = None;
        match result {
            Ok((recording, path)) => {
                (self.recording, self.ready) = (Some(recording), Some(path.clone()));
                Some(path)
            }
            Err(error) => {
                self.trouble = Some(format!("{error:#}"));
                None
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, status: Status) -> Act {
        let mut act = Act::Nothing;
        let modal = egui::Modal::new("maker".into()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("Создать голос");
            ui.add_space(6.0);
            let busy = self.work.is_some();
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Слушаю запись и выбираю лучший кусок…");
                });
            } else if let (Some(recording), Some(path)) = (self.recording.clone(), self.ready.clone()) {
                self.variant(ui, &recording, path, status, &mut act);
            } else {
                ui.label("Выберите запись, где один человек говорит или читает по-русски, без музыки и шума: от 10 секунд, а лучше несколько минут.");
                ui.add_space(4.0);
                ui.label("Программа сама найдёт лучшие 10–16 секунд, выровняет громкость и тембр и прочитает этим голосом пробную фразу. Сама запись не изменится.");
            }
            if let Some(trouble) = &self.trouble {
                ui.add_space(6.0);
                ui.colored_label(ui.visuals().warn_fg_color, trouble);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let label = if self.ready.is_some() { "Другая запись…" } else { "Выбрать запись…" };
                if ui.add_enabled(!busy, egui::Button::new(label)).on_hover_text("WAV, FLAC, MP3 или OGG. Из длинной записи берутся первые 15 минут.").clicked() {
                    act = Act::Browse;
                }
                if ui.button("Закрыть").clicked() {
                    act = Act::Close;
                }
            });
        });
        if modal.should_close() { Act::Close } else { act }
    }

    fn variant(&mut self, ui: &mut egui::Ui, recording: &Arc<Recording>, path: PathBuf, status: Status, act: &mut Act) {
        let piece = &recording.pieces[self.index];
        let (start, length) = piece.time();
        let total = recording.pieces.len();
        ui.label(format!("Вариант {} из {total}: {length:.0} секунд с {}:{:02}", self.index + 1, start as usize / 60, start as usize % 60));
        for warning in recording.warnings(piece) {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if status == Status::Idle {
                if ui.button("▶ Послушать").clicked() {
                    *act = Act::Play(path.clone());
                }
            } else if ui.button("Стоп").clicked() {
                *act = Act::Stop;
            }
            if ui.add_enabled(total > 1, egui::Button::new("Другой вариант")).on_hover_text("Взять другой кусок этой же записи").clicked() {
                self.index = (self.index + 1) % total;
                let recording = recording.clone();
                self.start(move || Ok(recording));
                *act = Act::Stop;
            }
            match status {
                Status::Loading | Status::Buffering => drop(ui.weak("готовлю пробную фразу…")),
                Status::Playing => drop(ui.weak("звучит")),
                _ => {}
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Название:");
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(330.0).char_limit(60));
        });
        ui.checkbox(&mut self.agreed, "Это мой голос, или его владелец согласен");
        let name = chapters::safe_name(self.name.trim(), 60);
        let ready = self.agreed && !self.name.trim().is_empty();
        if ui.add_enabled(ready, egui::Button::new("Сохранить голос")).on_disabled_hover_text("Нужны название и отметка о согласии").clicked() {
            *act = Act::Save(path, name);
        }
    }
}

/// Удаляет пробные образцы: в этой папке только они.
fn clear(folder: &Path) {
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.path().extension().is_some_and(|e| e == "wav") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Кладёт образец в папку голосов. Голос с таким же именем не затирается.
pub fn save(from: &Path, voices: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(voices)?;
    let target = (1..)
        .map(|n| voices.join(if n == 1 { format!("{name}.wav") } else { format!("{name} {n}.wav") }))
        .find(|p| !p.exists())
        .unwrap();
    std::fs::copy(from, &target).with_context(|| format!("Не сохраняется {}", target.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_with_the_same_name_is_kept() {
        let folder = std::env::temp_dir().join(format!("voices-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let trial = folder.join("trial.bin");
        std::fs::write(&trial, "новый").unwrap();
        std::fs::write(folder.join("Мой.wav"), "прежний").unwrap();
        assert_eq!(save(&trial, &folder, "Мой").unwrap(), folder.join("Мой 2.wav"));
        assert_eq!(std::fs::read_to_string(folder.join("Мой.wav")).unwrap(), "прежний");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
