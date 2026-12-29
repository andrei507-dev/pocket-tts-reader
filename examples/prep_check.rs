//! Сверка подготовки с эталоном прежней программы: `prep_check <эталон.json>… [--all]`.
use std::{path::Path, sync::Mutex, time::Instant};

use pocket_tts_reader::prep::{Prep, marks, numbers::Numbers, tidy};
use serde_json::Value;

/// Первое отличие с соседним текстом.
fn difference(got: &str, want: &str) -> String {
    let at = got.chars().zip(want.chars()).take_while(|(a, b)| a == b).count();
    let cut = |s: &str| s.chars().skip(at.saturating_sub(40)).take(90).collect::<String>().replace('\n', "⏎");
    format!("  вышло  {}\n  эталон {}", cut(got), cut(want))
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = if args.iter().any(|a| a == "--all") { 1000 } else { 6 };
    let t = Instant::now();
    let p = Prep::open(Path::new("."))?;
    println!("загрузка {:.2?}", t.elapsed());
    let numbers = Numbers { morph: &p.morph };
    type Step<'a> = (&'a str, usize, Box<dyn Fn(&str, usize) -> String + Sync + 'a>);
    for file in args.iter().filter(|a| !a.starts_with("--")) {
        let r: Value = serde_json::from_slice(&std::fs::read(file)?)?;
        let chunks: Vec<Vec<String>> = serde_json::from_value(r["chunks"].clone())?;
        let mut names = std::collections::HashMap::new();
        for (i, c) in chunks.iter().enumerate() {
            marks::capitalized(&c[1]).into_iter().for_each(|w| { names.entry(w).or_insert(i); });
        }
        let decided = &p.swaps.decided;
        let guesses = Mutex::new(vec![Vec::new(); chunks.len()]);
        // Номер ступени — где в эталоне её вход; выход лежит следом.
        let steps: Vec<Step> = vec![
            ("пометы", 0, Box::new(|t, _| marks::book_marks(t))),
            ("авторские ударения", 1, Box::new(|t, _| marks::author_stress(t))),
            ("буквы-двойники", 2, Box::new(|t, _| marks::fix_mixed(t))),
            ("фразы", 3, Box::new(|t, _| p.swaps.run(t))),
            ("имена с ё", 4, Box::new(|t, _| marks::names_yo(t, &decided.find(t), &p.morph))),
            ("числа", 5, Box::new(|t, _| numbers.run(t))),
            ("латиница", 6, Box::new(|t, _| p.latin.run(t))),
            ("регистр", 7, Box::new(|t, _| tidy::letter_case(t))),
            ("ё", 8, Box::new(|t, _| p.yo.run(t, &decided.find(t), &p.morph, &p.stress.accent))),
            ("ударения", 9, Box::new(|t, i| {
                let (t, g) = p.stress.run(t, decided, &|w| names.get(w).is_some_and(|at| *at <= i), &p.morph);
                guesses.lock().unwrap()[i] = g;
                t
            })),
            ("очистка", 10, Box::new(|t, _| tidy::clean(t))),
        ];
        println!("== {file}: кусков {}", chunks.len());
        println!("номера глав: {}", marks::number_chapters(r["raw"].as_str().unwrap()) == r["numbered"].as_str().unwrap());
        for (name, from, run) in &steps {
            let t = Instant::now();
            let part = chunks.len().div_ceil(6);
            let got: Vec<String> = std::thread::scope(|s| {
                let parts: Vec<_> = chunks.chunks(part).enumerate()
                    .map(|(k, list)| s.spawn(move || list.iter().enumerate().map(|(i, c)| run(&c[*from], k * part + i)).collect::<Vec<_>>()))
                    .collect();
                parts.into_iter().flat_map(|h| h.join().unwrap()).collect()
            });
            let bad: Vec<_> = got.iter().zip(&chunks).filter(|(g, c)| **g != c[from + 1]).collect();
            bad.iter().take(show).for_each(|(g, c)| println!("{}", difference(g, &c[from + 1])));
            println!("{name}: иначе {}, {:.2?}", bad.len(), t.elapsed());
        }
        let want: Vec<String> = serde_json::from_value(r["guesses"].clone())?;
        let got = guesses.lock().unwrap().concat();
        println!("угаданные имена: {} ({} и {})", got == want, got.len(), want.len());
        let t = Instant::now();
        let whole = p.run(r["raw"].as_str().unwrap(), &|_, _| true).unwrap();
        let want = r["final"].as_str().unwrap();
        println!("вся книга: {}, {:.2?}", whole == want, t.elapsed());
        if whole != want {
            println!("{}", difference(&whole, want));
        }
    }
    Ok(())
}
