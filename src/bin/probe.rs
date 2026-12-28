//! Проба движка без окна: озвучивает строки текстового файла, по одной фразе на строку.
use anyhow::{Context, Result, bail};
use pocket_tts_reader::{
    audio::{RATE, write_wav},
    engine::{Engine, Precision},
    text::stressed,
};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

const USAGE: &str = "pocket-tts-reader --model ПАПКА --voice ГОЛОС.wav --text ФРАЗЫ.txt --out ЗВУК.wav
    [--precision int8|mixed|full] [--temp 0.6] [--threads 4] [--seed 1] [--runtime runtime/onnxruntime.dll]";

fn main() -> Result<()> {
    let (mut model, mut voice, mut text, mut out) = (None, None, None, None);
    let mut runtime = PathBuf::from("runtime/onnxruntime.dll");
    let (mut precision, mut temperature, mut threads, mut seed) = (Precision::Int8, 0.6f32, 4usize, 1u64);
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let name = arg.to_string_lossy().into_owned();
        let value = args.next().with_context(|| format!("Нет значения у {name}\n{USAGE}"))?;
        let number = value.to_string_lossy();
        match name.as_str() {
            "--model" => model = Some(PathBuf::from(value)),
            "--voice" => voice = Some(PathBuf::from(value)),
            "--text" => text = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--runtime" => runtime = value.into(),
            "--precision" => {
                precision = match &*number {
                    "int8" => Precision::Int8,
                    "mixed" => Precision::Mixed,
                    "full" => Precision::Full,
                    _ => bail!("Неизвестная точность {number}\n{USAGE}"),
                }
            }
            "--temp" => temperature = number.parse()?,
            "--threads" => threads = number.parse()?,
            "--seed" => seed = number.parse()?,
            _ => bail!("Неизвестный ключ {name}\n{USAGE}"),
        }
    }
    let (Some(model), Some(voice), Some(text), Some(out)) = (model, voice, text, out) else { bail!(USAGE) };
    let source = std::fs::read_to_string(&text).with_context(|| format!("Не читается {}", text.display()))?;

    let clock = Instant::now();
    let engine = Engine::load(&runtime, &model, precision, threads)?;
    println!("Модель загружена за {:.1} с", clock.elapsed().as_secs_f32());
    let clock = Instant::now();
    let voice = engine.voice(&voice)?;
    println!("Голос готов за {:.1} с", clock.elapsed().as_secs_f32());

    let stop = AtomicBool::new(false);
    let mut sound = Vec::new();
    let (mut spent, mut spoken) = (0.0, 0.0);
    for line in source.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty()) {
        let clock = Instant::now();
        let Some(speech) = engine.speak(&voice, &stressed(line), temperature, seed, &stop)? else { break };
        let (time, length) = (clock.elapsed().as_secs_f32(), speech.samples.len() as f32 / RATE as f32);
        println!("{length:5.2} с звука за {time:5.2} с{}  {line}", if speech.truncated { "  БЕЗ КОНЦА" } else { "" });
        spent += time;
        spoken += length;
        if !sound.is_empty() {
            sound.resize(sound.len() + RATE as usize / 4, 0.0);
        }
        sound.extend(speech.samples);
    }
    if sound.is_empty() {
        bail!("В файле нет фраз: {}", text.display());
    }
    println!("Итого {spoken:.1} с звука за {spent:.1} с: {:.2}× реального времени", spoken / spent);
    write_wav(&out, &sound)
}
