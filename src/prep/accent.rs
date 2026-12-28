//! Ударения предложения: грамматика (таблица AOT), омографы (фразы-подсказки и BERT Silero),
//! остальные слова (нейросеть Silero) и системный словарь. По ruvoice_stress из RuVoice TTS (CC BY-NC-SA).
use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, ensure};

use super::util::*;
use crate::silero::{Marked, Silero};

// После «буква + точка» текст не делится: правила и пороги подобраны на таких длинных кусках.
rx!(SENTENCE_END, r"(?i)(?<=[.!?…])(?<![а-яёa-z]\.)\s+");

/// Куски текста для модели и промежутки после них.
pub fn sentences(text: &str) -> Vec<(&str, &str)> {
    let (mut out, mut start) = (Vec::new(), 0);
    for m in SENTENCE_END.find_iter(text).map_while(Result::ok) {
        out.push((&text[start..m.start()], m.as_str()));
        start = m.end();
    }
    out.push((&text[start..], ""));
    out
}

const NOM: u8 = 1;
const GEN: u8 = 2;
const ACC: u8 = 8;

/// Таблица AOT: слово → падежи, род, число. Записи по 12 байт, отсортированы по хэшу слова.
struct Table(Vec<u8>);

impl Table {
    /// 0 — слова в таблице нет.
    fn tags(&self, word: &str) -> u32 {
        let mut hash = 0xcbf29ce484222325u64;
        for b in no_yo(&word.to_lowercase()).bytes() {
            hash = (hash ^ b as u64).wrapping_mul(0x100000001b3);
        }
        let hash = hash as i64;
        let (mut low, mut high) = (0, self.0.len() / 12);
        while low < high {
            let at = (low + high) / 2;
            let row = &self.0[at * 12..at * 12 + 12];
            match i64::from_le_bytes(row[..8].try_into().unwrap()).cmp(&hash) {
                std::cmp::Ordering::Less => low = at + 1,
                std::cmp::Ordering::Greater => high = at,
                std::cmp::Ordering::Equal => return u32::from_le_bytes(row[8..].try_into().unwrap()),
            }
        }
        0
    }
    fn is_noun(&self, word: &str) -> bool {
        self.tags(word) & 1 != 0
    }
}

fn is_adjective(t: u32) -> bool {
    t & 14 != 0
}

fn noun_cases(t: u32, plural: bool) -> u8 {
    (t >> if plural { 14 } else { 8 }) as u8 & 63
}

/// `gender` — 0, 1, 2: мужской, женский, средний.
fn adjective_cases(t: u32, gender: usize, plural: bool) -> u8 {
    (t >> if plural { 14 } else { [8, 20, 26][gender] }) as u8 & 63
}

fn genders(t: u32) -> Vec<usize> {
    let found: Vec<usize> = (0..3).filter(|g| t >> (4 + g) & 1 != 0).collect();
    if found.is_empty() { vec![0, 1, 2] } else { found }
}

const GEN_GOV: &str = "с со из изо от ото у до без безо для около вдоль возле мимо после кроме вокруг против среди из-за из-под ради \
вместо подле близ накануне вне насчёт насчет ввиду вследствие позади впереди посреди сверх свыше внутри внутрь вроде два две три \
четыре полтора полторы нет";
const QUANT_GOV: &str = "мало много немного немало больше меньше достаточно сколько столько полно";
const QUANT_NEXT: &str = "нет мало много немного достаточно больше меньше немало хватает хватало хватит";
const VERB_PL: &str = "глаза руки слова ноги цены голоса войска слезы губы звезды трубы окна стены яйца острова весла колеса леса \
ордена поля свечи судьбы";
const NEG: &str = "не нет ни";
const INIT_PL: &str = "глаза руки слова губы ноги ворота стены лица окна дела тела облака горы ноздри войска стрелы письма копы яйца \
леса свечи толпы цены пятна доски берега трубы семена реки семьи колокола";
const SAM_PLACE: &str = "до от у с со из к ко около возле подле мимо вокруг вплоть того этого самого";
const POSS_PL: &str = "глаза слова губы яйца окна ноги трубы войска";
const POSS_PRON: &str = "его её ее их мои твои свои наши ваши чьи";
const SUBJ_ADV: &str = "глаза руки слова ноги цены войска губы яйца свечи";
const NOT_ADVERB: &str = "и а но или же ли я ты он она оно мы вы они";
const PREP_OTHER: &str = "в во на за под подо через про сквозь о об обо по при к ко над надо перед передо между меж";
const LOC_PREP: &str = "в во на при";
const PRONOUNS: &str = "я ты он она оно мы вы они";
const POSSESSIVE: &str = "его её ее их";
const PRON_ADJ_LIKE: &str = "чем кем ничем никем ним нём нем ней ей ею нею мной тобой собой";
const NOT_ADJECTIVE: &str = "его него чего кого ничего никого некого нечего всего сего много немного итого отчего оттого";
const SIZE_WORDS: &str = "размером высотой ростом величиной длиной шириной толщиной весом";
const COUNT: &str = "два две три четыре оба обе полтора полторы";
const DUAL: &str = "два две три четыре оба обе полтора";
const NOT_VERB: &str = "ли или бы же уж ль ведь здесь хоть чуть пусть ей ней ею нею мной мною тобой тобою собой собою ним нём нем тем \
всем этим одним своим моим твоим нашим вашим каким таким самим кем чем ничем никем своей моей твоей нашей вашей всей чьей самой";

