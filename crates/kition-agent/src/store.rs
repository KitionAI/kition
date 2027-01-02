//! The `agent_sessions` table: the session index. Conversations live in
//! the session event log (`agent_session_events`). `agent` names who answers
//! (`kition`, or an external agent such as `grok`) for the session's whole
//! life; `agent_session_id` is that agent's own session id, to resume it.
//! `chat_id` is the chat's identity in the workspace folder, `workspace_id` that
//! workspace's, `own_title` and `pinned` what the person gave the chat
//! (`kition_store::chats`).

use std::path::Path;

use kition_core::{AppError, AppResult, now_millis};
use kition_store::rows::{self, TableRow};
use kition_store::{chats, row_type};
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;

row_type!(AgentSession, "agent_sessions", {
    user_id: int,
    title: text,
    workspace_root: text,
    active_document_path: text,
    model_id: text,
    agent: text,
    agent_session_id: text,
    extra_data: json,
    created_at: time,
    updated_at: time,
    chat_id: text,
    workspace_id: text,
    own_title: text,
    pinned: flag,
});

fn db_error(error: rusqlite::Error) -> AppError {
    AppError::unhandled(error)
}

/// Inserts `row` and returns it with its new ID.
pub fn create<T: TableRow + Clone>(conn: &Connection, row: &T) -> AppResult<i64> {
    rows::insert(conn, row).map_err(db_error)
}

pub fn find_session(conn: &Connection, id: i64, user_id: i64) -> AppResult<Option<AgentSession>> {
    let rows: Vec<AgentSession> = rows::select(
        conn,
        "id = ?1 AND user_id = ?2 AND deleted_at IS NULL",
        &[SqlValue::Integer(id), SqlValue::Integer(user_id)],
        "id",
    )
    .map_err(db_error)?;
    Ok(rows.into_iter().next())
}

/// The user's latest sessions in `root`, plus sessions that predate
/// workspace scoping.
pub fn list_sessions(conn: &Connection, user_id: i64, root: &str) -> AppResult<Vec<AgentSession>> {
    let (condition, params) = if root.is_empty() {
        (
            "user_id = ?1 AND deleted_at IS NULL",
            vec![SqlValue::Integer(user_id)],
        )
    } else {
        (
            "user_id = ?1 AND deleted_at IS NULL AND (workspace_root = ?2 OR workspace_root = '' OR workspace_root IS NULL)",
            vec![SqlValue::Integer(user_id), SqlValue::Text(root.to_owned())],
        )
    };
    rows::select(conn, condition, &params, "updated_at DESC LIMIT 100").map_err(db_error)
}

/// The user's pinned sessions in exactly `root`, however old: a chat pinned
/// in the history stays listed after a hundred newer ones. A session of no
/// workspace, or of another one, is not among them.
pub fn pinned_sessions(
    conn: &Connection,
    user_id: i64,
    root: &str,
) -> AppResult<Vec<AgentSession>> {
    rows::select(
        conn,
        "user_id = ?1 AND deleted_at IS NULL AND workspace_root = ?2 AND pinned = 1",
        &[SqlValue::Integer(user_id), SqlValue::Text(root.to_owned())],
        "updated_at DESC",
    )
    .map_err(db_error)
}

/// The user's session `id`, when it is one of `root` or predates workspace scoping.
pub fn session_of(
    conn: &Connection,
    id: i64,
    user_id: i64,
    root: &str,
) -> AppResult<Option<AgentSession>> {
    let session = find_session(conn, id, user_id)?;
    Ok(session.filter(|session| [root, ""].contains(&session.workspace_root.as_str())))
}

pub fn new_session(
    user_id: i64,
    title: &str,
    root: &str,
    document: &str,
    agent: &str,
) -> AgentSession {
    let now = now_millis();
    AgentSession {
        user_id,
        agent: agent.to_owned(),
        title: title.to_owned(),
        workspace_root: root.to_owned(),
        active_document_path: document.to_owned(),
        created_at: now,
        updated_at: now,
        chat_id: uuid::Uuid::new_v4().simple().to_string(),
        ..AgentSession::default()
    }
}

