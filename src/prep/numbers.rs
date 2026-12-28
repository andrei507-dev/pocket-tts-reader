//! Числа, даты, время, единицы и сокращения — словами, в нужном падеже.
use std::collections::HashMap;
use std::sync::LazyLock;

use super::morph::{self as g, Morph, Parse};
use super::spell::{Case, Form, Gender, LIMIT, cardinal, ordinal};
use super::util::*;

const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября",
    "ноября", "декабря"];
/// От длинных к коротким: в таком порядке их ищет выражение.
const UNITS: [(&str, &str); 18] = [("мин", "минута"), ("сек", "секунда"), ("руб", "рубль"), ("кг", "килограмм"),
    ("мг", "миллиграмм"), ("км", "километр"), ("см", "сантиметр"), ("мм", "миллиметр"), ("мл", "миллилитр"), ("°c", "градус"),
    ("г", "грамм"), ("м", "метр"), ("л", "литр"), ("ч", "час"), ("₽", "рубль"), ("$", "доллар"), ("€", "евро"), ("%", "процент")];
const STRUCTURAL: [&str; 14] = ["глава", "часть", "книга", "том", "серия", "выпуск", "раздел", "пункт", "статья", "страница",
    "акт", "сцена", "явление", "глава"];
const ROMAN_HEADS: [&str; 10] = ["век", "столетие", "глава", "том", "акт", "часть", "книга", "раздел", "эпоха", "тысячелетие"];

rx!(NUMBER, format!(
    r"(?i)(?P<num>(?<!\w)[−+-]?)?(?P<int>\d{{1,3}}(?:[ \u{{202f}}\u{{a0}}]\d{{3}})+(?!\d)|\d+)(?P<frac>[.,/]\d+)?(?:[ \u{{a0}}\u{{202f}}]*(?P<unit>{})(?![а-яёa-z]))?",
    UNITS.map(|u| u.0.replace('$', r"\$")).join("|")));
