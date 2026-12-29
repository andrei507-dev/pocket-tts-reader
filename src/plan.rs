//! План чтения: деление текста на фразы и паузы, как «Чтение с контекстом» + «Живее» в прежней программе на Python.
use crate::text::stressed;
use fancy_regex::Regex;
use std::sync::LazyLock;

const HEADING_BEFORE_MS: u32 = 1000;
const HEADING_AFTER_MS: u32 = 1500;
const SUBTITLE_BEFORE_MS: u32 = 700;
const HEADING_INNER_MS: u32 = 500;
const SCENE_PAUSE_MS: u32 = 1500;
/// Предел склейки соседних предложений и длины одной фразы: более длинные модель может не дочитать.
const LIMIT: usize = 180;

/// Фраза для синтеза.
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub text: String,
    pub pause: u32,
    pub seed: u64,
}

struct Phrase {
    text: String,
    pause: u32,
    /// «О!» перед «извини»: не склеивается с соседями.
    apart: bool,
}

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
regex!(SENTENCE_GAP, r"(?<=[.!?…])\s+(?![—–-]\s+\+?[а-яё])");
regex!(SCENE, r"^\s*\*(?:\s*\*){2}\s*$");
regex!(BREAK, r"[,;:]\s+|\s+[—–-]\s+");
regex!(SPACES, r"\s+");
regex!(ONLY_O, r"^(?:[—–-]\s*)?\+?[Оо]!$");
regex!(APOLOGY, r"(?i)^(извин(?:\+?и|и́)\.)(?:\s+([—–-]\s+.+))?$");
regex!(NAMED, r"(?i)^(?:пролог|эпилог|вступление|предисловие|послесловие|благодарности|заключение)(?:\s*[:.\-–—]\s*[^\n]+)?$");
regex!(NUMBERED, r"(?i)^(?:глава|часть|книга)\s+(.+?)(?:\s*[:.\-–—]\s+[^\n]+)?[.]?$");
regex!(NUMBER, r"(?i)^(?:\d+(?:-я)?|[ivxlcdm]+)$");

const ORDINALS: &str = " первая вторая третья четвёртая четвертая пятая шестая седьмая восьмая девятая десятая одиннадцатая двенадцатая тринадцатая четырнадцатая пятнадцатая шестнадцатая семнадцатая восемнадцатая девятнадцатая двадцатая тридцатая сороковая пятидесятая шестидесятая семидесятая восьмидесятая девяностая сотая двухсотая трёхсотая трехсотая тысячная ";
const TENS: &str = " двадцать тридцать сорок пятьдесят шестьдесят семьдесят восемьдесят девяносто сто двести триста четыреста пятьсот шестьсот семьсот восемьсот девятьсот тысяча ";

fn found(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

fn count(text: &str) -> usize {
    text.chars().count()
}

fn dashed(text: &str) -> bool {
    text.starts_with(['-', '—', '–'])
}

/// Заголовок: «Глава третья», «Пролог», «Часть II. Название».
pub(crate) fn heading(line: &str) -> bool {
    let clean = crate::text::plain(line);
    let clean = clean.trim();
    if count(clean) > 160 {
        return false;
    }
    if found(&NAMED, clean) {
        return true;
    }
    let Ok(Some(parts)) = NUMBERED.captures(clean) else { return false };
    let number = parts[1].trim().to_lowercase();
    if found(&NUMBER, &number) {
        return true;
    }
    let words: Vec<String> = number.split_whitespace().map(|w| format!(" {w} ")).collect();
    words.split_last().is_some_and(|(last, rest)| ORDINALS.contains(last) && rest.iter().all(|w| TENS.contains(w)))
}

/// Короткая строка под заголовком без знака в конце: дата или подзаголовок.
fn subtitle(line: &str) -> bool {
    let clean = line.trim();
    !clean.is_empty() && count(clean) <= 80 && !dashed(clean) && !clean.ends_with(['.', '!', '?', '…', ':', ';', ','])
}

fn spoken_title(line: &str) -> String {
    let clean = line.trim();
    if clean.ends_with(['.', '!', '?', '…']) { clean.into() } else { format!("{clean}.") }
}

/// Предложения строки: [начало, конец) в байтах.
pub fn sentences(line: &str) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut start = 0;
    for gap in SENTENCE_GAP.find_iter(line).flatten() {
        result.push((start, gap.start()));
        start = gap.end();
    }
    result.push((start, line.len()));
    result
}

/// Предложение длиннее 245 знаков делится на выдохи.
fn breaths(sentence: &str, pause: u32, out: &mut Vec<Phrase>) {
    let mut rest = sentence;
    while count(rest) > 245 {
        let window = &rest[..rest.char_indices().nth(226).map_or(rest.len(), |(i, _)| i)];
        let cut = BREAK
            .find_iter(window)
            .flatten()
            .filter(|m| count(&window[..m.start()]) >= 75)
            .last()
            .or_else(|| SPACES.find_iter(window).flatten().last());
        let Some(cut) = cut.map(|m| m.end()) else { break };
        out.push(Phrase { text: rest[..cut].trim().into(), pause: 110, apart: false });
        rest = rest[cut..].trim();
    }
    out.push(Phrase { text: rest.into(), pause, apart: false });
}

