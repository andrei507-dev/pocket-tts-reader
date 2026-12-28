//! Ударения книги: словарь пользователя, подсказки, движок `accent` и единое ударение имён по всей книге.
use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};

use super::accent::{Accent, BIG, Doubts, Source, sentences};
use super::marks::{first_syllable, is_danish};
use super::morph::{self as g, Morph};
use super::rules::Rules;
use super::util::*;

rx!(TOKEN, r"(?i)[а-яё+]+(?:-[а-яё+]+)*");
rx!(ENTRY_KEY, r"\A[а-яё-]+(?:\s+[а-яё-]+)*\z");
rx!(ENTRY_VALUE, r"\A[а-яё+-]+(?:\s+[а-яё+-]+)*\z");
rx!(BAD_PLUS, r"\+(?![аеёиоуыэюя])");
rx!(PLUS_VOWEL, r"(?i)\+(?=[аеёиоуыэюя])");
rx!(SIMPLE, r"(?i)[а-яё+]+");
const LETTER_NAMES: &str = " а бэ вэ гэ дэ е ё жэ зэ и ка эль эм эн о пэ эр эс тэ у эф ха цэ че ша ща ы э ю я краткое твёрдый мягкий знак \
сэ шэ уэс дубль даблъю эй би си ди джи эйч ай джей кей эл оу пи кью ар ти ви экс уай зед ";

/// Ударения `template` на буквах `original`: регистр и «ё» книги сохраняются.
fn marked(original: &str, template: &str) -> String {
    let bare = |s: &str| no_yo(&s.replace('+', "").to_lowercase());
    if bare(template) != no_yo(&original.to_lowercase()) {
        return original.into();
    }
    let mut letters = original.chars();
    template.chars().map(|c| if c == '+' { c } else { letters.next().unwrap_or(c) }).collect::<String>().replace("+ё", "ё").replace("+Ё", "Ё")
}

/// «что-ниб+удь» → «что-нибудь»: частицы через дефис безударны.
fn weak_parts(word: &str) -> String {
    word.split('-').enumerate()
        .map(|(i, part)| {
            let bare = part.replace('+', "");
            if i > 0 && ["нибудь", "либо", "таки"].contains(&bare.to_lowercase().as_str()) { bare } else { part.into() }
        })
        .collect::<Vec<_>>().join("-")
}

/// Односложным словам знак ударения не нужен.
fn drop_single(text: &str) -> String {
    sub(&SIMPLE, text, |m| {
        let word = group(m, 0);
        let bare = sub(&PLUS_VOWEL, word, |_| String::new());
        if vowels(&bare.to_lowercase()) <= 1 { bare } else { word.into() }
    })
}

/// Ударение так и не поставлено.
fn unstressed(word: &str) -> bool {
    let word = word.to_lowercase();
    !word.contains(['+', 'ё']) && word.split('-').any(|p| !["нибудь", "либо", "таки"].contains(&p) && vowels(p) > 1)
}

const CLITICS: &str = " на за по под из от об до без при со с в во ";
/// «Н+а дом» — только «брать на дом», «доставка на дом».
const AT_HOME: &str = " брать взять задать задавать выдать выдавать доставить доставлять доставка доставкой вызвать вызывать вызов работа \
работать заказ заказать приносить принести приехать приезжать прийти приходить уносить унести давать дать отпустить отпускать ";
rx!(NEXT, r"(?i)\A[^\S\n]+([а-яё+]+)");
rx!(PUNCTUATION, r"[^\w\s+-]");
rx!(NARROW, r"(?i)(?<![\w+-])уже(?![\w+-])");
rx!(CHUDNOY, r"(?i)(?<![\w+-])чудной(?![\w+-])");
rx!(LETTER, r"(?i)([а-яё+]+)((?:[^\S\n]+[а-яё+]+){0,3}?)([^\S\n]+)(письма)(?![\w+-])");
rx!(NARROWER_NOUN, r"(?i)(?<![\w-])(\+уже\s+)(дороги|стены|доски|реки|руки)(?![\w+-])");
rx!(LETTERS, "[а-яё]+");
rx!(THAN, r"\A,\s+чем(?![\w-])");
rx!(AND_WORD, r"\A\s+(?:и|или)\s+([а-яё]+)");
rx!(SPACE_WORD, r"\A\s+([а-яё]+)");
const LINKS: [&str; 5] = ["стать", "становиться", "оказаться", "казаться", "сделаться"];

