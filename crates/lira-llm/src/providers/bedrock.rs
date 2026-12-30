//! Amazon Bedrock `Converse` con salida estructurada (`outputConfig.textFormat`). Se usa
//! en lugar de una herramienta forzada porque Claude 5.5+ rechaza `toolChoice` forzado.
//! Credenciales: la cadena de AWS (perfil de ~/.aws, SSO, rol asumido o variables).
pub use super::bedrock_http::DEFAULT_MODEL;
use super::bedrock_http::parse_output;
use crate::{LlmError, LlmProvider, ProviderConfig, ProviderKind, StructuredRequest};
use aws_config::{BehaviorVersion, retry::RetryConfig};
use aws_sdk_bedrockruntime::{
    Client,
    error::{DisplayErrorContext, SdkError},
    operation::converse::ConverseError,
    types::{
        ContentBlock, ConversationRole, ConverseOutput, InferenceConfiguration,
        JsonSchemaDefinition, Message, OutputConfig, OutputFormat, OutputFormatStructure,
        OutputFormatType, SystemContentBlock,
    },
};
use serde_json::Value;

pub struct Bedrock {
    client: Client,
    model: String,
    max_tokens: u32,
    context_limit: usize,
}

impl Bedrock {
    pub async fn new(cfg: &ProviderConfig) -> Self {
        Self {
            client: Client::new(
                &sdk_config(cfg.aws_profile.as_deref(), cfg.aws_region.as_deref()).await,
            ),
            model: cfg.model.clone(),
            max_tokens: cfg.max_output_tokens,
            context_limit: cfg.context_limit,
        }
    }
}

/// Sin los reintentos del SDK: los hace `summarize_meeting`.
pub(crate) async fn sdk_config(
    profile: Option<&str>,
    region: Option<&str>,
) -> aws_config::SdkConfig {
    let mut loader =
        aws_config::defaults(BehaviorVersion::latest()).retry_config(RetryConfig::disabled());
    if let Some(p) = profile {
        loader = loader.profile_name(p);
    }
    if let Some(r) = region {
        loader = loader.region(aws_config::Region::new(r.to_owned()));
    }
    loader.load().await
}

impl LlmProvider for Bedrock {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Bedrock
    }

    fn context_limit(&self) -> usize {
        self.context_limit
    }

    async fn complete_structured(&self, req: StructuredRequest) -> Result<Value, LlmError> {
        let config = |e: aws_sdk_bedrockruntime::error::BuildError| LlmError::Config(e.to_string());
        let format = OutputFormat::builder()
            .r#type(OutputFormatType::JsonSchema)
            .structure(OutputFormatStructure::JsonSchema(
                JsonSchemaDefinition::builder()
                    .name("meeting_summary")
                    .schema(crate::schema::summary_schema().to_string())
                    .build()
                    .map_err(config)?,
            ))
            .build()
            .map_err(config)?;
        let message = Message::builder()
            .role(ConversationRole::User)
            .content(ContentBlock::Text(req.user))
            .build()
            .map_err(config)?;
        let resp = self
            .client
            .converse()
            .model_id(&self.model)
            .system(SystemContentBlock::Text(req.system))
            .messages(message)
            .inference_config(
                InferenceConfiguration::builder()
                    .max_tokens(self.max_tokens.min(i32::MAX as u32) as i32)
                    .build(),
            )
            .output_config(OutputConfig::builder().text_format(format).build())
            .send()
            .await
            .map_err(|e| map_error(e, &self.model))?;
        let text = match resp.output {
            Some(ConverseOutput::Message(m)) => m
                .content
                .into_iter()
                .rev()
                .find_map(|b| b.as_text().ok().cloned()),
            _ => None,
        };
        parse_output(resp.stop_reason.as_str(), text.as_deref())
    }
}

fn map_error<R>(err: SdkError<ConverseError, R>, model: &str) -> LlmError
where
    R: std::fmt::Debug + Send + Sync + 'static,
{
    let SdkError::ServiceError(_) = &err else {
        // Red, tiempo agotado o credenciales que no se pudieron resolver.
        return LlmError::Network(DisplayErrorContext(&err).to_string());
    };
    let e = err.into_service_error();
    let msg = e.meta().message().unwrap_or_default().to_owned();
    match e {
        ConverseError::ThrottlingException(_) => LlmError::RateLimited { retry_after: None },
        ConverseError::AccessDeniedException(_) => LlmError::Auth(format!(
            "Bedrock denegó el acceso a «{model}»: habilita el modelo en la consola de Bedrock \
             (Model access) en esta región y revisa los permisos del rol. {msg}"
        )),
        ConverseError::ResourceNotFoundException(_) => {
            LlmError::Config(format!("modelo «{model}» no encontrado en Bedrock: {msg}"))
        }
        // Bedrock informa aquí también de schemas rechazados y salidas que no lo cumplen.
        ConverseError::ValidationException(_) => LlmError::Config(format!("Bedrock: {msg}")),
        ConverseError::ServiceUnavailableException(_)
        | ConverseError::InternalServerException(_)
        | ConverseError::ModelNotReadyException(_)
        | ConverseError::ModelTimeoutException(_)
        | ConverseError::ModelErrorException(_) => LlmError::Server(format!("Bedrock: {msg}")),
        e => LlmError::Server(format!("Bedrock: {}", DisplayErrorContext(&e))),
    }
}
