//! Transcripción por API (OpenAI, Groq y AssemblyAI). A diferencia del flujo local se
//! envía un solo audio mono con las dos pistas mezcladas y comprimido, para no subir ni
//! pagar dos. Quién habla en cada tramo se deduce del volumen de cada pista.
//! Lo que el proveedor ya devolvió queda en `Checkpoint`: tras un corte se sigue desde ahí.
use crate::diarize::SpeakerTurn;
use crate::models::{ModelId, ensure_model};
use crate::vad::{self, Vad, VadSegment};
use crate::{
    Cloud, Error, PipelineConfig, ProgressEvent, ProgressStage, Result, SAMPLE_RATE, Transcript,
    assign, download_fraction, resample, speakers_of,
};
use lira_core::paths::{MIC_WAV, SYSTEM_WAV};
use lira_core::{Segment, Source};
use parakeet_rs::ort;
use serde_json::{Map, Value, json};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use ureq::http::Response;
use ureq::unversioned::multipart::Form;

const OPENAI_MODEL: &str = "gpt-transcribe";
const GROQ_MODEL: &str = "whisper-large-v3-turbo";
const ASSEMBLYAI_MODEL: &str = "universal-2";

/// Ventana (s) en la que se mide el volumen de cada pista.
const WIN: f64 = 0.1;
/// Volumen (RMS) por debajo del cual una pista está en silencio: unos −50 dBFS.
const SILENCE: f32 = 0.003;
/// Cuánto más fuerte que el sistema debe sonar el micro para no tomarlo por eco del altavoz.
const MIC_OVER_SYSTEM: f32 = 2.0;
/// El plan gratuito de Groq admite 1.800 s de audio por hora y 25 MB por archivo: una
/// parte más larga se rechazaría siempre.
const MAX_PART: f64 = 25.0 * 60.0;
/// Tramo final de cada parte en el que se busca el punto más silencioso para cortar.
const CUT_SEARCH: f64 = 60.0;
/// `gpt-transcribe` no da tiempos: cada petición es un segmento, y esta es su duración máxima.
const OPENAI_MAX_LEN: f64 = 15.0;
/// Con esperas de 1 s a 60 s, unos 5 min: lo que dura un corte de red corriente.
const MAX_RETRIES: u32 = 10;
const MAX_BACKOFF: u32 = 60;
const MAX_RETRY_AFTER: u64 = 60;
/// Groq libera el cupo de audio cada hora: se espera en vez de fallar.
const GROQ_MAX_RETRY_AFTER: u64 = 3600;
const POLL_TIMEOUT: Duration = Duration::from_secs(3600);
const MAX_RESPONSE: u64 = 256 << 20;

pub(crate) fn run(
    dir: &Path,
    provider: Cloud,
    config: &PipelineConfig,
    key: &str,
    progress: &Sender<ProgressEvent>,
) -> Result<Transcript> {
    let send = |stage, track, fraction| {
        let _ = progress.send(ProgressEvent {
            stage,
            track,
            fraction,
        });
    };
    // El modelo de VAD, antes que nada: un fallo de red no desperdicia el remuestreo.
    let vad_model = match provider {
        Cloud::OpenAi => {
            let id = ModelId::SileroVad;
            let dir = ensure_model(id, |_, done, total| {
                if let Some(f) = download_fraction(done, total) {
                    send(ProgressStage::Download, None, f);
                }
            })?;
            Some(dir.join(id.main_file()))
        }
        _ => None,
    };
    // shortcut: las dos pistas enteras en memoria (~460 MB por hora), mezclar por bloques si pesa.
    let load = |src, name| {
        resample::resample_to_16k(&dir.join(name), |f| {
            send(ProgressStage::Resample, Some(src), f)
        })
    };
    let mic = load(Source::Mic, MIC_WAV)?;
    let system = load(Source::System, SYSTEM_WAV)?;
    let levels = Levels::new(&mic, &system);
    let mix = mix(mic, system);

    let mut client = Client::new(provider, key);
    let tx = progress.clone();
    client.on_wait = Box::new(move |waiting| {
        let stage = match (waiting, provider) {
            (true, _) => ProgressStage::Waiting,
            (false, Cloud::AssemblyAi) => ProgressStage::Cloud,
            // La siguiente parte ya informa de su avance.
            (false, _) => return,
        };
        let _ = tx.send(ProgressEvent {
            stage,
            track: None,
            fraction: 0.0,
        });
    });
    let lang = config.language.as_deref();
    let segments = match vad_model {
        Some(model) => {
            let env = ort::init().build()?;
            let speech =
                Vad::new(&model, &env)?.segments(&mix, |f| send(ProgressStage::Vad, None, f))?;
            openai(
                &client,
                dir,
                &mix,
                &speech_pieces(speech, &levels),
                lang,
                |f| send(ProgressStage::Asr, None, f),
            )?
        }
        None if provider == Cloud::Groq => groq(&client, dir, &mix, &levels, lang, |f| {
            send(ProgressStage::Asr, None, f)
        })?,
        None => {
            send(ProgressStage::Cloud, None, 0.0);
            assemblyai(&client, dir, &mix, &levels, lang)?
        }
    };
    Ok(finish(segments))
}

/// Ordena, numera desde 1 y reúne los hablantes.
fn finish(mut segments: Vec<Segment>) -> Transcript {
    segments.sort_by(|a, b| a.start.total_cmp(&b.start));
    for (i, s) in segments.iter_mut().enumerate() {
        s.id = i as u32 + 1;
    }
    Transcript {
        speakers: speakers_of(&segments),
        segments,
    }
}

