//! Нейросети ударений Silero Stress (MIT), посчитанные без PyTorch и ONNX.
//!
//! Акцентор: среднее по n-граммам слова и два небольших классификатора («ударение», «ё»).
//! Омографы: BERT из трёх слоёв и классификатор «какой из двух вариантов слова».
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use matrixmultiply::sgemm;

struct Tensor {
    shape: Vec<usize>,
    data: Vec<f32>,
}

struct Linear {
    weight: Tensor,
    bias: Vec<f32>,
}

impl Linear {
    /// `x` — строки по числу входов; результат — строки по числу выходов.
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let (outs, ins) = (self.weight.shape[0], self.weight.shape[1]);
        let rows = x.len() / ins;
        let mut y: Vec<f32> = self.bias.iter().copied().cycle().take(rows * outs).collect();
        multiply(rows, ins, outs, x, (ins, 1), &self.weight.data, (1, ins), 1.0, &mut y);
        y
    }
}

/// y = x·w·scale + y, где шаги строк и столбцов у x и w заданы явно, а y лежит плотно.
#[allow(clippy::too_many_arguments)]
fn multiply(m: usize, k: usize, n: usize, a: &[f32], sa: (usize, usize), b: &[f32], sb: (usize, usize), scale: f32, y: &mut [f32]) {
    if m == 0 || k == 0 || n == 0 {
        return;
    }
    assert!((m - 1) * sa.0 + (k - 1) * sa.1 < a.len());
    assert!((k - 1) * sb.0 + (n - 1) * sb.1 < b.len());
    assert!(m * n <= y.len());
    // SAFETY: границы всех трёх матриц проверены выше.
    unsafe {
        sgemm(m, k, n, scale, a.as_ptr(), sa.0 as isize, sa.1 as isize, b.as_ptr(), sb.0 as isize, sb.1 as isize,
              1.0, y.as_mut_ptr(), n as isize, 1);
    }
}

struct LayerNorm {
    weight: Vec<f32>,
    bias: Vec<f32>,
}

impl LayerNorm {
    fn run(&self, x: &mut [f32]) {
        let n = self.weight.len();
        for row in x.chunks_exact_mut(n) {
            let mean = row.iter().sum::<f32>() / n as f32;
            let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n as f32;
            let k = 1.0 / (var + 1e-12).sqrt();
            for ((v, w), b) in row.iter_mut().zip(&self.weight).zip(&self.bias) {
                *v = (*v - mean) * k * w + b;
            }
        }
    }
}

fn relu(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v = v.max(0.0));
}

fn softmax(row: &mut [f32]) {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    row.iter_mut().for_each(|v| *v = (*v - top).exp());
    let sum: f32 = row.iter().sum();
    row.iter_mut().for_each(|v| *v /= sum);
}

fn add(x: &mut [f32], y: &[f32]) {
    x.iter_mut().zip(y).for_each(|(a, b)| *a += b);
}

struct Layer {
    query: Linear,
    key: Linear,
    value: Linear,
    dense: Linear,
    norm: LayerNorm,
    up: Linear,
    down: Linear,
    norm_out: LayerNorm,
}

const HEADS: usize = 12;

impl Layer {
    fn run(&self, x: &mut Vec<f32>, width: usize) {
        let len = x.len() / width;
        let size = width / HEADS;
        let (q, k, v) = (self.query.run(x), self.key.run(x), self.value.run(x));
        let mut mixed = vec![0.0; len * width];
        let mut part = vec![0.0; len * size];
        for h in 0..HEADS {
            let at = h * size;
            let mut scores = vec![0.0; len * len];
            multiply(len, size, len, &q[at..], (width, 1), &k[at..], (1, width), 1.0 / (size as f32).sqrt(), &mut scores);
            scores.chunks_exact_mut(len).for_each(softmax);
            part.fill(0.0);
            multiply(len, len, size, &scores, (len, 1), &v[at..], (width, 1), 1.0, &mut part);
            for (to, from) in mixed.chunks_exact_mut(width).zip(part.chunks_exact(size)) {
                to[at..at + size].copy_from_slice(from);
            }
        }
        add(x, &self.dense.run(&mixed));
        self.norm.run(x);
        let mut wide = self.up.run(x);
        for v in &mut wide {
            *v = (0.5 * *v as f64 * (1.0 + libm::erf(*v as f64 * std::f64::consts::FRAC_1_SQRT_2))) as f32;
        }
        add(x, &self.down.run(&wide));
        self.norm_out.run(x);
    }
}

