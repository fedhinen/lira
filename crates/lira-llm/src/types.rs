use lira_core::Segment;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Nota del usuario con su marca de tiempo en el eje de la reunión (segundos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteBlock {
    pub at: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct SummaryInput {
    pub transcript: Vec<Segment>,
    pub user_notes: Vec<NoteBlock>,
    pub language: Option<String>,
    pub extra_instructions: Option<String>,
}

/// Nota estructurada. Las citas son ids de `Segment`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeetingSummary {
    pub title: String,
    pub summary: String,
    pub key_points: Vec<KeyPoint>,
    pub action_items: Vec<ActionItem>,
    pub decisions: Vec<Decision>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyPoint {
    pub text: String,
    pub citations: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionItem {
    pub text: String,
    pub owner: Option<String>,
    pub citations: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub text: String,
    pub citations: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Bedrock,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Bedrock => "bedrock",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub model: String,
    /// OpenAI/Anthropic: permite compatibles y proxys.
    pub base_url: Option<String>,
    pub aws_profile: Option<String>,
    pub aws_region: Option<String>,
    /// En tokens.
    pub context_limit: usize,
    pub max_output_tokens: u32,
}

/// Una llamada con salida estructurada según `crate::schema::summary_schema()`.
#[derive(Debug, Clone, PartialEq)]
pub struct StructuredRequest {
    pub system: String,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LlmError {
    #[error("credenciales rechazadas: {0}")]
    Auth(String),
    #[error("límite de peticiones del proveedor")]
    RateLimited { retry_after: Option<Duration> },
    #[error("error del proveedor: {0}")]
    Server(String),
    #[error("error de red: {0}")]
    Network(String),
    #[error("el modelo rechazó la petición")]
    Refused,
    #[error("la respuesta se cortó por el límite de tokens de salida")]
    Truncated,
    #[error("salida inválida: {0}")]
    InvalidOutput(String),
    #[error("configuración: {0}")]
    Config(String),
}
