//! The `users` table: the local profile every request runs as.

use kition_core::{AppResult, now_millis};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
}

/// The local profile: the first active non-admin user, then the first active
/// admin, then any active user.
pub fn find_local_user(conn: &Connection) -> AppResult<Option<User>> {
    let queries = [
        "role <> 'admin' AND status = 'active' AND deleted_at IS NULL",
        "role = 'admin' AND status = 'active' AND deleted_at IS NULL",
        "status = 'active' AND deleted_at IS NULL",
    ];
    for condition in queries {
        let user = conn
            .query_row(
                &format!("SELECT id FROM users WHERE {condition} ORDER BY id ASC LIMIT 1"),
                [],
                |row| Ok(User { id: row.get(0)? }),
            )
            .optional()?;
        if user.is_some() {
            return Ok(user);
        }
    }
    Ok(None)
}

/// Makes the local profile when the database has none, and returns it.
pub fn ensure_local_user(conn: &Connection) -> AppResult<User> {
    if let Some(user) = find_local_user(conn)? {
        return Ok(user);
    }
    let now = now_millis();
    conn.execute(
        "INSERT INTO users (username, email, password_hash, nickname, avatar, phone, role, status, \
         daily_quota, used_quota, total_creations, last_login_ip, created_at, updated_at) \
         VALUES ('local', 'local', '', 'Local Workspace', '', '', 'user', 'active', 0, 0, 0, '', ?1, ?1)",
        params![now],
    )?;
    Ok(User {
        id: conn.last_insert_rowid(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    #[test]
    fn makes_the_local_profile_once() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        let made = ensure_local_user(&conn).unwrap_or_else(|err| panic!("{err}"));
        let again = ensure_local_user(&conn).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(made, again);
        assert_eq!(find_local_user(&conn).ok().flatten(), Some(made));
        let users: i64 = conn
            .query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
            .unwrap_or_default();
        assert_eq!(users, 1);
    }

    #[test]
    fn local_profile_prefers_active_non_admin() {
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let conn = db.conn().unwrap_or_else(|err| panic!("{err}"));
        conn.execute("DELETE FROM users", [])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(find_local_user(&conn).unwrap_or_default(), None);
        let insert = |username: &str, role: &str| {
            conn.execute(
                "INSERT INTO users (username, email, password_hash, role, status) VALUES (?1, ?1, '', ?2, 'active')",
                params![username, role],
            )
            .unwrap_or_else(|err| panic!("{err}"));
            conn.last_insert_rowid()
        };
        let admin = insert("admin", "admin");
        assert_eq!(
            find_local_user(&conn).ok().flatten().map(|u| u.id),
            Some(admin)
        );
        let local = insert("workspace", "user");
        assert_eq!(
            find_local_user(&conn).ok().flatten().map(|u| u.id),
            Some(local)
        );
    }
}
