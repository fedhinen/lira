//! Pipeline local: remuestreo, VAD, diarización, ASR y unión por timestamps (planes 02 y 03).
pub mod asr;
pub mod assign;
pub mod diarize;
pub mod merge;
pub mod models;
pub mod resample;
pub mod vad;

use asr::AsrEngine;
use lira_core::paths::{MIC_WAV, SYSTEM_WAV};
use lira_core::{Segment, Source, Speaker};
use models::{ModelId, ensure_model};
use parakeet_rs::ort;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use vad::{Vad, VadSegment};

/// Frecuencia de trabajo de VAD y ASR.
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    Parakeet,
    #[default]
    Whisper,
}

#[derive(Debug, Clone, Default)]
pub struct PipelineConfig {
    pub engine: Engine,
    /// Solo Whisper: `Some("es" | "en")` o `None` para autodetectar.
    pub language: Option<String>,
    /// Diarización con `ExecutionMode::CoreMlFast` (ventana de 2 s) en vez de `CoreMl`.
    pub fast_diarization: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressStage {
    Download,
    Resample,
    Vad,
    Diarize,
    Asr,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressEvent {
    pub stage: ProgressStage,
    /// `None` en la descarga de modelos.
    pub track: Option<Source>,
    pub fraction: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub segments: Vec<Segment>,
    /// Hablantes de la pista del sistema, en orden de aparición.
    #[serde(default)]
    pub speakers: Vec<Speaker>,
}

/// Procesa `mic.wav` y `system.wav` de una carpeta de reunión. Un modelo cargado
/// a la vez (VAD de las dos pistas, diarización del sistema, ASR de las dos) y una
/// pista en memoria a la vez: tras su VAD, cada pista a 16 kHz pasa a un temporal
/// en disco; la del sistema se retiene además hasta diarizarla.
pub fn run(
    meeting_dir: &Path,
    config: &PipelineConfig,
    progress: &Sender<ProgressEvent>,
) -> Result<Transcript> {
    let send = |stage, track, fraction| {
        // Si nadie escucha el progreso, se sigue igual.
        let _ = progress.send(ProgressEvent {
            stage,
            track,
            fraction,
        });
    };
    let download = |_: &str, done: u64, total: Option<u64>| {
        if let Some(t) = total.filter(|&t| t > 0) {
            send(ProgressStage::Download, None, done as f32 / t as f32);
        }
    };
    // Descargas primero: un fallo de red no desperdicia el VAD.
    let vad_model =
        ensure_model(ModelId::SileroVad, download)?.join(ModelId::SileroVad.main_file());
    let asr_model = match config.engine {
        Engine::Parakeet => ensure_model(ModelId::ParakeetTdtV3, download)?,
        Engine::Whisper => ensure_model(ModelId::WhisperLargeV3Turbo, download)?
            .join(ModelId::WhisperLargeV3Turbo.main_file()),
    };
    let diar_mode = if config.fast_diarization {
        speakrs::ExecutionMode::CoreMlFast
    } else {
        speakrs::ExecutionMode::CoreMl
    };
    send(ProgressStage::Download, None, 0.0);
    let diar_models = diarize::ensure_models(diar_mode)?;
    let env = ort::init().build()?;

    let mut vad = Vad::new(&vad_model, &env)?;
    let mut tracks = Vec::new();
    let mut system_samples = Vec::new();
    for (src, name) in [(Source::Mic, MIC_WAV), (Source::System, SYSTEM_WAV)] {
        let samples = resample::resample_to_16k(&meeting_dir.join(name), |f| {
            send(ProgressStage::Resample, Some(src), f)
        })?;
        let segs = vad.segments(&samples, |f| send(ProgressStage::Vad, Some(src), f))?;
        let tmp = TempTrack::write(meeting_dir.join(format!("{name}.16k.f32")), &samples)?;
        if src == Source::System {
            system_samples = samples;
        }
        tracks.push((src, tmp, segs));
    }
    drop(vad);

    send(ProgressStage::Diarize, Some(Source::System), 0.0);
    let turns = diarize::diarize(&diar_models, diar_mode, &system_samples)?;
    drop(system_samples);
    send(ProgressStage::Diarize, Some(Source::System), 1.0);
    if let Some((_, _, segs)) = tracks.last_mut() {
        *segs = assign::assign(std::mem::take(segs), &turns);
    }

    let mut engine = load_engine(config, &asr_model, &env)?;
    let mut by_track = Vec::new();
    for (src, tmp, segs) in &tracks {
        // Whisper rinde con tramos de hasta 25 s; Parakeet va bien con los trozos del VAD.
        let grouped;
        let segs = if config.engine == Engine::Whisper {
            grouped = vad::group(segs, 25.0, 3.0);
            &grouped
        } else {
            segs
        };
        let mut out = Vec::new();
        for (i, seg) in segs.iter().enumerate() {
            let samples = tmp.read(seg)?;
            let r = engine.transcribe(&samples)?;
            out.extend(to_segments(*src, seg, r));
            send(
                ProgressStage::Asr,
                Some(*src),
                (i + 1) as f32 / segs.len() as f32,
            );
        }
        by_track.push(out);
    }
    drop(engine);
    drop(tracks);

    let system = by_track.pop().unwrap_or_default();
    let mic = by_track.pop().unwrap_or_default();
    let mut speakers: Vec<Speaker> = Vec::new();
    for s in &system {
        if s.speaker != UNKNOWN_SPEAKER && !speakers.iter().any(|x| x.label == s.speaker) {
            speakers.push(Speaker {
                label: s.speaker.clone(),
                display_name: None,
            });
        }
    }
    Ok(Transcript {
        segments: merge::merge(mic, system),
        speakers,
    })
}

fn load_engine(
    config: &PipelineConfig,
    model: &Path,
    env: &ort::environment::Environment,
) -> Result<Box<dyn AsrEngine>> {
    Ok(match config.engine {
        Engine::Parakeet => Box::new(asr::parakeet::Parakeet::new(model, env)?),
        #[cfg(feature = "whisper")]
        Engine::Whisper => Box::new(asr::whisper::Whisper::new(model, config.language.clone())?),
        #[cfg(not(feature = "whisper"))]
        Engine::Whisper => {
            let _ = &config.language;
            return Err(Error::Asr("compilado sin la feature `whisper`".into()));
        }
    })
}

/// Segmento del sistema sin turno de diarización cerca.
const UNKNOWN_SPEAKER: &str = "Persona ?";

/// Frases del ASR → segmentos en el eje de la reunión (relativo + `offset_sec`).
fn to_segments(src: Source, seg: &VadSegment, r: asr::AsrOutput) -> Vec<Segment> {
    let speaker = match (src, seg.speaker) {
        (Source::Mic, _) => "Yo".to_string(),
        (Source::System, Some(n)) => format!("Persona {}", n + 1),
        (Source::System, None) => UNKNOWN_SPEAKER.to_string(),
    };
    let mut sentences = r.sentences;
    if sentences.is_empty() && !r.text.is_empty() {
        sentences.push((0.0, seg.len_sec, r.text));
    }
    sentences
        .into_iter()
        .map(|(a, b, text)| Segment {
            id: 0,
            source: src,
            speaker: speaker.clone(),
            start: seg.offset_sec + a.clamp(0.0, seg.len_sec),
            end: seg.offset_sec + b.clamp(a.max(0.0), seg.len_sec),
            text,
        })
        .collect()
}

/// Pista a 16 kHz en disco (f32 LE), borrada al soltarla.
struct TempTrack {
    path: PathBuf,
    file: File,
}

impl TempTrack {
    fn write(path: PathBuf, samples: &[f32]) -> Result<Self> {
        let mut w = BufWriter::new(File::create(&path)?);
        for s in samples {
            w.write_all(&s.to_le_bytes())?;
        }
        w.flush()?;
        let file = File::open(&path)?;
        Ok(Self { path, file })
    }

    fn read(&self, seg: &VadSegment) -> Result<Vec<f32>> {
        let total = self.file.metadata()?.len() as usize / 4;
        let r = seg.range();
        let (a, b) = (r.start.min(total), r.end.min(total));
        let mut bytes = vec![0u8; (b - a) * 4];
        self.file.read_exact_at(&mut bytes, a as u64 * 4)?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect())
    }
}

impl Drop for TempTrack {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    #[error("{0}")]
    Audio(String),
    #[error("descarga: {0}")]
    Download(String),
    #[error("onnx: {0}")]
    Ort(#[from] parakeet_rs::ort::Error),
    #[error("asr: {0}")]
    Parakeet(#[from] parakeet_rs::Error),
    #[error("{0}")]
    Asr(String),
    #[error("diarización: {0}")]
    Diarize(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_move_to_meeting_axis() {
        let seg = VadSegment {
            offset_sec: 100.0,
            len_sec: 5.0,
            speaker: Some(1),
        };
        let r = asr::AsrOutput {
            text: "Hola. Adiós.".into(),
            sentences: vec![(0.5, 1.5, "Hola.".into()), (2.0, 5.3, "Adiós.".into())],
        };
        let got: Vec<_> = to_segments(Source::System, &seg, r)
            .into_iter()
            .map(|s| (s.start, s.end, s.speaker))
            .collect();
        // El fin se recorta al segmento del VAD.
        assert_eq!(
            got,
            vec![
                (100.5, 101.5, "Persona 2".into()),
                (102.0, 105.0, "Persona 2".into())
            ]
        );
    }

    #[test]
    fn temp_track_reads_ranges_and_cleans_up() {
        let path = std::env::temp_dir().join(format!("lira-temptrack-{}.f32", std::process::id()));
        let samples: Vec<f32> = (0..32_000).map(|i| i as f32).collect();
        let t = TempTrack::write(path.clone(), &samples).unwrap();
        let seg = VadSegment {
            offset_sec: 0.5,
            len_sec: 0.25,
            speaker: None,
        };
        assert_eq!(t.read(&seg).unwrap(), samples[8000..12_000]);
        // Un rango que se sale de la pista se recorta.
        let seg = VadSegment {
            offset_sec: 1.9,
            len_sec: 1.0,
            speaker: None,
        };
        assert_eq!(t.read(&seg).unwrap().len(), 1600);
        drop(t);
        assert!(!path.exists());
    }
}
