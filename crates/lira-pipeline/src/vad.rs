//! VAD con Silero v6.2 sobre el `ort` de `parakeet-rs` (el crate `silero` 0.7 no
//! compila con ort rc.15). La inferencia da una probabilidad por frame de 32 ms y
//! `split` la convierte en segmentos con offsets en el eje del WAV original.
use crate::{Result, SAMPLE_RATE};
use parakeet_rs::ort::{self, session::Session, value::TensorRef};
use std::path::Path;

/// Muestras por frame a 16 kHz (fijo en Silero).
pub const FRAME: usize = 512;
/// Silero antepone a cada frame las últimas 64 muestras del anterior.
const CONTEXT: usize = 64;
const STATE_LEN: usize = 2 * 128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadSegment {
    /// Inicio en segundos en el eje del WAV original (= eje de la reunión).
    pub offset_sec: f64,
    pub len_sec: f64,
    /// Hablante de la diarización (solo pista del sistema), en orden de aparición.
    pub speaker: Option<u16>,
}

impl VadSegment {
    /// Rango de muestras a 16 kHz.
    pub fn range(&self) -> std::ops::Range<usize> {
        let a = (self.offset_sec * SAMPLE_RATE as f64).round() as usize;
        a..a + (self.len_sec * SAMPLE_RATE as f64).round() as usize
    }
}

/// Une trozos seguidos del mismo hablante separados por ≤ `max_gap` s mientras el tramo
/// no pase de `max_len` s. Whisper codifica siempre 30 s: con trozos cortos sueltos paga
/// la ventana entera cada vez y, sin contexto, alucina más.
pub fn group(segs: &[VadSegment], max_len: f64, max_gap: f64) -> Vec<VadSegment> {
    let mut out: Vec<VadSegment> = Vec::with_capacity(segs.len());
    for &s in segs {
        if let Some(g) = out.last_mut() {
            let end = s.offset_sec + s.len_sec;
            let gap = s.offset_sec - (g.offset_sec + g.len_sec);
            if g.speaker == s.speaker && gap <= max_gap && end - g.offset_sec <= max_len {
                g.len_sec = end - g.offset_sec;
                continue;
            }
        }
        out.push(s);
    }
    out
}

/// Parámetros en muestras a 16 kHz.
#[derive(Debug, Clone, Copy)]
pub struct VadOptions {
    pub threshold: f32,
    pub min_silence: usize,
    pub min_speech: usize,
    pub pad: usize,
    pub max_len: usize,
    /// Un segmento largo se parte en el frame de menor probabilidad entre
    /// `split_from` y `max_len` desde su inicio.
    pub split_from: usize,
}

impl Default for VadOptions {
    fn default() -> Self {
        let ms = |v: usize| v * SAMPLE_RATE as usize / 1000;
        Self {
            threshold: 0.5,
            min_silence: ms(300),
            min_speech: ms(250),
            pad: ms(100),
            max_len: ms(25_000),
            split_from: ms(15_000),
        }
    }
}

pub struct Vad {
    session: Session,
}

impl Vad {
    pub fn new(model: &Path, env: &ort::environment::Environment) -> Result<Self> {
        let session = Session::builder(env)?
            .with_intra_threads(1)
            .map_err(ort::Error::from)?
            .commit_from_file(model)?;
        Ok(Self { session })
    }

    /// Probabilidad de voz por frame de `FRAME` muestras; el último se rellena con ceros.
    pub fn probabilities(
        &mut self,
        samples: &[f32],
        mut progress: impl FnMut(f32),
    ) -> Result<Vec<f32>> {
        let mut state = vec![0f32; STATE_LEN];
        let mut input = vec![0f32; CONTEXT + FRAME];
        let sr = [SAMPLE_RATE as i64];
        let n = samples.len().div_ceil(FRAME);
        let mut probs = Vec::with_capacity(n);
        for (i, chunk) in samples.chunks(FRAME).enumerate() {
            // Contexto = últimas CONTEXT muestras del frame anterior (input[FRAME..]).
            input.copy_within(FRAME.., 0);
            input[CONTEXT..CONTEXT + chunk.len()].copy_from_slice(chunk);
            input[CONTEXT + chunk.len()..].fill(0.0);
            let out = self.session.run(ort::inputs![
                "input" => TensorRef::from_array_view(([1usize, CONTEXT + FRAME], input.as_slice()))?,
                "state" => TensorRef::from_array_view(([2usize, 1, 128], state.as_slice()))?,
                "sr" => TensorRef::from_array_view(([0usize; 0], &sr[..]))?,
            ])?;
            probs.push(out["output"].try_extract_tensor::<f32>()?.1[0]);
            state.copy_from_slice(out["stateN"].try_extract_tensor::<f32>()?.1);
            if i % 256 == 0 {
                progress(i as f32 / n as f32);
            }
        }
        progress(1.0);
        Ok(probs)
    }

