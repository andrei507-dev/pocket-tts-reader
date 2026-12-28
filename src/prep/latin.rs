//! Латиница русскими буквами: словарь английского произношения (CMUdict, BSD), буквы сокращений,
//! немецкое чтение и общие правила.
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::util::*;

const KNOWN: [(&str, &str); 22] = [("usa", "сэ-шэ-а"), ("ussr", "уэс-эс-эс-эр"), ("bmw", "бэ-эм-вэ"), ("nato", "нато"),
    ("iphone", "айфон"), ("windows", "виндоус"), ("google", "гугл"), ("pocket", "покет"), ("apple", "эпл"),
    ("microsoft", "майкрософт"), ("python", "пайтон"),
    // латынь: иначе «sapiens» читается по-немецки («запинс»)
    ("homo", "х+омо"), ("sapiens", "с+апиенс"), ("erectus", "эр+ектус"), ("habilis", "х+абилис"), ("ergaster", "эрг+астер"),
    ("neanderthalensis", "неандертал+енсис"), ("australopithecus", "австралопит+екус"), ("rex", "рекс"),
    ("citroën", "ситро+ен"), ("citroen", "ситро+ен"), ("rio", "р+ио")];
const LETTERS: &str = "эй би си ди и эф джи эйч ай джей кей эл эм эн оу пи кью ар эс ти ю ви даблъю экс уай зед";
/// Сочетания — от длинных к коротким, затем отдельные буквы.
const SOUNDS: &str = "tion=шн tch=ч sch=ш sh=ш ch=ч th=т ph=ф ee=и oo=у ck=к qu=кв ou=ау ow=оу ai=эй ay=эй ß=сс æ=э œ=ё ø=ё ł=л \
ð=д þ=т đ=д ı=и a=а b=б c=к d=д e=е f=ф g=г h=х i=и j=дж k=к l=л m=м n=н o=о p=п q=к r=р s=с t=т u=у v=в w=в x=кс y=й z=з";
const GERMAN: &str = "tsch=ч sch=ш chs=кс ch=х ck=к ei=ай ey=ай ai=ай ie=и eu=ой äu=ой au=ау tz=ц qu=кв ph=ф th=т ja=я je=е jo=йо \
ju=ю ä=э ö=ё ü=ю ß=сс z=ц v=ф w=в j=й c=к y=ю x=кс h=х a=а b=б d=д e=е f=ф g=г i=и k=к l=л m=м n=н o=о p=п q=к r=р s=с t=т u=у";
/// Служебные слова романских языков: «Rio de Janeiro» — не немецкий.
const ROMANCE: &str = " de do da dos das del el la las los le les du des di et y ";
const SHORT_ENGLISH: &str = " a an am as at be by do go he hi if in is it me my no of oh ok on or so to up us we ";

rx!(WORDS, r"(?:\p{Latin}\p{M}*)+(?:['’](?:\p{Latin}\p{M}*)+)*");
rx!(PLAIN_WORDS, r"(?:\p{Latin}\p{M}*)+");
rx!(GERMAN_MARKS, r"(?i)[äöüß]|sch|tz|ei|ie|eu|ung\b|chen\b|lich\b|ck|^ge|^sp|^st|ss\b|ll");
rx!(ENGLISH_MARKS, r"(?i)th|ee|oo|ou|ow|ay|ea|ing\b|^wh|[aeiou]y\b|tion\b|w\z");
rx!(GERMAN_Z, r"(?<![a-zäöü])s(?=[aeiouäöüy])|(?<=[aeiouäöüyln])s(?=[aeiouäöüy])");
rx!(GERMAN_H, r"(?<=[aeiouäöü])h(?![aeiouäöü])");
rx!(SOFT_C, r"c(?=[eiy])");
rx!(LATIN, r"\p{Latin}");

fn count(re: &Regex, text: &str) -> usize {
    re.find_iter(text).count()
}

/// Чтение по таблице сочетаний; чего нет в таблице, остаётся как было.
fn by_table(word: &str, table: &str) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(c) = rest.chars().next() {
        let found = table.split_whitespace().filter_map(|e| e.split_once('=')).find(|(k, _)| rest.starts_with(k));
        let (len, sound) = found.map_or((c.len_utf8(), None), |(k, v)| (k.len(), Some(v)));
        match sound {
            Some(s) => out.push_str(s),
            None => out.push(c),
        }
        rest = &rest[len..];
    }
    sub(&LATIN, &out, |_| "э".into())
}

