//! Первые шаги до чисел: книжные пометы, номера глав, авторские ударения, буквы-двойники,
//! имена с «ё» и датские имена.
use std::collections::HashSet;
use std::sync::LazyLock;

use unicode_normalization::UnicodeNormalization;

use super::morph::{self as g, Morph};
use super::util::*;

const GAP: &str = r"[^\S\r\n]*";
rx!(EDITOR_NOTE, {
    let editor = format!(r"прим\.{GAP}ред\.");
    format!(r"(?im)\({GAP}(?:[—–-]{GAP})?{editor}{GAP}\)|\.{GAP}[—–-]{GAP}{editor}(?={GAP}\))|{GAP}[—–-]{GAP}{editor}")
});
rx!(FIGURE_LINK, format!(r"(?i)\({GAP}см\.{GAP}рис\.{GAP}[0-9]+(?:{GAP},{GAP}[0-9]+)*{GAP}\)"));
rx!(FIGURE_LINE, format!(r"(?im)^{GAP}рис\.{GAP}[0-9]+\.?{GAP}(?:\r?\n|\z)"));

/// Убирает «– Прим. ред.», «(см. рис. 8)» и отдельные строки «Рис. 8».
pub fn book_marks(text: &str) -> String {
    [&EDITOR_NOTE, &FIGURE_LINK, &FIGURE_LINE].iter().fold(text.to_owned(), |t, re| sub(re, &t, |_| String::new()))
}

rx!(NUMBER_LINE, r"(?m)^([ \t]*)([0-9]{1,3})[ \t]*$");

fn chapter_ordinal(n: usize) -> String {
    const UNITS: [&str; 10] = ["", "первая", "вторая", "третья", "четвёртая", "пятая", "шестая", "седьмая", "восьмая", "девятая"];
    const TEENS: [&str; 10] = ["десятая", "одиннадцатая", "двенадцатая", "тринадцатая", "четырнадцатая", "пятнадцатая",
        "шестнадцатая", "семнадцатая", "восемнадцатая", "девятнадцатая"];
    const TENS: [(&str, &str); 8] = [("двадцать", "двадцатая"), ("тридцать", "тридцатая"), ("сорок", "сороковая"),
        ("пятьдесят", "пятидесятая"), ("шестьдесят", "шестидесятая"), ("семьдесят", "семидесятая"),
        ("восемьдесят", "восьмидесятая"), ("девяносто", "девяностая")];
    const HUNDREDS: [(&str, &str); 9] = [("сто", "сотая"), ("двести", "двухсотая"), ("триста", "трёхсотая"),
        ("четыреста", "четырёхсотая"), ("пятьсот", "пятисотая"), ("шестьсот", "шестисотая"), ("семьсот", "семисотая"),
        ("восемьсот", "восьмисотая"), ("девятьсот", "девятисотая")];
    let mut words = Vec::new();
    let rest = n % 100;
    if n >= 100 {
        let (plain, last) = HUNDREDS[n / 100 - 1];
        words.push(if rest == 0 { last } else { plain });
    }
    match (rest / 10, rest % 10) {
        (0, 0) => {}
        (0, u) => words.push(UNITS[u]),
        (1, u) => words.push(TEENS[u]),
        (t, 0) => words.push(TENS[t - 2].1),
        (t, u) => words.extend([TENS[t - 2].0, UNITS[u]]),
    }
    words.join(" ")
}

/// Короче этого — не глава, а сноска или пункт списка.
const SHORTEST: usize = 400;