/// What a change of a session names: the title taken from its first message,
/// the title the person gives it, and whether it is pinned.
#[derive(Debug, Default)]
pub struct SessionChange {
    pub title: Option<String>,
    pub own_title: Option<String>,
    pub pinned: Option<bool>,
    /// The person's title and pin are of before the runtime kept them: each is taken only when the
    /// person gave the chat none since.
    pub earlier: bool,
}

/// Changes what `change` names, and nothing of a turn that is running.
pub fn update_session(conn: &Connection, id: i64, change: &SessionChange) -> AppResult<()> {
    if let Some(title) = &change.title {
        // Not a word was added, so the list keeps its order; the row is newer than its copies.
        conn.execute(
            "UPDATE agent_sessions SET title = ?2, updated_at = updated_at + 1 \
             WHERE id = ?1 AND deleted_at IS NULL",
            rusqlite::params![id, title],
        )
        .map_err(db_error)?;
    }
    if change.earlier {
        return chats::set_earlier(conn, id, change.own_title.as_deref(), change.pinned);
    }
    if let Some(title) = &change.own_title {
        chats::set_own_title(conn, id, title, now_millis())?;
    }
    if let Some(pinned) = change.pinned {
        chats::set_pinned(conn, id, pinned, now_millis())?;
    }
    Ok(())
}

pub fn delete_session(conn: &Connection, id: i64) -> AppResult<()> {
    chats::delete(conn, id, now_millis())
}

/// Removes a session that nothing was done with, without a mark; whether it
/// did. One the workspace in `root` has a folder of came from another computer,
/// or is on its way from there: its words may only not be here yet.
pub fn discard_session(conn: &Connection, session: &AgentSession, root: &Path) -> AppResult<bool> {
    let folder = root.join(".kition/agents").join(&session.chat_id);
    if session.chat_id.is_empty() || folder.symlink_metadata().is_ok() {
        return Ok(false);
    }
    chats::discard(conn, session.id)
}

/// Saves the mutable session columns and bumps `updated_at`. A title given
/// since the turn began stays, and a session deleted since is left empty.
pub fn save_session(conn: &Connection, session: &mut AgentSession) -> AppResult<()> {
    session.updated_at = now_millis();
    conn.execute(
        "UPDATE agent_sessions SET title = CASE WHEN COALESCE(title, '') IN ('', 'New chat') THEN ?1 \
         ELSE title END, active_document_path = ?2, model_id = ?3, agent_session_id = ?4, extra_data = ?5, \
         updated_at = ?6 WHERE id = ?7 AND deleted_at IS NULL",
        rusqlite::params![
            session.title,
            session.active_document_path,
            session.model_id,
            session.agent_session_id,
            if session.extra_data.is_null() {
                None
            } else {
                Some(session.extra_data.to_string())
            },
            session.updated_at,
            session.id,
        ],
    )
    .map_err(db_error)?;
    Ok(())
}

/// What a terminal agent says of the conversation it is in: its own id of it, what it calls it
/// (empty when it has no name yet), and a title from what the person just asked (empty for none).
#[derive(Debug, Default)]
pub struct Conversation {
    pub id: String,
    pub name: String,
    pub asked: String,
}