    pub fn segments(
        &mut self,
        samples: &[f32],
        progress: impl FnMut(f32),
    ) -> Result<Vec<VadSegment>> {
        let probs = self.probabilities(samples, progress)?;
        Ok(split(&probs, samples.len(), &VadOptions::default())
            .into_iter()
            .map(|r| VadSegment {
                offset_sec: r.start as f64 / SAMPLE_RATE as f64,
                len_sec: r.len() as f64 / SAMPLE_RATE as f64,
                speaker: None,
            })
            .collect())
    }
}

/// Segmentos de voz (en muestras) a partir de las probabilidades por frame.
/// Histéresis como Silero: entra con `p >= threshold`, sale tras `min_silence`
/// por debajo de `threshold - 0.15`.
pub fn split(probs: &[f32], total: usize, o: &VadOptions) -> Vec<std::ops::Range<usize>> {
    let off = o.threshold - 0.15;
    let mut raw = Vec::new();
    let mut start = None;
    let mut silence_from = None;
    for (i, &p) in probs.iter().enumerate() {
        let t = i * FRAME;
        match start {
            None if p >= o.threshold => start = Some(t),
            None => {}
            Some(s) => {
                if p >= o.threshold {
                    silence_from = None;
                } else if p < off {
                    let e = *silence_from.get_or_insert(t);
                    if t + FRAME - e >= o.min_silence {
                        raw.push(s..e);
                        start = None;
                        silence_from = None;
                    }
                }
            }
        }
    }
    if let Some(s) = start {
        raw.push(s..total);
    }
    raw.retain(|r| r.len() >= o.min_speech);

    // Padding sin solapar vecinos: si el hueco es menor que 2·pad, se reparte a la mitad.
    let mut padded: Vec<std::ops::Range<usize>> = Vec::with_capacity(raw.len());
    for (i, r) in raw.iter().enumerate() {
        let lo = match i {
            0 => r.start.saturating_sub(o.pad),
            _ => r.start - o.pad.min((r.start - raw[i - 1].end) / 2),
        };
        let hi = match raw.get(i + 1) {
            Some(n) => r.end + o.pad.min((n.start - r.end) / 2),
            None => (r.end + o.pad).min(total),
        };
        padded.push(lo..hi);
    }

    // Tope de duración: corte en el frame menos probable de la ventana [split_from, max_len].
    let mut out = Vec::with_capacity(padded.len());
    for mut r in padded {
        while r.len() > o.max_len {
            let first = (r.start + o.split_from).div_ceil(FRAME);
            let last = (r.start + o.max_len) / FRAME;
            let cut = (first..last.min(probs.len()))
                .min_by(|&a, &b| probs[a].total_cmp(&probs[b]))
                .map_or(r.start + o.max_len, |f| f * FRAME);
            out.push(r.start..cut);
            r.start = cut;
        }
        out.push(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_joins_close_same_speaker_pieces() {
        let s = |offset_sec, len_sec, speaker| VadSegment { offset_sec, len_sec, speaker };
        let got = group(
            &[
                s(0.0, 2.0, Some(0)),
                s(3.0, 2.0, Some(0)), // hueco 1 s: se une → 0..5
                s(5.5, 2.0, Some(1)), // otro hablante
                s(11.0, 2.0, Some(1)), // hueco 3.5 s
                s(14.0, 24.0, Some(1)), // tramo 11..38 > 25 s
                s(40.0, 30.0, None), // ya más largo que el tope: solo
            ],
            25.0,
            3.0,
        );
        assert_eq!(
            got,
            [
                s(0.0, 5.0, Some(0)),
                s(5.5, 2.0, Some(1)),
                s(11.0, 2.0, Some(1)),
                s(14.0, 24.0, Some(1)),
                s(40.0, 30.0, None),
            ]
        );
    }

    /// Probabilidades por frame: `(frames, p)` concatenados.
    fn probs(parts: &[(usize, f32)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|&(n, p)| std::iter::repeat_n(p, n))
            .collect()
    }

    const F: usize = FRAME;

    #[test]
    fn offsets_are_exact_and_padded() {
        // 50 frames de silencio, 40 de voz, 30 de silencio, 20 de voz, 20 de silencio.
        let p = probs(&[(50, 0.0), (40, 0.9), (30, 0.0), (20, 0.9), (20, 0.0)]);
        let o = VadOptions::default();
        let segs = split(&p, p.len() * F, &o);
        assert_eq!(
            segs,
            vec![
                50 * F - o.pad..90 * F + o.pad,
                120 * F - o.pad..140 * F + o.pad
            ]
        );
    }

    #[test]
    fn short_silence_does_not_split_and_short_speech_is_dropped() {
        // 5 frames (160 ms) de silencio < 300 ms: un solo segmento.
        // 3 frames (96 ms) de voz < 250 ms: descartado.
        let p = probs(&[
            (10, 0.0),
            (20, 0.9),
            (5, 0.1),
            (20, 0.9),
            (30, 0.0),
            (3, 0.9),
            (30, 0.0),
        ]);
        let o = VadOptions {
            pad: 0,
            ..Default::default()
        };
        assert_eq!(split(&p, p.len() * F, &o), vec![10 * F..55 * F]);
    }

    #[test]
    fn hysteresis_keeps_speech_between_thresholds() {
        // 0.4 está entre 0.35 y 0.5: no cuenta como silencio.
        let p = probs(&[(10, 0.9), (40, 0.4), (10, 0.9), (20, 0.0)]);
        let o = VadOptions {
            pad: 0,
            ..Default::default()
        };
        assert_eq!(split(&p, p.len() * F, &o), vec![0..60 * F]);
    }

    #[test]
    fn close_neighbours_share_the_gap() {
        // Hueco de 10 frames (320 ms) menor que 2·pad (600 ms): se reparte a la mitad.
        let p = probs(&[(20, 0.9), (10, 0.0), (20, 0.9)]);
        let o = VadOptions {
            pad: 4800,
            ..Default::default()
        };
        assert_eq!(split(&p, p.len() * F, &o), vec![0..25 * F, 25 * F..50 * F]);
    }

    #[test]
    fn long_speech_splits_at_least_probable_frame_in_window() {
        let o = VadOptions {
            pad: 0,
            ..Default::default()
        };
        let sec = |s: f64| (s * 16_000.0 / F as f64) as usize; // frames
        // 60 s de voz continua con un valle en 20 s y otro (más profundo) en 10 s,
        // fuera de la ventana [15, 25]: debe cortar en 20 s.
        let mut p = vec![0.9f32; sec(60.0)];
        p[sec(10.0)] = 0.36;
        p[sec(20.0)] = 0.40;
        let segs = split(&p, p.len() * F, &o);
        assert_eq!(segs[0], 0..sec(20.0) * F);
        assert!(segs.iter().all(|r| r.len() <= o.max_len));
        // Contiguos y sin huecos: no se pierde audio al partir.
        assert!(segs.windows(2).all(|w| w[0].end == w[1].start));
        assert_eq!(segs.last().unwrap().end, p.len() * F);
    }

    #[test]
    fn segment_range_roundtrips() {
        let s = VadSegment {
            offset_sec: 1234.0 * F as f64 / 16_000.0,
            len_sec: 0.5,
            speaker: None,
        };
        assert_eq!(s.range(), 1234 * F..1234 * F + 8000);
    }

    /// Modelo real sobre voz de `say`: necesita red (primera vez) y macOS.
    /// `cargo test -p lira-pipeline -- --ignored`
    #[test]
    #[ignore]
    fn real_model_finds_speech_after_silence() {
        let dir = std::env::temp_dir().join(format!("lira-vad-say-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let say = |name: &str, text: &str| {
            let path = dir.join(name);
            let ok = std::process::Command::new("say")
                .args(["--data-format=LEF32@16000", "-o"])
                .arg(&path)
                .arg(text)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            let mut r = hound::WavReader::open(&path).unwrap();
            r.samples::<f32>().map(|s| s.unwrap()).collect::<Vec<_>>()
        };
        let a = say("a.wav", "Hola, esta es la primera frase de la prueba.");
        let b = say("b.wav", "Y esta es la segunda, después de un silencio.");
        let sr = SAMPLE_RATE as usize;
        let mut audio = vec![0f32; 2 * sr];
        audio.extend(&a);
        audio.extend(vec![0f32; 3 * sr]);
        let b_at = audio.len();
        audio.extend(&b);
        audio.extend(vec![0f32; sr]);

        let model = crate::models::ensure_model(crate::models::ModelId::SileroVad, |_, _, _| {})
            .unwrap()
            .join(crate::models::ModelId::SileroVad.main_file());
        let env = ort::init().build().unwrap();
        let mut vad = Vad::new(&model, &env).unwrap();
        let segs = vad.segments(&audio, |_| {}).unwrap();
        drop(vad);
        eprintln!("{segs:?}");
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert!((segs[0].offset_sec - 2.0).abs() < 0.3, "{segs:?}");
        assert!(
            (segs[1].offset_sec - b_at as f64 / sr as f64).abs() < 0.3,
            "{segs:?}"
        );
    }
}
