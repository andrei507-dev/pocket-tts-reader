//! Память при подготовке многих книг: memory_check once|each КНИГА… (once — словари общие на все книги)
use pocket_tts_reader::{book::Book, prep::Prep};
use std::{path::Path, time::Instant};
#[repr(C)]
#[derive(Default)]
struct Counters { cb: u32, faults: u32, sizes: [usize; 8] }
#[link(name = "psapi")]
unsafe extern "system" { fn GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32; }
fn memory() -> usize {
    let mut c = Counters { cb: size_of::<Counters>() as u32, ..Default::default() };
    // SAFETY: -1 — сам процесс, структура живёт до конца вызова.
    unsafe { GetProcessMemoryInfo(-1, &mut c, c.cb) };
    c.sizes[6] >> 20
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut prep = None;
    for path in &args[1..] {
        let Ok(book) = Book::open(Path::new(path)) else { continue };
        let t = Instant::now();
        if args[0] == "each" { prep = None; }
        let p = prep.get_or_insert_with(|| Prep::open(Path::new(".")).unwrap());
        let open = t.elapsed();
        let text = p.run(&book.source(), &|_, _| true).unwrap_or_default();
        println!("{} МБ, словари {:.1?}, всего {:.1?}, знаков {}", memory(), open, t.elapsed(), text.len());
    }
    drop(prep);
    println!("после всех: {} МБ", memory());
}
