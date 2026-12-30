//! Lira para Android: una grabadora sobre el mismo núcleo que el escritorio. Kotlin captura el
//! audio, guarda las claves y pinta; aquí se escribe el WAV, se transcribe con TinyASR, se
//! resume y se guarda todo. Los trabajos largos van en dos hilos y avisan por `LiraListener`.
mod recorder;

use lira_core::paths::{self, MIC_WAV};
use lira_core::{Event, MeetingId, MeetingState, NoteBlock, Stage};
use lira_engine::{Core, Job};
use lira_llm::providers::{anthropic::Anthropic, bedrock_http::BedrockHttp, openai::OpenAi};
use lira_llm::{MeetingSummary, ProviderConfig, ProviderKind, SummaryInput, summarize_meeting};
use lira_pipeline::live::{self, LiveEvent};
use lira_pipeline::models::{ModelId, ensure_model};
use lira_pipeline::{ProgressStage, Transcript, recording};
use lira_store::{MARK_END, MARK_START, Meeting, Store};
use recorder::Recorder;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

uniffi::setup_scaffolding!();

/// Los modelos que necesita una transcripción con idioma automático.
const MODELS: [ModelId; 3] = [ModelId::SileroVad, ModelId::TinyAsr, ModelId::TinyLid];
const THREADS: usize = 4;
/// Trozos de audio que pueden esperar al texto en vivo (un minuto de bloques de 100 ms).
const LIVE_QUEUE: usize = 600;

/// El prompt es el de las reuniones; esto lo ajusta a una grabadora.
const CONTEXT: &str = "This is a voice recording made with a phone: it may be a personal memo, a class, an \
interview or a meeting. Speakers are not separated: every line is labelled \"Voz\", so do not \
use that label as a name or an owner.
Keep `summary` to two or three sentences and put the detail in `key_points`: fill it for any \
recording longer than a couple of sentences, even if only one person talks. `action_items` also \
covers what the speaker says they will do, have to do or want to remember. `decisions` also covers \
the conclusions they reach. Never invent items: leave out what the recording does not say.";

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum LiraError {
    #[error("{0}")]
    Failed(String),
}

