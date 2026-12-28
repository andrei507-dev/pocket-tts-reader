#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use eframe::egui;
use pocket_tts_reader::{app::App, link, settings::Settings};
use std::path::{Path, PathBuf};

/// Папка программы: где лежит custom_models — рядом с exe или выше (при запуске из target).
fn root() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let found = exe.ancestors().skip(1).take(4).find(|p| p.join("custom_models").is_dir());
    found.or(exe.parent()).unwrap_or(Path::new(".")).to_path_buf()
}

fn main() -> eframe::Result {
    let root = root();
    let letter = link::asked(std::env::args_os().skip(1));
    if link::deliver(&root, &letter) {
        return Ok(()); // книгу показало уже открытое окно
    }
    let log = root.join("reader_error.log");
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::write(&log, format!("{info}\n{}", std::backtrace::Backtrace::force_capture()));
    }));
    let (settings, warning) = Settings::load(&root);
    let size = settings.window.filter(|s| s[0] >= 640.0 && s[1] >= 400.0).unwrap_or([1100.0, 780.0]);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pocket-TTS Reader")
            .with_inner_size(size)
            .with_min_inner_size([640.0, 400.0])
            .with_icon(icon)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("Pocket-TTS Reader", options, Box::new(move |cc| Ok(Box::new(App::new(cc, root, settings, warning, letter)))))
}
