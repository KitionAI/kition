//! Startup schema setup: creates missing tables, adds missing columns, and
//! creates missing indexes from `schema/main.sql`; and keeps deleted chats
//! empty and logs without holes (`crate::chats`).

use kition_core::AppResult;
use rusqlite::Connection;

use crate::chats;
use crate::schema::{self, MAIN_SQL};

pub fn run(conn: &mut Connection) -> AppResult<()> {
    let schema = schema::parse(MAIN_SQL);
    let tx = conn.transaction()?;
    for table in &schema.tables {
        let existing = column_names(&tx, &table.name)?;
        if existing.is_empty() {
            tx.execute_batch(&table.create_sql)?;
            continue;
        }
        for column in &table.columns {
            if !existing
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&column.name))
            {
                tx.execute_batch(&format!(
                    "ALTER TABLE `{}` ADD `{}` {}",
                    table.name, column.name, column.definition
                ))?;
            }
        }
    }
    for index in &schema.indexes {
        tx.execute_batch(&index.create_sql)?;
    }
    tx.execute_batch(chats::TRIGGERS)?;
    tx.execute_batch(chats::EMPTY_DELETED)?;
    chats::close_gaps(&tx)?;
    tx.commit()?;
    Ok(())
}

fn column_names(conn: &Connection, table: &str) -> AppResult<Vec<String>> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info(`{table}`)"))?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_schema_on_empty_database() {
        let mut conn = Connection::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        run(&mut conn).unwrap_or_else(|err| panic!("{err}"));
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_default();
        assert_eq!(tables, 10);
        run(&mut conn).unwrap_or_else(|err| panic!("rerun: {err}"));
    }

    #[test]
    fn adds_missing_columns() {
        let mut conn = Connection::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        conn.execute_batch(
            "CREATE TABLE `users` (`id` integer PRIMARY KEY AUTOINCREMENT,`username` text NOT NULL,\
             `email` text NOT NULL,`password_hash` text NOT NULL);",
        )
        .unwrap_or_else(|err| panic!("{err}"));
        run(&mut conn).unwrap_or_else(|err| panic!("{err}"));
        let columns = column_names(&conn, "users").unwrap_or_default();
        assert!(
            columns.iter().any(|c| c == "nickname"),
            "missing columns are added"
        );
    }
}
