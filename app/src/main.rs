mod components;
mod orchestrator;
mod theme;
mod windows;

use gpui::{App, AssetSource, KeyBinding, Menu, MenuItem, SharedString, actions};
use std::borrow::Cow;
use lira_core::paths;
use orchestrator::Orchestrator;
use windows::{Windows, actions, meeting_view, with_main, with_main_now};

actions!(
    lira,
    [
        NewRecording,
        NewRealtimeRecording,
        TogglePause,
        Search,
        OpenSettings,
        Escape,
        ShowSummary,
        ShowNotes,
        ShowTranscript,
        ExportMeeting,
        RegenerateSummary,
        Retranscribe,
        DeleteMeeting,
        Quit
    ]
);

/// Iconos de Lucide más la marca de Lira (`brand/lira.svg`).
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match path {
            "brand/lira.svg" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/brand/lira.svg")))),
            _ => gpui_kit_assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_kit_assets::AllAssets.list(path)
    }
}

fn main() {
    let gallery = std::env::args().any(|a| a == "--gallery");
    // shortcut: embeds the whole Lucide catalog (~0.7 MB), move to icon_assets! if size matters.
    let app = gpui_platform::application().with_assets(Assets);
    // Clic en el Dock sin ventanas: reabre la principal.
    app.on_reopen(move |cx| {
        if !gallery {
            with_main_now(cx, |_, w, _| w.activate_window());
        }
    });
    app.run(move |cx: &mut App| {
            gpui_component::init(cx);
            theme::apply_component_theme(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            if gallery {
                windows::gallery::open(cx);
                cx.activate(true);
                return;
            }
            let store = match lira_store::Store::open(&paths::db_path()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("no se pudo abrir {}: {e}", paths::db_path().display());
                    cx.quit();
                    return;
                }
            };
            cx.set_global(Windows::default());
            Orchestrator::init(store, cx);
            bind_actions(cx);
            // Cerrar con una grabación en curso cierra los WAV; al reabrir se procesa.
            cx.on_app_quit(|cx| {
                let o = Orchestrator::global(cx);
                o.update(cx, |o, _| {
                    if o.recording().is_some() {
                        let _ = o.core.stop();
                    }
                });
                async {}
            })
            .detach();
            with_main_now(cx, |_, _, _| {});
            cx.activate(true);
        });
}

fn bind_actions(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewRecording, None),
        KeyBinding::new("cmd-shift-n", NewRealtimeRecording, None),
        KeyBinding::new("cmd-shift-p", TogglePause, None),
        KeyBinding::new("cmd-k", Search, None),
        KeyBinding::new("cmd-f", Search, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("escape", Escape, None),
        KeyBinding::new("cmd-1", ShowSummary, None),
        KeyBinding::new("cmd-2", ShowNotes, None),
        KeyBinding::new("cmd-3", ShowTranscript, None),
        KeyBinding::new("cmd-e", ExportMeeting, None),
        KeyBinding::new("cmd-r", RegenerateSummary, None),
        // En un campo de texto gana su propio ⌘⌫ (borrar hasta el inicio de línea).
        KeyBinding::new("cmd-backspace", DeleteMeeting, None),
    ]);
    fn record(realtime: bool, cx: &mut App) {
        if Orchestrator::global(cx).read(cx).recording().is_none() {
            windows::start_recording(realtime, cx);
        }
    }
    cx.on_action(|_: &NewRecording, cx| record(false, cx));
    cx.on_action(|_: &NewRealtimeRecording, cx| record(true, cx));
    cx.on_action(|_: &TogglePause, cx| windows::toggle_pause(cx));
    cx.on_action(|_: &Search, cx| with_main(cx, |mw, w, cx| mw.focus_search(w, cx)));
    cx.on_action(|_: &OpenSettings, cx| with_main(cx, |mw, w, cx| mw.show_settings(w, cx)));
    cx.on_action(|_: &Escape, cx| with_main(cx, |mw, w, cx| mw.escape(w, cx)));
    fn tab(t: usize) -> impl Fn(&mut App) {
        move |cx| with_main(cx, move |mw, w, cx| mw.set_tab(t, w, cx))
    }
    let (s, n, t) = (tab(meeting_view::SUMMARY), tab(meeting_view::NOTES), tab(meeting_view::TRANSCRIPT));
    cx.on_action(move |_: &ShowSummary, cx| s(cx));
    cx.on_action(move |_: &ShowNotes, cx| n(cx));
    cx.on_action(move |_: &ShowTranscript, cx| t(cx));
    // Sobre la reunión abierta en la ventana principal.
    fn on_meeting(f: fn(lira_core::MeetingId, &mut App)) -> impl Fn(&mut App) {
        move |cx| {
            with_main(cx, move |mw, _, cx| {
                if let Some(id) = mw.current_meeting(cx) {
                    f(id, cx);
                }
            })
        }
    }
    let (e, r, t, d) = (
        on_meeting(actions::export),
        on_meeting(actions::open_regenerate),
        on_meeting(actions::open_retranscribe),
        on_meeting(actions::open_delete),
    );
    cx.on_action(move |_: &ExportMeeting, cx| e(cx));
    cx.on_action(move |_: &RegenerateSummary, cx| r(cx));
    cx.on_action(move |_: &Retranscribe, cx| t(cx));
    cx.on_action(move |_: &DeleteMeeting, cx| d(cx));
    cx.set_menus([
        Menu::new("Lira").items([
            MenuItem::action("Ajustes…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Salir de Lira", Quit),
        ]),
        Menu::new("Grabación").items([
            MenuItem::action("Nueva grabación", NewRecording),
            MenuItem::action("Grabar con texto en vivo", NewRealtimeRecording),
            MenuItem::action("Pausar o reanudar", TogglePause),
        ]),
        Menu::new("Reunión").items([
            MenuItem::action("Exportar…", ExportMeeting),
            MenuItem::action("Transcribir de nuevo…", Retranscribe),
            MenuItem::action("Resumir de nuevo…", RegenerateSummary),
            MenuItem::separator(),
            MenuItem::action("Eliminar…", DeleteMeeting),
        ]),
        Menu::new("Ver").items([
            MenuItem::action("Buscar", Search),
            MenuItem::separator(),
            MenuItem::action("Resumen", ShowSummary),
            MenuItem::action("Notas", ShowNotes),
            MenuItem::action("Transcripción", ShowTranscript),
        ]),
    ]);
}
