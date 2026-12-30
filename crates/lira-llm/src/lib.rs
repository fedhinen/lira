//! Nota estructurada de una reunión a partir de su transcripción, con un contrato que
//! implementan OpenAI, Anthropic y Amazon Bedrock. Solo sale del equipo el texto.
#[cfg(feature = "desktop")]
pub mod aws;
mod chunking;
mod prompt;
pub mod providers;
pub mod schema;
#[cfg(feature = "desktop")]
mod secrets;
mod types;

#[cfg(feature = "desktop")]
pub use secrets::{get_api_key, get_key, set_api_key, set_key};
pub use types::*;

use prompt::Phase;
use serde_json::Value;
use std::collections::HashSet;
use std::future::Future;
use std::time::Duration;

/// Un proveedor solo sabe hacer una llamada con salida estructurada según
/// `schema::summary_schema()`. El prompt, el troceado y la deserialización son comunes.
pub trait LlmProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    /// En tokens.
    fn context_limit(&self) -> usize;
    fn complete_structured(
        &self,
        req: StructuredRequest,
    ) -> impl Future<Output = Result<Value, LlmError>> + Send;
}

/// La clave de `cfg` o, en el escritorio, la del llavero.
fn api_key(cfg: &ProviderConfig) -> Result<String, LlmError> {
    if let Some(key) = &cfg.api_key {
        return Ok(key.clone());
    }
    #[cfg(feature = "desktop")]
    return get_api_key(cfg.kind);
    #[cfg(not(feature = "desktop"))]
    Err(LlmError::Auth("falta la clave: guárdala en Ajustes".into()))
}

const MAX_RETRIES: u32 = 4;

/// Arma el prompt y, si la transcripción no cabe en el 60 % del contexto, resume por
/// bloques (map) y combina los parciales (reduce). Las citas a segmentos que no existen
/// se descartan.
pub async fn summarize_meeting<P: LlmProvider>(
    provider: &P,
    input: &SummaryInput,
) -> Result<MeetingSummary, LlmError> {
    let limit = provider.context_limit();
    let whole = StructuredRequest {
        system: prompt::system(input, Phase::Whole),
        user: prompt::user_message(&input.transcript, &input.user_notes),
    };
    let tokens = chunking::estimate_tokens(&whole.system) + chunking::estimate_tokens(&whole.user);
    let mut summary = if tokens <= limit * 6 / 10 {
        call(provider, whole).await?
    } else {
        let blocks = chunking::split(&input.transcript, limit * 4 / 10);
        let system = prompt::system(input, Phase::Map);
        let mut partials = Vec::with_capacity(blocks.len());
        for (i, block) in blocks.iter().enumerate() {
            // Cada bloque recibe las notas tomadas durante su tramo.
            let from = if i == 0 {
                f64::NEG_INFINITY
            } else {
                block[0].start
            };
            let to = blocks.get(i + 1).map_or(f64::INFINITY, |b| b[0].start);
            let notes: Vec<NoteBlock> = (input.user_notes.iter())
                .filter(|n| n.at >= from && n.at < to)
                .cloned()
                .collect();
            let req = StructuredRequest {
                system: system.clone(),
                user: prompt::user_message(block, &notes),
            };
            partials.push(call(provider, req).await?);
        }
        // shortcut: el reduce va en una sola llamada; si los parciales no caben, hará falta reducir por niveles.
        let req = StructuredRequest {
            system: prompt::system(input, Phase::Reduce),
            user: prompt::reduce_message(&partials, &input.user_notes),
        };
        call(provider, req).await?
    };
    drop_unknown_citations(&mut summary, &input.transcript);
    Ok(summary)
}

