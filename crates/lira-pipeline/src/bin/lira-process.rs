//! Procesa una carpeta de reunión y escribe `transcript.json` y `transcript.txt`.
use anyhow::{Context, bail};
use lira_pipeline::{Cloud, Engine, PipelineConfig, Transcript, clear_checkpoint, run};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

const USAGE: &str =
    "uso: lira-process <dir> [--engine parakeet|whisper|openai|groq|assemblyai] [--fast-diar] [--db PATH]
openai, groq y assemblyai envían el audio y leen la clave de LIRA_API_KEY";

fn main() -> anyhow::Result<()> {
    let mut dir = None;
    let mut db: Option<PathBuf> = None;
    let mut config = PipelineConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--engine" => {
                config.engine = match args.next().as_deref() {
                    Some("parakeet") => Engine::Parakeet,
                    Some("whisper") => Engine::Whisper,
                    Some(id) => Engine::Cloud(Cloud::from_id(id).context(USAGE)?),
                    None => bail!(USAGE),
                }
            }
            "--fast-diar" => config.fast_diarization = true,
            "--db" => db = Some(args.next().context(USAGE)?.into()),
            _ if dir.is_none() && !a.starts_with("--") => dir = Some(PathBuf::from(a)),
            _ => bail!(USAGE),
        }
    }
    let Some(dir) = dir else { bail!(USAGE) };
    let engine = config.engine;

    let (tx, rx) = mpsc::channel::<lira_pipeline::ProgressEvent>();
    let printer = std::thread::spawn(move || {
        // Una línea por cada 10 % de cada etapa y pista.
        let mut last = None;
        for e in rx {
            let key = (e.stage, e.track, (e.fraction * 10.0) as u32);
            if last != Some(key) {
                last = Some(key);
                let track = e.track.map_or(String::new(), |t| format!(" {t:?}"));
                eprintln!("{:?}{track}: {:.0} %", e.stage, e.fraction * 100.0);
            }
        }
    });

    let t0 = Instant::now();
    let key = std::env::var("LIRA_API_KEY").ok();
    let result = run(&dir, &config, key.as_deref().map(str::trim), &tx);
    drop(tx);
    printer.join().ok();
    let transcript = result.with_context(|| format!("procesando {}", dir.display()))?;

    std::fs::write(
        dir.join("transcript.json"),
        serde_json::to_string_pretty(&transcript)?,
    )?;
    std::fs::write(dir.join("transcript.txt"), to_text(&transcript))?;
    if let Some(db) = db {
        let id = lira_store::meeting_id_from_dir(&dir)
            .context("con --db, la carpeta debe llamarse como el id (uuid) de la reunión")?;
        let mut store = lira_store::Store::open(&db)?;
        store.ensure_meeting(id, &lira_core::MeetingState::Summarizing)?;
        store.save_transcript(id, &transcript.segments, &transcript.speakers)?;
        store.set_state(id, &lira_core::MeetingState::Summarizing)?;
    }
    clear_checkpoint(&dir);
    eprintln!(
        "{} segmentos en {:.1} s ({engine:?}) → {}",
        transcript.segments.len(),
        t0.elapsed().as_secs_f64(),
        dir.join("transcript.txt").display()
    );
    Ok(())
}

/// `[hh:mm:ss.s] [S12] Yo: texto`, una línea por segmento.
fn to_text(t: &Transcript) -> String {
    let mut out = String::new();
    for s in &t.segments {
        let secs = s.start;
        let _ = writeln!(
            out,
            "[{:02}:{:02}:{:04.1}] [S{}] {}: {}",
            (secs / 3600.0) as u32,
            (secs / 60.0) as u32 % 60,
            secs % 60.0,
            s.id,
            s.speaker,
            s.text
        );
    }
    out
}
