//! Папки авторов: authors_check ПАПКА [сколько]  — настоящая папка книги и имя, которое дала бы программа.
use pocket_tts_reader::{authors, fb2};
use std::path::{Path, PathBuf};
fn walk(folder: &Path, each: usize, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    if let Some(book) = entries.iter().find(|p| fb2::is_fb2(p)) { out.push(book.clone()); }
    let folders: Vec<_> = entries.into_iter().filter(|p| p.is_dir()).collect();
    for f in folders.iter().step_by((folders.len() / each).max(1)) { walk(f, each, out); }
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut books = Vec::new();
    walk(Path::new(&args[0]), args.get(1).map_or(20, |n| n.parse().unwrap()), &mut books);
    for book in books {
        let Ok(read) = fb2::read(&book) else { continue };
        let real = book.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
        let shelf = authors::shelf(&read.authors);
        let name = shelf.as_ref().map_or("—", |s| &s.name);
        println!("{}\t{real}\t{name}", if real == name { "=" } else if shelf.as_ref().is_some_and(|s| authors::inside(Path::new(&real), s)) { "~" } else { "!" });
    }
}