fn segment(source: Source, speaker: &str, start: f64, end: f64, text: &str) -> Segment {
    Segment {
        id: 0,
        source,
        speaker: speaker.into(),
        start,
        end,
        text: text.trim().into(),
    }
}

/// Hablante cuando la API no diariza.
fn label(source: Source) -> &'static str {
    match source {
        Source::Mic => "Yo",
        Source::System => "Otros",
    }
}

// --- Audio ---

/// Volumen de cada pista por ventanas de `WIN` segundos.
struct Levels {
    mic: Vec<f32>,
    system: Vec<f32>,
}

impl Levels {
    fn new(mic: &[f32], system: &[f32]) -> Self {
        let rms = |s: &[f32]| {
            s.chunks((WIN * f64::from(SAMPLE_RATE)) as usize)
                .map(|w| (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt())
                .collect()
        };
        Self {
            mic: rms(mic),
            system: rms(system),
        }
    }

    fn at(&self, i: usize) -> (f32, f32) {
        let get = |v: &[f32]| v.get(i).copied().unwrap_or(0.0);
        (get(&self.mic), get(&self.system))
    }

    /// Ventanas de `[a, b)` (s) en las que domina el micro y en las que domina el sistema.
    /// No cuentan las que están en silencio en ambas pistas.
    fn votes(&self, a: f64, b: f64) -> (usize, usize) {
        let first = (a / WIN) as usize;
        let last = ((b / WIN).ceil() as usize).max(first + 1);
        let (mut mic, mut system) = (0, 0);
        for i in first..last.min(self.mic.len().max(self.system.len())) {
            let (m, s) = self.at(i);
            if m >= SILENCE && (s < SILENCE || m > s * MIC_OVER_SYSTEM) {
                mic += 1;
            } else if s >= SILENCE {
                system += 1;
            }
        }
        (mic, system)
    }

    /// Pista que domina en `[a, b)`, o `None` si no suena ninguna.
    fn source(&self, a: f64, b: f64) -> Option<Source> {
        match self.votes(a, b) {
            (0, 0) => None,
            (m, s) if m > s => Some(Source::Mic),
            _ => Some(Source::System),
        }
    }
}

/// Media de las dos pistas (así no satura); la más corta se completa con silencio.
fn mix(mic: Vec<f32>, system: Vec<f32>) -> Vec<f32> {
    let (mut long, short) = if mic.len() >= system.len() {
        (mic, system)
    } else {
        (system, mic)
    };
    for (i, x) in long.iter_mut().enumerate() {
        *x = (*x + short.get(i).copied().unwrap_or(0.0)) / 2.0;
    }
    long
}

/// Muestras de `[a, b)` (s), recortadas a la pista.
fn slice(samples: &[f32], a: f64, b: f64) -> &[f32] {
    let at = |t: f64| ((t * f64::from(SAMPLE_RATE)).round() as usize).min(samples.len());
    &samples[at(a)..at(b)]
}

/// Archivo temporal, borrado al soltarlo.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// AAC mono a 64 kbps con el `afconvert` de macOS: no escribe MP3 ni Ogg, y a 16 kHz el
/// AAC no llega a 64 kbps, de ahí los 24 kHz.
fn encode(dir: &Path, samples: &[f32]) -> Result<TempFile> {
    let wav = TempFile(dir.join("upload.wav"));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&wav.0, spec)?;
    for s in samples {
        w.write_sample((s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)?;
    }
    w.finalize()?;
    let out = TempFile(dir.join("upload.m4a"));
    let r = Command::new("/usr/bin/afconvert")
        .args(["-f", "m4af", "-d", "aac@24000", "-b", "64000"])
        .args([&wav.0, &out.0])
        .output()?;
    if !r.status.success() {
        return Err(Error::Audio(format!(
            "afconvert: {}",
            String::from_utf8_lossy(&r.stderr).trim()
        )));
    }
    Ok(out)
}

// --- Reanudación ---

const CHECKPOINT: &str = "cloud.json";

/// Borra lo guardado para reanudar. Solo cuando la transcripción ya está a salvo.
pub(crate) fn clear_checkpoint(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(CHECKPOINT));
}

/// Respuestas del proveedor ya recibidas, en la carpeta de la reunión. Las claves llevan
/// proveedor, modelo e idioma: cambiar de motor no mezcla resultados.
struct Checkpoint {
    path: PathBuf,
    prefix: String,
    entries: Map<String, Value>,
}

