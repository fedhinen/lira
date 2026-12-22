use crate::theme::*;
use gpui::{
    AnyView, App, Context, ElementId, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Stateful, Styled, Window, div, prelude::*, px,
};
use gpui_component::Icon;
use gpui_kit_assets::IconName;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub fn icon(name: IconName, size: f32, color: u32) -> Icon {
    Icon::new(name).size(px(size)).text_color(c(color))
}

/// Botón de 28 px, radio 7, texto 13/500 y 6 px entre icono (14 px) y texto.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    leading: Option<IconName>,
) -> Stateful<gpui::Div> {
    let (bg, fg, hover) = match kind {
        Kind::Primary => (ACCENT, WHITE, ACCENT_HOVER),
        Kind::Secondary => (SURFACE, INK, HOVER),
        Kind::Ghost => (0, INK, SIDEBAR_HOVER),
        Kind::Danger => (0, DANGER, DANGER_SOFT),
    };
    let transparent_bg = matches!(kind, Kind::Ghost | Kind::Danger);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(CONTROL_H)
        .px(px(11.))
        .rounded(R_SM)
        .border_1()
        .border_color(if kind == Kind::Secondary {
            c(BORDER)
        } else {
            transparent()
        })
        .when(!transparent_bg, |d| d.bg(c(bg)))
        .when(kind == Kind::Secondary, |d| d.shadow(shadow_xs()))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(fg))
        .cursor_pointer()
        .hover(move |s| s.bg(c(hover)))
        .when_some(leading, |d, name| d.child(icon(name, 14., fg)))
        .child(label.into())
}

/// Deshabilitado: 45 % de opacidad y sin cursor de mano. Quien lo usa no le pone `on_click`.
pub fn disabled(b: Stateful<gpui::Div>, is_disabled: bool) -> Stateful<gpui::Div> {
    if is_disabled {
        b.opacity(0.45).cursor_default()
    } else {
        b
    }
}

/// Botón de icono: 28 px, radio 7, icono de 16 px en Secundario y tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    label: &'static str,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(CONTROL_H)
        .rounded(R_SM)
        .cursor_pointer()
        .hover(|s| s.bg(c(SIDEBAR_HOVER)))
        .tooltip(tooltip(label))
        .child(icon(name, 16., SECONDARY))
}

/// Tooltip: fondo Tinta, texto blanco de 12 px, radio 6 y padding 4 × 8.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// Cita numerada: círculo de 16 px, fondo velo azul y número en el azul de acción.
pub fn citation(id: impl Into<ElementId>, n: usize, text: SharedString) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(16.))
        .h(px(16.))
        .px(px(3.))
        .rounded_full()
        .bg(c(ACCENT_SOFT))
        .text_color(c(ACCENT))
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.bg(c(ACCENT_SELECTION)))
        .tooltip(tooltip(text))
        .child(n.to_string())
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .px(px(8.))
            .py(px(4.))
            .rounded(R_XS)
            .bg(c(INK))
            .text_color(c(WHITE))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}
