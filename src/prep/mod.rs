//! Подготовка книги к озвучиванию: пометы, числа, латиница, «ё», ударения, очистка.
pub mod accent;
pub mod latin;
pub mod marks;
pub mod morph;
pub mod numbers;
pub mod rules;
pub mod spell;
pub mod stress;
pub mod tidy;
pub mod util;
pub mod yo;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};

use util::*;

/// Словарь фраз пользователя: «исходная фраза = замена».
pub struct Swaps {
    exact: HashMap<String, String>,
    loose: HashMap<String, String>,
    find: Phrases,
    /// Правые части записей: в этих местах «е/ё» и ударения уже решены.
    pub decided: Phrases,
}

impl Swaps {
    pub fn new(text: &str) -> Result<Self> {
        let (mut order, mut exact, mut loose) = (Vec::new(), HashMap::new(), HashMap::new());
        for (n, line) in entries(text) {
            let (key, value) = line.split_once('=').map_or(("", ""), |(k, v)| (k.trim(), v.trim()));
            let key = key.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
            if key.is_empty() || value.is_empty() || value.contains('=') {
                bail!("custom_phrases.txt, строка {n}: укажите исходную фразу = замену");
            }
            if exact.insert(key.clone(), value.to_owned()).is_some() {
                bail!("custom_phrases.txt, строка {n}: фраза «{key}» указана повторно");
            }
            loose.entry(no_yo(&key)).or_insert_with(|| value.to_owned());
            order.push(key);
        }
        Ok(Self {
            find: Phrases::new(order.iter().map(|k| k.as_str()), true, ""),
            decided: Phrases::new(exact.values().map(|v| v.as_str()), false, ""),
            exact,
            loose,
        })
    }

    pub fn run(&self, text: &str) -> String {
        splice(text, &self.find.find(text), |found| {
            let key = found.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
            let value = self.exact.get(&key).unwrap_or_else(|| &self.loose[&no_yo(&key)]);
            if is_upper(found) {
                value.to_uppercase()
            } else if starts_upper(found) {
                upper_first(value)
            } else {
                value.clone()
            }
        })
    }
}

pub struct Prep {
    pub morph: morph::Morph,
    pub swaps: Swaps,
    pub latin: latin::Latin,
    pub yo: yo::Yo,
    pub stress: stress::Stress,
}

impl Prep {
    /// `root` — папка программы: `data` и словари `custom_*.txt` (их может не быть).
    pub fn open(root: &Path) -> Result<Self> {
        let data = root.join("data");
        let own = |name: &str| -> Result<String> {
            let path = root.join(name);
            if !path.exists() {
                return Ok(String::new());
            }
            std::fs::read_to_string(&path).with_context(|| format!("не читается {}", path.display()))
        };
        let hints = data.join("dicts/replace_system.txt");
        let hints = std::fs::read_to_string(&hints).with_context(|| format!("не читается {}", hints.display()))?;
        std::thread::scope(|s| {
            let accent = s.spawn(|| accent::Accent::open(&data.join("stress"), &data.join("dicts/stress_system.txt")));
            let latin = s.spawn(|| latin::Latin::open(&own("custom_translit.txt")?, &data.join("cmudict/cmudict.dict")));
            let morph = morph::Morph::open(&data.join("morph"))?;
            let accent = accent.join().unwrap()?;
            Ok(Self {
                morph,
                swaps: Swaps::new(&own("custom_phrases.txt")?)?,
                latin: latin.join().unwrap()?,
                yo: yo::Yo::open(&data.join("stress/yo_words.txt"))?,
                stress: stress::Stress::new(accent, &own("custom_stress.txt")?, &hints)?,
            })
        })
    }

    /// Кусок книги без ударений имён по всей книге; второе — угаданные имена.
    fn block(&self, text: &str, name: &dyn Fn(&str) -> bool) -> (String, Vec<String>) {
        let t = self.swaps.run(&marks::fix_mixed(&marks::author_stress(text)));
        let t = marks::names_yo(&t, &self.swaps.decided.find(&t), &self.morph);
        let t = numbers::Numbers { morph: &self.morph }.run(&t);
        let t = tidy::letter_case(&self.latin.run(&t));
        let t = self.yo.run(&t, &self.swaps.decided.find(&t), &self.morph, &self.stress.accent);
        let (t, guesses) = self.stress.run(&t, &self.swaps.decided, name, &self.morph);
        (tidy::clean(&t), guesses)
    }

    /// Заголовки: в том виде, какой они получат в готовой книге, и как были.
    pub fn titles(&self, titles: &[String]) -> Vec<(String, String)> {
        titles.iter().map(|t| (self.block(t, &|_| false).0, t.clone())).collect()
    }

    /// Вся книга. `progress` получает (готово кусков, всего) и отвечает, продолжать ли; None — остановили.
    pub fn run(&self, text: &str, progress: &(dyn Fn(usize, usize) -> bool + Sync)) -> Option<String> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\u{a0}', " ");
        let text = marks::number_chapters(&text);
        let blocks: Vec<(String, &str)> = tidy::blocks(&text).into_iter().map(|(t, gap)| (marks::book_marks(t), gap)).collect();
        // Слово → кусок, где оно впервые написано с заглавной буквы.
        let mut names: HashMap<String, usize> = HashMap::new();
        for (i, (t, _)) in blocks.iter().enumerate() {
            for word in marks::capitalized(t) {
                names.entry(word).or_insert(i);
            }
        }
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let ready = Mutex::new(vec![None; blocks.len()]);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 6);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((t, _)) = blocks.get(i) else { return };
                    let out = self.block(t, &|w| names.get(w).is_some_and(|at| *at <= i));
                    ready.lock().unwrap()[i] = Some(out);
                    if !progress(done.fetch_add(1, Ordering::Relaxed) + 1, blocks.len()) {
                        next.store(blocks.len(), Ordering::Relaxed);
                    }
                });
            }
        });
        let (mut out, mut gap, mut guesses) = (String::new(), String::new(), Vec::new());
        for (ready, (_, after)) in ready.into_inner().unwrap().into_iter().zip(&blocks) {
            let (t, names) = ready?;
            guesses.extend(names);
            if !t.is_empty() {
                out += &gap;
                out += &t;
                gap = (*after).into();
            } else if !out.is_empty() {
                gap = after.chars().chain(gap.chars()).take(2).collect();
            }
        }
        Some(self.stress.unify(&out, &guesses, &self.morph))
    }
}
