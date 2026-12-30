//! Vista de reunión: cabecera, aviso de error y segmentado Resumen · Notas · Transcripción.
use super::actions;
use super::tabs::{
    notes::NotesTab,
    summary::{JumpTo, SummaryTab},
    transcript::TranscriptTab,
};
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{
    AnyElement, Anchor, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
    Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::DropdownMenu;
use gpui_kit_assets::IconName;
use lira_core::{MeetingId, MeetingState, Source, Stage};
use lira_pipeline::{ProgressEvent, ProgressStage};
use lira_store::Meeting;

pub const SUMMARY: usize = 0;
pub const NOTES: usize = 1;
pub const TRANSCRIPT: usize = 2;

pub struct MeetingView {
    pub id: MeetingId,
    tab: usize,
    meeting: Meeting,
    notes: Entity<NotesTab>,
    summary: Option<Entity<SummaryTab>>,
    transcript: Entity<TranscriptTab>,
    _sub: Subscription,
    _summary_sub: Option<Subscription>,
}

impl MeetingView {
    pub fn new(id: MeetingId, tab: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let orch = Orchestrator::global(cx);
        let meeting = orch.read(cx).core.store.meeting(id).expect("reunión existente");
        let sub = cx.observe_in(&orch, window, |this: &mut Self, orch, window, cx| {
            let Ok(m) = orch.read(cx).core.store.meeting(this.id) else {
                return;
            };
            if m.state != this.meeting.state {
                this.meeting = m;
                this.reload(window, cx);
            } else {
                this.meeting = m;
            }
            cx.notify();
        });
        let mut this = Self {
            id,
            tab,
            notes: cx.new(|cx| NotesTab::new(id, window, cx)),
            summary: None,
            transcript: cx.new(|_| TranscriptTab::new(vec![], vec![])),
            meeting,
            _sub: sub,
            _summary_sub: None,
        };
        this.reload(window, cx);
        this
    }

    /// Relee resumen y transcripción (cambian al cambiar de estado, al renombrar hablantes
    /// y al restaurar una versión del resumen).
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &Orchestrator::global(cx).read(cx).core.store;
        let segments = store.segments(self.id).unwrap_or_default();
        let speakers = store.speakers(self.id).unwrap_or_default();
        let summary = (store.summary(self.id).ok().flatten())
            .and_then(|j| serde_json::from_str::<lira_llm::MeetingSummary>(&j).ok());
        if let Ok(m) = store.meeting(self.id) {
            self.meeting = m;
        }
        let (id, title, done) = (
            self.id,
            self.meeting.title.clone().unwrap_or_default(),
            self.meeting.action_items_done.clone(),
        );
        let text = |c: u32| segments.iter().find(|s| s.id == c).map(|s| s.text.clone());
        self.summary =
            summary.map(|s| cx.new(|cx| SummaryTab::new(id, s, title, done, text, window, cx)));
        self._summary_sub = self.summary.as_ref().map(|s| {
            cx.subscribe_in(s, window, |this: &mut Self, _, e: &JumpTo, window, cx| {
                this.jump(e.0, window, cx)
            })
        });
        self.transcript = cx.new(|_| TranscriptTab::new(segments, speakers));
        cx.notify();
    }

    /// Cita o resultado de búsqueda: Transcripción con el segmento a la vista y resaltado.
    pub fn jump(&mut self, segment: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tab(TRANSCRIPT, window, cx);
        self.transcript.update(cx, |t, cx| t.jump(segment, cx));
    }

    pub fn set_tab(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == NOTES && tab != NOTES {
            self.notes.update(cx, |n, cx| n.flush(cx));
        }
        self.tab = tab;
        if tab == NOTES {
            self.notes.update(cx, |n, cx| n.focus(window, cx));
        }
        cx.notify();
    }

    pub fn flush_notes(&self, cx: &mut Context<Self>) {
        self.notes.update(cx, |n, cx| n.flush(cx));
    }

    fn progress_text(&self, cx: &Context<Self>) -> String {
        let p = Orchestrator::global(cx).read(cx).progress.get(&self.id).copied();
        match (&self.meeting.state, p) {
            (MeetingState::Processing | MeetingState::Retranscribing, Some(p)) => progress_label(p),
            (MeetingState::Processing | MeetingState::Retranscribing, None) => "En cola…".into(),
            (MeetingState::Summarizing, _) => "Resumiendo…".into(),
            (MeetingState::Recording | MeetingState::Paused, _) => "Grabando…".into(),
            _ => String::new(),
        }
    }

    fn waiting(&self, what: &'static str, cx: &Context<Self>) -> AnyElement {
        let (title, body_text) = match &self.meeting.state {
            MeetingState::Error { .. } => (
                "Sin datos".to_string(),
                format!("{what} aparecerá al reintentar la etapa que falló."),
            ),
            MeetingState::Ready => (
                format!("{what}: vacío"),
                "La reunión terminó sin contenido para esta pestaña.".to_string(),
            ),
            _ => (
                self.progress_text(cx),
                format!("{what} aparecerá cuando termine el procesamiento."),
            ),
        };
        empty_state(title, body_text).into_any_element()
    }
}

