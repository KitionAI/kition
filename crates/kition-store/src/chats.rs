//! What a person does to a chat besides talking in it: the title they give it, the pin, and its
//! deletion.
//!
//! A deleted chat's row stays, empty, as the mark that keeps the chat from coming back
//! (`kition-workspacestorage` writes it into the workspace too). Two triggers ([`TRIGGERS`]) keep
//! it empty: what a running turn still writes is refused here, whoever writes it.

use std::collections::HashMap;

use kition_core::{AppResult, Millis};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

/// The key of a chat's events in `agent_session_events`.
pub fn log_key(session_id: i64) -> String {
    format!("agent:{session_id}")
}

/// A deleted chat's row holds nothing, and its log takes no event.
pub(crate) const TRIGGERS: &str = "\
CREATE TRIGGER IF NOT EXISTS `agent_sessions_deleted` BEFORE UPDATE ON `agent_sessions` \
WHEN OLD.deleted_at IS NOT NULL AND (NEW.deleted_at IS NULL OR COALESCE(NEW.title, '') <> '' \
  OR COALESCE(NEW.own_title, '') <> '' OR COALESCE(NEW.active_document_path, '') <> '' \
  OR COALESCE(NEW.model_id, '') <> '' OR COALESCE(NEW.agent_session_id, '') <> '' \
  OR NEW.extra_data IS NOT NULL) \
BEGIN SELECT RAISE(ABORT, 'the chat was deleted'); END;
CREATE TRIGGER IF NOT EXISTS `agent_session_events_deleted` BEFORE INSERT ON `agent_session_events` \
WHEN NEW.session_key LIKE 'agent:%' AND EXISTS (SELECT 1 FROM `agent_sessions` \
  WHERE id = CAST(substr(NEW.session_key, 7) AS INTEGER) AND deleted_at IS NOT NULL) \
BEGIN SELECT RAISE(ABORT, 'the chat was deleted'); END;";

/// Empties what an earlier version kept of the chats deleted with it.
pub(crate) const EMPTY_DELETED: &str = "\
UPDATE `agent_sessions` SET title = '', own_title = NULL, active_document_path = NULL, model_id = NULL, \
  agent_session_id = NULL, extra_data = NULL \
WHERE deleted_at IS NOT NULL AND (title <> '' OR COALESCE(own_title, '') <> '' \
  OR COALESCE(active_document_path, '') <> '' OR COALESCE(model_id, '') <> '' \
  OR COALESCE(agent_session_id, '') <> '' OR extra_data IS NOT NULL);
DELETE FROM `agent_session_events` WHERE session_key IN \
  (SELECT 'agent:' || id FROM `agent_sessions` WHERE deleted_at IS NOT NULL);";

/// The chat a row's chat began as: itself, unless it parted from another. The index of a
/// workspace's chats is made of the same words (`schema/main.sql`).
pub const ORIGIN: &str = "COALESCE(NULLIF(origin_id, ''), chat_id)";

/// The index has each number at most once per log. With no holes the logs need exactly
/// as many events as there are. COUNT(*) counts by page, and each lookup skips to the
/// next key or one end of its log, even for a log with no session row.
fn has_gaps(conn: &Connection) -> AppResult<bool> {
    let mut left: i64 = conn.query_row("SELECT COUNT(*) FROM agent_session_events", [], |row| {
        row.get(0)
    })?;
    let mut bounds = conn.prepare(
        "WITH RECURSIVE logs(key) AS (\
           SELECT MIN(session_key) FROM agent_session_events UNION ALL \
           SELECT (SELECT MIN(session_key) FROM agent_session_events WHERE session_key > logs.key) \
           FROM logs WHERE key IS NOT NULL) \
         SELECT (SELECT MIN(seq) FROM agent_session_events WHERE session_key = logs.key), \
                (SELECT MAX(seq) FROM agent_session_events WHERE session_key = logs.key) \
         FROM logs WHERE key IS NOT NULL",
    )?;
    let mut logs = bounds.query([])?;
    while let Some(log) = logs.next()? {
        let last: i64 = log.get(1)?;
        if log.get::<_, i64>(0)? != 0 || last >= left {
            return Ok(true);
        }
        left -= last + 1;
    }
    Ok(left != 0)
}

