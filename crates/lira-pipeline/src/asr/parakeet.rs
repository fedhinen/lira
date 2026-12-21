//! Parakeet TDT 0.6B v3 (int8) en CPU: CoreML es inestable con este modelo.
use super::{AsrEngine, AsrOutput};
use crate::{Result, SAMPLE_RATE};
use parakeet_rs::ort::environment::Environment;
use parakeet_rs::{ExecutionConfig, ParakeetTDT, TimestampMode, Transcriber};
use std::path::Path;

pub struct Parakeet(ParakeetTDT);

impl Parakeet {
    /// `dir` con `encoder-model.int8.onnx`, `decoder_joint-model.int8.onnx` y `vocab.txt`.
    pub fn new(dir: &Path, env: &Environment) -> Result<Self> {
        let config = ExecutionConfig::new().with_environment(env.clone());
        Ok(Self(ParakeetTDT::from_pretrained(dir, Some(config))?))
    }
}

impl AsrEngine for Parakeet {
    fn transcribe(&mut self, samples: &[f32]) -> Result<AsrOutput> {
        let r = self.0.transcribe_samples(
            samples.to_vec(),
            SAMPLE_RATE,
            1,
            Some(TimestampMode::Sentences),
        )?;
        Ok(AsrOutput {
            text: r.text.trim().to_string(),
            sentences: r
                .tokens
                .into_iter()
                .map(|t| (t.start as f64, t.end as f64, t.text.trim().to_string()))
                .filter(|s| !s.2.is_empty())
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelId, ensure_model};

    /// Modelo real (~660 MB la primera vez) sobre voz de `say`.
    /// `cargo test -p lira-pipeline --release -- --ignored`
    #[test]
    #[ignore]
    fn real_model_transcribes_spanish() {
        let path = std::env::temp_dir().join(format!("lira-asr-say-{}.wav", std::process::id()));
        let ok = std::process::Command::new("say")
            .args(["-v", "Mónica", "--data-format=LEF32@16000", "-o"])
            .arg(&path)
            .arg("Buenos días a todos. Hoy revisamos el presupuesto del proyecto.")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let samples: Vec<f32> = hound::WavReader::open(&path)
            .unwrap()
            .samples::<f32>()
            .map(|s| s.unwrap())
            .collect();
        let dir = ensure_model(ModelId::ParakeetTdtV3, |_, _, _| {}).unwrap();
        let env = parakeet_rs::ort::init().build().unwrap();
        let mut asr = Parakeet::new(&dir, &env).unwrap();
        let out = asr.transcribe(&samples).unwrap();
        drop(asr);
        eprintln!("{out:#?}");
        assert!(
            out.text.to_lowercase().contains("presupuesto"),
            "{}",
            out.text
        );
        assert!(out.sentences.len() >= 2);
        let dur = samples.len() as f64 / SAMPLE_RATE as f64;
        assert!(out.sentences.iter().all(|s| s.0 <= s.1 && s.1 <= dur + 0.1));
    }
}
