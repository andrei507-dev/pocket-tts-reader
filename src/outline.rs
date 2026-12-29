//! Заголовки по исходному тексту: разметка FB2 и строки, похожие на названия глав.
//! Их список нужен только для деления на главы, текст для голоса от него не зависит.
use fancy_regex::Regex;

use crate::prep::marks;
use crate::prep::util::{group, rx};

const NUMBER: &str = r"(?:\d{1,4}|[IVXLCХІ]{1,8}|[а-яё]*(?:перв|втор|трет|четв[её]рт|пят|шест|седьм|восьм|девят|десят|надцат|сороков|сот)(?:ый|ой|ий|ая|ья|ое|ье)|(?:двадцать|тридцать|сорок|пятьдесят|шестьдесят|семьдесят|восемьдесят|девяносто|сто) [а-яё]+(?:ый|ой|ий|ая|ья|ое|ье))";
rx!(NUMBERED, {
    let named = r"(?:глава|часть|книга|том|chapter|part)";
    let rest = r#"(?:[.,-]\d{1,3})?(?:\s*$|\s*[.:–—-](?!\d).*$|,(?:$|\s.*$)|\s+(?-i:[«"“„А-ЯЁA-Z]).*$)"#;
    format!(r"(?i)^(?:(?:том|книга|часть)\s+{NUMBER}\s*[,.:–—-]?\s*)?{named}(?:\s+|\.\s*)(?:№\s*)?{NUMBER}{rest}")
});
rx!(COUNTED, format!(r"(?i)^{NUMBER}(?:-я)?\s+(?:глава|часть|книга)\.?$"));
rx!(ACT, format!(r"(?i)^(?:действие|акт)\s+{NUMBER}\.?$"));
rx!(NAMED, r"(?i)^(?:пролог|эпилог|введение|вступление|предисловие|послесловие|заключение|интерлюдия|prologue|epilogue)[.:]?$");
rx!(ONLY_NUMBER, r"^\W*(?:(\d{1,3})|([IVXLCХІ]{1,8}))\W*$");

/// Если глав нашлось меньше, ищем по менее надёжным приметам.
const FEW: usize = 3;
/// Короче — это рассказ, ему главы не нужны.
const LONG: usize = 40_000;
/// Обычно между настоящими заголовками не меньше стольких знаков.
const APART: usize = 1500;

fn found(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

/// Без украшений по краям: «=== Глава 1 ===», «[ГЛАВА II]», «• Часть вторая».
fn bare(line: &str) -> &str {
    let ornament = |c: char| c.is_whitespace() || "=#*•~_|\u{2800}\u{feff}".contains(c);
    let line = line.trim_matches(ornament);
    [('[', ']'), ('(', ')'), ('<', '>')].iter().find_map(|(a, b)| line.strip_prefix(*a)?.strip_suffix(*b)).unwrap_or(line).trim()
}

/// Строка сама похожа на заголовок.
fn heading(line: &str) -> bool {
    let clean = bare(line);
    clean.chars().count() <= 120 && !clean.is_empty() && [&*NUMBERED, &*COUNTED, &*ACT, &*NAMED].iter().any(|r| found(r, clean))
}

fn roman(text: &str) -> usize {
    let value = |c| match c { 'I' | 'І' => 1, 'V' => 5, 'X' | 'Х' => 10, 'L' => 50, _ => 100 };
    let digits: Vec<usize> = text.chars().map(value).collect();
    (0..digits.len()).fold(0, |sum: usize, i| {
        if digits.get(i + 1).is_some_and(|next| *next > digits[i]) { sum.wrapping_sub(digits[i]) } else { sum.wrapping_add(digits[i]) }
    })
}

struct Line<'a> {
    text: &'a str,
    /// Сколько знаков стоит до строки.
    at: usize,
}

/// Заголовки, между которыми помещаются настоящие главы, а не пункты списка.
fn spread(lines: &[Line], chosen: &[usize], total: usize) -> bool {
    let mut gaps: Vec<usize> = chosen.windows(2).map(|w| lines[w[1]].at - lines[w[0]].at).collect();
    gaps.extend(chosen.last().map(|l| total - lines[*l].at));
    gaps.sort_unstable();
    (FEW..=200).contains(&chosen.len()) && gaps[gaps.len() / 2] >= APART
}

/// Номера отдельными строками: «I», «2.», «* 3 *». Один-два номера подряд могут потеряться.
fn numbers(lines: &[Line]) -> Vec<usize> {
    let (mut chosen, mut last) = (Vec::new(), 0);
    for (i, line) in lines.iter().enumerate() {
        let Ok(Some(m)) = ONLY_NUMBER.captures(line.text) else { continue };
        let n = group(&m, 1).parse().unwrap_or_else(|_| roman(group(&m, 2)));
        if n == 1 || last > 0 && n > last && n <= last + 3 {
            chosen.push(i);
            last = n;
        }
    }
    chosen
}