fn listed(list: &str, word: &str) -> bool {
    list.contains(&format!(" {word} "))
}

/// «упал н+а пол», но «на пол кабинета»: предлог под ударением, только если оборот ничем не продолжен.
fn clitic_allowed(prep: &str, noun: &str, before: &str, after: &str, morph: &Morph) -> bool {
    if after.starts_with('-') {
        return false;
    }
    let tail = PUNCTUATION.split(before).filter_map(Result::ok).last().unwrap_or("").to_lowercase().replace('+', "");
    let tail: Vec<&str> = tail.split_whitespace().collect();
    if prep == "за" && tail[tail.len().saturating_sub(3)..].contains(&"что") {
        return false;
    }
    if prep == "на" && noun == "дом" {
        return tail.last().is_some_and(|w| listed(AT_HOME, &morph.parse(w)[0].normal));
    }
    !first(&NEXT, after).is_some_and(|m| {
        let tag = morph.tag(&group(&m, 1).replace('+', ""));
        tag.any(g::NOUN | g::ADJF | g::PRTF) && tag.any(g::GENT)
    })
}

/// «Проход стал +уже, чем раньше»: сравнительная степень, а не наречие «уж+е».
fn narrower(before: &str, after: &str, morph: &Morph) -> bool {
    let (before, after) = (before.to_lowercase().replace('+', ""), after.to_lowercase().replace('+', ""));
    let left = all(&LETTERS, &before);
    let near = &left[left.len().saturating_sub(2)..];
    let linked = near.iter().any(|w| LINKS.contains(&morph.parse(w)[0].normal.as_str()));
    let last = left.last().copied().unwrap_or("");
    if listed(" гораздо намного значительно заметно чуть вдвое втрое ", last) {
        return true;
    }
    if has(&THAN, &after) {
        return linked || !last.is_empty() && morph.tag(last).any(g::NOUN);
    }
    if let Some(m) = first(&AND_WORD, &after) {
        return morph.tag(group(&m, 1)).any(g::COMP);
    }
    let Some(m) = first(&SPACE_WORD, &after) else { return false };
    let noun = group(&m, 1);
    if noun == "дороги" {
        // «мост оказался +уже дор+оги», но «билеты оказались уж+е д+ороги»
        return near.iter().any(|w| {
            let p = &morph.parse(w)[0];
            p.tag.all(g::VERB | g::SING) && (LINKS.contains(&p.normal.as_str()) || p.normal == "быть")
        });
    }
    linked && noun != "дома" && morph.tag(noun).all(g::NOUN | g::GENT)
}

/// «ждал письм+а», но «ждал новые п+исьма».
fn awaited(m: &Captures, morph: &Morph) -> String {
    let words = format!("{}{}", group(m, 1), group(m, 2)).to_lowercase().replace('+', "");
    let tags: Vec<_> = words.split_whitespace().map(|w| morph.parse(w)).collect();
    let verb = g::VERB | g::INFN | g::GRND;
    let wait = " ждать ожидать дождаться дожидаться подождать прождать ";
    let one = tags.iter().rposition(|p| listed(wait, &p[0].normal) && p[0].tag.any(verb)).is_some_and(|at| {
        !tags[at + 1..].iter().any(|p| p[0].tag.any(verb | g::CONJ) || p[0].tag.any(g::ADJF | g::PRTF) && p[0].tag.any(g::PLUR))
    });
    if one { format!("{}{}{}{}", group(m, 1), group(m, 2), group(m, 3), marked(group(m, 4), "письм+а")) } else { group(m, 0).into() }
}

#[derive(PartialEq)]
enum Doubt {
    /// Незнакомое слово: ударение угадала нейросеть.
    Guessed,
    /// Редкое слово из системного словаря.
    Rare,
}

const ENDINGS: [&str; 19] = ["ами", "ями", "ом", "ем", "ой", "ей", "ах", "ях", "ам", "ям", "ов", "ев", "а", "я", "у", "ю", "е", "ы", "и"];

/// «эриксена» → «эриксен».
fn stem(word: &str) -> &str {
    ENDINGS.iter().find_map(|e| word.strip_suffix(e).filter(|s| s.chars().count() >= 3)).unwrap_or(word)
}

