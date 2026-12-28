//! Буква «ё»: словарь бесспорных слов, правила для «все/всё» и редких пар, остальное — Silero.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, RwLock};

use anyhow::{Context, Result};

use super::accent::Accent;
use super::morph::{self as g, Morph, Parse, Tag};
use super::util::*;

/// Пары, которые решают правила: Silero в них ошибается или их не знает.
const PAIRS: [&str; 7] = ["небо", "совершенный", "села", "мел", "ведро", "падеж", "берет"];
/// Слова, где «ё» от Silero почти всегда лишняя.
const SKIP: &str = " королева королевой королеве королеву королев путевые путевых путевой путевого путевая ";
const DIRECT: &str = "ещё её своё моё твоё идёт живёт несёт ведёт даёт поёт ждёт зовёт растёт упадёт лёд слёзы";
/// Ниже этой уверенности Silero слово пишется по словарю.
const DOUBT: f32 = 0.8;

rx!(RUSSIAN, WORD);
rx!(HYPERCORRECT, r"\A(?:(?:афёр|опёк)(?:ы|и|е|у|ой|ою|ам|ами|ах)|гренадёр(?:а|у|ом|е|ы|ов|ам|ами|ах))\z");
rx!(NEM_PREPOSITION, r"(?i)(?:\A|[^а-яё])(?:в|во|о|об|обо|на|при)[^\S\n]+\z");
rx!(TO_DEVIL, r"(?i)(?:\A|[^а-яё])(?:к|ко|ни)[^\S\n]+\z");
rx!(LETTERS, "[а-яё]+");
rx!(HYPHENED, "[а-яё]+(?:-[а-яё]+)*");
rx!(VSE_TOKENS, r"[А-Яа-яЁё]+(?:-[А-Яа-яЁё]+)*|[^\sА-Яа-яЁё]");
rx!(VSE_ABOUT, r"(?i)(?:\A|[^а-яё])(?:о|об|обо)[^\S\n]+[а-яё]+[^\S\n]+[а-яё]+[^\S\n]*\z");
rx!(BERET_NOUN, r"(?i)\b(?:(?:снять|снял[аи]?|сними|надел[аи]?|надеть|надень|носил[аи]?|примерил[аи]?|поправил[аи]?|стянул[аи]?)(?:[ \t]+(?:этот|мой|твой|свой))?|лежал|висел|шерстяной|вязаный|фетровый|краповый|малиновый|голубой|ч[её]рный)[ \t]+\z");
rx!(BERET_TAKEN, r"(?i)\b(?:он|она|кто)[ \t]+бер[её]т[ \t]+\z");
rx!(BERET_SUBJECT, r"(?i)\b(?:он|она|кто)[ \t]+\z");
rx!(BERET_OBJECT, r"(?i)\A[ \t]+(?:берет|книгу|сумку|ключи|билет|трубку|слово|верх|начало)\b");
rx!(TWO_WORDS, r"(?i)[а-яё][^\S\n]+[а-яё-]+[^\S\n]+\z");
rx!(PALATE, r"(?i)язык|обж[её]г|обожг|\bрт[ау]\b|\bрот\b|зуб|д[её]сн|горл|глотк|мягк|тв[её]рд");
rx!(LIVESTOCK, r"(?i)\A(?:скот|овец|коров|лошад|свиней|птиц|кур\b|рогат|поголовь)");
rx!(DONE_FORMS, r"\Aсовершенн(?:ый|ого|ому|ым|ом|ая|ой|ую|ое|ые|ых|ыми)\z");
rx!(COMPOUND_NEXT, r"(?i)\A-(?!(?:то|таки|же|ка)(?![а-яё]))[а-яё]");
rx!(EXPIRED, r"\Aист[её]кш[а-я]+\z");
rx!(TIME, "срок|врем|год|месяц|недел|сутк|минут|час|период");
rx!(LED, r"\A[а-я]*ведш[а-я]*\z");
rx!(SENTENCE_EDGE, r"[.!?…\n]");

fn one_of(list: &str, word: &str) -> bool {
    !word.is_empty() && list.split(' ').any(|w| w == word)
}

/// Лишняя «ё»: «афёра», «опёка» → слово с «е».
fn hypercorrect(word: &str) -> Option<String> {
    (["афёра", "опёка", "гренадёр", "бытиё"].contains(&word) || word.contains('ё') && has(&HYPERCORRECT, word)).then(|| no_yo(word))
}

/// Вариант с регистром исходного слова.
fn cased(original: &str, value: &str) -> String {
    if original.chars().count() > 1 && is_upper(original) {
        value.to_uppercase()
    } else if starts_upper(original) {
        capitalize(value)
    } else {
        value.into()
    }
}

