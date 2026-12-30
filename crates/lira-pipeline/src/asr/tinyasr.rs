//! TinyASR de Telegram (int4, ~32 MB) en CPU. Reconoce un solo idioma cada vez.
use super::{AsrEngine, AsrOutput};
use crate::models::{ModelId, ensure_model};
use crate::{Error, Result};
use std::io::Read;
use tinyasr::{DEFAULT_BEAM, Files, Models, Transcription, Word, lid};

/// Idiomas entre los que elige la detección: los de Ajustes.
const LANGS: [&str; 2] = ["es", "en"];

fn err(e: impl std::fmt::Display) -> Error {
    Error::Asr(format!("tinyasr: {e}"))
}

/// Modelo (y detector, si no se fija el idioma) descargados y cargados.
pub fn load(
    detect: bool,
    threads: usize,
    mut progress: impl FnMut(&str, u64, Option<u64>),
) -> Result<(Models, Option<lid::Model>)> {
    let mut gz = |id: ModelId| -> Result<Vec<u8>> {
        let path = ensure_model(id, &mut progress)?.join(id.main_file());
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path)?).read_to_end(&mut out)?;
        Ok(out)
    };
    let asr = gz(ModelId::TinyAsr)?;
    let lid = detect.then(|| gz(ModelId::TinyLid)).transpose()?;
    let id = ModelId::SileroVad;
    let vad = std::fs::read(ensure_model(id, &mut progress)?.join(id.main_file()))?;
    let mut models = Models::load(Files { asr: &asr, vad: &vad }).map_err(err)?;
    models.set_threads(threads);
    let lid = lid
        .map(|b| {
            let mut m = lid::Model::from_bytes(&b)?;
            m.set_vad(&vad)?;
            Ok::<_, &str>(m)
        })
        .transpose()
        .map_err(err)?;
    Ok((models, lid))
}

pub fn detect(lid: &lid::Model, speech: &[f32]) -> Option<String> {
    lid.detect(speech, &LANGS).map(|(lang, _)| lang)
}

/// Une palabras; las marcadas con `join` van sin espacio.
pub fn text(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

pub struct TinyAsr {
    models: Models,
    lid: Option<lid::Model>,
    language: String,
}

impl TinyAsr {
    pub fn new((models, lid): (Models, Option<lid::Model>), language: Option<String>) -> Self {
        Self {
            models,
            lid,
            language: language.unwrap_or_else(|| LANGS[0].into()),
        }
    }
}

impl AsrEngine for TinyAsr {
    fn start_track(&mut self, speech: &[f32]) {
        if let Some(l) = self.lid.as_ref().and_then(|m| detect(m, speech)) {
            self.language = l;
        }
    }

    fn transcribe(&mut self, samples: &[f32]) -> Result<AsrOutput> {
        let mut t = Transcription::new(&self.models, &self.language, DEFAULT_BEAM).map_err(err)?;
        t.push(samples);
        t.finish();
        let sentences: Vec<_> = t
            .filter_map(|w| Some((w.first()?.start.into(), w.last()?.end.into(), text(&w))))
            .collect();
        Ok(AsrOutput {
            text: (sentences.iter().map(|s: &(f64, f64, String)| s.2.as_str()))
                .collect::<Vec<_>>()
                .join(" "),
            sentences,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Voz de `say` a 16 kHz, mono f32.
    pub fn say(voice: &str, text: &str) -> Vec<f32> {
        // Un archivo por llamada: los tests corren a la vez.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("lira-tiny-{}-{n}.wav", std::process::id()));
        let ok = std::process::Command::new("say")
            .args(["-v", voice, "--data-format=LEF32@16000", "-o"])
            .arg(&path)
            .arg(text)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        hound::WavReader::open(&path).unwrap().samples::<f32>().map(|s| s.unwrap()).collect()
    }

    /// Modelo real (~36 MB la primera vez), con el idioma fijo y detectado.
    /// `cargo test -p lira-pipeline --release -- --ignored`
    #[test]
    #[ignore]
    fn real_model_transcribes_and_detects_language() {
        let es = say("Mónica", "Buenos días a todos. Hoy revisamos el presupuesto del proyecto.");
        let en = say("Samantha", "Good morning everyone. Today we review the project budget.");
        for language in [Some("es".to_string()), None] {
            let models = load(language.is_none(), 4, |_, _, _| {}).unwrap();
            let auto = language.is_none();
            let mut asr = TinyAsr::new(models, language);
            asr.start_track(&es);
            let out = asr.transcribe(&es).unwrap();
            eprintln!("{out:#?}");
            assert!(out.text.to_lowercase().contains("presupuesto"), "{}", out.text);
            let dur = es.len() as f64 / 16_000.0;
            assert!(out.sentences.iter().all(|s| s.0 <= s.1 && s.1 <= dur + 0.1));
            if auto {
                asr.start_track(&en);
                let out = asr.transcribe(&en).unwrap();
                assert!(out.text.to_lowercase().contains("budget"), "{}", out.text);
            }
        }
    }
}
