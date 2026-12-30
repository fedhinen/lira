//! Descarga y caché de modelos en `Application Support/Lira/models/<id>/`.
//! Un archivo con su nombre final ya pasó la verificación SHA-256: la descarga
//! va a `*.part` y solo se renombra si el hash coincide.
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelId {
    SileroVad,
    ParakeetTdtV3,
    WhisperLargeV3Turbo,
    /// Español, inglés, italiano y portugués.
    TinyAsr,
    /// Detector de idioma de TinyASR.
    TinyLid,
    /// Cancelador de eco del texto en vivo.
    DtlnAec,
}

struct ModelFile {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
}

impl ModelId {
    fn dir_name(self) -> &'static str {
        match self {
            Self::SileroVad => "silero-vad-v6.2",
            Self::ParakeetTdtV3 => "parakeet-tdt-0.6b-v3-int8",
            Self::WhisperLargeV3Turbo => "whisper-large-v3-turbo-q5_0",
            Self::TinyAsr => "tinyasr-en-es-it-pt",
            Self::TinyLid => "tinylid",
            Self::DtlnAec => "dtln-aec-128",
        }
    }

    // URLs fijadas a un tag o commit para que el hash no cambie.
    fn files(self) -> &'static [ModelFile] {
        match self {
            Self::SileroVad => &[ModelFile {
                name: "silero_vad.onnx",
                url: "https://github.com/snakers4/silero-vad/raw/v6.2/src/silero_vad/data/silero_vad.onnx",
                sha256: "1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3",
            }],
            // Export int8 de istupakov: el repo de parakeet-rs solo trae fp32 (encoder de 2,5 GB).
            Self::ParakeetTdtV3 => &[
                ModelFile {
                    name: "encoder-model.int8.onnx",
                    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/2b137ccbd5ba5421c1e1391a227af0ab94a9beb5/encoder-model.int8.onnx",
                    sha256: "e8d4ad9e39f32d3fa75d7b688bd125fb9e4e471f84ef633254d8407982c80642",
                },
                ModelFile {
                    name: "decoder_joint-model.int8.onnx",
                    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/2b137ccbd5ba5421c1e1391a227af0ab94a9beb5/decoder_joint-model.int8.onnx",
                    sha256: "d72f8bc415771d70a03ce0bc5cb4d585ea1affb38d6c8177b44552915e5863b6",
                },
                ModelFile {
                    name: "vocab.txt",
                    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/2b137ccbd5ba5421c1e1391a227af0ab94a9beb5/vocab.txt",
                    sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
                },
            ],
            Self::WhisperLargeV3Turbo => &[ModelFile {
                name: "ggml-large-v3-turbo-q5_0.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
                sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            }],
            Self::TinyAsr => &[ModelFile {
                name: "en-es-it-pt.tzf.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/en-es-it-pt.tzf.gz",
                sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
            }],
            Self::TinyLid => &[ModelFile {
                name: "tinylid.bin.gz",
                url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/tinylid.bin.gz",
                sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
            }],
            Self::DtlnAec => &[
                ModelFile {
                    name: "model_128_1.onnx",
                    url: "https://github.com/fastrepl/anarlog/raw/ee0a447517555a7e43a7f8166919fc1b02b7e733/crates/aec/data/models/model_128_1.onnx",
                    sha256: "a060e46a6bebed03d6360262d814851dc6c2806cec7c1b6a388e617cae7c082c",
                },
                ModelFile {
                    name: "model_128_2.onnx",
                    url: "https://github.com/fastrepl/anarlog/raw/ee0a447517555a7e43a7f8166919fc1b02b7e733/crates/aec/data/models/model_128_2.onnx",
                    sha256: "6b6e312f701a3fad2aac2981ca1ed978d25dffa0bc8da9f33235a2e91f56705a",
                },
            ],
        }
    }

    /// Ya está descargado y verificado.
    pub fn is_ready(self) -> bool {
        let dir = lira_core::paths::models_dir().join(self.dir_name());
        self.files().iter().all(|f| dir.join(f.name).exists())
    }

    /// Archivo principal (para modelos de un solo archivo).
    pub fn main_file(self) -> &'static str {
        self.files()[0].name
    }
}

/// Devuelve la carpeta del modelo, descargando lo que falte.
/// `progress(nombre, bytes, total)` se llama durante cada descarga.
pub fn ensure_model(
    id: ModelId,
    mut progress: impl FnMut(&str, u64, Option<u64>),
) -> Result<PathBuf> {
    // El hilo en vivo y el pipeline pueden pedir el mismo modelo a la vez.
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = lira_core::paths::models_dir().join(id.dir_name());
    fs::create_dir_all(&dir)?;
    #[cfg(target_os = "android")]
    let tls = ureq::tls::TlsProvider::Rustls;
    #[cfg(not(target_os = "android"))]
    let tls = ureq::tls::TlsProvider::NativeTls;
    let agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(tls)
                .build(),
        )
        .build()
        .new_agent();
    for f in id.files() {
        let dest = dir.join(f.name);
        if dest.exists() {
            continue;
        }
        let mut resp = agent
            .get(f.url)
            .call()
            .map_err(|e| {
                eprintln!("descarga de {}: {e}", f.url);
                Error::Download(match e {
                    ureq::Error::StatusCode(c) => format!("el servidor respondió {c}"),
                    _ => "revisa tu conexión a internet".into(),
                })
            })?;
        let total = resp.body().content_length();
        let reader = resp.body_mut().as_reader();
        fetch(reader, &dest, f.sha256, |n| progress(f.name, n, total))?;
    }
    Ok(dir)
}

fn fetch(
    mut reader: impl Read,
    dest: &Path,
    sha256: &str,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let part = dest.with_extension("part");
    let mut out = fs::File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress(done);
    }
    out.sync_all()?;
    let got = format!("{:x}", hasher.finalize());
    if got != sha256 {
        let _ = fs::remove_file(&part);
        return Err(Error::Download(format!(
            "{}: SHA-256 {got}, se esperaba {sha256}",
            dest.display()
        )));
    }
    fs::rename(&part, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_verifies_hash_before_publishing() {
        let dir = std::env::temp_dir().join(format!("lira-models-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("m.bin");
        // sha256("abc")
        let ok = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(fetch(&b"abd"[..], &dest, ok, |_| {}).is_err());
        assert!(!dest.exists() && !dest.with_extension("part").exists());
        fetch(&b"abc"[..], &dest, ok, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"abc");
    }
}
