//! Responses API con `text.format` json_schema en modo strict. Sin modelo por defecto.
use super::http;
use crate::{LlmError, LlmProvider, ProviderConfig, ProviderKind, StructuredRequest};
use serde_json::{Value, json};

pub struct OpenAi {
    http: reqwest::Client,
    key: String,
    base: String,
    model: String,
    max_tokens: u32,
    context_limit: usize,
}

impl OpenAi {
    /// Lee la clave del llavero.
    pub fn new(cfg: &ProviderConfig) -> Result<Self, LlmError> {
        if cfg.model.is_empty() {
            return Err(LlmError::Config(
                "OpenAI necesita un modelo (--model)".into(),
            ));
        }
        Ok(Self {
            http: http::client(),
            key: crate::get_api_key(ProviderKind::OpenAi)?,
            base: cfg
                .base_url
                .clone()
                .unwrap_or_else(|| "https://api.openai.com".into()),
            model: cfg.model.clone(),
            max_tokens: cfg.max_output_tokens,
            context_limit: cfg.context_limit,
        })
    }
}

impl LlmProvider for OpenAi {
    fn kind(&self) -> ProviderKind {
        ProviderKind::OpenAi
    }

    fn context_limit(&self) -> usize {
        self.context_limit
    }

    async fn complete_structured(&self, req: StructuredRequest) -> Result<Value, LlmError> {
        let body = json!({
            "model": self.model,
            "instructions": req.system,
            "input": req.user,
            "max_output_tokens": self.max_tokens,
            "text": { "format": {
                "type": "json_schema",
                "name": "meeting_summary",
                "schema": crate::schema::summary_schema(),
                "strict": true
            } }
        });
        let resp = http::send(
            self.http
                .post(format!("{}/v1/responses", self.base.trim_end_matches('/')))
                .bearer_auth(&self.key)
                .json(&body),
        )
        .await?;
        parse_response(&resp)
    }
}

/// Concatena los `output_text` de `output[].content[]`; un `refusal` o un corte por tokens
/// se devuelven como error.
pub(crate) fn parse_response(resp: &Value) -> Result<Value, LlmError> {
    if resp["status"] == "incomplete" {
        return Err(match resp["incomplete_details"]["reason"].as_str() {
            Some("max_output_tokens") => LlmError::Truncated,
            Some("content_filter") => LlmError::Refused,
            r => LlmError::Server(format!("respuesta incompleta: {r:?}")),
        });
    }
    let mut text = String::new();
    let contents = resp["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o["content"].as_array())
        .flatten();
    for c in contents {
        match c["type"].as_str() {
            Some("refusal") => return Err(LlmError::Refused),
            Some("output_text") => text.push_str(c["text"].as_str().unwrap_or_default()),
            _ => {}
        }
    }
    if text.is_empty() {
        return Err(LlmError::InvalidOutput("respuesta sin output_text".into()));
    }
    http::parse_json(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MeetingSummary;

    #[test]
    fn deserializa_fixture() {
        let resp: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/openai.json")).unwrap();
        let s: MeetingSummary = serde_json::from_value(parse_response(&resp).unwrap()).unwrap();
        assert_eq!(s.title, "Weekly sync");
        assert_eq!(s.action_items[0].owner, None);
        assert_eq!(s.key_points[0].citations, vec![2, 7]);
    }

    #[test]
    fn rechazo_y_corte() {
        let refusal = json!({ "status": "completed", "output": [{ "type": "message",
            "content": [{ "type": "refusal", "refusal": "I can't help with that." }] }] });
        assert_eq!(parse_response(&refusal), Err(LlmError::Refused));
        let cut = json!({ "status": "incomplete",
            "incomplete_details": { "reason": "max_output_tokens" }, "output": [] });
        assert_eq!(parse_response(&cut), Err(LlmError::Truncated));
    }
}
