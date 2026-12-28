//! Pocket TTS: языковая модель выдаёт кадры по 80 мс, декодер превращает их в звук.
//! Декодер работает в своём потоке, поэтому звук готов по мере генерации.
use crate::{audio, text, tokenizer::Tokenizer};
use anyhow::{Context, Result, anyhow, bail};
use half::f16;
use ort::{
    environment::Environment,
    session::{Session, SessionInputValue},
    value::{DynValue, Tensor, TensorElementType, ValueType},
};
use rand::{SeedableRng, rngs::StdRng};
use rand_distr::{Distribution, StandardNormal};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const LATENT: usize = 32;
const WIDTH: usize = 1024;
const FRAMES_PER_SECOND: f32 = 12.5;
/// Длина памяти языковой модели, зашитая в ONNX: голос + текст + речь.
const MEMORY: usize = 1000;
/// Раньше этого кадра знак конца не учитывается: короткая фраза обрывалась бы до начала речи.
const MIN_FRAMES: usize = 6;
const EOS_THRESHOLD: f32 = -1.0;
const MAX_TOKENS: usize = 160;
const RETRIES: u64 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Precision {
    /// Всё в int8: быстрее всего.
    Int8,
    /// Языковая модель int8, декодер звука полной точности.
    Mixed,
    Full,
}

type Inputs<'a> = Vec<(Cow<'a, str>, SessionInputValue<'a>)>;
/// Состояние сети: выходы одного шага становятся входами следующего.
type State = Vec<DynValue>;

pub struct Engine {
    main: Mutex<Session>,
    flow: Mutex<Session>,
    decoder: Mutex<Session>,
    embeddings: Mutex<Session>,
    encoder_path: PathBuf,
    env: &'static Environment,
    tokenizer: Tokenizer,
}

/// Память модели после прослушивания образца голоса.
pub struct Voice {
    layers: Vec<Layer>,
    frames: usize,
}

enum Layer {
    Cache(Vec<i64>, Vec<f16>),
    Offset(Vec<i64>),
}

pub struct Speech {
    pub samples: Vec<f32>,
    /// Модель не поставила знак конца: хвост фразы может быть испорчен.
    pub truncated: bool,
}

fn ort_error<R>(error: ort::Error<R>) -> anyhow::Error {
    anyhow!("ONNX Runtime: {error}")
}

/// ONNX Runtime допускает одну среду на процесс.
fn environment(runtime: &Path) -> Result<&'static Environment> {
    static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
    if let Some(env) = ENVIRONMENT.get() {
        return Ok(env);
    }
    let env = ort::init_from(runtime)
        .map_err(|e| anyhow!("Не загружается {}: {e}", runtime.display()))?
        .build()
        .map_err(ort_error)?;
    Ok(ENVIRONMENT.get_or_init(|| env))
}

fn session(env: &Environment, path: &Path, threads: usize) -> Result<Session> {
    Session::builder(env)
        .map_err(ort_error)?
        .with_intra_threads(threads)
        .map_err(ort_error)?
        .with_intra_op_spinning(false)
        .map_err(ort_error)?
        .commit_from_file(path)
        .map_err(ort_error)
        .with_context(|| format!("Не загружается {}", path.display()))
}

fn tensor<T: ort::value::PrimitiveTensorElementType + Copy + std::fmt::Debug + 'static>(
    session: &Session,
    shape: &[usize],
    data: &[T],
) -> Result<DynValue> {
    // Через распределитель: так допустимы и пустые тензоры.
    let mut tensor = Tensor::<T>::new(session.allocator(), shape.to_vec()).map_err(ort_error)?;
    if !data.is_empty() {
        tensor.extract_tensor_mut().1.copy_from_slice(data);
    }
    Ok(tensor.into_dyn())
}

/// Начальное состояние по описанию входов: нули, а для флагов «первый шаг» — true.
fn blank_state(session: &Session) -> Result<State> {
    let mut state = Vec::new();
    for input in session.inputs().iter().filter(|i| i.name().starts_with("state_")) {
        let ValueType::Tensor { ty, shape, .. } = input.dtype() else { bail!("Неожиданный вход {}", input.name()) };
        let shape: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        let size = shape.iter().product();
        state.push(match ty {
            TensorElementType::Float32 => tensor(session, &shape, &vec![0f32; size])?,
            TensorElementType::Float16 => tensor(session, &shape, &vec![f16::ZERO; size])?,
            TensorElementType::Int64 => tensor(session, &shape, &vec![0i64; size])?,
            TensorElementType::Bool => tensor(session, &shape, &vec![true; size])?,
            other => bail!("Неожиданный тип {other} у входа {}", input.name()),
        });
    }
    Ok(state)
}

fn with_state<'a>(mut inputs: Inputs<'a>, state: &'a State) -> Inputs<'a> {
    inputs.extend(state.iter().enumerate().map(|(i, v)| (Cow::Owned(format!("state_{i}")), v.into())));
    inputs
}

