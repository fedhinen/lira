//! Asigna hablantes de la diarización a los segmentos del VAD de la pista del
//! sistema, partiendo un segmento donde cambia el hablante (plan 03, paso 5).
use crate::diarize::SpeakerTurn;
use crate::vad::VadSegment;

/// Parte del tiempo solapado a partir de la cual un hablante se queda el segmento entero.
const MAJORITY: f64 = 0.7;
/// Duración mínima de cada trozo al partir.
const MIN_PIECE: f64 = 1.0;
/// Distancia máxima al turno más cercano para un segmento sin solape.
const NEAREST: f64 = 1.0;

/// `turns` ordenados por `start` y sin solaparse entre sí (`exclusive_segments`).
/// Los hablantes de la salida se renumeran por orden de primera aparición.
pub fn assign(vad: Vec<VadSegment>, turns: &[SpeakerTurn]) -> Vec<VadSegment> {
    let mut out: Vec<VadSegment> = Vec::with_capacity(vad.len());
    for v in vad {
        let (a, b) = (v.offset_sec, v.offset_sec + v.len_sec);
        let over: Vec<&SpeakerTurn> = turns.iter().filter(|t| t.end > a && t.start < b).collect();
        let Some((best, share)) = majority(&over, a, b) else {
            let gap = |t: &SpeakerTurn| (t.start - b).max(a - t.end);
            let near = turns
                .iter()
                .filter(|t| gap(t) <= NEAREST)
                .min_by(|x, y| gap(x).total_cmp(&gap(y)))
                .map(|t| t.speaker);
            out.push(VadSegment { speaker: near, ..v });
            continue;
        };
        if share >= MAJORITY {
            out.push(VadSegment {
                speaker: Some(best),
                ..v
            });
            continue;
        }
        // Cortes en cada cambio de hablante; se descarta el que deje un trozo < 1 s.
        let mut bounds = vec![a];
        for w in over.windows(2).filter(|w| w[0].speaker != w[1].speaker) {
            let c = ((w[0].end + w[1].start) / 2.0).clamp(a, b);
            if c - bounds[bounds.len() - 1] >= MIN_PIECE && b - c >= MIN_PIECE {
                bounds.push(c);
            }
        }
        bounds.push(b);
        let first = out.len();
        for p in bounds.windows(2) {
            let sp = majority(&over, p[0], p[1]).map_or(best, |m| m.0);
            match out[first..].last_mut() {
                // Trozos contiguos del mismo hablante se unen.
                Some(prev) if prev.speaker == Some(sp) => {
                    prev.len_sec = p[1] - prev.offset_sec;
                }
                _ => out.push(VadSegment {
                    offset_sec: p[0],
                    len_sec: p[1] - p[0],
                    speaker: Some(sp),
                }),
            }
        }
    }
    let mut seen: Vec<u16> = Vec::new();
    for s in &mut out {
        s.speaker = s.speaker.map(|sp| {
            let i = seen.iter().position(|&x| x == sp).unwrap_or_else(|| {
                seen.push(sp);
                seen.len() - 1
            });
            i as u16
        });
    }
    out
}

