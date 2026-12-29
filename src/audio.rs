//! Чтение образца голоса и запись WAV.
use anyhow::{Context, Result, bail};
use std::{f64::consts::PI, path::Path};

pub const RATE: u32 = 24_000;

/// Образец голоса: моно 24 кГц, не длиннее 16 секунд, в конце ровно 80 мс тишины.
pub fn load_voice(path: &Path) -> Result<Vec<f32>> {
    let (samples, rate) = read_any(path, 600)?;
    if samples.is_empty() {
        bail!("Образец голоса пустой: {}", path.display());
    }
    Ok(end_on_pause(shorten(resample(&samples, rate, RATE))))
}

/// Моно любого WAV, FLAC, MP3 или OGG, не больше `seconds` от начала, и его частота.
pub fn read_any(path: &Path, seconds: usize) -> Result<(Vec<f32>, u32)> {
    use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        return read_wav(path, seconds);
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
        if mono.len() >= seconds * rate as usize {
            break;
        }
    }
    Ok((mono, rate))
}

fn read_wav(path: &Path, seconds: usize) -> Result<(Vec<f32>, u32)> {
    let mut wav = hound::WavReader::open(path).with_context(|| format!("Не открывается {}", path.display()))?;
    let spec = wav.spec();
    let most = seconds * spec.sample_rate as usize * spec.channels as usize;
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().take(most).collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().take(most).map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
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
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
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

/// Высота голоса в кадре 20 мс, Гц; None — не гласная.
pub type Pitch = Option<f32>;

pub fn pitch(wav: &[f32], rate: u32) -> Vec<Pitch> {
    const LOW: u32 = 8_000;
    const WINDOW: usize = 320;
    let low = resample(wav, rate, LOW);
    let energy: Vec<f32> = low.chunks_exact(LOW as usize / 50).map(|c| c.iter().map(|v| v * v).sum()).collect();
    let mut sorted = energy.clone();
    sorted.sort_by(f32::total_cmp);
    let loud = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0) * 0.03;
    energy
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            // Период от 20 до 115 отсчётов: 400–70 Гц.
            let part = low.get(i * LOW as usize / 50..).filter(|p| e > loud && p.len() >= WINDOW + 115)?;
            let same = |lag: usize| {
                let (a, b) = (&part[..WINDOW], &part[lag..lag + WINDOW]);
                let (mut ab, mut bb) = (0.0, 1e-9);
                for (x, y) in a.iter().zip(b) {
                    ab += x * y;
                    bb += y * y;
                }
                ab / bb.sqrt()
            };
            let own = part[..WINDOW].iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
            let found: Vec<f32> = (20..115).map(|lag| same(lag) / own).collect();
            let top = found.iter().copied().fold(0.0, f32::max);
            // Первый из почти лучших: иначе находится двойной период.
            let mut at = found.iter().position(|&v| v > top * 0.93)?;
            while at + 1 < found.len() && found[at + 1] > found[at] {
                at += 1;
            }
            (top > 0.55).then(|| LOW as f32 / (at + 20) as f32)
        })
        .collect()
}

/// Громкость кадров по 20 мс, дБ, и порог, ниже которого тишина.
fn loudness(wav: &[f32]) -> (Vec<f32>, f32) {
    let frame = RATE as usize / 50;
    let db: Vec<f32> = wav
        .chunks_exact(frame)
        .map(|c| 20.0 * ((c.iter().map(|v| v * v).sum::<f32>() / frame as f32).sqrt() + 1e-12).log10())
        .collect();
    let top = db.iter().copied().fold(f32::MIN, f32::max);
    (db, top - 35.0)
}

/// Длинный образец обрезается на самой долгой паузе между 10-й и 16-й секундой: с длинным чтение
/// медленнее, интонация беднее, а модель пропускает и сочиняет слова.
fn shorten(mut wav: Vec<f32>) -> Vec<f32> {
    const SECOND: usize = 50;
    let (db, quiet) = loudness(&wav);
    // Чуть длиннее 16 секунд — ещё не длинный.
    if db.iter().rposition(|&v| v > quiet).is_none_or(|last| last < 16 * SECOND + SECOND / 2) {
        return wav;
    }
    let part = &db[10 * SECOND..16 * SECOND];
    let (mut best, mut run) = ((0, 0), 0);
    for (i, &v) in part.iter().enumerate() {
        run = if v <= quiet { run + 1 } else { 0 };
        if run > best.0 {
            best = (run, i + 1 - run);
        }
    }
    // Пауз нет — самое тихое место.
    let start = if best.0 >= 5 { best.1 } else { (0..part.len()).min_by(|&a, &b| part[a].total_cmp(&part[b])).unwrap_or(0) };
    wav.truncate((10 * SECOND + start + 1) * (RATE as usize / SECOND));
    wav
}

/// Обрезает тишину в конце, смягчает последние 20 мс и добавляет 80 мс нулей:
/// с обрывом на речи модель продолжала бы чужую фразу.
fn end_on_pause(mut wav: Vec<f32>) -> Vec<f32> {
    let frame = RATE as usize / 50;
    let (db, quiet) = loudness(&wav);
    if let Some(last) = db.iter().rposition(|&v| v > quiet) {
        wav.truncate((last + 1) * frame);
        let start = wav.len() - frame;
        for (i, v) in wav[start..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / (frame - 1) as f32;
        }
        wav.resize(wav.len() + RATE as usize * 8 / 100, 0.0);
    }
    wav
}

/// Образец голоса: 24 бита.
pub fn write_voice(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut wav = hound::WavWriter::create(path, spec).with_context(|| format!("Не записывается {}", path.display()))?;
    for v in samples {
        wav.write_sample((v.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32)?;
    }
    Ok(wav.finalize()?)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// «Речь» из тона с тишиной в указанных местах, в секундах.
    fn speech(seconds: f32, pauses: &[(f32, f32)]) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                if pauses.iter().any(|&(a, b)| t >= a && t < b) { 0.0 } else { (t * 900.0).sin() * 0.3 }
            })
            .collect()
    }

    fn seconds(wav: &[f32]) -> f32 {
        wav.len() as f32 / RATE as f32
    }

    #[test]
    fn long_voice_is_cut_on_the_longest_pause() {
        let long = speech(33.0, &[(5.0, 6.0), (11.0, 11.2), (13.0, 13.5), (15.0, 15.2), (20.0, 21.0)]);
        assert!((seconds(&shorten(long)) - 13.0).abs() < 0.05);
        let solid = seconds(&shorten(speech(40.0, &[])));
        assert!((10.0..=16.1).contains(&solid), "{solid}");
    }

    #[test]
    fn usual_voice_is_left_alone() {
        for wav in [speech(11.4, &[(10.5, 10.8)]), speech(16.2, &[(12.0, 12.5)]), speech(19.0, &[(16.2, 19.0)]), Vec::new()] {
            assert!(shorten(wav.clone()) == wav);
        }
    }
}
