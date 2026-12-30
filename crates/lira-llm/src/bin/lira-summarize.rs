//! Resume una carpeta de reunión (`transcript.json` y, si existe, `notes.json`) y escribe
//! `summary.json` y `summary.md`.
use anyhow::{Context, bail};
use lira_core::{Segment, Speaker};
use lira_llm::providers::{
    anthropic, anthropic::Anthropic, bedrock, bedrock::Bedrock, openai::OpenAi,
};
use lira_llm::{
    LlmProvider, MeetingSummary, NoteBlock, ProviderConfig, ProviderKind, SummaryInput, aws,
    summarize_meeting,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const USAGE: &str = "uso:
  lira-summarize <dir> --provider anthropic|openai|bedrock [--model M] [--base-url U]
                 [--profile P] [--region R] [--context-limit N] [--max-tokens N]
                 [--language L] [--instructions TEXTO] [--db PATH]
  lira-summarize --set-key anthropic|openai      (lee la clave de stdin)
  lira-summarize --list-profiles
  lira-summarize --list-models [--profile P] [--region R]";

/// Lo que `lira-process` escribe en `transcript.json`.
#[derive(Deserialize)]
struct Transcript {
    segments: Vec<Segment>,
    #[serde(default)]
    speakers: Vec<Speaker>,
}

#[derive(Serialize)]
struct SummaryFile<'a> {
    provider_used: &'a str,
    model_used: &'a str,
    #[serde(flatten)]
    summary: &'a MeetingSummary,
}

#[derive(Default)]
struct Args {
    dir: Option<PathBuf>,
    provider: Option<ProviderKind>,
    model: Option<String>,
    base_url: Option<String>,
    profile: Option<String>,
    region: Option<String>,
    context_limit: Option<usize>,
    max_tokens: Option<u32>,
    language: Option<String>,
    instructions: Option<String>,
    db: Option<PathBuf>,
    set_key: Option<ProviderKind>,
    list_profiles: bool,
    list_models: bool,
}

fn kind(s: Option<String>) -> anyhow::Result<ProviderKind> {
    Ok(match s.as_deref() {
        Some("anthropic") => ProviderKind::Anthropic,
        Some("openai") => ProviderKind::OpenAi,
        Some("bedrock") => ProviderKind::Bedrock,
        _ => bail!(USAGE),
    })
}

fn parse_args() -> anyhow::Result<Args> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .with_context(|| format!("falta el valor de {arg}\n{USAGE}"))
        };
        match arg.as_str() {
            "--provider" => a.provider = Some(kind(Some(value()?))?),
            "--model" => a.model = Some(value()?),
            "--base-url" => a.base_url = Some(value()?),
            "--profile" => a.profile = Some(value()?),
            "--region" => a.region = Some(value()?),
            "--context-limit" => a.context_limit = Some(value()?.parse()?),
            "--max-tokens" => a.max_tokens = Some(value()?.parse()?),
            "--language" => a.language = Some(value()?),
            "--instructions" => a.instructions = Some(value()?),
            "--db" => a.db = Some(value()?.into()),
            "--set-key" => a.set_key = Some(kind(Some(value()?))?),
            "--list-profiles" => a.list_profiles = true,
            "--list-models" => a.list_models = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ if a.dir.is_none() && !arg.starts_with("--") => a.dir = Some(arg.into()),
            _ => bail!(USAGE),
        }
    }
    Ok(a)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = parse_args()?;

    if let Some(kind) = args.set_key {
        eprint!("Clave de {}: ", kind.as_str());
        let mut key = String::new();
        std::io::stdin().read_line(&mut key)?;
        if key.trim().is_empty() {
            bail!("clave vacía");
        }
        lira_llm::set_api_key(kind, &key)?;
        eprintln!("guardada en el llavero");
        return Ok(());
    }
    if args.list_profiles {
        for p in aws::profiles()? {
            println!("{p}");
        }
        return Ok(());
    }
    if args.list_models {
        if let Some(p) = &args.profile {
            aws::ensure_session(p).await?;
        }
        for m in aws::list_models(args.profile.as_deref(), args.region.as_deref()).await? {
            println!("{:<20} {}  ({})", m.kind, m.id, m.name.trim());
        }
        return Ok(());
    }

    let (Some(dir), Some(kind)) = (args.dir.clone(), args.provider) else {
        bail!(USAGE)
    };
    let db = match &args.db {
        Some(path) => {
            let id = lira_store::meeting_id_from_dir(&dir)
                .context("con --db, la carpeta debe llamarse como el id (uuid) de la reunión")?;
            let store = lira_store::Store::open(path)?;
            store.ensure_meeting(id, &lira_core::MeetingState::Summarizing)?;
            Some((store, id))
        }
        None => None,
    };
    let mut input = read_input(&dir, &args)?;
    if let Some((store, id)) = &db
        && input.user_notes.is_empty()
    {
        input.user_notes = store.notes(*id)?;
    }
    let cfg = ProviderConfig {
        kind,
        model: args.model.clone().unwrap_or_else(|| match kind {
            ProviderKind::Anthropic => anthropic::DEFAULT_MODEL.into(),
            ProviderKind::Bedrock => bedrock::DEFAULT_MODEL.into(),
            ProviderKind::OpenAi => String::new(),
        }),
        base_url: args.base_url.clone(),
        api_key: None,
        aws_profile: args.profile.clone(),
        aws_region: args.region.clone(),
        // Claude 5.6 tiene 1M; para OpenAI se asume un modelo de 128k salvo que se indique.
        context_limit: args.context_limit.unwrap_or(match kind {
            ProviderKind::OpenAi => 128_000,
            _ => 1_000_000,
        }),
        max_output_tokens: args.max_tokens.unwrap_or(16_000),
    };

    eprintln!(
        "{} segmentos → {} ({})",
        input.transcript.len(),
        kind.as_str(),
        cfg.model
    );
    let summary = match kind {
        ProviderKind::Anthropic => run(&Anthropic::new(&cfg)?, &input).await,
        ProviderKind::OpenAi => run(&OpenAi::new(&cfg)?, &input).await,
        ProviderKind::Bedrock => {
            if let Some(p) = &cfg.aws_profile {
                aws::ensure_session(p).await?;
            }
            run(&Bedrock::new(&cfg).await, &input).await
        }
    }?;

    let file = SummaryFile {
        provider_used: kind.as_str(),
        model_used: &cfg.model,
        summary: &summary,
    };
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&file)?,
    )?;
    std::fs::write(dir.join("summary.md"), to_markdown(&summary))?;
    if let Some((mut store, id)) = db {
        store.save_summary(
            id,
            &serde_json::to_string(&summary)?,
            &summary.title,
            kind.as_str(),
            &cfg.model,
        )?;
        store.set_state(id, &lira_core::MeetingState::Ready)?;
    }
    eprintln!("→ {}", dir.join("summary.md").display());
    Ok(())
}

