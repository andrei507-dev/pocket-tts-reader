//! Сверка ударений с эталоном прежней программы: `stress_check <ref.json> <silero_ru.json>`.
use std::{collections::HashMap, path::Path, time::Instant};

use pocket_tts_reader::silero::{Marked, Silero};
use serde_json::Value;

fn top(x: &[f32]) -> usize {
    (0..x.len()).max_by(|a, b| x[*a].total_cmp(&x[*b])).unwrap()
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let r: Value = serde_json::from_slice(&std::fs::read(&args[1])?)?;
    let d: Value = serde_json::from_slice(&std::fs::read(&args[2])?)?;
    let pad = d["bert"]["pad"].as_u64().unwrap() as usize;
    let t = Instant::now();
    let s = Silero::open(Path::new("data/stress"))?;
    println!("загрузка {:.2?}", t.elapsed());
    let words: HashMap<String, (Vec<f32>, Vec<f32>)> = serde_json::from_value(r["words"].clone())?;
    let (t, mut wrong, mut diff) = (Instant::now(), 0, 0f32);
    for (w, (a, b)) in &words {
        let (x, y) = s.accent(w);
        wrong += (top(a) != top(&x) || (a[top(a)] > 0.5) != (x[top(&x)] > 0.5)
            || top(b) != top(&y) || (b[top(b)] > 0.5) != (y[top(&y)] > 0.5)) as usize;
        for (p, q) in a.iter().zip(&x).chain(b.iter().zip(&y)) {
            diff = diff.max((p - q).abs());
        }
    }
    println!("слов {}, иначе {wrong}, наибольшая разница {diff:.1e}, {:.2?}", words.len(), t.elapsed());
    let homos: Vec<(Vec<Vec<usize>>, Vec<usize>, Vec<usize>, Vec<f32>)> = serde_json::from_value(r["homos"].clone())?;
    let (t, mut n, mut wrong, mut diff) = (Instant::now(), 0, 0, 0f32);
    for (ids, st, en, want) in homos {
        let batch: Vec<Marked> = ids.into_iter().zip(st).zip(en).map(|((ids, start), end)| Marked { ids, start, end }).collect();
        for (p, q) in s.homographs(&batch, pad).iter().zip(&want) {
            n += 1;
            wrong += ((*p > 0.5) != (*q > 0.5)) as usize;
            diff = diff.max((p - q).abs());
        }
    }
    println!("омографов {n}, иначе {wrong}, наибольшая разница {diff:.1e}, {:.2?}", t.elapsed());
    Ok(())
}
