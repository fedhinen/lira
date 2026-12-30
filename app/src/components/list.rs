use crate::theme::*;
use gpui::{ElementId, ParentElement, SharedString, Stateful, Styled, div, prelude::*, px};

/// Ítem de la barra lateral: 30 px, padding 7, radio 7. Seleccionado: azul con texto blanco.
pub fn nav_item(id: impl Into<ElementId>, selected: bool) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(9.))
        .min_h(px(30.))
        .px(px(7.))
        .rounded(R_SM)
        .text_size(px(13.))
        .cursor_pointer()
        .when(selected, |d| d.bg(c(ACCENT)).text_color(c(WHITE)))
        .when(!selected, |d| {
            d.text_color(c(INK)).hover(|s| s.bg(c(SIDEBAR_HOVER)))
        })
}

/// Grupo de lista: título de 12 px y caja blanca con borde fino y radio 10.
pub fn group(title: Option<SharedString>, rows: impl IntoIterator<Item = gpui::AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .when_some(title, |d, t| d.child(field_label().child(t)))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(R_XL)
                .overflow_hidden()
                .bg(c(SURFACE))
                .border_1()
                .border_color(c(HAIRLINE))
                .children(rows),
        )
}

/// Fila de 54 px, padding 8 × 12, línea superior salvo la primera. El hover (`ROW_HOVER`) lo pone
/// quien la hace pulsable.
pub fn list_row(id: impl Into<ElementId>, first: bool) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(ROW_H)
        .px(px(12.))
        .py(px(8.))
        .when(!first, |d| d.border_t_1().border_color(c(HAIRLINE)))
}
