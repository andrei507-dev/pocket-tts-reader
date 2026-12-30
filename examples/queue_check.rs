//! Очередь книг без окна: queue_check ПАПКА_ЗАПИСЕЙ full|fast ОСТАНОВИТЬ_ЧЕРЕЗ_С КНИГА…
use pocket_tts_reader::{engine::Precision, reader::*, record::Task};
use std::{path::Path, time::{Duration, Instant}};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let voice = std::fs::read_dir("voices").unwrap().flatten().next().unwrap().path();
    let precision = if args[1] == "full" { Precision::Full } else { Precision::Mixed };
    let mut reader = Reader::new("runtime/onnxruntime.dll".into(), "custom_speech.txt".into(), true);
    let setup = Setup { model: "custom_models/Shtorm_PocketTTS_RU_v2_fast".into(), voice, precision };
    let books = args[3..].iter().map(|a| Task { path: a.into(), name: a.clone(), folder: Path::new("Полка").join(Path::new(a).file_stem().unwrap()), letters: 500 });
    let begin = Instant::now();
    reader.record(setup, Work::Books(books.collect(), std::env::current_dir().unwrap()), args[0].clone().into());
    let mut last = String::new();
    let report = loop {
        std::thread::sleep(Duration::from_millis(50));
        if begin.elapsed().as_secs_f32() >= args[2].parse().unwrap() { reader.stop_recording(); }
        let p = reader.recording();
        let now = format!("{:?} {:?} {}", p.book, p.number, p.chapter);
        if now != last {
            println!("{:5.1} с  {:3.0}%  {now}", begin.elapsed().as_secs_f32(), p.share() * 100.0);
            last = now;
        }
        if let Some(report) = reader.take_report() { break report; }
    };
    println!("за {:.1} с: записано {}, остановлено {}, прервано {}, букв/с {:.1}\nкниги {:#?}\nошибки {:#?}", begin.elapsed().as_secs_f32(), report.written, report.stopped, report.broken, report.pace, report.books, report.problems);
}
