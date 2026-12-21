# Plan 04: LLM, contrato y tres proveedores

Referencia: [PRODUCTO.md](../PRODUCTO.md) §2.3, §5 y §8. Depende de los planes [02](02-pipeline-local.md) y [03](03-diarizacion.md) (formato de `transcript.json`).

## Contexto

La transcripción con hablantes y las notas del usuario se convierten en una nota estructurada: título, resumen, elementos de acción, decisiones y citas a segmentos. El núcleo no conoce a ningún proveedor; define un contrato que implementan **OpenAI, Anthropic y Amazon Bedrock**. Solo sale del equipo el texto, nunca el audio.

## Objetivo

Un crate `lira-llm` con `trait LlmProvider`, las tres implementaciones, un JSON Schema único para `MeetingSummary`, troceado para transcripciones largas, reintentos y un CLI `lira-summarize <dir> --provider X` que escribe `summary.json`.

## Alcance

**Dentro**
- Contrato, schema y prompt bilingüe.
- Los tres proveedores.
- Credenciales: llavero para OpenAI y Anthropic, cadena de AWS para Bedrock.
- Resumen por bloques.
- Reintentos y errores tipados.

**Fuera**
- UI de Ajustes (plan 05).
- Regenerar el resumen desde la UI y mostrar las citas (plan 06).
- Streaming de la respuesta: no hace falta, porque el resultado se muestra completo.

## Crates y versiones

| Crate | Versión | Uso |
|---|---|---|
| `reqwest` | 0.13 (`json`, `rustls`) | OpenAI y Anthropic |
| `tokio` | 1.55 (`rt-multi-thread`, `macros`, `time`) | Runtime del hilo LLM |
| `serde`, `serde_json` | 1 | Tipos y schema |
| `schemars` | 1 | Genera el JSON Schema desde `MeetingSummary` (después se ajusta: `additionalProperties: false` y todos los campos `required`) |
| `aws-config` | 1.15 (`behavior-version-latest`) | Credenciales y región |
| `aws-sdk-bedrockruntime` | 1.161 | API `Converse` |
| `keyring` | 4.2 (backend del llavero de macOS) | Claves de OpenAI y Anthropic |
| `async-trait` | 0.1 | Solo si hace falta `dyn LlmProvider` (el trait async nativo no es compatible con `dyn`) |
| `thiserror` | 2 | `LlmError` |

## Archivos y módulos

- `crates/lira-llm/src/lib.rs`: `trait LlmProvider`, `ProviderKind`, `ProviderConfig`, `summarize_meeting(provider, input)` con la lógica de bloques.
- `types.rs`:
  - `SummaryInput { transcript: Vec<Segment>, user_notes: Vec<NoteBlock>, language: Option<String>, extra_instructions: Option<String> }`.
  - `MeetingSummary { title, summary, action_items: Vec<ActionItem { text, owner: Option<String>, citations: Vec<u32> }>, decisions: Vec<Decision { text, citations }>, key_points: Vec<KeyPoint { text, citations }> }`.
  - Las citas son ids de `Segment` (plan 02).
- `schema.rs`: el schema como `serde_json::Value`, generado una vez y validado en tests.
- `prompt.rs`: plantilla del sistema y armado del mensaje.
- `providers/openai.rs`, `providers/anthropic.rs` y `providers/bedrock.rs`.
- `secrets.rs`: `get_api_key(kind)` y `set_api_key(kind, key)` sobre `keyring::Entry::new("dev.lira.app", kind)`.
- `chunking.rs`: estimación de tokens y división en bloques.
- `src/bin/lira-summarize.rs`.

## Contrato

```rust
pub trait LlmProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    fn context_limit(&self) -> usize; // en tokens
    async fn complete_structured(&self, req: StructuredRequest) -> Result<serde_json::Value, LlmError>;
}

pub struct ProviderConfig {
    pub kind: ProviderKind,              // OpenAi | Anthropic | Bedrock
    pub model: String,
    pub base_url: Option<String>,        // OpenAI/Anthropic: permite compatibles y proxys
    pub aws_profile: Option<String>,     // Bedrock
    pub aws_region: Option<String>,      // Bedrock
    pub context_limit: usize,
    pub max_output_tokens: u32,
}
```

El proveedor solo sabe hacer una llamada con salida estructurada. `summarize_meeting` en `lib.rs` arma el prompt, decide si trocear y deserializa a `MeetingSummary`. Así los tres proveedores comparten la lógica y cada uno se reduce a unas 100 líneas.

## Detalle por proveedor

**OpenAI**: `POST {base_url|https://api.openai.com}/v1/responses`
- `model`, `instructions` (sistema), `input` (mensaje de usuario) y `max_output_tokens`.
- `text: { format: { type: "json_schema", name: "meeting_summary", schema, strict: true } }`.
- Respuesta: se concatena el texto de `output[].content[]` con `type == "output_text"` y se parsea como JSON. Si la respuesta trae `refusal`, se devuelve `LlmError::Refused`.
- Cabecera `Authorization: Bearer <clave del llavero>`. El modelo por defecto lo elige el usuario en Ajustes; no se fija ninguno en el código.

**Anthropic**: `POST {base_url|https://api.anthropic.com}/v1/messages`
- Cabeceras `x-api-key` y `anthropic-version` (se fija la versión vigente al implementar; consultar los docs oficiales).
- Cuerpo: `model` (por defecto `claude-sonnet-5-5`), `max_tokens`, `system`, `messages`.
- `output_config: { format: { type: "json_schema", schema } }`. El schema debe llevar `additionalProperties: false` en cada objeto y no usar las features que no se admiten (ver "Structured outputs schema rules" en los docs).
- Respuesta: el texto del bloque `content[0]` es el JSON. Se comprueba `stop_reason`: `max_tokens` → `LlmError::Truncated`, que se reintenta con más `max_tokens` o troceando; `refusal` → `LlmError::Refused`.
- No se envía `temperature` ni la configuración de thinking: se usan los valores por defecto del modelo.

