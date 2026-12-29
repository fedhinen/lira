//! Claves de API en el llavero del sistema, una por cuenta (`openai`, `anthropic`, `groq`…). Bedrock usa la cadena de AWS.
use crate::{LlmError, ProviderKind};

const SERVICE: &str = "dev.lira.app";

fn entry(account: &str) -> Result<keyring::Entry, LlmError> {
    keyring::Entry::new(SERVICE, account)
        .map_err(|e| LlmError::Config(format!("llavero no disponible: {e}")))
}

fn account(kind: ProviderKind) -> Result<&'static str, LlmError> {
    if kind == ProviderKind::Bedrock {
        return Err(LlmError::Config(
            "Bedrock usa las credenciales de AWS, no el llavero".into(),
        ));
    }
    Ok(kind.as_str())
}

pub fn get_api_key(kind: ProviderKind) -> Result<String, LlmError> {
    get_key(account(kind)?)
}

pub fn set_api_key(kind: ProviderKind, key: &str) -> Result<(), LlmError> {
    set_key(account(kind)?, key)
}

/// Clave de una cuenta que no es de un proveedor de resúmenes (transcripción por API).
pub fn get_key(account: &str) -> Result<String, LlmError> {
    entry(account)?.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => LlmError::Auth(format!(
            "no hay clave de {account}: guárdala en Ajustes"
        )),
        e => LlmError::Config(format!("llavero: {e}")),
    })
}

pub fn set_key(account: &str, key: &str) -> Result<(), LlmError> {
    entry(account)?
        .set_password(key.trim())
        .map_err(|e| LlmError::Config(format!("llavero: {e}")))
}
