use super::{Kind, button, icon};
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, App, ElementId, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*, pulsating_between, px,
};
use gpui_kit_assets::IconName;
use lira_core::MeetingState;
use std::time::Duration;

/// Punto de 7 px y palabra: el color nunca va solo.
pub fn status_dot(color: u32, word: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(c(SECONDARY))
        .child(div().size(px(7.)).rounded_full().bg(c(color)))
        .child(word.into())
}

pub fn state_label(s: &MeetingState) -> (u32, &'static str) {
    match s {
        MeetingState::Idle => (TERTIARY, "Nueva"),
        MeetingState::Recording => (DANGER, "Grabando"),
        MeetingState::Paused => (WARNING, "En pausa"),
        MeetingState::Processing => (TERTIARY, "Procesando…"),
        MeetingState::Summarizing => (TERTIARY, "Resumiendo…"),
        MeetingState::Retranscribing => (TERTIARY, "Retranscribiendo…"),
        MeetingState::Ready => (SUCCESS, "Lista"),
        MeetingState::Error { .. } => (DANGER, "Error"),
    }
}

/// Punto pulsante de 8 px (900 ms, opacidad 0.35–1).
pub fn busy_dot(id: impl Into<ElementId>, color: u32) -> impl IntoElement {
    div()
        .size(px(8.))
        .rounded_full()
        .flex_none()
        .bg(c(color))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_easing(pulsating_between(0.35, 1.)),
            |d, t| d.opacity(t),
        )
}

#[derive(Clone, PartialEq)]
pub enum ToastKind {
    Success,
    Error,
    Info,
}

/// Toast centrado abajo: superficie, borde, radio 10, sombra lg.
pub fn toast(
    text: SharedString,
    kind: ToastKind,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(20.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .py(px(10.))
                .rounded(R_XL)
                .bg(c(SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .shadow(shadow_lg())
                .text_size(px(13.))
                .text_color(c(INK))
                .when(kind == ToastKind::Success, |d| {
                    d.child(icon(IconName::Check, 16., ACCENT))
                })
                .when(kind == ToastKind::Error, |d| {
                    d.child(icon(IconName::CircleAlert, 16., DANGER))
                })
                .child(div().max_w(px(440.)).child(text))
                .when(kind != ToastKind::Success, |d| {
                    d.child(
                        button("toast-close", "Cerrar", Kind::Ghost, None)
                            .on_click(move |_, w, cx| on_close(w, cx)),
                    )
                }),
        )
}

/// Estado vacío: caja blanca, 56 px de padding vertical, título y explicación.
pub fn empty_state(title: impl Into<SharedString>, body_text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .py(px(56.))
        .px(px(20.))
        .rounded(R_XL)
        .bg(c(SURFACE))
        .border_1()
        .border_color(c(HAIRLINE))
        .child(body_strong().child(title.into()))
        .child(caption().max_w(px(380.)).text_center().child(body_text.into()))
}

/// Símbolo de Lira en tinta de marca (`brand/lira.svg`).
pub fn brand_mark(size: f32) -> gpui::Svg {
    gpui::svg().path("brand/lira.svg").size(px(size)).flex_none().text_color(c(BRAND_INK))
}

/// Banner de aviso: fondo ámbar suave, borde, radio 9, texto 500 y una acción.
pub fn banner_warning(text: impl Into<SharedString>, action: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(16.))
        .py(px(8.))
        .rounded(R_LG)
        .bg(c(WARNING_SOFT))
        .border_1()
        .border_color(c(WARNING_EDGE))
        .child(icon(IconName::TriangleAlert, 16., WARNING))
        .child(body_strong().flex_1().min_w_0().child(text.into()))
        .child(action)
}

/// Error en línea dentro de formularios.
pub fn inline_error(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(12.))
        .py(px(10.))
        .rounded(R_LG)
        .bg(c(DANGER_SOFT))
        .border_1()
        .border_color(c(DANGER_EDGE))
        .child(icon(IconName::CircleAlert, 16., DANGER))
        .child(body().flex_1().min_w_0().child(text.into()))
}

/// Diálogo modal: velo sobre la ventana y tarjeta de 440 px con título, cuerpo y pie.
/// El pie lleva la acción de peligro a la izquierda y las demás a la derecha.
pub fn dialog_frame(
    title: impl Into<SharedString>,
    body: impl IntoElement,
    danger: Option<gpui::AnyElement>,
    actions: Vec<gpui::AnyElement>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id("dialog-scrim")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x1C1C1F33))
        // El velo se traga los clics para que no lleguen a lo de debajo.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w(px(440.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(20.))
                .rounded(R_XL)
                .bg(c(SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .shadow(shadow_lg())
                .child(body_strong().text_size(px(15.)).child(title.into()))
                .child(body)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(danger)
                        .child(div().flex_1())
                        .children(actions),
                ),
        )
}
