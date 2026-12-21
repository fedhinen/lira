# Plan 02: Pipeline local (remuestreo, VAD, ASR y unión)

Referencia: [PRODUCTO.md](../PRODUCTO.md) §2.2, §4.1 y §7. Depende del [plan 01](01-captura.md).

## Contexto

Con `mic.wav` y `system.wav` en disco (48 kHz mono f32), hay que convertirlos en una transcripción con marcas de tiempo fieles al audio original. Todo debe caber en una M1 de 8 GB: un modelo cargado a la vez, audio leído en streaming y segmentos cortos para el ASR. Las reuniones son en español e inglés. Parakeet TDT 0.6B v3 es multilingüe y detecta el idioma solo; Whisper queda como respaldo.

## Objetivo

Un crate `lira-pipeline` y un CLI `lira-process <dir>` que producen `transcript.json` (segmentos con `source`, `speaker`, `start`, `end` y `text`) a partir de una carpeta de reunión. Las mediciones reales de este plan cierran la decisión Parakeet o Whisper.

## Alcance

**Dentro**
- Remuestreo de 48 kHz a 16 kHz.
- VAD con mapa de offsets.
- ASR con Parakeet y, tras una feature, Whisper.
- Unión por timestamps de las dos pistas.
- Descarga y caché de modelos.
- Medición de RAM y tiempo.

**Fuera**
- Diarización: el plan 03 la inserta entre el VAD y el ASR. Aquí la pista del sistema sale con hablante `"Otros"`.
- UI de progreso (plan 05). Aquí se emite un `ProgressEvent` por canal y el CLI lo imprime.

## Crates y versiones

| Crate | Versión | Uso |
|---|---|---|
| `rubato` | 5.1 | Remuestreo por bloques (`FftFixedIn` o `SincFixedIn`) |
| `hound` | 3.5 | Lectura en streaming de los WAV |
| `silero` | 0.7 (default `bundled`, usa `ort`) | `Session::bundled()`, `detect_speech`, `SpeechOptions` |
| `parakeet-rs` | 0.5 (default `cpu`) | `ParakeetTDT::from_pretrained`, `transcribe_samples(..., Some(TimestampMode::Sentences))` |
| `whisper-rs` | 0.16 (opcional, feature `whisper`) | large-v3-turbo q5_0 |
| `ort` | `=2.0.0-rc.15` (transitiva) | La fija `parakeet-rs` |
| `hf-hub` o `reqwest` (blocking) | — | Descarga de modelos |
| `sha2` | 0.10 | Verificación de hash de los modelos |

## Archivos y módulos

- `crates/lira-pipeline/src/lib.rs`: `run(meeting_dir, PipelineConfig, progress_tx) -> Result<Transcript>`.
- `resample.rs`: `resample_to_16k(wav_path) -> Vec<f32>` por bloques de 1024 muestras. Una pista de 45 min a 16 kHz mono f32 son unos 173 MB. Se acepta tenerla en memoria **una pista a la vez**, solo durante VAD y ASR. Si la medición lo exige, se pasa a un archivo temporal `*.16k.f32` con `mmap`.
- `vad.rs`: `segments(samples_16k) -> Vec<VadSegment { offset_sec, len_sec }>`.
- `asr/mod.rs`: `trait AsrEngine { fn transcribe(&mut self, samples: &[f32]) -> Result<AsrOutput>; }`, con `AsrOutput { text, sentences: Vec<(start, end, text)> }`.
- `asr/parakeet.rs` y `asr/whisper.rs` (este último tras `#[cfg(feature = "whisper")]`).
- `merge.rs`: une las dos pistas y produce `Vec<Segment>` ordenado.
- `models.rs`: `ensure_model(ModelId) -> PathBuf`, que descarga a `Application Support/Lira/models/<id>/` y verifica el hash.
- `src/bin/lira-process.rs`: el CLI.
- `lira-core::model::Segment` gana `id: u32`, que el plan 04 usa para las citas `[S12]`.

## Pasos

1. **Dependencias y `ort` (obligatorio primero).** Añadir `silero` y `parakeet-rs`, y ejecutar `cargo tree -i ort -e normal`. Debe salir **una sola** versión, rc.15. `silero` pide `^2.0.0-rc.12`, así que Cargo puede unificar en rc.15, pero hay que confirmar que `silero` compila contra rc.15. Plan B si no compila: `voice_activity_detector` o cargar el ONNX de Silero con el `ort` de parakeet (~150 líneas, el modelo es pequeño).
2. **Remuestreo.** Lectura de `hound` por bloques, remuestreo con `rubato` y salida f32 a 16 kHz. Test: un tono de 1 kHz de 10 s debe medir 160 000 ± 1 muestras.
3. **VAD.**
   - `Session::bundled()` y `detect_speech` con `SpeechOptions` a 16 kHz: umbral 0,5, silencio mínimo 300 ms, voz mínima 250 ms y padding de 100 ms.
   - **Duración máxima de 25 s por segmento.** Si un segmento la supera, se parte en el frame de menor probabilidad dentro de la ventana de 15 a 25 s, con `Session::last_probabilities()` o recalculando con `process_stream`.
   - Cada `VadSegment` guarda `offset_sec` en el eje del WAV original, que es el eje de la reunión porque el plan 01 ya excluye las pausas.
   - Se hace `drop(session)` explícito al terminar.