fn phrases(text: &str) -> Vec<Phrase> {
    let mut result: Vec<Phrase> = Vec::new();
    let mut after_heading = false;
    for line in text.lines() {
        let blank = line.trim().is_empty();
        let title = heading(line);
        let sub = after_heading && !title && subtitle(line);
        if !blank {
            after_heading = false;
        }
        if let (true, Some(last)) = (title || sub, result.last_mut()) {
            last.pause = if title { last.pause.max(HEADING_BEFORE_MS) } else { SUBTITLE_BEFORE_MS };
        }
        if found(&SCENE, line) {
            if let Some(last) = result.last_mut() {
                last.pause = SCENE_PAUSE_MS;
            }
            continue;
        }
        if blank {
            continue;
        }
        let paragraph = if title || sub { spoken_title(line) } else { line.trim().into() };
        let parts: Vec<&str> = sentences(&paragraph).into_iter().map(|(a, b)| &paragraph[a..b]).collect();
        let at = |i: usize| parts.get(i).copied().unwrap_or("");
        let mut i = 0;
        while i < parts.len() && !parts[i].is_empty() {
            let (center, right) = (parts[i], at(i + 1));
            let apology = if found(&ONLY_O, center) { APOLOGY.captures(right).ok().flatten() } else { None };
            if let Some(apology) = apology {
                let author = apology.get(2).map(|m| m.as_str());
                let after = author.unwrap_or(at(i + 2));
                result.push(Phrase { text: center.into(), pause: 90, apart: true });
                result.push(Phrase { text: apology[1].into(), pause: if dashed(after) { 320 } else { 240 }, apart: false });
                if let Some(author) = author {
                    breaths(author, 250, &mut result);
                }
                i += 2;
                continue;
            }
            let mut pause = if dashed(right) { 320 } else { 250 };
            if title {
                pause = HEADING_INNER_MS;
            }
            if i > 0 && dashed(center) && !right.is_empty() && center.split_whitespace().count() <= 3 {
                pause = 160;
            }
            breaths(center, pause, &mut result);
            i += 1;
        }
        if let Some(last) = result.last_mut() {
            last.pause = if title || sub { HEADING_AFTER_MS } else { 450 };
            after_heading = title;
        }
    }
    if let Some(last) = result.last_mut() {
        last.pause = 0;
    }
    result
}

/// Соседние предложения абзаца читаются одним куском: модель сама делает переход интонации.
fn group(phrases: Vec<Phrase>) -> Vec<Phrase> {
    let mut result: Vec<Phrase> = Vec::new();
    for phrase in phrases {
        let after_apart = result.len() >= 2 && result[result.len() - 2].apart;
        if let Some(last) = result.last_mut()
            && !last.apart
            && !phrase.apart
            && !after_apart
            && last.pause > 110
            && last.pause < 300
            && !dashed(phrase.text.trim_start_matches([' ', '«', '„', '“', '"']))
            && count(&last.text) + 1 + count(&phrase.text) <= LIMIT
        {
            last.text = format!("{} {}", last.text, phrase.text);
            last.pause = phrase.pause;
        } else {
            result.push(phrase);
        }
    }
    result
}

/// Делит длинную фразу по пунктуации, оставляя слова целыми.
fn split_long(text: &str) -> Vec<String> {
    const ATTACHED: [&str; 19] = [
        "в", "к", "с", "у", "о", "от", "из", "на", "по", "под", "над", "за", "до", "не", "и", "или", "что", "для", "без",
    ];
    let mut parts = Vec::new();
    let mut rest = text;
    while count(rest) > LIMIT {
        let total = count(rest);
        // (начало в знаках, начало и конец в байтах, знаков после)
        let gaps: Vec<(usize, usize, usize, usize)> = SPACES
            .find_iter(rest)
            .flatten()
            .map(|m| (count(&rest[..m.start()]), m.start(), m.end(), count(&rest[m.end()..])))
            .collect();
        let mut candidates: Vec<_> = gaps.iter().filter(|g| (45..=LIMIT).contains(&g.0) && g.3 >= 45).collect();
        if candidates.is_empty() {
            candidates = gaps.iter().filter(|g| g.0 <= LIMIT).collect();
        }
        if candidates.is_empty() {
            candidates = gaps.iter().take(1).collect();
        }
        let middle = (total as f64 / 2.0).min(LIMIT as f64);
        let rank = |g: &&(usize, usize, usize, usize)| {
            let (left, right) = (&rest[..g.1], &rest[g.2..]);
            let punctuation = left.trim_end_matches(['»', '”', '"']).ends_with([',', ';', ':', '.', '?', '!', '…']);
            let dash = right.starts_with("— ") || right.starts_with("– ") || right.starts_with("- ");
            let word = left.split_whitespace().last().unwrap_or("").to_lowercase().replace('\u{301}', "");
            (punctuation || dash, !ATTACHED.contains(&word.as_str()), -(middle - g.0 as f64).abs())
        };
        let mut best: Option<(&(usize, usize, usize, usize), (bool, bool, f64))> = None;
        for gap in candidates {
            let value = rank(&gap);
            if best.as_ref().is_none_or(|(_, top)| value > *top) {
                best = Some((gap, value));
            }
        }
        let Some((gap, _)) = best else { break };
        parts.push(rest[..gap.1].to_owned());
        rest = &rest[gap.2..];
    }
    parts.push(rest.to_owned());
    parts
}

/// Весь план: фразы с ударениями, паузами после них и зерном для модели.
pub fn units(text: &str) -> Vec<Unit> {
    let mut result = Vec::new();
    for (index, phrase) in group(phrases(text)).into_iter().enumerate() {
        let parts = split_long(&stressed(&phrase.text));
        let last = parts.len() - 1;
        for (offset, text) in parts.into_iter().enumerate() {
            let pause = if offset == last { phrase.pause } else { 110 };
            result.push(Unit { text, pause, seed: (52 + index + offset) as u64 });
        }
    }
    result
}