**Amazon Bedrock**: `aws-sdk-bedrockruntime` con `Converse`
- `aws_config::defaults(BehaviorVersion::latest()).profile_name(p).region(r).load().await`. Se usan las credenciales del sistema (`~/.aws`, SSO o variables de entorno); no se guarda nada en el llavero.
- `client.converse().model_id(m)` (por defecto `anthropic.claude-sonnet-5-5`, configurable con cualquier modelo de Converse) con `.system(SystemContentBlock::Text(..))`, `.messages(..)` e `.inference_config(max_tokens)`.
- Salida estructurada portable entre modelos: `.tool_config(ToolConfiguration { tools: [Tool::ToolSpec { name: "meeting_summary", input_schema: Json(schema) }], tool_choice: Tool("meeting_summary") })`. El resultado se lee del bloque `ToolUse.input` (un `Document`, que se convierte a `serde_json::Value`).
- Errores: `ThrottlingException` → reintento; `AccessDeniedException` o modelo no habilitado → `LlmError::Auth` con un mensaje que explica cómo habilitar el modelo en la consola de Bedrock.

## Prompt

- **Sistema** (en inglés, que es más estable para instrucciones):
  - Rol: el modelo toma notas de una reunión.
  - Debe escribir **en el idioma dominante de la transcripción** o en `language` si viene fijado.
  - Debe citar ids de segmento que existan.
  - No debe inventar responsables: `owner` se deja nulo si no está claro.
  - Las notas del usuario indican qué le importó. Esos puntos tienen prioridad en `summary` y `key_points`.
  - Va con `extra_instructions` al final.
- **Usuario**:
  - `<transcript>`, con una línea por segmento: `[S12 03:41–03:52] Persona 2: texto`.
  - `<user_notes>`, con `[03:45] texto`.
  - Los hablantes renombrados (plan 06) se envían con su nombre.

## Transcripciones largas (§5.4)

1. Se estiman los tokens como `caracteres / 3.5` (conservador para español) más el prompt.
2. Si superan `context_limit × 0.6`, se trocea en bloques consecutivos por segmentos completos, con un tamaño objetivo de `context_limit × 0.4`.
3. Fase *map*: cada bloque genera un `MeetingSummary` parcial con el mismo schema, con citas a sus propios ids (globales, así que no hay que remapear).
4. Fase *reduce*: se envían los resúmenes parciales y las notas del usuario, y sale el `MeetingSummary` final. Las citas se conservan de los parciales.
5. Con los límites por defecto (Claude 5.5, 1M de tokens) casi nunca se trocea; está pensado para modelos pequeños en Bedrock u OpenAI.

## Reintentos y errores

- `LlmError { Auth, RateLimited { retry_after }, Server, Network, Refused, Truncated, InvalidOutput(serde_err), Config }`.
- Hasta 4 reintentos con backoff exponencial y jitter ante `RateLimited`, `Server` y `Network`, respetando `retry-after`. Un `InvalidOutput` se reintenta una sola vez.
- El orquestador marca la reunión `Error { stage: Summarizing }` con el mensaje. El audio y la transcripción quedan intactos.

## Pasos

1. Tipos y schema. Test que comprueba que el schema cumple las reglas comunes: `additionalProperties: false`, todos los campos `required` y sin `minLength` ni `format` no admitidos.
2. Prompt y armado del mensaje, con test de snapshot.
3. `secrets.rs` y `lira-summarize --set-key openai|anthropic`.
4. Proveedor Anthropic, luego OpenAI y luego Bedrock. Cada uno con un test de deserialización sobre una respuesta grabada en `tests/fixtures/`.
5. `summarize_meeting` con la lógica de bloques. Test con un proveedor falso de `context_limit` pequeño que fuerza map/reduce.
6. Reintentos, con test que simula 429 → 200 usando el proveedor falso.
7. Validación posterior: las citas que no existan en el `transcript` se descartan y se registra un aviso.
8. CLI: `lira-summarize <dir> --provider anthropic|openai|bedrock [--model M] [--profile P --region R]` escribe `summary.json` y `summary.md`.

## Riesgos

- **Diferencias de schema entre proveedores.** OpenAI en modo `strict` exige todos los campos en `required` y opcionales como `["string","null"]`. Se usa un único schema compatible con los tres.
- **Modelos de Bedrock sin herramientas.** Algunos modelos de Converse no admiten `toolChoice` forzado. Se documenta la lista de modelos probados y se da un error claro con los demás.
- **Privacidad.** Se registra qué proveedor y modelo se usaron (`provider_used`, `model_used`). No se registra el contenido en los logs.

## Verificación

1. `cargo test -p lira-llm`: schema, prompt, deserialización de los tres fixtures, map/reduce y reintentos.
2. Llamada real por proveedor con el `transcript.json` de 15 min en español del plan 02:
   - El JSON es válido y el título está en español.
   - Los elementos de acción son razonables en una revisión manual.
   - Todas las citas apuntan a segmentos que existen y respaldan el punto (revisar 5).
3. Lo mismo con la grabación en inglés: la nota sale en inglés.
4. Reunión de 45 min con `context_limit` forzado a 16k (`--context-limit 16000`): se ejecuta map/reduce y el resultado es coherente.

## Criterio de terminado

- Los tres proveedores devuelven un `MeetingSummary` válido con la misma entrada.
- Las claves solo están en el llavero, y Bedrock funciona con un perfil de AWS.
- Map/reduce funciona y un fallo deja la reunión en un estado que se puede reintentar.