/// Keeps the conversation the session's terminal agent is in now, for the next start to go on with.
/// The chat is called what the agent calls it; until it does, what was asked first in it. Another
/// conversation (`/clear`) begins with no name.
pub fn save_conversation(
    conn: &Connection,
    session_id: i64,
    conversation: &Conversation,
) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET title = CASE WHEN ?3 <> '' THEN ?3 \
         WHEN COALESCE(title, '') NOT IN ('', 'New chat') \
           AND COALESCE(agent_session_id, '') IN ('', ?2) THEN title \
         WHEN ?4 <> '' THEN ?4 ELSE 'New chat' END, \
         agent_session_id = ?2, updated_at = ?5 WHERE id = ?1 AND deleted_at IS NULL",
        rusqlite::params![
            session_id,
            conversation.id,
            conversation.name,
            conversation.asked,
            now_millis(),
        ],
    )
    .map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use kition_store::Db;

    use super::*;

    #[test]
    fn sessions_round_trip_and_soft_delete() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let mut session = new_session(1, "New chat", "/ws", "", "grok");
        session.id = create(&conn, &session).unwrap_or_else(|err| panic!("{err}"));
        session.title = "Renamed".into();
        session.agent_session_id = "acp-1".into();
        save_session(&conn, &mut session).unwrap_or_else(|err| panic!("{err}"));
        let found = find_session(&conn, session.id, 1).unwrap_or_default();
        assert_eq!(
            found.map(|s| (s.title, s.agent, s.agent_session_id)),
            Some(("Renamed".to_owned(), "grok".to_owned(), "acp-1".to_owned()))
        );
        assert!(
            find_session(&conn, session.id, 2)
                .unwrap_or_default()
                .is_none()
        );
        assert_eq!(
            list_sessions(&conn, 1, "/other")
                .map(|l| l.len())
                .unwrap_or(9),
            0
        );
        delete_session(&conn, session.id).unwrap_or_else(|err| panic!("{err}"));
        assert!(
            find_session(&conn, session.id, 1)
                .unwrap_or_default()
                .is_none()
        );
    }

    #[test]
    fn pinned_sessions_reach_past_the_latest_hundred_in_the_workspace_only() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let add = |root: &str, updated_at: i64, pinned: bool| {
            let mut session = new_session(1, "Chat", root, "", "kition");
            session.updated_at = updated_at;
            session.pinned = pinned;
            create(&conn, &session).unwrap_or_else(|err| panic!("{err}"))
        };
        let oldest = add("/ws", 1, true);
        let ids: Vec<i64> = (0..100)
            .map(|step| add("/ws", 10 + step, step == 0))
            .collect();
        add("/other", 5, true);
        add("", 4, true);
        let gone = add("/ws", 2, true);
        delete_session(&conn, gone).unwrap_or_else(|err| panic!("{err}"));

        let latest = list_sessions(&conn, 1, "/ws").unwrap_or_default();
        assert_eq!(latest.len(), 100);
        assert!(latest.iter().all(|session| session.id != oldest));

        let pinned = |user_id: i64| -> Vec<i64> {
            pinned_sessions(&conn, user_id, "/ws")
                .unwrap_or_default()
                .into_iter()
                .map(|session| session.id)
                .collect()
        };
        assert_eq!(
            pinned(1),
            vec![ids[0], oldest],
            "newest first; no other workspace, no session of none, no deleted session"
        );
        assert!(pinned(2).is_empty());
    }

    #[test]
    fn a_new_session_is_a_chat_of_its_own() {
        let ids: Vec<String> = (0..2)
            .map(|_| new_session(1, "New chat", "/ws", "", "kition").chat_id)
            .collect();
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            assert!(
                id.len() == 32
                    && id
                        .chars()
                        .all(|digit| matches!(digit, '0'..='9' | 'a'..='f')),
                "{id}"
            );
        }
    }

    /// A turn saves the row as it was when the turn began.
    #[test]
    fn a_turn_that_ends_keeps_the_name_given_meanwhile() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let mut running = new_session(1, "New chat", "/ws", "", "kition");
        running.id = create(&conn, &running).unwrap_or_else(|err| panic!("{err}"));
        let change = SessionChange {
            title: Some("Plan the week".into()),
            own_title: Some("My week".into()),
            pinned: Some(true),
            earlier: false,
        };
        update_session(&conn, running.id, &change).unwrap_or_else(|err| panic!("{err}"));
        running.title = "Here is a plan".into();
        running.model_id = "m1".into();
        save_session(&conn, &mut running).unwrap_or_else(|err| panic!("{err}"));
        let row = find_session(&conn, running.id, 1)
            .ok()
            .flatten()
            .unwrap_or_default();
        assert_eq!(
            (
                row.title.as_str(),
                row.own_title.as_str(),
                row.pinned,
                row.model_id.as_str()
            ),
            ("Plan the week", "My week", true, "m1")
        );

        delete_session(&conn, running.id).unwrap_or_else(|err| panic!("{err}"));
        save_session(&conn, &mut running).unwrap_or_else(|err| panic!("{err}"));
        update_session(&conn, running.id, &change).unwrap_or_else(|err| panic!("{err}"));
        let titles: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM agent_sessions WHERE title <> '' OR COALESCE(own_title, '') <> ''",
                [],
                |row| row.get(0),
            )
            .unwrap_or(-1);
        assert_eq!(titles, 0, "nothing fills the row of a deleted chat");
    }
}