/// Numbers every log from 0 without holes. An earlier version gave a chat that came from the
/// workspace the numbers its events had on the computer it came from, where some are not brought
/// along, and who reads a log waits for the number that is missing. No turn runs yet.
pub(crate) fn close_gaps(conn: &Connection) -> AppResult<()> {
    if !has_gaps(conn)? {
        return Ok(());
    }
    let mut statement = conn.prepare(
        "SELECT id, place FROM (SELECT id, session_key, seq, \
           ROW_NUMBER() OVER (PARTITION BY session_key ORDER BY seq) - 1 AS place FROM agent_session_events) \
         WHERE seq <> place ORDER BY session_key, seq",
    )?;
    let moved = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(i64, i64)>, _>>()?;
    for (id, place) in moved {
        conn.execute(
            "UPDATE agent_session_events SET seq = ?2 WHERE id = ?1",
            [id, place],
        )?;
    }
    Ok(())
}

/// The number of the last event of a chat; none while nothing was said in it.
pub fn last_event(conn: &Connection, id: i64) -> AppResult<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MAX(seq) FROM agent_session_events WHERE session_key = ?1",
        [log_key(id)],
        |row| row.get(0),
    )?)
}

/// The number of the last event of each chat of a workspace that has any, by the chat's row. It looks
/// each one up at the end of its log: half a million events are not read for it.
pub fn last_events(conn: &Connection, workspace_id: &str) -> AppResult<HashMap<i64, i64>> {
    let mut statement = conn.prepare(
        "SELECT id, last FROM (SELECT id, (SELECT MAX(seq) FROM agent_session_events \
           WHERE session_key = 'agent:' || agent_sessions.id) AS last \
         FROM agent_sessions WHERE workspace_id = ?1) WHERE last IS NOT NULL",
    )?;
    let last = statement
        .query_map([workspace_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(last)
}

/// Notes the last row that an earlier version numbered, when the database of that version gets the
/// chats' ids. Its page kept a chat's name, pin and draft by that number. A row made since may have
/// the number that another chat had in another database: on another computer, or in the one before.
pub fn note_earlier(conn: &Connection) -> AppResult<()> {
    let last: i64 = conn.query_row(
        "SELECT COALESCE(MAX(id), 0) FROM agent_sessions",
        [],
        |row| row.get(0),
    )?;
    conn.pragma_update(None, "user_version", last)?;
    Ok(())
}

/// The last row that an earlier version numbered; 0 in a database that this one made.
pub fn last_earlier(conn: &Connection) -> AppResult<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Names a chat, in place of what its messages would call it. A title is always later than the
/// one the person saw before it, also on a computer whose clock is behind.
pub fn set_own_title(conn: &Connection, id: i64, title: &str, at: Millis) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET own_title = ?2, own_title_at = MAX(?3, COALESCE(own_title_at, 0) + 1) \
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, title, at],
    )?;
    Ok(())
}

/// Pins a chat in the history, or takes the pin away; timed as a title is.
pub fn set_pinned(conn: &Connection, id: i64, pinned: bool, at: Millis) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET pinned = ?2, pinned_at = MAX(?3, COALESCE(pinned_at, 0) + 1) \
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, pinned, at],
    )?;
    Ok(())
}

