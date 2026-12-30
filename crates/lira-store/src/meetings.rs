use crate::{Result, Store, StoreError};
use lira_core::{MeetingId, MeetingState, Segment, Source, Speaker, paths};
use rusqlite::{OptionalExtension, Row, params};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq)]
pub struct Meeting {
    pub id: MeetingId,
    /// Segundos Unix.
    pub created_at: i64,
    pub duration_sec: f64,
    pub state: MeetingState,
    pub title: Option<String>,
    pub language: Option<String>,
    pub audio_retained: bool,
    pub provider_used: Option<String>,
    pub model_used: Option<String>,
    /// Índices de los elementos de acción marcados como hechos.
    pub action_items_done: Vec<usize>,
    /// Motor de transcripción propio de la reunión; `None` = el de Ajustes.
    pub engine: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SummaryVersion {
    pub rowid: i64,
    pub provider: String,
    pub model: String,
    pub created_at: i64,
}

const COLS: &str = "id, created_at, duration_sec, state, title, language, audio_retained, \
                    provider_used, model_used, action_items_done, engine";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn json_err(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
}

fn meeting(r: &Row) -> rusqlite::Result<Meeting> {
    let id: String = r.get(0)?;
    let state: String = r.get(3)?;
    let done: String = r.get(9)?;
    Ok(Meeting {
        id: MeetingId(id.parse().map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })?),
        created_at: r.get(1)?,
        duration_sec: r.get(2)?,
        state: serde_json::from_str(&state).map_err(json_err)?,
        title: r.get(4)?,
        language: r.get(5)?,
        audio_retained: r.get(6)?,
        provider_used: r.get(7)?,
        model_used: r.get(8)?,
        action_items_done: serde_json::from_str(&done).map_err(json_err)?,
        engine: r.get(10)?,
    })
}

fn remap_citations(json: &str, old: &HashMap<u64, f64>, new: &[Segment]) -> Result<String> {
    let mut v: serde_json::Value = serde_json::from_str(json)?;
    for list in ["key_points", "action_items", "decisions"] {
        for item in v.get_mut(list).and_then(|l| l.as_array_mut()).into_iter().flatten() {
            let Some(cites) = item.get_mut("citations").and_then(|c| c.as_array_mut()) else {
                continue;
            };
            let mut ids: Vec<u32> = (cites.iter())
                .filter_map(|c| old.get(&c.as_u64()?))
                .filter_map(|t| {
                    new.iter()
                        .min_by(|a, b| (a.start - t).abs().total_cmp(&(b.start - t).abs()))
                })
                .map(|s| s.id)
                .collect();
            ids.dedup();
            *cites = ids.into_iter().map(Into::into).collect();
        }
    }
    Ok(v.to_string())
}

