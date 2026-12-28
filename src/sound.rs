//! Обработка готовой фразы: лишняя тишина модели, края и пауза с тихим «воздухом» записи.
use crate::audio::RATE;

const LEAD: usize = RATE as usize * 4 / 100;
const TAIL: usize = RATE as usize * 12 / 100;

fn db(value: f64) -> f64 {
    20.0 * (value + 1e-9).log10()
}

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

/// Убирает затянутую тишину до и после речи. Возвращает звук и тихий хвост для заполнения паузы.
fn trim_room(samples: &[f32]) -> (&[f32], &[f32]) {
    let frame = RATE as usize / 100;
    let levels: Vec<f64> = samples.chunks_exact(frame).map(rms).collect();
    if levels.len() < 10 {
        return (samples, &[]);
    }
    let top = levels.iter().copied().fold(0.0, f64::max);
    let voiced = |&level: &f64| db(level) - db(top) > -45.0;
    let first = levels.iter().position(voiced).unwrap_or(0);
    let last = levels.iter().rposition(voiced).unwrap_or(levels.len() - 1);
    let start = (first * frame).saturating_sub(LEAD);
    let end = ((last + 1) * frame + TAIL).min(samples.len());
    let quiet = &samples[end + (samples.len() - end) / 3..];
    let air = quiet.len() * 20 >= RATE as usize && db(rms(quiet)) < db(top) - 50.0;
    (&samples[start..end], if air { quiet } else { &[] })
}

/// Готовая фраза с паузой после неё. `before` — пауза перед фразой, мс.
pub fn finish(samples: Vec<f32>, before: u32, pause: u32) -> Vec<f32> {
    let (speech, air) = trim_room(&samples);
    let mut out = speech.to_vec();
    // Стыки с паузой сглаживаются за 4 мс.
    let width = (RATE as usize * 4 / 1000).min(out.len());
    let fade = |i: usize| 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / (width.max(2) - 1) as f32).cos();
    if before > 0 {
        out[..width].iter_mut().enumerate().for_each(|(i, v)| *v *= fade(i));
    }
    if pause > 0 {
        out.iter_mut().rev().take(width).enumerate().for_each(|(i, v)| *v *= fade(i));
    }
    let silence = RATE as usize * pause as usize / 1000;
    if air.is_empty() {
        out.resize(out.len() + silence, 0.0);
    } else {
        // Хвост попеременно вперёд и назад: без скачков на стыках.
        out.extend(air.iter().chain(air.iter().rev()).cycle().take(silence));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_silence_is_cut_and_pause_is_exact() {
        let rate = RATE as usize;
        let mut samples = vec![0.00001; rate / 2];
        samples.extend((0..rate).map(|i| (i as f32 * 0.05).sin() * 0.5));
        samples.extend(vec![0.00001; rate / 2]);
        let done = finish(samples, 250, 450);
        assert!(done.len().abs_diff(rate + LEAD + TAIL + rate * 45 / 100) <= rate / 50);
        assert!(done[done.len() - 100..].iter().all(|v| *v != 0.0), "в паузе «воздух», а не цифровой ноль");
    }
}
