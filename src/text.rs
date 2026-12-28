//! Подготовка фразы к модели.

const ACUTE: char = '\u{301}';

/// «+» перед гласной → знак ударения после неё: «з+еркало» → «зе́ркало».
pub fn stressed(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&v) if c == '+' && "аеёиоуыэюяАЕЁИОУЫЭЮЯ".contains(v) => {
                chars.next();
                out.extend([v, ACUTE]);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Текст для экрана: без «+» перед гласными и без знаков ударения.
pub fn plain(text: &str) -> String {
    stressed(text).replace(ACUTE, "")
}

/// Знаки, по которым место в книге сопоставляется с фразой: буквы и цифры.
pub fn is_letter(c: char) -> bool {
    matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё' | 'a'..='z' | 'A'..='Z' | '0'..='9')
}

pub fn letters(text: &str) -> usize {
    text.chars().filter(|&c| is_letter(c)).count()
}

/// Заглавная буква в начале и знак конца предложения: без них модель путает последнее слово.
pub fn prompt(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return text };
    let text: String = first.to_uppercase().chain(chars).collect();
    let core = text.trim_end_matches(|c| "\"'”’)]» ".contains(c));
    let closers = text[core.len()..].trim();
    match core.chars().last() {
        None | Some('.' | '!' | '?' | '…') => text,
        Some(',' | ';' | ':' | '-' | '–' | '—') => {
            format!("{}.{closers}", core.trim_end_matches(|c| ",;:-–— ".contains(c)))
        }
        _ => text + ".",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_mark_moves_after_vowel() {
        assert_eq!(stressed("з+еркалу, 2+2, +Если"), "зе\u{301}ркалу, 2+2, Е\u{301}сли");
    }

    #[test]
    fn prompt_gets_capital_and_final_mark() {
        assert_eq!(prompt("глава  первая"), "Глава первая.");
        assert_eq!(prompt("он сказал:"), "Он сказал.");
        assert_eq!(prompt("«куда?»"), "«куда?»");
        assert_eq!(prompt("да,»"), "Да.»");
    }
}
