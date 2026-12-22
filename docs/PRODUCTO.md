# Lira: documento de producto

Aplicación de escritorio para macOS que graba reuniones **sin bot**, captura el audio del sistema y del micrófono, y al terminar la grabación genera transcripción, resumen y título. Todo el procesamiento de audio es local; solo el texto sale hacia el proveedor de LLM que el usuario configure.

> Estado: v0.2. Decisiones de la v0.1 cerradas (ver sección 10). Los puntos marcados como **[SUPUESTO]** se tomaron por defecto y se pueden cambiar.
>
> Planes de implementación: [`docs/plans/`](plans/), uno por hito (sección 9).

---

## 1. Objetivos y no objetivos

**Objetivos**
- Grabar llamadas de 15 min (típico), 30–45 min y más, sin que se una un bot a la reunión.
- Funcionar en una Mac M1 con 8 GB de RAM sin que el usuario note la carga.
- Transcribir **al finalizar** la grabación, no en vivo.
- Producir una nota estructurada (título, resumen, elementos de acción) a partir de la transcripción y de las notas que el usuario escribió durante la llamada.
- Conservar un historial consultable de reuniones.
- Dejar el proveedor de LLM como configuración, no como dependencia fija.
- Reuniones en **español e inglés**.

**No objetivos (por ahora)**
- Transcripción en vivo.
- Unirse a reuniones, calendarios o integraciones con plataformas de videollamada.
- Colaboración multiusuario o sincronización en la nube.
- Soporte para Windows o Linux (la arquitectura no debe impedirlo, pero no es prioridad).
- macOS anterior a 15.

---

## 2. Flujo de trabajo

### 2.1 Estados de una reunión

```
Idle ──start──▶ Recording ◀──pause/resume──▶ Paused
                    │
                  stop
                    ▼
              Processing ──▶ Summarizing ──▶ Ready
                    │              │
                    └──── Error ◀──┘   (reintentable por etapa)
```

| Estado | Qué ocurre |
|---|---|
| **Recording** | Se escribe audio a disco en dos pistas (micrófono y sistema). El usuario puede escribir notas. |
| **Paused** | Se deja de escribir audio. El eje de tiempo de la reunión no avanza mientras dura la pausa. |
| **Processing** | Pipeline local: remuestreo, VAD, diarización, transcripción. |
| **Summarizing** | Llamada al LLM con transcripción y notas del usuario. Devuelve título, resumen y elementos de acción. |
| **Ready** | La reunión aparece en el historial con sus tres pestañas. |
| **Error** | Cada etapa se puede reintentar sin volver a grabar. El audio original se conserva hasta que termine bien. |

### 2.2 Pipeline de procesamiento

```
stop recording
  ├─ pista micrófono → 16 kHz mono → VAD → segmentos ──────────┐
  └─ pista sistema   → 16 kHz mono → VAD → segmentos           │
                         └→ diarización (quién habla) ─────────┤
                                                               ▼
                              ASR por segmento (secuencial, un modelo a la vez)
                                                               ▼
                    unir por timestamps (offset original de cada segmento)
                                                               ▼
                         transcripción con hablantes → LLM → nota estructurada
```

Reglas del pipeline:
1. **El micrófono se etiqueta como "Yo"** sin diarización. La diarización corre solo sobre la pista del sistema.
2. **El VAD trocea por silencios**, nunca por tiempo fijo, para no cortar palabras y mantener cada segmento dentro del límite del ASR.
3. **Se guarda el offset de cada segmento** respecto al audio original. Sin ese mapa se pierden los timestamps al recortar silencio.
4. **Un modelo cargado a la vez**: VAD, luego diarización y por último ASR. Se libera cada uno antes de cargar el siguiente.
5. Las pistas se escriben a disco durante la grabación. Nunca se acumulan en memoria.

### 2.3 Qué recibe el LLM

- La transcripción con hablantes, marcas de tiempo e **id de segmento** (`[S12]`), para poder citarla.
- Las **notas del usuario** con su marca de tiempo relativa. Se tratan como señal de importancia: lo que el usuario anotó pesa más al resumir.
- Instrucciones de salida estructurada (JSON Schema, ver 5.2). La nota se escribe en el idioma de la reunión.

