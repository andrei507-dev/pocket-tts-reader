//! Печатает план чтения для сверки с прежней программой: plan_dump ПРАВИЛА.txt КНИГА.txt…
use pocket_tts_reader::{plan, speech_rules::SpeechRules};
fn main() {
    let mut args = std::env::args().skip(1);
    let rules = SpeechRules::load(std::path::Path::new(&args.next().unwrap()));
    let mut out = String::new();
    for path in args {
        let text = std::fs::read_to_string(&path).unwrap();
        for unit in plan::units(text.trim_start_matches('\u{feff}')) {
            out += &format!("{}\t{}\t{}\t{}\n", unit.pause, unit.seed, unit.text, rules.apply(&unit.text));
        }
    }
    use std::io::Write;
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}
