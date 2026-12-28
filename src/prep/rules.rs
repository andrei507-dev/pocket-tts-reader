//! Подсказки ударений из replace_system.txt: «старый замок = старый з+амок», маски «*», ключи с «$».
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::util::*;

struct Rule {
    key: String,
    value: String,
    /// Ключ — целые слова, а не кусок со знаками по краям.
    whole: bool,
    tokens: Vec<String>,
    exact_case: bool,
    /// Маска или запятая: ищется выражением.
    wild: Option<OnceLock<Regex>>,
    /// Замена — тот же ключ с «+»: буквы текста не меняются.
    stress_only: bool,
}

pub struct Rules {
    rules: Vec<Rule>,
    /// Самое редкое слово ключа → номера правил.
    index: HashMap<String, Vec<usize>>,
}

rx!(TOKENS, r"[^\W_]+");
rx!(DOUBLE_SPACES, " {2,}");

fn letter(c: char) -> bool {
    c.is_alphanumeric()
}

fn has_mask(key: &str) -> bool {
    key.contains('*') && key.contains(letter)
}

/// «туник* = тун+ик»: звёзды в замене расставляются как в ключе.
fn stars(key: &str, value: &str) -> String {
    if value.contains('*') || value.is_empty() || !has_mask(key) {
        return value.into();
    }
    let split = |s: &str| s.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
    let (kw, vw) = (split(key), split(value));
    if kw.len() == vw.len() && kw.iter().all(|w| !w.trim_matches('*').contains('*')) {
        return kw.iter().zip(vw)
            .map(|(k, v)| format!("{}{v}{}", if k.starts_with('*') { "*" } else { "" }, if k.ends_with('*') && k.len() > 1 { "*" } else { "" }))
            .collect::<Vec<_>>().join(" ");
    }
    let lead = key.starts_with('*') as usize;
    let tail = if key.ends_with('*') && key.len() > 1 { key.matches('*').count() - lead } else { 0 };
    format!("{}{value}{}", "*".repeat(lead), "*".repeat(tail))
}

fn pattern(rule: &Rule) -> Regex {
    let escaped = |part: &str| part.split(',').map(|p| fancy_regex::escape(p).into_owned()).collect::<Vec<_>>().join(r",\s*");
    let body = if has_mask(&rule.key) {
        rule.key.split('*').map(escaped).collect::<Vec<_>>().join(r"([\p{L}\d-]*)")
    } else {
        escaped(&rule.key)
    };
    let case = if rule.exact_case { "" } else { "(?i)" };
    let edges = if rule.whole { (r"(?<![\p{L}\d])", r"(?![\p{L}\d])") } else { ("", "") };
    Regex::new(&format!("{case}{}{body}{}", edges.0, edges.1)).expect("подсказка ударения")
}

/// Замена пишется строчными: заглавная первая буква текста переносится.
fn case_like(found: &str, value: &str) -> String {
    let tail = found.char_indices().nth(1).map_or("", |(i, _)| &found[i..]);
    if starts_upper(found) && value.starts_with(char::is_lowercase) && !is_upper(tail) { upper_first(value) } else { value.into() }
}

fn lowered(text: &str) -> String {
    text.chars().map(lower).collect()
}

impl Rules {
    pub fn new<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let (mut order, mut values): (Vec<&str>, HashMap<&str, &str>) = Default::default();
        for (key, value) in pairs {
            if values.insert(key, value).is_none() {
                order.push(key);
            }
        }
        order.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
        let mut count: HashMap<String, usize> = HashMap::new();
        let rules: Vec<Rule> = order.into_iter().map(|raw| {
            let exact_case = raw.starts_with('$') && raw.len() > 1;
            let shown = raw.strip_prefix('$').unwrap_or(raw);
            let low = shown.to_lowercase();
            let mask = has_mask(&low);
            let tokens: Vec<String> = TOKENS.find_iter(&low).map_while(Result::ok)
                .filter(|m| !(mask && (low[..m.start()].ends_with('*') || low[m.end()..].starts_with('*'))))
                .map(|m| m.as_str().to_owned())
                .collect();
            tokens.iter().for_each(|t| *count.entry(t.clone()).or_default() += 1);
            let edge = |c: char| letter(c) || mask && c == '*';
            let value = stars(&low, values[raw]);
            let key = if exact_case { shown.to_owned() } else { low.clone() };
            let wild = mask || low.contains(',');
            Rule {
                whole: low.starts_with(edge) && low.ends_with(edge),
                tokens,
                exact_case,
                stress_only: !wild && value.contains('+') && value.replace('+', "") == key,
                wild: wild.then(OnceLock::new),
                key,
                value,
            }
        }).collect();
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, r) in rules.iter().enumerate() {
            // Правило без целых слов ищется по пустому ключу — всегда.
            let anchor = r.tokens.iter().min_by_key(|t| count[*t]).cloned().unwrap_or_default();
            index.entry(anchor).or_default().push(i);
        }
        Self { rules, index }
    }

    pub fn apply(&self, text: &str) -> String {
        let low = lowered(text);
        let words: HashSet<&str> = all(&TOKENS, &low).into_iter().chain([""]).collect();
        let mut wanted: Vec<usize> = words.iter().filter_map(|w| self.index.get(*w)).flatten().copied()
            .filter(|i| self.rules[*i].tokens.iter().all(|t| words.contains(t.as_str())))
            .collect();
        wanted.sort_unstable();
        let mut out = text.to_owned();
        for i in wanted {
            let r = &self.rules[i];
            if let Some(re) = &r.wild {
                out = sub(re.get_or_init(|| pattern(r)), &out, |m| {
                    if !r.value.contains('*') {
                        return case_like(group(m, 0), &r.value);
                    }
                    let mut n = 0;
                    r.value.split('*').fold(None, |done: Option<String>, part| {
                        Some(match done {
                            None => part.to_owned(),
                            Some(s) => {
                                n += 1;
                                s + group(m, n) + part
                            }
                        })
                    }).unwrap_or_default()
                });
            } else {
                out = r.literal(out);
            }
        }
        sub(&DOUBLE_SPACES, &out, |_| " ".into()).trim().into()
    }
}

impl Rule {
    fn literal(&self, text: String) -> String {
        let low = lowered(&text);
        let hay = if self.exact_case { &text } else { &low };
        let mut spans = Vec::new();
        let mut from = 0;
        while let Some(at) = hay[from..].find(&self.key).map(|i| from + i) {
            let end = at + self.key.len();
            if !self.whole || !low[..at].ends_with(letter) && !low[end..].starts_with(letter) {
                spans.push((at, end));
                from = end;
            } else {
                from = at + hay[at..].chars().next().map_or(1, char::len_utf8);
            }
        }
        if spans.is_empty() {
            return text;
        }
        splice(&text, &spans, |found| {
            if !self.stress_only {
                return case_like(found, &self.value);
            }
            let mut letters = found.chars();
            self.value.chars().map(|c| if c == '+' { c } else { letters.next().unwrap_or(c) }).collect()
        })
    }
}