---

## 3. Vistas y navegación

El sistema visual es el de [`DESIGN.md`](../DESIGN.md), adaptado a Lira: los mismos tokens y reglas, traducidos a un módulo `theme` de gpui, con una sección de marca propia.

### 3.1 Ventana principal

- **Barra lateral / historial**: lista de reuniones ordenada por fecha, con título, duración y búsqueda.
- **Vista de reunión** con tres pestañas:

| Pestaña | Contenido |
|---|---|
| **Resumen** | Generado por el LLM. Título, resumen y **elementos de acción** con casillas marcables. |
| **Notas** | Lo que el usuario escribe durante la llamada. Editable antes y después. |
| **Transcripción** | Texto completo con hablantes y marcas de tiempo, de solo lectura. |

### 3.2 Resumen

- El **título lo genera el LLM** y el usuario puede editarlo.
- Estructura mínima: título, resumen breve, elementos de acción (casillas), decisiones tomadas.
- **Citas numeradas** (①②③): cada punto del resumen enlaza al fragmento de transcripción que lo respalda. Al hacer clic se abre la pestaña Transcripción en ese punto. **[SUPUESTO] Entran en v1** (plan 06). El LLM devuelve referencias a segmentos desde el plan 04.
- Botón para **regenerar** el resumen (por ejemplo con otro proveedor o instrucciones distintas) sin repetir la transcripción.

### 3.3 Notas

- Editor de texto simple (Markdown) que acepta escritura continua durante la grabación.
- Cada línea o bloque guarda su marca de tiempo relativa al inicio de la grabación (sin contar pausas).
- Debe abrirse rápido desde el elemento flotante, sin pasar por la ventana principal.

### 3.4 Elemento flotante

Ventana pequeña, **opaca** (sin transparencia), siempre visible mientras haya una grabación.

| Control | Comportamiento |
|---|---|
| **Detener** | Finaliza la grabación y lanza el procesamiento. Pide confirmación si la reunión es larga o hay notas sin guardar. |
| **Pausar / Reanudar** | Alterna entre Recording y Paused. El mismo botón cambia de icono. |
| **Abrir notas** | Abre la pestaña Notas de la reunión en curso. |
| **Indicador y temporizador** | Punto de grabación y tiempo transcurrido. En pausa cambia de color. |

Requisitos de la ventana:
- Siempre por encima de otras ventanas y visible en todos los espacios.
- **No debe robar el foco** al hacer clic (panel que no activa la app), para no interrumpir lo que el usuario esté haciendo en la videollamada.
- Arrastrable y con posición recordada entre sesiones.
- Opaca por decisión de diseño: debe leerse con cualquier fondo.

Implementación: gpui `WindowKind::PopUp` ya crea en macOS un `NSPanel` con `NonactivatingPanel`, nivel `NSPopUpWindowLevel` y `CanJoinAllSpaces`, así que cubre estos requisitos sin código AppKit propio.

### 3.5 Historial

- Lista de reuniones con título, fecha, duración, estado y búsqueda de texto completo (título, notas, transcripción, resumen).
- Acciones: abrir, regenerar resumen, reintentar etapa fallida, exportar a Markdown, eliminar.
- Política de retención del audio original configurable: conservar, o borrar tras procesar con éxito. **[SUPUESTO] Por defecto: conservar.**

---

## 4. Dependencias

Versiones de referencia consultadas en crates.io el 2026-12-21. Se fijan en cada plan.

### 4.1 Núcleo

| Función | Crate | Notas |
|---|---|---|
| Captura de audio del sistema y micrófono | `screencapturekit` 12.x | Feature `macos_15_0`: audio del sistema y micrófono desde el mismo `SCStream`. Sin `cpal`. |
| VAD | `silero` 0.7 (alternativa: `voice_activity_detector`) | Silero VAD. Entrega segmentos de voz con histéresis. |
| Diarización | `speakrs` 0.8 (alternativas: `pyannote-rs`, `polyvoice`) | Pipeline de pyannote community-1. Con la feature `coreml` no depende de `ort`. |
| Transcripción (principal) | `parakeet-rs` 0.5 | Parakeet TDT 0.6B v3 (multilingüe, ES/EN) vía ONNX Runtime, modelo int8, en CPU: CoreML es inestable con este modelo. |
| Transcripción (alternativa) | `whisper-rs` 0.16 | whisper.cpp con large-v3-turbo q5_0 (~574 MB). Respaldo si Parakeet no rinde bien en español. |

