//! Une las pistas mic y system en una transcripción ordenada y numerada.
use lira_core::Segment;

// Sin auriculares el mic capta el altavoz, y el ASR transcribe ese eco distinto y con
// otros cortes que la pista del sistema: se compara por palabras contra todo lo que suena
// a la vez, no texto contra un solo segmento.
/// Margen (s) entre pistas al buscar qué suena a la vez.
const ECHO_SLACK: f64 = 0.5;
/// Fracción mínima del segmento de mic cubierta por voz del sistema.
const ECHO_COVER: f64 = 0.5;
/// Fracción de palabras del mic que aparecen (aproximadas) en el sistema.
const ECHO_RECALL: f64 = 0.6;
const ECHO_WORD_SIM: f64 = 0.75;
/// Muletillas cortas ("Yeah.", "Mm.") dentro de voz del sistema: suelen ser eco mal oído.
const FILLER_WORDS: usize = 2;
const FILLER_COVER: f64 = 0.8;

/// Descarta el eco del altavoz en el micrófono, ordena por `start` y numera desde 1.
pub fn merge(mic: Vec<Segment>, system: Vec<Segment>) -> Vec<Segment> {
    let sys_words: Vec<Vec<String>> = system.iter().map(|s| words(&s.text)).collect();
    let mut out: Vec<Segment> = mic
        .into_iter()
        .filter(|m| !is_echo(m, &system, &sys_words))
        .collect();
    out.extend(system);
    // Estable: a igual `start`, mic antes que system.
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    for (i, s) in out.iter_mut().enumerate() {
        s.id = i as u32 + 1;
    }
    out
}

fn is_echo(m: &Segment, system: &[Segment], sys_words: &[Vec<String>]) -> bool {
    let near: Vec<usize> = (0..system.len())
        .filter(|&i| system[i].start < m.end + ECHO_SLACK && system[i].end > m.start - ECHO_SLACK)
        .collect();
    let mw = words(&m.text);
    if near.is_empty() || mw.is_empty() {
        return false;
    }
    let len = (m.end - m.start).max(1e-6);
    let cover = near
        .iter()
        .map(|&i| (m.end.min(system[i].end) - m.start.max(system[i].start)).max(0.0))
        .sum::<f64>()
        / len;
    if mw.len() <= FILLER_WORDS && cover >= FILLER_COVER {
        return true;
    }
    let hits = mw
        .iter()
        .filter(|w| {
            near.iter()
                .flat_map(|&i| &sys_words[i])
                .any(|v| similarity(w, v) >= ECHO_WORD_SIM)
        })
        .count();
    cover > ECHO_COVER && hits as f64 / mw.len() as f64 >= ECHO_RECALL
}

/// Palabras en minúsculas, sin acentos ni puntuación.
fn words(s: &str) -> Vec<String> {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect::<String>()
        .split_whitespace()
        .map(String::from)
        .collect()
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
        assert_eq!(words("¿Cómo  ESTÁN?"), ["como", "estan"]);
    }

    #[test]
    fn drops_echo_split_differently_and_misheard() {
        // Casos reales: el mic abarca dos segmentos del sistema y el ASR cambia palabras.
        let m = vec![
            seg(Source::Mic, 34.7, 43.7, "de Palacio ya no comentaron nada de la B P C les mandé el correo"),
            seg(Source::Mic, 92.1, 93.5, "Eh, Berenice y Cockey"),
            seg(Source::Mic, 319.9, 320.3, "Yeah."),
        ];
        let s = vec![
            seg(Source::System, 34.5, 41.7, "De Palacio, eh, ya no comentaron nada de la BPC, les mandé el correo"),
            seg(Source::System, 41.7, 43.7, "Este aprovecho para"),
            seg(Source::System, 90.5, 93.5, "Pero eso quién te lo dijo, eh Berenice y Jorge"),
            seg(Source::System, 319.9, 327.4, "Eh, ahorita vamos a tener llamada a las diez"),
        ];
        let out = merge(m, s);
        assert!(out.iter().all(|s| s.source == Source::System), "{out:?}");
    }
}
