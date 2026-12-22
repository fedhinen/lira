//! Estimación de tokens y división de la transcripción en bloques de segmentos completos.
use lira_core::Segment;

/// Conservador para español: unos 3.5 caracteres por token.
pub(crate) fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() as f64 / 3.5).ceil() as usize
}

/// Bloques consecutivos de hasta `target` tokens (al menos un segmento cada uno).
pub(crate) fn split(segments: &[Segment], target: usize) -> Vec<&[Segment]> {
    let mut blocks = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, s) in segments.iter().enumerate() {
        // Texto, hablante y unos 30 caracteres de `[S12 03:41–03:52] : `.
        let cost = estimate_tokens(&s.text) + estimate_tokens(&s.speaker) + 9;
        if i > start && size + cost > target {
            blocks.push(&segments[start..i]);
            (start, size) = (i, 0);
        }
        size += cost;
    }
    if start < segments.len() {
        blocks.push(&segments[start..]);
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::Source;

    #[test]
    fn bloques_de_segmentos_completos() {
        let segs: Vec<Segment> = (0..10)
            .map(|id| Segment {
                id,
                source: Source::Mic,
                speaker: "Yo".into(),
                start: id as f64,
                end: id as f64 + 1.0,
                text: "x".repeat(70), // 20 + 1 + 9 = 30 tokens
            })
            .collect();
        let blocks = split(&segs, 100);
        assert_eq!(
            blocks.iter().map(|b| b.len()).collect::<Vec<_>>(),
            [3, 3, 3, 1]
        );
        assert_eq!(blocks.concat(), segs);
        // Un segmento mayor que el objetivo va solo en su bloque.
        assert_eq!(split(&segs[..2], 10).len(), 2);
        assert!(split(&[], 10).is_empty());
    }
}
