//! Ventana principal: barra lateral con historial y contenido (reunión, Ajustes o
//! primera ejecución, esta última a pantalla completa sin barra lateral).
use super::meeting_view::{MeetingView, duration_label};
use super::onboarding::Onboarding;
use super::settings::SettingsView;
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    AnyElement, AnyView, App, Bounds, Context, Entity, FontWeight, HighlightStyle, IntoElement,
    ParentElement, Render, SharedString, Styled, StyledText, Subscription, Task, TitlebarOptions,
    Window, WindowBounds, WindowHandle, WindowOptions, div, point, prelude::*, px, size,
};
use gpui_component::menu::ContextMenuExt;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_kit_assets::IconName;
use jiff::{ToSpan, Zoned, civil::Date, tz::TimeZone};
use lira_core::{MeetingId, MeetingState};
use lira_store::{Field, MARK_END, MARK_START, Meeting, SearchHit};
use std::time::Duration;

pub enum Route {
    Home,
    Meeting(Entity<MeetingView>),
    Settings(Entity<SettingsView>),
    Onboarding(Entity<Onboarding>),
}

pub struct MainWindow {
    route: Route,
    search: Entity<InputState>,
    filter: String,
    /// Resultados de `filter`, recalculados al escribir y cuando cambia el store.
    hits: Vec<SearchHit>,
    dialog: Option<AnyView>,
    toast: Option<(SharedString, ToastKind)>,
    toast_timer: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

pub fn open(cx: &mut App) -> Task<anyhow::Result<WindowHandle<MainWindow>>> {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(760.)),
            cx,
        ))),
        window_min_size: Some(size(px(760.), px(520.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Lira".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(14.))),
        }),
        ..Default::default()
    };
    cx.open_window(opts, |window, cx| cx.new(|cx| MainWindow::new(window, cx)))
}

