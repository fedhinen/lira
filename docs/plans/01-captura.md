# Plan 01: Captura de dos pistas a disco

> **Estado (2026-12-21):** implementado; falta la verificación manual con permisos de TCC (puntos 2–5 de Verificación). Ver [Estado](#estado) al final.

Referencia: [PRODUCTO.md](../PRODUCTO.md) §2.1, §2.2 (regla 5), §7 y §8.

## Contexto

El repo arranca vacío: un crate `lira` con `gpui 0.3` y un `main.rs` de hola mundo. Antes de transcribir hace falta audio fiable. Para eso se graban dos pistas separadas (micrófono y sistema), escritas a disco mientras se graba, con pausa y reanudación que no hacen avanzar el eje de tiempo. Este plan también monta el workspace que usan los cinco planes siguientes.

## Objetivo

Un CLI `lira-rec` que graba el micrófono y el audio del sistema a `mic.wav` y `system.wav` desde un solo `SCStream`, con pausa y reanudación, sin acumular audio en memoria. La captura queda en el crate `lira-capture`, que la app reutilizará en el plan 05.

## Alcance

**Dentro**
- Workspace de Cargo y crate `lira-core` con tipos de dominio y la máquina de estados.
- Crate `lira-capture`: ScreenCaptureKit, escritura de WAV, pausa y reanudación, reloj de la reunión.
- Comprobación de permisos (pantalla y audio del sistema, micrófono).
- Empaquetado mínimo como `.app` con `Info.plist`, porque TCC necesita un bundle para conceder permisos de forma estable.
- Binario `lira-rec` para probar.

**Fuera**
- Persistencia en SQLite (plan 05), UI (plan 05) y procesamiento (planes 02 y 03).
- Elegir dispositivo de micrófono (se usa el predeterminado; se puede añadir con `with_microphone_capture_device_id`).

## Crates y versiones

| Crate | Versión | Uso |
|---|---|---|
| `screencapturekit` | 12.0 (features `macos_15_0`) | `SCStream`, `SCStreamOutputType::{Audio, Microphone}` |
| `hound` | 3.5 | WAV 32-bit float |
| `crossbeam-channel` | 0.5 | Canal acotado entre el callback de SCK y el hilo escritor |
| `thiserror` / `anyhow` | 2 / 1 | Errores tipados en las bibliotecas, `anyhow` en los binarios |
| `serde`, `serde_json` | 1 | `capture.json` con metadatos de la sesión |
| `uuid` | 1 (v7) | Id de reunión ordenable por tiempo |
| `dirs` | 6 | Ruta de `Application Support` |

## Arquitectura común (válida para todos los planes)

```
Cargo.toml                (workspace, resolver 3, edition 2024)
crates/lira-core/         Meeting, Segment, Note, MeetingState, Stage, rutas, errores
crates/lira-capture/      este plan
crates/lira-pipeline/     planes 02 y 03
crates/lira-llm/          plan 04
crates/lira-store/        plan 05 (SQLite + FTS5)
app/                      binario gpui (plan 05)
```

- **Hilos**: la UI usa el executor de gpui. La captura usa la cola de despacho de SCK más un hilo escritor propio. El pipeline corre en un hilo de trabajo que procesa las reuniones una por una. El LLM tiene un runtime `tokio` en su propio hilo. Entre ellos solo hay canales; la UI no bloquea nunca.
- **Máquina de estados** (`lira-core::MeetingState`): `Idle → Recording ⇄ Paused → Processing → Summarizing → Ready`, y `Error { stage: Stage, message }`, donde `Stage ∈ {Processing, Summarizing}` se puede reintentar. Las transiciones se validan en `MeetingState::transition(event) -> Result<MeetingState>`.
- **Disco**: `~/Library/Application Support/Lira/` con `lira.db`, `models/` y `meetings/<uuid>/{mic.wav, system.wav, capture.json}`. Las rutas se calculan solo en `lira-core::paths`.

## Archivos y módulos

- `Cargo.toml`: pasa a ser un workspace. Las dependencias compartidas van en `[workspace.dependencies]`.
- `crates/lira-core/src/{lib.rs, state.rs, model.rs, paths.rs, clock.rs}`
- `crates/lira-capture/src/lib.rs`: API pública `Recorder::start(dir) -> Recorder`, `pause()`, `resume()`, `stop() -> CaptureSummary` y `elapsed() -> Duration`.
- `crates/lira-capture/src/stream.rs`: configuración de `SCStream` y manejadores de salida.
- `crates/lira-capture/src/writer.rs`: hilo escritor, un `hound::WavWriter` por pista.
- `crates/lira-capture/src/permissions.rs`: `CGPreflightScreenCaptureAccess`, `CGRequestScreenCaptureAccess` y `AVCaptureDevice authorizationStatusForMediaType:` (a través de `objc2-av-foundation` o de un `msg_send!` mínimo).
- `crates/lira-capture/src/bin/lira-rec.rs`: CLI.
- `app/` recibe el contenido actual de `src/main.rs` (se mueve sin cambios, para que compile).
- `bundle/Info.plist` y `scripts/bundle.sh`: arman `Lira.app` y `lira-rec.app` y los firman ad-hoc (`codesign -s -`).

## Pasos

1. **Workspace.** Convertir `Cargo.toml` en workspace, mover `src/main.rs` a `app/src/main.rs` y crear los crates vacíos. `cargo build --workspace` debe pasar.
2. **`lira-core`.** Definir `MeetingState`, `Stage`, `MeetingId` (uuid v7) y `paths`. Añadir tests unitarios de todas las transiciones válidas e inválidas.
3. **Reloj de la reunión** (`clock.rs`): `MeetingClock { started_at, paused_total, paused_since }` con `now_meeting() = elapsed_real − paused_total`. Es la única fuente de tiempo para las notas (plan 05) y para el temporizador del flotante.
4. **Stream SCK.**
   - Contenido con `SCShareableContent::get()` y un filtro sobre el display principal.
   - Configuración:
     - Video mínimo: 2×2 px a 1 fps. SCK exige un filtro de display, pero el video se descarta en el manejador.
     - `with_captures_audio(true)`, `with_sample_rate(48000)`, `with_channel_count(2)`.
     - `with_excludes_current_process_audio(true)`.
     - `with_captures_microphone(true)?`.
   - Un manejador por tipo con `add_output_handler`: `Audio` y `Microphone`. `Screen` se ignora.
5. **Del callback al escritor.** El callback solo copia las muestras f32 del `CMSampleBuffer`/`AudioBufferList` a un `Vec<f32>` reutilizado y las envía por un `crossbeam_channel::bounded(64)` junto con `{ track, pts }`. El escritor baja a mono, mezclando L+R en la pista del sistema y tomando el canal 0 del micrófono si viene en estéreo, y escribe con `hound` (48 kHz, 1 canal, f32). Si el canal se llena, se descarta el bloque y se cuenta en `dropped_blocks` en lugar de bloquear el hilo de SCK.
6. **Alineación de pistas.** Se registra el PTS del primer bloque de cada pista. El escritor rellena con ceros la pista que empezó más tarde y, durante la grabación, los huecos de PTS mayores de 50 ms, de modo que `muestra_i ↔ t = i / 48000` en las dos pistas.
7. **Pausa y reanudación.** `pause()` activa un `AtomicBool`. Los callbacks siguen llegando, pero el escritor los descarta y no rellena el hueco. El reloj suma la pausa. Al reanudar se toma la base de PTS de nuevo para que el relleno de huecos no tape la pausa con silencio. El stream sigue abierto durante la pausa para que reanudar sea instantáneo.
8. **Parada.** `stop()` detiene el stream, vacía el canal, hace `finalize()` de los WAV y escribe `capture.json` con `{ started_at, duration_meeting_sec, pauses: [...], dropped_blocks, sample_rate }`.
9. **Permisos.** `Recorder::check_permissions() -> PermissionStatus { screen, microphone }`. Si falta alguno se devuelve un error tipado `CaptureError::PermissionDenied(kind)` sin abrir el stream. El texto que explica cada permiso se muestra en la UI del plan 05; aquí solo va en la salida del CLI.
10. **Bundle.**
    - `Info.plist` con `CFBundleIdentifier = dev.lira.app`, `NSMicrophoneUsageDescription` y `LSMinimumSystemVersion = 15.0`.
    - `NSScreenCaptureUsageDescription` como texto de ayuda (macOS no lo exige, pero sirve).
    - `scripts/bundle.sh <bin>` copia el binario a `X.app/Contents/MacOS` y firma ad-hoc.
11. **CLI `lira-rec`.** `lira-rec [--out DIR]`: Enter pausa o reanuda y `q` detiene. Imprime el reloj de la reunión cada segundo.

## Riesgos

- **Permisos con binarios sin bundle.** TCC asocia el permiso al binario o a la terminal; por eso se prueba siempre desde `lira-rec.app`.
- **Formato de los buffers.** SCK entrega `AudioBufferList` no entrelazado (un buffer por canal). Hay que verificarlo en el ejemplo `03_audio_capture.rs` del crate y no suponer entrelazado.
- **Deriva entre pistas.** Los relojes del micrófono y del sistema pueden derivar unos ms por minuto. El relleno por PTS lo corrige en los huecos; en el plan 02 se mide la desalineación al final de 45 min.
- **Micrófono ocupado por la videollamada.** SCK comparte el dispositivo, pero hay que probarlo con Meet, Zoom y Teams abiertos.

## Verificación

1. [x] `cargo test -p lira-core`: transiciones de estado y reloj, incluido el descuento de pausas.
2. [ ] `scripts/bundle.sh lira-rec` [x], abrir `lira-rec.app` desde Terminal y conceder los dos permisos.
3. [ ] Grabación de 2 min reproduciendo un video con voz y hablando al micrófono, con una pausa de 20 s en el minuto 1.
   - `afinfo mic.wav system.wav`: las dos duran unos 100 s (±0,1 s), es decir, 120 − 20.
   - En la escucha, el tramo de la pausa no aparece en ninguna pista.
   - `capture.json` trae una pausa registrada y `dropped_blocks = 0`.
4. `/usr/bin/time -l lira-rec.app/Contents/MacOS/lira-rec` durante 15 min: `maximum resident set size` por debajo de 200 MB y estable (sin crecer con la duración).
5. [ ] Una prueba con una videollamada real abierta para confirmar que el micrófono se comparte.

## Criterio de terminado

- [x] El workspace compila con `cargo build --workspace` y `cargo clippy --workspace -- -D warnings` limpio.
- [ ] `lira-rec` produce dos WAV alineados, la pausa se descuenta y la RSS queda por debajo de 200 MB en 15 min.
- [x] La denegación de permisos devuelve un error tipado, no un pánico.

## Estado

**Completado** (un commit por paso, prefijo `01:`):
- [x] 1. Workspace (`app/` + `crates/lira-core` + `crates/lira-capture`).
- [x] 2. `lira-core`: `MeetingState`, `Stage`, `Event`, `MeetingId` (uuid v7), `paths`. Tests de todas las transiciones válidas y de que cualquier otro par estado/evento falla.
- [x] 3. `MeetingClock` con tests de pausas.
- [x] 4–8. `lira-capture`: escritor con alineación por PTS (tests sobre la lógica pura `Aligner` y `to_mono`, y uno que escribe WAV reales), stream SCK, pausa, parada con `capture.json`.
- [x] 9. Permisos con error tipado `CaptureError::PermissionDenied(Permission)`.
- [x] 10. `bundle/Info.plist` + `scripts/bundle.sh` (`Lira.app` y `lira-rec.app` firmados ad-hoc, `codesign --verify --strict` pasa).
- [x] 11. CLI `lira-rec`.
- [x] `cargo test --workspace` y `cargo clippy --workspace --all-targets -- -D warnings` limpios. Queda un aviso de manifiesto (`gpui_platform` sin usar en `app/`), heredado; desaparece en el plan 05.

**Pendiente** (requiere permisos de TCC y una persona delante): verificación 2–5 y el criterio de RSS < 200 MB en 15 min.

### Diferencias con lo planeado

API de `screencapturekit` 12.0.2 (comprobada contra el código del crate y sus ejemplos 03 y 09):
- `CMSampleBuffer` viene de `apple-cf` 0.12 y se reexporta en `screencapturekit::prelude`. `audio_buffer_list()` devuelve `Result<AudioBufferList, i32>`; cada `AudioBuffer` trae `number_channels` y `data() -> &[u8]`. No se supone entrelazado ni planar: `writer::to_mono` acepta ambos según `number_channels`. **Sin verificar en vivo** qué formato entrega SCK.
- `add_output_handler(handler, tipo) -> Result<usize>` acepta closures. `with_captures_microphone(true)` devuelve `SCResult<Self>` (requiere la feature `macos_15_0`). El intervalo de frame se fija con `with_minimum_frame_interval(&CMTime::new(1, 1))`.
- Se registra un manejador vacío para `Screen`: el video se sigue descartando, pero así SCK no avisa de frames sin destino.

Implementación:
- La mezcla a mono se hace en el callback (no en el escritor) y cada bloque es un `Vec<f32>` nuevo, no reutilizado: unas 100 asignaciones pequeñas por segundo.
- La pausa no es un `AtomicBool`: `pause()`/`resume()` envían `Msg::Pause`/`Msg::Resume` por el mismo canal (envío bloqueante; los bloques de audio usan `try_send`). El escritor mide la pausa por PTS (último PTS antes de pausar → primer PTS al reanudar) y la descuenta igual en ambas pistas.
- El origen de tiempo es el PTS del primer bloque que llega, de cualquier pista. Si la otra pista trae un PTS algo anterior, queda adelantada esos ms (marcado `shortcut:` en `writer.rs`).
- Al parar, la pista más corta se rellena con silencio hasta igualar a la otra.
- Permisos: en vez de `objc2-av-foundation`, FFI directo a `objc_msgSend` (sin dependencias nuevas). Micrófono en `NotDetermined` no es error: el aviso del sistema aparece al abrir el stream. Sin permiso de pantalla se llama a `CGRequestScreenCaptureAccess` y se devuelve el error (macOS lo aplica al relanzar).
- `capture.json`: `started_at` en segundos Unix, `pauses: [{at_meeting_sec, duration_sec}]`, y un campo extra `wav_duration_sec` para comparar con `duration_meeting_sec`.
- Bundles en `target/bundle/`. Ids: `dev.lira.app` (Lira) y `dev.lira.rec` (lira-rec).
- TCC: al ejecutar `lira-rec.app/Contents/MacOS/lira-rec` desde una terminal, macOS atribuye el permiso a la terminal (proceso responsable), no al bundle. Y cada firma ad-hoc nueva cambia el hash, así que tras recompilar puede volver a pedir permisos.
