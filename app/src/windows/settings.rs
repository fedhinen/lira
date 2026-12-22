//! Ajustes: proveedor y credenciales, idioma, motor ASR, retención y consentimiento.
//! Todo se guarda en la tabla `setting` al cambiar; la clave va al llavero.
use crate::components::*;
use crate::orchestrator::{Orchestrator, default_context_limit, default_model};
use crate::theme::*;
use gpui::{
    App, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Subscription,
    Window, div, prelude::*, px,
};
use gpui_component::button::Button;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use lira_llm::ProviderKind;

pub const PROVIDERS: [(ProviderKind, &str); 3] = [
    (ProviderKind::OpenAi, "OpenAI"),
    (ProviderKind::Anthropic, "Anthropic"),
    (ProviderKind::Bedrock, "Amazon Bedrock"),
];

pub struct SettingsView {
    model: Entity<InputState>,
    context: Entity<InputState>,
    key: Entity<InputState>,
    region: Entity<InputState>,
    profiles: Vec<String>,
    key_status: Option<(bool, SharedString)>,
    test_status: Option<(bool, SharedString)>,
    _subs: Vec<Subscription>,
}

fn get(cx: &App, key: &str) -> Option<String> {
    Orchestrator::global(cx).read(cx).core.setting(key)
}

fn set(cx: &mut App, key: &str, value: &str) {
    Orchestrator::global(cx).update(cx, |o, cx| {
        if let Err(e) = o.core.store.set_setting(key, value) {
            o.last_error = Some(format!("No se pudo guardar el ajuste: {e}"));
        }
        cx.notify();
    });
}

/// "Liberar espacio" borra el audio de las reuniones listas con al menos esta antigüedad.
const FREE_MIN_AGE: i64 = 30 * 86_400;

/// "1,2 GB" / "340 MB".
pub fn bytes_label(b: u64) -> String {
    let mb = b as f64 / 1e6;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0).replace('.', ",")
    } else {
        format!("{mb:.0} MB")
    }
}

