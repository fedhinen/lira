//! Graba micrófono y sistema a dos WAV. Enter pausa/reanuda, `q` + Enter detiene.
use anyhow::{Context, bail};
use lira_capture::{CaptureError, Permission, Recorder};
use lira_core::{MeetingId, paths};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = match (args.next().as_deref(), args.next()) {
        (None, _) => paths::meeting_dir(MeetingId::new()),
        (Some("--out"), Some(d)) => PathBuf::from(d),
        _ => bail!("uso: lira-rec [--out DIR]"),
    };

    println!("Permisos: {:?}", Recorder::check_permissions());
    let mut rec = match Recorder::start(&dir) {
        Err(CaptureError::PermissionDenied(p)) => {
            let why = match p {
                Permission::Screen => {
                    "Lira necesita «Grabación de pantalla y audio del sistema» para oír la otra parte de la llamada. \
                     Actívalo en Ajustes del Sistema › Privacidad y seguridad y vuelve a abrir la app."
                }
                Permission::Microphone => {
                    "Lira necesita el micrófono para grabar tu voz. \
                     Actívalo en Ajustes del Sistema › Privacidad y seguridad › Micrófono."
                }
            };
            bail!("permiso denegado ({p:?}): {why}");
        }
        r => r.context("no se pudo iniciar la grabación")?,
    };
    println!(
        "Grabando en {}\nEnter: pausar/reanudar · q + Enter: detener",
        dir.display()
    );

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(l) if l.trim() == "q" => break,
            Ok(_) if rec.is_paused() => rec.resume(),
            Ok(_) => rec.pause(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // stdin cerrado: se detiene para no perder los WAV.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let t = rec.elapsed().as_secs();
        let state = if rec.is_paused() {
            "en pausa"
        } else {
            "grabando"
        };
        println!(
            "{:02}:{:02}:{:02} {state} (bloques perdidos: {})",
            t / 3600,
            t / 60 % 60,
            t % 60,
            rec.dropped_blocks()
        );
    }

    let s = rec.stop()?;
    println!("{}", serde_json::to_string_pretty(&s)?);
    Ok(())
}
