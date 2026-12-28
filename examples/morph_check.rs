//! Сверка разбора слов с pymorphy3: `morph_check <эталон.json>…`
use std::{path::Path, time::Instant};

use pocket_tts_reader::prep::morph::Morph;
use serde_json::Value;

fn main() -> anyhow::Result<()> {
    let m = Morph::open(Path::new("data/morph"))?;
    for file in std::env::args().skip(1) {
        let r: Value = serde_json::from_slice(&std::fs::read(&file)?)?;
        let (t, mut n, mut bad) = (Instant::now(), 0, 0);
        for (word, want) in r["morph"].as_object().unwrap() {
            n += 1;
            let got = m.parse(word);
            let same = m.known(word) == want[0].as_bool().unwrap()
                && got.len() == want[1].as_array().unwrap().len()
                && got.iter().zip(want[1].as_array().unwrap()).all(|(g, w)| {
                    g.word == w[0].as_str().unwrap() && m.tag_text(g.tag) == w[1].as_str().unwrap()
                        && g.normal == w[2].as_str().unwrap() && (g.score - w[3].as_f64().unwrap()).abs() < 1e-9
                });
            let forms: Vec<String> = m.forms(&got[0]).into_iter().map(|f| f.0).collect();
            let forms_same = !want[0].as_bool().unwrap() || Value::from(forms.clone()) == want[2];
            if !same || !forms_same {
                bad += 1;
                if bad <= 6 {
                    println!("{word}: {:?}\n   эталон {}", got.iter().map(|g| (&g.word, m.tag_text(g.tag), &g.normal, g.score)).collect::<Vec<_>>(), want[1]);
                }
            }
        }
        println!("{file}: слов {n}, иначе {bad}, {:.2?}", t.elapsed());
    }
    Ok(())
}
