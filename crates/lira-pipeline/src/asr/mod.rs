//! Motores de ASR. Reciben un segmento del VAD (16 kHz mono, ≤ 25 s) y devuelven
//! frases con tiempos relativos al inicio del segmento.
#[cfg(feature = "desktop")]
pub mod parakeet;
pub mod tinyasr;
#[cfg(feature = "whisper")]
pub mod whisper;

use crate::Result;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsrOutput {
    pub text: String,
    /// `(inicio, fin, texto)` en segundos desde el inicio del segmento.
    pub sentences: Vec<(f64, f64, String)>,
}

pub trait AsrEngine {
    /// Al empezar cada pista, con una muestra de su voz (para detectar el idioma).
    fn start_track(&mut self, _speech: &[f32]) {}
    fn transcribe(&mut self, samples: &[f32]) -> Result<AsrOutput>;
}
