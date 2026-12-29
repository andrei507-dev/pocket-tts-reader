//! «Создать голос»: лучший кусок длинной записи, доведённый до вида хорошего образца.
use crate::audio::{self, Pitch};
use anyhow::{Result, bail};
use std::{f32::consts::PI, path::Path};

pub const RATE: u32 = 48_000;
/// Сколько минут записи смотреть.
const MINUTES: usize = 15;
/// Кадры по 20 мс.
const FRAMES: usize = 50;
const BANDS: [f32; 14] = [100., 150., 220., 330., 480., 700., 1000., 1500., 2200., 3200., 4600., 6500., 9000., 11000.];
/// Тембр удачных образцов: дБ в этих полосах относительно среднего от 80 до 8000 Гц.
const TONE: [f32; 14] = [11.0, 10.2, 12.1, 11.7, 8.8, -2.9, 0.4, -3.8, -4.4, -6.0, -7.2, -12.4, -15.6, -20.3];
const LOUDNESS: f32 = -18.7;
const PEAK: f32 = 0.88;

/// Кусок записи от паузы до паузы, в кадрах.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    start: usize,
    end: usize,
    score: f32,
    /// Фон относительно речи, дБ.
    noise: f32,
}

impl Piece {
    /// Начало и длина в секундах.
    pub fn time(&self) -> (f32, f32) {
        (self.start as f32 / FRAMES as f32, (self.end - self.start) as f32 / FRAMES as f32)
    }
}

pub struct Recording {
    samples: Vec<f32>,
    rate: u32,
    /// От лучшего к худшему, друг с другом не пересекаются.
    pub pieces: Vec<Piece>,
    dull: bool,
}

impl Recording {
    pub fn open(path: &Path) -> Result<Self> {
        let (samples, rate) = audio::read_any(path, MINUTES * 60)?;
        Self::new(samples, rate)
    }

    fn new(mut samples: Vec<f32>, rate: u32) -> Result<Self> {
        if rate < 16_000 {
            bail!("Качество записи слишком низкое: {rate} Гц. Нужно от 24 000 Гц, лучше 44 100 или 48 000.");
        }
        if samples.len() < rate as usize * 5 {
            bail!("Запись слишком короткая. Нужно хотя бы 10 секунд речи, а лучше несколько минут: будет из чего выбрать.");
        }
        remove_rumble(&mut samples, rate);
        let db = levels(&samples, rate);
        let pitch = audio::pitch(&samples, rate);
        let pieces = pieces(&db, &pitch);
        let Some(best) = pieces.first() else {
            bail!("В записи не нашлось подходящего куска: 10–16 секунд речи с паузами в начале и в конце. Попробуйте другую запись, без музыки и шума.");
        };
        if best.noise > -20.0 {
            bail!("Запись слишком шумная: голос не отделяется от фона. Нужна чистая речь без музыки и шума.");
        }
        let mut recording = Self { samples, rate, pieces, dull: false };
        let tone = tone(&recording.cut(&recording.pieces[0]));
        // Верхов почти нет: телефонная запись или сильное сжатие.
        recording.dull = tone[11] < -45.0;
        Ok(recording)
    }

    /// Что в этом куске может испортить голос.
    pub fn warnings(&self, piece: &Piece) -> Vec<&'static str> {
        let mut found = Vec::new();
        if piece.noise > -35.0 {
            found.push("В записи слышен фон, голос может шуметь.");
        }
        if self.dull {
            found.push("В записи срезаны верха, голос может звучать глухо.");
        }
        if piece.time().1 < 9.5 {
            found.push("Речи мало: лучше всего 10–16 секунд.");
        }
        if self.rate <= 24_000 {
            found.push("Частота записи всего 24 кГц или ниже. Если это озвучка программой, а не живой человек, голос получится хуже.");
        }
        found
    }

    fn cut(&self, piece: &Piece) -> Vec<f32> {
        let frame = self.rate as usize / FRAMES;
        let from = (piece.start * frame).saturating_sub(self.rate as usize / 20);
        let to = (piece.end * frame + self.rate as usize * 8 / 100).min(self.samples.len());
        audio::resample(&self.samples[from..to], self.rate, RATE)
    }

    /// Готовый образец: 48 кГц, края на паузах, ровный тембр и громкость.
    pub fn make(&self, piece: &Piece) -> Vec<f32> {
        let mut wav = self.cut(piece);
        let edge = (RATE as usize / 25).min(wav.len() / 2);
        let length = wav.len();
        for i in 0..edge {
            let gain = i as f32 / edge as f32;
            wav[i] *= gain;
            wav[length - 1 - i] *= gain;
        }
        // Шумной записи верха поднимаем меньше: вместе с ними растёт и шипение.
        let most = if piece.noise > -35.0 { 5.0 } else { 9.0 };
        for _ in 0..2 {
            wav = equalize(&wav, &correction(&tone(&wav), most));
        }
        level(&mut wav);
        wav.resize(wav.len() + RATE as usize / 4, 0.0);
        wav
    }
}

