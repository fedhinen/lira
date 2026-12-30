//! WAV mono de 16 bits a 16 kHz con las muestras que entrega Android. El estado es compartido:
//! escribir audio nunca espera a la base de datos.
use lira_core::paths::MIC_WAV;
use lira_engine::Capture;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub const RATE: u32 = lira_pipeline::SAMPLE_RATE;

#[derive(Default)]
struct Inner {
    wav: Option<hound::WavWriter<BufWriter<File>>>,
    samples: u64,
    unflushed: usize,
    paused: bool,
    live: Option<SyncSender<Vec<f32>>>,
}

#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Inner>>);

impl Recorder {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(&self, dir: &Path) -> anyhow::Result<Box<dyn Capture>> {
        std::fs::create_dir_all(dir)?;
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(dir.join(MIC_WAV), spec)?;
        wav.flush()?;
        *self.lock() = Inner { wav: Some(wav), ..Default::default() };
        Ok(Box::new(self.clone()))
    }

    pub fn set_live(&self, tx: SyncSender<Vec<f32>>) {
        self.lock().live = Some(tx);
    }

    /// Escribe PCM de 16 bits little-endian y devuelve el pico (0..=1). En pausa o sin
    /// grabación se ignora.
    pub fn push(&self, pcm: &[u8]) -> Result<f32, hound::Error> {
        let mut inner = self.lock();
        let Inner { wav: Some(wav), samples, unflushed, paused: false, live } = &mut *inner else {
            return Ok(0.0);
        };
        let pcm: Vec<i16> = (pcm.as_chunks::<2>().0.iter()).map(|b| i16::from_le_bytes(*b)).collect();
        for &s in &pcm {
            wav.write_sample(s)?;
            *samples += 1;
        }
        // `flush` también actualiza la cabecera: un cierre forzado pierde como mucho un segundo.
        *unflushed += pcm.len();
        if *unflushed >= RATE as usize {
            wav.flush()?;
            *unflushed = 0;
        }
        if let Some(tx) = live {
            // Si el texto en vivo va atrasado se pierde ese trozo, no audio.
            let _ = tx.try_send(pcm.iter().map(|&s| f32::from(s) / 32_768.0).collect());
        }
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        Ok(f32::from(peak) / 32_768.0)
    }

    pub fn secs(&self) -> f64 {
        self.lock().samples as f64 / f64::from(RATE)
    }
}

impl Capture for Recorder {
    fn pause(&mut self) {
        self.lock().paused = true;
    }
    fn resume(&mut self) {
        self.lock().paused = false;
    }
    fn elapsed(&self) -> Duration {
        Duration::from_secs_f64(self.secs())
    }
    fn stop(self: Box<Self>) -> anyhow::Result<f64> {
        let secs = self.secs();
        let mut inner = self.lock();
        inner.live = None;
        if let Some(wav) = inner.wav.take() {
            wav.finalize()?;
        }
        Ok(secs)
    }
}