async fn run<P: LlmProvider>(p: &P, input: &SummaryInput) -> anyhow::Result<MeetingSummary> {
    Ok(summarize_meeting(p, input).await?)
}

fn read_input(dir: &Path, args: &Args) -> anyhow::Result<SummaryInput> {
    let path = dir.join("transcript.json");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("leyendo {}", path.display()))?;
    let Transcript {
        mut segments,
        speakers,
    } = serde_json::from_str(&text)
        .with_context(|| format!("{} no es un transcript válido", path.display()))?;
    // Los hablantes renombrados se envían con su nombre.
    for s in &mut segments {
        if let Some(name) = speakers
            .iter()
            .find(|sp| sp.label == s.speaker)
            .and_then(|sp| sp.display_name.clone())
        {
            s.speaker = name;
        }
    }
    let notes_path = dir.join("notes.json");
    let user_notes: Vec<NoteBlock> = match std::fs::read_to_string(&notes_path) {
        Ok(t) => serde_json::from_str(&t)
            .with_context(|| format!("{} no es válido", notes_path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e).context(notes_path.display().to_string()),
    };
    Ok(SummaryInput {
        transcript: segments,
        user_notes,
        language: args.language.clone(),
        extra_instructions: args.instructions.clone(),
    })
}

fn to_markdown(s: &MeetingSummary) -> String {
    let cites = |c: &[u32]| {
        if c.is_empty() {
            String::new()
        } else {
            let ids: Vec<String> = c.iter().map(|id| format!("S{id}")).collect();
            format!(" [{}]", ids.join(", "))
        }
    };
    let mut out = format!("# {}\n\n{}\n", s.title, s.summary);
    if !s.key_points.is_empty() {
        out.push_str("\n## Puntos clave\n\n");
        for k in &s.key_points {
            let _ = writeln!(out, "- {}{}", k.text, cites(&k.citations));
        }
    }
    if !s.action_items.is_empty() {
        out.push_str("\n## Elementos de acción\n\n");
        for a in &s.action_items {
            let owner = a
                .owner
                .as_deref()
                .map(|o| format!(" — {o}"))
                .unwrap_or_default();
            let _ = writeln!(out, "- [ ] {}{owner}{}", a.text, cites(&a.citations));
        }
    }
    if !s.decisions.is_empty() {
        out.push_str("\n## Decisiones\n\n");
        for d in &s.decisions {
            let _ = writeln!(out, "- {}{}", d.text, cites(&d.citations));
        }
    }
    out
}