/// Место «+» в слове, если он стоит на гласной основы.
fn stem_place(form: &str, base: &str) -> Option<usize> {
    form.find('+').filter(|at| base.get(*at..).is_some_and(|rest| rest.starts_with(vowel)))
}

pub struct Stress {
    pub accent: Accent,
    custom: HashMap<String, String>,
    phrases: Phrases,
    rules: Rules,
    clitics: HashMap<String, String>,
    clitic_phrases: Phrases,
    /// Основа имени из словаря пользователя → место ударения.
    anchors: HashMap<String, usize>,
}

impl Stress {
    /// `custom` — словарь ударений пользователя, `hints` — текст replace_system.txt.
    pub fn new(accent: Accent, custom: &str, hints: &str) -> Result<Self> {
        let mut own = HashMap::new();
        for (n, line) in entries(custom) {
            let line = line.to_lowercase();
            let (key, value) = line.split_once('=').map_or(("", ""), |(k, v)| (k.trim(), v.trim()));
            let split = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            let good = has(&ENTRY_KEY, key) && has(&ENTRY_VALUE, value) && value.contains('+') && split(&value.replace('+', "")) == split(key)
                && !has(&BAD_PLUS, value) && !value.split([' ', '-']).any(|part| part.matches('+').count() > 1);
            if !good {
                bail!("custom_stress.txt, строка {n}: неверная запись «{line}»");
            }
            own.insert(split(key).join(" "), value.to_owned());
        }
        let (mut rules, mut clitics) = (Vec::new(), HashMap::new());
        for line in hints.trim_start_matches('\u{feff}').lines() {
            let Some((key, value)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) else { continue };
            let bare = |s: &str| s.replace(' ', "").to_lowercase();
            if !value.contains('+') || key.starts_with('#') || bare(key.trim_start_matches('$')) != bare(&value.replace('+', "")) {
                continue;
            }
            let words: Vec<&str> = key.split_whitespace().collect();
            if words.len() == 2 && listed(CLITICS, words[0]) && !key.contains('*') && !value.contains(' ') {
                clitics.insert(words.join(" "), value.to_owned());
            } else {
                rules.push((key, value));
            }
        }
        let mut places: HashMap<String, HashSet<usize>> = HashMap::new();
        for (key, value) in own.iter().filter(|(k, v)| !k.contains([' ', '-']) && v.matches('+').count() == 1) {
            let base = stem(key);
            if let Some(at) = stem_place(value, base) {
                places.entry(base.into()).or_default().insert(at);
            }
        }
        Ok(Self {
            phrases: Phrases::new(own.keys().map(|k| k.as_str()), false, "+"),
            clitic_phrases: Phrases::new(clitics.keys().map(|k| k.as_str()), false, "+-"),
            rules: Rules::new(rules),
            anchors: places.into_iter().filter(|(_, p)| p.len() == 1).map(|(b, p)| (b, p.into_iter().next().unwrap())).collect(),
            accent,
            custom: own,
            clitics,
        })
    }

    /// Ударения куска книги и угаданные имена. `decided` — места, решённые словарём фраз;
    /// `name` — пишется ли слово в книге с заглавной буквы.
    pub fn run(&self, text: &str, decided: &Phrases, name: &dyn Fn(&str) -> bool, morph: &Morph) -> (String, Vec<String>) {
        let mut guesses = Vec::new();
        let out = sentences(text).into_iter()
            .map(|(s, gap)| self.sentence(s, decided, name, morph, &mut guesses) + gap)
            .collect();
        (out, guesses)
    }

