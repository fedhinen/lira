//! Diálogos de la vista de reunión: resumir y transcribir de nuevo, renombrar hablantes y eliminar.
//! Se muestran como overlay de la ventana principal (`MainWindow::open_dialog`).
use super::settings::{PROVIDERS, chips, engines};
use super::with_main;
use crate::components::*;
use crate::orchestrator::{Orchestrator, default_model};
use crate::theme::*;
use gpui::{
    App, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px,
};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use lira_core::MeetingId;
use lira_llm::ProviderKind;
use lira_pipeline::Engine;

fn close(cx: &mut App) {
    with_main(cx, |mw, _, cx| mw.close_dialog(cx));
}

fn cancel() -> gpui::AnyElement {
    button("dialog-cancel", "Cancelar", Kind::Secondary, None)
        .on_click(|_, _, cx| close(cx))
        .into_any_element()
}

pub struct RegenerateDialog {
    id: MeetingId,
    kind: ProviderKind,
    model: Entity<InputState>,
    instructions: Entity<TextareaState>,
}

impl RegenerateDialog {
    pub fn new(id: MeetingId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = Orchestrator::global(cx).read(cx).core.provider_config().kind;
        let model = cx.new(|cx| InputState::new(window, cx));
        let instructions = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .soft_wrap(true)
                .placeholder("Por ejemplo: «Céntrate en los riesgos»")
        });
        let mut this = Self {
            id,
            kind,
            model,
            instructions,
        };
        this.set_kind(kind, window, cx);
        this
    }

    /// Por defecto, el modelo que hay en Ajustes para ese proveedor.
    fn set_kind(&mut self, kind: ProviderKind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        let model = Orchestrator::global(cx).read(cx).core.provider_config_for(kind).model;
        let ph = default_model(kind);
        self.model.update(cx, |s, cx| {
            s.set_value(model, window, cx);
            s.set_placeholder(if ph.is_empty() { "Modelo" } else { ph }, window, cx);
        });
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let orch = Orchestrator::global(cx);
        let mut cfg = orch.read(cx).core.provider_config_for(self.kind);
        let model = self.model.read(cx).value().trim().to_string();
        if !model.is_empty() {
            cfg.model = model;
        }
        let text = self.instructions.read(cx).value().trim().to_string();
        let instructions = (!text.is_empty()).then_some(text);
        let id = self.id;
        orch.update(cx, |o, cx| o.regenerate(id, cfg, instructions, cx));
        close(cx);
    }
}

impl Render for RegenerateDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let kind = self.kind;
        dialog_frame(
            "Resumir de nuevo",
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(field(
                    "Proveedor",
                    chips("regen-provider", &PROVIDERS, move |k| k == kind, move |k, w, cx| {
                        view.update(cx, |v, cx| v.set_kind(k, w, cx))
                    }),
                ))
                .child(field("Modelo", Input::new(&self.model)))
                .child(field(
                    "Instrucciones (opcional)",
                    Textarea::new(&self.instructions),
                ))
                .child(caption().child(
                    "Las tareas marcadas se desmarcan.",
                )),
            None,
            vec![
                cancel(),
                button("regen-run", "Resumir", Kind::Primary, None)
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx)))
                    .into_any_element(),
            ],
        )
    }
}

pub struct RetranscribeDialog {
    id: MeetingId,
    engine: String,
}

impl RetranscribeDialog {
    pub fn new(id: MeetingId, cx: &mut Context<Self>) -> Self {
        let engine = Orchestrator::global(cx).read(cx).core.engine_id(id);
        Self { id, engine }
    }
}

