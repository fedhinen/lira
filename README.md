<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="branding/logo/kit/variants/lira-horizontal-white.svg">
    <img src="branding/logo/kit/lira-horizontal.svg" alt="Lira" width="280">
  </picture>
</p>

<p align="center">Notas de reuniones para macOS: graba sin bot, transcribe en tu Mac o por API y resume con citas.</p>

---

Lira graba el audio del sistema y tu micrófono durante una videollamada, sin unirse a la reunión. Al detener la grabación transcribe en tu Mac (o con una API, si lo prefieres), separa quién habla y genera un título, un resumen, decisiones y tareas. Cada punto del resumen cita el fragmento de la transcripción que lo respalda.

## Qué hace

- **Graba sin bot**: audio del sistema y micrófono en dos pistas, directo a disco. Se puede pausar.
- **Notas durante la llamada**: editor por bloques (títulos, listas, tareas, menú `/`) desde la ventana principal o el panel flotante, que no roba el foco.
- **Transcripción local**: VAD, diarización y ASR con Whisper, Parakeet TDT v3 o [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) de Telegram (32 MB, el más rápido). Español e inglés.
- **Realtime** (⌘⇧N): muestra el texto en el panel flotante mientras grabas, con TinyASR en tu Mac. Resta del micrófono el eco del altavoz, así que no hacen falta audífonos. Es una vista previa: al detener se repasa el audio completo y se separan los hablantes.
- **Transcripción por API** (opcional): OpenAI, Groq o AssemblyAI. Se envía un solo audio mono comprimido con las dos pistas. Solo AssemblyAI separa a cada participante; las otras distinguen entre tú y los demás. Si se corta por la red o la cuota, continúa donde se quedó.
- **Resumen con citas**: título, resumen, decisiones y tareas; las notas que escribiste pesan más. **Resumir de nuevo** lo rehace con otro proveedor sin volver a transcribir.
- **Transcribir de nuevo**: rehace solo la transcripción con el motor que elijas, sin tocar el resumen. Necesita el audio original.
- **Historial**: búsqueda de texto completo (sin importar tildes), renombrar hablantes, exportar a Markdown.

## Privacidad

Con los motores locales, que son los predeterminados, el audio **no sale de tu Mac**. Si en Ajustes eliges OpenAI, Groq o AssemblyAI para transcribir, el audio de la reunión se envía a ese proveedor; en AssemblyAI, Lira pide borrarlo al terminar. Por lo demás, solo la transcripción y tus notas se envían al proveedor de LLM que configures. Las claves de API se guardan en el Llavero de macOS; Bedrock usa tus credenciales de AWS.

Grabar sin bot no avisa a los demás participantes. En muchos lugares hay que informarles o pedirles consentimiento.

## Requisitos

- macOS 15 o posterior, Apple Silicon (pensada para una M1 con 8 GB).
- Una cuenta en **OpenAI**, **Anthropic** o **Amazon Bedrock** para los resúmenes.
- Espacio para los modelos de transcripción, que se descargan la primera vez y se verifican con SHA-256.

## Instalación

1. Descarga `Lira-<versión>.zip` de [Releases](../../releases) y mueve `Lira.app` a Aplicaciones.
2. La app está firmada ad-hoc, no notarizada. La primera vez ábrela con clic derecho → **Abrir**, o quita la cuarentena:
   ```sh
   xattr -dr com.apple.quarantine /Applications/Lira.app
   ```
3. Concede **Grabación de pantalla y audio del sistema** y **Micrófono** en la pantalla de bienvenida. macOS aplica el primero al reabrir la app.
4. En **Ajustes**, elige el proveedor de LLM y pega tu clave (o el perfil y la región de AWS para Bedrock).

## Android

`android/` es una versión para usar el teléfono como **grabadora** (Android 10 o posterior, arm64). Graba una sola pista en segundo plano, con notas y texto en vivo opcional; al detener transcribe en el teléfono con TinyASR (38 MB, se descarga una vez). El resumen se pide con un botón a OpenAI, Anthropic o Bedrock (con API key y región). No separa hablantes ni sincroniza con el Mac. Las claves se cifran con Android Keystore.

Para instalarla, descarga `Lira-<versión>.apk` de [Releases](../../releases) en el teléfono, ábrelo y permite instalar apps de esa fuente.

Para compilarla, necesitas el SDK de Android (plataforma 37.2 y NDK 28.2.13676358), JDK 21 y las herramientas de Rust para Android:

```sh
rustup target add aarch64-linux-android && cargo install cargo-ndk
cd android && ANDROID_HOME=<ruta del SDK> ./gradlew installDebug
```

`./gradlew assembleRelease` firma con la clave de `~/.android-keys/lira.properties` (`storeFile`, `storePassword`, `keyAlias` y `keyPassword`); sin ella el APK sale sin firmar. Android no instala una compilación de depuración encima de una de release, ni al revés: hay que desinstalar antes, y eso borra las grabaciones.

## Compilar desde el código

Necesitas Rust estable (edición 2024) y las Command Line Tools de Xcode.

```sh
cargo run -p lira              # la app
cargo run -p lira -- --gallery # galería de componentes
scripts/bundle.sh lira         # target/bundle/Lira.app (release, firmada ad-hoc)
```

Herramientas de línea de comandos para probar cada etapa por separado:

| Binario | Qué hace |
|---|---|
| `lira-rec [--out DIR]` | Graba sistema y micrófono a WAV |
| `lira-process <dir> [--engine parakeet\|whisper\|tinyasr\|openai\|groq\|assemblyai]` | Transcribe una grabación (las API leen la clave de `LIRA_API_KEY`) |
| `lira-summarize <dir> --provider …` | Resume una transcripción con un proveedor |

## Estructura

| Ruta | Contenido |
|---|---|
| `app/` | Interfaz en [gpui](https://www.gpui.rs): ventanas, componentes y orquestador |
| `android/` | App de Android: Kotlin y Compose sobre `lira-mobile` |
| `crates/lira-mobile` | Núcleo de Android, expuesto a Kotlin con UniFFI |
| `crates/lira-engine` | Estados y cola de trabajos, comunes al escritorio y a Android |
| `crates/lira-core` | Tipos compartidos, estados de la reunión y rutas |
| `crates/lira-capture` | Captura con ScreenCaptureKit y permisos |
| `crates/lira-pipeline` | Remuestreo, VAD, diarización y ASR |
| `crates/tinyasr` | Copia de [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) (Apache-2.0) |
| `crates/lira-llm` | Proveedores de LLM y esquema del resumen |
| `crates/lira-store` | SQLite con búsqueda de texto completo |
| `infra/bedrock-lira.yaml` | CloudFormation: perfil de inferencia y rol mínimo para Bedrock |
| `branding/logo/kit` | Logo, ícono y [guía de marca](branding/logo/kit/GUIA.md) |

Los datos viven en `~/Library/Application Support/Lira` (base de datos, grabaciones y modelos).
