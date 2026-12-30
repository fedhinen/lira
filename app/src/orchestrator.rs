//! Orquestador de reuniones: envuelve el `Core` de `lira-engine` en una entidad global de
//! gpui y habla con los hilos de trabajo (pipeline, resumen y texto en vivo).
use gpui::{App, AppContext, Context, Entity, Global, Task};
use lira_capture::Recorder;
use lira_core::{Event, MeetingId, MeetingState, NoteBlock, Source, Stage, paths};
use lira_engine::{Capture, Core, Job};
pub use lira_engine::{default_context_limit, default_model};
use lira_llm::providers::{anthropic::Anthropic, bedrock::Bedrock, openai::OpenAi};
use lira_llm::{MeetingSummary, ProviderConfig, ProviderKind, SummaryInput, aws, summarize_meeting};
use lira_pipeline::live::{self, LiveEvent};
use lira_pipeline::{Engine, PipelineConfig, ProgressEvent, Transcript};
use lira_store::Store;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

struct Capturing(Recorder);

impl Capture for Capturing {
    fn pause(&mut self) {
        self.0.pause()
    }
    fn resume(&mut self) {
        self.0.resume()
    }
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn stop(self: Box<Self>) -> anyhow::Result<f64> {
        Ok(self.0.stop()?.duration_meeting_sec)
    }
}

fn start_recorder(dir: &Path) -> anyhow::Result<Box<dyn Capture>> {
    Ok(Box::new(Capturing(Recorder::start(dir)?)))
}

pub async fn summarize(cfg: &ProviderConfig, input: &SummaryInput) -> Result<MeetingSummary, String> {
    let r = match cfg.kind {
        ProviderKind::Anthropic => match Anthropic::new(cfg) {
            Ok(p) => summarize_meeting(&p, input).await,
            Err(e) => Err(e),
        },
        ProviderKind::OpenAi => match OpenAi::new(cfg) {
            Ok(p) => summarize_meeting(&p, input).await,
            Err(e) => Err(e),
        },
        ProviderKind::Bedrock => {
            if let Some(p) = &cfg.aws_profile {
                aws::ensure_session(p).await.map_err(|e| e.to_string())?;
            }
            summarize_meeting(&Bedrock::new(cfg).await, input).await
        }
    };
    r.map_err(|e| e.to_string())
}

enum WorkerMsg {
    Progress(MeetingId, ProgressEvent),
    Processed(MeetingId, Result<Transcript, String>),
    Summarized(MeetingId, ProviderConfig, Result<MeetingSummary, String>),
    Live(MeetingId, Result<LiveEvent, String>),
}

/// Texto en vivo de la grabación en curso. Solo en memoria: al detener se transcribe entera.
pub struct Live {
    pub lines: Vec<(Source, String)>,
    /// Lo que aún puede cambiar, por pista.
    pub partial: Vec<(Source, String)>,
    /// Qué pasa mientras no hay texto (descarga, fallo).
    pub status: Option<String>,
    stop: Arc<AtomicBool>,
}

