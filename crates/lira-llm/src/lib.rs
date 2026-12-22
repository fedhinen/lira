//! Nota estructurada de una reunión a partir de su transcripción, con un contrato que
//! implementan OpenAI, Anthropic y Amazon Bedrock. Solo sale del equipo el texto.
pub mod aws;
mod prompt;
pub mod providers;
pub mod schema;
mod secrets;
mod types;

pub use secrets::{get_api_key, set_api_key};
pub use types::*;

use serde_json::Value;
use std::future::Future;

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
