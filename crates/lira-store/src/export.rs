//! Exportación de una reunión a Markdown. Las citas `[S12]` pasan a notas al pie `[^S12]`.
use crate::{Result, Store};
use lira_core::MeetingId;
use serde_json::Value;
use std::fmt::Write as _;

/// `mm:ss`, o `h:mm:ss` desde la hora.
pub fn mmss(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

impl Store {
    /// `subtitle` es la línea de fecha y duración, ya formateada por quien llama.
    pub fn export_markdown(&self, id: MeetingId, subtitle: &str) -> Result<String> {
        let m = self.meeting(id)?;
        let speakers = self.speakers(id)?;
        let name = |label: &str| {
            (speakers.iter())
                .find(|s| s.label == label)
                .and_then(|s| s.display_name.clone())
                .unwrap_or_else(|| label.to_string())
        };
        let segments = self.segments(id)?;
        let summary: Option<Value> = self.summary(id)?.map(|j| serde_json::from_str(&j)).transpose()?;
        let mut cited: Vec<u32> = Vec::new();
        // Solo se citan ids que existen; se anotan por orden de aparición.
        let mut cites = |item: &Value| {
            let mut out = String::new();
            for c in item["citations"].as_array().into_iter().flatten() {
                let Some(c) = c.as_u64().map(|c| c as u32) else { continue };
                if segments.iter().any(|s| s.id == c) {
                    if !cited.contains(&c) {
                        cited.push(c);
                    }
                    let _ = write!(out, "[^S{c}]");
                }
            }
            if out.is_empty() { out } else { format!(" {out}") }
        };
        let list = |v: &Value, key: &str| v[key].as_array().cloned().unwrap_or_default();

        let title = m.title.as_deref().unwrap_or("Reunión sin título");
        let mut md = format!("# {title}\n\n{subtitle}\n");
        if let Some(s) = &summary {
            md += "\n## Resumen\n\n";
            md += s["summary"].as_str().unwrap_or_default();
            md += "\n";
            let points = list(s, "key_points");
            if !points.is_empty() {
                md += "\n";
            }
            for p in &points {
                let _ = writeln!(md, "- {}{}", p["text"].as_str().unwrap_or_default(), cites(p));
            }
            let actions = list(s, "action_items");
            if !actions.is_empty() {
                md += "\n## Elementos de acción\n\n";
            }
            for (i, a) in actions.iter().enumerate() {
                let mark = if m.action_items_done.contains(&i) { 'x' } else { ' ' };
                let owner = a["owner"].as_str().map(|o| format!(" — {o}")).unwrap_or_default();
                let text = a["text"].as_str().unwrap_or_default();
                let _ = writeln!(md, "- [{mark}] {text}{owner}{}", cites(a));
            }
            let decisions = list(s, "decisions");
            if !decisions.is_empty() {
                md += "\n## Decisiones\n\n";
            }
            for d in &decisions {
                let _ = writeln!(md, "- {}{}", d["text"].as_str().unwrap_or_default(), cites(d));
            }
        }
        let notes = self.notes(id)?;
        if !notes.is_empty() {
            md += "\n## Notas\n\n";
            md += &notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join("\n\n");
            md += "\n";
        }
        if !segments.is_empty() {
            md += "\n## Transcripción\n\n";
            let lines: Vec<_> = (segments.iter())
                .map(|s| format!("**[{}] {}:** {}", mmss(s.start), name(&s.speaker), s.text))
                .collect();
            md += &lines.join("\n\n");
            md += "\n";
        }
        if !cited.is_empty() {
            md += "\n";
        }
        for c in cited {
            if let Some(s) = segments.iter().find(|s| s.id == c) {
                let _ = writeln!(md, "[^S{c}]: [{}] {}: {}", mmss(s.start), name(&s.speaker), s.text);
            }
        }
        Ok(md)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{MeetingState, NoteBlock, Segment, Source, Speaker};

    #[test]
    fn snapshot() {
        let mut s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        s.create_meeting(id, &MeetingState::Ready).unwrap();
        let seg = |id: u32, speaker: &str, start: f64, text: &str| Segment {
            id,
            source: Source::System,
            speaker: speaker.into(),
            start,
            end: start + 2.0,
            text: text.into(),
        };
        s.save_transcript(
            id,
            &[
                seg(0, "Yo", 0.0, "Empezamos."),
                seg(1, "Persona 1", 65.0, "Lanzamos el lunes."),
                seg(2, "Persona 2", 3725.0, "Yo preparo la demo."),
            ],
            &[
                Speaker { label: "Persona 1".into(), display_name: Some("Ana".into()) },
                Speaker { label: "Persona 2".into(), display_name: None },
            ],
        )
        .unwrap();
        s.replace_notes(id, &[
            NoteBlock { at: 1.0, text: "# Agenda".into() },
            NoteBlock { at: 9.0, text: "- demo".into() },
        ])
        .unwrap();
        let json = r#"{"title":"Lanzamiento","summary":"Se fija la fecha.",
            "key_points":[{"text":"Fecha: lunes","citations":[1,99]}],
            "action_items":[{"text":"Preparar demo","owner":"Persona 2","citations":[2]},
                            {"text":"Avisar","owner":null,"citations":[]}],
            "decisions":[{"text":"Lanzar el lunes","citations":[1]}]}"#;
        s.save_summary(id, json, "Lanzamiento", "anthropic", "m").unwrap();
        s.set_action_items_done(id, &[1]).unwrap();

        let md = s.export_markdown(id, "22/12/2026 · 14:05  ·  1 h 2 min").unwrap();
        assert_eq!(
            md,
            "# Lanzamiento

22/12/2026 · 14:05  ·  1 h 2 min

## Resumen

Se fija la fecha.

- Fecha: lunes [^S1]

## Elementos de acción

- [ ] Preparar demo — Persona 2 [^S2]
- [x] Avisar

## Decisiones

- Lanzar el lunes [^S1]

## Notas

# Agenda

- demo

## Transcripción

**[00:00] Yo:** Empezamos.

**[01:05] Ana:** Lanzamos el lunes.

**[1:02:05] Persona 2:** Yo preparo la demo.

[^S1]: [01:05] Ana: Lanzamos el lunes.
[^S2]: [1:02:05] Persona 2: Yo preparo la demo.
"
        );
        assert_eq!(mmss(65.9), "01:05");
    }
}
