//! Книга в окне: чистый текст строк, место указателя и связь фраз с текстом.
use crate::{fb2, plan, text};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Место в тексте: строка файла и знак чистой строки.
pub type Place = (usize, usize);

pub struct Book {
    pub path: PathBuf,
    /// Строки для экрана, без знаков ударения.
    pub lines: Vec<String>,
    raw: Vec<String>,
    /// Сколько букв книги стоит до каждой строки; последний элемент — всего.
    before: Vec<usize>,
    /// Заголовки глав, размеченные в FB2.
    pub titles: Vec<String>,
}

fn decode(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(text) => text.trim_start_matches('\u{feff}').into(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(data).0.into_owned(),
    }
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
        Ok(Self::new(path, &decode(&data)))
    }

    pub fn new(path: &Path, source: &str) -> Self {
        let raw: Vec<String> = source.lines().map(|l| l.trim_end_matches('\r').to_owned()).collect();
        let lines: Vec<String> = raw.iter().map(|l| text::plain(l)).collect();
        let mut before = vec![0];
        for line in &lines {
            before.push(before.last().unwrap() + text::letters(line));
        }
        Self { path: path.into(), lines, raw, before, titles: Vec::new() }
    }

    /// Ударения стоят во многих словах, а не в отдельных: их мог поставить и сам автор.
    pub fn prepared(&self) -> bool {
        let words: usize = self.lines.iter().map(|l| l.split_whitespace().count()).sum();
        let marks: usize = self.raw.iter().map(|l| text::stressed(l).matches('\u{301}').count()).sum();
        marks > 0 && marks * 5 >= words
    }

    /// Текст файла как есть, для подготовки.
    pub fn source(&self) -> String {
        self.raw.join("\n")
    }

    /// Ближайшее начало предложения не дальше указателя.
    pub fn sentence_start(&self, (line, column): Place) -> Place {
        let Some(text) = self.lines.get(line) else { return (0, 0) };
        let start = plan::sentences(text)
            .into_iter()
            .map(|(start, _)| text[..start].chars().count())
            .take_while(|&start| start <= column)
            .last();
        (line, start.unwrap_or(0))
    }

    /// Текст для чтения с этого места и сколько букв книги стоит до него.
    pub fn text_from(&self, (line, column): Place) -> (String, usize) {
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
        (result, self.before[line] + text::letters(&raw[..cut]))
    }

    /// Где на экране буквы книги [from, to): строка и знаки от начала до конца.
    pub fn span(&self, from: usize, to: usize) -> Option<(usize, usize, usize)> {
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
}