impl MainWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        let orch = Orchestrator::global(cx);
        let subs = vec![
            cx.subscribe_in(&search, window, |this: &mut Self, s, e: &InputEvent, window, cx| {
                match e {
                    InputEvent::Change => {
                        this.filter = s.read(cx).value().trim().to_string();
                        this.refresh_hits(cx);
                        cx.notify();
                    }
                    // Enter abre el primer resultado.
                    InputEvent::PressEnter { .. } => this.open_hit(0, window, cx),
                    _ => {}
                }
            }),
            cx.observe(&orch, |this: &mut Self, orch, cx| {
                if let Some(e) = orch.update(cx, |o, _| o.last_error.take()) {
                    this.toast(e, ToastKind::Error, cx);
                }
                this.refresh_hits(cx);
                cx.notify();
            }),
        ];
        let mut this = Self {
            route: Route::Home,
            search,
            filter: String::new(),
            hits: Vec::new(),
            dialog: None,
            toast: None,
            toast_timer: None,
            _subs: subs,
        };
        let onboarded = orch.read(cx).core.setting("onboarded").is_some();
        let perms = lira_capture::Recorder::check_permissions();
        if !onboarded || perms.screen != lira_capture::AuthStatus::Granted {
            this.show_onboarding(window, cx);
        } else if let Some(id) = orch.read(cx).recording() {
            this.show_meeting(id, super::meeting_view::NOTES, window, cx);
        }
        this
    }

    pub fn show_meeting(&mut self, id: MeetingId, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Route::Meeting(v) = &self.route
            && v.read(cx).id == id
        {
            v.update(cx, |v, cx| v.set_tab(tab, window, cx));
            return;
        }
        self.flush_notes(cx);
        let v = cx.new(|cx| MeetingView::new(id, tab, window, cx));
        if tab == super::meeting_view::NOTES {
            v.update(cx, |v, cx| v.set_tab(tab, window, cx));
        }
        self.route = Route::Meeting(v);
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Route::Meeting(v) = &self.route {
            v.update(cx, |v, cx| v.set_tab(tab, window, cx));
        }
    }

    pub fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_notes(cx);
        self.route = Route::Settings(cx.new(|cx| SettingsView::new(window, cx)));
        cx.notify();
    }

    pub fn show_onboarding(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.route = Route::Onboarding(cx.new(Onboarding::new));
        cx.notify();
    }

    pub fn show_home(&mut self, cx: &mut Context<Self>) {
        self.route = Route::Home;
        cx.notify();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn refresh_hits(&mut self, cx: &mut Context<Self>) {
        self.hits = if self.filter.is_empty() {
            Vec::new()
        } else {
            let store = &Orchestrator::global(cx).read(cx).core.store;
            store.search(&self.filter).unwrap_or_default()
        };
    }

    /// Abre un resultado en la pestaña donde coincide; en la transcripción, salta al segmento.
    fn open_hit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hits.get(i).cloned() else {
            return;
        };
        let tab = match hit.field {
            Field::Notes => super::meeting_view::NOTES,
            Field::Transcript => super::meeting_view::TRANSCRIPT,
            Field::Title | Field::Summary => super::meeting_view::SUMMARY,
        };
        self.show_meeting(hit.meeting_id, tab, window, cx);
        if let (Some(seg), Route::Meeting(v)) = (hit.segment_id, &self.route) {
            v.update(cx, |v, cx| v.jump(seg, window, cx));
        }
    }

    pub fn current_meeting(&self, cx: &App) -> Option<MeetingId> {
        self.selected(cx)
    }

    pub fn reload_meeting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Route::Meeting(v) = &self.route {
            v.update(cx, |v, cx| v.reload(window, cx));
        }
    }

    /// Tras eliminar una reunión: si estaba abierta, vuelve al inicio.
    pub fn forget_meeting(&mut self, id: MeetingId, cx: &mut Context<Self>) {
        if self.selected(cx) == Some(id) {
            self.route = Route::Home;
        }
        self.refresh_hits(cx);
        cx.notify();
    }

    pub fn open_dialog(&mut self, v: AnyView, cx: &mut Context<Self>) {
        self.flush_notes(cx);
        self.dialog = Some(v);
        cx.notify();
    }

    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    /// Esc: cierra el diálogo o el toast, limpia la búsqueda o sale de Ajustes.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() || self.toast.take().is_some() {
        } else if !self.filter.is_empty() {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        } else if matches!(self.route, Route::Settings(_)) {
            self.route = Route::Home;
        }
        cx.notify();
    }

    pub fn flush_notes(&self, cx: &mut Context<Self>) {
        if let Route::Meeting(v) = &self.route {
            v.update(cx, |v, cx| v.flush_notes(cx));
        }
    }

    pub fn toast(&mut self, text: impl Into<SharedString>, kind: ToastKind, cx: &mut Context<Self>) {
        // Solo el de éxito se oculta solo (4,2 s).
        self.toast_timer = (kind == ToastKind::Success).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(4200))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.toast = None;
                    cx.notify();
                });
            })
        });
        self.toast = Some((text.into(), kind));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<MeetingId> {
        match &self.route {
            Route::Meeting(v) => Some(v.read(cx).id),
            _ => None,
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let orch = Orchestrator::global(cx);
        let o = orch.read(cx);
        let searching = !self.filter.is_empty();
        let meetings = if searching {
            Vec::new()
        } else {
            o.core.store.meetings("").unwrap_or_default()
        };
        let hit_meetings: Vec<(SearchHit, Meeting)> = (self.hits.iter())
            .filter_map(|h| Some((h.clone(), o.core.store.meeting(h.meeting_id).ok()?)))
            .collect();
        let recording = o.recording().is_some();
        let selected = self.selected(cx);
        let in_settings = matches!(self.route, Route::Settings(_));
        let today = Zoned::now().date();
        let mut groups: Vec<(String, Vec<AnyElement>)> = Vec::new();
        for m in &meetings {
            let label = group_label(m.created_at, today);
            if groups.last().is_none_or(|(l, _)| *l != label) {
                groups.push((label, Vec::new()));
            }
            let row = history_row(m, selected == Some(m.id), cx);
            groups.last_mut().unwrap().1.push(row);
        }
        let results: Vec<AnyElement> = (hit_meetings.iter().enumerate())
            .map(|(i, (h, m))| hit_row(i, h, m, cx))
            .collect();
        let empty = if searching { results.is_empty() } else { meetings.is_empty() };
        div()
            .flex()
            .flex_col()
            .w(SIDEBAR_W)
            .flex_none()
            .h_full()
            .bg(c(SIDEBAR))
            .border_r_1()
            .border_color(c(HAIRLINE))
            .child(div().h(px(38.)).flex_none())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(8.))
                    .pb(px(12.))
                    .child(disabled(
                        button("new", "Nueva grabación", Kind::Primary, Some(IconName::Mic))
                            .w_full()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(ACCENT_ON_FILL_MUTED))
                                    .child("⌘N"),
                            )
                            .when(!recording, |b| {
                                b.on_click(|_, _, cx| super::start_recording(false, cx))
                            }),
                        recording,
                    ))
                    .child(disabled(
                        button("new-live", "Con texto en vivo", Kind::Secondary, Some(IconName::Captions))
                            .w_full()
                            .child(div().text_size(px(11.)).text_color(c(TERTIARY)).child("⌘⇧N"))
                            .when(!recording, |b| {
                                b.on_click(|_, _, cx| super::start_recording(true, cx))
                            }),
                        recording,
                    ))
                    .child(
                        Input::new(&self.search)
                            .prefix(icon(IconName::Search, 14., TERTIARY))
                            .suffix(div().text_size(px(11.)).text_color(c(TERTIARY)).child("⌘K"))
                            .cleanable(false),
                    ),
            )
            .child(
                div()
                    .id("history")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .when(empty, |d| {
                        d.child(caption().px(px(7.)).child(if self.filter.is_empty() {
                            "Aún no hay reuniones."
                        } else {
                            "Nada coincide."
                        }))
                    })
                    .when(searching && !empty, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(section_label().px(px(7.)).pb(px(4.)).child(
                                    match results.len() {
                                        1 => "1 resultado".to_string(),
                                        n => format!("{n} resultados"),
                                    },
                                ))
                                .children(results),
                        )
                    })
                    .children(groups.into_iter().map(|(label, rows)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(section_label().px(px(7.)).pb(px(4.)).child(label))
                            .children(rows)
                    })),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(c(HAIRLINE))
                    .p(px(8.))
                    .child(
                        nav_item("settings", in_settings)
                            .on_click(cx.listener(|this, _, window, cx| this.show_settings(window, cx)))
                            .child(icon(
                                IconName::Settings,
                                17.,
                                if in_settings { WHITE } else { SECONDARY },
                            ))
                            .child("Ajustes"),
                    ),
            )
    }
}

