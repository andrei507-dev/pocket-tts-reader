//! Разбор слов: часть речи, падеж, начальная форма. Словари OpenCorpora в формате pymorphy3,
//! правила для незнакомых слов — как в pymorphy3 (MIT).
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result, ensure};

/// Пометы в порядке grammemes.json: номер пометы — номер бита.
const GRAMS: [&str; 115] = [
    "POST", "NOUN", "ADJF", "ADJS", "COMP", "VERB", "INFN", "PRTF", "PRTS", "GRND", "NUMR", "ADVB", "NPRO", "PRED",
    "PREP", "CONJ", "PRCL", "INTJ", "ANim", "anim", "inan", "GNdr", "masc", "femn", "neut", "ms-f", "NMbr", "sing",
    "plur", "Sgtm", "Pltm", "Fixd", "CAse", "nomn", "gent", "datv", "accs", "ablt", "loct", "voct", "gen1", "gen2",
    "acc2", "loc1", "loc2", "Abbr", "Name", "Surn", "Patr", "Geox", "Orgn", "Trad", "Subx", "Supr", "Qual", "Apro",
    "Anum", "Poss", "V-ey", "V-oy", "Cmp2", "V-ej", "ASpc", "perf", "impf", "TRns", "tran", "intr", "Impe", "Impx",
    "Mult", "Refl", "PErs", "1per", "2per", "3per", "TEns", "pres", "past", "futr", "MOod", "indc", "impr", "INvl",
    "incl", "excl", "VOic", "actv", "pssv", "Infr", "Slng", "Arch", "Litr", "Erro", "Dist", "Ques", "Dmns", "Prnt",
    "V-be", "V-en", "V-ie", "V-bi", "Fimp", "Prdx", "Coun", "Coll", "V-sh", "Af-p", "Inmx", "Vpre", "Anph", "Init",
    "Adjx", "Ms-f", "Hypo",
];

const fn bit(name: &str) -> u128 {
    let name = name.as_bytes();
    let mut i = 0;
    while i < GRAMS.len() {
        let g = GRAMS[i].as_bytes();
        if g[0] == name[0] && g[1] == name[1] && g[2] == name[2] && g[3] == name[3] {
            return 1 << i;
        }
        i += 1;
    }
    panic!("нет такой пометы")
}

macro_rules! grams {
    ($($id:ident $name:literal),* $(,)?) => { $(pub const $id: u128 = bit($name);)* };
}
grams! {
    NOUN "NOUN", ADJF "ADJF", ADJS "ADJS", COMP "COMP", VERB "VERB", INFN "INFN", PRTF "PRTF", PRTS "PRTS", GRND "GRND",
    NUMR "NUMR", ADVB "ADVB", NPRO "NPRO", PRED "PRED", PREP "PREP", CONJ "CONJ", PRCL "PRCL", INTJ "INTJ",
    ANIM "anim", INAN "inan", MASC "masc", FEMN "femn", NEUT "neut", SING "sing", PLUR "plur",
    NOMN "nomn", GENT "gent", DATV "datv", ACCS "accs", ABLT "ablt", LOCT "loct", VOCT "voct", GEN1 "gen1",
    GEN2 "gen2", ACC2 "acc2", LOC1 "loc1", LOC2 "loc2", NAME "Name", SURN "Surn", PATR "Patr", GEOX "Geox",
    APRO "Apro", ANUM "Anum", PERF "perf", INTR "intr", PER1 "1per", PER2 "2per", PER3 "3per",
    PRES "pres", PAST "past", FUTR "futr",
}
const SPEECH: u128 = NOUN | ADJF | ADJS | COMP | VERB | INFN | PRTF | PRTS | GRND | NUMR | ADVB | NPRO | PRED | PREP | CONJ | PRCL | INTJ;
const CASES: u128 = NOMN | GENT | DATV | ACCS | ABLT | LOCT | VOCT | GEN1 | GEN2 | ACC2 | LOC1 | LOC2;
const GENDERS: u128 = MASC | FEMN | NEUT;
const NUMBERS: u128 = SING | PLUR;
const PERSONS: u128 = PER1 | PER2 | PER3;
const TENSES: u128 = PRES | PAST | FUTR;
const CLOSED: u128 = NUMR | NPRO | PRED | PREP | CONJ | PRCL | INTJ | APRO;

