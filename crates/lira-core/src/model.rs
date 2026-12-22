use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Id de reunión: uuid v7, ordenable por fecha de creación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MeetingId(pub Uuid);

impl MeetingId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for MeetingId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for MeetingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Pista de origen de un segmento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Mic,
    System,
}

/// Frase de la transcripción. `id` es el que cita el LLM (`[S12]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: u32,
    pub source: Source,
    pub speaker: String,
    /// Segundos en el eje de la reunión (sin pausas).
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Hablante de una reunión. `Segment.speaker` guarda su `label`; el nombre visible
/// se edita aparte (plan 06) sin reescribir los segmentos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speaker {
    /// `"Persona 1"`, `"Persona 2"`…
    pub label: String,
    pub display_name: Option<String>,
}

/// Nota del usuario con su marca de tiempo en el eje de la reunión (segundos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteBlock {
    pub at: f64,
    pub text: String,
}
