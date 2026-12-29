//! Primera ejecución: pantalla centrada, sin barra lateral, que explica y pide los
//! permisos y recuerda el aviso de consentimiento.
use crate::components::*;
use crate::orchestrator::Orchestrator;
use crate::theme::*;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, prelude::*, px};
use lira_capture::{AuthStatus, PermissionStatus, Recorder};
use std::time::Duration;

const SCREEN_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
const MIC_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";

pub struct Onboarding {
    perms: PermissionStatus,
    asked: bool,
    _poll: Task<()>,
}

impl Onboarding {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Las respuestas a los avisos (y los cambios en Ajustes) llegan sin evento: se sondea.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let p = Recorder::check_permissions();
                let alive = this.update(cx, |this, cx| {
                    if this.perms != p {
                        this.perms = p;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            perms: Recorder::check_permissions(),
            asked: false,
            _poll: poll,
        }
    }
}

fn permission_row(
    id: &'static str,
    title: &'static str,
    why: &'static str,
    status: AuthStatus,
    url: &'static str,
    first: bool,
) -> gpui::AnyElement {
    let (color, word) = match status {
        AuthStatus::Granted => (SUCCESS, "Concedido"),
        AuthStatus::Denied => (WARNING, "Sin permiso"),
        AuthStatus::NotDetermined => (TERTIARY, "Sin conceder"),
    };
    list_row(id, first)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(body_strong().child(title))
                .child(caption().child(why)),
        )
        .child(div().w(px(110.)).flex_none().child(status_dot(color, word)))
        .child(div().w(px(116.)).flex_none().flex().justify_end().map(|d| match status {
            AuthStatus::Granted => d,
            AuthStatus::Denied => d.child(
                button((id, 1usize), "Abrir Ajustes", Kind::Secondary, None)
                    .on_click(move |_, _, cx| cx.open_url(url)),
            ),
            AuthStatus::NotDetermined => d.child(
                button((id, 2usize), "Permitir", Kind::Secondary, None)
                    .on_click(|_, _, _| lira_capture::permissions::request_microphone()),
            ),
        }))
        .into_any_element()
}

impl Render for Onboarding {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.perms;
        let ready = p.screen == AuthStatus::Granted && p.microphone == AuthStatus::Granted;
        div().size_full().flex().justify_center().pt(px(72.)).child(
            div()
                .w(px(620.))
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(brand_mark(40.).mb(px(12.)))
                        .child(headline().child("Antes de grabar"))
                        .child(caption().child(
                            "Lira graba tu micrófono y el audio del sistema, sin unirse a la reunión. \
                             El audio no sale de tu Mac, salvo que elijas transcribir con una API en Ajustes.",
                        )),
                )
                .child(group(
                    None,
                    [
                        permission_row(
                            "screen",
                            "Grabación de pantalla y audio del sistema",
                            "Para oír a los demás participantes. Lira no graba la imagen.",
                            p.screen,
                            SCREEN_URL,
                            true,
                        ),
                        permission_row(
                            "mic",
                            "Micrófono",
                            "Para grabar tu voz.",
                            p.microphone,
                            MIC_URL,
                            false,
                        ),
                    ],
                ))
                .when(self.asked && p.screen != AuthStatus::Granted, |d| {
                    d.child(caption().child(
                        "macOS aplica el permiso de grabación de pantalla al reabrir la app. \
                         Concédelo en Ajustes del Sistema y vuelve a abrir Lira.",
                    ))
                })
                .child(banner_warning(
                    "Grabar sin bot no avisa a los demás. En muchos lugares hay que informar o pedir consentimiento a quienes participan.",
                    div(),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(16.))
                        .border_t_1()
                        .border_color(c(HAIRLINE))
                        .child(
                            button("recheck", "Comprobar de nuevo", Kind::Secondary, None)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.perms = Recorder::check_permissions();
                                    cx.notify();
                                })),
                        )
                        .child(if ready {
                            button("continue", "Continuar", Kind::Primary, None)
                                .on_click(|_, _, cx| {
                                    let o = Orchestrator::global(cx);
                                    let _ = o.read(cx).core.store.set_setting("onboarded", "1");
                                    super::with_main(cx, |mw, _, cx| mw.show_home(cx));
                                })
                        } else {
                            button("grant", "Conceder permisos", Kind::Primary, None).on_click(
                                cx.listener(|this, _, _, cx| {
                                    // Abre el aviso del sistema (o Ajustes si ya se denegó).
                                    let _ = lira_capture::permissions::ensure();
                                    this.asked = true;
                                    this.perms = Recorder::check_permissions();
                                    cx.notify();
                                }),
                            )
                        }),
                ),
        )
    }
}
