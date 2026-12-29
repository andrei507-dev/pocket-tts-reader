//! Файл MP3 с теми же настройками, что в прежней программе на Python: моно 24 кГц, VBR 3,5.
use crate::audio::RATE;
use anyhow::{Context, Result, anyhow};
use mp3lame_encoder::{Builder, Encoder, FlushNoGap, MonoPcm, VbrMode, ffi, max_required_buffer_size};
use std::{
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const VBR_QUALITY: f32 = 3.5;

/// Пишется во временный файл `*.part`; готовое имя появляется только у целой главы.
pub struct Mp3 {
    encoder: Encoder,
    file: BufWriter<File>,
    draft: PathBuf,
    path: PathBuf,
    buffer: Vec<u8>,
    done: bool,
}

impl Mp3 {
    pub fn create(path: &Path) -> Result<Self> {
        let fail = |e| anyhow!("MP3: {e}");
        let mut builder = Builder::new().context("Не запускается кодировщик MP3")?;
        builder.set_num_channels(1).map_err(fail)?;
        builder.set_sample_rate(RATE).map_err(fail)?;
        builder.set_output_sample_rate(std::num::NonZeroU32::new(RATE)).map_err(fail)?;
        builder.set_vbr_mode(VbrMode::Mtrh).map_err(fail)?;
        builder.set_to_write_vbr_tag(true).map_err(fail)?;
        // SAFETY: указатель принадлежит builder и действителен; дробное качество обёртка не поддерживает.
        if unsafe { ffi::lame_set_VBR_quality(builder.as_ptr(), VBR_QUALITY) } != 0 {
            return Err(anyhow!("MP3: не задаётся качество"));
        }
        let encoder = builder.build().map_err(fail)?;
        let mut draft = path.as_os_str().to_owned();
        draft.push(".part");
        let draft = PathBuf::from(draft);
        let file = File::create(&draft).with_context(|| format!("Не создаётся файл {}", draft.display()))?;
        Ok(Self { encoder, file: BufWriter::new(file), draft, path: path.into(), buffer: Vec::new(), done: false })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        let pcm: Vec<i16> = samples.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16).collect();
        self.buffer.clear();
        self.buffer.reserve(max_required_buffer_size(pcm.len()));
        self.encoder.encode_to_vec(MonoPcm(&pcm), &mut self.buffer).map_err(|e| anyhow!("MP3: {e}"))?;
        self.save()
    }

    fn save(&mut self) -> Result<()> {
        self.file.write_all(&self.buffer).with_context(|| format!("Не записывается {}", self.draft.display()))
    }

    pub fn finish(mut self) -> Result<()> {
        self.buffer.clear();
        self.buffer.reserve(max_required_buffer_size(0).max(7200));
        self.encoder.flush_to_vec::<FlushNoGap>(&mut self.buffer).map_err(|e| anyhow!("MP3: {e}"))?;
        self.save()?;
        // Первый кадр файла оставлен под длительность: без неё плееры ошибаются в перемотке.
        self.buffer.clear();
        self.buffer.reserve(self.encoder.lame_tag_size());
        if self.encoder.lame_tag_encode_to_vec(&mut self.buffer).is_some() {
            self.file.seek(SeekFrom::Start(0))?;
            self.save()?;
        }
        self.file.flush().with_context(|| format!("Не записывается {}", self.draft.display()))?;
        self.file.get_ref().sync_all()?;
        std::fs::rename(&self.draft, &self.path).with_context(|| format!("Не сохраняется {}", self.path.display()))?;
        self.done = true;
        Ok(())
    }
}

impl Drop for Mp3 {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.draft);
        }
    }
}
