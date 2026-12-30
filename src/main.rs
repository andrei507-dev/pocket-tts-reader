#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use pocket_tts_reader::{link, window};
use std::path::{Path, PathBuf};

/// Папка программы: где лежит custom_models — рядом с exe или выше (при запуске из target).
fn root() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let found = exe.ancestors().skip(1).take(4).find(|p| p.join("custom_models").is_dir());
    found.or(exe.parent()).unwrap_or(Path::new(".")).to_path_buf()
}

fn main() {
    let root = root();
    let letter = link::asked(std::env::args_os().skip(1).filter(|a| a != window::CPU));
    if link::deliver(&root, &letter) {
        return; // книгу показало уже открытое окно
    }
    let place = root.clone();
    std::panic::set_hook(Box::new(move |info| {
        window::log(&place, &format!("{info}\n{}", std::backtrace::Backtrace::force_capture()));
    }));
    window::run(root, std::env::args_os().any(|a| a == window::CPU), letter);
}