/// vorbei → форбай, Liebling → либлинг.
fn german(word: &str) -> String {
    let mut w = word.to_lowercase();
    for (from, to) in [("sp", "шп"), ("st", "шт")] {
        if let Some(rest) = w.strip_prefix(from) {
            w = format!("{to}{rest}");
        }
    }
    let w = sub(&GERMAN_Z, &w, |_| "з".into());
    by_table(&sub(&GERMAN_H, &w, |_| String::new()), GERMAN)
}

/// Немецкие признаки во всех латинских словах вокруг.
fn looks_german(context: &str) -> bool {
    let words = all(&PLAIN_WORDS, context);
    let german: usize = words.iter().map(|w| count(&GERMAN_MARKS, w)).sum();
    let english: usize = words.iter()
        .map(|w| count(&ENGLISH_MARKS, w) + 2 * ROMANCE.contains(&format!(" {} ", w.to_lowercase())) as usize)
        .sum();
    german > english && german >= 1
}

pub struct Latin {
    custom: HashMap<String, String>,
    pattern: Regex,
    english: HashMap<String, String>,
}

impl Latin {
    pub fn open(custom: &str, cmudict: &Path) -> Result<Self> {
        let mut own = HashMap::new();
        for (n, line) in entries(custom) {
            let Some((key, value)) = line.split_once('=') else { bail!("custom_translit.txt, строка {n}: нужна запись «слово = чтение»") };
            own.insert(key.trim().to_lowercase(), value.trim().to_lowercase());
        }
        let mut keys: Vec<&String> = own.keys().collect();
        keys.sort_by_key(|k| (std::cmp::Reverse(k.chars().count()), k.as_str()));
        let mine: String = keys.iter().map(|k| fancy_regex::escape(k).into_owned()).collect::<Vec<_>>().join("|");
        let mine = if mine.is_empty() { mine } else { format!(r"(?<!\p{{Latin}})(?:{mine})(?!\p{{Latin}})|") };
        let list = std::fs::read_to_string(cmudict).with_context(|| format!("не читается {}", cmudict.display()))?;
        let mut english = HashMap::new();
        for line in list.lines() {
            if let Some((word, sounds)) = line.split_once(' ').filter(|(w, _)| !w.contains('(')) {
                english.insert(word.to_owned(), sounds.split('#').next().unwrap_or("").trim().to_owned());
            }
        }
        Ok(Self {
            custom: own,
            pattern: Regex::new(&format!(r"(?i){mine}(?:\p{{Latin}}\p{{M}}*)+(?:['’](?:\p{{Latin}}\p{{M}}*)+)*"))?,
            english,
        })
    }

    fn reading(&self, word: &str) -> Option<String> {
        self.english.get(&word.to_lowercase()).filter(|s| !s.is_empty()).map(|s| from_sounds(s))
    }

    /// Не немецкий контекст, слово не обрывок, и хотя бы половина латинских слов вокруг — английские.
    fn looks_english(&self, context: &str, word: &str) -> bool {
        if word.chars().count() <= 2 && !SHORT_ENGLISH.contains(&format!(" {word} ")) || looks_german(context) {
            return false;
        }
        let words: Vec<String> = all(&WORDS, context).into_iter()
            .filter(|w| w.chars().count() > 1)
            .map(|w| w.to_lowercase().replace('’', "'"))
            .collect();
        words.iter().filter(|w| self.english.contains_key(*w)).count() * 2 >= words.len()
    }

    pub fn run(&self, text: &str) -> String {
        sub(&self.pattern, text, |m| {
            let word = group(m, 0);
            let key: String = word.nfc().collect::<String>().to_lowercase();
            if let Some(own) = self.custom.get(&key).filter(|v| !v.is_empty()) {
                return own.clone();
            }
            if key == "janeiro" {
                return "жан+ейро".into();
            }
            if let Some((_, known)) = KNOWN.iter().find(|k| k.0 == key) {
                return (*known).into();
            }
            let base: String = key.nfkd().filter(|c| !is_combining_mark(*c)).collect::<String>().replace('’', "'");
            let (start, end) = span(m);
            let context = &text[start - before(text, start, 60).len()..end + after(text, end, 60).len()];
            let upper = is_upper(word);
            if !(upper && base.chars().count() <= 3) && self.looks_english(context, &base) && let Some(spoken) = self.reading(&base) {
                return spoken;
            }
            if upper && base.bytes().all(|b| b.is_ascii_lowercase()) {
                let names: Vec<&str> = LETTERS.split(' ').collect();
                return base.bytes().map(|b| names[(b - b'a') as usize]).collect::<Vec<_>>().join("-");
            }
            if looks_german(context) {
                return german(&key);
            }
            by_table(&sub(&SOFT_C, &base.replace('\'', ""), |_| "s".into()), SOUNDS)
        })
    }
}

