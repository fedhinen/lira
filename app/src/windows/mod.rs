pub mod actions;
pub mod dialogs;
pub mod floating;
pub mod gallery;
pub mod main_window;
pub mod meeting_view;
pub mod onboarding;
pub mod settings;
pub mod tabs;

use crate::components::ToastKind;
use crate::orchestrator::Orchestrator;
use gpui::{App, Global, Window, WindowHandle};
use lira_capture::CaptureError;
use main_window::MainWindow;

#[derive(Default)]
pub struct Windows {
    pub main: Option<WindowHandle<MainWindow>>,
}

impl Global for Windows {}

/// Ejecuta `f` sobre la ventana principal; la abre si no existe o se cerró. Se difiere
/// porque durante un clic en la propia ventana principal esta no se puede actualizar.
pub fn with_main(
    cx: &mut App,
    f: impl FnOnce(&mut MainWindow, &mut Window, &mut gpui::Context<MainWindow>) + 'static,
) {
    cx.defer(move |cx| with_main_now(cx, f));
}

/// Como `with_main`, sin diferir. Al arrancar o al reabrir no hay ciclo de efectos en
/// curso y un `defer` no se ejecutaría hasta el siguiente evento (sin ventana, nunca).
pub fn with_main_now(
    cx: &mut App,
    f: impl FnOnce(&mut MainWindow, &mut Window, &mut gpui::Context<MainWindow>) + 'static,
) {
    let mut f = Some(f);
    if let Some(h) = cx.global::<Windows>().main
        && h.update(cx, |v, w, cx| (f.take().unwrap())(v, w, cx)).is_ok()
    {
        return;
    }
    let opening = main_window::open(cx);
    cx.spawn(async move |cx| {
        let h = match opening.await {
            Ok(h) => h,
            Err(e) => return eprintln!("no se pudo abrir la ventana: {e:#}"),
        };
        cx.update(|cx| {
            cx.global_mut::<Windows>().main = Some(h);
            let _ = h.update(cx, |v, w, cx| (f.take().unwrap())(v, w, cx));
        });
    })
    .detach();
}

pub fn start_recording(realtime: bool, cx: &mut App) {
    let orch = Orchestrator::global(cx);
    match orch.update(cx, |o, cx| o.start(realtime, cx)) {
        Ok(id) => {
            floating::open(cx);
            let remind = orch.read(cx).core.setting("consent_reminder").as_deref() != Some("0");
            with_main(cx, move |mw, window, cx| {
                mw.show_meeting(id, meeting_view::NOTES, window, cx);
                if remind {
                    mw.toast(
                        "Recuerda avisar a los participantes de que estás grabando.",
                        ToastKind::Info,
                        cx,
                    );
                }
            });
        }
        Err(e) => {
            let denied = matches!(
                e.downcast_ref::<CaptureError>(),
                Some(CaptureError::PermissionDenied(_))
            );
            with_main(cx, move |mw, window, cx| {
                if denied {
                    mw.show_onboarding(window, cx);
                } else {
                    mw.toast(format!("No se pudo grabar: {e}"), ToastKind::Error, cx);
                }
            });
        }
    }
}

pub fn stop_recording(cx: &mut App) {
    // Las notas pendientes de guardar se escriben antes de encolar el resumen.
    if let Some(h) = cx.global::<Windows>().main {
        let _ = h.update(cx, |mw, _, cx| mw.flush_notes(cx));
    }
    Orchestrator::global(cx).update(cx, |o, cx| o.stop(cx));
}

pub fn toggle_pause(cx: &mut App) {
    Orchestrator::global(cx).update(cx, |o, cx| o.toggle_pause(cx));
}

/// Desde el flotante: lo único que activa la app, porque el usuario va a escribir.
pub fn notes_for_current(cx: &mut App) {
    let Some(id) = Orchestrator::global(cx).read(cx).recording() else {
        return;
    };
    cx.activate(true);
    with_main(cx, move |mw, window, cx| {
        window.activate_window();
        mw.show_meeting(id, meeting_view::NOTES, window, cx);
    });
}
