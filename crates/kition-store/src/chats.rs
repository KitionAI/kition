//! What a person does to a chat besides talking in it: the title they give it, the pin, and its
//! deletion.
//!
//! A deleted chat's row stays, empty, as the mark that keeps the chat from coming back
//! (`kition-workspacestorage` writes it into the workspace too). Two triggers ([`TRIGGERS`]) keep
//! it empty: what a running turn still writes is refused here, whoever writes it.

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

/// Deletes a chat for good: its log, and what its row says of it. The row keeps the chats that
/// parted from the same one and that the person still has (`kept_chats`), so that the mark in the
/// workspace covers this chat and not them. They are `null` for a chat this computer has nothing
/// of: it needs a mark only when another one has it.
pub fn delete(conn: &Connection, id: i64, at: Millis) -> AppResult<()> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(bool, String)> = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM agent_session_events WHERE session_key = ?2) \
               OR COALESCE(chat.own_title, '') <> '' OR COALESCE(chat.pinned_at, 0) > 0 \
               OR COALESCE(chat.agent_session_id, '') <> '', \
             (SELECT json_group_array(other.chat_id) FROM agent_sessions other \
               WHERE other.id <> chat.id AND COALESCE(other.chat_id, '') <> '' \
               AND COALESCE(other.workspace_id, '') = COALESCE(chat.workspace_id, '') \
               AND COALESCE(NULLIF(other.origin_id, ''), other.chat_id) \
                 = COALESCE(NULLIF(chat.origin_id, ''), chat.chat_id)) \
             FROM agent_sessions chat WHERE chat.id = ?1 AND chat.deleted_at IS NULL",
            params![id, log_key(id)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((held, kept)) = row {
        let nothing = !held && kept == "[]";
        empty(&tx, id, if nothing { "null" } else { &kept }, at)?;
    }
    tx.commit()?;
    Ok(())
}

/// Empties a chat's row and its log, in the caller's transaction; `kept` as [`delete`] says.
pub fn empty(conn: &Connection, id: i64, kept: &str, at: Millis) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET deleted_at = ?2, kept_chats = ?3, title = '', own_title = NULL, \
         own_title_at = NULL, pinned = NULL, pinned_at = NULL, active_document_path = NULL, model_id = NULL, \
         agent_session_id = NULL, extra_data = NULL WHERE id = ?1 AND deleted_at IS NULL",
        params![id, at, kept],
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
        assert!(holds(&path, "Kept light at night") && holds(&path, "Kept lantern"));
        for text in ["Quiet harbour", "Quiet boats", "Quiet name"] {
            assert!(!holds(&path, text), "{text}");
        }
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
        assert_eq!(kept(second).as_deref(), Some(r#"["a1"]"#));
        assert_eq!(kept(other).as_deref(), Some("[]"));
        assert_eq!(kept(unsaid).as_deref(), Some("null"), "nothing of it here");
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