pub fn progress_label(p: ProgressEvent) -> String {
    let pct = (p.fraction * 100.0).round() as u32;
    let track = match p.track {
        Some(Source::Mic) => " (micrófono)",
        Some(Source::System) => " (sistema)",
        None => "",
    };
    match p.stage {
        ProgressStage::Download => format!("Descargando modelos… {pct} %"),
        ProgressStage::Resample => format!("Preparando audio{track}… {pct} %"),
        ProgressStage::Vad => format!("Detectando voz{track}… {pct} %"),
        ProgressStage::Diarize => "Identificando hablantes…".into(),
        ProgressStage::Asr => format!("Transcribiendo{track}… {pct} %"),
        ProgressStage::Cloud => "Transcribiendo en la nube…".into(),
        ProgressStage::Waiting => "Esperando al proveedor o a la red… Continuará donde se quedó.".into(),
    }
}

/// "22/12/2026 · 14:05  ·  45 min": cabecera de la reunión y del Markdown exportado.
pub fn meeting_subtitle(m: &Meeting) -> String {
    let when = jiff::Timestamp::from_second(m.created_at)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%d/%m/%Y · %H:%M").to_string())
        .unwrap_or_default();
    format!("{when}  ·  {}", duration_label(m.duration_sec))
}

pub fn duration_label(secs: f64) -> String {
    let m = (secs / 60.0).round() as u64;
    match m {
        0 => format!("{} s", secs.round() as u64),
        m if m < 60 => format!("{m} min"),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

impl Render for MeetingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.meeting;
        let (color, word) = state_label(&m.state);
        // La transcripción anterior sigue a la vista: el avance va en la cabecera.
        let word = match m.state {
            MeetingState::Retranscribing => self.progress_text(cx),
            _ => word.to_string(),
        };
        let title = m.title.clone().unwrap_or_else(|| "Reunión sin título".into());
        let id = self.id;
        let has_audio = Orchestrator::global(cx).read(cx).core.has_audio(id);
        let error = match &m.state {
            MeetingState::Error { stage, message } => Some((*stage, message.clone())),
            _ => None,
        };
        let content: AnyElement = match self.tab {
            SUMMARY => match &self.summary {
                Some(s) => s.clone().into_any_element(),
                None if m.state == MeetingState::Ready && !self.transcript.read(cx).is_empty() => {
                    empty_state("Sin resumen", "Usa Re-resumir… (⌘R) para generarlo.").into_any_element()
                }
                None => self.waiting("El resumen", cx),
            },
            NOTES => self.notes.clone().into_any_element(),
            _ if self.transcript.read(cx).is_empty() => self.waiting("La transcripción", cx),
            _ => self.transcript.clone().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(20.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(headline().truncate().child(title))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(caption().child(meeting_subtitle(m)))
                                    .child(status_dot(color, word)),
                            ),
                    )
                    .child(div().w(px(320.)).child(segmented(
                        "meeting-tabs",
                        &["Resumen", "Notas", "Transcripción"],
                        self.tab,
                        {
                            let view = cx.entity();
                            move |i, w, cx| view.update(cx, |v, cx| v.set_tab(i, w, cx))
                        },
                    )))
                    .child(
                        Button::new("meeting-more")
                            .ghost()
                            .icon(IconName::Ellipsis)
                            .tooltip("Más acciones")
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, w, cx| {
                                actions::meeting_menu(menu, id, w, cx)
                            }),
                    ),
            )
            .when_some(error, |d, (stage, msg)| {
                let (what, label) = match stage {
                    Stage::Processing => ("No se pudo transcribir", "Reintentar transcripción"),
                    Stage::Summarizing => ("No se pudo resumir", "Reintentar resumen"),
                };
                // Sin audio no se puede volver a transcribir: el botón se queda deshabilitado.
                let blocked = stage == Stage::Processing && !has_audio;
                let text = if blocked {
                    format!("{what}: {msg}. El audio original ya se borró.")
                } else {
                    format!("{what}: {msg}")
                };
                let b = button("retry", label, Kind::Secondary, Some(IconName::RefreshCw));
                d.child(banner_warning(
                    text,
                    disabled(
                        if blocked {
                            b
                        } else {
                            b.on_click(move |_, _, cx| actions::retry(id, stage, cx))
                        },
                        blocked,
                    ),
                ))
            })
            .child(div().flex_1().min_h_0().child(content))
    }
}
