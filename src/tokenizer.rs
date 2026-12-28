//! Токенизатор SentencePiece (BPE): читает tokenizer.model и делит текст так же, как оригинал.
use anyhow::{Context, Result, bail};
use std::{collections::HashMap, path::Path};
use unicode_normalization::UnicodeNormalization;

const SPACE: char = '\u{2581}';

pub struct Tokenizer {
    pieces: HashMap<String, (u32, f32)>,
    unk: u32,
}

/// Поле protobuf: номер и значение (для чисел — сырые байты).
struct Fields<'a>(&'a [u8]);

enum Value<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Value<'a>);
    fn next(&mut self) -> Option<Self::Item> {
        let tag = varint(&mut self.0)?;
        let size = match tag & 7 {
            0 => return Some((tag >> 3, Value::Int(varint(&mut self.0)?))),
            1 => 8,
            2 => varint(&mut self.0)? as usize,
            5 => 4,
            _ => return None,
        };
        let (head, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some((tag >> 3, Value::Bytes(head)))
    }
}

impl Tokenizer {
    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("Не открывается {}", path.display()))?;
        let (mut pieces, mut unk, mut index) = (HashMap::new(), None, 0);
        for (number, value) in Fields(&data) {
            match (number, value) {
                (1, Value::Bytes(piece)) => {
                    let (mut text, mut score, mut kind) = (String::new(), 0.0, 1);
                    for field in Fields(piece) {
                        match field {
                            (1, Value::Bytes(b)) => text = String::from_utf8(b.to_vec())?,
                            (2, Value::Bytes(b)) => score = f32::from_le_bytes(b.try_into()?),
                            (3, Value::Int(k)) => kind = k,
                            _ => {}
                        }
                    }
                    match kind {
                        1 => drop(pieces.insert(text, (index, score))),
                        2 => unk = Some(index),
                        _ => {} // служебные <s>, </s>
                    }
                    index += 1;
                }
                (2, Value::Bytes(trainer)) => {
                    let kind = Fields(trainer).find_map(|f| match f {
                        (3, Value::Int(k)) => Some(k),
                        _ => None,
                    });
                    if kind != Some(2) {
                        bail!("Токенизатор не BPE: такая модель пока не поддерживается");
                    }
                }
                _ => {}
            }
        }
        let unk = unk.context("В tokenizer.model нет знака <unk>")?;
        Ok(Self { pieces, unk })
    }

    pub fn encode(&self, text: &str) -> Vec<u32> {
        let clean: String = text
            .chars()
            .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}' | '\u{ad}'))
            .nfkc()
            .collect();
        let mut line = String::new();
        for word in clean.split_whitespace() {
            line.push(SPACE);
            line.push_str(word);
        }
        // Куски строки [начало, конец); каждый шаг склеивает пару с лучшей оценкой, при равенстве — левую.
        let mut parts: Vec<(usize, usize)> =
            line.char_indices().map(|(i, c)| (i, i + c.len_utf8())).collect();
        loop {
            let mut best: Option<(f32, usize)> = None;
            for i in 1..parts.len() {
                if let Some(&(_, score)) = self.pieces.get(&line[parts[i - 1].0..parts[i].1])
                    && best.is_none_or(|(top, _)| score > top)
                {
                    best = Some((score, i));
                }
            }
            let Some((_, i)) = best else { break };
            parts[i - 1].1 = parts[i].1;
            parts.remove(i);
        }
        let mut ids: Vec<u32> = Vec::with_capacity(parts.len());
        for (start, end) in parts {
            let id = self.pieces.get(&line[start..end]).map_or(self.unk, |p| p.0);
            // Подряд идущие незнакомые знаки — один <unk>.
            if id != self.unk || ids.last() != Some(&self.unk) {
                ids.push(id);
            }
        }
        ids
    }
}
