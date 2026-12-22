//! Whisper large-v3-turbo q5_0 (feature `whisper`). Respaldo de Parakeet.
use super::{AsrEngine, AsrOutput};
use crate::{Error, Result};
use std::path::Path;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

pub struct Whisper {
    // `state` toma prestado el contexto por dentro (Arc); se suelta antes que él.
    state: WhisperState,
    _ctx: WhisperContext,
    /// `Some("es" | "en")` si Ajustes lo fija; `None` = autodetección.
    language: Option<String>,
}

fn err(e: whisper_rs::WhisperError) -> Error {
    Error::Asr(format!("whisper: {e}"))
}

impl Whisper {
    pub fn new(model: &Path, language: Option<String>) -> Result<Self> {
        let mut params = WhisperContextParameters::default();
        // Más rápido en Metal; solo choca con DTW, que no usamos.
        params.flash_attn(true);
        let ctx = WhisperContext::new_with_params(model, params).map_err(err)?;
        let state = ctx.create_state().map_err(err)?;
        Ok(Self {
            state,
            _ctx: ctx,
            language,
        })
    }
}

impl AsrEngine for Whisper {
    fn transcribe(&mut self, samples: &[f32]) -> Result<AsrOutput> {
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language(self.language.as_deref());
        p.set_token_timestamps(true);
        // Cada segmento del VAD es independiente: sin contexto previo evita bucles de repetición.
        p.set_no_context(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        self.state.full(p, samples).map_err(err)?;

        let mut out = AsrOutput::default();
        for seg in self.state.as_iter() {
            let text = seg.to_str_lossy().map_err(err)?.trim().to_string();
            if text.is_empty() {
                continue;
            }
            // Centisegundos.
            let (a, b) = (
                seg.start_timestamp() as f64 / 100.0,
                seg.end_timestamp() as f64 / 100.0,
            );
            out.sentences.push((a, b, text));
        }
        out.text = out
            .sentences
            .iter()
            .map(|s| s.2.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelId, ensure_model};

    /// Modelo real (~574 MB la primera vez) sobre voz de `say`.
    /// `cargo test -p lira-pipeline --release --features whisper -- --ignored`
    #[test]
    #[ignore]
    fn real_model_transcribes_spanish() {
        let path =
            std::env::temp_dir().join(format!("lira-whisper-say-{}.wav", std::process::id()));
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
        let id = ModelId::WhisperLargeV3Turbo;
        let model = ensure_model(id, |_, _, _| {}).unwrap().join(id.main_file());
        let mut asr = Whisper::new(&model, None).unwrap();
        let out = asr.transcribe(&samples).unwrap();
        drop(asr);
        eprintln!("{out:#?}");
        assert!(
            out.text.to_lowercase().contains("presupuesto"),
            "{}",
            out.text
        );
    }
}