impl Render for RetranscribeDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let id = self.id;
        let current = self.engine.clone();
        let engine = Engine::from_id(&self.engine).unwrap_or_default();
        let place = match engine {
            Engine::Cloud(p) => format!(
                "El audio se envía a {}, que puede cobrarte.",
                p.name()
            ),
            _ => "El audio no sale de tu Mac.".into(),
        };
        dialog_frame(
            "Transcribir de nuevo",
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(field(
                    "Motor",
                    chips("retranscribe-engine", &engines(), move |e| e == current, move |e, _, cx| {
                        view.update(cx, |v, cx| {
                            v.engine = e.into();
                            cx.notify();
                        })
                    }),
                ))
                // Dos líneas reservadas: al cambiar de motor el diálogo no salta.
                .child(caption().min_h(px(34.)).child(place))
                .child(caption().child(
                    "Se pierden los nombres de los hablantes. El resumen no cambia.",
                )),
            None,
            vec![
                cancel(),
                button("retranscribe-run", "Transcribir", Kind::Primary, None)
                    .on_click(move |_, _, cx| {
                        Orchestrator::global(cx).update(cx, |o, cx| o.retranscribe(id, engine, cx));
                        close(cx);
                    })
                    .into_any_element(),
            ],
        )
    }
}

pub struct RenameSpeakers {
    id: MeetingId,
    rows: Vec<(String, Entity<InputState>)>,
}

impl RenameSpeakers {
    pub fn new(id: MeetingId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let speakers = (Orchestrator::global(cx).read(cx).core.store.speakers(id)).unwrap_or_default();
        let rows = speakers
            .into_iter()
            .map(|sp| {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(sp.label.clone())
                        .default_value(sp.display_name.unwrap_or_default())
                });
                (sp.label, input)
            })
            .collect();
        Self { id, rows }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        let names: Vec<(String, String)> = (self.rows.iter())
            .map(|(l, i)| (l.clone(), i.read(cx).value().trim().to_string()))
            .collect();
        let r = Orchestrator::global(cx).update(cx, |o, cx| {
            cx.notify();
            names.iter().try_for_each(|(label, name)| {
                let name = (!name.is_empty()).then_some(name.as_str());
                o.core.store.rename_speaker(id, label, name)
            })
        });
        with_main(cx, move |mw, window, cx| {
            mw.close_dialog(cx);
            mw.reload_meeting(window, cx);
            match r {
                Ok(()) => mw.toast(
                    "Nombres guardados. Pulsa ⌘R para llevarlos al resumen.",
                    ToastKind::Info,
                    cx,
                ),
                Err(e) => mw.toast(format!("No se pudieron guardar: {e}"), ToastKind::Error, cx),
            }
        });
    }
}

impl Render for RenameSpeakers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dialog_frame(
            "Renombrar hablantes",
            div().flex().flex_col().gap(px(10.)).children(self.rows.iter().map(|(label, input)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(body().w(px(90.)).flex_none().child(label.clone()))
                    .child(div().flex_1().child(Input::new(input)))
            })),
            None,
            vec![
                cancel(),
                button("rename-save", "Guardar", Kind::Primary, None)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                    .into_any_element(),
            ],
        )
    }
}

pub struct ConfirmDelete {
    id: MeetingId,
    title: String,
}

impl ConfirmDelete {
    pub fn new(id: MeetingId, cx: &mut Context<Self>) -> Self {
        let title = (Orchestrator::global(cx).read(cx).core.store.meeting(id).ok())
            .and_then(|m| m.title)
            .unwrap_or_else(|| "esta reunión".into());
        Self { id, title }
    }
}

impl Render for ConfirmDelete {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        dialog_frame(
            format!("¿Eliminar «{}»?", self.title),
            caption().child(
                "Se borra todo: audio, texto, notas y resúmenes. No se puede deshacer.",
            ),
            Some(
                button("delete-run", "Eliminar", Kind::Danger, None)
                    .on_click(move |_, _, cx| {
                        let ok = Orchestrator::global(cx).update(cx, |o, cx| o.delete(id, cx));
                        with_main(cx, move |mw, _, cx| {
                            mw.close_dialog(cx);
                            if ok {
                                mw.forget_meeting(id, cx);
                            }
                        });
                    })
                    .into_any_element(),
            ),
            vec![cancel()],
        )
    }
}
