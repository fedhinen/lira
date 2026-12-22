//! Transcripción de solo lectura, virtualizada con `list` (alturas variables, solo se
//! miden y pintan las filas visibles): `[mm:ss] Hablante  texto`. Una cita o un resultado
//! de búsqueda salta a su segmento y lo resalta 1,5 s.
use super::notes::mmss;
use crate::theme::*;
use gpui::{
    Animation, AnimationExt, Context, IntoElement, ListAlignment, ListOffset, ListState,
    ParentElement, Render, Styled, Task, Window, div, ease_out_quint, list, px,
};
use lira_core::{Segment, Speaker};
use std::rc::Rc;
use std::time::Duration;

struct Row {
    id: u32,
    at: String,
    who: String,
    text: String,
}

#[derive(Clone, Copy)]
struct Highlight {
    ix: usize,
    fading: bool,
    /// Distingue saltos seguidos para que la animación de fundido empiece de cero.
    generation: usize,
}

pub struct TranscriptTab {
    rows: Rc<Vec<Row>>,
    state: ListState,
    highlight: Option<Highlight>,
    generation: usize,
    _fade: Option<Task<()>>,
}

impl TranscriptTab {
    pub fn new(segments: Vec<Segment>, speakers: Vec<Speaker>) -> Self {
        let name = |label: &str| {
            speakers
                .iter()
                .find(|s| s.label == label)
                .and_then(|s| s.display_name.clone())
                .unwrap_or_else(|| label.to_string())
        };
        let rows: Vec<_> = segments
            .into_iter()
            .map(|s| Row {
                id: s.id,
                at: mmss(s.start),
                who: name(&s.speaker),
                text: s.text,
            })
            .collect();
        let state = ListState::new(rows.len(), ListAlignment::Top, px(400.));
        Self {
            rows: Rc::new(rows),
            state,
            highlight: None,
            generation: 0,
            _fade: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Lleva el segmento arriba de la vista (dos filas de contexto) y lo resalta.
    pub fn jump(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(ix) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        // `scroll_to` no depende de alturas medidas: la pestaña puede no haberse pintado aún.
        self.state.scroll_to(ListOffset {
            item_ix: ix.saturating_sub(2),
            offset_in_item: px(0.),
        });
        self.generation += 1;
        self.highlight = Some(Highlight {
            ix,
            fading: false,
            generation: self.generation,
        });
        self._fade = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |t, cx| {
                if let Some(h) = &mut t.highlight {
                    h.fading = true;
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let _ = this.update(cx, |t, cx| {
                t.highlight = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for TranscriptTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let highlight = self.highlight;
        list(self.state.clone(), move |i, _, _| {
            let r = &rows[i];
            let mark = highlight.filter(|h| h.ix == i).map(|h| {
                let bg = div().absolute().inset_0().rounded(R_XS).bg(c(ACCENT_SOFT));
                if h.fading {
                    bg.with_animation(
                        ("fade", h.generation),
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(1. - t),
                    )
                    .into_any_element()
                } else {
                    bg.into_any_element()
                }
            });
            div()
                .relative()
                .w_full()
                .flex()
                .items_start()
                .gap(px(12.))
                .py(px(5.))
                .children(mark)
                .child(
                    text_mono(div())
                        .w(px(52.))
                        .flex_none()
                        .pt(px(1.))
                        .text_color(c(TERTIARY))
                        .child(r.at.clone()),
                )
                .child(body_strong().w(px(96.)).flex_none().truncate().child(r.who.clone()))
                .child(body().flex_1().min_w_0().line_height(px(19.)).child(r.text.clone()))
                .into_any_element()
        })
        .size_full()
        .pb(px(72.))
    }
}