> `parakeet-rs` fija `ort =2.0.0-rc.15` y `silero` pide `^2.0.0-rc.12`. Cargo debería unificarlos en rc.15, pero hay que confirmar que `silero` compila con esa versión. `speakrs` con `coreml` no usa `ort`. Debe quedar una sola versión de `ort` en el árbol (`cargo tree -i ort`). Ver el plan 02.

### 4.2 Infraestructura

| Función | Crate | Notas |
|---|---|---|
| Persistencia e historial | `rusqlite` 0.44 (feature `bundled`) con SQLite y FTS5 | Búsqueda de texto completo incluida. |
| Escritura/lectura de WAV | `hound` 3.5 | |
| Remuestreo a 16 kHz | `rubato` 5.x | |
| Cliente HTTP para LLM | `reqwest` 0.13 + `serde` | OpenAI y Anthropic. |
| Bedrock | `aws-sdk-bedrockruntime` + `aws-sdk-bedrock` + `aws-config` | API `Converse`; listado de modelos y perfiles de inferencia. |
| Runtime asíncrono | `tokio` | Solo en el hilo del LLM; la UI usa el executor de gpui. |
| Secretos (API keys) | `keyring` 4.x (Llavero de macOS) | No guardar claves en texto plano. |

### 4.3 Interfaz

**gpui** 0.3 (`gpui` + `gpui_platform`). UI nativa en Rust, sin webview, con un solo lenguaje. El panel flotante se resuelve con `WindowKind::PopUp` (ver 3.4).

---

## 5. Proveedores de LLM

### 5.1 Principio

El proveedor es **configurable y abierto**. El núcleo no conoce a ningún proveedor concreto: define un contrato y cada proveedor lo implementa.

### 5.2 Contrato

```rust
trait LlmProvider {
    /// Genera la nota estructurada a partir de la entrada de la reunión.
    async fn summarize(&self, input: SummaryInput) -> Result<MeetingSummary>;
}

struct SummaryInput {
    transcript: Vec<Segment>,   // id, hablante, inicio, fin, texto
    user_notes: Vec<NoteBlock>, // texto + marca de tiempo relativa
    language: Option<String>,
    extra_instructions: Option<String>,
}

struct MeetingSummary {
    title: String,
    summary: String,
    key_points: Vec<KeyPoint>,     // texto, citas
    action_items: Vec<ActionItem>, // texto, responsable opcional, citas
    decisions: Vec<Decision>,      // texto, citas
}
// "citas" = Vec<u32> con ids de Segment que respaldan el punto (§3.2).
```

La salida se pide con un único JSON Schema, que comparten los tres proveedores. Detalle en el [plan 04](plans/04-llm.md).

### 5.3 Proveedores iniciales

| Proveedor | API | Salida estructurada | Credenciales | Modelo por defecto |
|---|---|---|---|---|
| **OpenAI** | Responses API | `text.format` = `json_schema`, `strict: true` | Clave en el llavero | configurable |
| **Anthropic** | Messages API | `output_config.format` = `json_schema` | Clave en el llavero | `claude-sonnet-5-6` |
| **Amazon Bedrock** | `Converse` (bedrock-runtime) | `outputConfig.textFormat` = `json_schema` | Cadena de credenciales de AWS: perfil de `~/.aws/config` y región en Ajustes (login SSO si la sesión venció), sin clave en el llavero | `global.anthropic.claude-sonnet-5-6` o un perfil de inferencia de aplicación |

Cada proveedor declara: nombre, URL base (o región), modelo, credenciales y límite de contexto.

### 5.4 Transcripciones largas