rx!(MARKER_CONTEXT, r"(?i)\b(?:([а-яё]+)[^\S\r\n]+)?([а-яё]+)[^\S\r\n]+\z");
rx!(LEFT_WORD, r"([а-яё]+)\s*\z");
rx!(RIGHT_WORD, format!(r"\A\s+({WORD})"));
rx!(LEFT_ANY, format!(r"({WORD})\s+\z"));
rx!(BIBLE_BOOKS, r"(?i)(?:быти|исход|левит|числ|второзакон|навин|суд(?:ей|ьи)|руф|царств|паралипоменон|ездр|неем|есфир|иов|псал|притч|екклесиаст|песн|иса[ий]|иереми|плач|иезекиил|даниил|осии|иоил|амос|авди|ион[аые]|михе|наум|аввакум|софони|агге|захари|малахи|матфе|марк|лук[аиие]|иоанн|деяни|иаков|петр|римлян|коринфян|галат|ефесян|филиппийц|колоссян|фессалоникийц|тимофе|тит[уа]|филимон|евре|откровени|апокалипсис)[а-яё]*[^\S\n]*\(?[^\S\n]*(?=\n?\z)");
rx!(BIBLE_SHORT, r"(?i)(?<![а-яё])(?:быт|исх|лев|чис|втор|нав|суд|руф|цар|пар|езд|неем|есф|пс|притч|еккл|песн|ис|иер|иез|дан|ос|иоил|ам|авд|мих|авв|соф|агг|зах|мал|мф|мк|лк|ин|деян|иак|пет|рим|кор|гал|еф|флп|кол|фес|тим|флм|евр|откр)\.?\s*\(?\s*\z");
rx!(BIBLE_TIME, r"(?i)(?<![а-яё])(?:в|во|к|ко|с|со|до|около|после|между|часов|часа)[^\S\n]*(?=\n?\z)");
rx!(RATIO_WORDS, r"(?i)(?:соотношени|пропорци|масштаб|отношении|смеша|смешив|разбав|разведи|развести)[а-яё]*[^.!?\n]{0,15}(?=\n?\z)");
rx!(SCORE_WORDS, r"(?i)(?:сч[её]т|матч|ничь|выигр|победи|проигр|сравня|игр[аы]|партия|тайм|период|гол)[а-яё]*[^.!?\n]{0,25}(?=\n?\z)");
const DATE_END: &str = r"(?!\d)(?:[ \t]+(?:года\b|г\.(?!\w)))?";
rx!(DATE_ISO, format!(r"(?<!\d)(?P<year>\d{{4}})-(?P<month>\d{{2}})-(?P<day>\d{{2}}){DATE_END}"));
rx!(DATE, format!(r"(?<!\d)(?P<day>\d{{1,2}})[./-](?P<month>\d{{1,2}})[./-](?P<year>\d{{4}}){DATE_END}"));
rx!(DAY, format!(r"(?i)\b(\d{{1,2}})\s+({})\b", MONTHS.join("|")));
rx!(MONEY, r"([$€₽])\s*(\d+(?:[.,]\d+)?)");
rx!(FRACTION, "[¼½¾⅓⅔⅛⅜⅝⅞]");
rx!(ENDING, r"(?i)\b(\d+)-(й|ый|ой|я|ая|е|ое|го|му|м|ом|ым|ую)\b");
rx!(VERSE, r"(?<![\d:])(?P<sp>[ \t]*)(?P<ch>\d{1,3}):(?P<v1>\d{1,3})(?:\s*[–—-]\s*(?P<v2>\d{1,3}))?(?![\d:])");
rx!(PAIR, r"(?<![\d:.,])(\d{1,4}):(\d{1,7})(?![\d:]|[.,]\d)");
rx!(CLOCK, r"(?<!\d)([01]?\d|2[0-3]):([0-5]\d)(?!\d)");
rx!(FROM_BEFORE, r"(?i)\bс\s+\z");
rx!(ROMAN, r"\b[IVXLCDM]+\b");
rx!(ROMAN_VALID, r"\AM{0,3}(CM|CD|D?C{0,3})(XC|XL|L?X{0,3})(IX|IV|V?I{0,3})\z");
rx!(YEAR_SHORT, r"(?<=\d{4})\s+(?i:г)\.(?=\s|\z)");
rx!(IN_YEAR, r"(?i)\bв\s+\d{4}\z");
rx!(OF_YEAR, r"(?i)\b(?:до|с|после)\s+\d{4}\z");
rx!(ON_PAGE, r"(?i)\bна\s+стр\.\s*(\d+)\b");
rx!(CITY, r"\b((?i:в|из|к|над|о))\s+г\.(?=\s+[А-ЯЁ])");
rx!(SHORT, r"(?i)\b(?:т\.\s*[деп]\.|стр\.|г\.)");
rx!(NEXT_WORD, r"\A\s*([^\W\d_]+)");
rx!(SYMBOL, "[№&%₽$€]");
rx!(FOOTNOTE_OPEN, r"\[\^?\z");
rx!(LIST_ITEM, r"\A[.)]\s");
rx!(YEAR_WORD, r"\A\s+год(?:у|а|ом|е)?\b");
rx!(IN_BEFORE, r"\bв\s*\z");

static PREPOSITIONS: LazyLock<HashMap<&str, Case>> = LazyLock::new(|| {
    [(Case::G, "до от без из около после для у более менее кроме"), (Case::A, "за через про"), (Case::D, "к ко по"),
     (Case::I, "между над перед под со с"), (Case::P, "о об при")]
        .into_iter().flat_map(|(c, words)| words.split(' ').map(move |w| (w, c))).collect()
});

fn mark(case: Case) -> u128 {
    match case {
        Case::N => g::NOMN,
        Case::G => g::GENT,
        Case::D => g::DATV,
        Case::A => g::ACCS,
        Case::I => g::ABLT,
        Case::P => g::LOCT,
    }
}

fn case_of(mark: u128) -> Option<Case> {
    Some(match mark {
        g::NOMN => Case::N,
        g::GENT | g::GEN2 => Case::G,
        g::DATV => Case::D,
        g::ACCS => Case::A,
        g::ABLT => Case::I,
        g::LOCT | g::LOC2 => Case::P,
        _ => return None,
    })
}

fn gender_of(mark: u128) -> Option<Gender> {
    Some(match mark {
        g::MASC => Gender::M,
        g::FEMN => Gender::F,
        g::NEUT => Gender::N,
        _ => return None,
    })
}

fn say(n: u128) -> String {
    cardinal(n, Form::new(Case::N, Gender::M))
}