    fn sentence(&self, text: &str, decided: &Phrases, name: &dyn Fn(&str) -> bool, morph: &Morph, guesses: &mut Vec<String>) -> String {
        let mut settled = decided.find(text);
        let own = self.phrases.find(text);
        let mut t = splice(text, &own, |found| {
            let key = found.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
            let mut values = self.custom[&key].split_whitespace();
            sub(&TOKEN, found, |w| marked(group(w, 0), values.next().unwrap_or("")))
        });
        settled.extend(own);
        t = self.rules.apply(&t);
        let spans: Vec<_> = self.clitic_phrases.find(&t).into_iter()
            .filter(|(a, b)| {
                let low = t[*a..*b].to_lowercase();
                let mut words = low.split_whitespace();
                clitic_allowed(words.next().unwrap_or(""), words.next().unwrap_or(""), &t[..*a], &t[*b..], morph)
            })
            .collect();
        t = splice(&t, &spans, |found| {
            let words: Vec<&str> = found.split_whitespace().collect();
            marked(&words.concat(), &self.clitics[&words.join(" ").to_lowercase()])
        });
        t = sub(&NARROW, &t, |m| {
            let (a, b) = span(m);
            if narrower(&t[..a], &t[b..], morph) { format!("+{}", group(m, 0)) } else { group(m, 0).into() }
        });
        t = sub(&LETTER, &t, |m| awaited(m, morph));
        t = sub(&NARROWER_NOUN, &t, |m| {
            let noun = match group(m, 2).to_lowercase().as_str() {
                "дороги" => "дор+оги", "реки" => "рек+и", "стены" => "стен+ы", "руки" => "рук+и", _ => "доск+и",
            };
            format!("{}{}", group(m, 1), marked(group(m, 2), noun))
        });
        t = sub(&CHUDNOY, &t, |m| {
            // «ч+удной погодой», но «чудн+ой старик»
            let next = t[span(m).1..].to_lowercase().replace('+', "");
            let femn = first(&SPACE_WORD, &next).is_some_and(|w| {
                let tag = morph.tag(group(&w, 1));
                tag.any(g::NOUN | g::ADJF) && tag.any(g::FEMN) && tag.any(g::GENT | g::DATV | g::ABLT | g::LOCT)
            });
            marked(group(m, 0), if femn { "ч+удной" } else { "чудн+ой" })
        });
        let (spoken, doubts) = self.accent.apply(&t);
        let spoken = drop_single(&spoken);
        let raw = all(&TOKEN, &t);
        let mut forms = all(&TOKEN, &spoken);
        if raw.len() != forms.len() {
            forms = raw;
        }
        let mut forms = forms.into_iter().map(weak_parts);
        let mut danish = HashSet::new();
        let out = sub(&TOKEN, &t, |m| {
            let word = group(m, 0);
            let guess = forms.next().unwrap_or_default();
            let parts: Vec<&str> = word.split('-').collect();
            if word.contains('+') {
                // «Эа-+Энки»: остальные части берут догадку модели.
                let pieces: Vec<&str> = guess.split('-').collect();
                if parts.len() == 1 || pieces.len() != parts.len() {
                    return word.into();
                }
                return parts.iter().zip(pieces).map(|(p, g)| if p.contains('+') { (*p).into() } else { marked(p, g) }).collect::<Vec<_>>().join("-");
            }
            if parts.len() > 1 && parts.iter().all(|p| listed(LETTER_NAMES, &p.to_lowercase())) {
                let last = word.char_indices().rfind(|(_, c)| vowel(lower(*c)));
                return last.map_or(word.into(), |(i, _)| format!("{}+{}", &word[..i], &word[i..]));
            }
            let form = marked(word, &guess);
            match self.danish(&form, &doubts, name, morph) {
                Some(d) => {
                    danish.insert(d.replace('+', "").to_lowercase());
                    d
                }
                None => form,
            }
        });
        self.collect(text, &out, &settled, &danish, &doubts, morph, guesses);
        out
    }

    /// Угаданные имена предложения: исходные и готовые слова сопоставляются по номеру буквы.
    #[allow(clippy::too_many_arguments)]
    fn collect(&self, text: &str, out: &str, settled: &[(usize, usize)], danish: &HashSet<String>, doubts: &Doubts, morph: &Morph,
               guesses: &mut Vec<String>) {
        fn numbered(text: &str) -> Vec<(usize, usize, usize)> {
            let (mut n, mut last) = (0, 0);
            TOKEN.find_iter(text).map_while(Result::ok).map(|m| {
                let letters = |s: &str| s.chars().filter(|c| *c != '+' && !c.is_whitespace()).count();
                n += letters(&text[last..m.start()]);
                last = m.start();
                (n, m.start(), m.end())
            }).collect()
        }
        let old = numbered(text);
        let mut old = old.iter().peekable();
        for (n, a, b) in numbered(out) {
            while old.next_if(|o| o.0 < n).is_some() {}
            let Some(o) = old.peek().filter(|o| o.0 == n) else { continue };
            let word = &out[a..b];
            let key = word.replace('+', "").to_lowercase();
            if text[o.1..o.2].replace('+', "").to_lowercase() == key && !inside(settled, (o.1, o.2)) && !danish.contains(&key)
                && self.doubt(word, doubts, morph) == Some(Doubt::Guessed)
            {
                guesses.push(word.into());
            }
        }
    }