4. **Modelos.**
   - Parakeet: `altunenes/parakeet-rs`, carpeta `parakeet-tdt-0.6b-v3`. Se usan los archivos int8 si están; si no, se cuantizan con el script del crate y se documenta.
   - Whisper: `ggml-large-v3-turbo-q5_0.bin`.
   - Descarga en el primer uso con progreso, y verificación con SHA-256 fijado en `models.rs`.
5. **ASR.**
   - `ParakeetTDT::from_pretrained(dir, Some(ExecutionConfig::cpu()))`, en CPU porque CoreML es inestable con este modelo.
   - Por cada segmento, `transcribe_samples(&samples[a..b], 16000, 1, Some(TimestampMode::Sentences))`. Los tiempos de las frases son relativos al segmento; se les suma `offset_sec`.
   - Se procesa primero la pista `mic` y luego `system`, con el mismo modelo cargado. Después se hace `drop(engine)`.
6. **Whisper (feature `whisper`).** `WhisperContext` con `language = Some("es" | "en")` si Ajustes lo fija, o `None` para que lo detecte. `token_timestamps` activado. Misma interfaz `AsrEngine`.
7. **Unión.**
   - Los segmentos de `mic` reciben `speaker = "Yo"` y `source = Mic`; los de `system` reciben `speaker = "Otros"` (lo reemplaza el plan 03) y `source = System`.
   - Se ordenan por `start` y se numeran (`id`).
   - Eco: si un segmento de `mic` se solapa en más del 80 % con uno de `system` y el texto es casi igual (similitud normalizada por encima de 0,85), se descarta el de `mic`, porque es el altavoz entrando por el micrófono.
8. **Orquestación y memoria.** `run` sigue la secuencia: remuestrear mic → VAD mic → remuestrear system → VAD system → `drop(vad)` → cargar ASR → ASR mic → ASR system → `drop(asr)` → unión. Las muestras de cada pista se liberan en cuanto se dejan de usar.
9. **Progreso.** `ProgressEvent { stage: Resample | Vad | Asr, track, fraction }` por `std::sync::mpsc`.
10. **CLI.** `lira-process <dir> [--engine parakeet|whisper]` escribe `transcript.json` y un `transcript.txt` legible.

## Riesgos

- **Versiones de `ort`** (paso 1). Bloquea todo el plan si no se resuelve.
- **Parakeet en español coloquial.** Si la tasa de error es mala en las pruebas, Whisper pasa a ser el motor principal. Lo decide la tabla de abajo.
- **Memoria de los 173 MB por pista.** Si el pico supera 2,5 GB, se cambia a `mmap` (paso del módulo `resample.rs`).
- **Eco del altavoz en el micrófono.** La heurística del paso 7 es simple; si falla mucho, se valora AEC más adelante.

## Verificación

1. `cargo test -p lira-pipeline`: remuestreo, partición del VAD sobre un WAV sintético con voz y silencios (offsets exactos) y unión con casos de eco.
2. Grabaciones reales con `lira-rec`: **15 min en español, 15 min en inglés y 45 min en español**.
3. Para cada una, `/usr/bin/time -l lira-process <dir> --engine parakeet` y luego `--engine whisper`. Se anota esto:

| Grabación | Motor | Tiempo total | RSS pico | Calidad (revisión manual de 3 tramos de 1 min) |
|---|---|---|---|---|
| 15 min ES | Parakeet | | | |
| 15 min ES | Whisper | | | |
| 15 min EN | Parakeet | | | |
| 15 min EN | Whisper | | | |
| 45 min ES | Parakeet | | | |

4. Comprobación de timestamps: elegir 5 frases de `transcript.txt`, saltar a su `start` en `system.wav` o `mic.wav` con QuickTime y confirmar que coinciden con ±0,5 s, incluidas frases posteriores a una pausa.

## Criterio de terminado

- Una sola versión de `ort` en el árbol.
- Reunión de 45 min procesada con RSS pico por debajo de 2,5 GB y tiempo total por debajo de 10 min en la M1.
- Timestamps con ±0,5 s de precisión.
- Tabla completada y motor principal decidido; el resultado se refleja en §10 de PRODUCTO.md.

## Estado

### Paso 1: `ort`

- `cargo tree -i ort -e normal` da una sola versión, `2.0.0-rc.15`, pero **`silero` 0.7 no compila con ella**: en rc.15 `Session::builder` recibe un `&Environment` y `silero` lo llama sin argumentos (`session.rs:108` y `:128`).
- El plan B `voice_activity_detector` 0.2.1 fija `ort =2.0.0-rc.10`, así que dejaría dos versiones en el árbol. Descartado.
- Decisión: Silero propio en `vad.rs` sobre el `ort` que reexporta `parakeet-rs` (`parakeet_rs::ort`). El modelo es `silero_vad.onnx` v6.2 de snakers4/silero-vad (MIT), el mismo que empaqueta `silero` 0.7, y se descarga y se verifica por SHA-256 como los demás. No hay dependencia directa de `ort`, así que no puede aparecer una segunda versión.
