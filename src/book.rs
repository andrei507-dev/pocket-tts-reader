//! Книга в окне: чистый текст строк, место указателя и связь фраз с текстом.
use crate::{fb2, links::Links, plan, text};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Место в тексте: строка файла и знак чистой строки.
pub type Place = (usize, usize);

/// Папка рядом с подготовленными главами: их исходный текст под теми же именами.
pub const ORIGINALS: &str = "оригинал";

/// Строки без знаков ударения.
struct Lines {
    lines: Vec<String>,
    /// Сколько букв стоит до каждой строки; последний элемент — всего.
    before: Vec<usize>,
}

pub struct Book {
    pub path: PathBuf,
    /// Строки для экрана: исходный текст, а если его нет — подготовленный без ударений.
    pub lines: Vec<String>,
    before: Vec<usize>,
    /// Строки для голоса, как в файле.
    raw: Vec<String>,
    /// Они же без ударений и их связь с экраном, когда на экране исходный текст.
    voice: Option<(Lines, Links)>,
    /// Заголовки глав, размеченные в FB2.
    pub titles: Vec<String>,
}

fn decode(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(text) => text.trim_start_matches('\u{feff}').into(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(data).0.into_owned(),
    }
}

impl Lines {
    fn new(raw: &[String]) -> Self {
        let lines: Vec<String> = raw.iter().map(|l| text::plain(l)).collect();
        let mut before = vec![0];
        for line in &lines {
            before.push(before.last().unwrap() + text::letters(line));
        }
        Self { lines, before }
    }

    /// Строка и знак, с которых начинается эта буква.
    fn place(&self, letter: usize) -> Place {
        let line = (self.before.partition_point(|&n| n <= letter) - 1).min(self.lines.len().saturating_sub(1));
        let skip = letter - self.before[line];
        let column = self.lines[line].chars().enumerate().filter(|(_, c)| text::is_letter(*c)).nth(skip);
        (line, column.map_or(0, |(i, _)| i))
    }
}

fn split(source: &str) -> Vec<String> {
    source.lines().map(|l| l.trim_end_matches('\r').to_owned()).collect()
}

/// Ближайшее начало предложения не дальше указателя.
fn sentence_start(lines: &[String], (line, column): Place) -> Place {
    let Some(text) = lines.get(line) else { return (0, 0) };
    let start = plan::sentences(text)
        .into_iter()
        .map(|(start, _)| text[..start].chars().count())
        .take_while(|&start| start <= column)
        .last();
    (line, start.unwrap_or(0))
}

impl Book {
    pub fn open(path: &Path) -> Result<Self> {
        if fb2::is_fb2(path) {
            let book = fb2::read(path)?;
            return Ok(Self { titles: book.titles, ..Self::new(path, &book.text) });
        }
        let data = std::fs::read(path).with_context(|| format!("Не открывается {}", path.display()))?;
        if data.contains(&0) {
            bail!("Это не текстовый файл: {}", path.display());
        }
        let book = Self::new(path, &decode(&data));
        // Исходного текста может не быть: главы из v.4 и подготовленные раньше.
        let original = path.parent().zip(path.file_name()).map(|(folder, name)| folder.join(ORIGINALS).join(name));
        Ok(match original.and_then(|p| std::fs::read(p).ok()) {
            Some(data) => book.showing(&decode(&data)),
            None => book,
        })
    }

    /// На экране — исходный текст, читается по-прежнему подготовленный.
    pub fn showing(mut self, original: &str) -> Self {
        let shown = Lines::new(&split(original));
        if let Some(links) = Links::new(&self.lines, &shown.lines) {
            let lines = std::mem::replace(&mut self.lines, shown.lines);
            let before = std::mem::replace(&mut self.before, shown.before);
            self.voice = Some((Lines { lines, before }, links));
        }
        self
    }

    /// На экране исходный текст, а не подготовленный.
    pub fn original(&self) -> bool {
        self.voice.is_some()
    }

    pub fn new(path: &Path, source: &str) -> Self {
        let raw = split(source);
        let Lines { lines, before } = Lines::new(&raw);
        Self { path: path.into(), lines, raw, before, voice: None, titles: Vec::new() }
    }

    /// Ударения стоят во многих словах, а не в отдельных: их мог поставить и сам автор.
    pub fn prepared(&self) -> bool {
        let words: usize = self.raw.iter().map(|l| l.split_whitespace().count()).sum();
        let marks: usize = self.raw.iter().map(|l| text::stressed(l).matches('\u{301}').count()).sum();
        marks > 0 && marks * 5 >= words
    }

    /// Текст файла как есть, для подготовки.
    pub fn source(&self) -> String {
        self.raw.join("\n")
    }

    /// Ближайшее начало предложения не дальше указателя.
    pub fn sentence_start(&self, place: Place) -> Place {
        sentence_start(&self.lines, place)
    }

    /// Текст для голоса с этого места экрана и сколько букв для голоса стоит до него.
    pub fn text_from(&self, place: Place) -> (String, usize) {
        let Some((voice, links)) = self.voice.as_ref().filter(|_| place != (0, 0)) else {
            return self.raw_from(place, &self.before);
        };
        let Some(line) = self.lines.get(place.0) else { return (String::new(), 0) };
        let letter = self.before[place.0] + line.chars().take(place.1).filter(|c| text::is_letter(*c)).count();
        let Some(letter) = links.spoken(letter) else { return (String::new(), 0) };
        let word = voice.place(letter);
        // Тире и другие знаки перед первым словом предложения остаются с ним.
        let start = sentence_start(&voice.lines, word);
        let between = voice.lines[word.0].chars().take(word.1).skip(start.1);
        self.raw_from(if between.clone().any(text::is_letter) { word } else { start }, &voice.before)
    }