impl Checkpoint {
    /// Un archivo ausente o dañado equivale a empezar de cero.
    fn open(dir: &Path, provider: Cloud, model: &str, lang: Option<&str>) -> Self {
        let path = dir.join(CHECKPOINT);
        let entries = (std::fs::read(&path).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            prefix: format!("{}|{model}|{}|", provider.id(), lang.unwrap_or("auto")),
            entries,
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(&format!("{}{key}", self.prefix))
    }

    fn put(&mut self, key: &str, value: Value) -> Result<()> {
        self.entries.insert(format!("{}{key}", self.prefix), value);
        self.save()
    }

    fn forget(&mut self, keys: &[&str]) -> Result<()> {
        for k in keys {
            self.entries.remove(&format!("{}{k}", self.prefix));
        }
        self.save()
    }

    /// Resultado del tramo `[a, b)`: el guardado o, si no hay, el de `f`.
    fn span(&mut self, a: f64, b: f64, f: impl FnOnce() -> Result<Value>) -> Result<Value> {
        let key = format!("{:.0}-{:.0}", a * 1000.0, b * 1000.0);
        if let Some(v) = self.get(&key) {
            return Ok(v.clone());
        }
        let v = f()?;
        self.put(&key, v.clone())?;
        Ok(v)
    }

    /// Escribe aparte y renombra: un cierre a medias no daña lo anterior.
    fn save(&self) -> Result<()> {
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, Value::Object(self.entries.clone()).to_string())?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

// --- HTTP ---

struct Client {
    agent: ureq::Agent,
    auth: String,
    base: String,
    /// Unidad de las esperas entre reintentos y sondeos.
    tick: Duration,
    /// Espera máxima (s) que se acepta de un `retry-after`.
    max_wait: u64,
    /// `true` al empezar a esperar por un fallo recuperable y `false` al recuperarse.
    on_wait: Box<dyn Fn(bool)>,
}

impl Client {
    fn new(provider: Cloud, key: &str) -> Self {
        let (base, auth) = match provider {
            Cloud::OpenAi => ("https://api.openai.com/v1", format!("Bearer {key}")),
            Cloud::Groq => ("https://api.groq.com/openai/v1", format!("Bearer {key}")),
            Cloud::AssemblyAi => ("https://api.assemblyai.com/v2", key.to_string()),
        };
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            // Los errores se leen del cuerpo, donde el proveedor explica qué pasó.
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            // Sin tope total: una subida larga por una red lenta es válida mientras avance.
            .timeout_per_write(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(300)))
            .build()
            .new_agent();
        Self {
            agent,
            auth,
            base: base.into(),
            tick: Duration::from_secs(1),
            max_wait: match provider {
                Cloud::Groq => GROQ_MAX_RETRY_AFTER,
                _ => MAX_RETRY_AFTER,
            },
            on_wait: Box::new(|_| {}),
        }
    }

    /// `POST` de un cuerpo que se vuelve a crear en cada reintento.
    fn post<B: ureq::AsSendBody>(
        &self,
        path: &str,
        content_type: Option<&str>,
        body: impl Fn() -> Result<B>,
    ) -> Result<Value> {
        self.retry(|| {
            let mut req = (self.agent.post(format!("{}{path}", self.base)))
                .header("authorization", &self.auth);
            if let Some(t) = content_type {
                req = req.header("content-type", t);
            }
            Ok(req.send(body()?))
        })
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.retry(|| {
            Ok((self.agent.get(format!("{}{path}", self.base)))
                .header("authorization", &self.auth)
                .call())
        })
    }

    /// Repite ante fallos de red, 429 y 5xx, con espera exponencial o la que pida el proveedor.
    fn retry(
        &self,
        call: impl Fn() -> Result<Result<Response<ureq::Body>, ureq::Error>>,
    ) -> Result<Value> {
        let mut attempt = 0;
        loop {
            let (wait, err) = match call()?.and_then(read) {
                Ok((status, _, body)) if (200..300).contains(&status) => {
                    if attempt > 0 {
                        (self.on_wait)(false);
                    }
                    return serde_json::from_str(&body)
                        .map_err(|e| Error::Cloud(format!("respuesta no válida: {e}")));
                }
                Ok((status, retry_after, body)) => (
                    // Sin saldo en OpenAI también es un 429, pero esperar no lo arregla.
                    retry_wait(status, retry_after, attempt, self.max_wait)
                        .filter(|_| !body.contains("insufficient_quota")),
                    status_error(status, &body),
                ),
                Err(e) => (
                    Some(backoff(attempt)),
                    Error::Cloud(format!("error de red: {e}")),
                ),
            };
            match wait {
                Some(w) if attempt < MAX_RETRIES => {
                    (self.on_wait)(true);
                    std::thread::sleep(self.tick * w);
                }
                _ => return Err(err),
            }
            attempt += 1;
        }
    }
}

/// Estado, `retry-after` en segundos y cuerpo.
fn read(mut r: Response<ureq::Body>) -> Result<(u16, Option<u64>, String), ureq::Error> {
    let retry_after = (r.headers().get("retry-after"))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|s| s.max(0.0).ceil() as u64);
    let body = (r.body_mut().with_config())
        .limit(MAX_RESPONSE)
        .read_to_string()?;
    Ok((r.status().as_u16(), retry_after, body))
}

/// 1 s, 2 s, 4 s… hasta `MAX_BACKOFF`.
fn backoff(attempt: u32) -> u32 {
    (1 << attempt.min(16)).min(MAX_BACKOFF)
}

/// Segundos de espera antes de reintentar, o `None` si no merece la pena.
fn retry_wait(status: u16, retry_after: Option<u64>, attempt: u32, max: u64) -> Option<u32> {
    match (status, retry_after) {
        (429 | 500..=599, Some(s)) => (s <= max).then_some(s as u32),
        (429 | 500..=599, None) => Some(backoff(attempt)),
        _ => None,
    }
}

fn status_error(status: u16, body: &str) -> Error {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    // OpenAI y Groq: `{"error": {"message"}}`. AssemblyAI: `{"error": "…"}`.
    let msg = (v["error"]["message"].as_str())
        .or(v["error"].as_str())
        .unwrap_or("sin más detalle");
    match status {
        401 | 403 => Error::Cloud(format!("el proveedor rechazó la clave: {msg}")),
        429 => Error::Cloud(format!("límite del proveedor alcanzado: {msg}")),
        400..=499 => Error::Rejected(format!("error del proveedor (HTTP {status}): {msg}")),
        _ => Error::Cloud(format!("error del proveedor (HTTP {status}): {msg}")),
    }
}