/// Gives a chat the title and the pin that an earlier version kept outside the database, without a
/// time: any that the person gave it since counts, here and on every other computer. A title that
/// says what the chat is called anyway is none of the person's. Only a row which that version
/// numbered in this database ([`note_earlier`]) takes them: any other is another chat's.
pub fn set_earlier(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    pinned: Option<bool>,
) -> AppResult<()> {
    if id > last_earlier(conn)? {
        return Ok(());
    }
    conn.execute(
        "UPDATE agent_sessions SET own_title = ?2, own_title_at = 1 \
         WHERE id = ?1 AND deleted_at IS NULL AND COALESCE(own_title_at, 0) = 0 AND title <> ?2",
        params![id, title],
    )?;
    conn.execute(
        "UPDATE agent_sessions SET pinned = ?2, pinned_at = 1 \
         WHERE id = ?1 AND deleted_at IS NULL AND COALESCE(pinned_at, 0) = 0 AND ?2 IS NOT NULL",
        params![id, pinned],
    )?;
    Ok(())
}

/// Deletes a chat for good, as the person wants it: its log, and what its row says of it. The row
/// keeps the chats that parted from the same one and that the person still has (`kept_chats`), so
/// that the mark in the workspace covers this chat and not them. They are `null` for a chat this
/// computer has nothing of: it needs a mark only when another one has it.
pub fn delete(conn: &Connection, id: i64, at: Millis) -> AppResult<()> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(bool, String)> = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM agent_session_events WHERE session_key = ?2) \
               OR COALESCE(chat.own_title, '') <> '' OR COALESCE(chat.pinned_at, 0) > 0 \
               OR COALESCE(chat.agent_session_id, '') <> '', \
             (SELECT json_group_array(other.chat_id) FROM agent_sessions other \
               WHERE other.id <> chat.id AND other.deleted_at IS NULL AND COALESCE(other.chat_id, '') <> '' \
               AND other.workspace_id = chat.workspace_id \
               AND COALESCE(NULLIF(other.origin_id, ''), other.chat_id) \
                 = COALESCE(NULLIF(chat.origin_id, ''), chat.chat_id)) \
             FROM agent_sessions chat WHERE chat.id = ?1 AND chat.deleted_at IS NULL",
            params![id, log_key(id)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((held, kept)) = row {
        let nothing = !held && kept == "[]";
        empty(&tx, id, if nothing { "null" } else { &kept }, true, at)?;
    }
    tx.commit()?;
    Ok(())
}

/// Removes a chat that nothing was done with, and leaves no mark of it. Whether it did: not when
/// something was said in it, or the person named or pinned it.
pub fn discard(conn: &Connection, id: i64) -> AppResult<bool> {
    let removed = conn.execute(
        "DELETE FROM agent_sessions WHERE id = ?1 AND deleted_at IS NULL AND COALESCE(own_title, '') = '' \
         AND COALESCE(pinned_at, 0) = 0 AND COALESCE(agent_session_id, '') = '' \
         AND NOT EXISTS (SELECT 1 FROM agent_session_events WHERE session_key = ?2)",
        params![id, log_key(id)],
    )?;
    Ok(removed > 0)
}