/// Una llamada con reintentos: hasta 4 ante límite de peticiones, error del servidor o
/// de red (backoff exponencial con jitter, o `retry-after`), y 1 ante salida inválida.
async fn call<P: LlmProvider>(
    provider: &P,
    req: StructuredRequest,
) -> Result<MeetingSummary, LlmError> {
    let (mut attempt, mut invalid_retried) = (0, false);
    loop {
        let result = provider
            .complete_structured(req.clone())
            .await
            .and_then(|v| {
                serde_json::from_value(v).map_err(|e| LlmError::InvalidOutput(e.to_string()))
            });
        match result {
            Ok(summary) => return Ok(summary),
            Err(LlmError::InvalidOutput(_)) if !invalid_retried => invalid_retried = true,
            Err(
                e @ (LlmError::RateLimited { .. } | LlmError::Server(_) | LlmError::Network(_)),
            ) if attempt < MAX_RETRIES => {
                let wait = match e {
                    LlmError::RateLimited {
                        retry_after: Some(d),
                    } => d,
                    _ => backoff(attempt),
                };
                attempt += 1;
                tokio::time::sleep(wait).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// 1 s, 2 s, 4 s, 8 s, más hasta un 50 % de jitter.
fn backoff(attempt: u32) -> Duration {
    let base = 1000u64 << attempt;
    Duration::from_millis(base + fastrand::u64(0..=base / 2))
}

fn drop_unknown_citations(summary: &mut MeetingSummary, transcript: &[lira_core::Segment]) {
    let ids: HashSet<u32> = transcript.iter().map(|s| s.id).collect();
    let mut dropped = 0;
    let citations = (summary.key_points.iter_mut().map(|k| &mut k.citations))
        .chain(summary.action_items.iter_mut().map(|a| &mut a.citations))
        .chain(summary.decisions.iter_mut().map(|d| &mut d.citations));
    for list in citations {
        let before = list.len();
        list.retain(|id| ids.contains(id));
        dropped += before - list.len();
    }
    if dropped > 0 {
        eprintln!("aviso: se descartaron {dropped} citas a segmentos que no existen");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{Segment, Source};
    use serde_json::json;
    use std::sync::Mutex;

    /// Proveedor falso: responde con `f` y registra cada petición.
    struct Fake<F> {
        limit: usize,
        calls: Mutex<Vec<StructuredRequest>>,
        f: F,
    }

    impl<F> Fake<F>
    where
        F: Fn(usize, &StructuredRequest) -> Result<Value, LlmError> + Send + Sync,
    {
        fn new(limit: usize, f: F) -> Self {
            Self {
                limit,
                calls: Mutex::new(Vec::new()),
                f,
            }
        }

        fn calls(&self) -> Vec<StructuredRequest> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl<F> LlmProvider for Fake<F>
    where
        F: Fn(usize, &StructuredRequest) -> Result<Value, LlmError> + Send + Sync,
    {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Anthropic
        }

        fn context_limit(&self) -> usize {
            self.limit
        }

        async fn complete_structured(&self, req: StructuredRequest) -> Result<Value, LlmError> {
            let n = {
                let mut calls = self.calls.lock().unwrap();
                calls.push(req.clone());
                calls.len() - 1
            };
            (self.f)(n, &req)
        }
    }

    fn summary(title: &str, citations: &[u32]) -> Value {
        json!({
            "title": title,
            "summary": "s",
            "key_points": [{ "text": "k", "citations": citations }],
            "action_items": [{ "text": "a", "owner": null, "citations": citations }],
            "decisions": []
        })
    }

    fn input(n: u32) -> SummaryInput {
        SummaryInput {
            transcript: (0..n)
                .map(|id| Segment {
                    id,
                    source: Source::System,
                    speaker: "Persona 1".into(),
                    start: f64::from(id) * 10.0,
                    end: f64::from(id) * 10.0 + 9.0,
                    text: "palabra ".repeat(12),
                })
                .collect(),
            user_notes: vec![
                NoteBlock {
                    at: 5.0,
                    text: "nota inicial".into(),
                },
                NoteBlock {
                    at: f64::from(n) * 10.0 - 5.0,
                    text: "nota final".into(),
                },
            ],
            ..Default::default()
        }
    }

    /// Id del primer segmento del mensaje de usuario (`[S12 …`).
    fn first_id(user: &str) -> u32 {
        let rest = &user[user.find("[S").unwrap() + 2..];
        rest[..rest.find(' ').unwrap()].parse().unwrap()
    }

    #[tokio::test]
    async fn sin_trocear_si_cabe() {
        let fake = Fake::new(1_000_000, |_, _| Ok(summary("t", &[1, 2])));
        let s = summarize_meeting(&fake, &input(5)).await.unwrap();
        assert_eq!(fake.calls().len(), 1);
        assert_eq!(s.key_points[0].citations, [1, 2]);
    }

    #[tokio::test]
    async fn map_reduce_con_contexto_pequeno() {
        let fake = Fake::new(1500, |_, req| {
            if req.system.contains("partial notes") {
                // El reduce conserva las citas de los parciales (y una inventada, que se filtra).
                Ok(summary("final", &[0, 39, 999]))
            } else {
                let id = first_id(&req.user);
                Ok(summary(&format!("parte {id}"), &[id]))
            }
        });
        let s = summarize_meeting(&fake, &input(40)).await.unwrap();
        let calls = fake.calls();
        let (reduce, maps) = calls.split_last().unwrap();
        assert!(maps.len() >= 2, "debe trocear: {} llamadas map", maps.len());
        assert!(
            maps.iter()
                .all(|c| c.system.contains("one part of a longer meeting"))
        );
        // Cada nota va solo en el bloque de su tramo, y todas en el reduce.
        assert!(maps[0].user.contains("nota inicial") && !maps[0].user.contains("nota final"));
        assert!(maps.last().unwrap().user.contains("nota final"));
        assert!(reduce.user.contains("\"title\":\"parte 0\""));
        assert!(reduce.user.contains("nota inicial") && reduce.user.contains("nota final"));
        assert_eq!(s.title, "final");
        assert_eq!(s.key_points[0].citations, [0, 39]);
    }

    #[tokio::test(start_paused = true)]
    async fn reintenta_tras_429_y_error_del_servidor() {
        let fake = Fake::new(1_000_000, |n, _| match n {
            0 => Err(LlmError::RateLimited {
                retry_after: Some(Duration::from_secs(2)),
            }),
            1 => Err(LlmError::Server("HTTP 529".into())),
            _ => Ok(summary("ok", &[])),
        });
        let t0 = tokio::time::Instant::now();
        let s = summarize_meeting(&fake, &input(3)).await.unwrap();
        assert_eq!(s.title, "ok");
        assert_eq!(fake.calls().len(), 3);
        // 2 s de retry-after más el backoff del segundo intento (2–3 s).
        let waited = t0.elapsed();
        assert!(waited >= Duration::from_secs(4) && waited <= Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn se_rinde_tras_cuatro_reintentos() {
        let fake = Fake::new(1_000_000, |_, _| Err(LlmError::Network("caída".into())));
        let err = summarize_meeting(&fake, &input(3)).await.unwrap_err();
        assert_eq!(err, LlmError::Network("caída".into()));
        assert_eq!(fake.calls().len(), 5);
    }

    #[tokio::test]
    async fn salida_invalida_se_reintenta_una_vez() {
        let fake = Fake::new(1_000_000, |_, _| Ok(json!({ "title": "sin el resto" })));
        let err = summarize_meeting(&fake, &input(3)).await.unwrap_err();
        assert!(matches!(err, LlmError::InvalidOutput(_)));
        assert_eq!(fake.calls().len(), 2);

        let fake = Fake::new(1_000_000, |n, _| {
            if n == 0 {
                Ok(json!("no es un objeto"))
            } else {
                Ok(summary("bien", &[]))
            }
        });
        assert_eq!(
            summarize_meeting(&fake, &input(3)).await.unwrap().title,
            "bien"
        );
    }

    #[tokio::test]
    async fn no_reintenta_auth_ni_rechazo() {
        let fake = Fake::new(1_000_000, |_, _| Err(LlmError::Refused));
        assert_eq!(
            summarize_meeting(&fake, &input(3)).await,
            Err(LlmError::Refused)
        );
        assert_eq!(fake.calls().len(), 1);
    }
}
