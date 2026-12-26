//! The append-only session log. Sessions are keyed by a string such as
//! `agent:42`, so the harness does not depend on any one table.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use kition_core::now_millis;
use kition_store::Db;
use rusqlite::{ToSql, params};

use crate::events::{EventBody, SessionEvent};

/// Where session events live. Appends are ordered per session and numbered
/// from 0 without gaps.
pub trait SessionLog: Send + Sync {
    /// Appends one event and returns it with its sequence number and time.
    fn append(&self, session: &str, body: EventBody) -> Result<SessionEvent, String>;
    /// Every event of the session in order; empty for an unknown session.
    fn read(&self, session: &str) -> Result<Vec<SessionEvent>, String>;
    /// The first `limit` events after `after` (from the first event when `None`), in order.
    fn read_after(
        &self,
        session: &str,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SessionEvent>, String> {
        let mut events = self.read(session)?;
        events.retain(|event| after.is_none_or(|after| event.seq > after));
        events.truncate(limit);
        Ok(events)
    }
    /// The session's events of these kinds (`EventBody::kind`), in order.
    fn read_kinds(&self, session: &str, kinds: &[&str]) -> Result<Vec<SessionEvent>, String> {
        let mut events = self.read(session)?;
        events.retain(|event| kinds.contains(&event.body.kind()));
        Ok(events)
    }
}

/// A log in memory, for tests and short-lived sessions.
#[derive(Debug, Default)]
pub struct MemoryLog {
    sessions: Mutex<HashMap<String, Vec<SessionEvent>>>,
}

impl SessionLog for MemoryLog {
    fn append(&self, session: &str, body: EventBody) -> Result<SessionEvent, String> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let events = sessions.entry(session.to_owned()).or_default();
        let event = SessionEvent {
            seq: events.len() as u64,
            at: now_millis(),
            body,
        };
        events.push(event.clone());
        Ok(event)
    }

    fn read(&self, session: &str) -> Result<Vec<SessionEvent>, String> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(sessions.get(session).cloned().unwrap_or_default())
    }
}

/// The durable log in the workspace database (`agent_session_events`).
pub struct SqliteLog {
    db: Db,
}

impl std::fmt::Debug for SqliteLog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SqliteLog").finish_non_exhaustive()
    }
}

