//! Nota estructurada de una reunión a partir de su transcripción, con un contrato que
//! implementan OpenAI, Anthropic y Amazon Bedrock. Solo sale del equipo el texto.
mod prompt;
pub mod schema;
mod types;

pub use types::*;