/// «черт лица», «общих черт» — иначе «чёрт побери».
fn chert(left: &str, right: &str) -> &'static str {
    let (left, right) = (left.to_lowercase(), right.to_lowercase());
    let next = all(&LETTERS, &right).first().copied().unwrap_or("");
    let previous = all(&LETTERS, &left).last().copied().unwrap_or("");
    let traits = one_of("лица лиц характера внешности сходства личности стиля поведения облика почерка", next)
        || one_of("несколько много ряд ряда пять шесть двух трех трёх этих тех всех своих", previous)
        || previous.ends_with("ых") || previous.ends_with("их");
    if traits { "черт" } else { "чёрт" }
}

fn plural_verbs(word: &str, morph: &Morph) -> Vec<Parse> {
    morph.parse(word).iter().filter(|p| p.tag.all(g::VERB | g::PLUR)).cloned().collect()
}

/// «устали», «пришли»: дополнения «всё» у таких глаголов не бывает.
fn came_all(word: &str, morph: &Morph) -> bool {
    let verbs = plural_verbs(word, morph);
    !verbs.is_empty() && verbs.iter().all(|p| p.tag.all(g::INTR | g::PERF))
}

/// «все» или «всё» по соседним словам; None — правило не знает.
fn vse(left: &str, right: &str, morph: &Morph) -> Option<&'static str> {
    const WE: &str = "мы вы они";
    const PRONOUNS: &str = "мы вы они я ты он она";
    let tokens: Vec<String> = all(&VSE_TOKENS, right).into_iter().map(str::to_lowercase).collect();
    let next = tokens.first().map_or("", |t| t);
    let left_lower = left.to_lowercase();
    let previous = all(&LETTERS, &left_lower);
    let p1 = previous.last().copied().unwrap_or("");
    if next == "," && tokens.get(1).is_some_and(|t| one_of("что чего чем", t)) {
        return Some("всё"); // «всё, что знаешь»
    }
    if !next.starts_with(char::is_alphabetic) {
        let all_of_them = one_of("как не почти мы вы они", p1) // «далеко не все,»
            || !p1.is_empty() && came_all(p1, morph) // «пришли все, кроме Ивана»
            || has(&VSE_ABOUT, left) && !previous.iter().any(|w| one_of(PRONOUNS, w))
                && plural_verbs(p1, morph).iter().any(|p| !p.tag.any(g::PER1)); // «об этом знают все»
        return all_of_them.then_some("все");
    }
    if next == "дома" && p1 == "не" {
        return Some("все"); // «у него не все дома»
    }
    if one_of("еще ещё же более менее больше меньше равно таки так также это", next) {
        return Some("всё");
    }
    if one_of(WE, next) {
        return Some("все");
    }
    if one_of("новые новых", next) {
        return None; // «всё новые средства» и «все новые машины»
    }
    let tag = morph.tag(next);
    if tag.any(g::COMP) {
        return Some("всё"); // «всё чаще»
    }
    if tag.any(g::NOUN | g::ADJF | g::PRTF) && tag.any(g::NOMN | g::ACCS) {
        if tag.any(g::PLUR) {
            return Some("все"); // «все исторические этапы»
        }
        if tag.all(g::SING | g::NEUT) {
            return Some("всё"); // «всё пространство»
        }
    }
    if one_of(WE, p1) {
        if came_all(next, morph) {
            return Some("все"); // «мы все устали»
        }
        let clause = tokens.len() > 2 && tokens[1] == ","
            && one_of("как что где куда откуда кто кого почему зачем когда чем какой какая какие", &tokens[2]);
        let know = "знать понимать понять помнить видеть слышать узнать увидеть услышать";
        if clause && plural_verbs(next, morph).iter().any(|p| one_of(know, &p.normal)) {
            return Some("все"); // «мы все знаем, как пройти»
        }
    }
    // Глагол во множественном числе, можно через наречия: «все замерли», «все уже поют».
    for word in tokens.iter().take(4) {
        if !word.starts_with(char::is_alphabetic) {
            return None;
        }
        let tag = morph.tag(word);
        if tag.any(g::VERB | g::PRTS | g::ADJS) {
            let plural = tag.any(g::PLUR) && !tag.all(g::VERB | g::PER1);
            return (plural && !one_of(PRONOUNS, p1)).then_some("все"); // «мы всё поняли» решает Silero
        }
        let skip = "уже сразу же ведь только вместе одновременно немножко постоянно тогда теперь давно по-разному прилично тут там вдруг";
        if !one_of(skip, word) && !tag.any(g::ADVB | g::PRCL) {
            return None;
        }
    }
    None
}