/// Sube un trozo de audio al endpoint que comparten OpenAI y Groq.
fn transcribe(
    client: &Client,
    dir: &Path,
    samples: &[f32],
    fields: &[(&str, &str)],
) -> Result<Value> {
    let audio = encode(dir, samples)?;
    client.post("/audio/transcriptions", None, || {
        let form = Form::new().file("file", &audio.0)?;
        Ok(fields.iter().fold(form, |f, (k, v)| f.text(k, v)))
    })
}

// --- OpenAI ---

/// Parte la voz donde cambia la pista que domina y agrupa los trozos seguidos de la misma.
/// `speaker` sale como `Some(0)` = micro, `Some(1)` = sistema.
fn speech_pieces(speech: Vec<VadSegment>, levels: &Levels) -> Vec<VadSegment> {
    const STEP: f64 = 0.5;
    let id = |s| (s == Source::System) as u16;
    let mut turns: Vec<SpeakerTurn> = Vec::new();
    let total = levels.mic.len().max(levels.system.len()) as f64 * WIN;
    for i in 0..(total / STEP).ceil() as usize {
        let (start, end) = (i as f64 * STEP, (i + 1) as f64 * STEP);
        let Some(source) = levels.source(start, end) else {
            continue;
        };
        match turns.last_mut() {
            Some(t) if t.speaker == id(source) => t.end = end,
            _ => turns.push(SpeakerTurn {
                start,
                end,
                speaker: id(source),
            }),
        }
    }
    let mut pieces = assign::assign(speech, &turns);
    for p in &mut pieces {
        // `assign` renumera por orden de aparición: se vuelve a mirar el volumen.
        let source = levels.source(p.offset_sec, p.offset_sec + p.len_sec);
        p.speaker = Some(id(source.unwrap_or(Source::System)));
    }
    vad::group(&pieces, OPENAI_MAX_LEN, 1.0)
}

// shortcut: una petición tras otra, paralelizar si las reuniones largas tardan demasiado.
fn openai(
    client: &Client,
    dir: &Path,
    mix: &[f32],
    pieces: &[VadSegment],
    lang: Option<&str>,
    progress: impl Fn(f32),
) -> Result<Vec<Segment>> {
    let mut fields = vec![("model", OPENAI_MODEL), ("response_format", "json")];
    fields.extend(lang.map(|l| ("languages[]", l)));
    let mut saved = Checkpoint::open(dir, Cloud::OpenAi, OPENAI_MODEL, lang);
    let mut out = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        progress(i as f32 / pieces.len() as f32);
        let (a, b) = (p.offset_sec, p.offset_sec + p.len_sec);
        let r = saved.span(a, b, || {
            let mut r = transcribe(client, dir, slice(mix, a, b), &fields)?;
            match r["text"].take() {
                text @ Value::String(_) => Ok(text),
                _ => Err(Error::Cloud("respuesta de OpenAI sin texto".into())),
            }
        })?;
        let text = r.as_str().unwrap_or_default();
        if !text.trim().is_empty() {
            let source = if p.speaker == Some(0) {
                Source::Mic
            } else {
                Source::System
            };
            out.push(segment(source, label(source), a, b, text));
        }
    }
    Ok(out)
}

// --- Groq ---

/// Partes de hasta `MAX_PART` segundos, cortadas en el punto más silencioso del final.
fn parts(levels: &Levels, total: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut start = 0.0;
    while total - start > MAX_PART {
        let last = ((start + MAX_PART) / WIN) as usize;
        let loud = |i: &usize| {
            let (m, s) = levels.at(*i);
            m + s
        };
        let quiet = (last - (CUT_SEARCH / WIN) as usize..last)
            .min_by(|a, b| loud(a).total_cmp(&loud(b)))
            .unwrap_or(last);
        let cut = (quiet as f64 + 0.5) * WIN;
        out.push((start, cut));
        start = cut;
    }
    out.push((start, total));
    out
}

fn groq(
    client: &Client,
    dir: &Path,
    mix: &[f32],
    levels: &Levels,
    lang: Option<&str>,
    progress: impl Fn(f32),
) -> Result<Vec<Segment>> {
    let mut fields = vec![("model", GROQ_MODEL), ("response_format", "verbose_json")];
    fields.extend(lang.map(|l| ("language", l)));
    let mut saved = Checkpoint::open(dir, Cloud::Groq, GROQ_MODEL, lang);
    let parts = parts(levels, mix.len() as f64 / f64::from(SAMPLE_RATE));
    let mut out = Vec::new();
    for (i, &(a, b)) in parts.iter().enumerate() {
        progress(i as f32 / parts.len() as f32);
        let r = saved.span(a, b, || {
            let mut r = transcribe(client, dir, slice(mix, a, b), &fields)?;
            match r["segments"].take() {
                segs @ Value::Array(_) => Ok(segs),
                _ => Err(Error::Cloud("respuesta de Groq sin segmentos".into())),
            }
        })?;
        out.extend(groq_segments(&r, a, b, levels));
    }
    Ok(out)
}

