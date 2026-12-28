//! Числа словами: количественные и порядковые, все падежи. Таблицы и порядок слов —
//! как в num2words (LGPL), чтобы чтение не отличалось от прежней программы.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Case {
    N,
    G,
    D,
    A,
    I,
    P,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gender {
    M,
    F,
    N,
}

/// Как согласовать число.
#[derive(Clone, Copy)]
pub struct Form {
    pub case: Case,
    pub gender: Gender,
    pub plural: bool,
    pub animate: bool,
}

impl Form {
    pub fn new(case: Case, gender: Gender) -> Self {
        Self { case, gender, plural: false, animate: true }
    }
    pub fn inanimate(self) -> Self {
        Self { animate: false, ..self }
    }
    pub fn plural(self, plural: bool) -> Self {
        Self { plural, ..self }
    }
    fn column(self) -> usize {
        if self.plural { 3 } else { self.gender as usize }
    }
}

const PLAIN: Form = Form { case: Case::N, gender: Gender::M, plural: false, animate: true };

/// Формы по падежам; четыре слова в клетке — м., ж., ср. род и мн. число; «а/б» — одушевлённое и нет.
const ONES: [[&str; 6]; 10] = [
    ["ноль", "ноля", "нолю", "ноль", "нолём", "ноле"],
    ["один одна одно одни", "одного одной одного одних", "одному одной одному одним", "одного/один одну одно одних/одни",
     "одним одной одним одними", "одном одной одном одних"],
    ["два две два двое", "двух двух двух двоих", "двум двум двум двоим", "двух/два двух/две два двоих",
     "двумя двумя двумя двоими", "двух двух двух двоих"],
    ["три три три трое", "трёх трёх трёх троих", "трём трём трём троим", "трёх/три трёх/три три троих",
     "тремя тремя тремя троими", "трёх трёх трёх троих"],
    ["четыре четыре четыре четверо", "четырёх четырёх четырёх четверых", "четырём четырём четырём четверым",
     "четырёх/четыре четырёх/четыре четыре четверых", "четырьмя четырьмя четырьмя четверыми", "четырёх четырёх четырёх четверых"],
    ["пять", "пяти", "пяти", "пять", "пятью", "пяти"],
    ["шесть", "шести", "шести", "шесть", "шестью", "шести"],
    ["семь", "семи", "семи", "семь", "семью", "семи"],
    ["восемь", "восьми", "восьми", "восемь", "восемью", "восьми"],
    ["девять", "девяти", "девяти", "девять", "девятью", "девяти"],
];
const TEENS: [&str; 10] = ["деся", "одиннадца", "двенадца", "тринадца", "четырнадца", "пятнадца", "шестнадца", "семнадца",
    "восемнадца", "девятнадца"];
const TENS: [[&str; 6]; 8] = [
    ["двадцать", "двадцати", "двадцати", "двадцать", "двадцатью", "двадцати"],
    ["тридцать", "тридцати", "тридцати", "тридцать", "тридцатью", "тридцати"],
    ["сорок", "сорока", "сорока", "сорок", "сорока", "сорока"],
    ["пятьдесят", "пятидесяти", "пятидесяти", "пятьдесят", "пятьюдесятью", "пятидесяти"],
    ["шестьдесят", "шестидесяти", "шестидесяти", "шестьдесят", "шестьюдесятью", "шестидесяти"],
    ["семьдесят", "семидесяти", "семидесяти", "семьдесят", "семьюдесятью", "семидесяти"],
    ["восемьдесят", "восьмидесяти", "восьмидесяти", "восемьдесят", "восемьюдесятью", "восьмидесяти"],
    ["девяносто", "девяноста", "девяноста", "девяносто", "девяноста", "девяноста"],
];
const HUNDREDS: [[&str; 6]; 9] = [
    ["сто", "ста", "ста", "сто", "ста", "ста"],
    ["двести", "двухсот", "двумстам", "двести", "двумястами", "двухстах"],
    ["триста", "трёхсот", "трёмстам", "триста", "тремястами", "трёхстах"],
    ["четыреста", "четырёхсот", "четырёмстам", "четыреста", "четырьмястами", "четырёхстах"],
    ["пятьсот", "пятисот", "пятистам", "пятьсот", "пятьюстами", "пятистах"],
    ["шестьсот", "шестисот", "шестистам", "шестьсот", "шестьюстами", "шестистах"],
    ["семьсот", "семисот", "семистам", "семьсот", "семьюстами", "семистах"],
    ["восемьсот", "восьмисот", "восьмистам", "восемьсот", "восемьюстами", "восьмистах"],
    ["девятьсот", "девятисот", "девятистам", "девятьсот", "девятьюстами", "девятистах"],
];
const THOUSAND: [[&str; 3]; 6] = [["тысяча", "тысячи", "тысяч"], ["тысячи", "тысяч", "тысяч"], ["тысяче", "тысячам", "тысячам"],
    ["тысячу", "тысячи", "тысяч"], ["тысячей", "тысячами", "тысячами"], ["тысяче", "тысячах", "тысячах"]];
