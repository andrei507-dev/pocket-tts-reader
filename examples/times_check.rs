//! Время глав в списке: times_check КНИГА…  (* — бледные: короткие и служебные)
use pocket_tts_reader::{book::Book, chapters::{self, Ready}, prep::Prep, record, text};
use std::path::Path;
fn main() -> anyhow::Result<()> {
    let prep = Prep::open(Path::new("."))?;
    for path in std::env::args().skip(1) {
        let path = Path::new(&path);
        let book = Book::open(path)?;
        let source = book.source();
        let ready = Ready::make(&prep, path, &source, &book.titles, &|_, _| true).unwrap();
        let book = Book::whole(path, &source, &ready, book.titles)?;
        println!("== {}", path.display());
        for (i, c) in book.chapters.iter().enumerate() {
            assert_eq!(c.letters, text::letters(&book.chapter_text(i).0), "{}", c.name);
            println!("{} {:5.1} мин  {}", if chapters::minor(&c.name, c.letters) { "*" } else { " " }, record::sound(c.letters).as_secs_f32() / 60.0, c.name);
        }
    }
    Ok(())
}
