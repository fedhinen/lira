//! Cliente HTTP y mapeo de errores comunes a OpenAI y Anthropic.
use crate::LlmError;
use serde_json::Value;
use std::time::Duration;

pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        // Las respuestas no van en streaming: el resumen de una reunión larga tarda.
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .expect("cliente HTTP")
}

/// Envía la petición y devuelve el cuerpo JSON de una respuesta 2xx.
pub(crate) async fn send(req: reqwest::RequestBuilder) -> Result<Value, LlmError> {
    let resp = req.send().await.map_err(network)?;
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body = resp.text().await.map_err(network)?;
    if status.is_success() {
        return serde_json::from_str(&body)
            .map_err(|e| LlmError::Server(format!("respuesta no JSON: {e}")));
    }
    Err(status_error(status.as_u16(), retry_after, &body))
}

pub(crate) fn status_error(status: u16, retry_after: Option<Duration>, body: &str) -> LlmError {
    // Anthropic y OpenAI devuelven `{"error": {"message": ...}}`.
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        401 | 403 => LlmError::Auth(msg),
        429 => LlmError::RateLimited { retry_after },
        400 | 404 | 413 | 422 => LlmError::Config(msg),
        // 5xx y 529 (sobrecarga de Anthropic).
        _ => LlmError::Server(format!("HTTP {status}: {msg}")),
    }
}

fn network(e: reqwest::Error) -> LlmError {
    LlmError::Network(e.to_string())
}

pub(crate) fn parse_json(text: &str) -> Result<Value, LlmError> {
    serde_json::from_str(text).map_err(|e| LlmError::InvalidOutput(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errores_por_estado() {
        let body =
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x"}}"#;
        assert_eq!(
            status_error(401, None, body),
            LlmError::Auth("invalid x".into())
        );
        assert_eq!(
            status_error(429, Some(Duration::from_secs(3)), ""),
            LlmError::RateLimited {
                retry_after: Some(Duration::from_secs(3))
            }
        );
        assert!(matches!(status_error(529, None, "x"), LlmError::Server(_)));
        assert!(matches!(status_error(400, None, "{}"), LlmError::Config(_)));
    }
}
