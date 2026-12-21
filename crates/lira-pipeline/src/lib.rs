//! Pipeline local: remuestreo, VAD, ASR y unión por timestamps (plan 02).
pub mod models;
pub mod resample;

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
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
