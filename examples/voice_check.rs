//! «Создать голос» без окна: voice_check ПАПКА_ДЛЯ_ОБРАЗЦОВ СКОЛЬКО ЗАПИСЬ…
use pocket_tts_reader::{audio, voice::*};
use std::{path::Path, time::Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for path in &args[2..] {
        let clock = Instant::now();
        let path = Path::new(path);
        let name = path.file_stem().unwrap().to_string_lossy();
        let recording = match Recording::open(path) {
            Ok(recording) => recording,
            Err(error) => {
                println!("{name}: {error:#}");
                continue;
            }
        };
        println!("{name}: вариантов {}, {:.1} с", recording.pieces.len(), clock.elapsed().as_secs_f32());
        for (i, piece) in recording.pieces.iter().take(args[1].parse().unwrap()).enumerate() {
            let clock = Instant::now();
            let wav = recording.make(piece);
            audio::write_voice(&Path::new(&args[0]).join(format!("{name} {}.wav", i + 1)), &wav, RATE).unwrap();
            println!("  {piece:?} {:.1} с {:?}", clock.elapsed().as_secs_f32(), recording.warnings(piece));
        }
    }
}
