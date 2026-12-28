//! Связь подготовленного текста с исходным: какие слова книги звучат в каждом слове для голоса.
//! Одинаковые слова находят друг друга, остальные («2002» и «две тысячи второй») делят промежуток между ними.
use crate::text;

/// Слово: место первой буквы, место за последней (в буквах книги) и вид для сравнения.
struct Word {
    start: usize,
    end: usize,
    line: usize,
    key: String,
}

/// Знаки внутри слова, которых не видно: мягкий перенос, ударения.
fn hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{300}'..='\u{36f}')
}

fn words(lines: &[String]) -> Vec<Word> {
    let (mut out, mut at) = (Vec::<Word>::new(), 0);
    for (number, line) in lines.iter().enumerate() {
        let mut inside = false;
        for c in line.chars() {
            if text::is_letter(c) {
                if !inside {
                    out.push(Word { start: at, end: at, line: number, key: String::new() });
                }
                let word = out.last_mut().unwrap();
                word.key.extend(c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c }));
                at += 1;
                word.end = at;
                inside = true;
            } else if !hidden(c) {
                inside = false;
            }
        }
    }
    out
}

/// Столько слов подряд должно совпасть после расхождения.
const RUN: usize = 3;
/// Дальше этого общее продолжение не ищем.
const FAR: usize = 4000;

pub struct Links {
    spoken: Vec<Word>,
    shown: Vec<Word>,
    /// Для каждого слова голоса — слова книги [от, до).
    to: Vec<(usize, usize)>,
    same: usize,
}

impl Links {
    /// None — в одном из текстов нет слов.
    pub fn new(spoken: &[String], shown: &[String]) -> Option<Self> {
        let (spoken, shown) = (words(spoken), words(shown));
        if spoken.is_empty() || shown.is_empty() {
            return None;
        }
        let mut to = Vec::with_capacity(spoken.len());
        let (mut i, mut k, mut same) = (0, 0, 0);
        while i < spoken.len() {
            if k < shown.len() && spoken[i].key == shown[k].key {
                to.push((k, k + 1));
                (i, k, same) = (i + 1, k + 1, same + 1);
                continue;
            }
            let (di, dk) = next_common(&spoken[i..], &shown[k..]);
            // Внутри промежутка — отдельные общие слова, а между ними доли по порядку.
            let mut pairs = common(&spoken[i..i + di], &shown[k..k + dk]);
            same += pairs.len();
            pairs.push((di, dk));
            let (mut a, mut b) = (0, 0);
            for (pa, pb) in pairs {
                for ((a0, a1), (b0, b1)) in by_lines(&spoken[i + a..i + pa], &shown[k + b..k + pb]) {
                    let (da, db, b) = (a1 - a0, b1 - b0, k + b + b0);
                    to.extend((0..da).map(|n| (b + n * db / da, b + ((n + 1) * db).div_ceil(da))));
                }
                if pa < di {
                    to.push((k + pb, k + pb + 1));
                }
                (a, b) = (pa + 1, pb + 1);
            }
            (i, k) = (i + di, k + dk);
        }
        Some(Self { spoken, shown, to, same })
    }

    /// Похоже ли, что это один и тот же текст до и после подготовки.
    pub fn alike(&self) -> bool {
        self.same > 0 && self.same * 3 >= self.spoken.len()
    }

    /// Буквы книги, которые звучат в буквах голоса [from, to).
    pub fn shown(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let word = |letter: usize| self.spoken.partition_point(|w| w.end <= letter).min(self.spoken.len() - 1);
        let first = self.to[word(from)].0.min(self.shown.len() - 1);
        let last = self.to[word(to.checked_sub(1)?)].1.clamp(first + 1, self.shown.len());
        Some((self.shown[first].start, self.shown[last - 1].end))
    }

    /// С какой буквы голосу читать, чтобы начать с этой буквы книги. None — дальше читать нечего.
    pub fn spoken(&self, letter: usize) -> Option<usize> {
        let word = self.shown.partition_point(|w| w.end <= letter);
        self.spoken.get(self.to.partition_point(|t| t.1 <= word)).map(|w| w.start)
    }
}

/// Сколько слов пропустить в обоих текстах до ближайшего общего продолжения.
fn next_common(a: &[Word], b: &[Word]) -> (usize, usize) {
    let same = |i: usize, k: usize| {
        let run = RUN.min(a.len() - i).min(b.len() - k);
        // Короче обычного — только если оба текста кончаются вместе.
        run > 0 && (run == RUN || a.len() - i == b.len() - k) && (0..run).all(|n| a[i + n].key == b[k + n].key)
    };
    for sum in 1..FAR.min(a.len() + b.len()) {
        let from = sum.saturating_sub(b.len().saturating_sub(1));
        for i in from..=sum.min(a.len().saturating_sub(1)) {
            if b.len() > sum - i && same(i, sum - i) {
                return (i, sum - i);
            }
        }
    }
    (a.len(), b.len())
}

type Part = (usize, usize);

/// Промежуток по строкам, если их поровну: «1 / 2007 год» и «Глава первая / Две тысячи седьмой год».
fn by_lines(a: &[Word], b: &[Word]) -> Vec<(Part, Part)> {
    let parts = |words: &[Word]| {
        let mut out: Vec<Part> = Vec::new();
        for (i, word) in words.iter().enumerate() {
            match out.last_mut().filter(|_| i > 0 && words[i - 1].line == word.line) {
                Some(part) => part.1 = i + 1,
                None => out.push((i, i + 1)),
            }
        }
        out
    };
    let (pa, pb) = (parts(a), parts(b));
    if pa.len() == pb.len() { pa.into_iter().zip(pb).collect() } else { vec![((0, a.len()), (0, b.len()))] }
}

/// Наибольшая общая последовательность слов: пары номеров по порядку.
fn common(a: &[Word], b: &[Word]) -> Vec<(usize, usize)> {
    if a.is_empty() || b.is_empty() || a.len() * b.len() > 4_000_000 {
        return Vec::new();
    }
    let row = b.len() + 1;
    let mut best = vec![0u16; (a.len() + 1) * row];
    for i in (0..a.len()).rev() {
        for k in (0..b.len()).rev() {
            best[i * row + k] = if a[i].key == b[k].key {
                best[(i + 1) * row + k + 1] + 1
            } else {
                best[(i + 1) * row + k].max(best[i * row + k + 1])
            };
        }
    }
    let (mut i, mut k, mut out) = (0, 0, Vec::new());
    while i < a.len() && k < b.len() {
        if a[i].key == b[k].key {
            out.push((i, k));
            (i, k) = (i + 1, k + 1);
        } else if best[(i + 1) * row + k] >= best[i * row + k + 1] {
            i += 1;
        } else {
            k += 1;
        }
    }
    out
}
