//! Núcleo sin interfaz, común al escritorio y a Android: graba (con una captura inyectada),
//! decide qué trabajo toca tras cada paso y guarda cada transición en el store.
use anyhow::{Context as _, bail};
use lira_core::{Event, MeetingId, MeetingState, Stage};
use lira_llm::providers::{anthropic, bedrock_http};
use lira_llm::{ProviderConfig, ProviderKind, SummaryInput};
use lira_pipeline::{Engine, PipelineConfig, TINYASR};
use lira_store::Store;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Lo que el orquestador necesita de una grabación en curso.
pub trait Capture: Send {
    fn pause(&mut self);
    fn resume(&mut self);
    fn elapsed(&self) -> Duration;
    /// Cierra los WAV y devuelve la duración de la reunión (sin pausas).
    fn stop(self: Box<Self>) -> anyhow::Result<f64>;
}

pub type StartCapture = Box<dyn Fn(&Path) -> anyhow::Result<Box<dyn Capture>> + Send>;

/// Trabajo que hay que encolar tras una transición.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Process(MeetingId),
    Summarize(MeetingId),
}

impl Job {
    pub fn for_state(id: MeetingId, s: &MeetingState) -> Option<Self> {
        match s {
            MeetingState::Processing => Some(Job::Process(id)),
            MeetingState::Summarizing => Some(Job::Summarize(id)),
            _ => None,
        }
    }
}

pub struct Core {
    pub store: Store,
    pub active: Option<(MeetingId, Box<dyn Capture>)>,
    meetings_root: PathBuf,
    /// Archivos de audio que graba la captura; el pipeline los necesita todos.
    tracks: &'static [&'static str],
    start_capture: StartCapture,
}

