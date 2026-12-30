//! Transcripción en vivo con TinyASR. Lee los WAV mientras la captura los escribe: el eje
//! de tiempo y las pausas ya vienen resueltos, el atraso se queda en disco y un fallo aquí
//! no toca la grabación. Es una vista previa: al detener, `run` repasa el audio entero.
//! `run_samples` hace lo mismo con una sola pista cuyas muestras entrega quien llama.
use crate::asr::tinyasr::{detect, load, text};
#[cfg(feature = "desktop")]
use crate::echo::EchoCanceller;
#[cfg(feature = "desktop")]
use crate::resample::Downsampler;
use crate::{Error, Result, SAMPLE_RATE, download_fraction};
use lira_core::Source;
#[cfg(feature = "desktop")]
use lira_core::paths::{MIC_WAV, SYSTEM_WAV};
#[cfg(feature = "desktop")]
use std::{
    fs::File,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use std::time::Instant;
use tinyasr::{Event, Models, Options, Session, lid};

/// Frecuencia de los WAV de la captura.
#[cfg(feature = "desktop")]
const WAV_RATE: usize = 48_000;
#[cfg(feature = "desktop")]
const POLL: Duration = Duration::from_millis(200);
/// Lectura máxima por pista y vuelta (2 s): al ponerse al día se alternan las pistas.
#[cfg(feature = "desktop")]
const MAX_READ: u64 = 2 * WAV_RATE as u64 * 4;
/// Para detectar el idioma: voz suficiente, o este audio con algo de voz.
const DETECT_SPEECH: usize = 4 * SAMPLE_RATE as usize;
const DETECT_MAX: usize = 20 * SAMPLE_RATE as usize;
const DETECT_EVERY: usize = 2 * SAMPLE_RATE as usize;

#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    Download(f32),
    /// Modelo cargado: a partir de aquí llega texto.
    Ready,
    /// Texto definitivo, tras lo anterior de esa pista.
    Commit(Source, String),
    /// Texto provisional: sustituye al anterior de esa pista.
    Partial(Source, String),
}

/// Transcribe las muestras de 16 kHz que dé `samples` (p. ej. un canal) hasta que se acaben.
/// `language`: `None` = se detecta.
pub fn run_samples(
    samples: impl IntoIterator<Item = Vec<f32>>,
    language: Option<&str>,
    mut on: impl FnMut(LiveEvent),
) -> Result<()> {
    let (models, lid) = load(language.is_none(), 2, |_, done, total| {
        if let Some(f) = download_fraction(done, total) {
            on(LiveEvent::Download(f));
        }
    })?;
    on(LiveEvent::Ready);
    let mut track = Track::new(Source::Mic, &models, language)?;
    for s in samples {
        track.push(&s, &models, lid.as_ref(), &mut on)?;
    }
    Ok(())
}

/// Transcribe `mic.wav` y `system.wav` de `dir` hasta que `stop` sea verdadero.
/// `language`: `None` = se detecta en cada pista.
#[cfg(feature = "desktop")]
pub fn run(
    dir: &Path,
    language: Option<&str>,
    stop: &AtomicBool,
    mut on: impl FnMut(LiveEvent),
) -> Result<()> {
    let mut progress = |_: &str, done, total| {
        if let Some(f) = download_fraction(done, total) {
            on(LiveEvent::Download(f));
        }
    };
    let (models, lid) = load(language.is_none(), 2, &mut progress)?;
    // Sin cancelador el texto sigue saliendo, solo que con el eco del altavoz.
    let off = |e: Error| eprintln!("texto en vivo sin cancelación de eco: {e}");
    let mut echo = EchoCanceller::load(&mut progress).map_err(off).ok();
    on(LiveEvent::Ready);
    let mut tracks = [
        (GrowingWav::new(dir.join(MIC_WAV))?, Track::new(Source::Mic, &models, language)?),
        (GrowingWav::new(dir.join(SYSTEM_WAV))?, Track::new(Source::System, &models, language)?),
    ];
    while !stop.load(Ordering::Relaxed) {
        let [(mic_wav, mic), (system_wav, system)] = &mut tracks;
        let (mut near, more_mic) = mic_wav.read()?;
        let (far, more_system) = system_wav.read()?;
        if let Some(e) = &mut echo {
            match e.push(&near, &far) {
                Ok(clean) => near = clean,
                Err(e) => {
                    off(e);
                    echo = None;
                }
            }
        }
        mic.push(&near, &models, lid.as_ref(), &mut on)?;
        system.push(&far, &models, lid.as_ref(), &mut on)?;
        if !more_mic && !more_system {
            std::thread::sleep(POLL);
        }
    }
    Ok(())
}

