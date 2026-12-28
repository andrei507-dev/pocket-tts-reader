//! Книга целиком без окна: `book_check <книга> [эталон.json]` — разбор, подготовка, папка глав.
//! С эталоном сверяет текст FB2 и готовый текст с v.4 и ничего не пишет.
use std::{path::Path, time::Instant};

use pocket_tts_reader::{book::Book, chapters, prep::Prep};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (t, path) = (Instant::now(), Path::new(&args[0]));
    let book = Book::open(path)?;
    println!("{}: строк {}, подготовлен: {}, заголовков FB2: {}, {:.2?}", args[0], book.lines.len(), book.prepared(), book.titles.len(), t.elapsed());
    let source = book.source();
    let prep = Prep::open(Path::new("."))?;
    let ready = prep.run(&source, &|_, _| true).unwrap();
    println!("подготовка: {:.2?}", t.elapsed());
    if let Some(file) = args.get(1) {
        let r: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
        println!("исходный текст: {}", source.replace('\u{a0}', " ").trim_end() == r["raw"].as_str().unwrap().trim_end());
        println!("готовый текст: {}", ready == r["final"].as_str().unwrap());
        for (at, name) in chapters::find(&ready, &[]) {
            println!("CH {} {name}", ready[..at].chars().count());
        }
    } else {
        println!("{:?}", chapters::save(path, &source, &ready, &prep.titles(&book.titles))?);
    }
    Ok(())
}