pub struct Silero {
    ngrams: HashMap<String, usize>,
    unknown: usize,
    grams: Tensor,
    stress: [Linear; 4],
    yo: [Linear; 4],
    words: Vec<i8>,
    scale: f32,
    zero: f32,
    positions: Tensor,
    kind: Vec<f32>,
    norm: LayerNorm,
    layers: Vec<Layer>,
    pick: [Linear; 2],
}

/// Омограф в предложении: номера токенов и места меток `[HOMO]` и `[/HOMO]`.
pub struct Marked {
    pub ids: Vec<usize>,
    pub start: usize,
    pub end: usize,
}

struct File {
    header: HashMap<String, serde_json::Value>,
    body: Vec<u8>,
}

impl File {
    fn open(path: &Path) -> Result<Self> {
        let mut body = std::fs::read(path).with_context(|| format!("не читается {}", path.display()))?;
        ensure!(body.len() > 8, "файл модели ударений повреждён");
        let size = u64::from_le_bytes(body[..8].try_into()?) as usize;
        ensure!(size < body.len() - 8, "файл модели ударений повреждён");
        let header = serde_json::from_slice(&body[8..8 + size])?;
        body.drain(..8 + size);
        Ok(Self { header, body })
    }

    fn raw(&self, name: &str) -> Result<(Vec<usize>, &[u8])> {
        let entry = self.header.get(name).with_context(|| format!("в модели ударений нет {name}"))?;
        let list = |key: &str| -> Result<Vec<usize>> {
            Ok(serde_json::from_value(entry[key].clone())?)
        };
        let at = list("data_offsets")?;
        let bytes = self.body.get(at[0]..at[1]).context("файл модели ударений повреждён")?;
        Ok((list("shape")?, bytes))
    }

    fn tensor(&self, name: &str) -> Result<Tensor> {
        let (shape, bytes) = self.raw(name)?;
        let data: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        ensure!(data.len() == shape.iter().product::<usize>(), "не тот размер {name}");
        Ok(Tensor { shape, data })
    }

    fn linear(&self, name: &str) -> Result<Linear> {
        Ok(Linear { weight: self.tensor(&format!("{name}.weight"))?, bias: self.tensor(&format!("{name}.bias"))?.data })
    }

    fn norm(&self, name: &str) -> Result<LayerNorm> {
        Ok(LayerNorm { weight: self.tensor(&format!("{name}.weight"))?.data, bias: self.tensor(&format!("{name}.bias"))?.data })
    }

    fn classifier(&self, name: &str) -> Result<[Linear; 4]> {
        let part = |i: usize| self.linear(&format!("{name}.{i}"));
        Ok([part(0)?, part(2)?, part(4)?, part(6)?])
    }
}

