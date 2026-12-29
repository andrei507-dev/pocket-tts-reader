//! Поиск глав на многих книгах: `chapters_check <список.txt> <итог.jsonl> [full]`.
//! Без `full` — по исходному тексту, без подготовки: быстро. Книги только читаются.
use std::{io::Write, path::Path, sync::Mutex, sync::atomic::{AtomicUsize, Ordering}, time::Instant};

use pocket_tts_reader::{book::Book, chapters, fb2, outline, prep::{Prep, marks}};

fn hash(text: &str) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(text, &mut h);
    std::hash::Hasher::finish(&h)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = std::fs::read_to_string(&args[0])?;
    let paths: Vec<&str> = list.lines().filter(|l| !l.is_empty()).collect();
    let prep = args.get(2).map(|_| Prep::open(Path::new("."))).transpose()?;
    let (out, next) = (Mutex::new(std::fs::File::create(&args[1])?), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..if prep.is_some() { 2 } else { 6 } {
            s.spawn(|| while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                let t = Instant::now();
                let work = || -> anyhow::Result<serde_json::Value> {
                    let (text, names, titles) = match &prep {
                        Some(prep) => {
                            let book = Book::open(Path::new(path))?;
                            let text = prep.run(&book.source(), &|_, _| true).unwrap();
                            (text, prep.titles(&book.titles), book.titles)
                        }
                        None => {
                            let book = fb2::read(Path::new(path))?;
                            let titles = outline::titles(&book.text, &book.titles, &book.subtitles);
                            (marks::number_chapters(&book.text), titles.iter().map(|t| (t.clone(), t.clone())).collect(), titles)
                        }
                    };
                    let found = chapters::find(&text, &names);
                    let sized: Vec<_> = found.iter().enumerate().map(|(i, c)| {
                        let end = found.get(i + 1).map_or(text.len(), |n| n.0);
                        (text[c.0..end].chars().count(), &c.1)
                    }).collect();
                    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && l.chars().count() < 70).collect();
                    Ok(serde_json::json!({"chapters": sized, "titles": titles, "short": lines, "size": text.chars().count(), "hash": hash(&text)}))
                };
                let mut line = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("PANIC")))
                    .unwrap_or_else(|e| serde_json::json!({"error": format!("{e:#}")}));
                line["path"] = (*path).into();
                line["time"] = t.elapsed().as_secs_f32().into();
                writeln!(out.lock().unwrap(), "{line}").unwrap();
            });
        }
    });
    Ok(())
}