/// Короткие строки заглавными буквами, без знака в конце и не реплики.
fn capitals(lines: &[Line]) -> Vec<usize> {
    let title = |t: &str| {
        t.chars().filter(|c| c.is_alphabetic()).count() >= 3
            && t.chars().count() <= 80
            && !t.chars().any(char::is_lowercase)
            && !t.starts_with(['-', '–', '—', '«', '"', '“', '('])
            && !t.ends_with(['!', ',', ':', ';', '-', '…'])
    };
    (0..lines.len()).filter(|&i| title(lines[i].text) && (i == 0 || !title(lines[i - 1].text))).collect()
}

/// Заголовки книги по порядку. `marked` — из разметки FB2, `subtitles` — его подзаголовки.
pub fn titles(source: &str, marked: &[String], subtitles: &[String]) -> Vec<String> {
    let mut total = 0;
    let mut lines = Vec::new();
    for line in source.lines() {
        let text = line.trim();
        if !text.is_empty() {
            lines.push(Line { text, at: total });
        }
        total += line.chars().count();
    }
    /// Строки, которые идут в том же порядке, что и `wanted`.
    fn placed(lines: &[Line], wanted: &[String]) -> Vec<usize> {
        let mut rest = wanted;
        let mut take = |line: &Line| {
            let n = rest.iter().take(3).position(|t| t.trim() == line.text)?;
            rest = &rest[n + 1..];
            Some(())
        };
        (0..lines.len()).filter(|&i| take(&lines[i]).is_some()).collect()
    }
    let own = placed(&lines, marked);
    let mut chosen = own.clone();
    chosen.extend((0..lines.len()).filter(|&i| heading(lines[i].text)));
    chosen.sort_unstable();
    chosen.dedup();
    if total >= LONG && chosen.len() + marks::numbered_chapters(source).len() < FEW {
        let guesses = [numbers(&lines), placed(&lines, subtitles), capitals(&lines)];
        chosen.extend(guesses.into_iter().find(|g| spread(&lines, g, total)).unwrap_or_default());
        chosen.sort_unstable();
        chosen.dedup();
    }
    chosen.into_iter().map(|i| if own.binary_search(&i).is_ok() { lines[i].text } else { bare(lines[i].text) }.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_differ_from_prose() {
        for line in ["Глава 2 Манхеттен-Бич", "========== Часть.1. ==========", "=== глава 5 ===", "Том 14, глава 2 – Чернильный Камень", "[ГЛАВА II]",
            "ГЛАВА ХХII", "Глава 114.2", "Глава 40,5. Пустота.", "• Часть вторая: Последствия", "Глава десятая Без двух недель", "Chapter 519",
            "### Глава 2: Рукавичка", "ДЕЙСТВИЕ ПЕРВОЕ", "Двадцать первая глава", "Глава 6,"] {
            assert!(heading(line), "{line}");
        }
        for line in ["Глава рода Сахо приехал около четырех часов.", "Часть систем ушла в отключение.", "Книга упала на пол.", "Действие происходит в городе.",
            "Глава 5 параграф закона говорит об этом", "— Глава рода Бассир у вас там?", "Часть первого взвода ушла."] {
            assert!(!heading(line), "{line}");
        }
    }

    #[test]
    fn weak_signs_work_only_without_real_chapters() {
        let body = "Обычный текст книги.\n".repeat(700);
        let book = |a: &str, b: &str, c: &str| format!("{a}\n{body}{b}\n{body}{c}\n{body}");
        assert_eq!(titles(&book("I", "II", "* III *"), &[], &[]), ["I", "II", "III"]);
        assert_eq!(titles(&book("МАМА", "МИХАЛЫЧ", "ПЕРВАЯ ПЕСНЯ"), &[], &[]), ["МАМА", "МИХАЛЫЧ", "ПЕРВАЯ ПЕСНЯ"]);
        let subtitles = ["Париж", "Отель", "Самолет"].map(String::from);
        assert_eq!(titles(&book("Париж", "Отель", "Самолет"), &[], &subtitles), subtitles);
        assert_eq!(titles(&(book("Глава 1", "Глава 2", "Глава 3") + "I\nII\nIII\n"), &[], &[]).len(), 3);
        assert!(titles("I\nТекст.\nII\nТекст.\nIII\nТекст.", &[], &[]).is_empty(), "короткий рассказ");
    }

    #[test]
    fn roman_numbers() {
        assert_eq!(["IV", "XIX", "ХХII", "LX"].map(roman), [4, 19, 22, 60]);
    }
}