    /// Датское имя, ударение которого угадано, — на первый слог.
    fn danish(&self, form: &str, doubts: &Doubts, name: &dyn Fn(&str) -> bool, morph: &Morph) -> Option<String> {
        let key = form.replace('+', "").to_lowercase();
        if !name(&key) || self.custom.contains_key(&key) || !is_danish(&key) || self.doubt(form, doubts, morph).is_none() {
            return None;
        }
        Some(marked(&form.replace('+', ""), &first_syllable(&key)?))
    }

    fn doubt(&self, word: &str, doubts: &Doubts, morph: &Morph) -> Option<Doubt> {
        let key = word.replace('+', "").to_lowercase();
        if unstressed(word) || self.custom.contains_key(&key) || BIG.split(' ').any(|w| w == key) {
            return None;
        }
        if self.accent.dictionary.contains_key(&key) {
            return (!(key.contains('ё') && !word.contains('+')) && !morph.known(&key)).then_some(Doubt::Rare);
        }
        (doubts.get(&key) == Some(&Source::Network) && !morph.known(&key)).then_some(Doubt::Guessed)
    }

    /// Имя из словаря пользователя в другом падеже: «Лу+иса» → «Л+уиса» при «Луису = Л+уису».
    fn anchored(&self, word: &str, morph: &Morph) -> Option<String> {
        if word.contains('-') {
            let low = word.to_lowercase();
            let fixed = low.split('-').map(|p| self.anchored(p, morph).unwrap_or_else(|| p.into())).collect::<Vec<_>>().join("-");
            return (fixed != low).then_some(fixed);
        }
        let low = word.to_lowercase();
        let bare = low.replace('+', "");
        let at = *self.anchors.get(stem(&bare))?;
        if low.find('+').is_none_or(|p| p == at) || self.custom.contains_key(&bare)
            || morph.known(&bare) && !morph.tag(&bare).any(g::NAME | g::SURN | g::PATR | g::GEOX)
        {
            return None;
        }
        Some(format!("{}+{}", &bare[..at], &bare[at..]))
    }

    /// Одно ударение во всех падежах имени по всей книге: «Ад+апа», «Адап+ой» → «Ад+апой».
    pub fn unify(&self, text: &str, guesses: &[String], morph: &Morph) -> String {
        let mut fixed = HashSet::new();
        let text = sub(&TOKEN, text, |m| {
            let word = group(m, 0);
            match self.anchored(word, morph) {
                Some(target) => {
                    fixed.insert(word.to_lowercase());
                    marked(&word.replace('+', ""), &target)
                }
                None => word.into(),
            }
        });
        let wrong = odd_forms(guesses.iter().map(|w| w.to_lowercase()).filter(|w| !fixed.contains(w)));
        if wrong.is_empty() {
            return text;
        }
        sub(&TOKEN, &text, |m| {
            let word = group(m, 0);
            wrong.get(&word.to_lowercase()).map_or_else(|| word.into(), |target| marked(&word.replace('+', ""), target))
        })
    }
}

/// Угаданные формы → форма с ударением, как в большинстве падежей. При равенстве голосов — ничего.
fn odd_forms(forms: impl Iterator<Item = String>) -> HashMap<String, String> {
    let mut groups: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for form in forms.filter(|f| f.contains('+') && !f.contains(['-', 'ё'])) {
        *groups.entry(stem(&form.replace('+', "")).into()).or_default().entry(form).or_default() += 1;
    }
    let mut out = HashMap::new();
    for (base, counts) in groups {
        if counts.keys().map(|f| f.replace('+', "")).collect::<HashSet<_>>().len() < 2 {
            continue;
        }
        let mut votes: HashMap<usize, usize> = HashMap::new();
        for (form, n) in &counts {
            if let Some(at) = stem_place(form, &base) {
                *votes.entry(at).or_default() += n;
            }
        }
        let Some(top) = votes.values().max() else { continue };
        let leaders: Vec<usize> = votes.iter().filter(|v| v.1 == top).map(|v| *v.0).collect();
        let [best] = leaders[..] else { continue };
        for form in counts.into_keys().filter(|f| f.find('+') != Some(best)) {
            let word = form.replace('+', "");
            out.insert(form, format!("{}+{}", &word[..best], &word[best..]));
        }
    }
    out
}
