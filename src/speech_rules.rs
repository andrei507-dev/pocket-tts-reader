//! Произношение перед синтезом: «нарочно» → «нарошно», ваши правила из custom_speech.txt.
//! Меняется только то, что слышит модель; на экране текст остаётся книжным.
use fancy_regex::{Captures, Regex};
use std::path::Path;

const SYSTEM: &str = include_str!("../data/orthoepy.txt");
const ACUTE: char = '\u{301}';

enum Rule {
    Word(Regex, String),
    Pattern(Regex, String),
}

pub struct SpeechRules(Vec<Rule>);

fn accented(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&next) if c == '+' && next.is_alphabetic() => {
                chars.next();
                out.extend([next, ACUTE]);
            }
            _ => out.push(c),
        }
    }
    out
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// Регистр замены — как у слова в тексте.
fn cased(original: &str, value: &str) -> String {
    let has = |test: fn(char) -> bool| original.chars().any(test);
    if original.chars().nth(1).is_some() && has(char::is_uppercase) && !has(char::is_lowercase) {
        value.to_uppercase()
    } else if original.starts_with(char::is_uppercase) {
        upper_first(value)
    } else {
        value.into()
    }
}

fn compile(line: &str) -> Option<Rule> {
    if let Some(line) = line.strip_prefix('~') {
        let (key, value) = line.split_once(" = ")?;
        let value = value.trim();
        let mut replacement = String::new();
        let mut chars = value.chars().peekable();
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some(d) if c == '$' && d.is_ascii_digit() => replacement.push_str(&format!("${{{}}}", chars.next()?)),
                _ => replacement.push(c),
            }
        }
        return Some(Rule::Pattern(Regex::new(key.trim()).ok()?, replacement));
    }
    let (key, value) = line.split_once('=')?;
    let (key, value) = (key.trim().to_lowercase(), value.trim());
    if key.is_empty() || value.is_empty() {
        return None;
    }
    let (head, any_ending) = key.split_once('*').map_or((key.as_str(), false), |(head, _)| (head, true));
    let body = if any_ending { value.strip_suffix('*').unwrap_or(value) } else { value };
    // После любой буквы слова может стоять знак ударения.
    let letters: String = head.chars().map(|c| format!("{}{ACUTE}?", fancy_regex::escape(&c.to_string()))).collect();
    let tail = if any_ending { format!(r"([\p{{L}}{ACUTE}]*)") } else { "()".into() };
    let pattern = format!(r"(?i)(?<![\p{{L}}{ACUTE}+-])({letters}){tail}(?![\p{{L}}{ACUTE}])");
    Some(Rule::Word(Regex::new(&pattern).ok()?, accented(&body.to_lowercase())))
}

impl SpeechRules {
    /// Ваши правила стоят раньше системных: при совпадении слова побеждают они.
    pub fn load(user_file: &Path) -> Self {
        let user = std::fs::read_to_string(user_file).unwrap_or_default();
        let user = user.trim_start_matches('\u{feff}').lines().map(|l| l.split('#').next().unwrap_or("").trim());
        let system = SYSTEM.lines().map(str::trim).filter(|l| !l.starts_with('#'));
        Self(user.chain(system).filter(|l| !l.is_empty()).filter_map(compile).collect())
    }

    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for rule in &self.0 {
            text = match rule {
                Rule::Word(regex, body) => regex.replace_all(&text, |m: &Captures| cased(&m[1], body) + &m[2]).into_owned(),
                Rule::Pattern(regex, value) => regex.replace_all(&text, value.as_str()).into_owned(),
            };
        }
        text
    }
}