fn one_of(list: &str, word: &str) -> bool {
    !word.is_empty() && list.split(' ').any(|w| w == word)
}

rx!(VERB_END, r"\A[а-яё]+([её]т|ит|ут|ют|ат|ят|[её]шь|ишь|[её]м|им|[её]те|ите|л|ла|ло|ли|ть|ти|чь|ай|яй|уй|юй|ой|ей|йте|ся|сь)\z");
rx!(PARTICIPLE_ANY, r"\A[а-яё]+((вш|ющ|ущ|ащ|ящ)[а-яё]+|(нн|н|т|ск|ш|щ)(ой|ей|ый|ий))\z");
rx!(GEN_VERB, r"\A[а-яё]*(дости|косн|каса|лиш|бо[иея]|опас|избе|сторон|слуша|проси|спроси|требов|треб|доби|добе|дожид|было|прибыло)[а-яё]*\z");
rx!(PHASE, r"\A(нач(ал[аио]?|ать|ав|ина[а-яё]+|н[а-яё]+)|ста(л[аио]?|ть|в|н(у|ем|ет|ут|ешь|ете|ь|ьте))|продолж[а-яё]+|перест(ал[аио]?|ать|ав|ан[а-яё]+)|прекра[тщ][а-яё]+|конч(ил[аи]?|ать|ай|айте)|брос(ил[аи]?|ить|ь|ьте|ив)|приня(лся|лась|лись|ться)|прим(ется|усь|емся|утся)|буд(у|ешь|ет|ем|ете|ут))\z");
rx!(VERB_PL_END, r"\A[а-яё]+(ут|ют|ат|ят|ли)(ся|сь)?\z");
rx!(OBLIQUE_END, r"\A[а-яё]+(ых|их|ого|его|ой|ей|ом|ем|ами|ями|ах|ях|ам|ям|ою|ею|ую|ов|ев)(ся)?\z");
rx!(ADJ_PL, r"\A[а-яё]+(ые|ие|ых|их)\z");
rx!(NOM_PL, r"\A[а-яё]+(ые|ие)\z");
rx!(PARTICIPLE_PL, r"\A[а-яё]+((вш|ш|щ)ие|(нн|т|м)ые)\z");
rx!(PASSIVE_PL, r"\A[а-яё]+(нн|т|м)ые\z");
rx!(GEN_ADJ, r"\A(лишённ|лишенн|полн)(ый|ая|ое|ые|ого|ой|ых|ым|ыми|ую|ому|ом)\z");
rx!(ACC_VERB, r"\A(преврат|превращ|брос|попа[лдсв]|сун|стуч|стукн|закова|заков|ломи|влет|вбе[жг]|ворв|кинул|швыр|толкн|во(шёл|шел|шла|шли|йти|йд)|заман|улов|пойма|разворач|вгляд|загляд)[а-яё]*\z");
rx!(PRP_ADJ, r"\A[а-яё]+(ом|ем|ой|ей)(ся)?(-то)?\z");
rx!(SAM_NAME, r"(?i)самого\s+(\w)");
rx!(GRAM_WORD, r"(?i)[а-яё+-]+|[0-9]+");
rx!(PLUS_WORD, r"(?i)[а-яё+]+");

rx!(EXTRA, r"[^a-zA-Zа-яА-ЯёЁ0-9\s.,!?-]");
rx!(SPACES, r"\s+");
rx!(DOUBLE_DASH, r"-{2,}");
rx!(REPEAT_STOP, r"([.!?])\1+");
rx!(REPEAT_COMMA, r",{2,}");
rx!(SPACE_BEFORE, r"\s+([.,!?])");
rx!(SPACE_AFTER, r"([.,!?])(?=[^\s])");

