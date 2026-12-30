//! Запись без окна: record_check ПАПКА full|fast ОСТАНОВИТЬ_ЧЕРЕЗ_С ГЛАВА.txt…
use pocket_tts_reader::{engine::Precision, reader::*, record::{Item, Source}};
use std::time::{Duration, Instant};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let voice = std::fs::read_dir("voices").unwrap().flatten().next().unwrap().path();
    let precision = if args[1] == "full" { Precision::Full } else { Precision::Mixed };
    let mut reader = Reader::new("runtime/onnxruntime.dll".into(), "custom_speech.txt".into(), true);
    let setup = Setup { model: "custom_models/Shtorm_PocketTTS_RU_v2_fast".into(), voice, precision };
    let begin = Instant::now();
    reader.record(setup, Work::Chapters(args[3..].iter().map(|a| Item { name: std::path::Path::new(a).file_stem().unwrap().to_string_lossy().into(), source: Source::File(a.into()) }).collect()), args[0].clone().into());
    let mut tick = 0;
    let report = loop {
        std::thread::sleep(Duration::from_millis(100));
        if begin.elapsed().as_secs() >= args[2].parse().unwrap() { reader.stop_recording(); }
        if begin.elapsed().as_secs() / 10 > tick {
            tick += 1;
            let p = reader.recording();
            println!("{} с: {:?} {} {:.0}% осталось {:?}", tick * 10, p.number, p.chapter, p.share() * 100.0, p.left());
        }
        if let Some(report) = reader.take_report() { break report; }
    };
    println!("за {:.1} с: записано {}, остановлено {}, ошибки {:?}", begin.elapsed().as_secs_f32(), report.written, report.stopped, report.problems);
}
