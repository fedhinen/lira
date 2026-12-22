use super::icon;
use crate::theme::*;
use gpui::{
    App, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use gpui_kit_assets::IconName;

/// Segmentado: pista #E9E9EC con 2 px de padding y radio 8; opciones de 26 px.
pub fn segmented(
    id: impl Into<ElementId>,
    options: &[&'static str],
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = std::rc::Rc::new(on_select);
    div()
        .id(id)
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(R_MD)
        .bg(c(SEGMENT_TRACK))
        .children(options.iter().enumerate().map(|(i, label)| {
            let on_select = on_select.clone();
            let on = i == selected;
            div()
                .id(i)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.))
                .px(px(12.))
                .rounded(R_XS)
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(on, |d| d.bg(c(SURFACE)).shadow(shadow_xs()).text_color(c(INK)))
                .when(!on, |d| {
                    d.text_color(c(SECONDARY))
                        .hover(|s| s.bg(c(SEGMENT_HOVER)))
                })
                .on_click(move |_, w, cx| on_select(i, w, cx))
                .child(*label)
        }))
}

/// Casilla de 16 px: azul con check blanco cuando está marcada.
pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .cursor_pointer()
        .when(checked, |d| {
            d.bg(c(ACCENT))
                .border_color(c(ACCENT))
                .child(icon(IconName::Check, 12., WHITE))
        })
        .when(!checked, |d| d.bg(c(SURFACE)).border_color(c(BORDER)))
}

/// Chip de opción: 30 px, padding 9, radio 7. Seleccionado: borde azul y fondo velo.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(30.))
        .px(px(9.))
        .rounded(R_SM)
        .border_1()
        .text_size(px(13.))
        .text_color(c(INK))
        .cursor_pointer()
        .when(selected, |d| d.bg(c(ACCENT_SOFT)).border_color(c(ACCENT)))
        .when(!selected, |d| {
            d.bg(c(SURFACE))
                .border_color(c(BORDER))
                .hover(|s| s.bg(c(HOVER)))
        })
        .child(label.into())
}

/// Rótulo de campo (12/500 Secundario) con 6 px de aire sobre el control.
pub fn field(label: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(field_label().child(label))
        .child(control)
}