/// Гул ниже 65 Гц.
fn remove_rumble(wav: &mut [f32], rate: u32) {
    for q in [0.541, 1.307] {
        let w = 2.0 * std::f64::consts::PI * 65.0 / f64::from(rate);
        let (alpha, cos) = (w.sin() / (2.0 * q), w.cos());
        let a0 = 1.0 + alpha;
        let (b0, b1, a1, a2) = ((1.0 + cos) / 2.0 / a0, -(1.0 + cos) / a0, -2.0 * cos / a0, (1.0 - alpha) / a0);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in wav.iter_mut() {
            let x = f64::from(*v);
            let y = b0 * x + b1 * x1 + b0 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            *v = y as f32;
        }
    }
}

fn levels(wav: &[f32], rate: u32) -> Vec<f32> {
    let frame = rate as usize / FRAMES;
    wav.chunks_exact(frame).map(|c| 10.0 * (c.iter().map(|v| v * v).sum::<f32>() / frame as f32 + 1e-12).log10()).collect()
}

fn percentile(values: &[f32], share: f32) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted.get(((sorted.len().max(1) - 1) as f32 * share) as usize).copied().unwrap_or(0.0)
}

/// Высота голоса и её размах в полутонах.
fn melody(pitch: &[Pitch]) -> Option<(f32, f32)> {
    let voiced: Vec<f32> = pitch.iter().flatten().copied().collect();
    if voiced.len() < 20 {
        return None;
    }
    let middle = percentile(&voiced, 0.5);
    let steps: Vec<f32> = voiced.iter().filter(|v| (middle / 1.7..middle * 1.7).contains(*v)).map(|v| 12.0 * (v / middle).log2()).collect();
    let mean = steps.iter().sum::<f32>() / steps.len() as f32;
    Some((middle, (steps.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / steps.len() as f32).sqrt()))
}

fn pieces(db: &[f32], pitch: &[Pitch]) -> Vec<Piece> {
    let speech = percentile(db, 0.9);
    let whole = melody(pitch).map_or(150.0, |m| m.0);
    // В длинной записи начало и конец — заставка, музыка, объявления.
    let margin = if db.len() > 120 * FRAMES { (db.len() / 10).min(45 * FRAMES) } else { 0 };
    for (quiet, shortest, least) in [(28.0, 20, 11 * FRAMES), (22.0, 12, 10 * FRAMES), (18.0, 8, 8 * FRAMES)] {
        let mut pauses = Vec::new();
        let mut from = 0;
        for i in 0..=db.len() {
            if i == db.len() || db[i] >= speech - quiet {
                // Край записи тоже граница, даже если тишины там нет.
                if i - from >= shortest || from == 0 || i == db.len() {
                    pauses.push((from, i));
                }
                from = i + 1;
            }
        }
        let mut found = Vec::new();
        for (n, first) in pauses.iter().enumerate() {
            let mut inside = 0;
            for last in &pauses[n + 1..] {
                let (start, end) = (first.1, last.0);
                if end - start > 31 * FRAMES / 2 {
                    break;
                }
                if end - start >= least && start >= margin && end + margin <= db.len()
                    && let Some(score) = judge(&db[start..end], &pitch[start.min(pitch.len())..end.min(pitch.len())], whole)
                {
                    let edges = (first.1 - first.0).min(FRAMES) + (last.1 - last.0).min(FRAMES);
                    let pause = if inside > 60 { 1.0 } else { 0.0 };
                    found.push(Piece { start, end, score: score.0 + edges as f32 / FRAMES as f32 - pause, noise: score.1 });
                }
                inside = inside.max(last.1 - last.0);
            }
        }
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut chosen: Vec<Piece> = Vec::new();
        for piece in found {
            if chosen.iter().all(|c| piece.start >= c.end || piece.end <= c.start) {
                chosen.push(piece);
            }
        }
        if !chosen.is_empty() {
            chosen.truncate(12);
            return chosen;
        }
    }
    // Короткая запись без пауз по краям: берём речь целиком.
    let loud = |v: &f32| *v > speech - 30.0;
    match (db.iter().position(loud), db.iter().rposition(loud)) {
        (Some(start), Some(end)) if (5 * FRAMES..=33 * FRAMES / 2).contains(&(end + 1 - start)) => {
            vec![Piece { start, end: end + 1, score: 0.0, noise: percentile(&db[start..=end], 0.03) - speech }]
        }
        _ => Vec::new(),
    }
}

