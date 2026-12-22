//! Nota estructurada de una reunión a partir de su transcripción, con un contrato que
//! implementan OpenAI, Anthropic y Amazon Bedrock. Solo sale del equipo el texto.
mod prompt;
pub mod schema;
mod secrets;
mod types;

pub use secrets::{get_api_key, set_api_key};
pub use types::*;