fn int(s: &str) -> u128 {
    s.chars().filter_map(|c| c.to_digit(10)).fold(0u128, |n, d| n.saturating_mul(10).saturating_add(d as u128))
}

fn real_date(day: u128, month: u128, year: u128) -> bool {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    year > 0 && (1..=12).contains(&month) && day >= 1 && day <= days[month as usize - 1]
}

pub struct Numbers<'a> {
    pub morph: &'a Morph,
}

impl Numbers<'_> {
    /// Падеж числа по предлогу перед ним и слову после него.
    fn context(&self, text: &str, (start, end): (usize, usize)) -> (Case, Option<Parse>) {
        let left = before(text, start, 64).to_lowercase();
        let prep = first(&LEFT_WORD, &left).map_or("", |m| m.get(1).unwrap().as_str());
        let forms = first(&RIGHT_WORD, after(text, end, 80)).map(|m| self.morph.parse(&group(&m, 1).to_lowercase()));
        let forms: &[Parse] = forms.as_ref().map_or(&[], |f| f);
        let noun = forms.iter().find(|p| p.tag.any(g::NOUN)).or(forms.first());
        let has = |case: u128| forms.iter().any(|p| p.tag.case() & case != 0);
        let mut case = PREPOSITIONS.get(prep).copied().unwrap_or(Case::N);
        if ["в", "во", "на"].contains(&prep) {
            case = if has(g::LOCT | g::LOC2) { Case::P } else { Case::A };
        }
        if ["с", "со"].contains(&prep) && has(g::GENT) && !has(g::ABLT) {
            case = Case::G;
        }
        if case == Case::N && let Some(own) = noun.map(|n| n.tag.case()).filter(|c| c & (g::ABLT | g::DATV | g::LOCT) != 0) {
            case = case_of(own).unwrap_or(case);
        }
        (case, noun.cloned())
    }

    /// Слово в падеже числа: «пять» + «час» → «часов».
    fn noun(&self, lemma: &str, n: u128, case: Case, fractional: bool) -> String {
        let forms = self.morph.parse(lemma);
        let form = if fractional {
            self.morph.inflect(&forms[0], g::GENT | g::SING)
        } else if matches!(case, Case::N | Case::A) {
            self.morph.agree(&forms[0], (n % 100) as u64)
        } else {
            let number = if n % 10 == 1 && n % 100 != 11 { g::SING } else { g::PLUR };
            self.morph.inflect(&forms[0], mark(case) | number)
        };
        form.unwrap_or_else(|| lemma.into())
    }

    /// «в главе 5» → «в главе пятой».
    fn structural(&self, text: &str, start: usize, n: u128) -> Option<String> {
        let context = first(&MARKER_CONTEXT, before(text, start, 80))?;
        let prep = group(&context, 1).to_lowercase();
        let forms = self.morph.parse(&group(&context, 2).to_lowercase());
        let nouns: Vec<&Parse> = forms.iter()
            .filter(|p| p.tag.any(g::NOUN) && STRUCTURAL.contains(&p.normal.as_str()) && p.tag.any(g::INAN))
            .collect();
        let cases: &[u128] = match prep.as_str() {
            "в" | "во" | "на" => &[g::LOCT, g::ACCS],
            "с" | "со" => &[g::ABLT, g::GENT],
            p => match PREPOSITIONS.get(p).copied().map_or(Case::N, |c| c) {
                Case::N => &[g::NOMN],
                Case::G => &[g::GENT],
                Case::D => &[g::DATV],
                Case::A => &[g::ACCS],
                Case::I => &[g::ABLT],
                Case::P => &[g::LOCT],
            },
        };
        let noun = cases.iter().find_map(|c| nouns.iter().find(|p| p.tag.case() == *c)).or(nouns.first())?;
        let mut need = noun.tag.number() | mark(case_of(noun.tag.case())?);
        if noun.tag.any(g::SING) {
            need |= noun.tag.gender();
        }
        if noun.tag.case() == g::ACCS && (noun.tag.any(g::PLUR) || noun.tag.any(g::MASC)) {
            need |= g::INAN;
        }
        let words = ordinal(n, Form::new(Case::N, Gender::M));
        let (head, last) = words.rsplit_once(' ').map_or(("", words.as_str()), |(h, l)| (h, l));
        let form = self.morph.parse(last).iter().filter(|p| p.tag.any(g::ADJF)).find_map(|p| self.morph.inflect(p, need))?;
        Some(if head.is_empty() { form } else { format!("{head} {form}") })
    }

    fn number(&self, m: &Captures, text: &str) -> String {
        let (start, end) = span(m);
        let raw = &text[start..end];
        let (sign, frac, unit) = (named(m, "num"), named(m, "frac"), named(m, "unit"));
        let next = text[end..].chars().next();
        if next == Some(']') && has(&FOOTNOTE_OPEN, before(text, start, 2)) {
            return raw.into();
        }
        if has(&LIST_ITEM, after(text, end, 3)) && last_line(&text[..start]).trim().is_empty() {
            return raw.into();
        }
        let bare = sign.is_empty() && frac.is_empty() && unit.is_empty();
        let digits = named(m, "int");
        if bare && text[..start].chars().next_back().is_some_and(char::is_alphabetic) {
            // Код из букв и цифр («ТВ2», «А4»): число отдельным словом, без согласования с соседями.
            let gap = if next.is_some_and(char::is_alphabetic) { " " } else { "" };
            return format!(" {}{gap}", say(int(digits)));
        }
        let (mut case, noun) = self.context(text, (start, end));
        let by_digit = |s: &str| s.chars().filter_map(|c| c.to_digit(10)).map(|d| say(d as u128)).collect::<Vec<_>>().join(" ");
        if digits.chars().filter(|c| c.is_numeric()).count() > 30 {
            return by_digit(digits);
        }
        let n = int(digits);
        if bare && let Some(words) = self.structural(text, start, n) {
            return words;
        }
        let suffix = after(text, end, 48).to_lowercase();
        let unit = unit.to_lowercase();
        let lemma = UNITS.iter().find(|u| u.0 == unit).map(|u| u.1);
        if (999..=2999).contains(&n) && (has(&YEAR_WORD, &suffix) || named(m, "unit") == "г" && suffix.starts_with('.')) {
            let word = suffix.trim_start();
            let whole = |w: &str| word.strip_prefix(w).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
            if whole("году") || has(&IN_BEFORE, &text[..start].to_lowercase()) {
                case = Case::P;
            } else if whole("года") {
                case = Case::G;
            }
            let year = ordinal(n, Form::new(case, Gender::M));
            return if lemma.is_some() { format!("{year} {}", self.noun("год", 1, case, false)) } else { year };
        }
        let gender = match lemma {
            Some(unit) => gender_of(self.morph.tag(unit).gender()),
            None => noun.as_ref().and_then(|n| gender_of(n.tag.gender())),
        }.unwrap_or(Gender::M);
        let single = |n: u128| n % 10 == 1 && n % 100 != 11;
        let direct = matches!(case, Case::N | Case::A);
        let mut value = if let Some(below) = frac.strip_prefix('/') {
            let below = int(below);
            if below > LIMIT {
                return raw.into();
            }
            let form = Form::new(if single(n) || !direct { case } else { Case::G }, Gender::F).plural(!single(n));
            format!("{} {}", cardinal(n, Form::new(case, Gender::F)), ordinal(below, form))
        } else if !frac.is_empty() {
            let places = frac.chars().count() - 1;
            if places > 18 {
                let tail = lemma.map(|u| format!(" {}", self.noun(u, n, case, true))).unwrap_or_default();
                return format!("{} запятая {}{tail}", cardinal(n, Form::new(case, Gender::M)), by_digit(&frac[1..]));
            }
            let part = |count: u128, base: u128| {
                let own = if !single(count) && direct { Case::G } else { case };
                let label = if base == 1 {
                    let need = mark(own) | if single(count) { g::SING | g::FEMN } else { g::PLUR };
                    self.morph.inflect(&self.morph.parse("целый")[0], need).unwrap_or_default()
                } else {
                    ordinal(base, Form::new(own, Gender::F).plural(!single(count)))
                };
                format!("{} {label}", cardinal(count, Form::new(case, Gender::F).inanimate()))
            };
            format!("{} {}", part(n, 1), part(int(&frac[1..]), 10u128.pow(places as u32)))
        } else {
            let animate = lemma.is_none() && noun.as_ref().is_some_and(|p| p.tag.any(g::ANIM));
            cardinal(n, Form { animate, ..Form::new(case, gender) })
        };
        if let Some(lemma) = lemma {
            value += &format!(" {}", self.noun(lemma, n, case, !frac.is_empty()));
            if unit == "°c" {
                value += " цельсия";
            }
        }
        match sign {
            "-" | "−" => format!("минус {value}"),
            "+" => format!("плюс {value}"),
            _ => value,
        }
    }

    fn roman(&self, m: &Captures, text: &str) -> String {
        let (start, end) = span(m);
        let raw = &text[start..end];
        if !has(&ROMAN_VALID, raw) {
            return raw.into();
        }
        let values: Vec<i32> = raw.chars().map(|c| match c {
            'I' => 1, 'V' => 5, 'X' => 10, 'L' => 50, 'C' => 100, 'D' => 500, _ => 1000,
        }).collect();
        let n = values.iter().enumerate()
            .map(|(i, v)| if values.get(i + 1).is_some_and(|next| v < next) { -v } else { *v })
            .sum::<i32>() as u128;
        if let Some(words) = self.structural(text, start, n) {
            return words;
        }
        let left = first(&LEFT_ANY, before(text, start, 64)).map(|m| group(&m, 1).to_owned());
        let right = first(&RIGHT_WORD, after(text, end, 64)).map(|m| group(&m, 1).to_owned());
        for (word, is_left) in [(right, false), (left, true)] {
            let Some(word) = word else { continue };
            let forms = self.morph.parse(&word);
            let head = |p: &Parse| ROMAN_HEADS.contains(&p.normal.as_str());
            let p = forms.iter().find(|p| head(p) && p.tag.any(g::INAN)).unwrap_or(&forms[0]);
            if head(p) || is_left && p.tag.any(g::NAME | g::SURN) {
                let gender = gender_of(p.tag.gender()).unwrap_or(Gender::M);
                return ordinal(n, Form::new(case_of(p.tag.case()).unwrap_or(Case::N), gender));
            }
        }
        raw.into()
    }

    /// «Анне Г. Йенсен»: заглавная буква с точкой — инициал, а не «город».
    fn initial(&self, raw: &str, rest: &str) -> bool {
        let letters: Vec<char> = raw.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() > 2 || !letters.last().is_some_and(|c| c.is_uppercase()) {
            return false;
        }
        if letters.len() == 1 && let Some(next) = first(&NEXT_WORD, rest).filter(|m| starts_upper(group(m, 1))) {
            let forms = self.morph.parse(&group(&next, 1).to_lowercase());
            if forms.iter().any(|p| p.tag.any(g::GEOX)) && !forms.iter().any(|p| p.tag.any(g::NAME | g::SURN | g::PATR)) {
                return false;
            }
        }
        true
    }

    pub fn run(&self, text: &str) -> String {
        let calendar = |m: &Captures, text: &str| {
            let (day, month, year) = (int(named(m, "day")), int(named(m, "month")), int(named(m, "year")));
            if !real_date(day, month, year) {
                return group(m, 0).to_owned();
            }
            // Голая дата в рассказе обычно отвечает на «когда?».
            let case = match self.context(text, span(m)).0 {
                Case::N => Case::G,
                case => case,
            };
            format!("{} {} {} года", ordinal(day, Form::new(case, Gender::N)), MONTHS[month as usize - 1],
                    ordinal(year, Form::new(Case::G, Gender::M)))
        };
        let text = &sub(&DATE_ISO, text, |m| calendar(m, text));
        let text = &sub(&DATE, text, |m| calendar(m, text));
        let text = &sub(&DAY, text, |m| format!("{} {}", ordinal(int(group(m, 1)), Form::new(Case::G, Gender::N)), group(m, 2)));
        let text = &sub(&MONEY, text, |m| format!("{} {}", group(m, 2), group(m, 1)));
        let text = &sub(&FRACTION, text, |m| {
            let value = match group(m, 0) {
                "¼" => "1/4", "½" => "1/2", "¾" => "3/4", "⅓" => "1/3", "⅔" => "2/3", "⅛" => "1/8", "⅜" => "3/8", "⅝" => "5/8", _ => "7/8",
            };
            let and = text[..span(m).0].ends_with(|c: char| c.is_ascii_digit());
            format!("{}{value}", if and { " и " } else { "" })
        });
        let text = &sub(&ENDING, text, |m| {
            use {Case::*, Gender::{F, M}};
            let end = group(m, 2).to_lowercase();
            let (mut case, mut gender) = match end.as_str() {
                "й" | "ый" | "ой" => (N, M),
                "я" | "ая" => (N, F),
                "е" | "ое" => (N, Gender::N),
                "го" => (G, M),
                "му" => (D, M),
                "м" | "ом" => (P, M),
                "ым" => (I, M),
                _ => (A, F),
            };
            if end == "й" && let (own, Some(noun)) = self.context(text, span(m)) {
                (case, gender) = (own, gender_of(noun.tag.gender()).unwrap_or(gender));
            }
            let n = int(group(m, 1));
            if n > LIMIT { group(m, 0).into() } else { ordinal(n, Form::new(case, gender)) }
        });
        let text = &sub(&VERSE, text, |m| {
            // «Исход 20:15» → «Исход, глава двадцать, стих пятнадцать»; «в 20:15» — время.
            let (start, _) = span(m);
            let left = before(text, start, 50);
            if has(&BIBLE_TIME, left) || !(has(&BIBLE_SHORT, left) || has(&BIBLE_BOOKS, left)) {
                return group(m, 0).into();
            }
            let part = |name: &str| say(int(named(m, name)));
            let verses = if m.name("v2").is_some() {
                format!("стихи {} — {}", part("v1"), part("v2"))
            } else {
                format!("стих {}", part("v1"))
            };
            let gap = named(m, "sp");
            let letter = text[..start].ends_with(char::is_alphabetic);
            format!("{}глава {}, {verses}", if !gap.is_empty() && letter { ", " } else { gap }, part("ch"))
        });
        let text = &sub(&PAIR, text, |m| {
            // «в соотношении 1:1», «счёт 3:2»; время «17:30» не трогаем.
            let (a, b) = (int(group(m, 1)), int(group(m, 2)));
            let left = before(text, span(m).0, 40);
            if has(&RATIO_WORDS, left) {
                return format!("{} к {}", say(a), cardinal(b, Form::new(Case::D, Gender::M)));
            }
            if group(m, 2).chars().count() == 2 && a <= 23 && b <= 59 && !has(&SCORE_WORDS, left) {
                return group(m, 0).into();
            }
            format!("{} — {}", say(a), say(b))
        });
        let text = &sub(&CLOCK, text, |m| {
            let (hour, minute) = (int(group(m, 1)), int(group(m, 2)));
            let mut case = self.context(text, span(m)).0;
            if has(&FROM_BEFORE, before(text, span(m).0, 8)) {
                case = Case::G;
            }
            format!("{} {} {} {}", cardinal(hour, Form::new(case, Gender::M).inanimate()), self.noun("час", hour, case, false),
                    cardinal(minute, Form::new(case, Gender::F).inanimate()), self.noun("минута", minute, case, false))
        });
        let text = &sub(&ROMAN, text, |m| self.roman(m, text));
        let text = &sub(&YEAR_SHORT, text, |m| {
            let left = &text[..span(m).0];
            if has(&IN_YEAR, left) { " году" } else if has(&OF_YEAR, left) { " года" } else { " год" }.into()
        });
        let text = &sub(&ON_PAGE, text, |m| format!("на странице {}", say(int(group(m, 1)))));
        let text = &sub(&NUMBER, text, |m| self.number(m, text));
        let text = &sub(&CITY, text, |m| {
            let prep = group(m, 1);
            let case = match prep.to_lowercase().as_str() {
                "из" => Case::G,
                "к" => Case::D,
                "над" => Case::I,
                _ => Case::P,
            };
            format!("{prep} {}", self.noun("город", 1, case, false))
        });
        let text = &sub(&SHORT, text, |m| {
            let raw = group(m, 0);
            if self.initial(raw, &text[span(m).1..]) {
                return raw.into();
            }
            match raw.to_lowercase().split_whitespace().collect::<String>().as_str() {
                "т.д." => "так далее",
                "т.е." => "то есть",
                "т.п." => "тому подобное",
                "стр." => "страница",
                _ => "город",
            }.into()
        });
        sub(&SYMBOL, text, |m| {
            let word = match group(m, 0) {
                "№" => "номер", "&" => "и", "%" => "процентов", "₽" => "рублей", "$" => "долларов", _ => "евро",
            };
            format!(" {word} ")
        })
    }
}