/// Оценка куска и его фон. None — это не речь.
fn judge(db: &[f32], pitch: &[Pitch], whole: f32) -> Option<(f32, f32)> {
    let (middle, lively) = melody(pitch)?;
    let voiced = pitch.iter().flatten().count() as f32 / pitch.len() as f32;
    if voiced < 0.2 {
        return None;
    }
    let noise = percentile(db, 0.03) - percentile(db, 0.9);
    // Другой человек или сменный голос: половины куска на разной высоте.
    let (a, b) = pitch.split_at(pitch.len() / 2);
    let halves = melody(a).zip(melody(b)).map_or(0.0, |(a, b)| 12.0 * (a.0 / b.0).log2().abs());
    let away = 12.0 * (middle / whole).log2().abs();
    // Слишком большой размах — крик или игра на разные голоса.
    let score = lively.min(5.0) - (lively - 6.0).max(0.0) - 0.4 * (halves - 2.0).max(0.0) - 0.5 * (away - 1.0).max(0.0) - 0.1 * (noise + 45.0).max(0.0);
    Some((score, noise))
}

/// Преобразование Фурье на месте, длина — степень двойки.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        for k in 0..size / 2 {
            let (sin, cos) = (-2.0 * PI * k as f32 / size as f32).sin_cos();
            for a in (k..n).step_by(size) {
                let b = a + size / 2;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        size *= 2;
    }
}

/// Громкость полос относительно среднего от 80 до 8000 Гц, дБ.
fn tone(wav: &[f32]) -> [f32; 14] {
    const N: usize = 8192;
    let mut power = vec![1e-20f32; N / 2];
    for start in (0..wav.len().saturating_sub(N - 1)).step_by(N / 2) {
        let mut re: Vec<f32> = (0..N).map(|i| wav[start + i] * (0.5 - 0.5 * (2.0 * PI * i as f32 / N as f32).cos())).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        power.iter_mut().enumerate().for_each(|(i, p)| *p += re[i] * re[i] + im[i] * im[i]);
    }
    let mean = |from: f32, to: f32| {
        let bin = |f: f32| (f * N as f32 / RATE as f32).ceil() as usize;
        let part = &power[bin(from)..bin(to)];
        10.0 * (part.iter().sum::<f32>() / part.len() as f32).log10()
    };
    let all = mean(80.0, 8000.0);
    BANDS.map(|c| mean(c / 1.25, c * 1.25) - all)
}

/// Сколько прибавить в каждой полосе, чтобы приблизиться к удачному образцу.
fn correction(tone: &[f32; 14], most: f32) -> [f32; 14] {
    let raw: [f32; 14] = std::array::from_fn(|i| {
        // Ниже основного тона высокого голоса только гул: его не поднимаем.
        let most = if BANDS[i] < 250.0 { 1.0 } else { most };
        ((TONE[i] - tone[i]) * 0.75).clamp(-6.0, most)
    });
    let mut smooth: [f32; 14] = std::array::from_fn(|i| 0.25 * raw[i.saturating_sub(1)] + 0.5 * raw[i] + 0.25 * raw[(i + 1).min(13)]);
    smooth[12] = smooth[12].min(6.0);
    smooth[13] = smooth[13].min(smooth[12]);
    smooth
}

