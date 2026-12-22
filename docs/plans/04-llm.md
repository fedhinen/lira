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
| `aws-sdk-bedrock` | 1.174 | `ListFoundationModels` y `ListInferenceProfiles` |
| `fastrand` | 2 | Jitter del backoff |
| `aws-config` | 1.15 (`behavior-version-latest`) | Credenciales y región |
| `aws-sdk-bedrockruntime` | 1.161 | API `Converse` |
| `keyring` | 4.2 (backend del llavero de macOS) | Claves de OpenAI y Anthropic |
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
- Cabeceras `Authorization: Bearer <clave>` (`x-api-key` es legado) y `anthropic-version: 2026-10-21`, la vigente.
- Cuerpo: `model` (por defecto `claude-sonnet-5-6`), `max_tokens`, `system`, `messages`.
- `output_config: { format: { type: "json_schema", schema } }`. El schema debe llevar `additionalProperties: false` en cada objeto y no usar las features que no se admiten (ver "Structured outputs schema rules" en los docs).
- Respuesta: el JSON es el último bloque `text` de `content`. Se comprueba `stop_reason`: `max_tokens` → `LlmError::Truncated`; `refusal` → `LlmError::Refused`; `schema_enforcement_failed` (modelos posteriores a 5.5) → `LlmError::InvalidOutput`.
- No se envía `temperature` ni la configuración de thinking: se usan los valores por defecto del modelo.

**Amazon Bedrock**: `aws-sdk-bedrockruntime` con `Converse`
- `aws_config::defaults(BehaviorVersion::latest()).profile_name(p).region(r).load().await`. Se usan las credenciales del sistema (`~/.aws`, SSO o variables de entorno); no se guarda nada en el llavero.
- `client.converse().model_id(m)` (por defecto el perfil `global.anthropic.claude-sonnet-5-6`, o el ARN de un perfil de inferencia de aplicación) con `.system(SystemContentBlock::Text(..))`, `.messages(..)` e `.inference_config(max_tokens)`.
- Salida estructurada con `.output_config(OutputConfig { text_format: OutputFormat { type: JsonSchema, structure: JsonSchema(JsonSchemaDefinition { name: "meeting_summary", schema: <JSON como texto> }) } })`. El JSON se lee del bloque de texto. No se usa una herramienta forzada: Claude 5.5 y posteriores rechazan `toolChoice` de tipo `tool` o `any`.
- Los reintentos del SDK se desactivan (`RetryConfig::disabled()`): los hace `summarize_meeting`.
- Errores: `ThrottlingException` → reintento; `AccessDeniedException` o modelo no habilitado → `LlmError::Auth` con un mensaje que explica cómo habilitar el modelo en la consola de Bedrock. `ValidationException` → `LlmError::Config` (Bedrock informa así de los schemas rechazados y de las salidas que no lo cumplen).
- Perfiles: `aws::profiles()` lee `~/.aws/config`. `aws::ensure_session(p)` pide credenciales y, si fallan y el perfil (o su `source_profile`) es de IAM Identity Center, lanza `aws sso login --profile p` (CLI v2, PKCE en el navegador) y vuelve a probar. El rol temporal es un perfil con `role_arn` + `source_profile`, que resuelve `aws-config`.
- `aws::list_models` lista los perfiles de inferencia (de aplicación y de sistema) y los modelos de texto de la región.
- `infra/bedrock-lira.yaml`: perfil de inferencia de aplicación etiquetado `app=<CostTag>` (gasto en Cost Explorer) y un rol con permisos mínimos para invocarlo.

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
5. Con los límites por defecto (Claude 5.6, 1M de tokens) casi nunca se trocea; está pensado para modelos pequeños en Bedrock u OpenAI.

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
- **Modelos de Bedrock sin salida estructurada.** `outputConfig.textFormat` solo funciona en los modelos que la admiten (ver "models at a glance" en la guía de Bedrock). Con los demás, Bedrock devuelve `ValidationException`, que llega como `LlmError::Config` con el mensaje de AWS.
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

## Estado

### Hecho (un commit por paso, prefijo `04:`)

- [x] 1. Tipos y schema. El schema está escrito a mano (`schema.rs`, `json!`), sin `schemars`: es una sola estructura y así no hay que retocar lo generado. Dos tests: reglas comunes (`additionalProperties: false`, todo en `required`, sin `$ref`/`oneOf`/`format`/`minLength`/`minimum`…, ≤16 uniones) y claves del schema = claves de un `MeetingSummary` serializado.
- [x] 2. Prompt (`prompt.rs`) con fases `Whole`, `Map` y `Reduce`, y tests de snapshot del mensaje de usuario y del reduce.
- [x] 3. `secrets.rs` sobre `keyring::Entry::new("dev.lira.app", "openai"|"anthropic")` (API `v1` de keyring 4.2). `--set-key` está en el CLI (paso 8).
- [x] 4. Proveedores con fixtures en `tests/fixtures/{anthropic,openai,bedrock}.json`. El mapeo HTTP común está en `providers/http.rs`: 401/403 → `Auth`, 429 → `RateLimited` con `retry-after`, 400/404/413/422 → `Config`, el resto → `Server`.
- [x] 5–7. `summarize_meeting<P: LlmProvider>`: el trait devuelve `impl Future + Send`, sin `dyn` ni `async-trait`; el CLI elige el proveedor con un `match`. El troceado pasa a map/reduce por encima del 60 % del contexto, con bloques del 40 %. Cada bloque map recibe las notas de su tramo y el reduce todas. Reintentos: 4 ante `RateLimited`/`Server`/`Network` (1, 2, 4 y 8 s más hasta un 50 % de jitter, o `retry-after`); un `InvalidOutput` se reintenta 1 vez. Las citas a ids inexistentes se descartan con un aviso por stderr. Tests con un proveedor falso: sin trocear, map/reduce con contexto de 1500, 429 → 529 → 200 con tiempo pausado, se rinde tras 4 reintentos, JSON inválido y sin reintento ante `Refused`.
- [x] 8. `lira-summarize`: lee `transcript.json` (y `notes.json`, `[{ "at": s, "text": … }]`, si existe), sustituye la etiqueta del hablante por `display_name` y escribe `summary.json` (con `provider_used` y `model_used`) y `summary.md`. Opciones `--set-key`, `--list-profiles` y `--list-models`.
- [x] Bedrock: perfiles, login SSO, listado de modelos y `infra/bedrock-lira.yaml` (ver "Detalle por proveedor").

### Diferencias con lo planeado

- **Versión y modelo**: `anthropic-version: 2026-10-21`, auth con Bearer y modelo por defecto `claude-sonnet-5-6` (publicado el 21/12/2026; Sonnet 5.5 pasa a legado). En Bedrock, `global.anthropic.claude-sonnet-5-6`: en `bedrock-runtime` los Claude 5.x van por perfil de inferencia.
- **Bedrock sin herramienta forzada**: Claude 5.5+ devuelve 400 con `toolChoice` forzado. Se usa `outputConfig.textFormat`.
- **`Truncated` no se reintenta solo**: se devuelve el error y se puede repetir con `--max-tokens` mayor o `--context-limit` menor.
- **El contexto por defecto de OpenAI** es 128k (el modelo lo elige el usuario y no se conoce su ventana); se cambia con `--context-limit`.

### Pendiente de prueba real

No se ha hecho ninguna llamada a los proveedores ni se ha desplegado la plantilla. Los tres resultados de "Verificación" 2–4 quedan por medir con credenciales reales.
