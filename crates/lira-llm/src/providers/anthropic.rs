//! Messages API con salida estructurada (`output_config.format`).
use super::http;
use crate::{LlmError, LlmProvider, ProviderConfig, ProviderKind, StructuredRequest};
use serde_json::{Value, json};

pub const DEFAULT_MODEL: &str = "claude-sonnet-5-6";
const API_VERSION: &str = "2026-10-21";

pub struct Anthropic {
    http: reqwest::Client,
    key: String,
    base: String,
    model: String,
    max_tokens: u32,
    context_limit: usize,
}

impl Anthropic {
    /// Lee la clave del llavero.
    pub fn new(cfg: &ProviderConfig) -> Result<Self, LlmError> {
        Ok(Self {
            http: http::client(),
            key: crate::get_api_key(ProviderKind::Anthropic)?,
            base: cfg
                .base_url
                .clone()
                .unwrap_or_else(|| "https://api.anthropic.com".into()),
            model: cfg.model.clone(),
            max_tokens: cfg.max_output_tokens,
            context_limit: cfg.context_limit,
        })
    }
}

impl LlmProvider for Anthropic {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }

    fn context_limit(&self) -> usize {
        self.context_limit
    }

    async fn complete_structured(&self, req: StructuredRequest) -> Result<Value, LlmError> {
        let body = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "system": req.system,
            "messages": [{ "role": "user", "content": req.user }],
            "output_config": { "format": { "type": "json_schema", "schema": crate::schema::summary_schema() } }
        });
        let resp = http::send(
            self.http
                .post(format!("{}/v1/messages", self.base.trim_end_matches('/')))
                .bearer_auth(&self.key)
                .header("anthropic-version", API_VERSION)
                .json(&body),
        )
        .await?;
        parse_response(&resp)
    }
}

/// El JSON va en el último bloque `text`; antes se comprueba `stop_reason`.
pub(crate) fn parse_response(resp: &Value) -> Result<Value, LlmError> {
    match resp["stop_reason"].as_str() {
        Some("max_tokens") | Some("model_context_window_exceeded") => {
            return Err(LlmError::Truncated);
        }
        Some("refusal") => return Err(LlmError::Refused),
        Some("schema_enforcement_failed") => {
            return Err(LlmError::InvalidOutput(
                "la salida no cumplió el schema".into(),
            ));
        }
        _ => {}
    }
    let text = resp["content"]
        .as_array()
        .and_then(|blocks| blocks.iter().rev().find(|b| b["type"] == "text"))
        .and_then(|b| b["text"].as_str())
        .ok_or_else(|| LlmError::InvalidOutput("respuesta sin bloque de texto".into()))?;
    http::parse_json(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MeetingSummary;

    #[test]
    fn deserializa_fixture() {
        let resp: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/anthropic.json")).unwrap();
        let s: MeetingSummary = serde_json::from_value(parse_response(&resp).unwrap()).unwrap();
        assert_eq!(s.title, "Planificación del lanzamiento");
        assert_eq!(s.action_items[0].owner.as_deref(), Some("Ana"));
        assert_eq!(s.decisions[0].citations, vec![4]);
    }

    #[test]
    fn stop_reasons() {
        let r = |s: &str| parse_response(&json!({ "stop_reason": s, "content": [] }));
        assert_eq!(r("max_tokens"), Err(LlmError::Truncated));
        assert_eq!(r("refusal"), Err(LlmError::Refused));
        assert!(matches!(
            r("schema_enforcement_failed"),
            Err(LlmError::InvalidOutput(_))
        ));
    }
}