Una llamada de 45 minutos puede superar la ventana de contexto de algunos modelos. Estrategia: si la transcripción no cabe, resumir por bloques y combinar los resúmenes parciales en una segunda llamada. El proveedor declara su límite y el núcleo decide.

---

## 6. Modelo de datos

```
Meeting
  id, created_at, duration_sec, state, failed_stage
  title            (generado por el LLM, editable)
  summary_json, action_items (con estado hecho/pendiente)
  language
  audio_mic_path, audio_system_path, audio_retained: bool
  provider_used, model_used

Segment            (transcripción)
  id, meeting_id, start_sec, end_sec, speaker, text, source (mic|system)

Speaker
  meeting_id, label ("Persona 1"), display_name (editable)

Note
  meeting_id, t_sec (relativo, sin pausas), text

Setting
  retención de audio, idioma por defecto, motor ASR, proveedor activo,
  perfil/región de AWS, posición del flotante, recordatorio de consentimiento
```

El almacenamiento en disco es local: `~/Library/Application Support/Lira/lira.db` más `meetings/<id>/` con el audio.

---

## 7. Recursos y rendimiento

Objetivo: Mac M1, 8 GB de RAM. Estimaciones, no mediciones: se confirman con `/usr/bin/time -l` e Instruments en los planes 01, 02 y 06.

| Fase | RAM estimada |
|---|---|
| Grabando (audio directo a disco) | menos de 200 MB |
| VAD | menos de 50 MB |
| Diarización | 200–500 MB |
| ASR (Parakeet int8 o Whisper q5_0) | ~1–1.5 GB |
| **Pico de procesamiento** | **~1.5–2.5 GB** |

Riesgos de consumo: Parakeet en fp32 en vez de int8, cargar todos los modelos a la vez, acumular audio en memoria y segmentos largos para el ASR. (El riesgo de una webview pesada desaparece con gpui.)

---

## 8. Permisos y privacidad

- **macOS**: permisos de *Grabación de pantalla y audio del sistema* y de *Micrófono*. La app debe explicar para qué se pide cada uno antes del aviso del sistema.
- El audio **nunca sale del equipo**. Solo la transcripción y las notas se envían al proveedor de LLM elegido, y la app lo indica claramente en la configuración.
- **Consentimiento**: grabar sin bot no avisa a los demás participantes. Conviene mostrar un recordatorio configurable de que en muchas jurisdicciones hay que informar o pedir consentimiento a quienes participan.
- Claves de API en el llavero, nunca en archivos de configuración. Bedrock usa las credenciales de AWS del sistema.

---

## 9. Hitos

| # | Hito | Plan |
|---|---|---|
| 1 | Captura: dos pistas a disco desde ScreenCaptureKit, con pausa y reanudación. | [01-captura.md](plans/01-captura.md) |
| 2 | Pipeline local: remuestreo, VAD, ASR y unión por timestamps, medido con llamadas reales de 15 y 45 min. | [02-pipeline-local.md](plans/02-pipeline-local.md) |
| 3 | Diarización sobre la pista del sistema. | [03-diarizacion.md](plans/03-diarizacion.md) |
| 4 | LLM: contrato, tres proveedores, título y resumen estructurado. | [04-llm.md](plans/04-llm.md) |
| 5 | UI: elemento flotante, vista de reunión con tres pestañas e historial. | [05-ui.md](plans/05-ui.md) |
| 6 | Pulido: búsqueda, exportar, regenerar, reintentos por etapa, citas numeradas. | [06-pulido.md](plans/06-pulido.md) |

---

## 10. Decisiones

- [x] Proveedores de LLM iniciales: **OpenAI, Anthropic y Amazon Bedrock**.
- [x] Framework de interfaz: **gpui**.
- [x] Idiomas de las reuniones: **español e inglés**.
- [x] Versión mínima de macOS: **15** (sin `cpal`).
- [x] Sistema visual: **`DESIGN.md` adaptado**.
- [x] Citas numeradas del resumen: **v1** [SUPUESTO].
- [x] Retención por defecto del audio original: **conservar** [SUPUESTO].
- [ ] Parakeet frente a Whisper como motor principal: Parakeet por defecto; se confirma con las mediciones del plan 02.
