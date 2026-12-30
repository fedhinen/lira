//! WAV mono f32 (48 kHz del plan 01) → 16 kHz, leído y remuestreado por bloques.
use crate::{Error, Result, SAMPLE_RATE};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use std::path::Path;

const CHUNK: usize = 1024;

/// Remuestreador por bloques a 16 kHz, sin desfase: la muestra i ↔ t = i / 16000.
pub struct Downsampler {
    rs: Fft<f32>,
    pending: Vec<f32>,
    outbuf: Vec<f32>,
    /// El resampler retrasa la salida estas muestras: se descartan al principio.
    skip: usize,
}

impl Downsampler {
    pub fn new(rate_in: usize) -> Result<Self> {
        let rs = Fft::<f32>::new(rate_in, SAMPLE_RATE as usize, CHUNK, 1, FixedSync::Input)
            .map_err(err)?;
        Ok(Self {
            pending: Vec::new(),
            outbuf: vec![0f32; rs.output_frames_max()],
            skip: rs.output_delay(),
            rs,
        })
    }

    /// Añade a `out` lo que salga; lo que no completa un bloque espera a la siguiente llamada.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) -> Result<()> {
        self.pending.extend_from_slice(samples);
        let full = self.pending.len() / CHUNK * CHUNK;
        for chunk in self.pending[..full].chunks_exact(CHUNK) {
            let input = InterleavedSlice::new(chunk, 1, CHUNK).map_err(err)?;
            let frames = self.outbuf.len();
            let mut output =
                InterleavedSlice::new_mut(&mut self.outbuf[..], 1, frames).map_err(err)?;
            let (_, produced) = self
                .rs
                .process_into_buffer(&input, &mut output, None)
                .map_err(err)?;
            let drop_n = self.skip.min(produced);
            self.skip -= drop_n;
            out.extend_from_slice(&self.outbuf[drop_n..produced]);
        }
        self.pending.drain(..full);
        Ok(())
    }
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("rubato: {e}"))
}

/// Devuelve la pista entera a 16 kHz. `progress` recibe la fracción leída (0..=1).
pub fn resample_to_16k(wav_path: &Path, mut progress: impl FnMut(f32)) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(wav_path)?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.sample_format != hound::SampleFormat::Float {
        return Err(Error::Audio(format!(
            "{}: se esperaba mono f32, es {spec:?}",
            wav_path.display()
        )));
    }
    let total_in = reader.duration() as usize;
    let rate_in = spec.sample_rate as usize;
    let total_out = (total_in * SAMPLE_RATE as usize).div_ceil(rate_in);

    let mut rs = Downsampler::new(rate_in)?;
    // Con hueco para el último bloque: sin él, el vector se duplicaría al final.
    let mut out = Vec::with_capacity(total_out + rs.outbuf.len());
    let mut inbuf = Vec::with_capacity(CHUNK);
    let mut samples = reader.samples::<f32>();
    let mut read = 0usize;
    while out.len() < total_out {
        inbuf.clear();
        for s in samples.by_ref().take(CHUNK) {
            inbuf.push(s?);
        }
        read += inbuf.len();
        // Silencio al final para recuperar lo que retrasa el resampler.
        inbuf.resize(CHUNK, 0.0);
        rs.push(&inbuf, &mut out)?;
        if total_in > 0 {
            progress(read as f32 / total_in as f32);
        }
    }
    out.truncate(total_out);
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    pub fn write_wav(name: &str, rate: u32, samples: impl IntoIterator<Item = f32>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lira-pipeline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        path
    }

    #[test]
    fn tone_10s_gives_160k_samples_aligned() {
        let n = 48_000 * 10;
        let tone =
            (0..n).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin() * 0.5);
        let path = write_wav("tone.wav", 48_000, tone);
        let mut last = 0.0;
        let out = resample_to_16k(&path, |f| last = f).unwrap();
        assert!(out.len().abs_diff(160_000) <= 1, "{}", out.len());
        assert_eq!(last, 1.0);
        // Sin desfase: la muestra i coincide con el tono en t = i / 16000.
        for i in [1_000usize, 80_000, 150_000] {
            let want = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin() * 0.5;
            assert!((out[i] - want).abs() < 0.02, "i={i}: {} vs {want}", out[i]);
        }
    }

    #[test]
    fn rejects_stereo() {
        let dir = std::env::temp_dir().join(format!("lira-pipeline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stereo.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        hound::WavWriter::create(&path, spec)
            .unwrap()
            .finalize()
            .unwrap();
        assert!(resample_to_16k(&path, |_| {}).is_err());
    }
}
