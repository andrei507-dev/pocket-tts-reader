//! Чтение образца голоса и запись WAV.
use anyhow::{Context, Result, bail};
use std::{f64::consts::PI, path::Path};

pub const RATE: u32 = 24_000;

/// Образец голоса: моно 24 кГц, в конце ровно 80 мс тишины.
pub fn load_voice(path: &Path) -> Result<Vec<f32>> {
    let (samples, rate) = read_any(path)?;
    if samples.is_empty() {
        bail!("Образец голоса пустой: {}", path.display());
    }
    Ok(end_on_pause(resample(&samples, rate, RATE)))
}

/// Моно любого WAV, FLAC, MP3 или OGG и его частота.
fn read_any(path: &Path) -> Result<(Vec<f32>, u32)> {
    use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        return read_wav(path);
    }
    let file = std::fs::File::open(path).with_context(|| format!("Не открывается {}", path.display()))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    path.extension().map(|e| hint.with_extension(&e.to_string_lossy()));
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .with_context(|| format!("Не звуковой файл: {}", path.display()))?
        .format;
    let track = format.default_track().context("В файле нет звука")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default())?;
    let (mut mono, mut rate) = (Vec::new(), 0);
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_)) => continue,
            Err(error) => return Err(error.into()),
        };
        rate = decoded.spec().rate;
        let channels = decoded.spec().channels.count();
        let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        buffer.copy_interleaved_ref(decoded);
        mono.extend(buffer.samples().chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
    }
    Ok((mono, rate))
}

fn read_wav(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut wav = hound::WavReader::open(path).with_context(|| format!("Не открывается {}", path.display()))?;
    let spec = wav.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let channels = spec.channels as usize;
    let mono = raw.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect();
    Ok((mono, spec.sample_rate))
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-17 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Смена частоты фильтром с окном Кайзера (β = 5), как scipy.signal.resample_poly.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return input.to_vec();
    }
    let divisor = gcd(from as usize, to as usize);
    let (up, down) = (to as usize / divisor, from as usize / divisor);
    let half = 10 * up.max(down);
    let cutoff = 1.0 / up.max(down) as f64;
    let mut filter: Vec<f64> = (0..=2 * half)
        .map(|i| {
            let x = i as f64 - half as f64;
            let sinc = if x == 0.0 { cutoff } else { (PI * cutoff * x).sin() / (PI * x) };
            sinc * bessel_i0(5.0 * (1.0 - (x / half as f64).powi(2)).max(0.0).sqrt())
        })
        .collect();
    let gain = up as f64 / filter.iter().sum::<f64>();
    filter.iter_mut().for_each(|v| *v *= gain);
    (0..(input.len() * up).div_ceil(down))
        .map(|n| {
            let center = n * down + half;
            let first = center.saturating_sub(2 * half).div_ceil(up);
            let last = (center / up).min(input.len() - 1);
            (first..=last).map(|i| f64::from(input[i]) * filter[center - i * up]).sum::<f64>() as f32
        })
        .collect()
}

/// Обрезает тишину в конце, смягчает последние 20 мс и добавляет 80 мс нулей:
/// с обрывом на речи модель продолжала бы чужую фразу.
fn end_on_pause(mut wav: Vec<f32>) -> Vec<f32> {
    let frame = RATE as usize / 50;
    let db: Vec<f32> = wav
        .chunks_exact(frame)
        .map(|c| 20.0 * ((c.iter().map(|v| v * v).sum::<f32>() / frame as f32).sqrt() + 1e-12).log10())
        .collect();
    let top = db.iter().copied().fold(f32::MIN, f32::max);
    if let Some(last) = db.iter().rposition(|&v| v > top - 35.0) {
        wav.truncate((last + 1) * frame);
        let start = wav.len() - frame;
        for (i, v) in wav[start..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / (frame - 1) as f32;
        }
        wav.resize(wav.len() + RATE as usize * 8 / 100, 0.0);
    }
    wav
}

pub fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(path, spec).with_context(|| format!("Не записывается {}", path.display()))?;
    for v in samples {
        wav.write_sample((v.clamp(-1.0, 1.0) * 32767.0).round() as i16)?;
    }
    Ok(wav.finalize()?)
}