/// «HH ER1» → «хёр»: «+» перед первой ударной гласной, «ё» ударна сама.
fn from_sounds(sounds: &str) -> String {
    const HARD: &str = "аеёиоуыэюя";
    let list: Vec<(&str, char)> = sounds.split_whitespace()
        .map(|s| match s.as_bytes()[s.len() - 1] {
            d @ b'0'..=b'9' => (&s[..s.len() - 1], d as char),
            _ => (s, ' '),
        })
        .collect();
    let base_vowel = |s: &str| Some(match s {
        "AA" | "AH" => "а", "AE" => "э", "AO" => "о", "AW" => "ау", "AY" => "ай", "EH" => "е", "ER" => "ёр", "EY" => "эй",
        "IH" | "IY" => "и", "OW" => "оу", "OY" => "ой", "UH" | "UW" => "у",
        _ => return None,
    });
    let mut out: Vec<String> = Vec::new();
    let mut stressed = false;
    for (i, &(base, stress)) in list.iter().enumerate() {
        let after_vowel = out.last().is_none_or(|p| p.ends_with(|c| HARD.contains(c) || c == 'й'));
        if let Some(plain) = base_vowel(base) {
            let mut v = plain.to_owned();
            if base == "AH" && stress == '0' {
                v = "э".into(); // the → зэ
            }
            if base == "ER" && stress != '1' {
                v = if after_vowel { "эр" } else { "ер" }.into();
            }
            if base == "EH" && after_vowel {
                v = "э".into(); // end → энд, но let → лет
            }
            if out.last().is_some_and(|p| p == "Y") {
                // «й» перед гласной: yes → йес, you → ю, cute → кьют, music → мьюзик
                out.pop();
                let glide = out.last().and_then(|g| g.chars().next_back());
                let consonant = |also_y: bool| glide.is_some_and(|c| !HARD.contains(c) && !(also_y && c == 'й'));
                let head = v.chars().next().unwrap();
                let rest = &v[head.len_utf8()..];
                v = match head {
                    'у' => format!("ю{rest}"),
                    'а' => format!("я{rest}"),
                    'э' | 'е' => format!("е{rest}"),
                    'о' => format!("ё{rest}"),
                    _ => format!("й{v}"),
                };
                if v.starts_with('е') && glide.is_none() {
                    v = format!("й{v}");
                }
                if v.starts_with("йи") && consonant(false) {
                    v = v.replacen('й', "ь", 1);
                } else if consonant(true) && v.starts_with(['ю', 'я', 'е', 'ё']) {
                    v = format!("ь{v}");
                }
            }
            let soft = v.len() - v.trim_start_matches(['ь', 'й']).len();
            if stress == '1' && !stressed {
                stressed = true;
                if !v[soft..].starts_with('ё') {
                    v.insert(soft, '+');
                }
            } else if stress == '1' && v.starts_with('ё') {
                v = v.replacen('ё', "е", 1); // вторая «ё» стала бы вторым ударением
            }
            out.push(v);
            continue;
        }
        let next = list.get(i + 1);
        out.push(match base {
            "Y" if next.is_some_and(|n| base_vowel(n.0).is_some()) => "Y",
            "NG" if next.is_some_and(|n| n.0 == "K" || n.0 == "G") => "н", // think → синк
            "B" => "б", "CH" => "ч", "D" => "д", "DH" | "Z" => "з", "F" => "ф", "G" => "г", "HH" => "х", "JH" => "дж", "K" => "к",
            "L" => "л", "M" => "м", "N" => "н", "NG" => "нг", "P" => "п", "R" => "р", "S" | "TH" => "с", "SH" => "ш", "T" => "т",
            "V" => "в", "W" => "у", "Y" => "й", "ZH" => "ж",
            _ => "",
        }.into());
    }
    let word = out.concat();
    if list.iter().filter(|s| s.1 != ' ').count() <= 1 { word.replace('+', "") } else { word }
}
