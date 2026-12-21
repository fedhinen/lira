//! Pipeline local: remuestreo, VAD, ASR y unión por timestamps (plan 02).
pub mod asr;
pub mod merge;
pub mod models;
pub mod resample;
pub mod vad;

/// Frecuencia de trabajo de VAD y ASR.
pub const SAMPLE_RATE: u32 = 16_000;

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
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
