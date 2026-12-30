//! Acciones sobre una reunión: el menú ⋯ (vista y historial), los atajos y el banner.
use super::dialogs::{ConfirmDelete, RegenerateDialog, RenameSpeakers, RetranscribeDialog};
use super::meeting_view::meeting_subtitle;
use super::with_main;
use crate::components::ToastKind;
use crate::orchestrator::Orchestrator;
use crate::{DeleteMeeting, ExportMeeting, RegenerateSummary, Retranscribe};
use gpui::{App, AppContext, ClipboardItem, Context, SharedString, Window};
use gpui_component::menu::{PopupMenu, PopupMenuItem};
use lira_core::{MeetingId, MeetingState, Stage};

fn toast(cx: &mut App, text: impl Into<SharedString>, kind: ToastKind) {
    let text = text.into();
    with_main(cx, move |mw, _, cx| mw.toast(text, kind, cx));
}

fn markdown(id: MeetingId, cx: &App) -> anyhow::Result<(String, String)> {
    let store = &Orchestrator::global(cx).read(cx).core.store;
    let m = store.meeting(id)?;
    let md = store.export_markdown(id, &meeting_subtitle(&m))?;
    let name = m.title.unwrap_or_else(|| "Reunión".into()).replace(['/', ':'], "-");
    Ok((md, format!("{name}.md")))
}

/// Exportar con el panel de guardado nativo.
pub fn export(id: MeetingId, cx: &mut App) {
    let (md, name) = match markdown(id, cx) {
        Ok(r) => r,
        Err(e) => return toast(cx, format!("No se pudo exportar: {e}"), ToastKind::Error),
    };
    let dir = std::env::home_dir().unwrap_or_default().join("Documents");
    let rx = cx.prompt_for_new_path(&dir, Some(&name));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = rx.await else { return };
        let r = std::fs::write(&path, md);
        cx.update(|cx| match r {
            Ok(()) => toast(cx, "Reunión exportada.", ToastKind::Success),
            Err(e) => toast(cx, format!("No se pudo guardar: {e}"), ToastKind::Error),
        });
    })
    .detach();
}

pub fn copy_markdown(id: MeetingId, cx: &mut App) {
    match markdown(id, cx) {
        Ok((md, _)) => {
            cx.write_to_clipboard(ClipboardItem::new_string(md));
            toast(cx, "Markdown copiado.", ToastKind::Success);
        }
        Err(e) => toast(cx, format!("No se pudo copiar: {e}"), ToastKind::Error),
    }
}

pub fn retry(id: MeetingId, stage: Stage, cx: &mut App) {
    Orchestrator::global(cx).update(cx, |o, cx| o.retry(id, stage, cx));
}

/// Resumir de nuevo solo tiene sentido con transcripción y sin otro trabajo en curso.
pub fn can_regenerate(id: MeetingId, cx: &App) -> bool {
    let store = &Orchestrator::global(cx).read(cx).core.store;
    let state_ok = store.meeting(id).is_ok_and(|m| {
        matches!(
            m.state,
            MeetingState::Ready
                | MeetingState::Error {
                    stage: Stage::Summarizing,
                    ..
                }
        )
    });
    state_ok && store.segments(id).is_ok_and(|s| !s.is_empty())
}

pub fn open_regenerate(id: MeetingId, cx: &mut App) {
    if !can_regenerate(id, cx) {
        return;
    }
    with_main(cx, move |mw, window, cx| {
        let v = cx.new(|cx| RegenerateDialog::new(id, window, cx));
        mw.open_dialog(v.into(), cx);
    });
}

/// Transcribir de nuevo necesita el audio y que no haya otro trabajo en curso.
pub fn can_retranscribe(id: MeetingId, cx: &App) -> bool {
    let core = &Orchestrator::global(cx).read(cx).core;
    core.has_audio(id)
        && (core.store.meeting(id))
            .is_ok_and(|m| matches!(m.state, MeetingState::Ready | MeetingState::Error { .. }))
}

pub fn open_retranscribe(id: MeetingId, cx: &mut App) {
    if !can_retranscribe(id, cx) {
        return;
    }
    with_main(cx, move |mw, _, cx| {
        let v = cx.new(|cx| RetranscribeDialog::new(id, cx));
        mw.open_dialog(v.into(), cx);
    });
}

