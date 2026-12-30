//! Migraciones con `PRAGMA user_version`: `rusqlite_migration` 2.9 aún pide rusqlite 0.43.
use rusqlite::Connection;

/// Una entrada por versión; nunca se edita una ya publicada, se añade otra.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE meeting (
    id TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    duration_sec REAL NOT NULL DEFAULT 0,
    state TEXT NOT NULL,
    failed_stage TEXT,
    title TEXT,
    language TEXT,
    audio_mic_path TEXT,
    audio_system_path TEXT,
    audio_retained INTEGER NOT NULL DEFAULT 1,
    provider_used TEXT,
    model_used TEXT,
    action_items_done TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE segment (
    meeting_id TEXT NOT NULL REFERENCES meeting(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    start_sec REAL NOT NULL,
    end_sec REAL NOT NULL,
    speaker TEXT NOT NULL,
    text TEXT NOT NULL,
    source TEXT NOT NULL,
    PRIMARY KEY (meeting_id, id)
);
CREATE TABLE speaker (
    meeting_id TEXT NOT NULL REFERENCES meeting(id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    display_name TEXT,
    PRIMARY KEY (meeting_id, label)
);
CREATE TABLE note (
    meeting_id TEXT NOT NULL REFERENCES meeting(id) ON DELETE CASCADE,
    pos INTEGER NOT NULL,
    t_sec REAL NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (meeting_id, pos)
);
CREATE TABLE summary (
    meeting_id TEXT NOT NULL REFERENCES meeting(id) ON DELETE CASCADE,
    json TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX summary_meeting ON summary(meeting_id, created_at);
CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- Una fila por reunión (rowid = rowid de meeting); se usa en el plan 06.
CREATE VIRTUAL TABLE meeting_fts USING fts5(title, notes, transcript, summary);
CREATE TRIGGER meeting_ai AFTER INSERT ON meeting BEGIN
    INSERT INTO meeting_fts(rowid, title, notes, transcript, summary)
    VALUES (new.rowid, coalesce(new.title, ''), '', '', '');
END;
CREATE TRIGGER meeting_au AFTER UPDATE OF title ON meeting BEGIN
    UPDATE meeting_fts SET title = coalesce(new.title, '') WHERE rowid = new.rowid;
END;
CREATE TRIGGER meeting_ad AFTER DELETE ON meeting BEGIN
    DELETE FROM meeting_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER note_ai AFTER INSERT ON note BEGIN
    UPDATE meeting_fts SET notes = (SELECT group_concat(text, char(10)) FROM note WHERE meeting_id = new.meeting_id)
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = new.meeting_id);
END;
CREATE TRIGGER note_ad AFTER DELETE ON note BEGIN
    UPDATE meeting_fts SET notes = coalesce((SELECT group_concat(text, char(10)) FROM note WHERE meeting_id = old.meeting_id), '')
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = old.meeting_id);
END;
CREATE TRIGGER segment_ai AFTER INSERT ON segment BEGIN
    UPDATE meeting_fts SET transcript = (SELECT group_concat(text, char(10)) FROM segment WHERE meeting_id = new.meeting_id)
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = new.meeting_id);
END;
CREATE TRIGGER segment_ad AFTER DELETE ON segment BEGIN
    UPDATE meeting_fts SET transcript = coalesce((SELECT group_concat(text, char(10)) FROM segment WHERE meeting_id = old.meeting_id), '')
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = old.meeting_id);
END;
CREATE TRIGGER summary_ai AFTER INSERT ON summary BEGIN
    UPDATE meeting_fts SET summary = new.json
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = new.meeting_id);
END;
"#, r#"
-- Plan 06: sin `remove_diacritics`, "reunion" no encuentra "reunión". El resumen se
-- indexa por sus textos, no como JSON crudo (las claves coincidirían siempre).
DROP TABLE meeting_fts;
CREATE VIRTUAL TABLE meeting_fts USING fts5(
    title, notes, transcript, summary,
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO meeting_fts(rowid, title, notes, transcript, summary)
SELECT m.rowid, coalesce(m.title, ''),
    coalesce((SELECT group_concat(text, char(10)) FROM note WHERE meeting_id = m.id), ''),
    coalesce((SELECT group_concat(text, char(10)) FROM segment WHERE meeting_id = m.id), ''),
    coalesce((SELECT group_concat(j.value, char(10)) FROM json_tree(
        (SELECT json FROM summary WHERE meeting_id = m.id ORDER BY created_at DESC, rowid DESC LIMIT 1)
    ) AS j WHERE j.type = 'text'), '')
FROM meeting m;
DROP TRIGGER summary_ai;
CREATE TRIGGER summary_ai AFTER INSERT ON summary BEGIN
    UPDATE meeting_fts SET summary = coalesce(
        (SELECT group_concat(value, char(10)) FROM json_tree(new.json) WHERE type = 'text'), '')
    WHERE rowid = (SELECT rowid FROM meeting WHERE id = new.meeting_id);
END;
"#, "
-- Motor propio de la reunión (realtime); nulo = el de Ajustes.
ALTER TABLE meeting ADD COLUMN engine TEXT;
"];

pub fn run(conn: &mut Connection) -> rusqlite::Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una base creada con la migración 1 conserva y reindexa sus datos al actualizarse.
    #[test]
    fn v1_to_v2_reindexes() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute_batch(
            "INSERT INTO meeting(id, created_at, state, title) VALUES ('m', 0, '\"Ready\"', 'Revisión');
             INSERT INTO segment VALUES ('m', 0, 0, 1, 'Yo', 'la reunión', 'mic');
             INSERT INTO summary VALUES ('m', '{\"summary\":\"acordado\"}', 'p', 'x', 0);",
        )
        .unwrap();
        run(&mut conn).unwrap();
        let count = |q: &str| -> i64 {
            conn.query_row("SELECT count(*) FROM meeting_fts WHERE meeting_fts MATCH ?1", [q], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count("reunion"), 1);
        assert_eq!(count("revision"), 1);
        assert_eq!(count("acordado"), 1);
        assert_eq!(count("summary"), 0);
        let engine: Option<String> =
            conn.query_row("SELECT engine FROM meeting", [], |r| r.get(0)).unwrap();
        assert_eq!(engine, None);
    }
}
