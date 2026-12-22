//! Tokens de `DESIGN.md` (sistema "Grant" adaptado a Lira).
#![allow(dead_code)]
use gpui::{
    BoxShadow, Div, FontWeight, Hsla, Pixels, Rgba, Styled, div, hsla, point, px, rgb, rgba,
};

// Neutros
pub const GROUND: u32 = 0xF7F7F8;
pub const SIDEBAR: u32 = 0xEEEEF0;
pub const SURFACE: u32 = 0xFFFFFF;
pub const ROW_HOVER: u32 = 0xFAFAFB;
pub const HOVER: u32 = 0xF3F3F5;
pub const SIDEBAR_HOVER: u32 = 0xE3E3E7;
pub const SEGMENT_TRACK: u32 = 0xE9E9EC;
pub const SEGMENT_HOVER: u32 = 0xDFDFE3;
pub const TILE_NEUTRAL: u32 = 0xF0F0F3;
pub const HAIRLINE: u32 = 0xE4E4E8;
pub const BORDER: u32 = 0xD4D4DA;
pub const INK: u32 = 0x1C1C1F;
pub const SECONDARY: u32 = 0x5F5F68;
pub const TERTIARY: u32 = 0x76767E;
// Acción
pub const ACCENT: u32 = 0x0B63D6;
pub const ACCENT_HOVER: u32 = 0x0A56BB;
pub const ACCENT_SOFT: u32 = 0xE8F0FC;
pub const ACCENT_SELECTION: u32 = 0xCFE0FA;
pub const ACCENT_ON_FILL_MUTED: u32 = 0xDCE8FB;
// Estado
pub const SUCCESS: u32 = 0x1E7F45;
pub const WARNING: u32 = 0xA25C00;
pub const WARNING_SOFT: u32 = 0xFDF3E6;
pub const WARNING_EDGE: u32 = 0xF1D6AE;
pub const DANGER: u32 = 0xC4313A;
pub const DANGER_SOFT: u32 = 0xFBEDEE;
pub const DANGER_EDGE: u32 = 0xF0C9CC;
pub const WHITE: u32 = 0xFFFFFF;
// Marca de Lira: solo para el icono y el logo, nunca en la interfaz.
pub const BRAND_INK: u32 = 0x14161B;

// Radios
pub const R_XS: Pixels = px(6.);
pub const R_SM: Pixels = px(7.);
pub const R_MD: Pixels = px(8.);
pub const R_LG: Pixels = px(9.);
pub const R_XL: Pixels = px(10.);

// Medidas
pub const CONTROL_H: Pixels = px(28.);
pub const SIDEBAR_W: Pixels = px(232.);
pub const ROW_H: Pixels = px(54.);

pub const MONO: &str = "Menlo";

pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}

pub fn shadow_xs() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.05),
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: false,
    }]
}

pub fn shadow_lg() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., 0.1),
            offset: point(px(0.), px(10.)),
            blur_radius: px(15.),
            spread_radius: px(-3.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., 0.1),
            offset: point(px(0.), px(4.)),
            blur_radius: px(6.),
            spread_radius: px(-4.),
            inset: false,
        },
    ]
}

/// Anillo de foco: 3 px de azul al 22 %.
pub fn focus_ring() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(214. / 360., 0.9, 0.44, 0.22),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
        inset: false,
    }]
}

pub fn hsl(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn transparent() -> Rgba {
    rgba(0)
}

// Tipografía
pub fn text_headline(d: Div) -> Div {
    d.text_size(px(20.))
        .line_height(px(26.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(INK))
}

pub fn text_body(d: Div) -> Div {
    d.text_size(px(13.)).text_color(c(INK))
}

pub fn text_body_strong(d: Div) -> Div {
    d.text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(INK))
}

pub fn text_caption(d: Div) -> Div {
    d.text_size(px(12.)).line_height(px(17.)).text_color(c(SECONDARY))
}

pub fn text_field_label(d: Div) -> Div {
    d.text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(SECONDARY))
}

pub fn text_section_label(d: Div) -> Div {
    d.text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(TERTIARY))
}

pub fn text_mono(d: Div) -> Div {
    d.font_family(MONO).text_size(px(11.5))
}

/// Atajos para no repetir `text_x(div())`.
pub fn headline() -> Div {
    text_headline(div())
}
pub fn body() -> Div {
    text_body(div())
}
pub fn body_strong() -> Div {
    text_body_strong(div())
}
pub fn caption() -> Div {
    text_caption(div())
}
pub fn field_label() -> Div {
    text_field_label(div())
}
pub fn section_label() -> Div {
    text_section_label(div())
}

/// Ajusta el tema de gpui-component (solo lo usan los campos de texto) a los tokens.
pub fn apply_component_theme(cx: &mut gpui::App) {
    let t = gpui_component::Theme::global_mut(cx);
    t.font_family = ".SystemUIFont".into();
    t.font_size = px(14.);
    t.mono_font_family = MONO.into();
    t.radius = R_SM;
    t.radius_lg = R_XL;
    t.colors.background = hsl(SURFACE);
    t.colors.foreground = hsl(INK);
    t.colors.muted_foreground = hsl(TERTIARY);
    t.colors.border = hsl(BORDER);
    t.colors.input = hsl(BORDER);
    t.colors.ring = hsl(ACCENT);
    t.colors.caret = hsl(ACCENT);
    t.colors.selection = hsl(ACCENT_SELECTION);
    t.colors.primary = hsl(ACCENT);
    t.colors.primary_foreground = hsl(WHITE);
    t.colors.accent = hsl(HOVER);
    t.colors.accent_foreground = hsl(INK);
    t.colors.popover = hsl(SURFACE);
    t.colors.popover_foreground = hsl(INK);
}
