//! Pipeline local: remuestreo, VAD, diarización, ASR y unión por timestamps (planes 02 y 03).
//! `cloud` es la alternativa por API, con su propio flujo. Sin la feature `desktop` solo queda
//! TinyASR sobre una pista (`recording` y `live::run_samples`), que es lo que usa Android.
pub mod asr;
#[cfg(feature = "desktop")]
pub mod assign;
#[cfg(feature = "desktop")]
mod cloud;
#[cfg(feature = "desktop")]
pub mod diarize;
#[cfg(feature = "desktop")]
pub mod echo;
pub mod live;
#[cfg(feature = "desktop")]
mod local;
#[cfg(feature = "desktop")]
pub mod merge;
pub mod models;
pub mod recording;
pub mod resample;
#[cfg(feature = "desktop")]
pub mod vad;

use lira_core::{Segment, Source, Speaker};
#[cfg(feature = "desktop")]
pub use local::{clear_checkpoint, run};
#[cfg(feature = "desktop")]
use local::{ort_env, speakers_of};
use serde::{Deserialize, Serialize};

/// Frecuencia de trabajo de VAD y ASR.
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    Parakeet,
    #[default]
    Whisper,
    TinyAsr,
    Cloud(Cloud),
}

impl Engine {
    /// Valor del ajuste `engine` y de la opción `--engine`.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "parakeet" => Some(Self::Parakeet),
            "whisper" => Some(Self::Whisper),
            TINYASR => Some(Self::TinyAsr),
            id => Cloud::from_id(id).map(Self::Cloud),
        }
    }
}

/// Id de `Engine::TinyAsr`: el único motor de las grabaciones en realtime.
pub const TINYASR: &str = "tinyasr";

/// Proveedor de transcripción por API: el audio sale del equipo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cloud {
    OpenAi,
    Groq,
    AssemblyAi,
}

impl Cloud {
    pub const ALL: [Self; 3] = [Self::OpenAi, Self::Groq, Self::AssemblyAi];

    /// Valor del ajuste `engine` y cuenta de su clave en el llavero.
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Groq => "groq",
            Self::AssemblyAi => "assemblyai",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Groq => "Groq",
            Self::AssemblyAi => "AssemblyAI",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PipelineConfig {
    pub engine: Engine,
    /// Whisper, TinyASR y las API: `Some("es" | "en")` o `None` para autodetectar.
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
    /// Espera a una API que no informa de su avance.
    Cloud,
    /// Espera a que vuelva la red o a que el proveedor libere cupo.
    Waiting,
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

/// Avance de una descarga, si se conoce el tamaño.
fn download_fraction(done: u64, total: Option<u64>) -> Option<f32> {
    total.filter(|&t| t > 0).map(|t| done as f32 / t as f32)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    #[error("{0}")]
    Audio(String),
    #[error("no se pudo descargar el modelo: {0}")]
    Download(String),
    #[cfg(feature = "desktop")]
    #[error("onnx: {0}")]
    Ort(#[from] parakeet_rs::ort::Error),
    #[cfg(feature = "desktop")]
    #[error("asr: {0}")]
    Parakeet(#[from] parakeet_rs::Error),
    #[error("{0}")]
    Asr(String),
    #[error("diarización: {0}")]
    Diarize(String),
    #[error("{0}")]
    Cloud(String),
    /// La API no acepta la petición: repetirla igual no sirve.
    #[error("{0}")]
    Rejected(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
