//! Resumen: título editable, resumen, elementos de acción con casillas, decisiones y
//! puntos clave, cada uno con sus citas numeradas a segmentos de la transcripción.
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, IntoElement, ParentElement, Render, SharedString,
    Styled, Subscription, Window, div, prelude::*, px,
};
use std::collections::HashMap;
use gpui_component::input::{Input, InputEvent, InputState};
use lira_core::MeetingId;
use lira_llm::MeetingSummary;

/// Clic en una cita: la vista de reunión salta a ese segmento.
pub struct JumpTo(pub u32);

pub struct SummaryTab {
    id: MeetingId,
    summary: MeetingSummary,
    /// Segmento citado → (número de cita, texto del segmento).
    cites: HashMap<u32, (usize, SharedString)>,
    done: Vec<usize>,
    title: Entity<InputState>,
    _sub: Subscription,
}

impl SummaryTab {
    pub fn new(
        id: MeetingId,
        summary: MeetingSummary,
        title: String,
        done: Vec<usize>,
        segment_text: impl Fn(u32) -> Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Numeradas por primera aparición en toda la nota, en el orden en que se pintan.
        let mut cites = HashMap::new();
        let all = (summary.action_items.iter().map(|a| &a.citations))
            .chain(summary.decisions.iter().map(|d| &d.citations))
            .chain(summary.key_points.iter().map(|k| &k.citations));
        for &c in all.flatten() {
            if !cites.contains_key(&c)
                && let Some(text) = segment_text(c)
            {
                cites.insert(c, (cites.len() + 1, text.into()));
            }
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let sub = cx.subscribe(&input, move |this: &mut Self, input, e: &InputEvent, cx| {
            // Se guarda al salir del campo o con Enter, no en cada tecla.
            if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let t = input.read(cx).value().trim().to_string();
                if !t.is_empty() {
                    let id = this.id;
                    Orchestrator::global(cx).update(cx, |o, cx| {
                        let _ = o.core.store.set_title(id, &t);
                        cx.notify();
                    });
                }
            }
        });
        Self {
            id,
            summary,
            cites,
            done,
            title: input,
            _sub: sub,
        }
    }

    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.done.iter().position(|&d| d == i) {
            self.done.remove(p);
        } else {
            self.done.push(i);
        }
        let (id, done) = (self.id, self.done.clone());
        Orchestrator::global(cx).update(cx, |o, _| {
            let _ = o.core.store.set_action_items_done(id, &done);
        });
        cx.notify();
    }

    /// Círculos ①②③ de un ítem; una cita a un segmento que no existe no se muestra.
    fn cites(&self, key: &'static str, i: usize, ids: &[u32], cx: &mut Context<Self>) -> Vec<AnyElement> {
        (ids.iter())
            .filter_map(|&c| self.cites.get(&c).map(|(n, text)| (c, *n, text.clone())))
            .map(|(c, n, text)| {
                citation(SharedString::from(format!("{key}-{i}-{c}")), n, text)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(JumpTo(c));
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

impl EventEmitter<JumpTo> for SummaryTab {}

fn section(title: &'static str, rows: Vec<gpui::AnyElement>) -> impl IntoElement {
    group(Some(title.into()), rows)
}

fn text_row(prefix: &'static str, i: usize, text: &str, cites: Vec<AnyElement>) -> AnyElement {
    list_row((prefix, i), i == 0)
        .min_h(px(40.))
        .child(body().flex_1().min_w_0().child(text.to_string()))
        .child(div().flex().gap(px(3.)).children(cites))
        .into_any_element()
}

impl Render for SummaryTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.summary.clone();
        let actions: Vec<_> = (s.action_items.iter().enumerate())
            .map(|(i, a)| {
                let cites = self.cites("action", i, &a.citations, cx);
                let checked = self.done.contains(&i);
                list_row(("action", i), i == 0)
                    .min_h(px(40.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(i, cx)))
                    .child(checkbox(("check", i), checked))
                    .child(
                        body()
                            .flex_1()
                            .min_w_0()
                            .when(checked, |d| d.text_color(c(TERTIARY)).line_through())
                            .child(a.text.clone()),
                    )
                    .when_some(a.owner.clone(), |d, o| d.child(caption().child(o)))
                    .child(div().flex().gap(px(3.)).children(cites))
                    .into_any_element()
            })
            .collect();
        let decisions: Vec<_> = (s.decisions.iter().enumerate())
            .map(|(i, d)| text_row("decision", i, &d.text, self.cites("decision", i, &d.citations, cx)))
            .collect();
        let points: Vec<_> = (s.key_points.iter().enumerate())
            .map(|(i, k)| text_row("point", i, &k.text, self.cites("point", i, &k.citations, cx)))
            .collect();
        div()
            .id("summary-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .pb(px(72.))
                    .child(field("Título", Input::new(&self.title)))
                    .child(body().line_height(px(20.)).child(s.summary))
                    .when(!actions.is_empty(), |d| {
                        d.child(section("Elementos de acción", actions))
                    })
                    .when(!decisions.is_empty(), |d| d.child(section("Decisiones", decisions)))
                    .when(!points.is_empty(), |d| d.child(section("Puntos clave", points))),
            )
    }
}
