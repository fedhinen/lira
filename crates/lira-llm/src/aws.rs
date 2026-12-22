//! Perfiles de `~/.aws/config`, renovación de la sesión SSO y modelos de Bedrock.
//! El rol temporal se configura en el perfil (`role_arn` + `source_profile`) y lo
//! resuelve la cadena de credenciales de `aws-config`.
use crate::LlmError;
use crate::providers::bedrock::sdk_config;
use aws_sdk_bedrock::types::{InferenceProfileType, ModelModality};
use aws_sdk_bedrockruntime::config::ProvideCredentials;
use std::collections::HashMap;
use std::path::PathBuf;

type Profiles = Vec<(String, HashMap<String, String>)>;

/// Nombres de los perfiles de `AWS_CONFIG_FILE` o `~/.aws/config`, en orden.
pub fn profiles() -> Result<Vec<String>, LlmError> {
    Ok(read_config()?.into_iter().map(|(name, _)| name).collect())
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("AWS_CONFIG_FILE")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".aws/config")))
}

fn read_config() -> Result<Profiles, LlmError> {
    let Some(path) = config_path() else {
        return Ok(Vec::new());
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(parse_config(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(LlmError::Config(format!("{}: {e}", path.display()))),
    }
}

/// `[default]` y `[profile X]` con sus claves; ignora `[sso-session …]` y demás secciones.
fn parse_config(text: &str) -> Profiles {
    let mut out: Profiles = Vec::new();
    let mut current = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let section = section.trim();
            let name = match section.strip_prefix("profile ") {
                Some(n) => Some(n.trim()),
                None => (section == "default").then_some("default"),
            };
            current = name.is_some();
            if let Some(n) = name {
                out.push((n.to_owned(), HashMap::new()));
            }
        } else if current
            && let Some((k, v)) = line.split_once('=')
            && let Some((_, keys)) = out.last_mut()
        {
            keys.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    out
}

/// El perfil, o el `source_profile` del que asume el rol, usa IAM Identity Center.
fn uses_sso(profiles: &Profiles, name: &str) -> bool {
    let mut name = name;
    // Cadena acotada por si hay un ciclo de source_profile.
    for _ in 0..8 {
        let Some((_, keys)) = profiles.iter().find(|(n, _)| n == name) else {
            return false;
        };
        if keys.contains_key("sso_session") || keys.contains_key("sso_start_url") {
            return true;
        }
        match keys.get("source_profile") {
            Some(src) => name = src,
            None => return false,
        }
    }
    false
}

/// Comprueba que el perfil da credenciales. Si no y es de SSO, lanza `aws sso login`
/// (abre el navegador) y vuelve a comprobar una vez.
pub async fn ensure_session(profile: &str) -> Result<(), LlmError> {
    let Err(first) = credentials(profile).await else {
        return Ok(());
    };
    let config = read_config()?;
    if !config.iter().any(|(n, _)| n == profile) {
        return Err(LlmError::Config(format!(
            "no existe el perfil de AWS «{profile}»"
        )));
    }
    if !uses_sso(&config, profile) {
        return Err(first);
    }
    // shortcut: bloquea el hilo mientras dura el login; pasar a spawn_blocking cuando lo llame la UI.
    let status = std::process::Command::new(aws_cli())
        .args(["sso", "login", "--profile", profile])
        .status()
        .map_err(|e| {
            LlmError::Config(format!(
                "no se pudo ejecutar `aws sso login` ({e}). Instala AWS CLI v2 (2.22 o posterior)."
            ))
        })?;
    if !status.success() {
        return Err(LlmError::Auth(format!(
            "`aws sso login --profile {profile}` falló"
        )));
    }
    credentials(profile).await
}

/// Abierta desde Finder, la app hereda un PATH mínimo (`/usr/bin:/bin:…`) sin `aws`:
/// se prueban también las rutas del instalador oficial y de Homebrew.
fn aws_cli() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from))
        .map(|d| d.join("aws"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| "aws".into())
}

async fn credentials(profile: &str) -> Result<(), LlmError> {
    let config = sdk_config(Some(profile), None).await;
    let provider = config
        .credentials_provider()
        .ok_or_else(|| LlmError::Config("sin proveedor de credenciales de AWS".into()))?;
    provider
        .provide_credentials()
        .await
        .map(drop)
        .map_err(|e| LlmError::Auth(format!("perfil «{profile}»: {e}")))
}

#[derive(Debug, Clone, PartialEq)]
pub struct BedrockModel {
    /// Lo que se pasa como `--model`: id del modelo o del perfil de sistema, o ARN del de aplicación.
    pub id: String,
    pub name: String,
    pub kind: &'static str,
}

/// Modelos de texto de la región y perfiles de inferencia (de sistema y de aplicación).
pub async fn list_models(
    profile: Option<&str>,
    region: Option<&str>,
) -> Result<Vec<BedrockModel>, LlmError> {
    let client = aws_sdk_bedrock::Client::new(&sdk_config(profile, region).await);
    let err = |e: String| LlmError::Server(format!("Bedrock: {e}"));
    let mut out = Vec::new();
    for (ty, kind, arn) in [
        (
            InferenceProfileType::Application,
            "application-profile",
            true,
        ),
        (InferenceProfileType::SystemDefined, "system-profile", false),
    ] {
        let items = client
            .list_inference_profiles()
            .type_equals(ty)
            .into_paginator()
            .items()
            .send()
            .collect::<Result<Vec<_>, _>>()
            .await
            .map_err(|e| err(aws_sdk_bedrock::error::DisplayErrorContext(e).to_string()))?;
        out.extend(items.into_iter().map(|p| BedrockModel {
            id: if arn {
                p.inference_profile_arn
            } else {
                p.inference_profile_id
            },
            name: p.inference_profile_name,
            kind,
        }));
    }
    let models = client
        .list_foundation_models()
        .by_output_modality(ModelModality::Text)
        .send()
        .await
        .map_err(|e| err(aws_sdk_bedrock::error::DisplayErrorContext(e).to_string()))?;
    out.extend(models.model_summaries().iter().map(|m| BedrockModel {
        id: m.model_id.clone(),
        name: format!(
            "{} {}",
            m.provider_name.as_deref().unwrap_or_default(),
            m.model_name.as_deref().unwrap_or_default()
        ),
        kind: "foundation-model",
    }));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\
[default]
region = us-east-1

[profile dev]
sso_session = corp
sso_account_id = 111122223333
sso_role_name = Developer

[sso-session corp]
sso_start_url = https://corp.awsapps.com/start
sso_region = us-east-1

[profile lira]
role_arn = arn:aws:iam::111122223333:role/lira-bedrock
source_profile = dev
role_session_name = lira

# comentario
[profile keys]
aws_access_key_id = AKIA...
";

    #[test]
    fn lee_perfiles() {
        let p = parse_config(CONFIG);
        let names: Vec<&str> = p.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["default", "dev", "lira", "keys"]);
        assert_eq!(p[2].1["source_profile"], "dev");
        assert!(!p.iter().any(|(_, k)| k.contains_key("sso_start_url")));
    }

    #[test]
    fn detecta_sso_por_source_profile() {
        let p = parse_config(CONFIG);
        assert!(uses_sso(&p, "dev"));
        assert!(uses_sso(&p, "lira"));
        assert!(!uses_sso(&p, "keys"));
        assert!(!uses_sso(&p, "nope"));
    }
}
