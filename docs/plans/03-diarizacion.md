# Plan 03: Diarización de la pista del sistema

Referencia: [PRODUCTO.md](../PRODUCTO.md) §2.2 (reglas 1 y 4) y §7. Depende del [plan 02](02-pipeline-local.md).

## Contexto

Después del plan 02, todo lo que llega por la pista del sistema sale como `"Otros"`. Para que el resumen asigne elementos de acción a personas concretas hay que distinguir a los hablantes remotos. El micrófono sigue siendo `"Yo"` sin diarizar. La diarización se carga después del VAD y se libera antes del ASR, para respetar la regla de un modelo a la vez.

## Objetivo

Cada segmento de la pista del sistema lleva una etiqueta estable dentro de la reunión (`Persona 1`, `Persona 2`…), y los segmentos se parten donde cambia el hablante.

## Alcance

**Dentro**
- `speakrs` con CoreML sobre `system.wav` a 16 kHz.
- Asignación de hablantes a los segmentos de VAD.
- Partición por cambio de hablante.
- Tabla `Speaker` en el modelo de dominio.

**Fuera**
- Renombrar hablantes en la UI (plan 06).
- Reconocer a una persona entre reuniones (huellas de voz).
- Diarizar el micrófono (sala con varias personas): queda como idea futura.

## Crates y versiones

| Crate | Versión | Uso |
|---|---|---|
| `speakrs` | 0.8.1 (`default-features = false`, features `coreml`, y `online` si se descarga el modelo con el crate) | `OwnedDiarizationPipeline::from_pretrained(ExecutionMode::CoreMl)`; resultado `discrete_diarization.to_segments()` |
| `pyannote-rs` | 0.3 | Respaldo, solo si `speakrs` falla |

Requisitos: `speakrs` necesita rustc 1.96 o superior (la máquina tiene 1.100). Con `coreml` no usa `ort`, así que no choca con el plan 02. Hay que confirmarlo con `cargo tree -i ort` después de añadirlo.

## Archivos y módulos

- `crates/lira-pipeline/src/diarize.rs`: `diarize(samples_16k: &[f32]) -> Result<Vec<SpeakerTurn { start, end, speaker: u16 }>>`.
- `crates/lira-pipeline/src/assign.rs`: `assign(vad: Vec<VadSegment>, turns: &[SpeakerTurn]) -> Vec<VadSegment>`, donde `VadSegment` gana `speaker: Option<u16>`.
- `crates/lira-pipeline/src/lib.rs`: se añade la etapa `Diarize` a la secuencia y a `ProgressEvent`.
- `crates/lira-core/src/model.rs`: `Speaker { label: String, display_name: Option<String> }`; `Segment.speaker` pasa a ser una referencia a la etiqueta.

## Pasos

1. **Dependencia.** Añadir `speakrs` con `coreml` y comprobar que `cargo tree -i ort` sigue igual que en el plan 02.
2. **Modelos.** Ver qué descarga `from_pretrained` y dónde (`ModelManager`, `required_model_files(ExecutionMode::CoreMl)`). Redirigir la caché a `Application Support/Lira/models/speakrs/` si el crate lo permite; si no, documentar la ruta y que `models.rs` del plan 02 la descargue con hash.
3. **Etapa de diarización.** Sobre la pista del sistema ya remuestreada: `pipeline.run(&samples)` y luego `to_segments()`. Las etiquetas del crate se convierten a `u16` en orden de primera aparición. Al terminar, `drop(pipeline)`.
4. **Nueva secuencia en `run`:** remuestrear mic → VAD mic → remuestrear system → VAD system → `drop(vad)` → **diarizar system → `drop(diar)`** → cargar ASR → ASR → unión. Durante la diarización solo se retienen los segmentos de VAD (pocos KB) y las muestras de la pista del sistema.
5. **Asignación.** Para cada `VadSegment` del sistema:
   - Se calcula el solapamiento con cada turno.
   - Si un solo hablante cubre al menos el 70 %, se le asigna.
   - Si hay cambio de hablante dentro del segmento, se parte en el límite del turno, siempre que los dos trozos midan al menos 1 s. Si no, se asigna al hablante mayoritario.
   - Si el segmento no se solapa con ningún turno, se asigna al turno más cercano (±1 s) o queda como `Persona ?`.
6. **Etiquetas.** `Persona N` según el orden de primera aparición. Se guardan en `transcript.json` como lista `speakers` aparte, para que el plan 06 pueda renombrarlas sin reescribir los segmentos.
7. **Modo de rendimiento.** Empezar con `ExecutionMode::CoreMl` y comparar con `CoreMlFast` (ventana de 2 s) en tiempo y en calidad.
8. **Respaldo.** Si `speakrs` no compila, falla con audio real o supera 500 MB, se implementa `diarize.rs` sobre `pyannote-rs` (segmentación + embeddings con el `ort` del plan 02) con la misma firma.

## Riesgos

- **Audio comprimido de videollamada.** El códec de Meet o Zoom degrada las voces y puede fusionar hablantes parecidos. Se mide con llamadas reales.
- **Habla solapada.** pyannote detecta solapes; aquí se simplifica asignando al mayoritario.
- **CoreML en la primera ejecución.** La compilación del modelo puede tardar decenas de segundos; hay que mostrarlo en el progreso.

## Verificación

1. `cargo test -p lira-pipeline assign`: casos sintéticos de solapamiento total, partición, segmento sin turno y trozos menores de 1 s.
2. Llamada real de 3 o más personas, de 15 min. Revisión manual de 20 segmentos al azar: al menos el 85 % con el hablante correcto.
3. `/usr/bin/time -l lira-process <dir>` sobre la reunión de 45 min del plan 02: RSS pico de la etapa por debajo de 500 MB (se observa con Instruments o con un log de RSS por etapa) y pico global todavía por debajo de 2,5 GB.
4. Repetir la tabla del plan 02 con una columna de tiempo de diarización.

## Criterio de terminado

- La pista del sistema sale con `Persona N` estables, con un acierto de al menos 85 % en la prueba manual.
- La regla de un modelo a la vez se cumple: un log por etapa muestra cargas y liberaciones en orden.
- Sin una segunda versión de `ort`.
