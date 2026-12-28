//! Чтение главы в реальном времени без звука: play_check ГЛАВА.txt СЕКУНДЫ ЗВУК.wav
use pocket_tts_reader::{audio, book::Book, engine::Precision, reader::*};
use std::{path::Path, time::{Duration, Instant}};
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let book = Book::open(Path::new(&args[1]))?;
    let voice = std::fs::read_dir("voices")?.flatten().next().unwrap().path();
    let mut setup = Setup { model: "custom_models/Shtorm_PocketTTS_RU_v2_fast".into(), voice, precision: Precision::Full };
    let new = |silent| Reader::new("runtime/onnxruntime.dll".into(), "custom_speech.txt".into(), silent);
    let mut reader = new(true);
    let (text, base) = book.text_from((0, 0));
    reader.start(setup.clone(), text, base)?;
    let (begin, mut sound, mut at, mut first, mut gaps, mut last, mut changed) = (Instant::now(), vec![], 0, None, 0.0, None, 0);
    while begin.elapsed().as_secs_f32() < args[2].parse()? {
        std::thread::sleep(Duration::from_millis(20));
        let due = (begin.elapsed().as_secs_f32() * audio::RATE as f32) as usize;
        sound.extend(reader.pull(due - at));
        at = due;
        let (view, time) = (reader.view(), begin.elapsed().as_secs_f32());
        if view.status == Status::Playing { first.get_or_insert(time); }
        else if first.is_some() { gaps += 0.02; }
        if view.letters != last && view.letters.is_some() {
            if let (Some((_, b)), Some((a, _))) = (last, view.letters) { if a != b { println!("  РАЗРЫВ ТЕКСТА {b} → {a}"); } }
            last = view.letters;
            let place = last.and_then(|(a, b)| book.span(a, b)).map(|(l, a, b)| book.lines[l].chars().skip(a).take(b - a).collect::<String>());
            println!("{time:5.1} с {:?} {}", view.number.unwrap(), place.unwrap_or("НЕ НАЙДЕНА".into()));
        }
        if changed == 0 && time > 20.0 { changed = 1; println!("— быстрое качество"); setup.precision = Precision::Mixed; reader.change(setup.clone()); }
        if changed == 1 && time > 40.0 { changed = 2; println!("— полное качество"); setup.precision = Precision::Full; reader.change(setup.clone()); }
        match reader.poll() { Some(Event::Finished) => { println!("конец"); break; } Some(Event::Failed(e)) => anyhow::bail!(e), None => {} }
    }
    println!("первый звук через {:.1} с, перерывы {gaps:.1} с", first.unwrap_or(-1.0));
    audio::write_wav(Path::new(&args[3]), &sound)?;
    // Настоящее устройство: сразу на паузе, поэтому звучит только тишина.
    let mut real = new(false);
    real.start(setup, "Проба.".into(), 0)?;
    real.toggle_pause();
    std::thread::sleep(Duration::from_millis(1500));
    println!("звуковая карта открылась, состояние {:?}, проиграно {} с", real.view().status, real.view().played);
    Ok(())
}
