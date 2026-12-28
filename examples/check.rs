//! Сверка с эталоном PyTorch: check ПАПКА_МОДЕЛИ ГОЛОС ПАПКА_ЭТАЛОНА
use pocket_tts_reader::{audio, engine::*};
use std::{path::Path, sync::atomic::AtomicBool};

fn floats(path: &Path) -> Vec<f32> {
    std::fs::read(path).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

fn compare(name: &str, ours: &[f32], reference: &[f32]) {
    let noise: f64 = ours.iter().zip(reference).map(|(a, b)| f64::from(a - b).powi(2)).sum();
    let signal: f64 = reference.iter().map(|b| f64::from(*b).powi(2)).sum();
    println!("{name}: длина {} / {}, отличие {:.1} дБ", ours.len(), reference.len(), 10.0 * (noise / signal).log10());
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (model, voice, folder) = (Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3]));
    compare("голос", &audio::load_voice(voice)?, &floats(&folder.join("voice.f32")));
    for precision in [Precision::Full, Precision::Int8] {
        let engine = Engine::load(Path::new("runtime/onnxruntime.dll"), model, precision, 4)?;
        if precision == Precision::Full {
            let (mut total, mut wrong) = (0, 0);
            for line in std::fs::read_to_string(folder.join("tok.txt"))?.lines() {
                let (text, ids) = line.rsplit_once('\t').unwrap();
                let ids: Vec<u32> = ids.split(' ').map(|v| v.parse().unwrap()).collect();
                total += 1;
                let ours = engine.tokenizer().encode(text);
                if ours != ids {
                    wrong += 1;
                    if wrong < 6 { println!("  расходится: {text}\n  {ours:?}\n  {ids:?}"); }
                }
            }
            println!("токены: строк {total}, расходятся {wrong}");
        }
        let state = engine.voice(voice)?;
        for (i, line) in std::fs::read_to_string(folder.join("ref.txt"))?.lines().enumerate() {
            let speech = engine.speak(&state, line, 0.0, 1, &AtomicBool::new(false))?.unwrap();
            compare(&format!("{precision:?} фраза {i}"), &speech.samples, &floats(&folder.join(format!("ref{i}.f32"))));
        }
    }
    Ok(())
}
