//! Une las pistas mic y system en una transcripción ordenada y numerada.
use lira_core::Segment;

/// Solape mínimo (sobre la duración del segmento de mic) para considerarlo eco.
const ECHO_OVERLAP: f64 = 0.8;
const ECHO_SIMILARITY: f64 = 0.85;

/// Descarta el eco del altavoz en el micrófono, ordena por `start` y numera desde 1.
pub fn merge(mic: Vec<Segment>, system: Vec<Segment>) -> Vec<Segment> {
    let sys_norm: Vec<String> = system.iter().map(|s| normalize(&s.text)).collect();
    let mut out: Vec<Segment> = mic
        .into_iter()
        .filter(|m| {
            let len = m.end - m.start;
            let mn = normalize(&m.text);
            !system.iter().zip(&sys_norm).any(|(s, sn)| {
                let overlap = m.end.min(s.end) - m.start.max(s.start);
                len > 0.0 && overlap / len > ECHO_OVERLAP && similarity(&mn, sn) > ECHO_SIMILARITY
            })
        })
        .collect();
    out.extend(system);
    // Estable: a igual `start`, mic antes que system.
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    for (i, s) in out.iter_mut().enumerate() {
        s.id = i as u32 + 1;
    }
    out
}

/// Minúsculas, solo letras y dígitos, espacios simples.
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 1 − distancia de Levenshtein / longitud mayor, sobre caracteres.
fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let max = a.len().max(b.len());
    if max == 0 {
        return 1.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + (ca != cb) as usize)
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / max as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::Source;

    fn seg(source: Source, start: f64, end: f64, text: &str) -> Segment {
        let speaker = match source {
            Source::Mic => "Yo",
            Source::System => "Otros",
        };
        Segment {
            id: 0,
            source,
            speaker: speaker.into(),
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn sorts_and_numbers() {
        let m = vec![
            seg(Source::Mic, 5.0, 6.0, "b"),
            seg(Source::Mic, 1.0, 2.0, "a"),
        ];
        let s = vec![seg(Source::System, 3.0, 4.0, "c")];
        let out = merge(m, s);
        let got: Vec<_> = out.iter().map(|s| (s.id, s.text.as_str())).collect();
        assert_eq!(got, vec![(1, "a"), (2, "c"), (3, "b")]);
    }

    #[test]
    fn drops_mic_echo_of_system() {
        let m = vec![seg(Source::Mic, 10.1, 13.0, "Hola, ¿cómo están todos?")];
        let s = vec![seg(Source::System, 10.0, 13.0, "hola como estan todos")];
        let out = merge(m, s);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].source, Source::System);
    }

    #[test]
    fn keeps_mic_when_text_differs() {
        // Hablan a la vez: solapan, pero dicen otra cosa.
        let m = vec![seg(Source::Mic, 10.0, 13.0, "Perdona, te interrumpo")];
        let s = vec![seg(Source::System, 10.0, 13.0, "hola como estan todos")];
        assert_eq!(merge(m, s).len(), 2);
    }

    #[test]
    fn keeps_mic_when_overlap_is_small() {
        // Mismo texto pero solo solapa un 50 %: no es eco.
        let m = vec![seg(Source::Mic, 10.0, 14.0, "de acuerdo")];
        let s = vec![seg(Source::System, 12.0, 16.0, "de acuerdo")];
        assert_eq!(merge(m, s).len(), 2);
    }

    #[test]
    fn similarity_bounds() {
        assert_eq!(similarity("abc", "abc"), 1.0);
        assert_eq!(similarity("abc", "xyz"), 0.0);
        assert!((similarity("gato", "pato") - 0.75).abs() < 1e-9);
        assert_eq!(normalize("¿Cómo  ESTÁN?"), "cómo están");
    }
}