/// Слова из PAIRS и формы «совершенный»: `word` — строчными, без «ё».
fn rare(word: &str, before: &str, after: &str, morph: &Morph) -> String {
    let (left_text, right_text) = (before.to_lowercase(), after.to_lowercase());
    let (left, right) = (all(&HYPHENED, &left_text), all(&HYPHENED, &right_text));
    let p1 = left.last().copied().unwrap_or("");
    let n1 = right.first().copied().unwrap_or("");
    let tag = |w: &str| if w.is_empty() { None } else { Some(morph.tag(w)) };
    let is = |t: Option<Tag>, f: &dyn Fn(Tag) -> bool| t.is_some_and(f);
    match word {
        "небо" => {
            let near = [&left[left.len().saturating_sub(6)..], &right[..right.len().min(6)]].concat().join(" ");
            if has(&PALATE, &near) { "нёбо" } else { word }.into()
        }
        "падеж" => if has(&LIVESTOCK, n1) || has(&LIVESTOCK, p1) { "падёж" } else { word }.into(),
        "мел" => {
            // «Дворник мёл двор», но «взял мел», «как мел».
            let subject = is(tag(p1), &|t| t.any(g::NOUN | g::NPRO) && t.any(g::NOMN) && !t.any(g::PLUR));
            if subject && !after.trim_start().starts_with([',', '.', '!', '?', '…']) { "мёл" } else { word }.into()
        }
        "села" => {
            let villages = one_of("все эти те многие некоторые наши ваши соседние окрестные родные", p1)
                || is(tag(p1), &|t| t.any(g::ADJF | g::PRTF) && t.any(g::PLUR))
                || is(tag(n1), &|t| t.all(g::VERB | g::PLUR));
            if villages { "сёла" } else { word }.into()
        }
        "берет" => {
            let verb = "берёт".to_owned();
            if has(&BERET_NOUN, before) || has(&BERET_TAKEN, before) {
                return word.into();
            }
            if has(&BERET_SUBJECT, before) && has(&BERET_OBJECT, after) {
                return verb;
            }
            // «надела красный берет»
            let worn = left.len() > 1
                && is(tag(p1), &|t| t.all(g::ADJF | g::SING | g::MASC) && !t.any(g::APRO | g::ANUM) && t.any(g::NOMN | g::ACCS))
                && is(tag(left[left.len() - 2]), &|t| t.any(g::VERB | g::INFN | g::GRND))
                && has(&TWO_WORDS, before);
            if worn || one_of("был этот мой твой свой его ее её их новый старый ваш наш", p1) { word.into() } else { verb }
        }
        _ if word.starts_with("совершенн") => {
            let by = "им ею ей ими мной мною нами вами тобой собой кем кем-то когда-то ночью днём днем утром вечером сегодня \
                      накануне ранее прежде давно недавно вчера";
            // «совершённое преступником»; «совершенным дурачком» — просто согласование.
            let done = one_of(by, n1)
                || !(word.ends_with("ым") || word.ends_with("ой") || word.ends_with("ыми"))
                    && is(tag(n1), &|t| t.all(g::NOUN | g::ABLT));
            if done { word.replacen("совершенн", "совершённ", 1) } else { word.into() }
        }
        _ => word.into(),
    }
}

/// Где словарь pymorphy даёт «ё» зря или спорно.
const MORPH_SKIP: &str = "издалека лету сбоев околесица околесицу околесицы околесице околесицей счетах счетам счетами жернова \
жерновов жерновам жерновами жерновах далеки";

pub struct Yo {
    fixed: HashMap<String, String>,
    cache: RwLock<HashMap<String, Option<String>>>,
}

static SILERO_SKIP: LazyLock<HashSet<&str>> = LazyLock::new(|| SKIP.split_whitespace().chain(PAIRS).collect());

impl Yo {
    pub fn open(list: &Path) -> Result<Self> {
        let list = std::fs::read_to_string(list).with_context(|| format!("не читается {}", list.display()))?;
        let mut fixed: HashMap<String, String> = list.lines().chain(DIRECT.split(' ')).map(|w| (no_yo(w), w.to_owned())).collect();
        fixed.remove("всех");
        Ok(Self { fixed, cache: RwLock::default() })
    }

    /// Написание с «ё» по словарю OpenCorpora: «чёрным», «жильё».
    fn by_morph(&self, word: &str, morph: &Morph) -> Option<String> {
        if one_of(MORPH_SKIP, word) || has(&LED, word) {
            return None;
        }
        if let Some(found) = self.cache.read().unwrap().get(word) {
            return found.clone();
        }
        let found = with_yo(word, morph);
        self.cache.write().unwrap().insert(word.into(), found.clone());
        found
    }