/// Абзацы-номера, которые идут подряд: 1, 2, 3… Их должно быть не меньше трёх, и между ними — текст главы.
pub fn numbered_chapters(text: &str) -> Vec<(usize, usize, usize)> {
    let (mut found, mut expected) = (Vec::new(), 1);
    for m in NUMBER_LINE.captures_iter(text).map_while(Result::ok) {
        let at = m.get(2).unwrap();
        let n: usize = at.as_str().parse().unwrap_or(0);
        if n == expected || n == 1 && !found.is_empty() {
            found.push((at.start(), at.end(), n));
            expected = n + 1;
        }
    }
    // Каждый счёт с единицы — отдельно: после глав могут идти пронумерованные сноски.
    let mut kept = Vec::new();
    let mut rest = &found[..];
    while !rest.is_empty() {
        let (run, next) = rest.split_at(rest.iter().skip(1).position(|f| f.2 == 1).map_or(rest.len(), |n| n + 1));
        let ends = run.iter().skip(1).map(|f| f.0).chain([next.first().map_or(text.len(), |f| f.0)]);
        let mut sizes: Vec<usize> = run.iter().zip(ends).map(|(f, end)| text[f.1..end].chars().count()).collect();
        sizes.sort_unstable();
        if run.len() < 3 || sizes[(sizes.len() - 1) / 2] >= SHORTEST {
            kept.extend_from_slice(run);
        }
        rest = next;
    }
    if kept.len() >= 3 { kept } else { Vec::new() }
}

/// «1» отдельным абзацем → «Глава первая».
pub fn number_chapters(text: &str) -> String {
    let (mut out, mut last) = (String::with_capacity(text.len()), 0);
    for (a, b, n) in numbered_chapters(text) {
        out += &text[last..a];
        out += &format!("Глава {}", chapter_ordinal(n));
        last = b;
    }
    out + &text[last..]
}

const ACUTE: [char; 3] = ['\u{301}', '\u{341}', '\u{b4}'];
const GRAVE: [char; 2] = ['\u{300}', '\u{340}'];
rx!(MARKED_WORD, r"(?:[^\W\d_]|[+\u{300}-\u{36f}\u{b4}])+");
rx!(COMBINING, r"[\u{300}-\u{36f}]");
rx!(MARK, r"[\u{300}\u{301}\u{340}\u{341}\u{b4}àáèéòóỳýÀÁÈÉÒÓỲÝѐѝЀЍѓќЃЌ]");
rx!(CYRILLIC, r"(?i)[а-яё]");

/// «за́мок» → «з+амок»: ударение, которое автор поставил сам, модель уже не меняет.
pub fn author_stress(text: &str) -> String {
    let text: String = if has(&COMBINING, text) { text.nfc().collect() } else { text.into() };
    if !has(&MARK, &text) {
        return text;
    }
    sub(&MARKED_WORD, &text, |m| {
        let word = group(m, 0);
        if has(&MARK, word) && has(&CYRILLIC, word) { marked_word(word) } else { word.into() }
    })
}

fn marked_word(word: &str) -> String {
    let mark = |c: char| ACUTE.contains(&c) || GRAVE.contains(&c);
    let mut chars: Vec<char> = word.nfd().collect();
    for i in 0..chars.len().saturating_sub(1) {
        if mark(chars[i + 1]) && let Some(k) = "aeoyAEOY".chars().position(|c| c == chars[i]) {
            chars[i] = "аеоуАЕОУ".chars().nth(k).unwrap();
        }
    }
    let place = |marks: &[char]| {
        (1..chars.len()).find_map(|i| {
            let base = i.checked_sub(1 + (chars[i - 1] == '\u{308}') as usize)?;
            (marks.contains(&chars[i]) && vowel(lower(chars[base]))).then_some(base)
        })
    };
    let stressed = if word.contains('+') { None } else { place(&ACUTE).or_else(|| place(&GRAVE)) };
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate().filter(|(_, c)| !mark(**c)) {
        if stressed == Some(i) {
            out.push('+');
        }
        out.push(*c);
    }
    out.nfc().collect::<String>().replace("+ё", "ё").replace("+Ё", "Ё")
}

