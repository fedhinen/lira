//! Descarga y caché de modelos en `Application Support/Lira/models/<id>/`.
//! Un archivo con su nombre final ya pasó la verificación SHA-256: la descarga
//! va a `*.part` y solo se renombra si el hash coincide.
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelId {
    SileroVad,
    ParakeetTdtV3,
    WhisperLargeV3Turbo,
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
        }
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
    let dir = lira_core::paths::models_dir().join(id.dir_name());
    fs::create_dir_all(&dir)?;
    let agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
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
            .map_err(|e| Error::Download(format!("{}: {e}", f.url)))?;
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