impl Silero {
    /// `dir` — папка с `silero_stress.safetensors` и `ngrams.txt`.
    pub fn open(dir: &Path) -> Result<Self> {
        let f = File::open(&dir.join("silero_stress.safetensors"))?;
        let list = std::fs::read_to_string(dir.join("ngrams.txt")).context("не читается ngrams.txt")?;
        let ngrams: HashMap<String, usize> = list.split('\n').enumerate().map(|(i, g)| (g.to_owned(), i)).collect();
        let layer = |i: usize| -> Result<Layer> {
            let p = format!("homo.bert.encoder.layer.{i}");
            Ok(Layer {
                query: f.linear(&format!("{p}.attention.self.query"))?,
                key: f.linear(&format!("{p}.attention.self.key"))?,
                value: f.linear(&format!("{p}.attention.self.value"))?,
                dense: f.linear(&format!("{p}.attention.output.dense"))?,
                norm: f.norm(&format!("{p}.attention.output.LayerNorm"))?,
                up: f.linear(&format!("{p}.intermediate.dense"))?,
                down: f.linear(&format!("{p}.output.dense"))?,
                norm_out: f.norm(&format!("{p}.output.LayerNorm"))?,
            })
        };
        Ok(Self {
            unknown: *ngrams.get("UNK").context("в ngrams.txt нет UNK")?,
            ngrams,
            grams: f.tensor("acc.embedding.weight")?,
            stress: f.classifier("acc.stress_clf")?,
            yo: f.classifier("acc.yo_clf")?,
            words: f.raw("homo.bert.embeddings.word_embeddings.weight")?.1.iter().map(|b| *b as i8).collect(),
            scale: f.tensor("homo.scale")?.data[0],
            zero: f.tensor("homo.zero")?.data[0],
            positions: f.tensor("homo.bert.embeddings.position_embeddings.weight")?,
            kind: f.tensor("homo.bert.embeddings.token_type_embeddings.weight")?.data,
            norm: f.norm("homo.bert.embeddings.LayerNorm")?,
            layers: (0..3).map(layer).collect::<Result<_>>()?,
            pick: [f.linear("homo.homo_clf.0")?, f.linear("homo.homo_clf.3")?],
        })
    }

    /// Вероятности: какая по счёту гласная ударная и какая «е» на самом деле «ё» (0 — никакая).
    pub fn accent(&self, word: &str) -> (Vec<f32>, Vec<f32>) {
        let framed = format!("<{word}>");
        let mut at: Vec<usize> = framed.char_indices().map(|(i, _)| i).collect();
        at.push(framed.len());
        let size = self.grams.shape[1];
        let mut found = Vec::new();
        for n in 1..at.len() {
            found.extend((0..at.len() - n).filter_map(|i| self.ngrams.get(&framed[at[i]..at[i + n]]).copied()));
        }
        if found.is_empty() {
            found.push(self.unknown);
        }
        let mut mean = vec![0.0f32; size];
        for i in &found {
            add(&mut mean, &self.grams.data[i * size..(i + 1) * size]);
        }
        mean.iter_mut().for_each(|v| *v /= found.len() as f32);
        let run = |net: &[Linear; 4]| {
            let mut x = net[0].run(&mean);
            for l in &net[1..] {
                relu(&mut x);
                x = l.run(&x);
            }
            softmax(&mut x);
            x
        };
        (run(&self.stress), run(&self.yo))
    }

    /// Вероятность второго варианта омографа (варианты — по алфавиту).
    ///
    /// Короткие строки дополняются `pad` до длины самой длинной и внимание их видит:
    /// так считает исходная модель, и от этого немного зависит ответ.
    pub fn homographs(&self, batch: &[Marked], pad: usize) -> Vec<f32> {
        let len = batch.iter().map(|m| m.ids.len()).max().unwrap_or(0);
        let width = self.kind.len() / 2;
        batch.iter().map(|m| {
            let mut x = Vec::with_capacity(len * width);
            for i in 0..len {
                let id = m.ids.get(i).copied().unwrap_or(pad);
                let word = &self.words[id * width..(id + 1) * width];
                let place = &self.positions.data[i * width..(i + 1) * width];
                x.extend(word.iter().zip(&self.kind).zip(place).map(|((w, k), p)| self.scale * (*w as f32 - self.zero) + k + p));
            }
            self.norm.run(&mut x);
            for layer in &self.layers {
                layer.run(&mut x, width);
            }
            let mut both = x[m.start * width..(m.start + 1) * width].to_vec();
            let mut mean = vec![0.0; width];
            for row in x[(m.start + 1) * width..m.end * width].chunks_exact(width) {
                add(&mut mean, row);
            }
            both.extend(mean.iter().map(|v| v / (m.end - m.start - 1) as f32));
            let mut y = self.pick[0].run(&both);
            relu(&mut y);
            1.0 / (1.0 + (-self.pick[1].run(&y)[0]).exp())
        }).collect()
    }
}