const TWINS: (&str, &str) = ("AaBCcEeHKkMOoPpTXxYy", "АаВСсЕеНКкМОоРрТХхУу");
rx!(MIXED, r"(?<![A-Za-zА-Яа-яЁё])(?=[A-Za-z]*[А-Яа-яЁё])(?=[А-Яа-яЁё]*[A-Za-z])[A-Za-zА-Яа-яЁё]+");

/// «Maрдук» с латинской «M» → весь русскими буквами, если все чужие буквы — двойники.
pub fn fix_mixed(text: &str) -> String {
    sub(&MIXED, text, |m| {
        let word = group(m, 0);
        let latin = word.chars().filter(char::is_ascii_alphabetic).count();
        let to_russian = word.chars().count() - latin >= latin;
        let (from, to) = if to_russian { TWINS } else { (TWINS.1, TWINS.0) };
        word.chars()
            .map(|c| if c.is_ascii_alphabetic() == to_russian { from.chars().position(|x| x == c).and_then(|i| to.chars().nth(i)) } else { Some(c) })
            .collect::<Option<String>>()
            .unwrap_or_else(|| word.into())
    })
}

/// Имена, которых нет среди обычных слов: достаточно заглавной буквы.
static CERTAIN: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let mut list: Vec<String> = "алёна алёны алёне алёну алёной фёдору стёпа стёпу стёпой рёрих рёриха рёриху рёрихом рёрихе"
        .split(' ').map(Into::into).collect();
    for stem in ["алёхин", "щеголёв", "калачёв", "рогачёв"] {
        list.extend(["", "а", "у", "ым", "е", "ой", "ы", "ых"].map(|end| format!("{stem}{end}")));
    }
    list.into_iter().map(|w| (no_yo(&w), w)).collect()
});
rx!(ALAIN, r"(?<![\w-])Ален(?:ом)?(?![\w-])|(?<![\w-])Ален[ау]\s+[А-ЯЁ][а-яё]+(?:а|я|у|ю)(?![\w-])");
rx!(YO_NAME, {
    let mut names: Vec<String> = CERTAIN.iter().map(|n| capitalize(&n.0)).chain(["Семена".into()]).collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
    format!(r"(?<![\w-])(?:Королев(?:а|у|ым|е|ой|ы|ых)?|{})(?![\w-])", names.join("|"))
});
rx!(PREVIOUS, r"([А-ЯЁа-яё]+\.?)[^\S\n]+(?=\n?\z)");
rx!(INITIAL, r"\A[А-ЯЁ]\.\z");

/// «Алена» → «Алёна», «конструктор Королев» → «Королёв»: видно только по заглавной букве.
pub fn names_yo(text: &str, decided: &[(usize, usize)], morph: &Morph) -> String {
    let alain = has(&ALAIN, text);
    sub(&YO_NAME, text, |m| {
        let raw = group(m, 0);
        if inside(decided, span(m)) {
            return raw.into();
        }
        let word = raw.to_lowercase();
        let left = first(&PREVIOUS, before(text, span(m).0, 40)).map(|p| group(&p, 1).to_owned());
        let value = if word.starts_with("королев") {
            let near = left.as_ref().is_some_and(|w| {
                has(&INITIAL, w) || starts_upper(w) && morph.parse(&w.to_lowercase()).iter().any(|p| p.tag.any(g::NAME | g::PATR))
            });
            let inside_sentence = ["королев", "королевым"].contains(&word.as_str()) && left.as_ref().is_some_and(|w| !w.ends_with('.'));
            if !near && !inside_sentence {
                return raw.into();
            }
            word.replacen("королев", "королёв", 1)
        } else if word == "семена" {
            if left.is_none_or(|w| w.ends_with('.')) {
                return raw.into(); // в начале предложения это могут быть «семена»
            }
            "семёна".into()
        } else if alain && word.starts_with("ален") {
            return raw.into();
        } else {
            CERTAIN.iter().find(|n| n.0 == word).map_or(word, |n| n.1.clone())
        };
        capitalize(&value)
    })
}