impl Store {
    /// Crea la reunión en `Recording` con las rutas de audio de `paths::meeting_dir`.
    pub fn create_meeting(&self, id: MeetingId, state: &MeetingState) -> Result<Meeting> {
        let dir = paths::meeting_dir(id);
        self.conn.execute(
            "INSERT INTO meeting(id, created_at, state, audio_mic_path, audio_system_path)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.to_string(),
                now(),
                serde_json::to_string(state)?,
                dir.join(paths::MIC_WAV).to_string_lossy(),
                dir.join(paths::SYSTEM_WAV).to_string_lossy(),
            ],
        )?;
        self.meeting(id)
    }

    /// Para los CLIs: la reunión ya existe o se crea con `state`.
    pub fn ensure_meeting(&self, id: MeetingId, state: &MeetingState) -> Result<Meeting> {
        match self.meeting(id) {
            Err(StoreError::NotFound(_)) => self.create_meeting(id, state),
            r => r,
        }
    }

    pub fn meeting(&self, id: MeetingId) -> Result<Meeting> {
        self.conn
            .query_row(
                &format!("SELECT {COLS} FROM meeting WHERE id = ?1"),
                [id.to_string()],
                meeting,
            )
            .optional()?
            .ok_or(StoreError::NotFound(id))
    }

    /// Más recientes primero. `filter` busca en el título (sin distinguir mayúsculas).
    pub fn meetings(&self, filter: &str) -> Result<Vec<Meeting>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {COLS} FROM meeting
             WHERE ?1 = '' OR coalesce(title, '') LIKE '%' || ?1 || '%'
             ORDER BY created_at DESC, id DESC"
        ))?;
        let rows = q.query_map([filter], meeting)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Reuniones que quedaron a medias (cierre forzado): Recording, Paused, Processing, Summarizing o Retranscribing.
    pub fn unfinished_meetings(&self) -> Result<Vec<Meeting>> {
        Ok(self
            .meetings("")?
            .into_iter()
            .filter(|m| {
                matches!(
                    m.state,
                    MeetingState::Recording
                        | MeetingState::Paused
                        | MeetingState::Processing
                        | MeetingState::Summarizing
                        | MeetingState::Retranscribing
                )
            })
            .collect())
    }

    pub fn set_state(&self, id: MeetingId, state: &MeetingState) -> Result<()> {
        let failed = match state {
            MeetingState::Error { stage, .. } => Some(format!("{stage:?}")),
            _ => None,
        };
        self.update(
            id,
            "UPDATE meeting SET state = ?2, failed_stage = ?3 WHERE id = ?1",
            params![id.to_string(), serde_json::to_string(state)?, failed],
        )
    }

    pub fn set_duration(&self, id: MeetingId, secs: f64) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET duration_sec = ?2 WHERE id = ?1",
            params![id.to_string(), secs],
        )
    }

    pub fn set_title(&self, id: MeetingId, title: &str) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET title = ?2 WHERE id = ?1",
            params![id.to_string(), title],
        )
    }

    pub fn set_language(&self, id: MeetingId, language: Option<&str>) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET language = ?2 WHERE id = ?1",
            params![id.to_string(), language],
        )
    }

    pub fn set_engine(&self, id: MeetingId, engine: &str) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET engine = ?2 WHERE id = ?1",
            params![id.to_string(), engine],
        )
    }

    pub fn set_audio_retained(&self, id: MeetingId, retained: bool) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET audio_retained = ?2 WHERE id = ?1",
            params![id.to_string(), retained],
        )
    }

    pub fn set_action_items_done(&self, id: MeetingId, done: &[usize]) -> Result<()> {
        self.update(
            id,
            "UPDATE meeting SET action_items_done = ?2 WHERE id = ?1",
            params![id.to_string(), serde_json::to_string(done)?],
        )
    }

    fn update(&self, id: MeetingId, sql: &str, p: impl rusqlite::Params) -> Result<()> {
        match self.conn.execute(sql, p)? {
            0 => Err(StoreError::NotFound(id)),
            _ => Ok(()),
        }
    }

    /// Sustituye la transcripción y los hablantes de la reunión. Las citas de los resúmenes
    /// guardados pasan al segmento nuevo más cercano en el tiempo.
    pub fn save_transcript(
        &mut self,
        id: MeetingId,
        segments: &[Segment],
        speakers: &[Speaker],
    ) -> Result<()> {
        let key = id.to_string();
        let old: HashMap<u64, f64> =
            self.segments(id)?.into_iter().map(|s| (s.id.into(), s.start)).collect();
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM segment WHERE meeting_id = ?1", [&key])?;
        tx.execute("DELETE FROM speaker WHERE meeting_id = ?1", [&key])?;
        {
            let mut ins = tx.prepare(
                "INSERT INTO segment(meeting_id, id, start_sec, end_sec, speaker, text, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for s in segments {
                let src = match s.source {
                    Source::Mic => "mic",
                    Source::System => "system",
                };
                ins.execute(params![key, s.id, s.start, s.end, s.speaker, s.text, src])?;
            }
            let mut ins = tx.prepare(
                "INSERT INTO speaker(meeting_id, label, display_name) VALUES (?1, ?2, ?3)",
            )?;
            for sp in speakers {
                ins.execute(params![key, sp.label, sp.display_name])?;
            }
            let mut q = tx.prepare("SELECT rowid, json FROM summary WHERE meeting_id = ?1")?;
            let summaries = q
                .query_map([&key], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<(i64, String)>, _>>()?;
            for (rowid, json) in summaries {
                let json = remap_citations(&json, &old, segments)?;
                tx.execute("UPDATE summary SET json = ?2 WHERE rowid = ?1", params![rowid, json])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn segments(&self, id: MeetingId) -> Result<Vec<Segment>> {
        let mut q = self.conn.prepare(
            "SELECT id, source, speaker, start_sec, end_sec, text FROM segment
             WHERE meeting_id = ?1 ORDER BY start_sec, id",
        )?;
        let rows = q.query_map([id.to_string()], |r| {
            let src: String = r.get(1)?;
            Ok(Segment {
                id: r.get(0)?,
                source: if src == "mic" {
                    Source::Mic
                } else {
                    Source::System
                },
                speaker: r.get(2)?,
                start: r.get(3)?,
                end: r.get(4)?,
                text: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn speakers(&self, id: MeetingId) -> Result<Vec<Speaker>> {
        let mut q = self.conn.prepare(
            "SELECT label, display_name FROM speaker WHERE meeting_id = ?1 ORDER BY rowid",
        )?;
        let rows = q.query_map([id.to_string()], |r| {
            Ok(Speaker {
                label: r.get(0)?,
                display_name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Guarda un resumen (JSON de `MeetingSummary`), su título y el proveedor usado.
    pub fn save_summary(
        &mut self,
        id: MeetingId,
        json: &str,
        title: &str,
        provider: &str,
        model: &str,
    ) -> Result<()> {
        let key = id.to_string();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO summary(meeting_id, json, provider, model, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![key, json, provider, model, now()],
        )?;
        tx.execute(
            "UPDATE meeting SET title = ?2, provider_used = ?3, model_used = ?4,
                                action_items_done = '[]' WHERE id = ?1",
            params![key, title, provider, model],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Historial de resúmenes, el más reciente primero.
    pub fn summaries(&self, id: MeetingId) -> Result<Vec<SummaryVersion>> {
        let mut q = self.conn.prepare(
            "SELECT rowid, provider, model, created_at FROM summary WHERE meeting_id = ?1
             ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = q.query_map([id.to_string()], |r| {
            Ok(SummaryVersion {
                rowid: r.get(0)?,
                provider: r.get(1)?,
                model: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Vuelve a una versión anterior copiándola como la más reciente (el historial no se pierde).
    pub fn restore_summary(&mut self, id: MeetingId, rowid: i64) -> Result<()> {
        let key = id.to_string();
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "INSERT INTO summary(meeting_id, json, provider, model, created_at)
             SELECT meeting_id, json, provider, model, ?3 FROM summary
             WHERE meeting_id = ?1 AND rowid = ?2",
            params![key, rowid, now()],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        tx.execute(
            "UPDATE meeting SET title = coalesce(json_extract(s.json, '$.title'), meeting.title),
                    provider_used = s.provider, model_used = s.model, action_items_done = '[]'
             FROM (SELECT json, provider, model FROM summary WHERE rowid = ?2) AS s
             WHERE id = ?1",
            params![key, rowid],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Nombre visible de un hablante; `None` vuelve a la etiqueta. No toca los segmentos.
    pub fn rename_speaker(&self, id: MeetingId, label: &str, name: Option<&str>) -> Result<()> {
        self.update(
            id,
            "UPDATE speaker SET display_name = ?3 WHERE meeting_id = ?1 AND label = ?2",
            params![id.to_string(), label, name],
        )
    }

    /// Borra la reunión con todas sus filas (CASCADE) y su entrada de FTS (trigger).
    pub fn delete_meeting(&self, id: MeetingId) -> Result<()> {
        self.update(id, "DELETE FROM meeting WHERE id = ?1", [id.to_string()])
    }

    /// JSON del resumen más reciente.
    pub fn summary(&self, id: MeetingId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT json FROM summary WHERE meeting_id = ?1
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lira_core::{NoteBlock, Stage};

    fn seg(id: u32, text: &str) -> Segment {
        Segment {
            id,
            source: if id.is_multiple_of(2) { Source::Mic } else { Source::System },
            speaker: "Yo".into(),
            start: f64::from(id),
            end: f64::from(id) + 0.5,
            text: text.into(),
        }
    }

    fn fts(s: &Store, q: &str) -> i64 {
        s.conn
            .query_row(
                "SELECT count(*) FROM meeting_fts WHERE meeting_fts MATCH ?1",
                [q],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn meeting_roundtrip_and_states() {
        let s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        let m = s.create_meeting(id, &MeetingState::Recording).unwrap();
        assert_eq!(m.state, MeetingState::Recording);
        assert!(m.audio_retained);
        let err = MeetingState::Error {
            stage: Stage::Summarizing,
            message: "x".into(),
        };
        s.set_state(id, &err).unwrap();
        s.set_duration(id, 61.5).unwrap();
        s.set_action_items_done(id, &[0, 2]).unwrap();
        let m = s.meeting(id).unwrap();
        assert_eq!((m.state, m.duration_sec), (err, 61.5));
        assert_eq!(m.action_items_done, [0, 2]);
        assert!(matches!(
            s.set_title(MeetingId::new(), "x"),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn list_filter_and_unfinished() {
        let s = Store::open_in_memory().unwrap();
        let ids: Vec<_> = (0..3).map(|_| MeetingId::new()).collect();
        for id in &ids {
            s.create_meeting(*id, &MeetingState::Ready).unwrap();
        }
        s.set_title(ids[0], "Revisión de Presupuesto").unwrap();
        s.set_title(ids[1], "Diseño").unwrap();
        s.set_state(ids[2], &MeetingState::Processing).unwrap();
        assert_eq!(s.meetings("").unwrap().len(), 3);
        // Mismo segundo: el desempate por id (v7) deja la más nueva primero.
        assert_eq!(s.meetings("").unwrap()[0].id, ids[2]);
        let f = s.meetings("presupuesto").unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].id, ids[0]);
        let u = s.unfinished_meetings().unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].id, ids[2]);
    }

    #[test]
    fn transcript_notes_summary_settings_and_fts() {
        let mut s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        s.create_meeting(id, &MeetingState::Recording).unwrap();

        let segs = vec![seg(0, "hola equipo"), seg(1, "el presupuesto sube")];
        let sp = vec![Speaker {
            label: "Persona 1".into(),
            display_name: None,
        }];
        s.save_transcript(id, &segs, &sp).unwrap();
        s.save_transcript(id, &segs, &sp).unwrap(); // idempotente
        assert_eq!(s.segments(id).unwrap(), segs);
        assert_eq!(s.speakers(id).unwrap(), sp);

        let notes = vec![
            NoteBlock {
                at: 3.0,
                text: "# Agenda".into(),
            },
            NoteBlock {
                at: 9.5,
                text: "- [ ] enviar acta".into(),
            },
        ];
        s.replace_notes(id, &notes).unwrap();
        assert_eq!(s.notes(id).unwrap(), notes);
        s.replace_notes(id, &notes[..1]).unwrap();
        assert_eq!(s.notes(id).unwrap().len(), 1);

        assert_eq!(s.summary(id).unwrap(), None);
        s.save_summary(id, r#"{"title":"Plan trimestral"}"#, "Plan trimestral", "anthropic", "m")
            .unwrap();
        s.save_summary(id, r#"{"title":"v2"}"#, "v2", "openai", "m2").unwrap();
        assert_eq!(s.summary(id).unwrap().as_deref(), Some(r#"{"title":"v2"}"#));
        let m = s.meeting(id).unwrap();
        assert_eq!(m.title.as_deref(), Some("v2"));
        assert_eq!(m.provider_used.as_deref(), Some("openai"));

        assert_eq!(fts(&s, "presupuesto"), 1);
        assert_eq!(fts(&s, "agenda"), 1);
        assert_eq!(fts(&s, "acta"), 0); // nota borrada
        assert_eq!(fts(&s, "title:v2"), 1);

        assert_eq!(s.setting("k").unwrap(), None);
        s.set_setting("k", "1").unwrap();
        s.set_setting("k", "2").unwrap();
        assert_eq!(s.setting("k").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn summary_versions_restore_and_speaker_names() {
        let mut s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        s.create_meeting(id, &MeetingState::Ready).unwrap();
        s.save_summary(id, r#"{"title":"v1"}"#, "v1", "anthropic", "a").unwrap();
        s.save_summary(id, r#"{"title":"v2"}"#, "v2", "openai", "b").unwrap();
        s.set_action_items_done(id, &[0]).unwrap();
        let v = s.summaries(id).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].provider, "openai");
        s.restore_summary(id, v[1].rowid).unwrap();
        assert_eq!(s.summary(id).unwrap().as_deref(), Some(r#"{"title":"v1"}"#));
        assert_eq!(s.summaries(id).unwrap().len(), 3);
        let m = s.meeting(id).unwrap();
        assert_eq!(m.title.as_deref(), Some("v1"));
        assert_eq!(m.provider_used.as_deref(), Some("anthropic"));
        assert!(m.action_items_done.is_empty());
        assert!(s.restore_summary(id, 9999).is_err());

        let sp = |l: &str| Speaker {
            label: l.into(),
            display_name: None,
        };
        let segs = vec![seg(1, "hola")];
        s.save_transcript(id, &segs, &[sp("Persona 1"), sp("Persona 2")]).unwrap();
        s.rename_speaker(id, "Persona 2", Some("Ana")).unwrap();
        let names = s.speakers(id).unwrap();
        assert_eq!(names[1].display_name.as_deref(), Some("Ana"));
        assert_eq!(names[0].display_name, None);
        assert_eq!(s.segments(id).unwrap(), segs, "los segmentos no cambian");
        assert!(s.rename_speaker(id, "Persona 9", Some("x")).is_err());

        s.delete_meeting(id).unwrap();
        assert!(matches!(s.meeting(id), Err(StoreError::NotFound(_))));
        assert!(s.segments(id).unwrap().is_empty());
        assert!(s.summaries(id).unwrap().is_empty());
    }

    #[test]
    fn new_transcript_remaps_citations_of_every_version() {
        let mut s = Store::open_in_memory().unwrap();
        let id = MeetingId::new();
        s.create_meeting(id, &MeetingState::Ready).unwrap();
        let at = |id, start| Segment { start, end: start + 1.0, ..seg(id, "x") };
        s.save_transcript(id, &[at(1, 0.0), at(2, 10.0), at(3, 11.0), at(4, 50.0)], &[]).unwrap();
        let json = r#"{"title":"v","key_points":[{"text":"a","citations":[2,3]}],
                       "decisions":[{"text":"b","citations":[4,99]}],"action_items":[]}"#;
        s.save_summary(id, json, "v", "p", "m").unwrap();
        s.save_summary(id, json, "v", "p", "m").unwrap();
        s.save_transcript(id, &[at(1, 0.2), at(2, 5.0), at(3, 10.4), at(4, 30.0), at(5, 49.0)], &[])
            .unwrap();
        let mut q = s.conn.prepare("SELECT json FROM summary").unwrap();
        let all: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(all.len(), 2);
        for j in all {
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            assert_eq!(v["key_points"][0]["citations"], serde_json::json!([3]));
            assert_eq!(v["decisions"][0]["citations"], serde_json::json!([5]));
        }
    }

    #[test]
    fn reopen_keeps_data() {
        let dir = std::env::temp_dir().join(format!("lira-store-{}", std::process::id()));
        let path = dir.join("t.db");
        let id = MeetingId::new();
        Store::open(&path)
            .unwrap()
            .create_meeting(id, &MeetingState::Ready)
            .unwrap();
        assert_eq!(Store::open(&path).unwrap().meeting(id).unwrap().id, id);
        std::fs::remove_dir_all(&dir).ok();
    }
}