const NO_TAG: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tag {
    pub bits: u128,
    id: u16,
    /// Одинаков у помет, которые отличаются только разделителем.
    key: u16,
}

impl Tag {
    /// Есть ли хоть одна из помет.
    pub fn any(self, mask: u128) -> bool {
        self.bits & mask != 0
    }
    pub fn all(self, mask: u128) -> bool {
        self.bits & mask == mask
    }
    pub fn case(self) -> u128 {
        self.bits & CASES
    }
    pub fn gender(self) -> u128 {
        self.bits & GENDERS
    }
    pub fn number(self) -> u128 {
        self.bits & NUMBERS
    }
    fn productive(self) -> bool {
        !self.any(CLOSED)
    }
    fn unknown(self) -> bool {
        !self.any(SPEECH)
    }
}

#[derive(Clone, Debug)]
pub struct Parse {
    pub word: String,
    pub tag: Tag,
    pub normal: String,
    pub score: f64,
    /// Парадигма и номер формы в ней; у приставочных слов — приставка, стоящая перед словом парадигмы.
    form: Option<(u16, u16)>,
    prefix: String,
    known: bool,
}

/// Дерево слов в формате dawgdic.
struct Trie {
    units: Vec<u32>,
    guide: Vec<u8>,
}

impl Trie {
    fn open(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("не читается {}", path.display()))?;
        let size = |at: usize| -> Result<usize> {
            Ok(u32::from_le_bytes(data.get(at..at + 4).context("словарь повреждён")?.try_into()?) as usize)
        };
        let end = 4 + size(0)? * 4;
        ensure!(data.len() >= end, "словарь повреждён: {}", path.display());
        let units = data[4..end].chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        Ok(Self { units, guide: data.get(end + 4..).unwrap_or_default().to_vec() })
    }

    fn offset(unit: u32) -> u32 {
        (unit >> 10) << ((unit & (1 << 9)) >> 6)
    }

    fn step(&self, label: u8, at: u32) -> Option<u32> {
        let next = at ^ Self::offset(self.units[at as usize]) ^ label as u32;
        (*self.units.get(next as usize)? & (1 << 31 | 0xff) == label as u32).then_some(next)
    }

    fn follow(&self, bytes: &[u8], at: u32) -> Option<u32> {
        bytes.iter().try_fold(at, |at, b| self.step(*b, at))
    }

    fn leaf(&self, at: u32) -> bool {
        self.units[at as usize] & (1 << 8) != 0
    }

    fn number(&self, key: &[u8]) -> Option<u32> {
        let at = self.follow(key, 0).filter(|at| self.leaf(*at))?;
        Some(self.units[(at ^ Self::offset(self.units[at as usize])) as usize] & !(1 << 31))
    }

    /// Записи, приложенные к слову, по порядку (в дереве они лежат в base64).
    fn records(&self, at: u32) -> Vec<Vec<u8>> {
        fn walk(t: &Trie, at: u32, key: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
            if t.leaf(at) {
                out.push(base64(key));
            }
            let mut label = t.guide[at as usize * 2];
            while label != 0 {
                let Some(next) = t.step(label, at) else { return };
                key.push(label);
                walk(t, next, key, out);
                key.pop();
                label = t.guide[next as usize * 2 + 1];
            }
        }
        let mut out = Vec::new();
        walk(self, at, &mut Vec::new(), &mut out);
        out
    }

    /// Слово и его варианты с «ё» вместо «е»: (написание, записи).
    fn similar(&self, word: &str) -> Vec<(String, Vec<Vec<u8>>)> {
        let mut out = Vec::new();
        self.similar_from(String::new(), word, 0, &mut out);
        out
    }

    fn similar_from(&self, done: String, rest: &str, mut at: u32, out: &mut Vec<(String, Vec<Vec<u8>>)>) {
        let mine = out.len();
        for (i, c) in rest.char_indices() {
            let tail = &rest[i + c.len_utf8()..];
            if c == 'е' && let Some(next) = self.follow("ё".as_bytes(), at) {
                self.similar_from(format!("{done}{}ё", &rest[..i]), tail, next, out);
            }
            match self.follow(&rest.as_bytes()[i..i + c.len_utf8()], at) {
                Some(next) => at = next,
                None => return,
            }
        }
        if let Some(at) = self.step(1, at) {
            out.insert(mine, (format!("{done}{rest}"), self.records(at)));
        }
    }
}

