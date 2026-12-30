//! Flotante de grabación: NSPanel no activante (gpui `WindowKind::PopUp`), visible en
//! todos los espacios, opaco, arrastrable desde el temporizador y con posición recordada.
use super::notes_for_current;
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    App, Bounds, Context, FollowMode, IntoElement, ListAlignment, ListState, ParentElement, Pixels,
    Point, Render, Styled, Subscription, Task, Window, WindowBounds, WindowKind, WindowOptions, div,
    list, point, prelude::*, px, size,
};
use gpui_kit_assets::IconName;
use lira_core::{MeetingState, Source};
use objc2_app_kit::NSView;
use raw_window_handle::RawWindowHandle;
use std::time::Duration;

const SIZE: (f32, f32) = (232., 44.);
/// Desplegado con el texto en vivo (solo en realtime).
const EXPANDED: (f32, f32) = (360., 320.);
const POS_KEY: &str = "floating_pos";
/// Pide confirmación al detener a partir de 5 min.
const CONFIRM_AFTER: f64 = 300.0;

pub struct Floating {
    confirm: bool,
    closing: bool,
    expanded: bool,
    /// Posición antes de desplegar y la que tomó al desplegarse, para volver al plegar.
    home: Option<(Point<Pixels>, Point<Pixels>)>,
    /// Filas del texto en vivo: definitivas y, al final, provisionales.
    rows: ListState,
    committed: usize,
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
            let rows = ListState::new(0, ListAlignment::Top, px(200.));
            rows.set_follow_mode(FollowMode::Tail);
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
                    this.sync_rows(cx);
                    cx.notify();
                }),
                cx.observe_window_bounds(window, |this: &mut Floating, window, cx| {
                    let o = window.bounds().origin;
                    // El sitio que toma al desplegarse no lo eligió el usuario.
                    if this.home.is_some_and(|(_, placed)| near(o, placed)) {
                        return;
                    }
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
                expanded: false,
                home: None,
                rows,
                committed: 0,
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

/// Misma posición, salvo el redondeo de AppKit.
fn near(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() <= px(1.) && (a.y - b.y).abs() <= px(1.)
}

/// Cambia el tamaño dejando la esquina superior izquierda en `to`, sin salirse de la pantalla,
/// y devuelve dónde queda. `Window::resize` ancla la inferior y el panel crecería hacia arriba.
fn resize(window: &Window, (w, h): (f32, f32), to: Point<Pixels>, cx: &App) -> Point<Pixels> {
    let from = window.bounds().origin;
    // Sin importar el trait: taparía a `Window::window_handle`.
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).map(|h| h.as_raw());
    let Ok(RawWindowHandle::AppKit(handle)) = handle else {
        return from;
    };
    // SAFETY: gpui entrega el NSView vivo de esta ventana y estamos en el hilo principal.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let Some(win) = view.window() else {
        return from;
    };
    let (w, h) = (f64::from(w), f64::from(h));
    let mut f = win.frame();
    // En AppKit la y crece hacia arriba.
    let (x, top) = (f.origin.x, f.origin.y + f.size.height);
    f.origin.x = x + f64::from(to.x - from.x);
    f.origin.y = top - f64::from(to.y - from.y) - h;
    f.size.width = w;
    f.size.height = h;
    if let Some(screen) = win.screen() {
        let v = screen.visibleFrame();
        f.origin.x = f.origin.x.min(v.origin.x + v.size.width - w).max(v.origin.x);
        f.origin.y = f.origin.y.max(v.origin.y);
    }
    let placed = from + point(px((f.origin.x - x) as f32), px((top - f.origin.y - h) as f32));
    // Fuera del ciclo actual: AppKit avisa del cambio a gpui, que ahora está ocupado.
    cx.spawn(async move |_| win.setFrame_display(f, true)).detach();
    placed
}

/// Fila `i` del texto en vivo: `Yo` / `Otros` y el texto, en gris si aún puede cambiar.
fn live_row(i: usize, cx: &App) -> gpui::AnyElement {
    let Some(live) = &Orchestrator::global(cx).read(cx).live else {
        return div().into_any_element();
    };
    let firm = i < live.lines.len();
    let row = live.lines.get(i).or_else(|| live.partial.get(i - live.lines.len()));
    let Some((source, text)) = row else {
        return div().into_any_element();
    };
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(12.))
        .py(px(3.))
        .child(body_strong().w(px(40.)).flex_none().child(match source {
            Source::Mic => "Yo",
            Source::System => "Otros",
        }))
        .child(
            body()
                .flex_1()
                .min_w_0()
                .line_height(px(18.))
                .when(!firm, |d| d.text_color(c(TERTIARY)))
                .child(text.clone()),
        )
        .into_any_element()
}

impl Floating {
    fn toggle_text(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        let at = window.bounds().origin;
        if self.expanded {
            self.home = Some((at, resize(window, EXPANDED, at, cx)));
        } else {
            // Si lo arrastraron desplegado, se queda donde lo soltaron.
            let home = self.home.take().filter(|(_, placed)| near(at, *placed));
            resize(window, SIZE, home.map_or(at, |(home, _)| home), cx);
        }
        cx.notify();
    }

    /// Las filas definitivas no cambian: solo se vuelven a medir las del final.
    fn sync_rows(&mut self, cx: &App) {
        if let Some(live) = &Orchestrator::global(cx).read(cx).live {
            let total = live.lines.len() + live.partial.len();
            self.rows.splice(self.committed..self.rows.item_count(), total - self.committed);
            self.committed = live.lines.len();
        }
    }

    /// Texto en vivo o, si aún no hay, qué está pasando.
    fn live_text(&self, cx: &App) -> Option<gpui::Div> {
        let live = Orchestrator::global(cx).read(cx).live.as_ref()?;
        let empty = live.lines.is_empty() && live.partial.is_empty();
        let status = live.status.clone().or_else(|| empty.then(|| "Escuchando…".into()));
        let area = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c(HAIRLINE))
            .children(status.map(|s| caption().px(px(12.)).py(px(8.)).child(s)));
        Some(area.when(!empty, |d| {
            d.child(list(self.rows.clone(), |i, _, cx| live_row(i, cx)).flex_1().min_h_0().py(px(6.)))
        }))
    }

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
        let live = o.live.is_some();
        let text = self.expanded.then(|| self.live_text(cx)).flatten();
        let bar = div()
            .w_full()
            .h(px(SIZE.1 - 2.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(12.))
            .pr(px(6.));
        let panel = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(c(SURFACE))
            .border_1()
            .border_color(c(BORDER))
            .rounded(R_XL)
            .shadow(shadow_lg())
            .text_size(px(13.))
            .text_color(c(INK));
        if self.confirm {
            let bar = bar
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
            return panel.child(bar).children(text);
        }
        let bar = bar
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
            .when(live, |d| {
                d.child(
                    icon_button(
                        "live-text",
                        IconName::Captions,
                        if self.expanded { "Ocultar transcripción" } else { "Mostrar transcripción" },
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_text(window, cx))),
                )
            })
            .child(
                icon_button("notes", IconName::FileText, "Notas")
                    .on_click(|_, _, cx| notes_for_current(cx)),
            )
            .child(
                icon_button("stop", IconName::Square, "Detener")
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            );
        panel.child(bar).children(text)
    }
}