    fn raw_from(&self, (line, column): Place, before: &[usize]) -> (String, usize) {
        let Some(raw) = self.raw.get(line) else { return (String::new(), 0) };
        let cut = raw
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| text::plain(&raw[..i]).chars().count() <= column)
            .last()
            .unwrap_or(0);
        // «+» перед ударной гласной остаётся с ней.
        let cut = if raw[..cut].ends_with('+') { cut - 1 } else { cut };
        let mut result = raw[cut..].to_owned();
        for next in &self.raw[line + 1..] {
            result.push('\n');
            result.push_str(next);
        }
        (result, before[line] + text::letters(&raw[..cut]))
    }

    /// Где на экране буквы для голоса [from, to): строка и знаки от начала до конца.
    pub fn span(&self, from: usize, to: usize) -> Option<(usize, usize, usize)> {
        let (from, to) = match &self.voice {
            Some((_, links)) => links.shown(from, to)?,
            None => (from, to),
        };
        if from >= to || to > *self.before.last()? {
            return None;
        }
        let line = self.before.partition_point(|&n| n <= from) - 1;
        let chars: Vec<char> = self.lines[line].chars().collect();
        let (mut seen, mut start, mut end) = (self.before[line], None, 0);
        for (i, &c) in chars.iter().enumerate() {
            if text::is_letter(c) {
                if seen == from {
                    start = Some(i);
                }
                seen += 1;
                if seen <= to {
                    end = i + 1;
                }
            }
        }
        let mut start = start?;
        while start > 0 && " «„“\"(—–-".contains(chars[start - 1]) {
            start -= 1;
        }
        while chars[start].is_whitespace() {
            start += 1;
        }
        while end < chars.len() && !chars[end].is_whitespace() && !text::is_letter(chars[end]) {
            end += 1;
        }
        Some((line, start, end))
    }

    /// Следующий по имени файл .txt той же папки.
    pub fn next_file(&self) -> Option<PathBuf> {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let current = name(&self.path);
        if !current.ends_with(".txt") {
            return None;
        }
        std::fs::read_dir(self.path.parent()?)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && name(p).ends_with(".txt") && name(p) > current)
            .min_by_key(|p| name(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Глав+а п+ервая\n\n- Прив+ет! - сказ+ал +он. «Как дел+а?» И замолч+ал.\n";

    fn book() -> Book {
        Book::new(Path::new("x.txt"), TEXT)
    }

    #[test]
    fn screen_has_no_stress_marks() {
        assert_eq!(book().lines[2], "- Привет! - сказал он. «Как дела?» И замолчал.");
    }

    #[test]
    fn reading_starts_at_the_sentence_under_the_pointer() {
        let book = book();
        let place = book.sentence_start((2, 28));
        assert_eq!(place, (2, 23));
        assert_eq!(book.text_from(place).0, "«Как дел+а?» И замолч+ал.");
        assert_eq!(book.text_from((2, 19)).0, "+он. «Как дел+а?» И замолч+ал.");
        assert_eq!(book.sentence_start((2, 12)), (2, 0), "слова автора — часть реплики");
    }

    #[test]
    fn every_phrase_finds_its_place() {
        let book = book();
        let (text, mut at) = book.text_from((0, 0));
        let mut found = Vec::new();
        for unit in plan::units(&text) {
            let next = at + text::letters(&unit.text);
            let (line, a, b) = book.span(at, next).unwrap();
            found.push(book.lines[line].chars().skip(a).take(b - a).collect::<String>());
            at = next;
        }
        assert_eq!(found, ["Глава первая", "- Привет! - сказал он. «Как дела?» И замолчал."]);
    }

    #[test]
    fn original_is_shown_and_prepared_text_is_read() {
        let ready = "Глав+а п+ервая\n\n- Прив+ет! - сказ+ал джи хе.\nВ дв+е т+ысячи втор+ом год+у шёл фильм зэ найт. Конец.\n";
        let original = "1\n\n— Привет![5] — сказал Джи Хе.\nВ 2002 г. шел фильм «The Night». Конец.\n";
        let book = Book::new(Path::new("x.txt"), ready).showing(original);
        assert!(book.original());
        let mut found = Vec::new();
        let (text, mut at) = book.text_from((0, 0));
        assert_eq!(text, ready.trim_end());
        for unit in plan::units(&text) {
            let next = at + text::letters(&unit.text);
            let (line, a, b) = book.span(at, next).unwrap();
            found.push(book.lines[line].chars().skip(a).take(b - a).collect::<String>());
            at = next;
        }
        assert_eq!(found, ["1", "— Привет![5] — сказал Джи Хе.", "В 2002 г. шел фильм «The Night». Конец."]);
        assert!(book.text_from((2, 0)).0.starts_with("- Прив+ет!"));
        assert!(book.text_from((3, 0)).0.starts_with("В дв+е т+ысячи"));
        assert_eq!(book.text_from((3, 34)).0, "Конец.");
        // Две строки подряд, и в обеих одни числа.
        let book = Book::new(Path::new("x.txt"), "Глав+а п+ервая\n\nДв+е т+ысячи седьм+ой год\n\nОн шёл дом+ой.").showing("1\n\n2007 год\n\nОн шел домой.");
        assert_eq!((book.span(0, 12), book.span(12, 32)), (Some((0, 0, 1)), Some((2, 0, 8))));
        // Чужой текст вместо исходного не показывается.
        assert!(!Book::new(Path::new("x.txt"), ready).showing("Совсем другая книга о другом").original());
    }
}