/// WAV mono f32 de 48 kHz que otro hilo está escribiendo, leído a 16 kHz.
#[cfg(feature = "desktop")]
struct GrowingWav {
    path: PathBuf,
    /// Archivo y posición de la siguiente muestra; `None` hasta que tenga cabecera.
    file: Option<(File, u64)>,
    down: Downsampler,
}

#[cfg(feature = "desktop")]
impl GrowingWav {
    fn new(path: PathBuf) -> Result<Self> {
        Ok(Self {
            path,
            file: None,
            down: Downsampler::new(WAV_RATE)?,
        })
    }

    /// Lo nuevo desde la última lectura, y si queda más por leer.
    fn read(&mut self) -> Result<(Vec<f32>, bool)> {
        let mut out = Vec::new();
        if self.file.is_none() {
            // El escritor tiene búfer: la cabecera tarda un poco en llegar al disco.
            self.file = File::open(&self.path)
                .and_then(|mut f| lira_core::wav::data_start(&mut f).map(|pos| (f, pos)))
                .ok();
        }
        let Some((file, pos)) = &mut self.file else {
            return Ok((out, false));
        };
        let new = file.metadata()?.len().saturating_sub(*pos) / 4 * 4;
        let mut bytes = vec![0u8; new.min(MAX_READ) as usize];
        file.read_exact_at(&mut bytes, *pos)?;
        *pos += bytes.len() as u64;
        let samples: Vec<f32> =
            (bytes.as_chunks::<4>().0.iter()).map(|c| f32::from_le_bytes(*c)).collect();
        self.down.push(&samples, &mut out)?;
        Ok((out, new > MAX_READ))
    }
}

enum State<'m> {
    /// Audio a la espera de tener voz para detectar el idioma, y cuánto había al mirar.
    Detecting(Vec<f32>, usize),
    Running(Box<Session<'m>>),
}

struct Track<'m> {
    source: Source,
    state: State<'m>,
}

fn session<'m>(models: &'m Models, lang: &str) -> Result<State<'m>> {
    let t0 = Instant::now();
    let opt = Options {
        clock: Some(Box::new(move || t0.elapsed().as_secs_f64())),
        low_cpu: true,
        ..Default::default()
    };
    Session::new(models, lang, opt)
        .map(|s| State::Running(Box::new(s)))
        .map_err(|e| Error::Asr(format!("tinyasr: {e}")))
}

impl<'m> Track<'m> {
    fn new(source: Source, models: &'m Models, lang: Option<&str>) -> Result<Self> {
        Ok(Self {
            source,
            state: match lang {
                Some(l) => session(models, l)?,
                None => State::Detecting(Vec::new(), 0),
            },
        })
    }