/// Empties a chat's row and its log, in the caller's transaction; `kept` as [`delete`] says, `here`
/// whether the person deleted it on this computer (or a mark of another one says so).
pub fn empty(conn: &Connection, id: i64, kept: &str, here: bool, at: Millis) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET deleted_at = ?2, kept_chats = ?3, deleted_here = ?4, title = '', own_title = NULL, \
         own_title_at = NULL, pinned = NULL, pinned_at = NULL, active_document_path = NULL, model_id = NULL, \
         agent_session_id = NULL, extra_data = NULL WHERE id = ?1 AND deleted_at IS NULL",
        params![id, at, kept, here],
    )?;
    conn.execute(
        "DELETE FROM agent_session_events WHERE session_key = ?1",
        [log_key(id)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use crate::rows::{self, AgentSession};

    fn chat(conn: &Connection, title: &str, chat_id: &str) -> i64 {
        let session = AgentSession {
            user_id: 1,
            title: title.into(),
            active_document_path: format!("{title}.kdoc"),
            chat_id: chat_id.into(),
            workspace_id: "ws".into(),
            ..Default::default()
        };
        rows::insert(conn, &session).unwrap_or_else(|err| panic!("{err}"))
    }

    fn say(conn: &Connection, id: i64, text: &str) -> rusqlite::Result<usize> {
        conn.execute(
            "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
             SELECT ?1, COALESCE(MAX(seq), -1) + 1, 'user/message', ?2, 1 FROM agent_session_events \
             WHERE session_key = ?1",
            params![log_key(id), format!(r#"{{"text":"{text}"}}"#)],
        )
    }

    fn events(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM agent_session_events", [], |row| {
            row.get(0)
        })
        .unwrap_or(-1)
    }

    fn holds(path: &std::path::Path, text: &str) -> bool {
        std::fs::read(path)
            .unwrap_or_default()
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    }

    #[test]
    fn a_deleted_chat_leaves_nothing_in_the_database() {
        let folder = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let path = folder.path().join("desktop.db");
        let db = Db::open(&path.to_string_lossy()).unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let (gone, kept) = (
            chat(&conn, "Quiet harbour", "a1"),
            chat(&conn, "Kept lantern", "b2"),
        );
        for (id, text) in [
            (gone, "Quiet boats at night"),
            (kept, "Kept light at night"),
        ] {
            say(&conn, id, text).unwrap_or_else(|err| panic!("{err}"));
        }
        set_own_title(&conn, gone, "Quiet name", 5).unwrap_or_else(|err| panic!("{err}"));
        delete(&conn, gone, 9).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(events(&conn), 1);
        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap_or_default();
        assert_ne!(journal, "wal", "a second file would keep the text");
        assert!(holds(&path, "Kept light at night") && holds(&path, "Kept lantern"));
        for text in ["Quiet harbour", "Quiet boats", "Quiet name"] {
            assert!(!holds(&path, text), "{text}");
        }
    }

    #[test]
    fn a_database_left_in_wal_mode_uses_the_usual_journal_again() -> AppResult<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("desktop.db");
        let gone = {
            let mut conn = Connection::open(&path)?;
            conn.pragma_update(None, "journal_mode", "wal")?;
            crate::migrate::run(&mut conn)?;
            let gone = chat(&conn, "Quiet harbour", "a1");
            say(&conn, gone, "Quiet boats")?;
            say(&conn, chat(&conn, "Kept", "b2"), "Kept light")?;
            gone
        };
        let db = Db::open(&path.to_string_lossy())?;
        let conn = db.conn()?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        assert_eq!(mode, "delete");
        delete(&conn, gone, 9)?;
        assert!(holds(&path, "Kept light"));
        assert!(!holds(&path, "Quiet boats"));
        assert!(!folder.path().join("desktop.db-wal").exists());
        Ok(())
    }

    #[test]
    fn a_database_left_in_wal_mode_opens_while_another_reader_holds_it() -> AppResult<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("desktop.db");
        let mut reader = Connection::open(&path)?;
        reader.pragma_update(None, "journal_mode", "wal")?;
        crate::migrate::run(&mut reader)?;
        say(&reader, chat(&reader, "Kept", "a1"), "Kept light")?;
        let snapshot = reader.transaction()?;
        assert_eq!(events(&snapshot), 1);
        let db = Db::open(&path.to_string_lossy())?;
        let conn = db.conn()?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        assert_eq!(mode, "wal");
        assert_eq!(events(&snapshot), 1);
        Ok(())
    }

    #[test]
    fn a_late_write_does_not_fill_a_deleted_chat_again() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let (gone, kept) = (chat(&conn, "Gone", "a1"), chat(&conn, "Kept", "b2"));
        for id in [gone, kept] {
            say(&conn, id, "before").unwrap_or_else(|err| panic!("{err}"));
        }
        delete(&conn, gone, 9).unwrap_or_else(|err| panic!("{err}"));
        // The turn that was running: its next event, and the row it saves when it ends.
        let refused = say(&conn, gone, "after").map_err(|err| err.to_string());
        assert_eq!(refused, Err("the chat was deleted".to_owned()));
        for change in [
            "title = 'Gone'",
            "active_document_path = 'Gone.kdoc'",
            "extra_data = '{}'",
            "deleted_at = NULL",
        ] {
            let saved = conn.execute(
                &format!("UPDATE agent_sessions SET {change} WHERE id = ?1"),
                [gone],
            );
            assert!(saved.is_err(), "{change}");
        }
        say(&conn, kept, "after").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(events(&conn), 2);
        let row = rows::find::<AgentSession>(&conn, gone)
            .ok()
            .flatten()
            .unwrap_or_default();
        assert_eq!(
            (row.title.as_str(), row.chat_id.as_str(), row.deleted_at),
            ("", "a1", Some(9))
        );
    }

    /// An earlier version only marked the row; the text stayed for good.
    #[test]
    fn chats_deleted_by_an_earlier_version_are_emptied_at_start() {
        let folder = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let path = folder.path().join("desktop.db");
        {
            let conn = Connection::open(&path).unwrap_or_else(|err| panic!("{err}"));
            conn.execute_batch(
                "CREATE TABLE `agent_sessions` (`id` integer PRIMARY KEY AUTOINCREMENT,`user_id` integer NOT NULL,\
                 `title` text NOT NULL,`workspace_root` text,`active_document_path` text,`model_id` text,`agent` text,\
                 `agent_session_id` text,`extra_data` JSON,`created_at` integer,`updated_at` integer,`deleted_at` integer);
                 CREATE TABLE `agent_session_events` (`id` integer PRIMARY KEY AUTOINCREMENT,`session_key` text NOT NULL,\
                 `seq` integer NOT NULL,`event_type` text NOT NULL,`body` JSON NOT NULL,`created_at` integer NOT NULL);
                 INSERT INTO agent_sessions (user_id, title, workspace_root, active_document_path, deleted_at) \
                 VALUES (1, 'Quiet harbour', '/gone', 'Quiet.kdoc', 7), (1, 'Kept lantern', '/ws', 'Kept.kdoc', NULL);
                 INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) VALUES \
                 ('agent:1', 0, 'user/message', '{\"text\":\"Quiet boats\"}', 1), \
                 ('agent:2', 0, 'user/message', '{\"text\":\"Kept light\"}', 1);",
            )
            .unwrap_or_else(|err| panic!("{err}"));
        }
        for _ in 0..2 {
            let db = Db::open(&path.to_string_lossy()).unwrap_or_else(|err| panic!("{err}"));
            let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
            assert_eq!(events(&conn), 1);
        }
        assert!(holds(&path, "Kept light") && holds(&path, "Kept.kdoc"));
        for text in ["Quiet harbour", "Quiet.kdoc", "Quiet boats"] {
            assert!(!holds(&path, text), "{text}");
        }
    }

    #[test]
    fn a_deleted_chat_remembers_the_chats_the_person_still_had() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let (first, second, other, unsaid) = (
            chat(&conn, "First", "a1"),
            chat(&conn, "Second", "b2"),
            chat(&conn, "Other", "c3"),
            chat(&conn, "Unsaid", "d4"),
        );
        conn.execute(
            "UPDATE agent_sessions SET origin_id = 'a1' WHERE id = ?1",
            [second],
        )
        .unwrap_or_else(|err| panic!("{err}"));
        for id in [first, second, other] {
            say(&conn, id, "words").unwrap_or_else(|err| panic!("{err}"));
        }
        let kept = |id: i64| {
            delete(&conn, id, 9).unwrap_or_else(|err| panic!("{err}"));
            rows::find::<AgentSession>(&conn, id)
                .ok()
                .flatten()
                .map(|row| row.kept_chats)
        };
        assert_eq!(kept(first).as_deref(), Some(r#"["b2"]"#));
        assert_eq!(
            kept(second).as_deref(),
            Some("[]"),
            "the first one is deleted too"
        );
        assert_eq!(kept(other).as_deref(), Some("[]"));
        assert_eq!(kept(unsaid).as_deref(), Some("null"), "nothing of it here");
    }

    /// Changing agents leaves an unused chat behind, which goes without a word.
    #[test]
    fn only_a_chat_nothing_was_done_with_is_discarded() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let ids = ["a1", "b2", "c3", "d4"].map(|chat_id| chat(&conn, "New chat", chat_id));
        say(&conn, ids[1], "words").unwrap_or_else(|err| panic!("{err}"));
        set_own_title(&conn, ids[2], "Mine", 5).unwrap_or_else(|err| panic!("{err}"));
        set_pinned(&conn, ids[3], true, 5).unwrap_or_else(|err| panic!("{err}"));
        let went = ids.map(|id| discard(&conn, id).unwrap_or_else(|err| panic!("{err}")));
        assert_eq!(went, [true, false, false, false]);
        let rows: Vec<AgentSession> = rows::select(&conn, "1 = 1", &[], "id").unwrap_or_default();
        let left: Vec<&str> = rows.iter().map(|row| row.chat_id.as_str()).collect();
        assert_eq!(left, ["b2", "c3", "d4"], "no row, so no mark either");
        assert!(rows.iter().all(|row| row.deleted_at.is_none()));
    }

    #[test]
    fn a_long_log_is_checked_without_reading_every_event() -> AppResult<()> {
        let db = Db::open_in_memory()?;
        let conn = db.conn()?;
        conn.execute_batch(
            "WITH RECURSIVE numbers(n) AS (VALUES(0) UNION ALL SELECT n + 1 FROM numbers WHERE n < 9999) \
             INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
             SELECT 'agent:1', n, 'user/message', '{}', n FROM numbers",
        )?;
        // Stop a scan before it could visit every event, independent of the speed of the machine.
        conn.progress_handler(5_000, Some(|| true))?;
        close_gaps(&conn)?;
        conn.progress_handler(0, None::<fn() -> bool>)?;

        conn.execute("DELETE FROM agent_session_events WHERE seq = 5000", [])?;
        close_gaps(&conn)?;
        assert_eq!(last_event(&conn, 1)?, Some(9998));
        assert_eq!(events(&conn), 9999);
        Ok(())
    }

    #[test]
    fn a_log_with_holes_is_numbered_anew_at_start() {
        let folder = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let path = folder.path().join("desktop.db");
        let open = || Db::open(&path.to_string_lossy()).unwrap_or_else(|err| panic!("{err}"));
        let numbers = |db: &Db, key: &str| -> Vec<(i64, String)> {
            let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
            let mut statement = conn
                .prepare("SELECT seq, event_type FROM agent_session_events WHERE session_key = ?1 ORDER BY seq")
                .unwrap_or_else(|err| panic!("{err}"));
            let rows = statement
                .query_map([key], |row| Ok((row.get(0)?, row.get(1)?)))
                .and_then(Iterator::collect);
            rows.unwrap_or_else(|err| panic!("{err}"))
        };
        {
            let db = open();
            let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
            for (key, seqs) in [("agent:1", [1, 2, 5, 6]), ("agent:2", [0, 1, 2, 3])] {
                for seq in seqs {
                    conn.execute(
                        "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
                         VALUES (?1, ?2, 'e' || ?2, '{}', 1)",
                        params![key, seq],
                    )
                    .unwrap_or_else(|err| panic!("{err}"));
                }
            }
        }
        let db = open();
        let names = |seqs: [i64; 4]| -> Vec<(i64, String)> {
            (0..).zip(seqs.map(|seq| format!("e{seq}"))).collect()
        };
        assert_eq!(numbers(&db, "agent:1"), names([1, 2, 5, 6]));
        assert_eq!(numbers(&db, "agent:2"), names([0, 1, 2, 3]));
    }

    /// Without it every chat of a workspace is read for every chat of it.
    #[test]
    fn the_chats_of_one_origin_are_found_through_an_index() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let plan: String = conn
            .query_row(
                &format!(
                    "EXPLAIN QUERY PLAN SELECT id FROM agent_sessions WHERE workspace_id = 'ws' AND {ORIGIN} = 'a1'"
                ),
                [],
                |row| row.get(3),
            )
            .unwrap_or_default();
        assert!(
            plan.contains("idx_agent_sessions_workspace_origin (workspace_id=? AND <expr>=?)"),
            "{plan}"
        );
    }

    /// An earlier version kept them without a time, so anything the person did since counts.
    #[test]
    fn an_earlier_versions_title_and_pin_are_given_to_a_chat_that_has_none() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let id = chat(&conn, "Plan", "a1");
        note_earlier(&conn).unwrap_or_else(|err| panic!("{err}"));
        let earlier = |title: Option<&str>, pinned: Option<bool>| {
            set_earlier(&conn, id, title, pinned).unwrap_or_else(|err| panic!("{err}"));
            let row = rows::find::<AgentSession>(&conn, id).ok().flatten();
            let row = row.unwrap_or_default();
            (row.own_title, row.own_title_at, row.pinned, row.pinned_at)
        };
        let none = (String::new(), 0, false, 0);
        assert_eq!(earlier(None, None), none);
        assert_eq!(earlier(Some("Plan"), None), none, "it is called so anyway");
        let given = ("Harbour".to_owned(), 1, true, 1);
        assert_eq!(earlier(Some("Harbour"), Some(true)), given);
        assert_eq!(earlier(Some("Again"), Some(true)), given);
        set_own_title(&conn, id, "Mine", 5).unwrap_or_else(|err| panic!("{err}"));
        set_pinned(&conn, id, false, 6).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            earlier(Some("Harbour"), Some(true)),
            ("Mine".to_owned(), 5, false, 6)
        );
    }

    /// It kept them by the chat's row, which is another chat's in a database made anew, whatever
    /// number that one had where it was made.
    #[test]
    fn an_earlier_versions_title_and_pin_are_never_given_to_another_chat() {
        let of_row = |row: i64| format!("{:016x}{row:016x}", 1_791_518_226_000_i64);
        for noted in [true, false] {
            let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
            let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
            let always = chat(&conn, "Plan", &of_row(1));
            if noted {
                note_earlier(&conn).unwrap_or_else(|err| panic!("{err}"));
            }
            // The second chat of another computer, which that version numbered there.
            let brought = chat(&conn, "Plan", &of_row(2));
            for (id, taken) in [(always, noted), (brought, false)] {
                set_earlier(&conn, id, Some("Harbour"), Some(true))
                    .unwrap_or_else(|err| panic!("{err}"));
                let row = rows::find::<AgentSession>(&conn, id).ok().flatten();
                let row = row.unwrap_or_default();
                let name = if taken { "Harbour" } else { "" };
                assert_eq!((row.own_title.as_str(), row.pinned), (name, taken), "{id}");
            }
        }
    }

    #[test]
    fn a_new_title_or_pin_is_later_than_the_one_before_it() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let id = chat(&conn, "Plan", "a1");
        for (title, pinned, at) in [("One", true, 100), ("Two", false, 40)] {
            set_own_title(&conn, id, title, at).unwrap_or_else(|err| panic!("{err}"));
            set_pinned(&conn, id, pinned, at).unwrap_or_else(|err| panic!("{err}"));
        }
        let row = rows::find::<AgentSession>(&conn, id)
            .ok()
            .flatten()
            .unwrap_or_default();
        assert_eq!(
            (
                row.own_title.as_str(),
                row.own_title_at,
                row.pinned,
                row.pinned_at
            ),
            ("Two", 101, false, 101)
        );
    }
}