fn take_state(outputs: &mut ort::session::SessionOutputs, count: usize) -> Result<State> {
    (0..count)
        .map(|i| outputs.remove(format!("out_state_{i}")).with_context(|| format!("Нет выхода out_state_{i}")))
        .collect()
}

impl Engine {
    /// `model` — папка модели с tokenizer.model и подпапкой onnx.
    pub fn load(runtime: &Path, model: &Path, precision: Precision, threads: usize) -> Result<Self> {
        let env = environment(runtime)?;
        let onnx = model.join("onnx");
        let open = |name: &str, full, threads| {
            let suffix = if full { "" } else { "_int8" };
            session(env, &onnx.join(format!("{name}{suffix}.onnx")), threads)
        };
        let full = precision == Precision::Full;
        Ok(Self {
            main: open("flow_lm_main", full, threads)?.into(),
            flow: open("flow_lm_flow", full, 1)?.into(),
            decoder: open("mimi_decoder", precision != Precision::Int8, threads.div_ceil(2))?.into(),
            embeddings: session(env, &onnx.join("text_conditioner.onnx"), 1)?.into(),
            encoder_path: onnx.join("mimi_encoder.onnx"),
            tokenizer: Tokenizer::load(&model.join("tokenizer.model"))?,
            env,
        })
    }

    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tokenizer
    }

    pub fn voice(&self, path: &Path) -> Result<Voice> {
        self.prime(&self.encode_voice(path)?)
    }

    /// Образец голоса → кадры для языковой модели. Не зависит от качества.
    pub fn encode_voice(&self, path: &Path) -> Result<Vec<f32>> {
        let samples = audio::load_voice(path)?;
        let mut encoder = session(self.env, &self.encoder_path, 4)?;
        let input = tensor(&encoder, &[1, 1, samples.len()], &samples)?;
        let outputs = encoder.run(ort::inputs!["audio" => input]).map_err(ort_error)?;
        let (_, encoded) = outputs["conditioning"].try_extract_tensor::<f32>().map_err(ort_error)?;
        Ok(encoded.to_vec())
    }

    /// Даёт языковой модели послушать голос. Начальный кадр уже поставил кодировщик.
    pub fn prime(&self, encoded: &[f32]) -> Result<Voice> {
        let frames = encoded.len() / WIDTH;
        if frames > MEMORY / 2 {
            bail!("Образец голоса длиннее 40 секунд, возьмите короче");
        }
        let mut main = self.main.lock().unwrap();
        let mut state = blank_state(&main)?;
        self.step(&mut main, &mut state, &[], encoded)?;
        let layers = state
            .iter()
            .map(|value| {
                Ok(if let Ok((shape, data)) = value.try_extract_tensor::<f16>() {
                    Layer::Cache(shape.to_vec(), data.to_vec())
                } else {
                    Layer::Offset(value.try_extract_tensor::<i64>().map_err(ort_error)?.1.to_vec())
                })
            })
            .collect::<Result<_>>()?;
        Ok(Voice { layers, frames })
    }

    /// Шаг языковой модели. Возвращает её вывод для последней позиции и оценку конца фразы.
    fn step(&self, main: &mut Session, state: &mut State, latent: &[f32], embeddings: &[f32]) -> Result<(Vec<f32>, f32)> {
        let inputs: Inputs = vec![
            ("sequence".into(), tensor(main, &[1, latent.len() / LATENT, LATENT], latent)?.into()),
            ("text_embeddings".into(), tensor(main, &[1, embeddings.len() / WIDTH, WIDTH], embeddings)?.into()),
        ];
        let mut outputs = main.run(with_state(inputs, state)).map_err(ort_error)?;
        let condition = outputs["conditioning"].try_extract_tensor::<f32>().map_err(ort_error)?.1.to_vec();
        let eos = outputs["eos_logit"].try_extract_tensor::<f32>().map_err(ort_error)?.1[0];
        let next = take_state(&mut outputs, state.len())?;
        drop(outputs);
        *state = next;
        Ok((condition, eos))
    }

    fn embed(&self, ids: &[u32]) -> Result<Vec<f32>> {
        let mut session = self.embeddings.lock().unwrap();
        let ids: Vec<i64> = ids.iter().map(|&i| i64::from(i)).collect();
        let input = tensor(&session, &[1, ids.len()], &ids)?;
        let outputs = session.run(ort::inputs!["token_ids" => input]).map_err(ort_error)?;
        Ok(outputs["embeddings"].try_extract_tensor::<f32>().map_err(ort_error)?.1.to_vec())
    }

    /// Озвучивает фразу. Если модель не закончила сама, пробует ещё с другим зерном.
    /// None — чтение остановлено.
    pub fn speak(&self, voice: &Voice, phrase: &str, temperature: f32, seed: u64, stop: &AtomicBool) -> Result<Option<Speech>> {
        let ids = self.tokenizer.encode(&text::prompt(phrase));
        if ids.is_empty() {
            bail!("Пустая фраза");
        }
        if ids.len() > MAX_TOKENS {
            bail!("Фраза длиннее {MAX_TOKENS} токенов, её нужно разделить: «{phrase}»");
        }
        let embeddings = self.embed(&ids)?;
        let mut first = None;
        for attempt in 0..=RETRIES {
            let seed = seed + attempt * 1_000_003;
            let Some(speech) = self.generate(voice, &embeddings, ids.len(), temperature, seed, stop)? else {
                return Ok(None);
            };
            if !speech.truncated {
                return Ok(Some(speech));
            }
            first.get_or_insert(speech);
        }
        Ok(first)
    }

    fn generate(&self, voice: &Voice, embeddings: &[f32], tokens: usize, temperature: f32, seed: u64, stop: &AtomicBool) -> Result<Option<Speech>> {
        let limit = ((tokens as f32 / 3.0 + 2.0) * FRAMES_PER_SECOND).ceil() as usize;
        let limit = limit.min(MEMORY - voice.frames - tokens);
        let (send, receive) = mpsc::channel::<Vec<f32>>();
        std::thread::scope(|scope| {
            let decoder = scope.spawn(move || self.decode(receive));
            let finished = self.latents(voice, embeddings, limit, temperature, seed, stop, send);
            let samples = decoder.join().map_err(|_| anyhow!("Сбой потока декодера"))?;
            let (finished, samples) = (finished?, samples?);
            if stop.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if samples.is_empty() || samples.iter().any(|v| !v.is_finite()) {
                bail!("Модель выдала пустой или повреждённый звук");
            }
            Ok(Some(Speech { samples, truncated: !finished }))
        })
    }

    /// Генерирует кадры и отдаёт их декодеру. true — модель сама поставила конец.
    #[allow(clippy::too_many_arguments)]
    fn latents(&self, voice: &Voice, embeddings: &[f32], limit: usize, temperature: f32, seed: u64, stop: &AtomicBool, send: mpsc::Sender<Vec<f32>>) -> Result<bool> {
        let mut main = self.main.lock().unwrap();
        let mut flow = self.flow.lock().unwrap();
        let mut state = voice
            .layers
            .iter()
            .map(|layer| match layer {
                Layer::Cache(shape, data) => {
                    tensor(&main, &shape.iter().map(|&d| d as usize).collect::<Vec<_>>(), data)
                }
                Layer::Offset(data) => tensor(&main, &[data.len()], data),
            })
            .collect::<Result<State>>()?;
        self.step(&mut main, &mut state, &[], embeddings)?;
        let mut rng = StdRng::seed_from_u64(seed);
        let deviation = temperature.sqrt();
        let mut latent = vec![f32::NAN; LATENT]; // NaN — знак начала речи
        for frame in 0..limit {
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let (condition, eos) = self.step(&mut main, &mut state, &latent, &[])?;
            if eos > EOS_THRESHOLD && frame >= MIN_FRAMES {
                return Ok(true);
            }
            for v in &mut latent {
                let normal: f32 = StandardNormal.sample(&mut rng);
                *v = normal * deviation;
            }
            let inputs = ort::inputs![
                "c" => tensor(&flow, &[condition.len()], &condition)?,
                "s" => tensor(&flow, &[1, 1], &[0f32])?,
                "t" => tensor(&flow, &[1, 1], &[1f32])?,
                "x" => tensor(&flow, &[1, LATENT], &latent)?,
            ];
            let outputs = flow.run(inputs).map_err(ort_error)?;
            let (_, direction) = outputs["flow_dir"].try_extract_tensor::<f32>().map_err(ort_error)?;
            latent.iter_mut().zip(direction).for_each(|(v, d)| *v += d);
            if send.send(latent.clone()).is_err() {
                break; // декодер остановился: его ошибку вернёт generate
            }
        }
        Ok(false)
    }

    fn decode(&self, receive: mpsc::Receiver<Vec<f32>>) -> Result<Vec<f32>> {
        let mut decoder = self.decoder.lock().unwrap();
        let mut state = blank_state(&decoder)?;
        let mut samples = Vec::new();
        // Строго по одному кадру: память ONNX-декодера — 250 шагов по 16 на кадр,
        // и пачка кадров затирает её, портя звук.
        while let Ok(latent) = receive.recv() {
            let input: Inputs = vec![("latent".into(), tensor(&decoder, &[1, 1, LATENT], &latent)?.into())];
            let mut outputs = decoder.run(with_state(input, &state)).map_err(ort_error)?;
            samples.extend_from_slice(outputs["audio_frame"].try_extract_tensor::<f32>().map_err(ort_error)?.1);
            let next = take_state(&mut outputs, state.len())?;
            drop(outputs);
            state = next;
        }
        // Первые 5 мс плавно: иначе в начале каждой фразы слышен щелчок.
        let fade = audio::RATE as usize / 200;
        for (i, v) in samples.iter_mut().take(fade).enumerate() {
            *v *= i as f32 / (fade - 1) as f32;
        }
        Ok(samples)
    }
}