pub fn open_rename(id: MeetingId, cx: &mut App) {
    with_main(cx, move |mw, window, cx| {
        let v = cx.new(|cx| RenameSpeakers::new(id, window, cx));
        mw.open_dialog(v.into(), cx);
    });
}

pub fn open_delete(id: MeetingId, cx: &mut App) {
    with_main(cx, move |mw, _, cx| {
        let v = cx.new(|cx| ConfirmDelete::new(id, cx));
        mw.open_dialog(v.into(), cx);
    });
}

fn restore(id: MeetingId, rowid: i64, cx: &mut App) {
    let r = Orchestrator::global(cx).update(cx, |o, cx| {
        cx.notify();
        o.core.store.restore_summary(id, rowid)
    });
    match r {
        Ok(()) => with_main(cx, |mw, window, cx| mw.reload_meeting(window, cx)),
        Err(e) => toast(cx, format!("No se pudo restaurar: {e}"), ToastKind::Error),
    }
}

/// Menú ⋯ de una reunión: el mismo en la cabecera y en el historial (clic secundario).
pub fn meeting_menu(
    menu: PopupMenu,
    id: MeetingId,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let o = Orchestrator::global(cx).read(cx);
    let Ok(m) = o.core.store.meeting(id) else {
        return menu;
    };
    let has_audio = o.core.has_audio(id);
    let has_speakers = o.core.store.speakers(id).is_ok_and(|s| !s.is_empty());
    let versions = o.core.store.summaries(id).unwrap_or_default();
    let busy = matches!(
        m.state,
        MeetingState::Recording
            | MeetingState::Paused
            | MeetingState::Processing
            | MeetingState::Summarizing
            | MeetingState::Retranscribing
    );
    let regen = can_regenerate(id, cx);
    let retranscribe = can_retranscribe(id, cx);
    let item = |label: &'static str, f: fn(MeetingId, &mut App)| {
        PopupMenuItem::new(label).on_click(move |_, _, cx| f(id, cx))
    };
    let label = if has_audio || busy {
        "Transcribir de nuevo…"
    } else {
        "Transcribir de nuevo… (el audio ya se borró)"
    };
    let mut menu = menu
        .item(
            item(label, open_retranscribe)
                .action(Box::new(Retranscribe))
                .disabled(!retranscribe),
        )
        .item(
            item("Resumir de nuevo…", open_regenerate)
                .action(Box::new(RegenerateSummary))
                .disabled(!regen),
        );
    if versions.len() > 1 {
        menu = menu.submenu("Versiones del resumen", window, cx, move |mut sub, _, _| {
            for (i, v) in versions.iter().enumerate() {
                let when = jiff::Timestamp::from_second(v.created_at)
                    .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%d/%m %H:%M").to_string())
                    .unwrap_or_default();
                let rowid = v.rowid;
                sub = sub.item(
                    PopupMenuItem::new(format!("{when} · {} · {}", v.provider, v.model))
                        .checked(i == 0)
                        .disabled(busy)
                        .on_click(move |_, _, cx| restore(id, rowid, cx)),
                );
            }
            sub
        });
    }
    menu = menu
        .item(item("Exportar…", export).action(Box::new(ExportMeeting)))
        .item(item("Copiar como Markdown", copy_markdown));
    match m.state {
        MeetingState::Error {
            stage: Stage::Processing,
            ..
        } => {
            let label = if has_audio {
                "Reintentar transcripción"
            } else {
                "Reintentar transcripción (el audio ya se borró)"
            };
            menu = menu.item(
                PopupMenuItem::new(label)
                    .disabled(!has_audio)
                    .on_click(move |_, _, cx| retry(id, Stage::Processing, cx)),
            );
        }
        MeetingState::Error {
            stage: Stage::Summarizing,
            ..
        } => {
            menu = menu.item(
                PopupMenuItem::new("Reintentar resumen")
                    .on_click(move |_, _, cx| retry(id, Stage::Summarizing, cx)),
            );
        }
        _ => {}
    }
    menu.item(item("Renombrar hablantes…", open_rename).disabled(!has_speakers))
        .separator()
        .item(
            item("Eliminar…", open_delete)
                .action(Box::new(DeleteMeeting))
                .danger()
                .disabled(busy),
        )
}
