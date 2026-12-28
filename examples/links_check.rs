//! Связь экрана с голосом на целой книге: `links_check <книга>… [--all]`. Готовит, сохраняет главы во временную папку,
//! открывает их и сверяет каждую фразу. Папку удаляет.
use std::{path::Path, time::Instant};

use pocket_tts_reader::{book::Book, chapters, plan, prep::Prep, record, text};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limit = if args.iter().any(|a| a == "--all") { usize::MAX } else { 12 };
    let prep = Prep::open(Path::new("."))?;
    for path in args.iter().filter(|a| !a.starts_with("--")) {
        let book = Book::open(Path::new(path))?;
        let source = book.source();
        let ready = prep.run(&source, &|_, _| true).unwrap();
        let temp = std::env::temp_dir().join(format!("links_check_{}", std::process::id()));
        std::fs::create_dir_all(&temp)?;
        let t = Instant::now();
        let done = chapters::save(&temp.join("Книга.txt"), &source, &ready, &prep.titles(&book.titles))?;
        let saved = t.elapsed();
        let files = record::chapters(&done.folder);
        let whole: String = files.iter().filter_map(|f| std::fs::read_to_string(done.folder.join("оригинал").join(f.file_name()?)).ok()).collect();
        let (mut shown, mut phrases, mut lost, mut edges, mut odd, mut back, mut slow) = (0, 0, 0, 0, Vec::new(), 0, 0.0f32);
        for file in &files {
            let t = Instant::now();
            let chapter = Book::open(file)?;
            slow = slow.max(t.elapsed().as_secs_f32());
            shown += chapter.original() as usize;
            let (voice, mut at) = chapter.text_from((0, 0));
            let mut previous = (0, 0);
            for unit in plan::units(&voice) {
                let next = at + text::letters(&unit.text);
                if next == at { continue; }
                phrases += 1;
                let Some((line, a, b)) = chapter.span(at, next) else { lost += 1; at = next; continue };
                let chars: Vec<char> = chapter.lines[line].chars().collect();
                let seen: String = chars[a..b].iter().collect();
                // Начало и конец фразы на экране должны быть теми же словами, если это не числа и не латиница.
                let words = |s: &str| s.to_lowercase().replace('ё', "е").split(|c: char| !text::is_letter(c)).filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
                let (want, got) = (words(&text::plain(&unit.text)), words(&seen));
                edges += (want.first() != got.first() || want.last() != got.last()) as usize;
                let (_, base) = chapter.text_from((line, a));
                if (line, a) < previous || base != at {
                    odd.push(format!("{}\n      голос {}\n      экран {seen}", file.file_name().unwrap().to_string_lossy(), text::plain(&unit.text)));
                }
                // Щелчок в начало фразы на экране должен начать чтение с неё же.
                back += (base != at) as usize;
                at = next;
                previous = (line, b);
            }
        }
        println!("== {path}\n  глав {}, с исходным текстом {shown}, исходный текст цел: {}, сохранение {saved:.2?}, открытие до {slow:.3} с", files.len(), whole == source);
        println!("  фраз {phrases}, потеряно {lost}, другие слова на краях {edges}, щелчок попадает в другое место {back}, спорных {}", odd.len());
        odd.iter().take(limit).for_each(|o| println!("    {o}"));
        std::fs::remove_dir_all(&temp)?;
    }
    Ok(())
}
