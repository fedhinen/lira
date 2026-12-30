//! Única fuente de rutas en disco: `~/Library/Application Support/Lira/`, o la carpeta que
//! fije `set_data_dir` (Android).
use crate::MeetingId;
use std::path::PathBuf;
use std::sync::OnceLock;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Hay que llamarla antes de usar cualquier ruta; solo cuenta la primera vez.
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = DATA_DIR.get() {
        return dir.clone();
    }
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
