//! Claves de OpenAI y Anthropic en el llavero del sistema. Bedrock usa la cadena de AWS.
use crate::{LlmError, ProviderKind};

const SERVICE: &str = "dev.lira.app";

fn entry(kind: ProviderKind) -> Result<keyring::Entry, LlmError> {
    if kind == ProviderKind::Bedrock {
        return Err(LlmError::Config(
            "Bedrock usa las credenciales de AWS, no el llavero".into(),
        ));
    }
    keyring::Entry::new(SERVICE, kind.as_str())
        .map_err(|e| LlmError::Config(format!("llavero no disponible: {e}")))
}

pub fn get_api_key(kind: ProviderKind) -> Result<String, LlmError> {
    entry(kind)?.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => LlmError::Auth(format!(
            "no hay clave de {0}: guárdala con `lira-summarize --set-key {0}`",
            kind.as_str()
        )),
        e => LlmError::Config(format!("llavero: {e}")),
    })
}

pub fn set_api_key(kind: ProviderKind, key: &str) -> Result<(), LlmError> {
    entry(kind)?
        .set_password(key.trim())
        .map_err(|e| LlmError::Config(format!("llavero: {e}")))
}