const POWERS: [&str; 9] = ["миллион", "миллиард", "триллион", "квадриллион", "квинтиллион", "секстиллион", "септиллион",
    "октиллион", "нониллион"];
const POWER_ENDS: [[&str; 3]; 6] = [["", "а", "ов"], ["а", "ов", "ов"], ["у", "ам", "ам"], ["", "а", "ов"], ["ом", "ами", "ами"],
    ["е", "ах", "ах"]];
const ORDINAL_ONES: [(&str, bool); 10] = [("нулев", true), ("перв", false), ("втор", true), ("", false), ("четвёрт", false),
    ("пят", false), ("шест", true), ("седьм", true), ("восьм", true), ("девят", false)];
const ORDINAL_TENS: [(&str, bool); 8] = [("двадцат", false), ("тридцат", false), ("сороков", true), ("пятидесят", false),
    ("шестидесят", false), ("семидесят", false), ("восьмидесят", false), ("девяност", false)];
const THIRD: [&str; 6] = ["третий третья третье третьи", "третьего третьей третьего третьих", "третьему третьей третьему третьим",
    "третьего/третий третью третье третьих/третьи", "третьим третьей третьим третьими", "третьем третьей третьем третьих"];

fn pick(cell: &'static str, f: Form) -> &'static str {
    let word = cell.split(' ').nth(f.column()).unwrap_or(cell);
    match word.split_once('/') {
        Some((animate, thing)) => if f.animate { animate } else { thing },
        None => word,
    }
}

fn one(n: usize, f: Form) -> &'static str {
    pick(ONES[n][f.case as usize], f)
}

fn teen(n: usize, f: Form) -> String {
    let end = match f.case {
        Case::N | Case::A => "ть",
        Case::I => "тью",
        _ => "ти",
    };
    format!("{}{end}", TEENS[n])
}

/// Порядковое по основе; `hard` — ударное окончание: «втор-ой», а не «перв-ый».
fn ending(stem: &str, hard: bool, f: Form) -> String {
    let first = if hard { "ой" } else { "ый" };
    let end = match f.case {
        Case::N => [first, "ая", "ое", "ые"],
        Case::G => ["ого", "ой", "ого", "ых"],
        Case::D => ["ому", "ой", "ому", "ым"],
        Case::A => [if f.animate { "ого" } else { first }, "ую", "ое", if f.animate { "ых" } else { "ые" }],
        Case::I => ["ым", "ой", "ым", "ыми"],
        Case::P => ["ом", "ой", "ом", "ых"],
    };
    format!("{stem}{}", end[f.column()])
}

fn ordinal_one(n: usize, f: Form) -> String {
    if n == 3 {
        return pick(THIRD[f.case as usize], f).into();
    }
    ending(ORDINAL_ONES[n].0, ORDINAL_ONES[n].1, f)
}

fn plural(n: usize) -> usize {
    match (n % 10, n % 100) {
        (_, 11..=14) => 2,
        (1, _) => 0,
        (2..=4, _) => 1,
        _ => 2,
    }
}