/// Фильтр без сдвига фазы с усилением `gains` дБ в полосах.
fn equalize(wav: &[f32], gains: &[f32; 14]) -> Vec<f32> {
    const N: usize = 4096;
    const HALF: usize = 1024;
    let gain = |f: f32| {
        let last = BANDS.len() - 1;
        let db = if f <= BANDS[0] {
            gains[0]
        } else if f >= BANDS[last] {
            gains[last] * ((RATE as f32 / 2.0 - f) / (RATE as f32 / 2.0 - BANDS[last])).max(0.0)
        } else {
            let i = BANDS.iter().rposition(|&b| b <= f).unwrap_or(0).min(last - 1);
            let share = (f / BANDS[i]).ln() / (BANDS[i + 1] / BANDS[i]).ln();
            gains[i] + (gains[i + 1] - gains[i]) * share
        };
        10f32.powf(db / 20.0)
    };
    let mut re: Vec<f32> = (0..N).map(|i| gain(i.min(N - i) as f32 * RATE as f32 / N as f32)).collect();
    fft(&mut re, &mut vec![0.0; N]);
    let filter: Vec<f32> = (0..=2 * HALF)
        .map(|i| {
            let window = 0.5 - 0.5 * (PI * i as f32 / HALF as f32).cos();
            re[(i + N - HALF) % N] / N as f32 * window
        })
        .collect();
    let mut padded = vec![0.0; HALF];
    padded.extend_from_slice(wav);
    padded.resize(wav.len() + 2 * HALF, 0.0);
    padded.windows(2 * HALF + 1).map(|w| dot(w, &filter)).collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0f32; 16];
    let (x, y) = (a.chunks_exact(16), b.chunks_exact(16));
    let rest: f32 = x.remainder().iter().zip(y.remainder()).map(|(a, b)| a * b).sum();
    for (x, y) in x.zip(y) {
        for i in 0..16 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// Одна громкость у всех образцов; пики прижимаются плавно, без искажений.
fn level(wav: &mut [f32]) {
    let reach = RATE as usize / 200;
    for _ in 0..3 {
        let mean = wav.iter().map(|v| f64::from(v * v)).sum::<f64>() / wav.len().max(1) as f64;
        let gain = 10f32.powf(LOUDNESS / 20.0) / (mean.sqrt() as f32).max(1e-6);
        wav.iter_mut().for_each(|v| *v *= gain);
        let need: Vec<f32> = wav.iter().map(|v| (PEAK / v.abs().max(1e-9)).min(1.0)).collect();
        // Наименьшее усиление в пределах 5 мс, затем среднее: к пику громкость подходит заранее.
        let mut queue = std::collections::VecDeque::new();
        let mut least = Vec::with_capacity(need.len());
        for i in 0..need.len() + reach {
            if let Some(&v) = need.get(i) {
                while queue.back().is_some_and(|&j: &usize| need[j] >= v) {
                    queue.pop_back();
                }
                queue.push_back(i);
            }
            if i >= reach {
                while queue.front().is_some_and(|&j| j + reach < i - reach) {
                    queue.pop_front();
                }
                least.push(need[*queue.front().unwrap()]);
            }
        }
        let mut sums = vec![0.0f64];
        least.iter().for_each(|v| sums.push(sums.last().unwrap() + f64::from(*v)));
        for (i, v) in wav.iter_mut().enumerate() {
            let (a, b) = (i.saturating_sub(reach / 2), (i + reach / 2 + 1).min(least.len()));
            *v *= ((sums[b] - sums[a]) / (b - a) as f64) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Похоже на речь: слоги с меняющейся высотой, паузы каждые четыре секунды.
    fn talk(seconds: usize, rate: u32, noise: f32) -> Vec<f32> {
        let (mut phase, mut seed) = (0.0f32, 1u32);
        (0..seconds * rate as usize)
            .map(|i| {
                let t = i as f32 / rate as f32;
                phase += (130.0 + 25.0 * (t * 2.1).sin()) / rate as f32;
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                let voice = (1..20).map(|k| (2.0 * PI * phase * k as f32).sin() / k as f32).sum::<f32>();
                let open = if t % 4.0 < 0.6 { 0.0 } else { 0.55 + 0.45 * (t * 25.0).sin() };
                0.1 * voice * open + noise * hiss
            })
            .collect()
    }

    #[test]
    fn piece_is_cut_on_pauses_and_brought_to_level() {
        let recording = Recording::new(talk(150, 44_100, 0.0001), 44_100).unwrap();
        assert!(recording.pieces.len() > 3, "{:?}", recording.pieces);
        for piece in &recording.pieces {
            let (start, length) = piece.time();
            assert!((10.0..=15.6).contains(&length) && start >= 14.0, "{piece:?}");
            assert!((start % 4.0 - 0.6).abs() < 0.1, "{piece:?}");
        }
        let wav = recording.make(&recording.pieces[0]);
        let seconds = wav.len() as f32 / RATE as f32;
        assert!((10.0..16.2).contains(&seconds), "{seconds}");
        let speech = &wav[..wav.len() - RATE as usize / 4];
        let loud = 10.0 * (speech.iter().map(|v| v * v).sum::<f32>() / speech.len() as f32).log10();
        assert!((loud - LOUDNESS).abs() < 0.6, "{loud}");
        assert!(wav.iter().all(|v| v.abs() < 0.95));
    }

    #[test]
    fn bad_recordings_are_refused() {
        assert!(Recording::new(talk(150, 44_100, 0.2), 44_100).is_err());
        assert!(Recording::new(talk(3, 44_100, 0.0), 44_100).is_err());
        assert!(Recording::new(talk(30, 8_000, 0.0), 8_000).is_err());
        assert!(Recording::new(vec![0.0; 44_100 * 60], 44_100).is_err());
    }

    #[test]
    fn short_recording_is_taken_whole() {
        let recording = Recording::new(talk(12, 48_000, 0.0001)[24_000..].to_vec(), 48_000).unwrap();
        assert!(recording.pieces[0].time().1 > 8.0, "{:?}", recording.pieces);
    }
}