impl Core {
    pub fn new(
        store: Store,
        meetings_root: PathBuf,
        tracks: &'static [&'static str],
        start_capture: StartCapture,
    ) -> Self {
        Self {
            store,
            active: None,
            meetings_root,
            tracks,
            start_capture,
        }
    }

    pub fn meeting_dir(&self, id: MeetingId) -> PathBuf {
        self.meetings_root.join(id.to_string())
    }

    /// Aplica un evento a la máquina de estados y lo persiste.
    pub fn apply(&self, id: MeetingId, ev: Event) -> anyhow::Result<MeetingState> {
        let next = self.store.meeting(id)?.state.transition(ev)?;
        self.store.set_state(id, &next)?;
        Ok(next)
    }

    /// `realtime`: la reunión se transcribe siempre con TinyASR, también si hay que
    /// recuperarla tras un cierre (nunca pasa a una API por el motor de Ajustes).
    pub fn start(&mut self, realtime: bool) -> anyhow::Result<MeetingId> {
        if self.active.is_some() {
            bail!("ya hay una grabación en curso");
        }
        let id = MeetingId::new();
        let cap = (self.start_capture)(&self.meeting_dir(id))?;
        self.store.create_meeting(id, &MeetingState::Recording)?;
        if let Some(lang) = self.store.setting("language")?.filter(|l| l != "auto") {
            self.store.set_language(id, Some(&lang))?;
        }
        if realtime {
            self.store.set_engine(id, TINYASR)?;
        }
        self.active = Some((id, cap));
        Ok(id)
    }

    pub fn toggle_pause(&mut self) -> anyhow::Result<()> {
        let Some((id, cap)) = &mut self.active else {
            return Ok(());
        };
        let id = *id;
        let paused = self.store.meeting(id)?.state == MeetingState::Paused;
        if paused {
            cap.resume();
        } else {
            cap.pause();
        }
        let ev = if paused { Event::Resume } else { Event::Pause };
        let next = self.store.meeting(id)?.state.transition(ev)?;
        self.store.set_state(id, &next)?;
        Ok(())
    }

    pub fn elapsed(&self) -> Option<(MeetingId, Duration)> {
        self.active.as_ref().map(|(id, c)| (*id, c.elapsed()))
    }

    /// Detiene la grabación. Aunque falle el cierre del stream, la reunión pasa a
    /// Processing (los WAV se cierran igual) o a Error si no hay nada que procesar.
    pub fn stop(&mut self) -> anyhow::Result<(MeetingId, Option<Job>)> {
        let (id, cap) = self.active.take().context("no hay grabación en curso")?;
        let stopped = cap.stop();
        let mut state = self.apply(id, Event::Stop)?;
        match stopped {
            Ok(secs) => self.store.set_duration(id, secs)?,
            Err(e) => state = self.apply(id, Event::Fail(format!("al detener: {e}")))?,
        }
        Ok((id, Job::for_state(id, &state)))
    }

    /// Reintenta la etapa que falló: `Processing` desde los WAV, `Summarizing` con los
    /// segmentos guardados (sin volver a pasar por el ASR).
    pub fn retry(&self, id: MeetingId, stage: Stage) -> anyhow::Result<Option<Job>> {
        match self.store.meeting(id)?.state {
            MeetingState::Error { stage: s, .. } if s == stage => {}
            _ => bail!("no hay un fallo en esa etapa que reintentar"),
        }
        if stage == Stage::Processing && !self.has_audio(id) {
            bail!("el audio original ya se borró: no se puede volver a transcribir");
        }
        let s = self.apply(id, Event::Retry)?;
        Ok(Job::for_state(id, &s))
    }

    /// Rehace solo la transcripción; el resumen se queda como está.
    pub fn retranscribe(&self, id: MeetingId) -> anyhow::Result<()> {
        if !self.has_audio(id) {
            bail!("el audio original ya se borró: no se puede volver a transcribir");
        }
        self.apply(id, Event::Retranscribe)?;
        Ok(())
    }

    /// La retranscripción no terminó: si había una transcripción, la reunión sigue con ella.
    pub fn retranscribe_failed(&self, id: MeetingId, msg: String) -> anyhow::Result<MeetingState> {
        let ev = if self.store.segments(id)?.is_empty() {
            Event::Fail(msg)
        } else {
            Event::ProcessingDone
        };
        self.apply(id, ev)
    }

    /// El audio sigue en disco (todas las pistas).
    pub fn has_audio(&self, id: MeetingId) -> bool {
        let dir = self.meeting_dir(id);
        self.tracks.iter().all(|w| dir.join(w).exists())
    }

    /// "Borrar tras procesar": solo con la reunión en `Ready` y la transcripción en la base.
    pub fn apply_retention(&self, id: MeetingId) -> anyhow::Result<bool> {
        if self.setting("retention").as_deref() != Some("delete") {
            return Ok(false);
        }
        if self.store.meeting(id)?.state != MeetingState::Ready || self.store.segments(id)?.is_empty() {
            return Ok(false);
        }
        self.delete_audio(id)?;
        Ok(true)
    }

    /// Borra los WAV y devuelve los bytes liberados.
    fn delete_audio(&self, id: MeetingId) -> anyhow::Result<u64> {
        let dir = self.meeting_dir(id);
        let mut freed = 0;
        for wav in self.tracks {
            let p = dir.join(wav);
            if let Ok(meta) = std::fs::metadata(&p) {
                std::fs::remove_file(&p)?;
                freed += meta.len();
            }
        }
        self.store.set_audio_retained(id, false)?;
        Ok(freed)
    }

    /// Reuniones `Ready` con audio y al menos `min_age` segundos, con el tamaño de sus WAV.
    fn old_ready_audio(&self, min_age: i64) -> anyhow::Result<Vec<(MeetingId, u64)>> {
        let now = jiff::Timestamp::now().as_second();
        let dir_size = |id| {
            (self.tracks.iter())
                .filter_map(|w| std::fs::metadata(self.meeting_dir(id).join(w)).ok())
                .map(|m| m.len())
                .sum()
        };
        Ok(self
            .store
            .meetings("")?
            .into_iter()
            .filter(|m| m.state == MeetingState::Ready && m.audio_retained && now - m.created_at >= min_age)
            .map(|m| (m.id, dir_size(m.id)))
            .collect())
    }

    pub fn reclaimable_bytes(&self, min_age: i64) -> u64 {
        self.old_ready_audio(min_age).map_or(0, |v| v.iter().map(|(_, b)| b).sum())
    }

    /// "Liberar espacio": borra el audio de las reuniones `Ready` antiguas.
    pub fn free_space(&self, min_age: i64) -> anyhow::Result<u64> {
        let mut freed = 0;
        for (id, _) in self.old_ready_audio(min_age)? {
            freed += self.delete_audio(id)?;
        }
        Ok(freed)
    }

    /// Borra la reunión (filas, FTS y carpeta). No mientras se graba o se procesa.
    pub fn delete(&self, id: MeetingId) -> anyhow::Result<()> {
        if matches!(
            self.store.meeting(id)?.state,
            MeetingState::Recording
                | MeetingState::Paused
                | MeetingState::Processing
                | MeetingState::Summarizing
                | MeetingState::Retranscribing
        ) {
            bail!("no se puede eliminar una reunión que se está grabando o procesando");
        }
        self.store.delete_meeting(id)?;
        match std::fs::remove_dir_all(self.meeting_dir(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Tras un cierre forzado: repara los WAV de las grabaciones cortadas y devuelve los
    /// trabajos pendientes (procesar o resumir) de todo lo que quedó a medias.
    pub fn recover(&self) -> anyhow::Result<Vec<Job>> {
        let mut jobs = Vec::new();
        for m in self.store.unfinished_meetings()? {
            let mut state = m.state.clone();
            if matches!(state, MeetingState::Recording | MeetingState::Paused) {
                let dir = self.meeting_dir(m.id);
                let mut secs = 0.0;
                let mut err = None;
                for wav in self.tracks {
                    match lira_core::wav::repair_wav(&dir.join(wav)) {
                        Ok(s) => secs = f64::max(secs, s),
                        Err(e) => err = Some(format!("{wav}: {e}")),
                    }
                }
                self.store.set_duration(m.id, secs)?;
                state = self.apply(m.id, Event::Stop)?;
                if let Some(e) = err {
                    state = self.apply(m.id, Event::Fail(format!("audio irrecuperable ({e})")))?;
                }
            }
            // No se relanza sola: con una API volvería a costar.
            if state == MeetingState::Retranscribing {
                state = self.retranscribe_failed(m.id, "se interrumpió la retranscripción".into())?;
            }
            jobs.extend(Job::for_state(m.id, &state));
        }
        Ok(jobs)
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        self.store.setting(key).ok().flatten()
    }

    /// Motor de la reunión (realtime) o, si no tiene, el de Ajustes.
    pub fn engine_id(&self, id: MeetingId) -> String {
        (self.store.meeting(id).ok().and_then(|m| m.engine))
            .or_else(|| self.setting("engine"))
            .unwrap_or_else(|| "whisper".into())
    }

    pub fn pipeline_config(&self, id: MeetingId) -> PipelineConfig {
        PipelineConfig {
            engine: Engine::from_id(&self.engine_id(id)).unwrap_or_default(),
            language: self.store.meeting(id).ok().and_then(|m| m.language),
            fast_diarization: false,
        }
    }

    pub fn provider_config(&self) -> ProviderConfig {
        let kind = match self.setting("provider").as_deref() {
            Some("openai") => ProviderKind::OpenAi,
            Some("bedrock") => ProviderKind::Bedrock,
            _ => ProviderKind::Anthropic,
        };
        self.provider_config_for(kind)
    }

    /// Configuración guardada en Ajustes para un proveedor concreto.
    pub fn provider_config_for(&self, kind: ProviderKind) -> ProviderConfig {
        let model = self
            .setting(&format!("model.{}", kind.as_str()))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| default_model(kind).into());
        ProviderConfig {
            kind,
            model,
            base_url: None,
            api_key: None,
            aws_profile: self.setting("aws_profile").filter(|s| !s.is_empty()),
            aws_region: self.setting("aws_region").filter(|s| !s.is_empty()),
            context_limit: self
                .setting(&format!("context_limit.{}", kind.as_str()))
                .and_then(|s| s.parse().ok())
                .unwrap_or(default_context_limit(kind)),
            max_output_tokens: 16_000,
        }
    }

    /// Entrada del LLM: transcripción (con nombres de hablante si se renombraron) y notas.
    pub fn summary_input(&self, id: MeetingId) -> anyhow::Result<SummaryInput> {
        let speakers = self.store.speakers(id)?;
        let mut transcript = self.store.segments(id)?;
        for s in &mut transcript {
            if let Some(name) = (speakers.iter())
                .find(|sp| sp.label == s.speaker)
                .and_then(|sp| sp.display_name.clone())
            {
                s.speaker = name;
            }
        }
        Ok(SummaryInput {
            transcript,
            user_notes: self.store.notes(id)?,
            language: self.store.meeting(id)?.language,
            extra_instructions: None,
        })
    }
}

pub fn default_model(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Anthropic => anthropic::DEFAULT_MODEL,
        ProviderKind::Bedrock => bedrock_http::DEFAULT_MODEL,
        ProviderKind::OpenAi => "",
    }
}

