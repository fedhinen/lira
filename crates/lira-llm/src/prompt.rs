//! Prompt del sistema (en inglés, más estable para instrucciones) y mensajes de usuario.
use crate::{MeetingSummary, NoteBlock, SummaryInput};
use lira_core::Segment;
use std::fmt::Write as _;

const SYSTEM: &str = "\
You take notes for a meeting. From the transcript and the user's own notes, produce a structured note: \
a short title, a summary, key points, action items and decisions.

Rules:
- Write every field in {language}.
- Each transcript line starts with a segment id such as [S12]. Support each key point, action item and \
decision with the ids of the segments that back it up, as integers (S12 -> 12). Only cite ids that \
appear in the input.
- Do not invent owners. Set `owner` to null unless the transcript makes clear who is responsible.
- The user's notes show what mattered to them. Give those topics priority in `summary` and `key_points`.
- Leave a list empty when the meeting has nothing for it.";

const MAP_NOTE: &str = "\n- This is one part of a longer meeting. Summarize only this part.";

const REDUCE: &str = "\n- You receive partial notes, each from a consecutive part of one meeting. Merge them \
into one note for the whole meeting: remove duplicates, keep the citations of the items you keep, \
and do not add citations that are not in the partial notes.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Phase {
    Whole,
    Map,
    Reduce,
}

pub(crate) fn system(input: &SummaryInput, phase: Phase) -> String {
    let language = match &input.language {
        Some(l) => l.clone(),
        None => "the dominant language of the transcript".into(),
    };
    let mut s = SYSTEM.replace("{language}", &language);
    match phase {
        Phase::Whole => {}
        Phase::Map => s.push_str(MAP_NOTE),
        Phase::Reduce => s.push_str(REDUCE),
    }
    if let Some(extra) = input
        .extra_instructions
        .as_deref()
        .filter(|e| !e.trim().is_empty())
    {
        let _ = write!(s, "\n\nAdditional instructions from the user:\n{extra}");
    }
    s
}

/// `<transcript>` con una línea por segmento y `<user_notes>`.
pub(crate) fn user_message(segments: &[Segment], notes: &[NoteBlock]) -> String {
    let mut s = String::from("<transcript>\n");
    for seg in segments {
        let _ = writeln!(
            s,
            "[S{} {}–{}] {}: {}",
            seg.id,
            clock(seg.start),
            clock(seg.end),
            seg.speaker,
            seg.text
        );
    }
    s.push_str("</transcript>\n");
    push_notes(&mut s, notes);
    s
}

/// Resúmenes parciales (fase map) y notas del usuario.
pub(crate) fn reduce_message(partials: &[MeetingSummary], notes: &[NoteBlock]) -> String {
    let mut s = String::from("<partial_notes>\n");
    for (i, p) in partials.iter().enumerate() {
        let json = serde_json::to_string(p).expect("MeetingSummary serializa");
        let _ = writeln!(s, "<part index=\"{}\">{json}</part>", i + 1);
    }
    s.push_str("</partial_notes>\n");
    push_notes(&mut s, notes);
    s
}

fn push_notes(s: &mut String, notes: &[NoteBlock]) {
    s.push_str("<user_notes>\n");
    for n in notes {
        let _ = writeln!(s, "[{}] {}", clock(n.at), n.text);
    }
    s.push_str("</user_notes>");
}

/// `mm:ss`, o `h:mm:ss` desde la primera hora.
fn clock(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::Source;

    fn seg(id: u32, start: f64, end: f64, speaker: &str, text: &str) -> Segment {
        Segment {
            id,
            source: Source::System,
            speaker: speaker.into(),
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn mensaje_de_usuario() {
        let segs = [
            seg(12, 221.4, 232.9, "Persona 2", "Lo cerramos el viernes."),
            seg(13, 3725.0, 3730.0, "Yo", "Vale."),
        ];
        let notes = [NoteBlock {
            at: 225.0,
            text: "fecha de cierre".into(),
        }];
        assert_eq!(
            user_message(&segs, &notes),
            "<transcript>\n\
             [S12 03:41–03:52] Persona 2: Lo cerramos el viernes.\n\
             [S13 1:02:05–1:02:10] Yo: Vale.\n\
             </transcript>\n\
             <user_notes>\n\
             [03:45] fecha de cierre\n\
             </user_notes>"
        );
    }

    #[test]
    fn sistema_con_idioma_y_extra() {
        let input = SummaryInput {
            language: Some("Spanish".into()),
            extra_instructions: Some("Sé breve.".into()),
            ..Default::default()
        };
        let s = system(&input, Phase::Map);
        assert!(s.contains("Write every field in Spanish."));
        assert!(s.contains("one part of a longer meeting"));
        assert!(s.ends_with("Additional instructions from the user:\nSé breve."));
        let s = system(&SummaryInput::default(), Phase::Whole);
        assert!(s.contains("in the dominant language of the transcript"));
        assert!(!s.contains("Additional instructions"));
    }

    #[test]
    fn mensaje_reduce() {
        let p = MeetingSummary {
            title: "t".into(),
            summary: "s".into(),
            key_points: vec![],
            action_items: vec![],
            decisions: vec![],
        };
        assert_eq!(
            reduce_message(&[p], &[]),
            "<partial_notes>\n<part index=\"1\">{\"title\":\"t\",\"summary\":\"s\",\"key_points\":[],\"action_items\":[],\"decisions\":[]}</part>\n</partial_notes>\n<user_notes>\n</user_notes>"
        );
    }
}
