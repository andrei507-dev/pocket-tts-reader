//! Регистр и аббревиатуры до «ё», очистка знаков после ударений, деление книги на куски.
use super::util::*;

const NOISE: [&str; 15] = ["тсс", "брр", "хм", "пфф", "кхм", "угу", "ага", "гм", "вуз", "загс", "гост", "юнеско", "тасс", "мхат", "тсс"];
const SPELL: [&str; 7] = ["мвд", "фсб", "ссср", "рф", "мгу", "сми", "дтп"];
const LETTERS: &str = "а бэ вэ гэ дэ е ё жэ зэ и и-краткое ка эль эм эн о пэ эр эс тэ у эф ха цэ че ша ща твёрдый-знак ы мягкий-знак э ю я";
rx!(RUSSIAN, WORD);
rx!(SENTENCE_GAP, "[.!?…]");
rx!(AUTHOR_WORDS, r#"[.!?…][»”"]?\s*[—–-]\s*\z"#);
rx!(NEW_SPEECH, r"\n\s*[—–-]");

fn letter_name(c: char) -> &'static str {
    "абвгдеёжзийклмнопрстуфхцчшщъыьэюя".chars().position(|x| x == c).and_then(|i| LETTERS.split(' ').nth(i)).unwrap_or("")
}

/// Заглавная буква остаётся только в начале предложения; «ФСБ» — именами букв.
pub fn letter_case(text: &str) -> String {
    let mut end = 0;
    sub(&RUSSIAN, text, |m| {
        let raw = group(m, 0);
        let mut word = raw.to_lowercase();
        if is_upper(raw) && word.chars().count() > 1 && !NOISE.contains(&word.as_str())
            && (SPELL.contains(&word.as_str()) || vowels(&word) == 0)
        {
            word = word.chars().map(letter_name).collect::<Vec<_>>().join("-");
        }
        let gap = &text[end..span(m).0];
        let start = end == 0
            || has(&SENTENCE_GAP, gap) && !(has(&AUTHOR_WORDS, gap) && !gap.contains('\n') && !starts_upper(raw))
            || gap.contains("\n\n")
            || has(&NEW_SPEECH, gap);
        end = span(m).1;
        if start { capitalize(&word) } else { word }
    })
}

rx!(SCENE, r"(?m)^[^\S\r\n]*\*(?:[^\S\r\n]*\*){2}[^\S\r\n]*\r?$");
rx!(NOTE, r"\[\^?\d+\]|[⁰¹²³⁴⁵⁶⁷⁸⁹]+");
rx!(LIST, r"(?m)^[ \t]*(?:[•▪*]|\d+[.)])[ \t]+");
rx!(LINE_END, r"\r\n?");
rx!(AUTHOR_PAUSE, r#"(?:\.{2,}|…+)(?=[»”"]?[ \t]+[—–-][ \t]+\+?[а-яё])"#);
rx!(DOTS, r"\.{2,}|…+");
rx!(QUOTES, "[«»„“”\"‘’']");
rx!(DASHES, "[—–−‑]");
rx!(OTHER, r"[^А-Яа-яЁё+.,!?:\-\s]+");
rx!(INVISIBLE, r"\A[\p{Cf}\p{Mn}]+\z");
rx!(SPACES, r"[^\S\n]+");
rx!(EDGE_SPACES, r"(?m) +(?=[.,!?:])|^ +| +$");
rx!(BLANK_LINES, r"\n{3,}");

/// Знаки, которые модель не читает, — вон; разделитель сцен `* * *` остаётся.
pub fn clean(text: &str) -> String {
    let (mut lines, mut last, mut any) = (Vec::new(), 0, false);
    for m in SCENE.find_iter(text).map_while(Result::ok) {
        lines.push(clean_part(&text[last..m.start()]));
        lines.push("* * *".into());
        (last, any) = (m.end(), true);
    }
    if !any {
        return clean_part(text);
    }
    lines.push(clean_part(&text[last..]));
    lines.retain(|l| !l.is_empty());
    lines.join("\n")
}

fn clean_part(text: &str) -> String {
    let mut t = text.to_owned();
    for (re, to) in [(&*NOTE, ""), (&*LIST, ""), (&*LINE_END, "\n"), (&*AUTHOR_PAUSE, ","), (&*DOTS, "."), (&*QUOTES, ""), (&*DASHES, "-")] {
        t = sub(re, &t, |_| to.into());
    }
    t = t.replace(';', ",");
    t = sub(&OTHER, &t, |m| if has(&INVISIBLE, group(m, 0)) { "" } else { " " }.into());
    for (re, to) in [(&*SPACES, " "), (&*EDGE_SPACES, ""), (&*BLANK_LINES, "\n\n")] {
        t = sub(re, &t, |_| to.into());
    }
    t.trim().into()
}

rx!(BOUNDARY, r"(?:\r?\n[ \t]*){2,}|(?<=[.!?…»”])\r?\n[ \t]*");

/// Куски книги от полутора тысяч знаков до ближайшего конца абзаца: (текст, что поставить после него).
pub fn blocks(text: &str) -> Vec<(&str, &'static str)> {
    let (mut out, mut start, mut counted, mut size) = (Vec::new(), 0, 0, 0);
    for m in BOUNDARY.find_iter(text).map_while(Result::ok) {
        size += text[counted..m.start()].chars().count();
        counted = m.start();
        if size < 1500 {
            continue;
        }
        out.push((&text[start..m.start()], if m.as_str().matches('\n').count() >= 2 { "\n\n" } else { "\n" }));
        (start, counted, size) = (m.end(), m.end(), 0);
    }
    if start < text.len() {
        out.push((&text[start..], ""));
    }
    out
}
