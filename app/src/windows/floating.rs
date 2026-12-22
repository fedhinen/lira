//! Flotante de grabación: NSPanel no activante (gpui `WindowKind::PopUp`), visible en
//! todos los espacios, opaco, arrastrable desde el temporizador y con posición recordada.
use super::notes_for_current;
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    App, Bounds, Context, IntoElement, ParentElement, Pixels, Point, Render, Styled, Subscription,
    Task, Window, WindowBounds, WindowKind, WindowOptions, div, point, prelude::*,
    px, size,
};
use gpui_kit_assets::IconName;
use lira_core::MeetingState;
use std::time::Duration;

const SIZE: (f32, f32) = (232., 44.);
const POS_KEY: &str = "floating_pos";
/// Pide confirmación al detener a partir de 5 min.
const CONFIRM_AFTER: f64 = 300.0;

pub struct Floating {
    confirm: bool,
    closing: bool,
    save_pos: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

pub fn open(cx: &mut App) {
    let orch = Orchestrator::global(cx);
    let saved = orch.read(cx).core.setting(POS_KEY).and_then(|s| parse_pos(&s));
    let origin = saved.unwrap_or_else(|| default_origin(cx));
    let opts = WindowOptions {
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        titlebar: None,
        app_owns_titlebar_drag: true,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(SIZE.0), px(SIZE.1)),
        })),
        ..Default::default()
    };
    cx.open_window(opts, move |window, cx| {
        cx.new(|cx| {
            let subs = vec![
                cx.observe_in(&orch, window, |this: &mut Floating, orch, window, cx| {
                    // Se cierra solo cuando termina la grabación. Tras pulsar Detener el panel es
                    // la ventana key, y destruirlo así aborta AppKit (KVO de la Touch Bar): se
                    // pasa el foco a la principal y se cierra después.
                    if orch.read(cx).recording().is_none() && !this.closing {
                        this.closing = true;
                        super::with_main(cx, |_, w, _| w.activate_window());
                        let h = window.window_handle();
                        cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(Duration::from_millis(300)).await;
                            let _ = h.update(cx, |_, w, _| w.remove_window());
                        })
                        .detach();
                    }
                    cx.notify();
                }),
                cx.observe_window_bounds(window, |this: &mut Floating, window, cx| {
                    let o = window.bounds().origin;
                    // Al soltar: el último movimiento gana tras 500 ms sin cambios.
                    this.save_pos = Some(cx.spawn(async move |_, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        cx.update(|cx| {
                            let v = format!("{},{}", f32::from(o.x), f32::from(o.y));
                            let _ = Orchestrator::global(cx).read(cx).core.store.set_setting(POS_KEY, &v);
                        });
                    }));
                }),
            ];
            Floating {
                confirm: false,
                closing: false,
                save_pos: None,
                _subs: subs,
            }
        })
    })
    .detach_and_log_err(cx);
}

fn parse_pos(s: &str) -> Option<Point<Pixels>> {
    let (x, y) = s.split_once(',')?;
    Some(point(px(x.parse().ok()?), px(y.parse().ok()?)))
}

/// Arriba a la derecha de la pantalla principal, bajo la barra de menús.
fn default_origin(cx: &App) -> Point<Pixels> {
    let b = cx
        .primary_display()
        .map(|d| d.bounds())
        .unwrap_or(Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(900.))));
    point(b.right() - px(SIZE.0 + 24.), b.top() + px(48.))
}

impl Floating {
    fn stop(&mut self, cx: &mut Context<Self>) {
        let orch = Orchestrator::global(cx);
        let (long, dirty) = {
            let o = orch.read(cx);
            let secs = o.recording().and_then(|id| o.elapsed_for(id)).unwrap_or(0.0);
            (secs > CONFIRM_AFTER, o.unsaved_notes)
        };
        if (long || dirty) && !self.confirm {
            self.confirm = true;
            cx.notify();
            return;
        }
        super::stop_recording(cx);
    }
}

impl Render for Floating {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let o = Orchestrator::global(cx).read(cx);
        let id = o.recording();
        let paused = id
            .and_then(|id| o.core.store.meeting(id).ok())
            .is_some_and(|m| m.state == MeetingState::Paused);
        let secs = id.and_then(|id| o.elapsed_for(id)).unwrap_or(0.0);
        let panel = div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(12.))
            .pr(px(6.))
            .bg(c(SURFACE))
            .border_1()
            .border_color(c(BORDER))
            .rounded(R_XL)
            .shadow(shadow_lg())
            .text_size(px(13.))
            .text_color(c(INK));
        if self.confirm {
            return panel
                .child(body_strong().flex_1().child("¿Detener?"))
                .child(
                    button("confirm-stop", "Detener", Kind::Danger, None)
                        .on_click(cx.listener(|_, _, _, cx| super::stop_recording(cx))),
                )
                .child(
                    button("confirm-keep", "Seguir", Kind::Ghost, None).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.confirm = false;
                            cx.notify();
                        },
                    )),
                );
        }
        panel
            // Zona de arrastre: punto y temporizador.
            .child(
                div()
                    .id("drag")
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_grab()
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.start_window_move()
                    })
                    .child(if paused {
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(c(WARNING))
                            .into_any_element()
                    } else {
                        busy_dot("rec-dot", DANGER).into_any_element()
                    })
                    .child(
                        text_mono(div())
                            .text_size(px(13.))
                            .text_color(c(if paused { WARNING } else { INK }))
                            .child(super::tabs::notes::mmss(secs)),
                    ),
            )
            .child(
                icon_button(
                    "pause",
                    if paused { IconName::Play } else { IconName::Pause },
                    if paused { "Reanudar (⌘⇧P)" } else { "Pausar (⌘⇧P)" },
                )
                .on_click(|_, _, cx| {
                    Orchestrator::global(cx).update(cx, |o, cx| o.toggle_pause(cx))
                }),
            )
            .child(
                icon_button("notes", IconName::FileText, "Notas")
                    .on_click(|_, _, cx| notes_for_current(cx)),
            )
            .child(
                icon_button("stop", IconName::Square, "Detener")
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            )
    }
}