impl SqliteLog {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// The session's events that `filter` (SQL after `session_key = ?1`) picks.
    fn select(
        &self,
        session: &str,
        filter: &str,
        values: &[&dyn ToSql],
    ) -> Result<Vec<SessionEvent>, String> {
        let conn = self.db.conn().map_err(|error| error.to_string())?;
        let mut statement = conn
            .prepare(&format!(
                "SELECT seq, created_at, body FROM agent_session_events \
                 WHERE session_key = ?1 {filter}"
            ))
            .map_err(|error| error.to_string())?;
        let mut all: Vec<&dyn ToSql> = vec![&session];
        all.extend(values);
        let rows = statement
            .query_map(all.as_slice(), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        let mut events = Vec::new();
        for row in rows {
            let (seq, at, text) = row.map_err(|error| error.to_string())?;
            let body: EventBody = serde_json::from_str(&text)
                .map_err(|error| format!("session `{session}` event {seq}: {error}"))?;
            let seq = u64::try_from(seq)
                .map_err(|_| format!("session `{session}` has an invalid sequence number {seq}"))?;
            events.push(SessionEvent { seq, at, body });
        }
        Ok(events)
    }
}

impl SessionLog for SqliteLog {
    fn append(&self, session: &str, body: EventBody) -> Result<SessionEvent, String> {
        let conn = self.db.conn().map_err(|error| error.to_string())?;
        let text = serde_json::to_string(&body).map_err(|error| error.to_string())?;
        let at = now_millis();
        // One statement: the next seq for this session and the insert are
        // the same INSERT...SELECT, so two concurrent appends cannot read
        // the same "next seq" and collide.
        let seq: i64 = conn
            .query_row(
                "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
                 SELECT ?1, COALESCE(MAX(seq), -1) + 1, ?2, ?3, ?4 FROM agent_session_events WHERE session_key = ?1 \
                 RETURNING seq",
                params![session, body.kind(), text, at],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let seq = u64::try_from(seq)
            .map_err(|_| format!("session `{session}` has an invalid sequence number {seq}"))?;
        Ok(SessionEvent { seq, at, body })
    }

    fn read(&self, session: &str) -> Result<Vec<SessionEvent>, String> {
        self.select(session, "ORDER BY seq", &[])
    }

    fn read_after(
        &self,
        session: &str,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SessionEvent>, String> {
        let after = after.map_or(-1, |after| i64::try_from(after).unwrap_or(i64::MAX));
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.select(
            session,
            "AND seq > ?2 ORDER BY seq LIMIT ?3",
            &[&after, &limit],
        )
    }

    fn read_kinds(&self, session: &str, kinds: &[&str]) -> Result<Vec<SessionEvent>, String> {
        let kinds = serde_json::to_string(kinds).map_err(|error| error.to_string())?;
        self.select(
            session,
            "AND event_type IN (SELECT value FROM json_each(?2)) ORDER BY seq",
            &[&kinds],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_log_numbers_events_per_session() {
        let log = MemoryLog::default();
        let first = log
            .append("a", EventBody::TurnStart { turn: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        let second = log
            .append("a", EventBody::StepStart { turn: 1, step: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        let other = log
            .append("b", EventBody::TurnStart { turn: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((first.seq, second.seq, other.seq), (0, 1, 0));
        let events = log.read("a").unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            events
                .iter()
                .map(|event| event.body.kind())
                .collect::<Vec<_>>(),
            ["turn/start", "step/start"]
        );
        assert!(
            log.read("missing")
                .unwrap_or_else(|error| panic!("{error}"))
                .is_empty()
        );
    }

    #[test]
    fn sqlite_log_round_trips_events() {
        let db = kition_store::Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let log = SqliteLog::new(db);
        log.append("agent:1", EventBody::TurnStart { turn: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        let body = EventBody::UserMessage {
            id: String::new(),
            content: vec![crate::events::ContentBlock::text("hi")],
            source: crate::events::MessageSource::user(),
        };
        let appended = log
            .append("agent:1", body.clone())
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(appended.seq, 1);
        let events = log
            .read("agent:1")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].body, body);
        assert!(
            log.read("agent:2")
                .unwrap_or_else(|error| panic!("{error}"))
                .is_empty()
        );
    }

    #[test]
    fn both_logs_answer_a_part_of_a_session_alike() {
        let db = kition_store::Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        for log in [
            &MemoryLog::default() as &dyn SessionLog,
            &SqliteLog::new(db),
        ] {
            for turn in 1..=3 {
                for body in [
                    EventBody::TurnStart { turn },
                    EventBody::StepStart { turn, step: 1 },
                ] {
                    log.append("a", body)
                        .unwrap_or_else(|error| panic!("{error}"));
                }
            }
            let seqs = |events: Result<Vec<SessionEvent>, String>| {
                events
                    .unwrap_or_else(|error| panic!("{error}"))
                    .iter()
                    .map(|event| event.seq)
                    .collect::<Vec<_>>()
            };
            assert_eq!(seqs(log.read_after("a", None, 2)), [0, 1]);
            assert_eq!(seqs(log.read_after("a", Some(1), 2)), [2, 3]);
            assert_eq!(seqs(log.read_after("a", Some(5), 2)), [0; 0]);
            assert_eq!(seqs(log.read_kinds("a", &["turn/start"])), [0, 2, 4]);
            assert_eq!(seqs(log.read_kinds("b", &["turn/start"])), [0; 0]);
        }
    }

    #[test]
    fn sqlite_log_numbers_sessions_independently() {
        let db = kition_store::Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let log = SqliteLog::new(db);
        let first_a = log
            .append("a", EventBody::TurnStart { turn: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        let first_b = log
            .append("b", EventBody::TurnStart { turn: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        let second_a = log
            .append("a", EventBody::StepStart { turn: 1, step: 1 })
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((first_a.seq, first_b.seq, second_a.seq), (0, 0, 1));
    }

    #[test]
    fn memory_log_and_sqlite_log_debug_impls_do_not_panic() {
        assert!(format!("{:?}", MemoryLog::default()).contains("MemoryLog"));
        let db = kition_store::Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(format!("{:?}", SqliteLog::new(db)), "SqliteLog { .. }");
    }
}