fn base64(text: &[u8]) -> Vec<u8> {
    let (mut out, mut bits, mut have) = (Vec::with_capacity(8), 0u32, 0);
    for b in text {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = bits << 6 | v as u32;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    out
}

fn short(b: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([b[i], b[i + 1]])
}

const PARTICLES: [&str; 8] = ["-то", "-ка", "-таки", "-де", "-тко", "-тка", "-с", "-ста"];
const PREFIXES: &str = "авиа авто аква анти анти- антропо архи арт арт- астро аудио аэро без бес био вело взаимо вне внутри \
видео вице- вперед впереди гекто гелио гео гетеро гига гигро гипер гипо гомо дву двух де дез дека деци дис до евро за зоо \
интер инфра квази квази- кило кино контр контр- космо космо- крипто лейб- лже лже- макро макси макси- мало меж медиа медиа- \
мега мета мета- метео метро микро милли мини мини- моно мото много мульти нано нарко не небез недо нейро нео низко обер- обще \
одно около орто палео пан пара пента пере пиро поли полу после пост пост- порно пра пра- пред пресс- противо противо- прото \
псевдо псевдо- радио разно ре ретро ретро- само санти сверх сверх- спец суб супер супер- супра теле тетра топ- транс транс- \
ультра унтер- штаб- экзо эко эндо эконом- экс экс- экстра экстра- электро энерго этно";
const PARADIGM_PREFIXES: [&str; 3] = ["", "по", "наи"];

type Seen = HashSet<(String, u16, Option<u16>)>;

pub struct Morph {
    words: Trie,
    chances: Trie,
    endings: [Trie; 3],
    paradigms: Vec<Vec<u16>>,
    suffixes: Vec<String>,
    tags: Vec<Tag>,
    names: Vec<String>,
    /// Какие пометы несовместимы с данной.
    rivals: Vec<u128>,
    /// Приставки от длинных к коротким.
    prefixes: Vec<&'static str>,
    cache: RwLock<HashMap<String, Arc<Vec<Parse>>>>,
}

impl Morph {
    pub fn open(dir: &Path) -> Result<Self> {
        let json = |name: &str| -> Result<Vec<u8>> {
            std::fs::read(dir.join(name)).with_context(|| format!("не читается {}", dir.join(name).display()))
        };
        let names: Vec<String> = serde_json::from_slice(&json("gramtab-opencorpora-int.json")?)?;
        let mut keys = HashMap::new();
        let mut tags = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let plain = name.replacen(' ', ",", 1);
            let mut bits = 0;
            for g in plain.split(',') {
                bits |= 1 << GRAMS.iter().position(|x| *x == g).with_context(|| format!("неизвестная помета {g}"))?;
            }
            tags.push(Tag { bits, id: i as u16, key: *keys.entry(plain).or_insert(i as u16) });
        }
        let table: Vec<(String, String, serde_json::Value, serde_json::Value)> = serde_json::from_slice(&json("grammemes.json")?)?;
        let parent: HashMap<&str, &str> = table.iter().map(|r| (r.0.as_str(), r.1.as_str())).collect();
        let mut children: HashMap<&str, u128> = HashMap::new();
        for (i, (_, up, ..)) in table.iter().enumerate() {
            ensure!(table[i].0 == GRAMS[i], "список помет изменился");
            if !up.is_empty() {
                *children.entry(up).or_default() |= 1 << i;
            }
            if let Some(top) = parent.get(up.as_str()).filter(|t| !t.is_empty()) {
                *children.entry(top).or_default() |= 1 << i;
            }
        }
        let family = |name: &str| children.get(name).copied().unwrap_or(0);
        let rivals = table.iter().enumerate().map(|(i, (name, up, ..))| {
            let extra = if name == "plur" { bit("GNdr") | family("GNdr") } else { 0 };
            (extra | family(up)) & !(1 << i)
        }).collect();
        let raw = json("paradigms.array")?;
        let numbers: Vec<u16> = raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let mut paradigms = Vec::new();
        let mut at = 1;
        for _ in 0..numbers[0] {
            let len = numbers[at] as usize;
            paradigms.push(numbers.get(at + 1..at + 1 + len).context("словарь парадигм повреждён")?.to_vec());
            at += 1 + len;
        }
        let mut prefixes: Vec<&str> = PREFIXES.split(' ').collect();
        prefixes.sort_by_key(|p| std::cmp::Reverse(p.chars().count()));
        let endings = |i: usize| Trie::open(&dir.join(format!("prediction-suffixes-{i}.dawg")));
        Ok(Self {
            words: Trie::open(&dir.join("words.dawg"))?,
            chances: Trie::open(&dir.join("p_t_given_w.intdawg"))?,
            endings: [endings(0)?, endings(1)?, endings(2)?],
            paradigms,
            suffixes: serde_json::from_slice(&json("suffixes.json")?)?,
            tags,
            names,
            rivals,
            prefixes,
            cache: RwLock::default(),
        })
    }

    /// Все разборы слова, вероятные — первыми. Список никогда не пуст.
    pub fn parse(&self, word: &str) -> Arc<Vec<Parse>> {
        if let Some(found) = self.cache.read().unwrap().get(word) {
            return found.clone();
        }
        let found = Arc::new(self.analyze(word));
        self.cache.write().unwrap().insert(word.into(), found.clone());
        found
    }

    pub fn tag(&self, word: &str) -> Tag {
        self.parse(word)[0].tag
    }

    pub fn known(&self, word: &str) -> bool {
        !self.words.similar(&word.to_lowercase()).is_empty()
    }

    pub fn tag_text(&self, tag: Tag) -> &str {
        match self.names.get(tag.id as usize) {
            Some(name) => name,
            None if tag.any(ADVB) => "ADVB",
            None => "UNKN",
        }
    }

    fn form_tag(&self, para: u16, idx: u16) -> Tag {
        let p = &self.paradigms[para as usize];
        self.tags[p[p.len() / 3 + idx as usize] as usize]
    }

    fn affixes(&self, para: u16, idx: u16) -> (&'static str, &str) {
        let p = &self.paradigms[para as usize];
        (PARADIGM_PREFIXES[p[p.len() / 3 * 2 + idx as usize] as usize], &self.suffixes[p[idx as usize] as usize])
    }

    fn form(&self, word: &str, para: u16, idx: u16, to: u16) -> String {
        if idx == to {
            return word.into();
        }
        let (prefix, suffix) = self.affixes(para, idx);
        let stem = word.get(prefix.len()..word.len().saturating_sub(suffix.len())).unwrap_or("");
        let (prefix, suffix) = self.affixes(para, to);
        format!("{prefix}{stem}{suffix}")
    }

    fn entry(&self, word: String, para: u16, idx: u16, score: f64, known: bool) -> Parse {
        Parse {
            tag: self.form_tag(para, idx),
            normal: self.form(&word, para, idx, 0),
            word,
            score,
            form: Some((para, idx)),
            prefix: String::new(),
            known,
        }
    }

    fn dictionary(&self, word: &str) -> Vec<Parse> {
        self.words.similar(word).into_iter()
            .flat_map(|(fixed, records)| {
                records.into_iter().map(move |r| self.entry(fixed.clone(), short(&r, 0), short(&r, 2), 1.0, true)).collect::<Vec<_>>()
            })
            .collect()
    }

    fn analyze(&self, word: &str) -> Vec<Parse> {
        let lower = word.to_lowercase();
        let mut found = self.lookup(&lower);
        let chance = |p: &Parse| {
            self.chances.number(format!("{lower}:{}", self.tag_text(p.tag)).as_bytes()).unwrap_or(0) as f64 / 1e6
        };
        let chances: Vec<f64> = found.iter().map(chance).collect();
        if chances.iter().sum::<f64>() == 0.0 {
            let k = 1.0 / found.iter().map(|p| p.score).sum::<f64>();
            found.iter_mut().for_each(|p| p.score *= k);
        } else {
            found.iter_mut().zip(chances).for_each(|(p, c)| p.score = c);
            found.sort_by(|a, b| b.score.total_cmp(&a.score));
        }
        found
    }

    fn lookup(&self, word: &str) -> Vec<Parse> {
        let mut seen = Seen::new();
        let steps: [&dyn Fn(&mut Seen) -> Vec<Parse>; 6] = [
            &|_| self.dictionary(word),
            &|seen| self.with_particle(word, seen),
            &|_| self.adverb(word),
            &|_| self.hyphenated(word),
            &|seen| self.with_prefix(word, seen),
            &|seen| self.guess(word, seen),
        ];
        for step in steps {
            let found = step(&mut seen);
            if !found.is_empty() {
                return found;
            }
        }
        vec![Parse {
            word: word.into(),
            tag: Tag { bits: 0, id: NO_TAG, key: NO_TAG },
            normal: word.into(),
            score: 1.0,
            form: None,
            prefix: String::new(),
            known: false,
        }]
    }

    fn fresh(p: &Parse, seen: &mut Seen) -> bool {
        seen.insert((p.word.clone(), p.tag.key, p.form.map(|f| f.0)))
    }

    /// «смотри-ка» → «смотри» + «-ка».
    fn with_particle(&self, word: &str, seen: &mut Seen) -> Vec<Parse> {
        let Some((base, tail)) = PARTICLES.iter().find_map(|t| Some((word.strip_suffix(t).filter(|b| !b.is_empty())?, t))) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in self.parse(base).iter() {
            let p = Parse {
                word: format!("{}{tail}", p.word),
                normal: format!("{}{tail}", p.normal),
                score: p.score * 0.9,
                known: false,
                ..p.clone()
            };
            if Self::fresh(&p, seen) {
                out.push(Parse { form: None, ..p });
            }
        }
        out
    }

    /// «по-западному».
    fn adverb(&self, word: &str) -> Vec<Parse> {
        let fits = word.chars().count() >= 5
            && word.strip_prefix("по-").is_some_and(|w| self.parse(w).iter().any(|p| p.tag.all(ADJF | SING | DATV)));
        if !fits {
            return Vec::new();
        }
        let tag = Tag { bits: ADVB, id: NO_TAG, key: NO_TAG - 1 };
        vec![Parse { word: word.into(), tag, normal: word.into(), score: 0.7, form: None, prefix: String::new(), known: false }]
    }

    /// «человек-гора», «интернет-магазин».
    fn hyphenated(&self, word: &str) -> Vec<Parse> {
        let Some((left, right)) = word.split_once('-') else { return Vec::new() };
        if left.is_empty() || right.is_empty() || right.contains('-') || self.prefixes.iter().any(|p| word.starts_with(p)) {
            return Vec::new();
        }
        let features = |t: Tag| {
            let mut f = t.bits & (SPEECH | NUMBERS | CASES | PERSONS | TENSES);
            for (from, to) in [(GEN1, GENT), (LOC1, LOCT)] {
                if f & from != 0 {
                    f = f & !from | to;
                }
            }
            f
        };
        let (lefts, rights) = (self.parse(left), self.parse(right));
        let join = |a: &str, b: &str| format!("{a}-{b}");
        let new = |word, tag, normal, score| Parse { word, tag, normal, score, form: None, prefix: String::new(), known: false };
        let mut out = Vec::new();
        for l in lefts.iter().filter(|l| !l.tag.unknown()) {
            for r in rights.iter().filter(|r| features(r.tag) == features(l.tag)) {
                out.push(new(join(&l.word, &r.word), l.tag, join(&l.normal, &r.normal), l.score * 0.75));
            }
        }
        for r in rights.iter().filter(|r| !r.tag.unknown()) {
            out.push(new(join(left, &r.word), r.tag, join(left, &r.normal), r.score * 0.75));
        }
        out
    }

    /// «псевдокошка» → «псевдо» + «кошка».
    fn with_prefix(&self, word: &str, seen: &mut Seen) -> Vec<Parse> {
        let mut out = Vec::new();
        for prefix in &self.prefixes {
            let Some(rest) = word.strip_prefix(prefix).filter(|r| r.chars().count() >= 3) else { continue };
            for p in self.parse(rest).iter().filter(|p| p.tag.productive()) {
                let p = Self::prefixed(prefix, p, 0.75);
                if Self::fresh(&p, seen) {
                    out.push(p);
                }
            }
        }
        out
    }

    fn prefixed(prefix: &str, p: &Parse, weight: f64) -> Parse {
        Parse {
            word: format!("{prefix}{}", p.word),
            normal: format!("{prefix}{}", p.normal),
            score: p.score * weight,
            prefix: format!("{prefix}{}", p.prefix),
            known: false,
            ..p.clone()
        }
    }

    /// Незнакомое слово: по концу, который есть в словаре («бай» + «код»), и по похожим окончаниям.
    fn guess(&self, word: &str, seen: &mut Seen) -> Vec<Parse> {
        let mut at: Vec<usize> = word.char_indices().map(|(i, _)| i).collect();
        let len = at.len();
        at.push(word.len());
        let mut out = Vec::new();
        for i in 1..=len.saturating_sub(3).min(5) {
            for p in self.dictionary(&word[at[i]..]).iter().filter(|p| p.tag.productive()) {
                let p = Self::prefixed(&word[..at[i]], p, 0.5);
                if Self::fresh(&p, seen) {
                    out.push(p);
                }
            }
        }
        if len < 4 {
            return out;
        }
        let mut similar: Vec<(usize, u32, Parse)> = Vec::new();
        let mut totals = [1u32; 3];
        for kind in [2, 1, 0] {
            if !word.starts_with(PARADIGM_PREFIXES[kind]) {
                continue;
            }
            for i in (1..=5).rev() {
                let cut = at[len.saturating_sub(i)];
                for (end, records) in self.endings[kind].similar(&word[cut..]) {
                    for r in records {
                        let count = u32::from_be_bytes([r[0], r[1], r[2], r[3]]);
                        let p = self.entry(format!("{}{end}", &word[..cut]), short(&r, 4), short(&r, 6), 0.0, false);
                        if !p.tag.productive() {
                            continue;
                        }
                        totals[kind] += count;
                        if Self::fresh(&p, seen) {
                            similar.push((kind, count, p));
                        }
                    }
                }
                if totals[kind] > 1 {
                    break;
                }
            }
        }
        let mut similar: Vec<Parse> = similar.into_iter()
            .map(|(kind, count, p)| Parse { score: count as f64 / totals[kind] as f64 * 0.5, ..p })
            .collect();
        similar.sort_by(|a, b| b.score.total_cmp(&a.score));
        out.extend(similar);
        out
    }

    /// Есть ли само это написание в словаре.
    pub fn is_known(&self, p: &Parse) -> bool {
        p.known || self.known(&p.word)
    }

    /// Все формы слова: (написание, помета).
    pub fn forms(&self, p: &Parse) -> Vec<(String, Tag)> {
        let Some((para, idx)) = p.form else { return vec![(p.word.clone(), p.tag)] };
        let bare = &p.word[p.prefix.len()..];
        (0..self.paradigms[para as usize].len() as u16 / 3)
            .map(|i| (format!("{}{}", p.prefix, self.form(bare, para, idx, i)), self.form_tag(para, i)))
            .collect()
    }

    /// Форма слова с нужными пометами («год» + творительный падеж → «годом»).
    pub fn inflect(&self, p: &Parse, need: u128) -> Option<String> {
        let mut need = need;
        let mut forms: Vec<_> = self.forms(p);
        if !forms.iter().any(|f| f.1.all(need)) {
            for (rare, common) in [(GEN1, GENT), (GEN2, GENT), (ACC2, ACCS), (LOC1, LOCT), (LOC2, LOCT), (VOCT, NOMN)] {
                if need & rare != 0 {
                    need = need & !rare | common;
                }
            }
        }
        forms.retain(|f| f.1.all(need));
        let mut want = p.tag.bits | need;
        for (i, rivals) in self.rivals.iter().enumerate() {
            if need >> i & 1 != 0 {
                want &= !rivals;
            }
        }
        // Счёт в десятых долях, чтобы сравнивать целые числа.
        let likeness = |t: Tag| (want & t.bits).count_ones() as i32 * 10 - (want ^ t.bits).count_ones() as i32;
        let best = forms.iter().map(|f| likeness(f.1)).max()?;
        forms.into_iter().find(|f| likeness(f.1) == best).map(|f| f.0)
    }

    /// Форма существительного после числа: 1 час, 2 часа, 5 часов.
    pub fn agree(&self, p: &Parse, number: u64) -> Option<String> {
        let group = match (number % 10, number % 100) {
            (1, tail) if tail != 11 => 0,
            (2..=4, tail) if !(10..20).contains(&tail) => 1,
            _ => 2,
        };
        let case = p.tag.case();
        let need = if !p.tag.any(NOUN | ADJF | PRTF) {
            0
        } else if p.tag.any(NOUN) && case & (NOMN | ACCS) == 0 {
            case | if group == 0 { SING } else { PLUR }
        } else if group == 0 {
            SING | if case == NOMN { NOMN } else { ACCS }
        } else if p.tag.any(NOUN) && group == 1 {
            SING | GENT
        } else if p.tag.any(ADJF | PRTF) && p.tag.gender() == FEMN && group == 1 {
            PLUR | NOMN
        } else {
            PLUR | GENT
        };
        self.inflect(p, need)
    }
}