/// Segmentos de una parte `[a, b)` llevados al eje de la reunión.
fn groq_segments(segs: &Value, a: f64, b: f64, levels: &Levels) -> Vec<Segment> {
    (segs.as_array().into_iter().flatten())
        .filter_map(|s| {
            let start = (a + s["start"].as_f64()?).min(b);
            let end = (a + s["end"].as_f64()?).clamp(start, b);
            let text = s["text"].as_str().filter(|t| !t.trim().is_empty())?;
            // Texto donde no suena nada: Whisper alucina en los silencios.
            let source = levels.source(start, end)?;
            Some(segment(source, label(source), start, end, text))
        })
        .collect()
}

// --- AssemblyAI ---

fn assemblyai(
    client: &Client,
    dir: &Path,
    mix: &[f32],
    levels: &Levels,
    lang: Option<&str>,
) -> Result<Vec<Segment>> {
    let mut saved = Checkpoint::open(dir, Cloud::AssemblyAi, ASSEMBLYAI_MODEL, lang);
    if saved.get("result").is_none() {
        match assemblyai_result(client, dir, mix, lang, &mut saved) {
            Ok(r) => saved.put("result", json!({ "utterances": r["utterances"] }))?,
            Err(e) => {
                // Rechazado (o ya no existe): reanudarlo fallaría siempre. Con cualquier otro
                // error el trabajo sigue vivo y el próximo intento lo retoma.
                if matches!(e, Error::Rejected(_)) {
                    delete_transcript(client, &mut saved)?;
                }
                return Err(e);
            }
        }
    }
    // Con el resultado ya en disco, que el audio y el texto no se queden en su servidor.
    delete_transcript(client, &mut saved)?;
    Ok(assemblyai_segments(
        saved.get("result").unwrap_or(&Value::Null),
        levels,
    ))
}

/// Retoma el trabajo guardado o, si no hay, sube el audio y lo encarga. Espera al resultado.
fn assemblyai_result(
    client: &Client,
    dir: &Path,
    mix: &[f32],
    lang: Option<&str>,
    saved: &mut Checkpoint,
) -> Result<Value> {
    let missing = |what: &str| Error::Cloud(format!("respuesta de AssemblyAI sin {what}"));
    if saved.get("id").is_none() {
        if saved.get("upload").is_none() {
            let audio = encode(dir, mix)?;
            let up = client.post("/upload", Some("application/octet-stream"), || {
                Ok(File::open(&audio.0)?)
            })?;
            let url = up["upload_url"].as_str().ok_or_else(|| missing("URL"))?;
            saved.put("upload", url.into())?;
        }
        let mut body = json!({
            "audio_url": saved.get("upload"),
            "speech_models": [ASSEMBLYAI_MODEL],
            "speaker_labels": true,
        });
        match lang {
            Some(l) => body["language_code"] = l.into(),
            None => body["language_detection"] = true.into(),
        }
        let body = body.to_string();
        let job = client.post(
            "/transcript",
            Some("application/json"),
            || Ok(body.as_str()),
        )?;
        let id = job["id"].as_str().ok_or_else(|| missing("id"))?;
        saved.put("id", id.into())?;
    }
    let id = saved.get("id").and_then(Value::as_str).unwrap_or_default();
    wait_transcript(client, &format!("/transcript/{id}"))
}

/// Borra el trabajo remoto, si lo hay, y lo olvida junto con la subida.
fn delete_transcript(client: &Client, saved: &mut Checkpoint) -> Result<()> {
    if let Some(id) = saved.get("id").and_then(Value::as_str) {
        let deleted = client.retry(|| {
            Ok((client
                .agent
                .delete(format!("{}/transcript/{id}", client.base)))
            .header("authorization", &client.auth)
            .call())
        });
        if let Err(e) = deleted {
            eprintln!("aviso: no se pudo borrar la transcripción {id} de AssemblyAI: {e}");
        }
    }
    saved.forget(&["id", "upload"])
}

fn wait_transcript(client: &Client, path: &str) -> Result<Value> {
    let t0 = Instant::now();
    loop {
        let r = client.get(path)?;
        match r["status"].as_str() {
            Some("completed") => return Ok(r),
            Some("error") => {
                let msg = r["error"].as_str().unwrap_or("sin más detalle");
                return Err(Error::Rejected(format!("AssemblyAI: {msg}")));
            }
            _ if t0.elapsed() > POLL_TIMEOUT => {
                return Err(Error::Cloud("AssemblyAI no terminó en una hora".into()));
            }
            _ => std::thread::sleep(client.tick * 3),
        }
    }
}

/// Las voces que suenan sobre todo en el micro son «Yo»; el resto, `Persona N` por orden
/// de aparición. Cada intervención se parte por frases, para que las citas sean precisas.
fn assemblyai_segments(r: &Value, levels: &Levels) -> Vec<Segment> {
    let mut voices: Vec<(&str, usize, usize)> = Vec::new();
    let mut found = Vec::new();
    for u in r["utterances"].as_array().into_iter().flatten() {
        let voice = u["speaker"].as_str().unwrap_or_default();
        for (a, b, text) in sentences(u) {
            let (m, s) = levels.votes(a, b);
            match voices.iter_mut().find(|v| v.0 == voice) {
                Some(v) => (v.1, v.2) = (v.1 + m, v.2 + s),
                None => voices.push((voice, m, s)),
            }
            found.push((voice, a, b, text));
        }
    }
    let mut n = 0;
    let names: Vec<(&str, Source, String)> = voices
        .into_iter()
        .map(|(voice, m, s)| {
            if m > s {
                return (voice, Source::Mic, label(Source::Mic).into());
            }
            n += 1;
            (voice, Source::System, format!("Persona {n}"))
        })
        .collect();
    found
        .into_iter()
        .filter_map(|(voice, a, b, text)| {
            let (_, source, name) = names.iter().find(|x| x.0 == voice)?;
            Some(segment(*source, name, a, b, &text))
        })
        .collect()
}