fn power(group: usize, n: usize, case: Case) -> String {
    if group == 1 {
        THOUSAND[case as usize][plural(n)].into()
    } else {
        format!("{}{}", POWERS[group - 2], POWER_ENDS[case as usize][plural(n)])
    }
}

/// Тройки цифр от старшей к младшей.
fn groups(mut n: u128) -> Vec<usize> {
    let mut out = Vec::new();
    while n > 0 {
        out.push((n % 1000) as usize);
        n /= 1000;
    }
    out.reverse();
    out
}

/// Наибольшее число, для которого есть названия разрядов.
pub const LIMIT: u128 = 10u128.pow(33) - 1;

pub fn cardinal(n: u128, f: Form) -> String {
    if n == 0 {
        return one(0, f).into();
    }
    let parts = groups(n.min(LIMIT));
    let mut words: Vec<String> = Vec::new();
    for (i, &x) in parts.iter().enumerate().filter(|(_, x)| **x > 0) {
        let group = parts.len() - 1 - i;
        let (h, t, o) = (x / 100, x / 10 % 10, x % 10);
        if h > 0 {
            words.push(HUNDREDS[h - 1][f.case as usize].into());
        }
        if t > 1 {
            words.push(TENS[t - 2][f.case as usize].into());
        }
        if t == 1 {
            words.push(teen(o, f));
        } else if o > 0 {
            words.push(one(o, if group == 1 { Form { gender: Gender::F, ..f } } else { f }).into());
        }
        if group > 0 {
            words.push(power(group, x, f.case));
        }
    }
    words.join(" ")
}

pub fn ordinal(n: u128, f: Form) -> String {
    if n == 0 {
        return ordinal_one(0, f);
    }
    let parts = groups(n.min(LIMIT));
    let last = parts.iter().rposition(|x| *x > 0).unwrap();
    let joined = parts[parts.len() - 1] == 0;
    let genitive = Form { case: Case::G, ..PLAIN };
    let mut words: Vec<String> = Vec::new();
    for (i, &x) in parts.iter().enumerate().filter(|(_, x)| **x > 0) {
        let group = parts.len() - 1 - i;
        let (h, t, o) = (x / 100, x / 10 % 10, x % 10);
        if joined && i == last {
            // Одним словом: «двухтысячный», «двадцатипятимиллионный».
            let mut word = String::new();
            match h {
                0 => {}
                1 => word += "сто",
                _ => word += HUNDREDS[h - 1][1],
            }
            match t {
                0 | 1 => {}
                9 => word += "девяносто",
                _ => word += TENS[t - 2][1],
            }
            if t == 1 {
                word += &teen(o, genitive);
            } else if o == 1 {
                if t > 0 || h > 0 {
                    word += "одно";
                }
            } else if o > 0 {
                word += one(o, genitive);
            }
            let stem = if group == 1 { "тысячн".into() } else { format!("{}н", POWERS[group - 2]) };
            words.push(word + &ending(&stem, false, f));
            continue;
        }
        if h > 0 {
            words.push(if t == 0 && o == 0 {
                ending(if h == 1 { "сот" } else { HUNDREDS[h - 1][1] }, false, f)
            } else {
                HUNDREDS[h - 1][0].into()
            });
        }
        if t > 1 {
            words.push(if o == 0 { ending(ORDINAL_TENS[t - 2].0, ORDINAL_TENS[t - 2].1, f) } else { TENS[t - 2][0].into() });
        }
        if t == 1 {
            words.push(ending(&format!("{}т", TEENS[o]), false, f));
        } else if o > 0 {
            if group == 0 {
                words.push(ordinal_one(o, f));
            } else if !(o == 1 && h == 0 && t == 0) {
                words.push(one(o, Form { gender: if group == 1 { Gender::F } else { Gender::M }, ..PLAIN }).into());
            }
        }
        if group > 0 {
            words.push(power(group, x, if i == last { f.case } else { Case::N }));
        }
    }
    words.join(" ")
}