fn meeting_title(m: &Meeting) -> String {
    m.title.clone().unwrap_or_else(|| {
        let t = jiff::Timestamp::from_second(m.created_at)
            .map(|t| t.to_zoned(TimeZone::system()).strftime("%H:%M").to_string())
            .unwrap_or_default();
        format!("Reunión de las {t}")
    })
}

/// Quita los marcadores del fragmento y devuelve los rangos de la coincidencia.
fn split_marks(snippet: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut start = None;
    for ch in snippet.chars() {
        match ch {
            MARK_START => start = Some(text.len()),
            MARK_END => ranges.extend(start.take().map(|s| s..text.len())),
            _ => text.push(ch),
        }
    }
    (text, ranges)
}

/// Resultado: título, `fecha · en la transcripción` y fragmento con la coincidencia en
/// Body Strong. El primero se resalta: Enter lo abre.
fn hit_row(i: usize, h: &SearchHit, m: &Meeting, cx: &mut Context<MainWindow>) -> AnyElement {
    let when = jiff::Timestamp::from_second(m.created_at)
        .map(|t| t.to_zoned(TimeZone::system()).strftime("%d/%m/%Y").to_string())
        .unwrap_or_default();
    let field = match h.field {
        Field::Title => "en el título",
        Field::Notes => "en las notas",
        Field::Transcript => "en la transcripción",
        Field::Summary => "en el resumen",
    };
    let (text, ranges) = split_marks(&h.snippet);
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        color: Some(hsl(INK)),
        ..Default::default()
    };
    let snippet = StyledText::new(text).with_highlights(ranges.into_iter().map(|r| (r, strong)));
    div()
        .id(("hit", i))
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(7.))
        .py(px(6.))
        .rounded(R_SM)
        .text_size(px(13.))
        .cursor_pointer()
        .when(i == 0, |d| d.bg(c(ACCENT_SOFT)))
        .when(i != 0, |d| d.hover(|s| s.bg(c(SIDEBAR_HOVER))))
        .on_click(cx.listener(move |this, _, window, cx| this.open_hit(i, window, cx)))
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(div().flex_1().truncate().font_weight(FontWeight::MEDIUM).child(meeting_title(m)))
                .when(i == 0, |d| d.child(div().text_size(px(11.)).text_color(c(TERTIARY)).child("↵"))),
        )
        .child(caption().child(format!("{when}  ·  {field}")))
        .child(div().text_size(px(12.)).text_color(c(SECONDARY)).line_clamp(2).child(snippet))
        .into_any_element()
}

