//! Una grabación de una sola pista con TinyASR. `tinyasr::Transcription` corta por pausas y
//! usa memoria constante, así que el WAV se lee por bloques: horas de audio caben en un móvil.
use crate::asr::tinyasr::{detect, load, text};
use crate::{Error, ProgressEvent, ProgressStage, Result, SAMPLE_RATE, Transcript, download_fraction};
use lira_core::{Segment, Source};
use std::path::Path;
use tinyasr::{DEFAULT_BEAM, Transcription, lid};

/// Hablante de todos los segmentos: no se separa quién habla.
pub const SPEAKER: &str = "Voz";

/// Bloque de lectura (10 s).
const BLOCK: usize = 10 * SAMPLE_RATE as usize;
/// Voz suficiente para detectar el idioma.
const DETECT_SPEECH: usize = 20 * SAMPLE_RATE as usize;

type Wav = hound::WavReader<std::io::BufReader<std::fs::File>>;

/// Transcribe un WAV mono de 16 bits a 16 kHz. `language`: `None` = se detecta.
pub fn transcribe(
    wav: &Path,
    language: Option<&str>,
    threads: usize,
    mut progress: impl FnMut(ProgressEvent),
) -> Result<Transcript> {
    let mut send = |stage, track, fraction| progress(ProgressEvent { stage, track, fraction });
    let mut reader = open(wav)?;
    let total = reader.duration();
    let (models, lid) = load(language.is_none(), threads, |_, done, total| {
        if let Some(f) = download_fraction(done, total) {
            send(ProgressStage::Download, None, f);
        }
    })?;
    let detected = match &lid {
        Some(m) => detect_language(&mut reader, m)?,
        None => None,
    };
    let lang = language.or(detected.as_deref()).unwrap_or("es");
    let mut t = Transcription::new(&models, lang, DEFAULT_BEAM)
        .map_err(|e| Error::Asr(format!("tinyasr: {e}")))?;
    let mut segments: Vec<Segment> = Vec::new();
    loop {
        let block = read(&mut reader, BLOCK)?;
        let last = block.is_empty();
        if last {
            t.finish();
        } else {
            t.push(&block);
        }
        for w in &mut t {
            if let (Some(a), Some(b)) = (w.first(), w.last()) {
                segments.push(Segment {
                    id: segments.len() as u32 + 1,
                    source: Source::Mic,
                    speaker: SPEAKER.into(),
                    start: a.start.into(),
                    end: b.end.into(),
                    text: text(&w),
                });
            }
        }
        if last {
            break;
        }
        let done = (t.duration() * SAMPLE_RATE as f32 / total.max(1) as f32).min(1.0);
        send(ProgressStage::Asr, Some(Source::Mic), done);
    }
    Ok(Transcript { segments, speakers: Vec::new() })
}

fn open(path: &Path) -> Result<Wav> {
    let r = hound::WavReader::open(path)?;
    let s = r.spec();
    if (s.channels, s.sample_rate, s.bits_per_sample) != (1, SAMPLE_RATE, 16) {
        return Err(Error::Audio(format!(
            "{}: se esperaba mono de 16 bits a 16 kHz, es {s:?}",
            path.display()
        )));
    }
    Ok(r)
}

/// Hasta `n` muestras; vacío al final del archivo.
fn read(r: &mut Wav, n: usize) -> Result<Vec<f32>> {
    let samples = r.samples::<i16>().take(n);
    Ok(samples.map(|s| s.map(|v| f32::from(v) / 32_768.0)).collect::<Result<_, _>>()?)
}

/// Idioma de la primera voz del archivo; deja el lector otra vez al principio.
fn detect_language(r: &mut Wav, lid: &lid::Model) -> Result<Option<String>> {
    let mut speech = Vec::new();
    while speech.len() < DETECT_SPEECH {
        let block = read(r, BLOCK)?;
        if block.is_empty() {
            break;
        }
        speech.extend(lid.speech(&block).unwrap_or_default());
    }
    r.seek(0)?;
    Ok(if speech.is_empty() { None } else { detect(lid, &speech) })
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;
    use crate::asr::tinyasr::tests::say;

    fn write(name: &str, samples: &[f32]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("lira-rec-{name}-{}.wav", std::process::id()));
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        samples.iter().for_each(|s| w.write_sample((s * 32_767.0) as i16).unwrap());
        w.finalize().unwrap();
        path
    }

    #[test]
    fn reads_in_blocks_until_the_end() {
        let path = write("blocks", &[0.5; 25]);
        let mut r = open(&path).unwrap();
        let sizes = [10, 10, 5, 0].map(|_| read(&mut r, 10).unwrap().len());
        assert_eq!(sizes, [10, 10, 5, 0]);
        std::fs::remove_file(path).ok();
    }

    /// Modelo real: silencio inicial, idioma detectado y tiempos en el eje del archivo.
    #[test]
    #[ignore]
    fn real_model_transcribes_recording() {
        for (voice, phrase, word) in [
            ("Mónica", "Buenos días a todos. Hoy revisamos el presupuesto del proyecto.", "presupuesto"),
            ("Samantha", "Good morning everyone. Today we review the project budget.", "budget"),
        ] {
            let mut audio = vec![0.0; 15 * SAMPLE_RATE as usize];
            audio.extend(say(voice, phrase));
            let path = write(word, &audio);
            let t = transcribe(&path, None, 4, |_| {}).unwrap();
            eprintln!("{:#?}", t.segments);
            let all: String = t.segments.iter().map(|s| s.text.to_lowercase()).collect();
            assert!(all.contains(word), "{all}");
            assert!(t.segments[0].start > 14.0);
            std::fs::remove_file(path).ok();
        }
    }
}
