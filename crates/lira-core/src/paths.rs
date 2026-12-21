//! Única fuente de rutas en disco: `~/Library/Application Support/Lira/`.
use crate::MeetingId;
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Lira")
}

pub fn db_path() -> PathBuf {
    data_dir().join("lira.db")
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn meeting_dir(id: MeetingId) -> PathBuf {
    data_dir().join("meetings").join(id.to_string())
}

pub const MIC_WAV: &str = "mic.wav";
pub const SYSTEM_WAV: &str = "system.wav";
pub const CAPTURE_JSON: &str = "capture.json";
