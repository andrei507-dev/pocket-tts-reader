//! Числа словами для сверки с num2words: строки «n вид падеж род мн одуш = слова».
use pocket_tts_reader::prep::spell::{Case, Form, Gender, cardinal, ordinal};

fn main() {
    let mut list: Vec<u128> = (0..1200).chain((1200..100_000).step_by(371)).collect();
    list.extend([2000, 5000, 11000, 21000, 90000, 100000, 121000, 999999, 1000000, 1000001, 2000000, 21000000, 1234567890,
                 10u128.pow(12), 10u128.pow(18), 123456789012345678901234567890]);
    let mut out = String::new();
    for n in list {
        for (c, case) in [Case::N, Case::G, Case::D, Case::A, Case::I, Case::P].into_iter().enumerate() {
            for (g, gender) in [Gender::M, Gender::F, Gender::N].into_iter().enumerate() {
                for plural in [false, true] {
                    for animate in [false, true] {
                        let f = Form { case, gender, plural, animate };
                        let key = format!("{n} {c} {g} {} {}", plural as u8, animate as u8);
                        out += &format!("{key} = {} | {}\n", cardinal(n, f), ordinal(n, f));
                    }
                }
            }
        }
    }
    print!("{out}");
}