fn kind(cx: &App) -> ProviderKind {
    Orchestrator::global(cx).read(cx).core.provider_config().kind
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |cx: &mut Context<Self>, ph: &str, masked: bool| {
            let ph = ph.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked))
        };
        let model = input(cx, "Modelo", false);
        let context = input(cx, "Tokens", false);
        let key = input(cx, "Pega la clave y pulsa Enter", true);
        let region = input(cx, "Región (p. ej. us-east-1)", false);
        let mut subs = Vec::new();
        // Modelo y límite se guardan por proveedor.
        for (state, prefix) in [(&model, "model"), (&context, "context_limit")] {
            subs.push(cx.subscribe(state, move |_, s, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    let v = s.read(cx).value().trim().to_string();
                    let k = format!("{prefix}.{}", kind(cx).as_str());
                    set(cx, &k, &v);
                }
            }));
        }
        subs.push(cx.subscribe(&region, |_, s, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let v = s.read(cx).value().trim().to_string();
                set(cx, "aws_region", &v);
            }
        }));
        subs.push(cx.subscribe_in(&key, window, |this: &mut Self, s, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let v = s.read(cx).value().trim().to_string();
                if v.is_empty() {
                    return;
                }
                let k = kind(cx);
                this.key_status = Some(match lira_llm::set_api_key(k, &v) {
                    Ok(()) => (true, "Clave guardada en el llavero.".into()),
                    Err(e) => (false, format!("No se pudo guardar: {e}").into()),
                });
                // La clave no se vuelve a mostrar.
                s.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
        }));
        let mut this = Self {
            model,
            context,
            key,
            region,
            profiles: lira_llm::aws::profiles().unwrap_or_default(),
            key_status: None,
            test_status: None,
            _subs: subs,
        };
        this.load(window, cx);
        this
    }

    /// Rellena los campos con lo guardado para el proveedor activo.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = Orchestrator::global(cx).read(cx).core.provider_config();
        let k = cfg.kind;
        let model = get(cx, &format!("model.{}", k.as_str())).unwrap_or_default();
        let ctx = get(cx, &format!("context_limit.{}", k.as_str())).unwrap_or_default();
        let region = cfg.aws_region.unwrap_or_default();
        let (dm, dc) = (default_model(k), default_context_limit(k).to_string());
        self.model.update(cx, |s, cx| {
            s.set_value(model, window, cx);
            s.set_placeholder(if dm.is_empty() { "Modelo" } else { dm }, window, cx);
        });
        self.context.update(cx, |s, cx| {
            s.set_value(ctx, window, cx);
            s.set_placeholder(dc, window, cx);
        });
        self.region.update(cx, |s, cx| s.set_value(region, window, cx));
        self.key_status = (k != ProviderKind::Bedrock)
            .then(|| lira_llm::get_api_key(k).ok())
            .flatten()
            .map(|_| (true, "Hay una clave guardada en el llavero.".into()));
        self.test_status = None;
    }

    fn set_provider(&mut self, k: ProviderKind, window: &mut Window, cx: &mut Context<Self>) {
        set(cx, "provider", k.as_str());
        self.load(window, cx);
        cx.notify();
    }

    /// Llamada mínima a Bedrock (listar modelos) en un hilo con su runtime de tokio.
    fn test_bedrock(&mut self, cx: &mut Context<Self>) {
        let cfg = Orchestrator::global(cx).read(cx).core.provider_config();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let r = match rt {
                Ok(rt) => rt.block_on(async {
                    if let Some(p) = &cfg.aws_profile {
                        lira_llm::aws::ensure_session(p).await?;
                    }
                    lira_llm::aws::list_models(cfg.aws_profile.as_deref(), cfg.aws_region.as_deref())
                        .await
                }),
                Err(e) => Err(lira_llm::LlmError::Config(e.to_string())),
            };
            let _ = tx.send_blocking(r.map(|m| m.len()).map_err(|e| e.to_string()));
        });
        self.test_status = Some((true, "Comprobando…".into()));
        cx.spawn(async move |this, cx| {
            let r = rx.recv().await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.test_status = Some(match r {
                    Ok(n) => (true, format!("Conexión correcta: {n} modelos disponibles.").into()),
                    Err(e) => (false, e.into()),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

pub fn chips<T: Copy + 'static, L: Into<SharedString> + Clone>(
    id: &'static str,
    options: &[(T, L)],
    selected: impl Fn(T) -> bool,
    on: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on = std::rc::Rc::new(on);
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .children(options.iter().enumerate().map(|(i, (v, label))| {
            let (v, on) = (*v, on.clone());
            chip((id, i), label.clone(), selected(v)).on_click(move |_, w, cx| on(v, w, cx))
        }))
}

fn block(title: &'static str, help: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .pt(px(20.))
        .border_t_1()
        .border_color(c(HAIRLINE))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(body_strong().child(title))
                .child(caption().child(help)),
        )
}

fn status(s: &Option<(bool, SharedString)>) -> Option<gpui::Div> {
    s.clone().map(|(ok, text)| {
        if ok {
            status_dot(SUCCESS, text)
        } else {
            inline_error(text)
        }
    })
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let k = kind(cx);
        let view = cx.entity();
        let setting = |key: &str, default: &str| get(cx, key).unwrap_or_else(|| default.into());
        let lang = setting("language", "auto");
        let engine = setting("engine", "whisper");
        let retention = setting("retention", "keep");
        let consent = setting("consent_reminder", "1") != "0";
        let profile = setting("aws_profile", "");
        let reclaimable = Orchestrator::global(cx).read(cx).core.reclaimable_bytes(FREE_MIN_AGE);
        let provider_name = PROVIDERS.iter().find(|p| p.0 == k).map_or("", |p| p.1);
        let mut engines = vec![("parakeet", "Parakeet")];
        if cfg!(feature = "whisper") {
            engines.push(("whisper", "Whisper"));
        }
        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(px(620.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .pb(px(72.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(headline().child("Ajustes"))
                            .child(caption().child(format!(
                                "El audio no sale de tu Mac. Solo la transcripción y tus notas se envían a {provider_name}."
                            ))),
                    )
                    .child(
                        block("Proveedor", "Quién genera el título y el resumen.")
                            .child(chips(
                                "provider",
                                &PROVIDERS,
                                |v| v == k,
                                {
                                    let view = view.clone();
                                    move |v, w, cx| view.update(cx, |s, cx| s.set_provider(v, w, cx))
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(12.))
                                    .child(div().flex_1().child(field("Modelo", Input::new(&self.model))))
                                    .child(div().w(px(160.)).child(field(
                                        "Límite de contexto",
                                        Input::new(&self.context),
                                    ))),
                            )
                            .when(k != ProviderKind::Bedrock, |d| {
                                d.child(field("Clave de API", Input::new(&self.key).mask_toggle()))
                                    .children(status(&self.key_status))
                            })
                            .when(k == ProviderKind::Bedrock, |d| {
                                d.child(field(
                                    "Perfil de AWS",
                                    if self.profiles.is_empty() {
                                        caption()
                                            .child("No hay perfiles en ~/.aws/config: se usa la cadena de credenciales por defecto.")
                                            .into_any_element()
                                    } else {
                                        let names = self.profiles.clone();
                                        let current = profile.clone();
                                        div()
                                            .flex()
                                            .child(
                                                Button::new("profile")
                                                    .outline()
                                                    .label(if profile.is_empty() {
                                                        "Elegir perfil".to_string()
                                                    } else {
                                                        profile.clone()
                                                    })
                                                    .dropdown_caret(true)
                                                    .dropdown_menu(move |mut menu, _, _| {
                                                        for n in &names {
                                                            let v = n.clone();
                                                            menu = menu.item(
                                                                PopupMenuItem::new(n.clone())
                                                                    .checked(*n == current)
                                                                    .on_click(move |_, _, cx| set(cx, "aws_profile", &v)),
                                                            );
                                                        }
                                                        menu
                                                    }),
                                            )
                                            .into_any_element()
                                    },
                                ))
                                .child(field("Región", Input::new(&self.region)))
                                .child(
                                    div().flex().child(
                                        button("test", "Probar conexión", Kind::Secondary, None)
                                            .on_click(cx.listener(|this, _, _, cx| this.test_bedrock(cx))),
                                    ),
                                )
                                .children(status(&self.test_status))
                            }),
                    )
                    .child(
                        block("Transcripción", "Se hace en tu Mac al terminar la grabación.")
                            .child(field(
                                "Idioma de las reuniones",
                                chips(
                                    "lang",
                                    &[("auto", "Automático"), ("es", "Español"), ("en", "Inglés")],
                                    |v| v == lang,
                                    |v, _, cx| set(cx, "language", v),
                                ),
                            ))
                            .child(field(
                                "Motor",
                                chips("engine", &engines, |v| v == engine, |v, _, cx| {
                                    set(cx, "engine", v)
                                }),
                            )),
                    )
                    .child(
                        block("Privacidad", "Qué se guarda y qué se recuerda al grabar.")
                            .child(field(
                                "Audio original",
                                chips(
                                    "retention",
                                    &[("keep", "Conservar"), ("delete", "Borrar tras procesar")],
                                    |v| v == retention,
                                    |v, _, cx| set(cx, "retention", v),
                                ),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(disabled(
                                        button("free", "Liberar espacio", Kind::Secondary, None)
                                            .when(reclaimable > 0, |b| {
                                                b.on_click(|_, _, cx| {
                                                    let r = Orchestrator::global(cx).update(cx, |o, cx| {
                                                        cx.notify();
                                                        o.core.free_space(FREE_MIN_AGE)
                                                    });
                                                    let (text, kind) = match r {
                                                        Ok(b) => (format!("Se liberaron {}.", bytes_label(b)), ToastKind::Success),
                                                        Err(e) => (format!("No se pudo liberar espacio: {e}"), ToastKind::Error),
                                                    };
                                                    super::with_main(cx, move |mw, _, cx| mw.toast(text, kind, cx));
                                                })
                                            }),
                                        reclaimable == 0,
                                    ))
                                    .child(caption().child(if reclaimable > 0 {
                                        format!(
                                            "Borra el audio de las reuniones listas de hace más de 30 días ({}).",
                                            bytes_label(reclaimable)
                                        )
                                    } else {
                                        "No hay audio de reuniones listas de hace más de 30 días.".to_string()
                                    })),
                            )
                            .child(
                                div()
                                    .id("consent")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        set(cx, "consent_reminder", if consent { "0" } else { "1" })
                                    })
                                    .child(checkbox("consent-box", consent))
                                    .child(body().child(
                                        "Recordarme que avise a los participantes al empezar a grabar",
                                    )),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bytes() {
        assert_eq!(super::bytes_label(340_000_000), "340 MB");
        assert_eq!(super::bytes_label(1_240_000_000), "1,2 GB");
    }
}