/// Frases `(inicio, fin, texto)` en segundos; la API da milisegundos.
fn sentences(utterance: &Value) -> Vec<(f64, f64, String)> {
    let item = |v: &Value| {
        let sec = |k: &str| v[k].as_f64().map(|ms| ms / 1000.0);
        Some((sec("start")?, sec("end")?, v["text"].as_str()?.to_string()))
    };
    let words: Vec<_> = (utterance["words"].as_array().into_iter().flatten())
        .filter_map(item)
        .collect();
    if words.is_empty() {
        return item(utterance).into_iter().collect();
    }
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    let mut open = false;
    for (a, b, w) in words {
        let ends = w.ends_with(['.', '?', '!', '…']);
        match out.last_mut() {
            Some(s) if open => {
                s.1 = b;
                s.2 = format!("{} {w}", s.2);
            }
            _ => out.push((a, b, w)),
        }
        open = !ends;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Volúmenes por tramos de `(segundos, micro, sistema)`.
    fn levels(spans: &[(f64, f32, f32)]) -> Levels {
        let mut l = Levels {
            mic: vec![],
            system: vec![],
        };
        for &(secs, m, s) in spans {
            let n = (secs / WIN).round() as usize;
            l.mic.extend(vec![m; n]);
            l.system.extend(vec![s; n]);
        }
        l
    }

    fn brief(segs: &[Segment]) -> Vec<(&str, f64, f64, &str)> {
        (segs.iter())
            .map(|s| (s.speaker.as_str(), s.start, s.end, s.text.as_str()))
            .collect()
    }

    #[test]
    fn source_from_levels() {
        let l = levels(&[
            (1.0, 0.1, 0.0),   // solo yo
            (1.0, 0.06, 0.1),  // el sistema y su eco en el micro
            (1.0, 0.3, 0.1),   // hablo por encima
            (1.0, 0.001, 0.0), // ruido de fondo
        ]);
        assert_eq!(l.source(0.0, 1.0), Some(Source::Mic));
        assert_eq!(l.source(1.0, 2.0), Some(Source::System));
        assert_eq!(l.source(2.0, 3.0), Some(Source::Mic));
        assert_eq!(l.source(3.0, 4.0), None);
        assert_eq!(l.source(50.0, 51.0), None, "fuera de la pista");
    }

    #[test]
    fn mix_pads_the_short_track() {
        assert_eq!(mix(vec![1.0], vec![1.0, 0.5]), [1.0, 0.25]);
        assert_eq!(mix(vec![1.0, 0.5], vec![-1.0]), [0.0, 0.25]);
    }

    #[test]
    fn speech_splits_where_the_track_changes() {
        // Un solo tramo de voz: 4 s míos, 4 s del sistema y 4 s míos.
        let l = levels(&[(4.0, 0.1, 0.0), (4.0, 0.0, 0.1), (4.0, 0.1, 0.0)]);
        let speech = vec![VadSegment {
            offset_sec: 0.0,
            len_sec: 12.0,
            speaker: None,
        }];
        let got: Vec<_> = (speech_pieces(speech, &l).iter())
            .map(|p| (p.offset_sec, p.len_sec, p.speaker))
            .collect();
        assert_eq!(
            got,
            [
                (0.0, 4.0, Some(0)),
                (4.0, 4.0, Some(1)),
                (8.0, 4.0, Some(0))
            ]
        );
    }

    #[test]
    fn long_audio_is_cut_in_silence() {
        assert_eq!(parts(&levels(&[(60.0, 0.1, 0.1)]), 60.0), [(0.0, 60.0)]);
        // Silencio de 1 s en el minuto 24:30.
        let l = levels(&[(1470.0, 0.1, 0.1), (1.0, 0.0, 0.0), (1000.0, 0.1, 0.1)]);
        let p = parts(&l, 2471.0);
        assert_eq!(p.len(), 2);
        assert!(p[0].1 >= 1470.0 && p[0].1 <= 1471.0, "{p:?}");
        assert_eq!((p[1].0, p[1].1), (p[0].1, 2471.0));
    }

    #[test]
    fn groq_moves_to_meeting_axis_and_drops_silence() {
        let l = levels(&[
            (100.0, 0.0, 0.0),
            (2.0, 0.1, 0.0),
            (2.0, 0.0, 0.1),
            (6.0, 0.0, 0.0),
        ]);
        let r = json!([
            { "id": 0, "start": 0.0, "end": 2.0, "text": " Hola." },
            { "id": 1, "start": 2.0, "end": 4.0, "text": " ¿Qué tal?" },
            { "id": 2, "start": 6.0, "end": 9.0, "text": " Gracias por ver el video." }
        ]);
        let got = groq_segments(&r, 100.0, 110.0, &l);
        assert_eq!(
            brief(&got),
            [
                ("Yo", 100.0, 102.0, "Hola."),
                ("Otros", 102.0, 104.0, "¿Qué tal?")
            ]
        );
        let t = finish(got);
        assert_eq!(t.segments[1].id, 2);
        assert_eq!(t.speakers.len(), 1, "«Yo» no es un hablante renombrable");
        assert_eq!(t.speakers[0].label, "Otros");
    }

    fn utterances() -> Value {
        let w = |t: &str, a: u32, b: u32| json!({ "text": t, "start": a, "end": b });
        json!({ "status": "completed", "utterances": [
            { "speaker": "A", "text": "Hola a todos. Empezamos.", "start": 0, "end": 2000, "words": [
                w("Hola", 0, 400), w("a", 400, 500), w("todos.", 500, 1000), w("Empezamos.", 1200, 2000)
            ]},
            { "speaker": "B", "text": "Vale.", "start": 2000, "end": 3000, "words": [w("Vale.", 2000, 3000)] },
            { "speaker": "C", "text": "Sin palabras", "start": 3000, "end": 4000 }
        ]})
    }

    #[test]
    fn assemblyai_names_voices_and_splits_sentences() {
        let l = levels(&[(2.0, 0.0, 0.1), (1.0, 0.1, 0.0), (1.0, 0.0, 0.1)]);
        assert_eq!(
            brief(&assemblyai_segments(&utterances(), &l)),
            [
                ("Persona 1", 0.0, 1.0, "Hola a todos."),
                ("Persona 1", 1.2, 2.0, "Empezamos."),
                ("Yo", 2.0, 3.0, "Vale."),
                ("Persona 2", 3.0, 4.0, "Sin palabras"),
            ]
        );
        assert!(assemblyai_segments(&json!({ "utterances": null }), &l).is_empty());
    }

    #[test]
    fn retries_only_what_can_recover() {
        assert_eq!(retry_wait(429, Some(7), 0, 60), Some(7));
        assert_eq!(
            retry_wait(429, Some(600), 0, 60),
            None,
            "espera demasiado larga"
        );
        assert_eq!(
            retry_wait(429, Some(600), 0, 3600),
            Some(600),
            "cupo por hora de Groq"
        );
        assert_eq!(retry_wait(503, None, 2, 60), Some(4));
        assert_eq!(retry_wait(401, None, 0, 60), None);
        assert_eq!(retry_wait(400, Some(1), 0, 60), None);
        let msg = |s, b| status_error(s, b).to_string();
        assert!(msg(401, r#"{"error":{"message":"bad key"}}"#).ends_with("clave: bad key"));
        assert!(msg(400, r#"{"error":"no soportado"}"#).ends_with("no soportado"));
        assert!(msg(502, "<html>").contains("502"));
    }

    /// Servidor que da una respuesta por conexión y guarda las peticiones completas.
    fn serve(replies: Vec<(u16, Value)>) -> (Client, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = Client::new(Cloud::Groq, "clave");
        client.base = format!("http://{}", listener.local_addr().unwrap());
        client.tick = Duration::from_millis(1);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (status, reply) in replies {
                let (mut c, _) = listener.accept().unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n = c.read(&mut buf).unwrap();
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_lowercase();
                    let Some(head) = text.split_once("\r\n\r\n").map(|(h, _)| h.to_string()) else {
                        assert!(n > 0, "petición cortada");
                        continue;
                    };
                    let body = req.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let done = match head.split_once("content-length: ") {
                        Some((_, l)) => {
                            let len: usize = l.lines().next().unwrap().trim().parse().unwrap();
                            req.len() - body >= len
                        }
                        None => !head.contains("chunked") || req.ends_with(b"0\r\n\r\n"),
                    };
                    if done {
                        break;
                    }
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&req).into_owned());
                let reply = reply.to_string();
                write!(
                    c,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        (client, seen)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lira-cloud-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn groq_uploads_one_m4a_and_retries() {
        let ok = json!({ "segments": [{ "start": 0.0, "end": 1.0, "text": "Hola" }] });
        let (client, seen) = serve(vec![(503, json!({})), (200, ok)]);
        let dir = temp_dir("groq");
        let l = levels(&[(1.0, 0.1, 0.0)]);
        let got = groq(&client, &dir, &[0.1; 16_000], &l, Some("es"), |_| {}).unwrap();
        assert_eq!(brief(&got), [("Yo", 0.0, 1.0, "Hola")]);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for want in [
            "/audio/transcriptions",
            "Bearer clave",
            "upload.m4a",
            "ftyp",
            "verbose_json",
            "\"language\"",
        ] {
            assert!(seen[1].contains(want), "falta {want}");
        }
        let files: Vec<_> = (std::fs::read_dir(&dir).unwrap())
            .map(|f| f.unwrap().file_name())
            .collect();
        assert_eq!(files, [CHECKPOINT], "sin temporales de audio");
        clear_checkpoint(&dir);
        assert!(!dir.join(CHECKPOINT).exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn openai_sends_one_request_per_piece() {
        let (client, seen) = serve(vec![
            (200, json!({ "text": "Hola." })),
            (200, json!({ "text": " " })),
        ]);
        let dir = temp_dir("openai");
        let piece = |offset_sec, speaker| VadSegment {
            offset_sec,
            len_sec: 1.0,
            speaker: Some(speaker),
        };
        let pieces = [piece(0.0, 1), piece(1.0, 0)];
        let got = openai(&client, &dir, &[0.1; 32_000], &pieces, Some("es"), |_| {}).unwrap();
        assert_eq!(brief(&got), [("Otros", 0.0, 1.0, "Hola.")]);
        assert!(seen.lock().unwrap()[0].contains("languages[]"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn groq_and_openai_resume_at_the_failed_part() {
        let dir = temp_dir("resume");
        let denied = || (401, json!({ "error": { "message": "x" } }));
        let piece = |offset_sec| VadSegment {
            offset_sec,
            len_sec: 1.0,
            speaker: Some(1),
        };
        let pieces = [piece(0.0), piece(1.0)];
        let mix = [0.1; 32_000];
        let run = |replies, lang| {
            let (client, seen) = serve(replies);
            let r = openai(&client, &dir, &mix, &pieces, lang, |_| {});
            let n = seen.lock().unwrap().len();
            (r, n)
        };
        let text = |t: &str| (200, json!({ "text": t }));
        let (r, n) = run(vec![text("Uno."), denied()], None);
        assert!(r.is_err() && n == 2);
        let (r, n) = run(vec![text("Dos.")], None);
        assert_eq!(n, 1, "solo el tramo que faltaba");
        assert_eq!(
            brief(&r.unwrap()),
            [("Otros", 0.0, 1.0, "Uno."), ("Otros", 1.0, 2.0, "Dos.")]
        );
        let (_, n) = run(vec![text("One."), text("Two.")], Some("en"));
        assert_eq!(n, 2, "otro idioma no reutiliza lo anterior");

        // Groq en la misma carpeta: dos partes, la segunda falla la primera vez.
        let secs = MAX_PART + 10.0;
        let l = levels(&[(secs, 0.0, 0.1)]);
        let mix = vec![0.0; secs as usize * SAMPLE_RATE as usize];
        let part = |t: &str| {
            (
                200,
                json!({ "segments": [{ "start": 0.0, "end": 1.0, "text": t }] }),
            )
        };
        let (client, _) = serve(vec![part("Uno."), denied()]);
        assert!(groq(&client, &dir, &mix, &l, None, |_| {}).is_err());
        let (client, seen) = serve(vec![part("Dos.")]);
        let got = groq(&client, &dir, &mix, &l, None, |_| {}).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(
            (got.len(), got[0].text.as_str(), got[1].text.as_str()),
            (2, "Uno.", "Dos.")
        );
        assert!(got[1].start > MAX_PART - CUT_SEARCH);

        std::fs::write(dir.join(CHECKPOINT), "{\"a").unwrap();
        let (r, n) = run(vec![text("Uno."), text("Dos.")], None);
        assert!(r.is_ok() && n == 2, "un archivo dañado se ignora");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn waits_are_reported_and_empty_balance_fails_at_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (mut client, _) = serve(vec![(429, json!({})), (200, json!({}))]);
        client.on_wait = Box::new(move |w| tx.send(w).unwrap());
        client.get("/x").unwrap();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [true, false]);

        let empty = json!({ "error": { "message": "sin saldo", "code": "insufficient_quota" } });
        let (client, seen) = serve(vec![(429, empty), (200, json!({}))]);
        assert!(client.get("/x").is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!((backoff(0), backoff(3), backoff(9)), (1, 8, 60));
    }

    #[test]
    fn assemblyai_resumes_the_same_job() {
        let l = levels(&[(4.0, 0.0, 0.1)]);
        let dir = temp_dir("assemblyai");
        let run = |replies| {
            let (client, seen) = serve(replies);
            let r = assemblyai(&client, &dir, &[0.1; 16_000], &l, None);
            let seen: Vec<String> = (seen.lock().unwrap().iter())
                .map(|r| r.split(" HTTP").next().unwrap().to_string())
                .collect();
            (r, seen)
        };
        let upload = || (200, json!({ "upload_url": "https://cdn/x" }));
        let queued = || (200, json!({ "id": "t1", "status": "queued" }));

        // Se corta la red durante el sondeo: el trabajo remoto no se borra.
        let (r, seen) = run(vec![
            upload(),
            queued(),
            (200, json!({ "status": "processing" })),
        ]);
        assert!(r.unwrap_err().to_string().contains("red"));
        assert_eq!(
            seen,
            ["POST /upload", "POST /transcript", "GET /transcript/t1"]
        );
        // Al volver, ni subida ni encargo nuevos.
        let (r, seen) = run(vec![(200, utterances()), (200, json!({}))]);
        assert_eq!(r.unwrap().len(), 4);
        assert_eq!(seen, ["GET /transcript/t1", "DELETE /transcript/t1"]);
        // Con el resultado en disco no hace falta nada más.
        let (r, seen) = run(vec![]);
        assert!(r.unwrap().len() == 4 && seen.is_empty());

        // Un trabajo fallido o que ya no existe se olvida: el siguiente intento empieza limpio.
        let failed = (200, json!({ "status": "error", "error": "speaker_labels" }));
        for last in [failed, (404, json!({ "error": "not found" }))] {
            clear_checkpoint(&dir);
            let (r, seen) = run(vec![upload(), queued(), last, (200, json!({}))]);
            assert!(r.is_err());
            assert_eq!(seen[3], "DELETE /transcript/t1");
            let (_, seen) = run(vec![upload()]);
            assert_eq!(seen, ["POST /upload"]);
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn assemblyai_request_body() {
        let dir = temp_dir("assemblyai-body");
        let (client, seen) = serve(vec![
            (200, json!({ "upload_url": "https://cdn/x" })),
            (400, json!({ "error": "no" })),
        ]);
        let l = levels(&[(1.0, 0.0, 0.1)]);
        assert!(assemblyai(&client, &dir, &[0.1; 16_000], &l, None).is_err());
        let seen = seen.lock().unwrap();
        for want in [
            "\"language_detection\":true",
            "https://cdn/x",
            "\"speaker_labels\":true",
        ] {
            assert!(seen[1].contains(want), "falta {want}");
        }
        std::fs::remove_dir_all(dir).ok();
    }
}