/// Hablante con más tiempo dentro de `[a, b)` y su parte del tiempo solapado.
fn majority(turns: &[&SpeakerTurn], a: f64, b: f64) -> Option<(u16, f64)> {
    let mut acc: Vec<(u16, f64)> = Vec::new();
    for t in turns {
        let o = t.end.min(b) - t.start.max(a);
        if o <= 0.0 {
            continue;
        }
        match acc.iter_mut().find(|x| x.0 == t.speaker) {
            Some(x) => x.1 += o,
            None => acc.push((t.speaker, o)),
        }
    }
    let total: f64 = acc.iter().map(|x| x.1).sum();
    acc.into_iter()
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .map(|(sp, o)| (sp, o / total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64) -> VadSegment {
        VadSegment {
            offset_sec: start,
            len_sec: end - start,
            speaker: None,
        }
    }

    fn turn(start: f64, end: f64, speaker: u16) -> SpeakerTurn {
        SpeakerTurn {
            start,
            end,
            speaker,
        }
    }

    /// `(inicio, fin, hablante)` redondeado para comparar.
    fn run(vad: Vec<VadSegment>, turns: &[SpeakerTurn]) -> Vec<(f64, f64, Option<u16>)> {
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        assign(vad, turns)
            .into_iter()
            .map(|s| (r(s.offset_sec), r(s.offset_sec + s.len_sec), s.speaker))
            .collect()
    }

    #[test]
    fn assign_full_overlap() {
        let got = run(vec![seg(1.0, 4.0)], &[turn(0.0, 5.0, 0)]);
        assert_eq!(got, vec![(1.0, 4.0, Some(0))]);
    }

    #[test]
    fn assign_majority_over_70_does_not_split() {
        // A 4 s, B 1,5 s: A tiene el 73 % aunque el trozo de B mida más de 1 s.
        let got = run(vec![seg(0.0, 5.5)], &[turn(0.0, 4.0, 0), turn(4.0, 5.5, 1)]);
        assert_eq!(got, vec![(0.0, 5.5, Some(0))]);
    }

    #[test]
    fn assign_splits_at_speaker_change() {
        let got = run(
            vec![seg(10.0, 16.0)],
            &[turn(9.0, 13.0, 0), turn(13.0, 17.0, 1)],
        );
        assert_eq!(got, vec![(10.0, 13.0, Some(0)), (13.0, 16.0, Some(1))]);
    }

    #[test]
    fn assign_splits_in_three_at_gap_midpoints() {
        let got = run(
            vec![seg(0.0, 9.0)],
            &[turn(0.0, 3.0, 0), turn(3.4, 6.0, 1), turn(6.0, 9.0, 2)],
        );
        assert_eq!(
            got,
            vec![
                (0.0, 3.2, Some(0)),
                (3.2, 6.0, Some(1)),
                (6.0, 9.0, Some(2))
            ]
        );
    }

    #[test]
    fn assign_short_piece_goes_to_majority() {
        // A tiene el 60 %: hay que partir. El corte A|B deja trozos ≥ 1 s; el B|C
        // dejaría 0,6 s al final y se descarta, así que ese trozo es de B (mayoritario).
        let got = run(
            vec![seg(0.0, 5.0)],
            &[turn(0.0, 3.0, 0), turn(3.0, 4.4, 1), turn(4.4, 5.0, 2)],
        );
        assert_eq!(got, vec![(0.0, 3.0, Some(0)), (3.0, 5.0, Some(1))]);

        // Cambio de hablante con un trozo < 1 s y sin 70 %: entero al mayoritario.
        let got = run(vec![seg(0.0, 1.5)], &[turn(0.0, 0.8, 0), turn(0.8, 1.5, 1)]);
        assert_eq!(got, vec![(0.0, 1.5, Some(0))]);
    }

    #[test]
    fn assign_no_overlap_takes_nearest_turn_within_1s() {
        let turns = [turn(0.0, 2.0, 0), turn(3.6, 5.0, 1)];
        // Hueco: 0,5 s hasta el turno 0 y 0,6 s hasta el turno 1.
        let got = run(vec![seg(2.5, 3.0)], &turns);
        assert_eq!(got, vec![(2.5, 3.0, Some(0))]);
    }

    #[test]
    fn assign_no_turn_within_1s_stays_unknown() {
        let got = run(vec![seg(10.0, 11.0)], &[turn(0.0, 8.5, 0)]);
        assert_eq!(got, vec![(10.0, 11.0, None)]);
        assert_eq!(run(vec![seg(0.0, 1.0)], &[]), vec![(0.0, 1.0, None)]);
    }

    #[test]
    fn assign_renumbers_by_first_appearance() {
        // El hablante 3 aparece primero; el 1 nunca toca un segmento.
        let got = run(
            vec![seg(0.0, 2.0), seg(5.0, 7.0), seg(10.0, 12.0)],
            &[
                turn(0.0, 2.0, 3),
                turn(3.0, 3.5, 1),
                turn(5.0, 7.0, 0),
                turn(10.0, 12.0, 3),
            ],
        );
        assert_eq!(
            got,
            vec![
                (0.0, 2.0, Some(0)),
                (5.0, 7.0, Some(1)),
                (10.0, 12.0, Some(0))
            ]
        );
    }
}
