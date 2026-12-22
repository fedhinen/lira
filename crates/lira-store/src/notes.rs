use crate::{Result, Store};
use lira_core::{MeetingId, NoteBlock};
use rusqlite::params;

impl Store {
    /// Sustituye todos los bloques de notas de la reunión (el editor guarda el conjunto).
    pub fn replace_notes(&mut self, id: MeetingId, notes: &[NoteBlock]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let key = id.to_string();
        tx.execute("DELETE FROM note WHERE meeting_id = ?1", [&key])?;
        {
            let mut ins =
                tx.prepare("INSERT INTO note(meeting_id, pos, t_sec, text) VALUES (?1, ?2, ?3, ?4)")?;
            for (i, n) in notes.iter().enumerate() {
                ins.execute(params![key, i as i64, n.at, n.text])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn notes(&self, id: MeetingId) -> Result<Vec<NoteBlock>> {
        let mut q = self
            .conn
            .prepare("SELECT t_sec, text FROM note WHERE meeting_id = ?1 ORDER BY pos")?;
        let rows = q.query_map([id.to_string()], |r| {
            Ok(NoteBlock {
                at: r.get(0)?,
                text: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