    fn push(
        &mut self,
        samples: &[f32],
        models: &'m Models,
        lid: Option<&lid::Model>,
        on: &mut impl FnMut(LiveEvent),
    ) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let mut backlog = Vec::new();
        if let State::Detecting(buf, checked) = &mut self.state {
            buf.extend_from_slice(samples);
            if buf.len() < *checked + DETECT_EVERY {
                return Ok(());
            }
            *checked = buf.len();
            let speech = lid.and_then(|m| m.speech(buf)).unwrap_or_default();
            if speech.is_empty() {
                // Silencio: solo se guarda el último segundo, por si ahí empieza una palabra.
                buf.drain(..buf.len() - SAMPLE_RATE as usize);
                *checked = buf.len();
                return Ok(());
            }
            if speech.len() < DETECT_SPEECH && buf.len() < DETECT_MAX {
                return Ok(());
            }
            backlog = std::mem::take(buf);
            let lang = lid.and_then(|m| detect(m, &speech));
            self.state = session(models, lang.as_deref().unwrap_or("es"))?;
        }
        let State::Running(s) = &mut self.state else {
            return Ok(());
        };
        let input = if backlog.is_empty() { samples } else { &backlog };
        for e in s.push(input) {
            match e {
                Event::Commit(w) if !w.is_empty() => on(LiveEvent::Commit(self.source, text(&w))),
                Event::Partial { mut open, tail } => {
                    open.extend(tail);
                    on(LiveEvent::Partial(self.source, text(&open)));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;
    use crate::resample::{resample_to_16k, tests::write_wav};
    use std::io::Write;

    #[test]
    fn growing_wav_reads_same_samples_as_the_finished_one() {
        let n = 48_000 * 5 + 77;
        let path = write_wav("full.wav", 48_000, (0..n).map(|i| (i as f32 * 0.05).sin() * 0.5));
        let want = resample_to_16k(&path, |_| {}).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let growing = path.with_file_name("growing.wav");
        let mut f = File::create(&growing).unwrap();
        let mut wav = GrowingWav::new(growing).unwrap();
        assert_eq!(wav.read().unwrap(), (vec![], false), "aún sin cabecera");
        let mut got = Vec::new();
        // Trozos que parten muestras por la mitad.
        for part in bytes.chunks(8_191) {
            f.write_all(part).unwrap();
            got.extend(wav.read().unwrap().0);
        }
        assert!(want.len() - got.len() < 1024, "{} de {}", got.len(), want.len());
        assert_eq!(got, want[..got.len()]);
    }

    /// Modelo real, con el idioma fijo y detectado.
    #[test]
    #[ignore]
    fn real_model_live() {
        let voice = crate::asr::tinyasr::tests::say(
            "Mónica",
            "Buenos días a todos. Hoy revisamos el presupuesto del proyecto con todo el equipo.",
        );
        for (name, lang) in [("fijo", Some("es")), ("auto", None)] {
            let dir = std::env::temp_dir().join(format!("lira-live-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            // 16 → 48 kHz repitiendo muestras, entre silencios.
            let audio = std::iter::repeat_n(0.0, 48_000)
                .chain(voice.iter().flat_map(|&s| [s; 3]))
                .chain(std::iter::repeat_n(0.0, 48_000 * 5));
            for wav in [MIC_WAV, SYSTEM_WAV] {
                let silent = wav == SYSTEM_WAV;
                let p = write_wav(
                    &format!("{name}-{wav}"),
                    48_000,
                    audio.clone().map(|s| if silent { 0.0 } else { s }),
                );
                std::fs::rename(p, dir.join(wav)).unwrap();
            }
            let stop = AtomicBool::new(false);
            let t0 = Instant::now();
            let mut done = String::new();
            std::thread::scope(|s| {
                s.spawn(|| {
                    while !stop.load(Ordering::Relaxed) && t0.elapsed().as_secs() < 90 {
                        std::thread::sleep(POLL);
                    }
                    stop.store(true, Ordering::Relaxed);
                });
                run(&dir, lang, &stop, |e| {
                    eprintln!("{:?} {e:?}", t0.elapsed());
                    if let LiveEvent::Commit(src, t) = e {
                        assert_eq!(src, Source::Mic);
                        done.push_str(&t);
                        if done.contains("equipo") {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                })
                .unwrap();
            });
            assert!(done.contains("presupuesto") && done.contains("equipo"), "{name}: {done}");
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}
