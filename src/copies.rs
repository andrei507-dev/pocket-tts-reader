//! Копии книг с сетевых дисков: продолжить чтение можно и тогда, когда диск недоступен.
use crate::{book::Book, chapters};
use anyhow::Result;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

/// Лежит ли файл на сетевом диске: `\\NAS\…` или подключённая буква.
pub fn remote(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        #[cfg(windows)]
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetDriveTypeW(root: *const u16) -> u32;
            }
            let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
            const REMOTE: u32 = 4;
            // SAFETY: строка с нулём в конце живёт до конца вызова.
            unsafe { GetDriveTypeW(root.as_ptr()) == REMOTE }
        }
        _ => false,
    }
}

/// Имя копии сохраняет имя книги; номер впереди различает одинаковые имена из разных папок.
fn place(root: &Path, path: &Path) -> PathBuf {
    let mut hash = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut hash);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    root.join("cache").join("books").join(format!("{:08x} {name}", hash.finish() as u32))
}

/// Есть ли копия этой сетевой книги.
pub fn has(root: &Path, path: &Path) -> bool {
    remote(path) && place(root, path).is_file()
}

/// Открывает книгу; сетевая заодно копируется. `quick` — сначала копия: сеть при запуске может ещё не проснуться.
pub fn open(root: &Path, path: &Path, quick: bool) -> Result<Book> {
    if remote(path) { copied(root, path, quick) } else { Book::open(path) }
}

fn copied(root: &Path, path: &Path, quick: bool) -> Result<Book> {
    let copy = place(root, path);
    // Место, заголовок и папка записи — по настоящему адресу книги.
    let from_copy = || {
        let mut book = Book::open(&copy)?;
        book.path = path.into();
        anyhow::Ok(book)
    };
    if quick && let Ok(book) = from_copy() {
        return Ok(book);
    }
    match Book::open(path) {
        Ok(book) => {
            // Готовые главы читаются вместе со своей папкой, копия одной главы ничего не даёт.
            if !book.ready {
                let _ = keep(path, &copy);
            }
            Ok(book)
        }
        Err(error) => from_copy().map_err(|_| error),
    }
}

fn keep(path: &Path, copy: &Path) -> std::io::Result<()> {
    let folder = copy.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    // Не fs::copy: она переносит дату книги, а старые копии удаляются по дате.
    let draft = folder.join("draft.tmp");
    std::fs::write(&draft, std::fs::read(path)?)?;
    std::fs::rename(&draft, copy)?;
    chapters::trim(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_paths() {
        assert!(remote(Path::new(r"\\NAS\Books\a.fb2")));
        assert!(!remote(&std::env::temp_dir()));
        let root = Path::new("r");
        assert_ne!(place(root, Path::new(r"\\NAS\1\a.fb2")), place(root, Path::new(r"\\NAS\2\a.fb2")));
    }

    #[test]
    fn copy_opens_when_the_book_is_gone() {
        let root = std::env::temp_dir().join(format!("reader-copies-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let book = root.join("Книга.txt");
        std::fs::write(&book, "Глава 1\n\nТекст.").unwrap();
        assert_eq!(copied(&root, &book, false).unwrap().lines.len(), 3);
        std::fs::remove_file(&book).unwrap();
        for quick in [true, false] {
            let again = copied(&root, &book, quick).unwrap();
            assert_eq!((again.path.as_path(), again.lines[2].as_str()), (book.as_path(), "Текст."));
        }
        // Старые копии удаляются, свежие остаются.
        let folder = root.join("cache").join("books");
        (0..60).for_each(|i| std::fs::write(folder.join(format!("{i:02}")), "").unwrap());
        chapters::trim(&folder).unwrap();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 40);
        std::fs::remove_dir_all(root).unwrap();
    }
}