/// Igual que `lira-summarize`: Claude 5.6 tiene 1M; para OpenAI se asume 128k.
pub fn default_context_limit(kind: ProviderKind) -> usize {
    match kind {
        ProviderKind::OpenAi => 128_000,
        _ => 1_000_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{Source, paths};
    use std::time::Instant;

    const TRACKS: &[&str] = &[paths::MIC_WAV, paths::SYSTEM_WAV];

    struct Fake(lira_core::MeetingClock);

    impl Capture for Fake {
        fn pause(&mut self) {
            self.0.pause();
        }
        fn resume(&mut self) {
            self.0.resume();
        }
        fn elapsed(&self) -> Duration {
            self.0.now_meeting()
        }
        fn stop(self: Box<Self>) -> anyhow::Result<f64> {
            Ok(42.0)
        }
    }

    fn fake_start(_: &Path) -> anyhow::Result<Box<dyn Capture>> {
        Ok(Box::new(Fake(lira_core::MeetingClock::start_at(Instant::now()))))
    }

    fn core() -> Core {
        let root = std::env::temp_dir().join(format!("lira-orch-{}", MeetingId::new()));
        Core::new(Store::open_in_memory().unwrap(), root, TRACKS, Box::new(fake_start))
    }

    fn state(c: &Core, id: MeetingId) -> MeetingState {
        c.store.meeting(id).unwrap().state
    }

    #[test]
    fn record_pause_stop_queues_processing() {
        let mut c = core();
        let id = c.start(false).unwrap();
        assert!(c.start(false).is_err(), "una sola grabación a la vez");
        assert_eq!(state(&c, id), MeetingState::Recording);
        c.toggle_pause().unwrap();
        assert_eq!(state(&c, id), MeetingState::Paused);
        c.toggle_pause().unwrap();
        assert_eq!(state(&c, id), MeetingState::Recording);
        assert_eq!(c.stop().unwrap(), (id, Some(Job::Process(id))));
        assert_eq!(state(&c, id), MeetingState::Processing);
        assert_eq!(c.store.meeting(id).unwrap().duration_sec, 42.0);
        assert!(c.active.is_none());
    }

    /// Reunión con los dos WAV en disco, en el estado dado.
    fn with_audio(c: &Core, s: MeetingState) -> MeetingId {
        let id = MeetingId::new();
        c.store.create_meeting(id, &MeetingState::Recording).unwrap();
        c.store.set_state(id, &s).unwrap();
        let dir = c.meeting_dir(id);
        std::fs::create_dir_all(&dir).unwrap();
        for wav in [paths::MIC_WAV, paths::SYSTEM_WAV] {
            std::fs::write(dir.join(wav), [0u8; 100]).unwrap();
        }
        id
    }

    fn fail(stage: Stage) -> MeetingState {
        MeetingState::Error {
            stage,
            message: "x".into(),
        }
    }

    #[test]
    fn retry_requeues_failed_stage() {
        let mut c = core();
        let id = c.start(false).unwrap();
        c.stop().unwrap();
        c.apply(id, Event::ProcessingDone).unwrap();
        c.apply(id, Event::Fail("429".into())).unwrap();
        assert!(c.retry(id, Stage::Processing).is_err(), "solo la etapa que falló");
        // El resumen se reintenta con los segmentos guardados: no se encola el ASR.
        assert_eq!(c.retry(id, Stage::Summarizing).unwrap(), Some(Job::Summarize(id)));
        assert_eq!(state(&c, id), MeetingState::Summarizing);
    }

    #[test]
    fn retry_processing_fails_then_succeeds_and_needs_audio() {
        let c = core();
        let id = with_audio(&c, MeetingState::Processing);
        c.apply(id, Event::Fail("ASR".into())).unwrap();
        assert_eq!(c.retry(id, Stage::Processing).unwrap(), Some(Job::Process(id)));
        assert_eq!(c.apply(id, Event::ProcessingDone).unwrap(), MeetingState::Summarizing);

        let gone = MeetingId::new();
        c.store.create_meeting(gone, &MeetingState::Processing).unwrap();
        c.apply(gone, Event::Fail("x".into())).unwrap();
        assert!(!c.has_audio(gone));
        assert!(c.retry(gone, Stage::Processing).is_err());
        assert_eq!(state(&c, gone), fail(Stage::Processing), "no cambia de estado");
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    fn seg() -> lira_core::Segment {
        lira_core::Segment {
            id: 1,
            source: Source::Mic,
            speaker: "Yo".into(),
            start: 0.0,
            end: 1.0,
            text: "hola".into(),
        }
    }

    #[test]
    fn retranscribe_never_queues_summary_and_failure_keeps_transcript() {
        let mut c = core();
        let id = with_audio(&c, MeetingState::Ready);
        c.store.save_transcript(id, &[seg()], &[]).unwrap();
        c.retranscribe(id).unwrap();
        assert!(c.retranscribe(id).is_err(), "ya hay una en curso");
        assert!(c.delete(id).is_err());
        let s = c.apply(id, Event::ProcessingDone).unwrap();
        assert_eq!((Job::for_state(id, &s), s), (None, MeetingState::Ready));

        c.retranscribe(id).unwrap();
        assert_eq!(c.retranscribe_failed(id, "red".into()).unwrap(), MeetingState::Ready);
        assert_eq!(c.store.segments(id).unwrap(), [seg()]);

        // Cierre a mitad: al reabrir no se relanza.
        c.retranscribe(id).unwrap();
        assert!(c.recover().unwrap().is_empty());
        assert_eq!(state(&c, id), MeetingState::Ready);

        // Sin transcripción previa vuelve al error reintentable.
        let failed = with_audio(&c, fail(Stage::Processing));
        c.retranscribe(failed).unwrap();
        assert_eq!(c.retranscribe_failed(failed, "x".into()).unwrap(), fail(Stage::Processing));

        c.delete_audio(id).unwrap();
        assert!(c.retranscribe(id).is_err(), "sin audio");
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    #[test]
    fn realtime_meeting_ignores_the_engine_in_settings() {
        let mut c = core();
        c.store.set_setting("engine", "openai").unwrap();
        let live = c.start(true).unwrap();
        c.stop().unwrap();
        let normal = c.start(false).unwrap();
        assert_eq!(c.pipeline_config(live).engine, Engine::TinyAsr);
        assert_eq!(c.pipeline_config(normal).engine, Engine::Cloud(lira_pipeline::Cloud::OpenAi));
    }

    #[test]
    fn retention_never_deletes_audio_unless_ready() {
        let mut c = core();
        c.store.set_setting("retention", "delete").unwrap();
        let seg = seg();
        for s in [
            MeetingState::Idle,
            MeetingState::Recording,
            MeetingState::Paused,
            MeetingState::Processing,
            MeetingState::Summarizing,
            MeetingState::Retranscribing,
            fail(Stage::Processing),
            fail(Stage::Summarizing),
        ] {
            let id = with_audio(&c, s.clone());
            c.store.save_transcript(id, std::slice::from_ref(&seg), &[]).unwrap();
            assert!(!c.apply_retention(id).unwrap(), "{s:?}");
            assert!(c.has_audio(id), "{s:?} conserva el audio");
            assert!(c.store.meeting(id).unwrap().audio_retained);
            assert_eq!(c.free_space(0).unwrap(), 0, "Liberar espacio ignora {s:?}");
            assert!(c.has_audio(id));
        }
        // Ready sin transcripción guardada tampoco.
        let empty = with_audio(&c, MeetingState::Ready);
        assert!(!c.apply_retention(empty).unwrap());
        assert!(c.has_audio(empty));

        let ready = with_audio(&c, MeetingState::Ready);
        c.store.save_transcript(ready, &[seg], &[]).unwrap();
        c.store.set_setting("retention", "keep").unwrap();
        assert!(!c.apply_retention(ready).unwrap(), "con Conservar no se borra");
        c.store.set_setting("retention", "delete").unwrap();
        assert!(c.apply_retention(ready).unwrap());
        assert!(!c.has_audio(ready));
        assert!(!c.store.meeting(ready).unwrap().audio_retained);
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    #[test]
    fn free_space_only_old_ready_meetings() {
        let c = core();
        let ready = with_audio(&c, MeetingState::Ready);
        let failed = with_audio(&c, fail(Stage::Summarizing));
        assert_eq!(c.reclaimable_bytes(30 * 86_400), 0, "recientes no cuentan");
        assert_eq!(c.reclaimable_bytes(0), 200);
        assert_eq!(c.free_space(0).unwrap(), 200);
        assert!(!c.has_audio(ready));
        assert!(c.has_audio(failed));
        assert_eq!(c.free_space(0).unwrap(), 0, "ya no queda audio retenido");
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    #[test]
    fn delete_removes_rows_and_folder_but_not_while_busy() {
        let c = core();
        let busy = with_audio(&c, MeetingState::Processing);
        assert!(c.delete(busy).is_err());
        assert!(c.has_audio(busy));
        let id = with_audio(&c, MeetingState::Ready);
        c.delete(id).unwrap();
        assert!(!c.meeting_dir(id).exists());
        assert!(c.store.meeting(id).is_err());
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    #[test]
    fn recover_repairs_cut_recordings_and_requeues() {
        let c = core();
        let cut = MeetingId::new();
        let summarizing = MeetingId::new();
        c.store.create_meeting(cut, &MeetingState::Recording).unwrap();
        c.store.create_meeting(summarizing, &MeetingState::Summarizing).unwrap();
        // WAV de 0,5 s a 48 kHz sin cerrar: cabecera con tamaños a 0.
        let dir = c.meeting_dir(cut);
        std::fs::create_dir_all(&dir).unwrap();
        for wav in [paths::MIC_WAV, paths::SYSTEM_WAV] {
            write_cut_wav(&dir.join(wav), 24_000);
        }
        let mut jobs = c.recover().unwrap();
        jobs.sort_by_key(|j| format!("{j:?}"));
        assert_eq!(jobs, vec![Job::Process(cut), Job::Summarize(summarizing)]);
        assert_eq!(state(&c, cut), MeetingState::Processing);
        assert_eq!(c.store.meeting(cut).unwrap().duration_sec, 0.5);
        std::fs::remove_dir_all(&c.meetings_root).ok();
    }

    #[test]
    fn recover_without_audio_marks_error() {
        let c = core();
        let id = MeetingId::new();
        c.store.create_meeting(id, &MeetingState::Paused).unwrap();
        assert!(c.recover().unwrap().is_empty());
        assert!(matches!(
            state(&c, id),
            MeetingState::Error {
                stage: Stage::Processing,
                ..
            }
        ));
    }

    /// WAV f32 mono de 48 kHz con los tamaños a 0, como lo deja un cierre forzado.
    fn write_cut_wav(path: &Path, samples: usize) {
        let mut h = vec![0u8; 44 + samples * 4];
        h[..4].copy_from_slice(b"RIFF");
        h[8..16].copy_from_slice(b"WAVEfmt ");
        h[16..20].copy_from_slice(&16u32.to_le_bytes());
        h[20..22].copy_from_slice(&3u16.to_le_bytes()); // IEEE float
        h[22..24].copy_from_slice(&1u16.to_le_bytes());
        h[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        h[28..32].copy_from_slice(&(48_000u32 * 4).to_le_bytes());
        h[32..34].copy_from_slice(&4u16.to_le_bytes());
        h[34..36].copy_from_slice(&32u16.to_le_bytes());
        h[36..40].copy_from_slice(b"data");
        std::fs::write(path, h).unwrap();
    }
}
