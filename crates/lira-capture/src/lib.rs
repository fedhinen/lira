pub mod permissions;
mod stream;
pub mod writer;

use crossbeam_channel::{Sender, bounded};
use lira_core::{MeetingClock, Pause, paths};
pub use permissions::{AuthStatus, Permission, PermissionStatus};
use screencapturekit::prelude::{SCError, SCStream};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use writer::{Msg, SAMPLE_RATE, WriterStats};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("ScreenCaptureKit: {0}")]
    Stream(#[from] SCError),
    #[error("no hay ningún display disponible")]
    NoDisplay,
    #[error("el hilo escritor terminó de forma inesperada")]
    WriterPanicked,
    #[error("permiso denegado: {0:?}")]
    PermissionDenied(Permission),
}

/// Metadatos de la sesión; se guardan en `capture.json`.
#[derive(Debug, Clone, Serialize)]
pub struct CaptureSummary {
    /// Segundos Unix al iniciar.
    pub started_at: u64,
    pub duration_meeting_sec: f64,
    /// Duración real de cada WAV (iguales tras la parada).
    pub wav_duration_sec: f64,
    pub pauses: Vec<Pause>,
    pub dropped_blocks: u64,
    pub sample_rate: u32,
}

pub struct Recorder {
    dir: PathBuf,
    stream: SCStream,
    tx: Sender<Msg>,
    writer: JoinHandle<Result<WriterStats, hound::Error>>,
    clock: MeetingClock,
    started_at: SystemTime,
    dropped: Arc<AtomicU64>,
}

impl Recorder {
    pub fn check_permissions() -> PermissionStatus {
        permissions::check()
    }

    /// Abre el stream y empieza a escribir `mic.wav` y `system.wav` en `dir`.
    /// Falla con `PermissionDenied` sin abrir el stream si falta un permiso.
    pub fn start(dir: &Path) -> Result<Self, CaptureError> {
        permissions::ensure()?;
        std::fs::create_dir_all(dir)?;
        let (tx, rx) = bounded(64);
        let dropped = Arc::new(AtomicU64::new(0));
        let stream = stream::open(&tx, &dropped)?;
        let wdir = dir.to_path_buf();
        let writer = std::thread::Builder::new()
            .name("lira-writer".into())
            .spawn(move || writer::run(rx, &wdir))?;
        stream.start_capture()?;
        Ok(Self {
            dir: dir.to_path_buf(),
            stream,
            tx,
            writer,
            clock: MeetingClock::start(),
            started_at: SystemTime::now(),
            dropped,
        })
    }

    /// El stream sigue abierto: el escritor descarta lo que llegue hasta `resume`.
    pub fn pause(&mut self) {
        if self.clock.pause() {
            // Envío bloqueante: un mensaje de control no se puede perder.
            let _ = self.tx.send(Msg::Pause);
        }
    }

    pub fn resume(&mut self) {
        if self.clock.resume() {
            let _ = self.tx.send(Msg::Resume);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    /// Tiempo de reunión (sin pausas).
    pub fn elapsed(&self) -> Duration {
        self.clock.now_meeting()
    }

    pub fn dropped_blocks(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) -> Result<CaptureSummary, CaptureError> {
        // Cerrar una pausa abierta para que cuente en `pauses`.
        self.clock.resume();
        let stopped = self.stream.stop_capture();
        let _ = self.tx.send(Msg::Stop);
        // Los WAV se cierran aunque falle la parada del stream.
        let stats = self
            .writer
            .join()
            .map_err(|_| CaptureError::WriterPanicked)??;
        stopped?;
        let summary = CaptureSummary {
            started_at: self
                .started_at
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            duration_meeting_sec: self.clock.now_meeting().as_secs_f64(),
            wav_duration_sec: stats.samples as f64 / f64::from(SAMPLE_RATE),
            pauses: self.clock.pauses().to_vec(),
            dropped_blocks: self.dropped.load(Ordering::Relaxed),
            sample_rate: SAMPLE_RATE,
        };
        let json = serde_json::to_vec_pretty(&summary).map_err(std::io::Error::other)?;
        std::fs::write(self.dir.join(paths::CAPTURE_JSON), json)?;
        Ok(summary)
    }
}
