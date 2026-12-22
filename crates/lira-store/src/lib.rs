//! Persistencia en SQLite: reuniones, transcripción, hablantes, notas, resúmenes y ajustes.
mod export;
mod meetings;
mod migrations;
mod notes;
mod search;
mod settings;

pub use export::mmss;
pub use meetings::{Meeting, SummaryVersion};
pub use search::{Field, MARK_END, MARK_START, SearchHit};
use rusqlite::Connection;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("no existe la reunión {0}")]
    NotFound(lira_core::MeetingId),
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        migrations::run(&mut conn)?;
        Ok(Self { conn })
    }
}

/// Id de reunión a partir del nombre de su carpeta (`meetings/<uuid>/`).
pub fn meeting_id_from_dir(dir: &Path) -> Option<lira_core::MeetingId> {
    let name = dir.canonicalize().ok()?.file_name()?.to_str()?.to_owned();
    name.parse().ok().map(lira_core::MeetingId)
}
