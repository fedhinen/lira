//! Amazon Bedrock `Converse` por HTTP con una API key de Bedrock (Bearer), sin el SDK de AWS.
//! Mismo cuerpo que `bedrock`, que usa las credenciales de ~/.aws.
use super::http;
use crate::{LlmError, LlmProvider, ProviderConfig, ProviderKind, StructuredRequest};
use serde_json::{Value, json};

/// Perfil de inferencia global; también vale el ARN de un perfil de aplicación.
pub const DEFAULT_MODEL: &str = "global.anthropic.claude-sonnet-5-6";

pub struct BedrockHttp {
    http: reqwest::Client,
    key: String,
    url: String,
    max_tokens: u32,
    context_limit: usize,
}

impl BedrockHttp {
    pub fn new(cfg: &ProviderConfig) -> Result<Self, LlmError> {
        // La región forma parte del host al que se envía la clave.
        let region = (cfg
            .aws_region
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_owned())
        .to_ascii_lowercase();
        if region.is_empty()
            || !region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(LlmError::Config(
                "Bedrock necesita una región válida (p. ej. us-east-1)".into(),
            ));
        }
        let key = (cfg.api_key.clone())
            .ok_or_else(|| LlmError::Auth("falta la clave: guárdala en Ajustes".into()))?;
        Ok(Self {
            http: http::client(),
            key,
            url: format!(
                "https://bedrock-runtime.{region}.amazonaws.com/model/{}/converse",
                encode(&cfg.model)
            ),
            max_tokens: cfg.max_output_tokens,
            context_limit: cfg.context_limit,
        })
    }
}

/// El ARN de un perfil lleva `:` y `/`, y va en un solo segmento de la ruta.
fn encode(model: &str) -> String {
    (model.bytes())
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

impl LlmProvider for BedrockHttp {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Bedrock
    }

    fn context_limit(&self) -> usize {
        self.context_limit
    }

    async fn complete_structured(&self, req: StructuredRequest) -> Result<Value, LlmError> {
        let body = json!({
            "system": [{ "text": req.system }],
            "messages": [{ "role": "user", "content": [{ "text": req.user }] }],
            "inferenceConfig": { "maxTokens": self.max_tokens },
            "outputConfig": { "textFormat": {
                "type": "json_schema",
                "structure": { "jsonSchema": {
                    "name": "meeting_summary",
                    "schema": crate::schema::summary_schema().to_string()
                } }
            } }
        });
        let resp = http::send(self.http.post(&self.url).bearer_auth(&self.key).json(&body)).await?;
        parse_response(&resp)
    }
}

fn parse_response(resp: &Value) -> Result<Value, LlmError> {
    let text = resp["output"]["message"]["content"]
        .as_array()
        .and_then(|blocks| blocks.iter().rev().find_map(|b| b["text"].as_str()));
    parse_output(resp["stopReason"].as_str().unwrap_or_default(), text)
}

pub(crate) fn parse_output(stop_reason: &str, text: Option<&str>) -> Result<Value, LlmError> {
    match stop_reason {
        "max_tokens" | "model_context_window_exceeded" => Err(LlmError::Truncated),
        "content_filtered" | "guardrail_intervened" => Err(LlmError::Refused),
        "malformed_model_output" => Err(LlmError::InvalidOutput("salida mal formada".into())),
        _ => super::http::parse_json(
            text.ok_or_else(|| LlmError::InvalidOutput("respuesta sin texto".into()))?,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MeetingSummary;

    #[test]
    fn deserializa_fixture() {
        let resp: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/bedrock.json")).unwrap();
        let out = parse_response(&resp).unwrap();
        let s: MeetingSummary = serde_json::from_value(out).unwrap();
        assert_eq!(s.title, "Revisión del presupuesto");
        assert_eq!(s.action_items.len(), 1);
        assert_eq!(s.key_points[1].citations, vec![14]);
    }

    #[test]
    fn stop_reasons() {
        assert_eq!(parse_output("max_tokens", None), Err(LlmError::Truncated));
        assert_eq!(
            parse_output("content_filtered", None),
            Err(LlmError::Refused)
        );
        assert!(matches!(
            parse_output("end_turn", Some("{")),
            Err(LlmError::InvalidOutput(_))
        ));
    }

    #[test]
    fn url_con_arn_y_region_valida() {
        let mut cfg = ProviderConfig {
            kind: ProviderKind::Bedrock,
            model: "arn:aws:bedrock:us-east-1:1:application-inference-profile/ab".into(),
            base_url: None,
            api_key: Some("k".into()),
            aws_profile: None,
            aws_region: Some(" us-east-1 ".into()),
            context_limit: 1,
            max_output_tokens: 1,
        };
        assert_eq!(
            BedrockHttp::new(&cfg).unwrap().url,
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/\
             arn%3Aaws%3Abedrock%3Aus-east-1%3A1%3Aapplication-inference-profile%2Fab/converse"
        );
        for bad in ["", "evil.com/", "us-east-1.evil.com"] {
            cfg.aws_region = Some(bad.into());
            assert!(
                matches!(BedrockHttp::new(&cfg), Err(LlmError::Config(_))),
                "{bad}"
            );
        }
    }
}