impl From<anyhow::Error> for LiraError {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

impl From<lira_store::StoreError> for LiraError {
    fn from(e: lira_store::StoreError) -> Self {
        Self::Failed(e.to_string())
    }
}

type Result<T, E = LiraError> = std::result::Result<T, E>;

fn fail<T>(msg: &str) -> Result<T> {
    Err(LiraError::Failed(msg.into()))
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum RecordingState {
    Recording,
    Paused,
    /// En cola o transcribiendo.
    Transcribing,
    Summarizing,
    Ready,
    TranscriptionFailed {
        message: String,
    },
    SummaryFailed {
        message: String,
    },
}

impl From<MeetingState> for RecordingState {
    fn from(s: MeetingState) -> Self {
        match s {
            MeetingState::Recording => Self::Recording,
            MeetingState::Paused => Self::Paused,
            MeetingState::Processing | MeetingState::Retranscribing => Self::Transcribing,
            MeetingState::Summarizing => Self::Summarizing,
            MeetingState::Idle | MeetingState::Ready => Self::Ready,
            MeetingState::Error {
                stage: Stage::Processing,
                message,
            } => Self::TranscriptionFailed { message },
            MeetingState::Error {
                stage: Stage::Summarizing,
                message,
            } => Self::SummaryFailed { message },
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Recording {
    pub id: String,
    /// Segundos Unix.
    pub created_at: i64,
    pub duration_sec: f64,
    pub state: RecordingState,
    pub title: Option<String>,
    pub has_summary: bool,
    /// Fragmento que coincide con la búsqueda.
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Phrase {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Note {
    /// Segundos desde el inicio de la grabación.
    pub at: f64,
    pub text: String,
}

/// Punto clave, decisión o tarea. `citations` son ids de `Phrase`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SummaryItem {
    pub text: String,
    pub owner: Option<String>,
    pub citations: Vec<u32>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Summary {
    pub text: String,
    pub key_points: Vec<SummaryItem>,
    pub action_items: Vec<SummaryItem>,
    pub decisions: Vec<SummaryItem>,
}

impl From<MeetingSummary> for Summary {
    fn from(s: MeetingSummary) -> Self {
        let item = |text, owner, citations| SummaryItem {
            text,
            owner,
            citations,
        };
        Self {
            text: s.summary,
            key_points: s
                .key_points
                .into_iter()
                .map(|k| item(k.text, None, k.citations))
                .collect(),
            action_items: (s.action_items.into_iter())
                .map(|a| item(a.text, a.owner, a.citations))
                .collect(),
            decisions: s
                .decisions
                .into_iter()
                .map(|d| item(d.text, None, d.citations))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Detail {
    pub recording: Recording,
    pub phrases: Vec<Phrase>,
    pub notes: Vec<Note>,
    pub summary: Option<Summary>,
    /// Índices de `action_items` marcados como hechos.
    pub done: Vec<u32>,
    pub audio_path: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderSettings {
    /// `openai`, `anthropic` o `bedrock`.
    pub id: String,
    pub model: String,
    pub context_limit: u64,
    pub region: String,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum LiveText {
    /// Qué pasa mientras no hay texto (carga, descarga, fallo).
    Status {
        text: String,
    },
    Ready,
    /// Texto definitivo, tras lo anterior.
    Commit {
        text: String,
    },
    /// Texto provisional: sustituye al anterior.
    Partial {
        text: String,
    },
}

/// Llamado desde los hilos de trabajo.
#[uniffi::export(callback_interface)]
pub trait LiraListener: Send + Sync {
    /// Algo cambió en la base: recargar lo que esté a la vista.
    fn changed(&self);
    /// `fraction` 0..=1.
    fn progress(&self, id: String, label: String, fraction: f32);
    fn live(&self, text: LiveText);
    fn error(&self, message: String);
}

struct SummaryJob {
    id: MeetingId,
    cfg: ProviderConfig,
    input: SummaryInput,
}

struct Shared {
    core: Mutex<Core>,
    recorder: Recorder,
    listener: Box<dyn LiraListener>,
}

impl Shared {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn transcribed(&self, id: MeetingId, r: Result<Transcript, String>) -> anyhow::Result<()> {
        let mut core = self.core();
        let retranscribing = core.store.meeting(id)?.state == MeetingState::Retranscribing;
        let saved = r.and_then(|t| {
            // Un resultado vacío no debe borrar la transcripción que ya había.
            if t.segments.is_empty() && core.store.segments(id).is_ok_and(|s| !s.is_empty()) {
                return Err("no se detectó voz".into());
            }
            (core.store.save_transcript(id, &t.segments, &t.speakers)).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => core.apply(id, Event::Transcribed)?,
            Err(e) if retranscribing => {
                self.listener
                    .error(format!("No se pudo transcribir de nuevo: {e}"));
                core.retranscribe_failed(id, e)?
            }
            Err(e) => core.apply(id, Event::Fail(e))?,
        };
        Ok(())
    }

    fn summarized(
        &self,
        id: MeetingId,
        cfg: &ProviderConfig,
        r: Result<MeetingSummary, String>,
    ) -> anyhow::Result<()> {
        let mut core = self.core();
        let saved = r.and_then(|s| {
            let json = serde_json::to_string(&s).map_err(|e| e.to_string())?;
            let title = own_title(&core, id).unwrap_or(s.title);
            (core.store)
                .save_summary(id, &json, &title, cfg.kind.as_str(), &cfg.model)
                .map_err(|e| e.to_string())
        });
        core.apply(id, saved.map_or_else(Event::Fail, |()| Event::SummaryDone))?;
        Ok(())
    }

    fn report(&self, r: anyhow::Result<()>) {
        if let Err(e) = r {
            self.listener.error(e.to_string());
        }
        self.listener.changed();
    }
}

/// Título que escribió el usuario (no el de un resumen anterior): el resumen no lo cambia.
fn own_title(core: &Core, id: MeetingId) -> Option<String> {
    let title = core.store.meeting(id).ok()?.title?;
    let previous = (core.store.summary(id).ok().flatten())
        .and_then(|j| serde_json::from_str::<MeetingSummary>(&j).ok());
    previous.is_none_or(|p| p.title != title).then_some(title)
}

fn recording_of(m: Meeting, snippet: Option<String>) -> Recording {
    Recording {
        id: m.id.to_string(),
        created_at: m.created_at,
        duration_sec: m.duration_sec,
        state: m.state.into(),
        title: m.title,
        has_summary: m.provider_used.is_some(),
        snippet,
    }
}

fn kind(id: &str) -> Result<ProviderKind> {
    match id {
        "openai" => Ok(ProviderKind::OpenAi),
        "anthropic" => Ok(ProviderKind::Anthropic),
        "bedrock" => Ok(ProviderKind::Bedrock),
        _ => fail("proveedor desconocido"),
    }
}

fn stage_label(s: ProgressStage) -> &'static str {
    match s {
        ProgressStage::Download => "Descargando el modelo",
        _ => "Transcribiendo",
    }
}

#[derive(uniffi::Object)]
pub struct Lira {
    shared: Arc<Shared>,
    transcribe_tx: mpsc::Sender<MeetingId>,
    summary_tx: mpsc::Sender<SummaryJob>,
    /// Detiene el texto en vivo de la grabación en curso.
    live_stop: Mutex<Arc<AtomicBool>>,
}

#[uniffi::export]
impl Lira {
    /// Abre los datos de `data_dir` y reanuda lo que quedó a medias. Una vez por proceso.
    #[uniffi::constructor]
    pub fn open(data_dir: String, listener: Box<dyn LiraListener>) -> Result<Arc<Self>> {
        paths::set_data_dir(PathBuf::from(data_dir));
        let store = Store::open(&paths::db_path())?;
        Ok(Self::with_store(
            store,
            paths::data_dir().join("meetings"),
            listener,
        )?)
    }

    pub fn recordings(&self, query: String) -> Result<Vec<Recording>> {
        let core = self.shared.core();
        if query.trim().is_empty() {
            return Ok(core
                .store
                .meetings("")?
                .into_iter()
                .map(|m| recording_of(m, None))
                .collect());
        }
        let mut out = Vec::new();
        for hit in core.store.search(&query)? {
            let snippet = hit.snippet.replace([MARK_START, MARK_END], "");
            out.push(recording_of(
                core.store.meeting(hit.meeting_id)?,
                Some(snippet),
            ));
        }
        Ok(out)
    }

    pub fn detail(&self, id: String) -> Result<Detail> {
        let id = parse(&id)?;
        let core = self.shared.core();
        let m = core.store.meeting(id)?;
        let summary = (core.store.summary(id)?)
            .map(|j| serde_json::from_str::<MeetingSummary>(&j))
            .transpose()
            .map_err(|e| LiraError::Failed(format!("resumen ilegible: {e}")))?;
        Ok(Detail {
            done: m.action_items_done.iter().map(|&i| i as u32).collect(),
            recording: recording_of(m, None),
            phrases: (core.store.segments(id)?.into_iter())
                .map(|s| Phrase {
                    id: s.id,
                    start: s.start,
                    end: s.end,
                    text: s.text,
                })
                .collect(),
            notes: (core.store.notes(id)?.into_iter())
                .map(|n| Note {
                    at: n.at,
                    text: n.text,
                })
                .collect(),
            summary: summary.map(Into::into),
            audio_path: core
                .meeting_dir(id)
                .join(MIC_WAV)
                .to_string_lossy()
                .into_owned(),
        })
    }

    /// Empieza a grabar y devuelve el id. Las muestras llegan por `push`.
    pub fn start(&self, live: bool) -> Result<String> {
        let mut core = self.shared.core();
        let id = core.start(false)?;
        let language = core.store.meeting(id)?.language;
        drop(core);
        if live {
            self.start_live(language);
        }
        self.shared.listener.changed();
        Ok(id.to_string())
    }

    /// PCM mono de 16 bits a 16 kHz; devuelve el pico (0..=1). Si falla (disco lleno) hay que
    /// llamar a `stop`: lo grabado se conserva.
    pub fn push(&self, pcm: Vec<u8>) -> Result<f32> {
        (self.shared.recorder.push(&pcm)).map_err(|e| LiraError::Failed(e.to_string()))
    }

    /// Segundos grabados, sin pausas.
    pub fn elapsed(&self) -> f64 {
        self.shared.recorder.secs()
    }

    pub fn toggle_pause(&self) -> Result<()> {
        self.shared.core().toggle_pause()?;
        self.shared.listener.changed();
        Ok(())
    }

    /// Detiene y encola la transcripción.
    pub fn stop(&self) -> Result<()> {
        self.live_stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .store(true, Ordering::Relaxed);
        let (id, job) = self.shared.core().stop()?;
        if job == Some(Job::Process(id)) {
            let _ = self.transcribe_tx.send(id);
        }
        self.shared.listener.changed();
        Ok(())
    }

    /// Transcribe de nuevo desde el audio, también tras un fallo.
    pub fn transcribe(&self, id: String) -> Result<()> {
        let id = parse(&id)?;
        self.shared.core().retranscribe(id)?;
        let _ = self.transcribe_tx.send(id);
        self.shared.listener.changed();
        Ok(())
    }

    /// Resume con el proveedor de Ajustes.
    pub fn summarize(&self, id: String, api_key: String, instructions: String) -> Result<()> {
        let id = parse(&id)?;
        let core = self.shared.core();
        let mut cfg = core.provider_config();
        if api_key.trim().is_empty() {
            return fail("Falta la clave del proveedor: guárdala en Ajustes");
        }
        if cfg.model.is_empty() {
            return fail("Falta el modelo del proveedor: escríbelo en Ajustes");
        }
        cfg.api_key = Some(api_key.trim().into());
        let mut input = core.summary_input(id)?;
        if input.transcript.is_empty() {
            return fail("No hay transcripción que resumir");
        }
        input.extra_instructions = Some(format!("{CONTEXT}\n{instructions}").trim().into());
        core.apply(id, Event::Regenerate)?;
        drop(core);
        let _ = self.summary_tx.send(SummaryJob { id, cfg, input });
        self.shared.listener.changed();
        Ok(())
    }

    pub fn delete(&self, id: String) -> Result<()> {
        self.shared.core().delete(parse(&id)?)?;
        self.shared.listener.changed();
        Ok(())
    }

    pub fn set_title(&self, id: String, title: String) -> Result<()> {
        self.shared
            .core()
            .store
            .set_title(parse(&id)?, title.trim())?;
        self.shared.listener.changed();
        Ok(())
    }

    /// Sustituye todas las notas de la grabación.
    pub fn set_notes(&self, id: String, notes: Vec<Note>) -> Result<()> {
        let notes: Vec<_> = notes
            .into_iter()
            .map(|n| NoteBlock {
                at: n.at,
                text: n.text,
            })
            .collect();
        self.shared
            .core()
            .store
            .replace_notes(parse(&id)?, &notes)?;
        self.shared.listener.changed();
        Ok(())
    }

    /// Al grabar: leer y escribir van bajo el mismo cerrojo, dos notas seguidas no se pisan.
    pub fn add_note(&self, id: String, note: Note) -> Result<()> {
        let id = parse(&id)?;
        let mut core = self.shared.core();
        let mut notes = core.store.notes(id)?;
        notes.push(NoteBlock {
            at: note.at,
            text: note.text,
        });
        core.store.replace_notes(id, &notes)?;
        drop(core);
        self.shared.listener.changed();
        Ok(())
    }

    pub fn set_done(&self, id: String, done: Vec<u32>) -> Result<()> {
        let done: Vec<_> = done.into_iter().map(|i| i as usize).collect();
        self.shared
            .core()
            .store
            .set_action_items_done(parse(&id)?, &done)?;
        self.shared.listener.changed();
        Ok(())
    }

    /// `title` y `subtitle` (fecha y duración) llegan ya formateados.
    pub fn export_markdown(&self, id: String, title: String, subtitle: String) -> Result<String> {
        let md = self
            .shared
            .core()
            .store
            .export_markdown(parse(&id)?, &subtitle)?;
        let body = md.split_once('\n').map_or("", |(_, b)| b);
        // Con una sola voz la etiqueta sobra.
        let voice = format!("] {}:** ", lira_pipeline::recording::SPEAKER);
        Ok(format!("# {title}\n{}", body.replace(&voice, "]** ")))
    }

    pub fn setting(&self, key: String) -> Option<String> {
        self.shared.core().setting(&key)
    }

    pub fn set_setting(&self, key: String, value: String) -> Result<()> {
        Ok(self.shared.core().store.set_setting(&key, &value)?)
    }

    /// Lo guardado para `id`, o para el proveedor elegido si es `None`, con los valores por
    /// defecto. Se cambia con los ajustes `provider`, `model.<id>`, `context_limit.<id>` y
    /// `aws_region`.
    pub fn provider(&self, id: Option<String>) -> Result<ProviderSettings> {
        let core = self.shared.core();
        let cfg = match id {
            Some(id) => core.provider_config_for(kind(&id)?),
            None => core.provider_config(),
        };
        Ok(ProviderSettings {
            id: cfg.kind.as_str().into(),
            model: cfg.model,
            context_limit: cfg.context_limit as u64,
            region: cfg.aws_region.unwrap_or_default(),
        })
    }

    pub fn models_ready(&self) -> bool {
        MODELS.iter().all(|m| m.is_ready())
    }

    /// Descarga los modelos que falten. Bloquea: llamar fuera del hilo principal.
    pub fn download_models(&self) -> Result<()> {
        for (i, m) in MODELS.into_iter().enumerate() {
            ensure_model(m, |_, done, total| {
                if let Some(t) = total.filter(|&t| t > 0) {
                    let label = stage_label(ProgressStage::Download).into();
                    // Un solo avance para todos los archivos.
                    let fraction = (i as f32 + done as f32 / t as f32) / MODELS.len() as f32;
                    self.shared
                        .listener
                        .progress(String::new(), label, fraction);
                }
            })
            .map_err(|e| LiraError::Failed(e.to_string()))?;
        }
        Ok(())
    }
}

impl Lira {
    fn with_store(
        store: Store,
        root: PathBuf,
        listener: Box<dyn LiraListener>,
    ) -> anyhow::Result<Arc<Self>> {
        let recorder = Recorder::default();
        let start = recorder.clone();
        let core = Core::new(
            store,
            root,
            &[MIC_WAV],
            Box::new(move |dir| start.start(dir)),
        );
        let jobs = core.recover()?;
        let mut pending = Vec::new();
        for job in jobs {
            match job {
                Job::Process(id) => pending.push(id),
                // No se relanza solo: cuesta dinero y la clave la tiene Kotlin.
                Job::Summarize(id) => {
                    core.apply(id, Event::Fail("se interrumpió al cerrar la app".into()))?;
                }
            }
        }
        let shared = Arc::new(Shared {
            core: Mutex::new(core),
            recorder,
            listener,
        });
        let transcribe_tx = spawn_transcriber(shared.clone())?;
        for id in pending {
            let _ = transcribe_tx.send(id);
        }
        Ok(Arc::new(Self {
            summary_tx: spawn_summarizer(shared.clone())?,
            transcribe_tx,
            shared,
            live_stop: Mutex::default(),
        }))
    }

    fn start_live(&self, language: Option<String>) {
        let (tx, rx) = mpsc::sync_channel(LIVE_QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        *self
            .live_stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = stop.clone();
        self.shared.recorder.set_live(tx);
        let shared = self.shared.clone();
        let spawned = std::thread::Builder::new()
            .name("lira-live".into())
            .spawn(move || {
                let stopped = || stop.load(Ordering::Relaxed);
                let send = |t| {
                    if !stopped() {
                        shared.listener.live(t);
                    }
                };
                let samples = rx.into_iter().take_while(|_| !stopped());
                let r = live::run_samples(samples, language.as_deref(), |e| {
                    send(match e {
                        LiveEvent::Download(f) => LiveText::Status {
                            text: format!("Descargando el modelo… {:.0} %", f * 100.0),
                        },
                        LiveEvent::Ready => LiveText::Ready,
                        LiveEvent::Commit(_, text) => LiveText::Commit { text },
                        LiveEvent::Partial(_, text) => LiveText::Partial { text },
                    });
                });
                if let Err(e) = r {
                    send(LiveText::Status {
                        text: format!("Sin texto en vivo: {e}. La grabación continúa."),
                    });
                }
            });
        if let Err(e) = spawned {
            self.shared
                .listener
                .error(format!("Sin texto en vivo: {e}"));
        }
    }
}

fn parse(id: &str) -> Result<MeetingId> {
    id.parse()
        .map(MeetingId)
        .or_else(|_| fail("grabación desconocida"))
}

/// Una transcripción a la vez, en orden de llegada (un modelo cargado a la vez).
fn spawn_transcriber(shared: Arc<Shared>) -> std::io::Result<mpsc::Sender<MeetingId>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("lira-transcribe".into())
        .spawn(move || {
            for id in rx {
                let (wav, language) = {
                    let core = shared.core();
                    let language = core.store.meeting(id).ok().and_then(|m| m.language);
                    (core.meeting_dir(id).join(MIC_WAV), language)
                };
                // Los tests no descargan modelos: cubren todo menos el ASR.
                #[cfg(test)]
                let r = Err::<Transcript, _>(format!(
                    "sin modelo en los tests ({THREADS}, {wav:?}, {language:?})"
                ));
                #[cfg(not(test))]
                let r = recording::transcribe(&wav, language.as_deref(), THREADS, |p| {
                    shared.listener.progress(
                        id.to_string(),
                        stage_label(p.stage).into(),
                        p.fraction,
                    );
                });
                shared.report(shared.transcribed(id, r.map_err(|e| e.to_string())));
            }
        })?;
    Ok(tx)
}

fn spawn_summarizer(shared: Arc<Shared>) -> std::io::Result<mpsc::Sender<SummaryJob>> {
    let (tx, rx) = mpsc::channel::<SummaryJob>();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("lira-llm".into())
        .spawn(move || {
            for job in rx {
                let r = rt.block_on(summarize(&job.cfg, &job.input));
                shared.report(shared.summarized(job.id, &job.cfg, r));
            }
        })?;
    Ok(tx)
}

async fn summarize(cfg: &ProviderConfig, input: &SummaryInput) -> Result<MeetingSummary, String> {
    match cfg.kind {
        ProviderKind::Anthropic => match Anthropic::new(cfg) {
            Ok(p) => summarize_meeting(&p, input).await,
            Err(e) => Err(e),
        },
        ProviderKind::OpenAi => match OpenAi::new(cfg) {
            Ok(p) => summarize_meeting(&p, input).await,
            Err(e) => Err(e),
        },
        ProviderKind::Bedrock => match BedrockHttp::new(cfg) {
            Ok(p) => summarize_meeting(&p, input).await,
            Err(e) => Err(e),
        },
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{Segment, Source};

    struct Quiet;
    impl LiraListener for Quiet {
        fn changed(&self) {}
        fn progress(&self, _: String, _: String, _: f32) {}
        fn live(&self, _: LiveText) {}
        fn error(&self, _: String) {}
    }

    fn root() -> PathBuf {
        std::env::temp_dir().join(format!("lira-mobile-{}", MeetingId::new()))
    }

    fn lira(root: &std::path::Path) -> Arc<Lira> {
        let store = Store::open(&root.join("lira.db")).unwrap();
        Lira::with_store(store, root.join("meetings"), Box::new(Quiet)).unwrap()
    }

    fn transcript(texts: &[&str]) -> Transcript {
        let segments = (texts.iter().enumerate())
            .map(|(i, t)| Segment {
                id: i as u32 + 1,
                source: Source::Mic,
                speaker: recording::SPEAKER.into(),
                start: i as f64,
                end: i as f64 + 1.0,
                text: t.to_string(),
            })
            .collect();
        Transcript {
            segments,
            speakers: vec![],
        }
    }

    fn summary(title: &str) -> MeetingSummary {
        MeetingSummary {
            title: title.into(),
            summary: "s".into(),
            key_points: vec![],
            action_items: vec![],
            decisions: vec![],
        }
    }

    fn state(l: &Lira, id: &str) -> RecordingState {
        l.detail(id.into()).unwrap().recording.state
    }

    /// Una grabación transcrita sin pasar por el modelo.
    fn ready(l: &Lira) -> String {
        let id = MeetingId::new();
        l.shared
            .core()
            .store
            .create_meeting(id, &MeetingState::Processing)
            .unwrap();
        l.shared
            .transcribed(id, Ok(transcript(&["Buenos días.", "Vamos a física."])))
            .unwrap();
        id.to_string()
    }

    #[test]
    fn records_without_pauses_and_measures_by_samples() {
        let root = root();
        let l = lira(&root);
        let id = l.start(false).unwrap();
        assert!(l.start(false).is_err(), "una sola grabación a la vez");
        let block = [0x00u8, 0x40].repeat(16_000); // 1 s a media escala
        assert_eq!(l.push(block.clone()).unwrap(), 0.5);
        l.toggle_pause().unwrap();
        assert_eq!(state(&l, &id), RecordingState::Paused);
        l.push(block.clone()).unwrap();
        l.toggle_pause().unwrap();
        l.push(block.clone()).unwrap();
        assert_eq!(l.elapsed(), 2.0);
        l.stop().unwrap();
        l.push(block).unwrap();
        let d = l.detail(id).unwrap();
        assert_eq!(d.recording.duration_sec, 2.0);
        assert_eq!(hound::WavReader::open(d.audio_path).unwrap().len(), 32_000);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_killed_recording_keeps_its_audio_and_a_cut_summary_is_not_relaunched() {
        let root = root();
        let l = lira(&root);
        let summarizing = ready(&l);
        l.shared
            .core()
            .apply(parse(&summarizing).unwrap(), Event::Regenerate)
            .unwrap();
        let id = l.start(false).unwrap();
        l.push([0u8, 1].repeat(24_000)).unwrap();
        // Cierre forzado: nadie llama a `stop` y se abre otra instancia sobre los mismos datos.
        std::mem::forget(l);
        let l = lira(&root);
        assert_eq!(l.detail(id).unwrap().recording.duration_sec, 1.5);
        assert!(matches!(
            state(&l, &summarizing),
            RecordingState::SummaryFailed { .. }
        ));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn transcription_ends_ready_without_summary_and_an_empty_redo_keeps_the_old_one() {
        let root = root();
        let l = lira(&root);
        let id = ready(&l);
        let key = parse(&id).unwrap();
        let d = l.detail(id.clone()).unwrap();
        assert_eq!(
            (d.recording.state, d.recording.has_summary),
            (RecordingState::Ready, false)
        );
        assert_eq!(
            l.recordings("fisica".into()).unwrap().len(),
            1,
            "busca sin tildes"
        );

        l.shared.core().apply(key, Event::Retranscribe).unwrap();
        l.shared.transcribed(key, Ok(transcript(&[]))).unwrap();
        let d = l.detail(id).unwrap();
        assert_eq!(
            (d.recording.state, d.phrases.len()),
            (RecordingState::Ready, 2)
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn summary_respects_the_users_title_and_failures_can_be_retried() {
        let root = root();
        let l = lira(&root);
        let cfg = l.shared.core().provider_config();
        let run = |id: &str, r| {
            let id = parse(id).unwrap();
            l.shared.core().apply(id, Event::Regenerate).unwrap();
            l.shared.summarized(id, &cfg, r).unwrap();
        };
        let title = |id: &str| l.detail(id.into()).unwrap().recording.title.unwrap();
        let id = ready(&l);
        run(&id, Err("sin red".into()));
        assert_eq!(
            state(&l, &id),
            RecordingState::SummaryFailed {
                message: "sin red".into()
            }
        );
        run(&id, Ok(summary("Uno")));
        assert_eq!(
            (state(&l, &id), title(&id)),
            (RecordingState::Ready, "Uno".into())
        );
        run(&id, Ok(summary("Dos")));
        assert_eq!(title(&id), "Dos", "el título de otro resumen sí se cambia");
        l.set_title(id.clone(), "Clase de física".into()).unwrap();
        run(&id, Ok(summary("Tres")));
        assert_eq!(title(&id), "Clase de física");
        let md = l
            .export_markdown(id, "Mi título".into(), "hoy".into())
            .unwrap();
        assert!(md.starts_with("# Mi título\n\nhoy\n"), "{md}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn summarize_checks_settings_before_changing_state() {
        let root = root();
        let l = lira(&root);
        let id = ready(&l);
        assert!(
            l.summarize(id.clone(), " ".into(), String::new()).is_err(),
            "sin clave"
        );
        l.set_setting("provider".into(), "openai".into()).unwrap();
        assert!(
            l.summarize(id.clone(), "k".into(), String::new()).is_err(),
            "sin modelo"
        );
        assert_eq!(state(&l, &id), RecordingState::Ready);
        std::fs::remove_dir_all(root).ok();
    }
}
