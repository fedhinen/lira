//! Búsqueda de texto completo sobre `meeting_fts` (título, notas, transcripción y resumen).
use crate::{Result, Store};
use lira_core::MeetingId;

/// Marcadores de la coincidencia dentro de `SearchHit::snippet`.
pub const MARK_START: char = '\u{2}';
pub const MARK_END: char = '\u{3}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Notes,
    Transcript,
    Summary,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub meeting_id: MeetingId,
    pub field: Field,
    /// Fragmento con la coincidencia entre `MARK_START` y `MARK_END`.
    pub snippet: String,
    /// Si coincide en la transcripción: el primer segmento que contiene el término.
    pub segment_id: Option<u32>,
}

/// Cada palabra entre comillas (sin operadores de FTS5) y como prefijo; todas deben estar.
fn fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

const FIELDS: [Field; 4] = [Field::Title, Field::Notes, Field::Transcript, Field::Summary];

impl Store {
    /// Mejores coincidencias primero (el título pesa más que el resto).
    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>> {
        let q = fts_query(query);
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let snip = |i: usize| format!("snippet(meeting_fts, {i}, char(2), char(3), '…', 12)");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT m.id, {}, {}, {}, {} FROM meeting_fts JOIN meeting m ON m.rowid = meeting_fts.rowid
             WHERE meeting_fts MATCH ?1
             ORDER BY bm25(meeting_fts, 10.0, 5.0, 1.0, 2.0) LIMIT 50",
            snip(0),
            snip(1),
            snip(2),
            snip(3)
        ))?;
        let rows = stmt.query_map([q], |r| {
            let id: String = r.get(0)?;
            let snippets: Vec<String> = (1..=4).map(|i| r.get(i)).collect::<Result<_, _>>()?;
            Ok((id, snippets))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (id, snippets) = row?;
            let Ok(uuid) = id.parse() else { continue };
            let meeting_id = MeetingId(uuid);
            let Some(i) = snippets.iter().position(|s| s.contains(MARK_START)) else {
                continue;
            };
            let snippet = snippets[i].clone();
            let field = FIELDS[i];
            let segment_id = if field == Field::Transcript {
                self.segment_with(meeting_id, &snippet)?
            } else {
                None
            };
            hits.push(SearchHit {
                meeting_id,
                field,
                snippet,
                segment_id,
            });
        }
        Ok(hits)
    }

    /// El término marcado conserva sus tildes reales: basta un `contains` sin mayúsculas.
    fn segment_with(&self, id: MeetingId, snippet: &str) -> Result<Option<u32>> {
        let Some(term) = snippet
            .split(MARK_START)
            .nth(1)
            .and_then(|s| s.split(MARK_END).next())
            .map(str::to_lowercase)
        else {
            return Ok(None);
        };
        Ok(self
            .segments(id)?
            .into_iter()
            .find(|s| s.text.to_lowercase().contains(&term))
            .map(|s| s.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{MeetingState, NoteBlock, Segment, Source};

    fn seg(id: u32, text: &str) -> Segment {
        Segment {
            id,
            source: Source::Mic,
            speaker: "Yo".into(),
            start: f64::from(id),
            end: f64::from(id) + 0.5,
            text: text.into(),
        }
    }

    fn ids(s: &Store, q: &str) -> Vec<MeetingId> {
        s.search(q).unwrap().into_iter().map(|h| h.meeting_id).collect()
    }

    #[test]
    fn accents_both_ways() {
        let mut s = Store::open_in_memory().unwrap();
        let a = MeetingId::new();
        s.create_meeting(a, &MeetingState::Ready).unwrap();
        s.save_transcript(a, &[seg(0, "hola"), seg(7, "La reunión de mañana")], &[])
            .unwrap();
        let h = s.search("reunion").unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].field, Field::Transcript);
        assert_eq!(h[0].segment_id, Some(7));
        assert!(h[0].snippet.contains("\u{2}reunión\u{3}"), "{}", h[0].snippet);
        assert_eq!(ids(&s, "MANANA"), vec![a]);

        let b = MeetingId::new();
        s.create_meeting(b, &MeetingState::Ready).unwrap();
        s.set_title(b, "Reunion semanal").unwrap();
        s.replace_notes(b, &[NoteBlock { at: 0.0, text: "revisión".into() }]).unwrap();
        assert_eq!(ids(&s, "reunión").len(), 2);
        assert_eq!(ids(&s, "revision"), vec![b]);
        assert_eq!(s.search("revision").unwrap()[0].field, Field::Notes);
    }

    #[test]
    fn ranking_prefix_and_syntax() {
        let mut s = Store::open_in_memory().unwrap();
        let (t, tr) = (MeetingId::new(), MeetingId::new());
        for id in [t, tr] {
            s.create_meeting(id, &MeetingState::Ready).unwrap();
        }
        s.save_transcript(tr, &[seg(0, "hablamos del presupuesto")], &[]).unwrap();
        s.set_title(t, "Presupuesto 2027").unwrap();
        assert_eq!(ids(&s, "presupuesto"), vec![t, tr]);
        assert_eq!(s.search("presupuesto").unwrap()[0].field, Field::Title);
        assert_eq!(ids(&s, "presu"), vec![t, tr]); // prefijo
        assert_eq!(ids(&s, "presupuesto 2027"), vec![t]); // todas las palabras
        // Operadores y comillas del usuario no rompen la consulta.
        assert!(s.search("\"AND OR (").unwrap().is_empty());
        assert!(s.search("   ").unwrap().is_empty());
    }

    #[test]
    fn triggers_insert_edit_delete_and_summary_text() {
        let mut s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        s.create_meeting(id, &MeetingState::Ready).unwrap();
        s.set_title(id, "Alfa").unwrap();
        assert_eq!(ids(&s, "alfa"), vec![id]);
        s.set_title(id, "Beta").unwrap();
        assert!(ids(&s, "alfa").is_empty());
        assert_eq!(ids(&s, "beta"), vec![id]);

        let json = r#"{"title":"Beta","summary":"Acordamos el lanzamiento","key_points":[],"action_items":[],"decisions":[{"text":"Contratar","citations":[1]}]}"#;
        s.save_summary(id, json, "Beta", "anthropic", "m").unwrap();
        assert_eq!(ids(&s, "lanzamiento"), vec![id]);
        assert_eq!(ids(&s, "contratar"), vec![id]);
        assert!(ids(&s, "citations").is_empty(), "no indexa claves del JSON");

        s.delete_meeting(id).unwrap();
        assert!(ids(&s, "beta").is_empty());
        let n: i64 = s
            .conn
            .query_row("SELECT count(*) FROM meeting_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
