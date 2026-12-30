//! `lira --gallery`: todos los componentes en una ventana, para revisarlos contra DESIGN.md.
use crate::components::*;
use crate::theme::*;
use gpui::{
    App, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, point, prelude::*, px, size,
};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit_assets::IconName;
use lira_core::{MeetingState, Stage};

pub struct Gallery {
    tab: usize,
    checked: bool,
    chip: usize,
    input: Entity<InputState>,
    notes: Entity<TextareaState>,
}

pub fn open(cx: &mut App) {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(760.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Lira · Galería".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(14.))),
        }),
        ..Default::default()
    };
    cx.open_window(opts, |window, cx| {
        cx.new(|cx| Gallery {
            tab: 0,
            checked: true,
            chip: 1,
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Buscar")),
            notes: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 6)
                    .default_value("# Agenda\n- [ ] Revisar presupuesto\n\nDecidimos lanzar el 15.")
            }),
        })
    })
    .detach();
}

fn row_title(t: &'static str) -> gpui::Div {
    section_label().pt(px(12.)).child(t)
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let states = [
            MeetingState::Recording,
            MeetingState::Paused,
            MeetingState::Processing,
            MeetingState::Summarizing,
            MeetingState::Retranscribing,
            MeetingState::Ready,
            MeetingState::Error {
                stage: Stage::Summarizing,
                message: String::new(),
            },
        ];
        let view = cx.entity();
        div()
            .size_full()
            .flex()
            .bg(c(GROUND))
            .font_family(".SystemUIFont")
            .text_color(c(INK))
            .child(
                div()
                    .w(SIDEBAR_W)
                    .h_full()
                    .bg(c(SIDEBAR))
                    .border_r_1()
                    .border_color(c(HAIRLINE))
                    .pt(px(38.))
                    .px(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(section_label().px(px(7.)).pb(px(4.)).child("Hoy"))
                    .child(nav_item("n1", true).child("Seleccionado"))
                    .child(nav_item("n2", false).child("Normal"))
                    .child(
                        nav_item("n3", false)
                            .child(icon(IconName::Settings, 17., SECONDARY))
                            .child("Con icono"),
                    ),
            )
            .child(
                div()
                    .id("gallery-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .pt(px(40.))
                    .px(px(32.))
                    .pb(px(72.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(headline().child("Galería de componentes"))
                    .child(caption().child("Controles de 28 px  ·  radio 7  ·  contenedores de 10"))
                    .child(row_title("Botones"))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("b1", "Nueva grabación", Kind::Primary, Some(IconName::Mic)))
                            .child(button("b2", "Reintentar", Kind::Secondary, Some(IconName::RefreshCw)))
                            .child(button("b3", "Volver", Kind::Ghost, None))
                            .child(button("b4", "Eliminar", Kind::Danger, None))
                            .child(disabled(button("b5", "Deshabilitado", Kind::Primary, None), true))
                            .child(icon_button("i1", IconName::Pause, "Pausar"))
                            .child(icon_button("i2", IconName::FileText, "Notas"))
                            .child(icon_button("i3", IconName::Square, "Detener")),
                    )
                    .child(row_title("Segmentado"))
                    .child(div().w(px(320.)).child(segmented(
                        "seg",
                        &["Resumen", "Notas", "Transcripción"],
                        self.tab,
                        {
                            let view = view.clone();
                            move |i, _, cx| {
                                view.update(cx, |v, cx| {
                                    v.tab = i;
                                    cx.notify()
                                })
                            }
                        },
                    )))
                    .child(row_title("Chips y casilla"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(["OpenAI", "Anthropic", "Amazon Bedrock"].into_iter().enumerate().map(
                                |(i, l)| {
                                    chip(("chip", i), l, self.chip == i).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.chip = i;
                                            cx.notify()
                                        },
                                    ))
                                },
                            ))
                            .child(checkbox("cb", self.checked).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.checked = !this.checked;
                                    cx.notify()
                                },
                            ))),
                    )
                    .child(row_title("Campos"))
                    .child(div().w(px(280.)).child(field("Búsqueda", Input::new(&self.input))))
                    .child(div().w(px(480.)).child(field("Notas", Textarea::new(&self.notes))))
                    .child(row_title("Estados"))
                    .child(div().flex().gap(px(16.)).children(states.iter().map(|s| {
                        let (color, word) = state_label(s);
                        status_dot(color, word)
                    })))
                    .child(div().flex().items_center().gap(px(8.)).child(busy_dot("busy", DANGER)).child(caption().child("Punto pulsante")))
                    .child(row_title("Lista agrupada"))
                    .child(group(
                        Some("Esta semana".into()),
                        (0..3usize).map(|i| {
                            list_row(("row", i), i == 0)
                                .child(div().size(px(32.)).rounded(R_MD).bg(c(TILE_NEUTRAL)).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .child(body_strong().child("Revisión semanal"))
                                        .child(caption().child("32 min  ·  Lista")),
                                )
                                .child(div().w(px(150.)).child(status_dot(SUCCESS, "Lista")))
                                .child(button(("open", i), "Abrir", Kind::Secondary, None))
                                .into_any_element()
                        }),
                    ))
                    .child(row_title("Avisos"))
                    .child(banner_warning(
                        "No se pudo resumir: límite de peticiones del proveedor",
                        button("retry", "Reintentar", Kind::Secondary, None),
                    ))
                    .child(inline_error("La clave no es válida."))
                    .child(row_title("Estado vacío"))
                    .child(empty_state(
                        "Transcribiendo… 42 %",
                        "La transcripción aparecerá cuando termine el procesamiento.",
                    ))
                    .child(row_title("Toast"))
                    .child(
                        div()
                            .relative()
                            .h(px(64.))
                            .child(toast("Clave guardada en el llavero.".into(), ToastKind::Success, |_, _| {})),
                    ),
            )
    }
}
