//! Мелочи для правил: замены по выражению, соседний текст, регистр.
use std::collections::HashMap;

pub use fancy_regex::{Captures, Regex};

/// Статическое выражение: `rx!(ИМЯ, "шаблон")`; шаблон может быть и `format!(…)`.
macro_rules! rx {
    ($name:ident, $pattern:expr) => {
        static $name: std::sync::LazyLock<$crate::prep::util::Regex> =
            std::sync::LazyLock::new(|| $crate::prep::util::Regex::new(&$pattern).expect(stringify!($name)));
    };
}
pub(crate) use rx;

/// Русское слово.
pub const WORD: &str = "[А-Яа-яЁё]+";
pub const VOWELS: &str = "аеёиоуыэюя";

pub fn vowel(c: char) -> bool {
    VOWELS.contains(c)
}

pub fn vowels(word: &str) -> usize {
    word.chars().filter(|c| vowel(*c)).count()
}

/// Замена всех совпадений; `f` видит группы, а место совпадения — `m.get(0)`.
pub fn sub(re: &Regex, text: &str, mut f: impl FnMut(&Captures) -> String) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut last = 0;
    for m in re.captures_iter(text).map_while(Result::ok) {
        let at = m.get(0).unwrap();
        out.push_str(&text[last..at.start()]);
        out.push_str(&f(&m));
        last = at.end();
    }
    out.push_str(&text[last..]);
    out
}

pub fn has(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}

/// Группы первого совпадения.
pub fn first<'t>(re: &Regex, text: &'t str) -> Option<Captures<'t>> {
    re.captures(text).ok().flatten()
}

/// Все совпадения целиком.
pub fn all<'t>(re: &Regex, text: &'t str) -> Vec<&'t str> {
    re.find_iter(text).map_while(Result::ok).map(|m| m.as_str()).collect()
}

/// Группа по номеру или пустая строка.
pub fn group<'t>(m: &Captures<'t>, i: usize) -> &'t str {
    m.get(i).map_or("", |g| g.as_str())
}

pub fn named<'t>(m: &Captures<'t>, name: &str) -> &'t str {
    m.name(name).map_or("", |g| g.as_str())
}

pub fn span(m: &Captures) -> (usize, usize) {
    let at = m.get(0).unwrap();
    (at.start(), at.end())
}

/// До `n` знаков текста перед местом `at`.
pub fn before(text: &str, at: usize, n: usize) -> &str {
    let from = if n == 0 { at } else { text[..at].char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i) };
    &text[from..at]
}

/// До `n` знаков текста после места `at`.
pub fn after(text: &str, at: usize, n: usize) -> &str {
    let rest = &text[at..];
    &rest[..rest.char_indices().nth(n).map_or(rest.len(), |(i, _)| i)]
}

/// Последняя строка куска перед словом и первая — после него.
pub fn last_line(text: &str) -> &str {
    text.rsplit('\n').next().unwrap_or("")
}

pub fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or("")
}

/// Все буквы заглавные (и хотя бы одна есть).
pub fn is_upper(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

pub fn starts_upper(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

/// Первая буква заглавная, остальные как были.
pub fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Первая буква заглавная, остальные строчные.
pub fn capitalize(s: &str) -> String {
    upper_first(&s.to_lowercase())
}

/// Одна строчная буква вместо заглавной (без букв, которые распадаются на две).
pub fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

pub fn no_yo(s: &str) -> String {
    s.replace('ё', "е").replace('Ё', "Е")
}

/// Строки словаря «ключ = значение» без пояснений после «#».
pub fn entries(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.trim_start_matches('\u{feff}').lines().enumerate()
        .map(|(i, l)| (i + 1, l.split('#').next().unwrap_or("").trim()))
        .filter(|(_, l)| !l.is_empty())
}

/// Поиск фраз словаря в тексте: длинные записи раньше коротких, регистр не важен,
/// пробел в записи — любые пробелы в тексте, но не конец строки.
pub struct Phrases {
    keys: Vec<Vec<char>>,
    starts: HashMap<char, Vec<usize>>,
    loose: bool,
    glue: &'static str,
}

impl Phrases {
    /// `loose` — «е» и «ё» равны; `glue` — знаки, которые считаются частью соседнего слова.
    pub fn new<'a>(keys: impl IntoIterator<Item = &'a str>, loose: bool, glue: &'static str) -> Self {
        let mut me = Self { keys: Vec::new(), starts: HashMap::new(), loose, glue };
        me.keys = keys.into_iter()
            .map(|k| k.split_whitespace().collect::<Vec<_>>().join(" ").chars().map(|c| me.fold(c)).collect())
            .filter(|k: &Vec<char>| !k.is_empty())
            .collect();
        me.keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for (i, k) in me.keys.iter().enumerate() {
            me.starts.entry(k[0]).or_default().push(i);
        }
        me
    }

    fn fold(&self, c: char) -> char {
        match lower(c) {
            'ё' if self.loose => 'е',
            c => c,
        }
    }

    fn part_of_word(&self, c: char) -> bool {
        c.is_alphanumeric() || c == '_' || self.glue.contains(c)
    }

    /// Места записей в тексте, без наложений.
    pub fn find(&self, text: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut previous: Option<char> = None;
        let mut free = 0;
        for (at, c) in text.char_indices() {
            if at >= free && !previous.is_some_and(|p| self.part_of_word(p))
                && let Some(keys) = self.starts.get(&self.fold(c))
                && let Some(end) = keys.iter().find_map(|k| self.fits(&self.keys[*k], &text[at..]))
            {
                out.push((at, at + end));
                free = at + end;
            }
            previous = Some(c);
        }
        out
    }

    fn fits(&self, key: &[char], text: &str) -> Option<usize> {
        let mut rest = text.char_indices().peekable();
        for k in key {
            let (_, c) = rest.next()?;
            if *k == ' ' {
                let gap = |c: char| c.is_whitespace() && c != '\n' && c != '\r';
                if !gap(c) {
                    return None;
                }
                while rest.next_if(|(_, c)| gap(*c)).is_some() {}
            } else if self.fold(c) != *k {
                return None;
            }
        }
        match rest.peek() {
            Some((_, c)) if self.part_of_word(*c) => None,
            Some((i, _)) => Some(*i),
            None => Some(text.len()),
        }
    }
}

/// Замена найденных мест текста.
pub fn splice(text: &str, spans: &[(usize, usize)], mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut last = 0;
    for (a, b) in spans {
        out.push_str(&text[last..*a]);
        out.push_str(&f(&text[*a..*b]));
        last = *b;
    }
    out.push_str(&text[last..]);
    out
}

pub fn inside(spans: &[(usize, usize)], (a, b): (usize, usize)) -> bool {
    spans.iter().any(|(x, y)| *x <= a && b <= *y)
}