const NAME_ENDINGS: [&str; 20] = ["ами", "ями", "ом", "ем", "ой", "ей", "ою", "ах", "ях", "ам", "ям", "ов", "ев", "а", "я", "у", "ю", "е", "ы", "и"];
const DANISH_NAMES: &str = "аксель андерс аннели аннетте бенте бирте бирна бьярке вигго гитте гунхильд даггер доррит ингер ингрид \
ирса йенс йеспер йохан йоханне йорген карен карин кирстен кнуд кристиан кристоффер кристофф лассе лене лисбет лиселотте лоне \
малена маргрете метте миккель могенс мортен нильс олаф ове палле пиа поуль расмус ригмор свен сёрен стиг сусанне сюнне торбен \
тове ульрик ханне хеннинг хенрик эббе эгиль элисабет элсебет";
static DANISH: LazyLock<HashSet<&str>> = LazyLock::new(|| DANISH_NAMES.split(' ').flat_map(|n| [n, name_stem(n)]).collect());
rx!(DANISH_END, r"(?:сен|ссен|сон|ссон|доттир|гэде|гаде|стрэде|страде|вай|вайен|вей|парк|паркен|борг|берг|бро|броэн|хольм|холм|лунд|руп|рупе|гор|горд|горде|гард|стед|стеде|торв|торвет|ванген|плас|хавн|хавне|кёбинг|кебинг|бю|бюе|хус|хусе|хусет|хусене|скоу|сков|алле|мосе|ворде|бэк|бек|тофте|слев|лев|эльв|порт|хильд|англен|бульварен|ринг|вэнге|вэнгет|сунд|йе|эрне)(?:а|я|у|ю|ом|ем|ой|ей|ою|е|ы|и|ов|ев|ам|ям|ами|ями|ах|ях|ский|ская|ской|ское|ские|ских|ским|скую|ского|скому)?\z");
rx!(DANISH_START, r"\A(?:фредерикс|кристиан|кронпринс|принсесс|эстер|вестер|нёрре|нерре|сёндер|сондер|конгенс|гаммель|странд|амагер|кастель|полити|брон?сх|хельсин)");

fn name_stem(word: &str) -> &str {
    NAME_ENDINGS.iter().find_map(|e| word.strip_suffix(e).filter(|s| s.chars().count() >= 3)).unwrap_or(word)
}

/// Похоже ли слово (строчными, без ударения) на датское имя или название.
pub fn is_danish(word: &str) -> bool {
    if word.contains('-') {
        return word.split('-').any(is_danish);
    }
    // Полное имя или та же основа; основа сравнивается только с основами.
    DANISH_NAMES.split(' ').any(|n| n == word || name_stem(n) == name_stem(word)) && DANISH.contains(name_stem(word))
        || word.chars().count() > 4 && (has(&DANISH_END, word) || has(&DANISH_START, word))
}

/// «отт-петерсену» → «+отт-п+етерсену»; «ё» дальше первого слога сама задаёт ударение — тогда None.
pub fn first_syllable(word: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in word.split('-') {
        let mut at = part.char_indices().filter(|(_, c)| vowel(*c));
        let start = at.next();
        if at.any(|(_, c)| c == 'ё') {
            return None;
        }
        parts.push(start.map_or(part.to_owned(), |(i, _)| format!("{}+{}", &part[..i], &part[i..])));
    }
    Some(parts.join("-"))
}

rx!(CAPITALIZED, r"(?<![\w-])[А-ЯЁ][а-яё]+(?:-[А-ЯЁ][а-яё]+)*");

/// Слова, которые в тексте пишутся с заглавной буквы: строчными, целиком и по частям.
pub fn capitalized(text: &str) -> Vec<String> {
    all(&CAPITALIZED, text).into_iter()
        .flat_map(|w| {
            let w = w.to_lowercase();
            let parts: Vec<String> = if w.contains('-') { w.split('-').map(Into::into).collect() } else { Vec::new() };
            parts.into_iter().chain([w])
        })
        .collect()
}