/// Половина предложения вокруг омографа в том виде, на котором обучали модель.
fn clean_side(text: &str, left: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut t = sub(&EXTRA, text, |_| String::new());
    let steps: [(&Regex, &str); 9] = [(&SPACES, " "), (&DOUBLE_DASH, " - "), (&REPEAT_STOP, "$"), (&REPEAT_COMMA, ","),
        (&SPACE_BEFORE, "$"), (&REPEAT_STOP, "$"), (&REPEAT_COMMA, ","), (&SPACE_AFTER, "$ "), (&SPACES, " ")];
    for (re, to) in steps {
        t = sub(re, &t, |m| to.replace('$', group(m, 1)));
    }
    let t = t.trim();
    if left {
        return capitalize(t.trim_start_matches([' ', '.', ',', '!', '?', '-']));
    }
    let mut chars = t.chars();
    let mut out: String = chars.next().into_iter().collect();
    out += &chars.as_str().to_lowercase();
    if !out.is_empty() && !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Омограф предложения и выбранный вариант с «+».
pub struct Hit {
    pub start: usize,
    pub end: usize,
    pub word: String,
    pub variant: String,
    pub sure: f32,
    /// Решила нейросеть, а не фраза-подсказка.
    neural: bool,
}

/// Кто поставил ударение: сомнения последнего предложения.
#[derive(Clone, Copy, PartialEq)]
pub enum Source {
    Homograph,
    Network,
}
pub type Doubts = HashMap<String, Source>;

pub struct Accent {
    net: Silero,
    table: Table,
    vocab: HashMap<String, usize>,
    pad: usize,
    marks: [usize; 2],
    exceptions: HashMap<String, (usize, Option<usize>)>,
    homographs: HashMap<String, [String; 2]>,
    /// Фразы-подсказки: слово → варианты по порядку и их фразы.
    hints: HashMap<String, Vec<(String, Vec<String>)>>,
    gram: HashMap<String, HashMap<String, String>>,
    pub dictionary: HashMap<String, String>,
    /// Омографы, где один вариант с «ё», а другой без.
    pub yo_pairs: HashSet<String>,
}

pub const BIG: &str = "большая большую большие больших большим большими";

fn first_max(x: &[f32]) -> usize {
    (0..x.len()).fold(0, |best, i| if x[i] > x[best] { i } else { best })
}

/// Регистр букв `word` на буквах `value`; «+» остаются на местах.
fn like(word: &str, value: &str) -> String {
    let mut case = word.chars();
    value.chars()
        .map(|c| match c {
            '+' => c,
            _ => match case.next() {
                Some(w) if !w.is_lowercase() => c.to_uppercase().next().unwrap_or(c),
                _ => c,
            },
        })
        .collect()
}

impl Accent {
    /// `stress` — папка моделей и таблиц, `dictionary` — системный словарь ударений.
    pub fn open(stress: &Path, dictionary: &Path) -> Result<Self> {
        let read = |path: &Path| std::fs::read(path).with_context(|| format!("не читается {}", path.display()));
        let mut o: serde_json::Value = serde_json::from_slice(&read(&stress.join("silero_ru.json"))?)?;
        let bert = o["bert"].take();
        let exceptions: HashMap<String, (usize, i64)> = serde_json::from_value(o["exceptions"].take())?;
        let raw: HashMap<String, Vec<String>> = serde_json::from_value(o["homodict"].take())?;
        let phrases: HashMap<String, Vec<(String, String)>> = serde_json::from_value(o["phrases"].take())?;
        let mut homographs = HashMap::new();
        let mut yo_pairs = HashSet::new();
        for (word, mut variants) in raw {
            variants.sort();
            let yo = variants.iter().filter(|v| v.contains('ё')).count();
            if !word.contains('ё') && yo > 0 && yo < variants.len() {
                yo_pairs.insert(word.clone());
            }
            let mut v = variants.into_iter();
            homographs.insert(word, [v.next().context("пустой омограф")?, v.next().context("омограф с одним вариантом")?]);
        }
        let hints = phrases.into_iter().map(|(word, list)| {
            let mut variants: Vec<(String, Vec<String>)> = Vec::new();
            for (phrase, variant) in list {
                let phrase = phrase.replace(&word, &format!("[HOMO] {word} [/HOMO]")).trim().to_lowercase();
                match variants.iter_mut().find(|v| v.0 == variant) {
                    Some(v) => v.1.push(phrase),
                    None => variants.push((variant, vec![phrase])),
                }
            }
            (word, variants)
        }).collect();
        let list = String::from_utf8(read(dictionary)?)?;
        let dictionary = entries(&list)
            .filter_map(|(_, l)| {
                let mut w = l.split_whitespace();
                Some((w.next()?.to_lowercase(), w.next()?.to_lowercase()))
            })
            .collect();
        let vocab: HashMap<String, usize> = serde_json::from_value(bert["vocab"].clone())?;
        let id = |name: &str| bert[name].as_u64().map(|x| x as usize).context("нет номера служебного слова");
        let table = read(&stress.join("morph.bin"))?;
        ensure!(table.len() % 12 == 0, "таблица морфологии повреждена");
        Ok(Self {
            net: Silero::open(stress)?,
            table: Table(table),
            pad: id("pad")?,
            marks: [id("homo_start")?, id("homo_end")?],
            vocab,
            exceptions: exceptions.into_iter().map(|(w, (s, y))| (w, (s, usize::try_from(y).ok()))).collect(),
            homographs,
            hints,
            gram: serde_json::from_value(o["gram"].take())?,
            dictionary,
            yo_pairs,
        })
    }

    fn verb_like(&self, w: &str) -> bool {
        !w.is_empty() && has(&VERB_END, w) && !has(&PARTICIPLE_ANY, w) && !has(&GEN_VERB, w) && !one_of(NOT_VERB, w) && self.table.tags(w) == 0
    }

    fn adverb_like(&self, w: &str) -> bool {
        !w.is_empty() && !one_of(NOT_ADVERB, w) && !one_of(NEG, w) && !one_of(DUAL, w) && !self.verb_like(w) && !self.table.is_noun(w)
    }

    /// «руки не было» в начале предложения — родительный падеж.
    fn starts_genitive(&self, next: &str, next2: &str, rest: &[&str]) -> bool {
        if rest.iter().any(|w| one_of(NEG, &w.to_lowercase())) || has(&GEN_VERB, next) || has(&GEN_VERB, next2) {
            return true;
        }
        if next.is_empty() {
            return false;
        }
        let t = self.table.tags(next);
        let noun = t & 1 != 0;
        if is_adjective(t) && !noun {
            return adjective_cases(t, 0, true) & (NOM | ACC) == 0;
        }
        noun && (noun_cases(t, false) | noun_cases(t, true)) & GEN == 0
    }

    /// «вдоль стен+ы», «высокие ст+ены»: ударение по соседним словам.
    fn grammar(&self, sentence: &str) -> String {
        let mut names = SAM_NAME.captures_iter(sentence).map_while(Result::ok).map(|m| starts_upper(group(&m, 1)));
        let words: Vec<(usize, usize)> = GRAM_WORD.find_iter(sentence).map_while(Result::ok).map(|m| (m.start(), m.end())).collect();
        let raw = |i: usize| &sentence[words[i].0..words[i].1];
        let touching = |a: usize, b: usize| sentence[a..b].chars().all(char::is_whitespace);
        let mut out = String::with_capacity(sentence.len() + 16);
        let mut copied = 0;
        let (mut prev, mut prev2, mut prev3, mut prev4) = (String::new(), String::new(), String::new(), String::new());
        let mut chain = String::new();
        let mut prev_at: Option<(usize, usize)> = None;
        // Место в готовом тексте, где стоит предыдущее слово.
        let mut prev_out = 0;
        for (i, &(start, end)) in words.iter().enumerate() {
            let w = match raw(i).parse::<u64>() {
                Ok(n) if n % 100 / 10 != 1 && (2..=4).contains(&(n % 10)) => ["два", "три", "четыре"][n as usize % 10 - 2].to_owned(),
                _ => raw(i).to_lowercase(),
            };
            let adjacent = prev_at.is_some_and(|p| touching(p.1, start));
            let next = if i + 1 < words.len() && touching(end, words[i + 1].0) { raw(i + 1).to_lowercase() } else { String::new() };
            let next2 = if !next.is_empty() && i + 2 < words.len() && touching(words[i + 1].1, words[i + 2].0) {
                raw(i + 2).to_lowercase()
            } else {
                String::new()
            };
            // «все» перед словом только во множественном числе
            let mut all_of = adjacent && prev == "все" && {
                let t = self.table.tags(&w.replace('+', ""));
                t & 0x24000 != 0 && t & 0xFFF03F00 == 0
            };
            out.push_str(&sentence[copied..start]);
            copied = end;
            let mut mine = raw(i).to_owned();
            if let Some(e) = self.gram.get(&w) {
                let rest = || (i + 1..words.len()).map(raw).collect::<Vec<_>>();
                let gap = prev_at.map(|p| &sentence[p.1..start]);
                let prevs = [prev.as_str(), &prev2, &prev3, &prev4];
                if let Some(pick) = self.choose(&w, e, adjacent, gap, prevs, &chain, (&next, &next2), rest) {
                    mine = like(raw(i), pick);
                    all_of |= prev == "все" && e.get("p").is_some_and(|p| p == pick);
                }
            } else if w == "самого" && !next.is_empty() && names.next().unwrap_or(false) && !one_of(SAM_PLACE, &prev) {
                mine.insert("самог".len(), '+');
            }
            if all_of {
                out.insert(prev_out + "вс".len(), '+');
            }
            if !(adjacent && has(&ADJ_PL, &w) && has(&ADJ_PL, &prev)) {
                chain = prev.clone();
            }
            prev_out = out.len();
            out.push_str(&mine);
            (prev4, prev3, prev2, prev) = (prev3, prev2, prev, w);
            prev_at = Some((start, end));
        }
        out.push_str(&sentence[copied..]);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn choose<'a>(&self, w: &str, e: &'a HashMap<String, String>, adjacent: bool, gap: Option<&str>, prevs: [&str; 4], chain: &str,
                  (next, next2): (&str, &str), rest: impl Fn() -> Vec<&'a str>) -> Option<&'a str> {
        let [prev, prev2, prev3, _] = prevs;
        let get = |k: &str| e.get(k).map(|v| v.as_str());
        let (gen_, plural) = (get("g"), get("p"));
        let plural_verb = |v: &str| self.verb_like(v) && has(&VERB_PL_END, v);
        // «глаза смотрели», «руки сами тянулись»
        let subject = || one_of(VERB_PL, w) && plural.is_some()
            && (plural_verb(next) || one_of(SUBJ_ADV, w) && self.adverb_like(next) && plural_verb(next2))
            && !one_of(NEG, prev) && ![prev, prev2, prev3].iter().any(|p| one_of(DUAL, p)) && !self.table.is_noun(prev);
        if !adjacent {
            let opens = gap.is_none_or(|g| g.contains(['.', '!', '?', '…']));
            let first = || opens && one_of(INIT_PL, w) && !self.starts_genitive(next, next2, &rest());
            return plural.filter(|_| subject() || first());
        }
        if let Some(i) = get("i") {
            return has(&PHASE, prev).then_some(i);
        }
        if one_of(POSS_PRON, prev) && one_of(POSS_PL, w) {
            let genitive = one_of(GEN_GOV, prev2) || one_of(DUAL, prev2) || one_of(QUANT_GOV, prev2) || has(&GEN_VERB, prev2)
                || one_of("под за", prev2) && prev3 == "из";
            return if genitive {
                gen_
            } else if has(&OBLIQUE_END, prev2) || self.table.tags(prev2) != 0 {
                None
            } else {
                plural
            };
        }
        if one_of("под за", prev) && prev2 == "из" {
            return gen_.or(get("n"));
        }
        if prev == "за" && prev2 == "что" {
            return None;
        }
        if prev == "с" && one_of(SIZE_WORDS, prev2) {
            return plural;
        }
        if one_of(GEN_GOV, prev) {
            return gen_.or(get("n"));
        }
        if one_of(QUANT_GOV, prev) {
            return gen_.filter(|_| !(prev2 == "не" && one_of("столько сколько", prev)));
        }
        if let Some(l) = get("l") {
            if Some(l) != gen_ {
                return self.locative(prevs, l, gen_);
            }
            if one_of(LOC_PREP, prev) {
                return Some(l);
            }
        }
        if one_of("в во", prev) && gen_.is_some() && plural.is_none() {
            return None;
        }
        if one_of(PREP_OTHER, prev) {
            let other = get("n").filter(|_| !(one_of(LOC_PREP, prev) && self.homographs.contains_key(w)));
            return plural.or(gen_).or(other);
        }
        if one_of(PRONOUNS, prev) {
            return get("v");
        }
        if prev.ends_with("ого") || prev.ends_with("его") || has(&GEN_ADJ, prev) {
            let other = one_of(NOT_ADJECTIVE, prev) || prev.starts_with("сам") && prev2 == "у" || prev.starts_with("котор")
                || ["вшего", "ющего", "ущего", "ащего", "ящего"].iter().any(|p| prev.ends_with(p));
            return if other { None } else { gen_.or(get("n")) };
        }
        if prev == "все" && w == "дома" {
            return None;
        }
        let object = one_of(VERB_PL, w) && plural.is_some() && self.verb_like(prev) && ![prev2, prev3, next].iter().any(|x| one_of(NEG, x));
        if object || subject() {
            return plural;
        }
        if one_of(QUANT_NEXT, next) && gen_.is_some() && plural.is_some() {
            return gen_;
        }
        if gen_.is_some() || plural.is_some() { self.agree(prevs, chain, w, gen_, plural) } else { None }
    }

    /// «в лесу», но «к лесу».
    fn locative<'a>(&self, [prev, prev2, prev3, _]: [&str; 4], l: &'a str, gen_: Option<&'a str>) -> Option<&'a str> {
        if one_of(LOC_PREP, prev) {
            return if has(&ACC_VERB, prev2) || has(&ACC_VERB, prev3) { gen_ } else { Some(l) };
        }
        if prev == "и" && one_of(LOC_PREP, prev3) {
            return Some(l);
        }
        // Прилагательные из таблицы сюда не попадают, как и в прежней программе.
        let adjective = one_of(POSSESSIVE, prev) || self.table.tags(prev) == 0 && !one_of(PRON_ADJ_LIKE, prev) && has(&PRP_ADJ, prev);
        if !adjective {
            return gen_;
        }
        let second = one_of(POSSESSIVE, prev2) || has(&PRP_ADJ, prev2);
        if one_of(LOC_PREP, prev2) || one_of(LOC_PREP, prev3) && second {
            return Some(l);
        }
        gen_.filter(|_| !prev2.is_empty() && !second)
    }

    /// «высокие ст+ены», но «высокой стен+ы».
    fn agree<'a>(&self, [prev, prev2, prev3, prev4]: [&str; 4], chain: &str, w: &str, gen_: Option<&'a str>, plural: Option<&'a str>)
                 -> Option<&'a str> {
        let tw = self.table.tags(w);
        if prev == "всё" || tw & 1 == 0 {
            return None;
        }
        let ta = self.table.tags(&prev.replace('+', ""));
        let noun = ta & 1 != 0;
        if !is_adjective(ta) || noun {
            let Some(plural) = plural else {
                let owner = prev != "были" && noun && !is_adjective(ta) && tw & 128 != 0
                    && (noun_cases(ta, false) != 0 || noun_cases(ta, true) & !(NOM | ACC) != 0);
                return gen_.filter(|_| owner);
            };
            if one_of(GEN_GOV, prev) || one_of(PREP_OTHER, prev) {
                return None;
            }
            let far = one_of(GEN_GOV, prev2) || one_of(PREP_OTHER, prev2);
            let candidate = if far { prev3 } else { prev2 };
            if !far && noun && noun_cases(ta, true) & (NOM | ACC) != 0 {
                return None;
            }
            let tc = self.table.tags(candidate);
            let fits = candidate != "все" && has(&NOM_PL, candidate)
                && if tc == 0 { has(if far { &PARTICIPLE_PL } else { &PASSIVE_PL }, candidate) } else { is_adjective(tc) && tc & 1 == 0 };
            return if !fits {
                None
            } else if one_of(COUNT, if far { prev4 } else { prev3 }) {
                gen_
            } else {
                Some(plural)
            };
        }
        if one_of(COUNT, chain) {
            return gen_;
        }
        let single = genders(tw).iter().any(|g| adjective_cases(ta, *g, false) & noun_cases(tw, false) & GEN != 0);
        let many = adjective_cases(ta, 0, true) & noun_cases(tw, true) & (NOM | ACC) != 0;
        match (single, many) {
            (true, false) => gen_,
            (false, true) => plural,
            _ => None,
        }
    }

    /// Вариант по фразе-подсказке: побеждает самая левая, при равенстве — первый вариант.
    fn hint(&self, word: &str, marked: &str) -> Option<&str> {
        let marked = marked.to_lowercase();
        let letter = |c: char| matches!(lower(c), 'а'..='я' | 'ё' | '-');
        self.hints.get(word)?.iter().enumerate()
            .filter_map(|(i, (variant, phrases))| {
                let at = phrases.iter().filter_map(|p| {
                    marked.match_indices(p.as_str()).map(|(at, _)| at).find(|at| {
                        !marked[..*at].ends_with(letter) && !marked[at + p.len()..].starts_with(letter)
                    })
                }).min()?;
                Some((at, i, variant))
            })
            .min()
            .map(|(_, _, variant)| variant.as_str())
    }

    fn tokens(&self, marked: &str) -> Vec<usize> {
        let id = |t: &str| self.vocab.get(t).copied();
        let unknown = id("[UNK]").unwrap_or(0);
        let mut out = vec![id("[CLS]").unwrap_or(unknown)];
        let mut add = |word: &str| {
            let at: Vec<usize> = word.char_indices().map(|(i, _)| i).chain([word.len()]).collect();
            let (mut found, mut start) = (Vec::new(), 0);
            while start + 1 < at.len() {
                let piece = (start + 1..at.len()).rev().find_map(|end| {
                    let part = &word[at[start]..at[end]];
                    Some((end, if start == 0 { id(part) } else { id(&format!("##{part}")) }?))
                });
                let Some((end, n)) = piece else {
                    found = vec![unknown];
                    break;
                };
                found.push(n);
                start = end;
            }
            out.extend(found);
        };
        for token in marked.split_whitespace() {
            if ["[HOMO]", "[/HOMO]"].contains(&token) {
                add(token);
                continue;
            }
            let mut rest = token;
            while let Some(at) = rest.find(|c: char| c.is_ascii_punctuation()) {
                if at > 0 {
                    add(&rest[..at]);
                }
                add(&rest[at..at + 1]);
                rest = &rest[at + 1..];
            }
            if !rest.is_empty() {
                add(rest);
            }
        }
        out.push(id("[SEP]").unwrap_or(unknown));
        out
    }

    /// Омографы предложения; `wanted` — какие слова (строчными) решать.
    pub fn homographs(&self, sentence: &str, wanted: impl Fn(&str) -> bool) -> Vec<Hit> {
        let mut hits = Vec::new();
        let (mut batch, mut asked) = (Vec::new(), Vec::new());
        for m in PLUS_WORD.find_iter(sentence).map_while(Result::ok) {
            let word = m.as_str().to_lowercase();
            let known = self.homographs.contains_key(&word);
            if !known && !self.hints.contains_key(&word) || !wanted(&word) {
                continue;
            }
            let left = clean_side(&sentence[..m.start()], true);
            let right = clean_side(&sentence[m.end()..], false);
            let marked = format!("{} [HOMO] {word} [/HOMO] {}", before(&left, left.len(), 150), after(&right, 0, 150));
            let marked = marked.trim();
            let hint = self.hint(&word, marked);
            if hint.is_none() && !known {
                continue;
            }
            if hint.is_none() {
                let ids = self.tokens(marked);
                let place = |mark: usize| ids.iter().position(|x| *x == mark).unwrap_or(0);
                let (start, end) = (place(self.marks[0]), place(self.marks[1]));
                batch.push(Marked { ids, start, end });
                asked.push(hits.len());
            }
            hits.push(Hit {
                start: m.start(), end: m.end(), word, variant: hint.unwrap_or("").into(), sure: 1.0, neural: hint.is_none(),
            });
        }
        for (i, p) in asked.into_iter().zip(self.net.homographs(&batch, self.pad)) {
            let hit = &mut hits[i];
            let second = p > 0.5;
            let variants = &self.homographs[&hit.word];
            hit.sure = p.max(1.0 - p);
            hit.variant = variants[second as usize].clone();
            // Неуверенное «б+ольшие» → обычное «больш+ие».
            if one_of(BIG, &hit.word) && hit.sure < 0.8 && hit.variant.starts_with("б+") {
                hit.variant = variants[!second as usize].clone();
            }
        }
        hits
    }

    /// Ударения всего предложения. Слова, где «+» уже стоит, не меняются.
    pub fn apply(&self, sentence: &str) -> (String, Doubts) {
        let mut doubts = Doubts::new();
        let text = self.grammar(sentence);
        // Омографы: уверенный выбор по контексту важнее системного словаря только для этих слов.
        let mut by_context = HashSet::new();
        let (mut out, mut last) = (String::with_capacity(text.len() + 32), 0);
        for hit in self.homographs(&text, |_| true) {
            if one_of("потом душе пару больших", &hit.word) && hit.sure >= 0.98 {
                by_context.insert(PLUS_WORD.find_iter(&text[..hit.start]).count());
            }
            out.push_str(&text[last..hit.start]);
            out.push_str(&like(&text[hit.start..hit.end], &hit.variant));
            last = hit.end;
            if hit.neural {
                doubts.insert(hit.word, Source::Homograph);
            }
        }
        out.push_str(&text[last..]);
        let text = self.network(&out, &mut doubts);
        // Системный словарь.
        let source: Vec<&str> = all(&PLUS_WORD, sentence);
        let preset: HashSet<String> = source.iter().filter(|w| w.contains('+')).map(|w| w.to_lowercase()).collect();
        let mut n = 0;
        let text = sub(&PLUS_WORD, &text, |m| {
            let raw = group(m, 0);
            n += 1;
            if by_context.contains(&(n - 1)) || preset.contains(&raw.to_lowercase()) {
                return raw.into();
            }
            let bare = raw.replace('+', "");
            let mut key = bare.to_lowercase();
            if let Some(own) = source.get(n - 1).map(|s| s.replace('+', "").to_lowercase()).filter(|s| no_yo(s) == no_yo(&key)) {
                key = own;
            }
            self.dictionary.get(&key).map_or_else(|| raw.into(), |v| like(&bare, v))
        });
        (text, doubts)
    }

    fn network(&self, sentence: &str, doubts: &mut Doubts) -> String {
        let edge = |c: char| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}' | '\u{2012}'..='\u{2015}') || ".,!?;:<>=()/\\«»„“”\"'‘’‹›−".contains(c);
        let mut out = String::with_capacity(sentence.len() + 32);
        let mut rest = sentence;
        while !rest.is_empty() {
            let end = rest.find(edge).unwrap_or(rest.len());
            let mut parts = rest[..end].split('-').peekable();
            let single = !rest[..end].contains('-');
            while let Some(part) = parts.next() {
                let last = parts.peek().is_none();
                let weak = !single && if last { part == "то" } else { ["во", "по", "из"].contains(&part.to_lowercase().as_str()) };
                let clean: String = part.chars().map(lower).filter(|c| matches!(c, 'а'..='я' | 'ё')).collect();
                if weak || clean.is_empty() {
                    out.push_str(part);
                } else {
                    out.push_str(&self.word(part, &clean, doubts));
                }
                if !last {
                    out.push('-');
                }
            }
            rest = &rest[end..];
            let gap = rest.find(|c| !edge(c)).unwrap_or(rest.len());
            out.push_str(&rest[..gap]);
            rest = &rest[gap..];
        }
        out
    }

    fn word(&self, raw: &str, clean: &str, doubts: &mut Doubts) -> String {
        let mut chars: Vec<char> = raw.chars().collect();
        let low: Vec<char> = chars.iter().copied().map(lower).collect();
        let (plus, yo) = (low.contains(&'+'), low.contains(&'ё'));
        if yo {
            return if plus { raw.into() } else { raw.replace('ё', "+ё").replace('Ё', "+Ё") };
        }
        let set_yo = |c: &mut char| *c = if c.is_lowercase() { 'ё' } else { 'Ё' };
        if let Some(&(stress, yo)) = self.exceptions.get(clean) {
            if plus {
                let places: Vec<usize> = (0..chars.len()).filter(|i| chars[*i] == '+').collect();
                chars.retain(|c| *c != '+');
                if let Some(yo) = yo.filter(|y| places.contains(&(y + 1))) {
                    set_yo(&mut chars[yo]);
                }
                places.iter().for_each(|p| chars.insert(*p, '+'));
            } else {
                if let Some(yo) = yo {
                    set_yo(&mut chars[yo]);
                }
                chars.insert(stress.min(chars.len()), '+');
            }
            return chars.into_iter().collect();
        }
        let (stress, yo) = self.net.accent(clean);
        let (at, yo_at) = (first_max(&stress), first_max(&yo));
        let vowels: Vec<usize> = (0..low.len()).filter(|i| vowel(low[*i])).collect();
        if vowels.is_empty() {
            return raw.into();
        }
        let listed = self.dictionary.contains_key(clean);
        let stressed: Vec<usize> = if plus {
            let parts = low.split(|c| *c == '+').map(|part| part.iter().filter(|c| vowel(**c)).count());
            parts.filter_map(|n| vowels.get(n).copied()).collect()
        } else {
            vowels.get(at).copied().into_iter().collect()
        };
        if yo_at > 0 && yo[yo_at] > 0.5 && !listed
            && let Some(place) = (0..low.len()).filter(|i| low[*i] == 'е').nth(yo_at - 1).filter(|p| stressed.contains(p))
        {
            set_yo(&mut chars[place]);
        }
        if !plus {
            if vowels.len() == 1 {
                chars.insert(vowels[0], '+');
            } else if stress[at] > 0.5 {
                if !listed {
                    doubts.entry(clean.into()).or_insert(Source::Network);
                }
                if let Some(place) = stressed.first() {
                    chars.insert(*place, '+');
                }
            }
        }
        chars.into_iter().collect()
    }
}