    /// Что Silero думает о парах «е/ё»: место слова → (вариант, уверенность).
    fn silero(&self, text: &str, accent: &Accent) -> HashMap<usize, (String, f32)> {
        let wanted = |w: &str| accent.yo_pairs.contains(w) && !SILERO_SKIP.contains(w);
        let mut found = HashMap::new();
        let mut start = 0;
        for (sentence, gap) in super::accent::sentences(text) {
            if RUSSIAN.find_iter(sentence).map_while(Result::ok).any(|w| wanted(&w.as_str().to_lowercase())) {
                for hit in accent.homographs(sentence, wanted) {
                    found.insert(start + hit.start, (hit.variant.replace('+', ""), hit.sure));
                }
            }
            start += sentence.len() + gap.len();
        }
        found
    }

    /// `decided` — места, где «е/ё» уже решены словарём фраз.
    pub fn run(&self, text: &str, decided: &[(usize, usize)], morph: &Morph, accent: &Accent) -> String {
        let solved = self.silero(text, accent);
        sub(&RUSSIAN, text, |m| {
            let raw = group(m, 0);
            let (start, end) = span(m);
            if inside(decided, (start, end)) {
                return raw.into();
            }
            let word = raw.to_lowercase();
            let left = |n| last_line(before(text, start, n));
            let right = |n| first_line(after(text, end, n));
            let compound = ["тёмно", "чёрно", "жёлто", "зелёно", "взлётно", "ликёро"].iter().find(|w| no_yo(w) == word);
            if let Some(value) = compound.filter(|_| has(&COMPOUND_NEXT, &text[end..])) {
                return cased(raw, value);
            }
            if let Some(value) = hypercorrect(&word) {
                return cased(raw, &value);
            }
            match word.as_str() {
                "нем" => return if has(&NEM_PREPOSITION, left(12)) { cased(raw, "нём") } else { raw.into() },
                "черту" if has(&TO_DEVIL, before(text, start, 6)) => return cased(raw, "чёрту"),
                "черт" => return cased(raw, chert(left(30), right(30))),
                "все" if text[end..].starts_with("-таки") => return cased(raw, "всё"),
                "все" => {
                    if let Some(value) = vse(left(30), right(80), morph) {
                        return cased(raw, value);
                    }
                }
                _ => {}
            }
            if let Some((variant, sure)) = solved.get(&start) {
                // Неуверенный Silero чаще ошибается в сторону «ё»: тогда решает словарь.
                return cased(raw, if *sure < DOUBT { self.fixed.get(&word).unwrap_or(&word) } else { variant });
            }
            if PAIRS.contains(&word.as_str()) || has(&DONE_FORMS, &word) {
                return cased(raw, &rare(&word, left(240), right(240), morph));
            }
            if has(&EXPIRED, &word) {
                let around = format!("{}{raw}{}", SENTENCE_EDGE.split(before(text, start, 150)).filter_map(Result::ok).last().unwrap_or(""),
                                     SENTENCE_EDGE.split(after(text, end, 150)).filter_map(Result::ok).next().unwrap_or(""));
                if has(&TIME, &around.to_lowercase().replace('+', "")) {
                    return if word.contains('ё') { cased(raw, &no_yo(&word)) } else { raw.into() };
                }
            }
            if word.contains('ё') {
                return raw.into();
            }
            match self.fixed.get(&word).cloned().or_else(|| self.by_morph(&word, morph)) {
                Some(value) if value != word && hypercorrect(&value).is_none() => cased(raw, &value),
                _ => raw.into(),
            }
        })
    }
}

fn with_yo(word: &str, morph: &Morph) -> Option<String> {
    let parses = morph.parse(word);
    if !parses.iter().all(|p| morph.is_known(p)) {
        return None;
    }
    let spellings = |p: &Parse| -> HashSet<String> {
        morph.forms(p).into_iter().map(|f| f.0).filter(|f| no_yo(f) == word).collect()
    };
    let every: HashSet<String> = parses.iter().flat_map(spellings).collect();
    let yo: Vec<&String> = every.iter().filter(|s| s.contains('ё')).collect();
    if yo.is_empty() {
        return None;
    }
    if yo.len() == 1 && every.len() == 1 {
        return Some(yo[0].clone());
    }
    let top: Vec<String> = spellings(&parses[0]).into_iter().filter(|s| s.contains('ё')).collect();
    (parses[0].normal.contains('ё') && top.len() == 1).then(|| top[0].clone())
}