fn history_row(m: &Meeting, selected: bool, cx: &mut Context<MainWindow>) -> AnyElement {
    let id = m.id;
    let (color, word) = state_label(&m.state);
    let title = meeting_title(m);
    let ready = m.state == MeetingState::Ready;
    let sub = match (m.duration_sec > 0.0, ready) {
        (true, true) => duration_label(m.duration_sec),
        (true, false) => format!("{}  ·  {word}", duration_label(m.duration_sec)),
        (false, _) => word.to_string(),
    };
    nav_item(SharedString::from(id.to_string()), selected)
        .py(px(6.))
        .on_click(cx.listener(move |this, _, window, cx| this.show_meeting(id, 0, window, cx)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(div().truncate().font_weight(gpui::FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(c(if selected { ACCENT_ON_FILL_MUTED } else { SECONDARY }))
                        .when(!ready, |d| d.child(div().size(px(7.)).rounded_full().flex_none().bg(c(color))))
                        .child(sub),
                ),
        )
        // Clic secundario: el mismo menú que el ⋯ de la reunión.
        .context_menu(move |menu, w, cx| super::actions::meeting_menu(menu, id, w, cx))
        .into_any_element()
}

const MONTHS: [&str; 12] = [
    "Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre",
    "Octubre", "Noviembre", "Diciembre",
];

/// "Hoy", "Ayer", "Esta semana" (últimos 7 días) o "Mes año".
pub fn group_label(created_at: i64, today: Date) -> String {
    let Ok(t) = jiff::Timestamp::from_second(created_at) else {
        return String::new();
    };
    let d = t.to_zoned(TimeZone::system()).date();
    if d == today {
        "Hoy".into()
    } else if today.checked_sub(1.day()).is_ok_and(|y| d == y) {
        "Ayer".into()
    } else if today.checked_sub(7.days()).is_ok_and(|w| d > w) && d < today {
        "Esta semana".into()
    } else {
        format!("{} {}", MONTHS[d.month() as usize - 1], d.year())
    }
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toast = self.toast.clone().map(|(text, kind)| {
            let view = cx.entity();
            toast(text, kind, move |_, cx| {
                view.update(cx, |v, cx| {
                    v.toast = None;
                    cx.notify();
                })
            })
        });
        let root = div()
            .relative()
            .size_full()
            .bg(c(GROUND))
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .text_color(c(INK));
        if let Route::Onboarding(v) = &self.route {
            return root.child(v.clone()).children(toast);
        }
        let dialog = self.dialog.clone();
        let content: AnyElement = match &self.route {
            Route::Meeting(v) => v.clone().into_any_element(),
            Route::Settings(v) => v.clone().into_any_element(),
            _ => div()
                .pt(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(20.))
                .child(brand_mark(32.))
                .child(empty_state(
                    "Ninguna reunión abierta",
                    "Elige una del historial o graba con ⌘N.",
                ).w_full())
                .into_any_element(),
        };
        root.flex()
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(40.))
                    .px(px(32.))
                    .child(content),
            )
            .children(dialog)
            .children(toast)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_groups() {
        let today = Zoned::now().date();
        let at = |d: Date| {
            d.to_zoned(TimeZone::system())
                .unwrap()
                .checked_add(10.hours())
                .unwrap()
                .timestamp()
                .as_second()
        };
        assert_eq!(group_label(at(today), today), "Hoy");
        assert_eq!(group_label(at(today.checked_sub(1.day()).unwrap()), today), "Ayer");
        assert_eq!(
            group_label(at(today.checked_sub(5.days()).unwrap()), today),
            "Esta semana"
        );
        let old = Date::new(2025, 3, 4).unwrap();
        assert_eq!(group_label(at(old), today), "Marzo 2025");
    }
}
