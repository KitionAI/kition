//! The `agent_sessions` table: the session index. Conversations live in
//! the session event log (`agent_session_events`). `agent` names who answers
//! (`kition`, or an external agent such as `grok`) for the session's whole
//! life; `agent_session_id` is that agent's own session id, to resume it.

use kition_core::{AppError, AppResult, now_millis};
use kition_store::row_type;
use kition_store::rows::{self, TableRow};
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

/// The user's sessions in `root`, plus sessions that predate workspace
/// scoping: the condition and its parameters (`?1`, and `?2` for a root).
fn workspace_sessions(user_id: i64, root: &str) -> (String, Vec<SqlValue>) {
    if root.is_empty() {
        (
            "user_id = ?1 AND deleted_at IS NULL".to_owned(),
            vec![SqlValue::Integer(user_id)],
        )
    } else {
        (
            "user_id = ?1 AND deleted_at IS NULL AND (workspace_root = ?2 OR workspace_root = '' OR workspace_root IS NULL)".to_owned(),
            vec![SqlValue::Integer(user_id), SqlValue::Text(root.to_owned())],
        )
    }
}

/// The user's latest sessions in `root`, plus sessions that predate
/// workspace scoping.
pub fn list_sessions(conn: &Connection, user_id: i64, root: &str) -> AppResult<Vec<AgentSession>> {
    let (condition, params) = workspace_sessions(user_id, root);
    rows::select(conn, &condition, &params, "updated_at DESC LIMIT 100").map_err(db_error)
}

/// The sessions `ids` of the user in `root` (as `list_sessions` scopes
/// them), however old: a chat pinned in the history stays listed after a
/// hundred newer ones.
pub fn sessions_by_id(
    conn: &Connection,
    user_id: i64,
    root: &str,
    ids: &[i64],
) -> AppResult<Vec<AgentSession>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let (mut condition, mut params) = workspace_sessions(user_id, root);
    let first = params.len() + 1;
    let placeholders = (first..first + ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    condition.push_str(&format!(" AND id IN ({placeholders})"));
    params.extend(ids.iter().map(|id| SqlValue::Integer(*id)));
    rows::select(conn, &condition, &params, "updated_at DESC").map_err(db_error)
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
        ..AgentSession::default()
    }
}

pub fn delete_session(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE agent_sessions SET deleted_at = ?1 WHERE id = ?2",
        rusqlite::params![now_millis(), id],
    )
    .map_err(db_error)?;
    Ok(())
}

/// Saves the mutable session columns and bumps `updated_at`.
pub fn save_session(conn: &Connection, session: &mut AgentSession) -> AppResult<()> {
    session.updated_at = now_millis();
    conn.execute(
        "UPDATE agent_sessions SET title = ?1, active_document_path = ?2, model_id = ?3, \
         agent_session_id = ?4, extra_data = ?5, updated_at = ?6 WHERE id = ?7",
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
    fn sessions_by_id_reach_past_the_latest_hundred_in_the_workspace_only() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let add = |root: &str, updated_at: i64| {
            let mut session = new_session(1, "Chat", root, "", "kition");
            session.updated_at = updated_at;
            create(&conn, &session).unwrap_or_else(|err| panic!("{err}"))
        };
        let oldest = add("/ws", 1);
        let ids: Vec<i64> = (0..100).map(|step| add("/ws", 10 + step)).collect();
        let elsewhere = add("/other", 5);
        let gone = add("/ws", 2);
        delete_session(&conn, gone).unwrap_or_else(|err| panic!("{err}"));

        let latest = list_sessions(&conn, 1, "/ws").unwrap_or_default();
        assert_eq!(latest.len(), 100);
        assert!(latest.iter().all(|session| session.id != oldest));

        let found: Vec<i64> = sessions_by_id(&conn, 1, "/ws", &[oldest, elsewhere, gone, ids[0]])
            .unwrap_or_default()
            .into_iter()
            .map(|session| session.id)
            .collect();
        assert_eq!(
            found,
            vec![ids[0], oldest],
            "newest first; no other workspace, no deleted session"
        );
        assert!(
            sessions_by_id(&conn, 2, "/ws", &[oldest])
                .unwrap_or_default()
                .is_empty()
        );
        assert!(
            sessions_by_id(&conn, 1, "/ws", &[])
                .unwrap_or_default()
                .is_empty()
        );
    }
}