impl Live {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            partial: Vec::new(),
            status: Some("Preparando la transcripción…".into()),
            stop: Arc::default(),
        }
    }

    fn apply(&mut self, ev: Result<LiveEvent, String>) {
        match ev {
            Ok(LiveEvent::Download(f)) => {
                self.status = Some(format!("Descargando el modelo… {:.0} %", f * 100.0));
            }
            Ok(LiveEvent::Ready) => self.status = None,
            Ok(LiveEvent::Commit(src, text)) => {
                self.partial.retain(|p| p.0 != src);
                self.lines.push((src, text));
            }
            Ok(LiveEvent::Partial(src, text)) => {
                self.partial.retain(|p| p.0 != src);
                if !text.is_empty() {
                    self.partial.push((src, text));
                }
            }
            Err(e) => {
                self.partial.clear();
                self.status = Some(format!("Sin texto en vivo: {e}. La grabación continúa."));
            }
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Orchestrator {
    pub core: Core,
    pub progress: HashMap<MeetingId, ProgressEvent>,
    /// Notas con guardado pendiente (debounce): el flotante pide confirmación al detener.
    pub unsaved_notes: bool,
    /// Último error que la UI debe mostrar como toast.
    pub last_error: Option<String>,
    /// Solo mientras se graba en realtime.
    pub live: Option<Live>,
    worker_tx: async_channel::Sender<WorkerMsg>,
    pipeline_tx: mpsc::Sender<(MeetingId, PipelineConfig)>,
    llm_tx: mpsc::Sender<(MeetingId, ProviderConfig, SummaryInput)>,
    ticker: Option<Task<()>>,
    _worker_rx: Task<()>,
}

struct OrchestratorGlobal(Entity<Orchestrator>);
impl Global for OrchestratorGlobal {}

impl Orchestrator {
    pub fn global(cx: &App) -> Entity<Orchestrator> {
        cx.global::<OrchestratorGlobal>().0.clone()
    }

    /// Abre el store, arranca los hilos de trabajo y reanuda lo que quedó a medias.
    pub fn init(store: Store, cx: &mut App) -> Entity<Self> {
        let (tx, rx) = async_channel::unbounded::<WorkerMsg>();
        let pipeline_tx = spawn_pipeline_worker(tx.clone());
        let llm_tx = spawn_llm_worker(tx.clone());
        let entity = cx.new(|cx: &mut Context<Self>| {
            let worker_rx = cx.spawn(async move |this, cx| {
                while let Ok(msg) = rx.recv().await {
                    if this.update(cx, |o, cx| o.handle(msg, cx)).is_err() {
                        break;
                    }
                }
            });
            let mut o = Self {
                core: Core::new(
                    store,
                    paths::data_dir().join("meetings"),
                    &[paths::MIC_WAV, paths::SYSTEM_WAV],
                    Box::new(start_recorder),
                ),
                progress: HashMap::new(),
                unsaved_notes: false,
                last_error: None,
                live: None,
                worker_tx: tx,
                pipeline_tx,
                llm_tx,
                ticker: None,
                _worker_rx: worker_rx,
            };
            if (o.core.store.unfinished_meetings())
                .is_ok_and(|v| v.iter().any(|m| m.state == MeetingState::Retranscribing))
            {
                o.last_error = Some("Una retranscripción se interrumpió al cerrar Lira. Puedes volver a lanzarla.".into());
            }
            match o.core.recover() {
                Ok(jobs) => jobs.into_iter().for_each(|j| o.enqueue(j)),
                Err(e) => o.last_error = Some(format!("No se pudo recuperar: {e}")),
            }
            o
        });
        cx.set_global(OrchestratorGlobal(entity.clone()));
        entity
    }

    pub fn recording(&self) -> Option<MeetingId> {
        self.core.active.as_ref().map(|(id, _)| *id)
    }

    pub fn start(&mut self, realtime: bool, cx: &mut Context<Self>) -> anyhow::Result<MeetingId> {
        let id = self.core.start(realtime)?;
        self.live = realtime.then(|| {
            let live = Live::new();
            let language = self.core.pipeline_config(id).language;
            spawn_live_worker(id, language, live.stop.clone(), self.worker_tx.clone());
            live
        });
        // Temporizador del flotante: un repintado por segundo mientras se graba.
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
        Ok(id)
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let r = self.core.toggle_pause();
        self.report(r, cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.ticker = None;
        self.live = None;
        match self.core.stop() {
            Ok((_, job)) => job.into_iter().for_each(|j| self.enqueue(j)),
            Err(e) => self.last_error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub fn retry(&mut self, id: MeetingId, stage: Stage, cx: &mut Context<Self>) {
        match self.core.retry(id, stage) {
            Ok(job) => job.into_iter().for_each(|j| self.enqueue(j)),
            Err(e) => self.last_error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Solo la transcripción, con el motor elegido. No encola el resumen.
    pub fn retranscribe(&mut self, id: MeetingId, engine: Engine, cx: &mut Context<Self>) {
        let r = self.core.retranscribe(id);
        if r.is_ok() {
            let cfg = PipelineConfig {
                engine,
                ..self.core.pipeline_config(id)
            };
            let _ = self.pipeline_tx.send((id, cfg));
        }
        self.report(r, cx);
    }

    /// Solo la etapa `Summarizing`, con otro proveedor o instrucciones adicionales.
    pub fn regenerate(
        &mut self,
        id: MeetingId,
        cfg: ProviderConfig,
        instructions: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let r = self.core.summary_input(id).and_then(|mut input| {
            self.core.apply(id, Event::Regenerate)?;
            input.extra_instructions = instructions;
            Ok(input)
        });
        match r {
            Ok(input) => {
                let _ = self.llm_tx.send((id, cfg, input));
            }
            Err(e) => self.last_error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub fn delete(&mut self, id: MeetingId, cx: &mut Context<Self>) -> bool {
        let r = self.core.delete(id);
        let ok = r.is_ok();
        self.report(r, cx);
        ok
    }

    fn report(&mut self, r: anyhow::Result<()>, cx: &mut Context<Self>) {
        if let Err(e) = r {
            self.last_error = Some(e.to_string());
        }
        cx.notify();
    }

    fn enqueue(&mut self, job: Job) {
        match job {
            Job::Process(id) => {
                let cfg = self.core.pipeline_config(id);
                let _ = self.pipeline_tx.send((id, cfg));
            }
            Job::Summarize(id) => match self.core.summary_input(id) {
                Ok(input) => {
                    let _ = self.llm_tx.send((id, self.core.provider_config(), input));
                }
                Err(e) => self.fail(id, e.to_string()),
            },
        }
    }

    fn fail(&mut self, id: MeetingId, msg: String) {
        let retranscribing = (self.core.store.meeting(id))
            .is_ok_and(|m| m.state == MeetingState::Retranscribing);
        let r = if retranscribing {
            self.last_error = Some(format!("No se pudo transcribir de nuevo: {msg}"));
            self.core.retranscribe_failed(id, msg)
        } else {
            self.core.apply(id, Event::Fail(msg))
        };
        if let Err(e) = r {
            self.last_error = Some(e.to_string());
        }
    }

    fn handle(&mut self, msg: WorkerMsg, cx: &mut Context<Self>) {
        match msg {
            WorkerMsg::Progress(id, p) => {
                self.progress.insert(id, p);
            }
            WorkerMsg::Processed(id, r) => {
                self.progress.remove(&id);
                let saved = r.and_then(|t| {
                    // Un resultado vacío no debe borrar la transcripción que ya había.
                    if t.segments.is_empty()
                        && self.core.store.segments(id).is_ok_and(|s| !s.is_empty())
                    {
                        return Err("no se detectó voz".into());
                    }
                    (self.core.store)
                        .save_transcript(id, &t.segments, &t.speakers)
                        .map_err(|e| e.to_string())
                });
                match saved {
                    Ok(()) => {
                        lira_pipeline::clear_checkpoint(&self.core.meeting_dir(id));
                        match self.core.apply(id, Event::ProcessingDone) {
                            // Tras retranscribir queda `Ready`: no hay nada que encolar.
                            Ok(s) => (Job::for_state(id, &s).into_iter()).for_each(|j| self.enqueue(j)),
                            Err(e) => self.last_error = Some(e.to_string()),
                        }
                    }
                    Err(e) => self.fail(id, e),
                }
            }
            WorkerMsg::Live(id, ev) => {
                // Lo que llegue tras detener ya no interesa.
                if self.recording() == Some(id)
                    && let Some(live) = &mut self.live
                {
                    live.apply(ev);
                }
            }
            WorkerMsg::Summarized(id, cfg, r) => {
                let saved = r.and_then(|s| {
                    let json = serde_json::to_string(&s).map_err(|e| e.to_string())?;
                    (self.core.store)
                        .save_summary(id, &json, &s.title, cfg.kind.as_str(), &cfg.model)
                        .map_err(|e| e.to_string())
                });
                match saved {
                    Ok(()) => {
                        if let Err(e) = self.core.apply(id, Event::SummaryDone) {
                            self.last_error = Some(e.to_string());
                        }
                        if let Err(e) = self.core.apply_retention(id) {
                            self.last_error = Some(format!("No se pudo borrar el audio: {e}"));
                        }
                    }
                    Err(e) => self.fail(id, e),
                }
            }
        }
        cx.notify();
    }

    /// Para las notas: tiempo de reunión si `id` es la grabación en curso.
    pub fn elapsed_for(&self, id: MeetingId) -> Option<f64> {
        self.core
            .elapsed()
            .filter(|(a, _)| *a == id)
            .map(|(_, d)| d.as_secs_f64())
    }

    pub fn save_notes(&mut self, id: MeetingId, notes: &[NoteBlock]) {
        if let Err(e) = self.core.store.replace_notes(id, notes) {
            self.last_error = Some(format!("No se pudieron guardar las notas: {e}"));
        }
        self.unsaved_notes = false;
    }
}

/// Hilo del pipeline: una reunión a la vez, en orden de llegada (un modelo cargado a la vez).
fn spawn_pipeline_worker(
    out: async_channel::Sender<WorkerMsg>,
) -> mpsc::Sender<(MeetingId, PipelineConfig)> {
    let (tx, rx) = mpsc::channel::<(MeetingId, PipelineConfig)>();
    std::thread::Builder::new()
        .name("lira-pipeline".into())
        .spawn(move || {
            for (id, cfg) in rx {
                let (ptx, prx) = mpsc::channel();
                let fwd = out.clone();
                let forwarder = std::thread::spawn(move || {
                    for p in prx {
                        let _ = fwd.send_blocking(WorkerMsg::Progress(id, p));
                    }
                });
                let key = match cfg.engine {
                    Engine::Cloud(c) => lira_llm::get_key(c.id()).map(Some),
                    _ => Ok(None),
                };
                let r = key.map_err(|e| e.to_string()).and_then(|key| {
                    lira_pipeline::run(&paths::meeting_dir(id), &cfg, key.as_deref(), &ptx)
                        .map_err(|e| e.to_string())
                });
                drop(ptx);
                let _ = forwarder.join();
                let _ = out.send_blocking(WorkerMsg::Processed(id, r));
            }
        })
        .expect("hilo del pipeline");
    tx
}

/// Hilo de la transcripción en vivo: uno por grabación, hasta que `stop` sea verdadero.
fn spawn_live_worker(
    id: MeetingId,
    language: Option<String>,
    stop: Arc<AtomicBool>,
    out: async_channel::Sender<WorkerMsg>,
) {
    let fwd = out.clone();
    let r = std::thread::Builder::new().name("lira-live".into()).spawn(move || {
        let r = live::run(&paths::meeting_dir(id), language.as_deref(), &stop, |e| {
            let _ = fwd.send_blocking(WorkerMsg::Live(id, Ok(e)));
        });
        if let Err(e) = r {
            let _ = fwd.send_blocking(WorkerMsg::Live(id, Err(e.to_string())));
        }
    });
    if let Err(e) = r {
        let _ = out.send_blocking(WorkerMsg::Live(id, Err(e.to_string())));
    }
}

/// Hilo del LLM con su propio runtime de tokio (la UI usa el executor de gpui).
fn spawn_llm_worker(
    out: async_channel::Sender<WorkerMsg>,
) -> mpsc::Sender<(MeetingId, ProviderConfig, SummaryInput)> {
    let (tx, rx) = mpsc::channel::<(MeetingId, ProviderConfig, SummaryInput)>();
    std::thread::Builder::new()
        .name("lira-llm".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("runtime de tokio");
            for (id, cfg, input) in rx {
                let r = rt.block_on(summarize(&cfg, &input));
                let _ = out.send_blocking(WorkerMsg::Summarized(id, cfg, r));
            }
        })
        .expect("hilo del LLM");
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_text_replaces_partials_per_track() {
        let mut l = Live::new();
        let (mic, sys) = (Source::Mic, Source::System);
        l.apply(Ok(LiveEvent::Ready));
        l.apply(Ok(LiveEvent::Partial(mic, "ho".into())));
        l.apply(Ok(LiveEvent::Partial(sys, "qué".into())));
        l.apply(Ok(LiveEvent::Partial(mic, "hola".into())));
        assert_eq!(l.partial, [(sys, "qué".into()), (mic, "hola".into())]);
        l.apply(Ok(LiveEvent::Commit(mic, "Hola.".into())));
        assert_eq!((l.lines.len(), l.partial.len()), (1, 1));
        l.apply(Err("sin red".into()));
        assert!(l.partial.is_empty() && l.status.is_some() && l.lines.len() == 1);
    }
}
