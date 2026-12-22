//! Diarización de la pista del sistema con speakrs (CoreML, sin ort).
//! Los modelos se cachean en `Application Support/Lira/models/speakrs/`, fijados
//! por speakrs a un commit de `avencera/speakrs-models`.
use crate::{Error, Result};
use speakrs::{ExecutionMode, ModelBundle, ModelManager, OwnedDiarizationPipeline};
use std::path::{Path, PathBuf};

/// Turno de un hablante en segundos del eje de la pista.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeakerTurn {
    pub start: f64,
    pub end: f64,
    pub speaker: u16,
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::Diarize(e.to_string())
}

/// Descarga lo que falte y devuelve la carpeta de modelos de `mode`.
pub fn ensure_models(mode: ExecutionMode) -> Result<PathBuf> {
    ModelManager::with_cache_dir(lira_core::paths::models_dir().join("speakrs"))
        .map_err(err)?
        .ensure(mode)
        .map_err(err)
}

/// Carga la pipeline, diariza y la libera al volver (un modelo a la vez).
pub fn diarize(
    models: &Path,
    mode: ExecutionMode,
    samples_16k: &[f32],
) -> Result<Vec<SpeakerTurn>> {
    let bundle = ModelBundle::from_dir(models).map_err(err)?;
    let mut pipeline = OwnedDiarizationPipeline::from_bundle(bundle, mode).map_err(err)?;
    let result = pipeline.run(samples_16k).map_err(err)?;
    drop(pipeline);
    Ok(turns(&result.exclusive_segments))
}

/// Ordena por inicio y numera las etiquetas del crate por primera aparición.
fn turns(segs: &[speakrs::segment::Segment]) -> Vec<SpeakerTurn> {
    let mut segs: Vec<_> = segs.iter().collect();
    segs.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut labels: Vec<&str> = Vec::new();
    segs.into_iter()
        .map(|s| {
            let i = labels
                .iter()
                .position(|l| *l == s.speaker)
                .unwrap_or_else(|| {
                    labels.push(&s.speaker);
                    labels.len() - 1
                });
            SpeakerTurn {
                start: s.start,
                end: s.end,
                speaker: i as u16,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use speakrs::segment::Segment;

    #[test]
    fn labels_follow_first_appearance() {
        let segs = [
            Segment::new(5.0, 6.0, "SPEAKER_00"),
            Segment::new(0.0, 1.0, "SPEAKER_02"),
            Segment::new(2.0, 3.0, "SPEAKER_00"),
        ];
        let got: Vec<_> = turns(&segs).iter().map(|t| (t.start, t.speaker)).collect();
        assert_eq!(got, vec![(0.0, 0), (2.0, 1), (5.0, 1)]);
    }
}
