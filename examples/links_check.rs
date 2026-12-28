//! Книга целиком: `links_check <книга>… [--all]`. Готовит и сверяет каждую фразу каждой главы: место на экране,
//! щелчок в её начало, текст глав для записи.
use std::{path::Path, time::Instant};

use pocket_tts_reader::{book::Book, chapters::Ready, plan, prep::Prep, text};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limit = if args.iter().any(|a| a == "--all") { usize::MAX } else { 12 };
    let prep = Prep::open(Path::new("."))?;
    for path in args.iter().filter(|a| !a.starts_with("--")) {
        let path = Path::new(path);
        let opened = Book::open(path)?;
        let source = opened.source();
        let ready = Ready::make(&prep, path, &source, &opened.titles, &|_, _| true).unwrap();
        let t = Instant::now();
        let book = Book::whole(path, &source, &ready, opened.titles.clone())?;
        let time = t.elapsed();
        let texts: Vec<_> = (0..book.chapters.len()).map(|i| book.chapter_text(i)).collect();
        let whole = texts.iter().map(|t| t.0.trim_end()).collect::<Vec<_>>().join("\n");
        let squeeze = |t: &str| t.lines().filter(|l| !l.is_empty()).map(|l| format!("{l}\n")).collect::<String>();
        let (mut phrases, mut lost, mut edges, mut odd, mut wrong, mut at, mut previous) = (0, 0, 0, Vec::new(), 0, 0, (0, 0));
        for (index, (voice, base)) in texts.iter().enumerate() {
            // Начало главы на экране: щелчок туда читает эту же главу.
            wrong += (*base != at || book.chapter_of(*base) != index || book.chapter_at(book.chapters[index].place) != index) as usize;
            for unit in plan::units(voice) {
                let next = at + text::letters(&unit.text);
                if next == at { continue; }
                phrases += 1;
                let Some((line, a, b)) = book.span(at, next) else { lost += 1; at = next; continue };
                let seen: String = book.lines[line].chars().skip(a).take(b - a).collect();
                let words = |s: &str| s.to_lowercase().replace('ё', "е").split(|c: char| !text::is_letter(c)).filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
                let (want, got) = (words(&text::plain(&unit.text)), words(&seen));
                edges += (want.first() != got.first() || want.last() != got.last()) as usize;
                // Поиск места в большой книге небыстрый: щелчок проверяем у каждой седьмой фразы и в начале глав.
                let click = if phrases % 7 == 0 || next - base < 200 { book.text_from((line, a)).1 } else { at };
                if (line, a) < previous || click != at {
                    odd.push(format!("{}\n      голос {}\n      экран {seen}", book.chapters[index].name, text::plain(&unit.text)));
                }
                at = next;
                previous = (line, b);
            }
        }
        println!("== {}\n  глав {}, не на месте {wrong}, текст глав цел: {}, связь {time:.2?}", path.display(), texts.len(), squeeze(&whole) == squeeze(&ready.text));
        println!("  экран как в книге: {}, фраз {phrases}, потеряно {lost}, другие слова на краях {edges}, спорных {}", book.lines == opened.lines, odd.len());
        odd.iter().take(limit).for_each(|o| println!("    {o}"));
    }
    Ok(())
}
