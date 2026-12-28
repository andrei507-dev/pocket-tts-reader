//! Чтение латиницы: `latin_try <фраза>…`
fn main() -> anyhow::Result<()> {
    let latin = pocket_tts_reader::prep::latin::Latin::open("", std::path::Path::new("data/cmudict/cmudict.dict"))?;
    std::env::args().skip(1).for_each(|a| println!("{a}\n  {}", latin.run(&a)));
    Ok(())
}
