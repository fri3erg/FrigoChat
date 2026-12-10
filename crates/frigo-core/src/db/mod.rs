pub mod chats;
pub mod contacts;
pub mod kv;
pub mod messages;
pub mod views;

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior};

/// Each entry upgrades the schema by one version. Append only; never edit a shipped entry.
const MIGRATIONS: &[&str] = &[include_str!("schema.sql"), include_str!("v2_sync.sql")];

/// Opens the database, creating or upgrading the schema as needed.
pub fn open(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> Result<()> {
    // Immediate: takes the write lock before reading the version, so two processes can't both migrate.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: usize = tx.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
    ensure!(
        current <= MIGRATIONS.len(),
        "database is version {current}, newer than this app supports ({})",
        MIGRATIONS.len()
    );
    for sql in &MIGRATIONS[current..] {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(None, "user_version", MIGRATIONS.len() as u32)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_creates_schema_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frigochat.db");
        {
            let conn = open(&path).unwrap();
            conn.execute("INSERT INTO kv (key, value) VALUES ('k', x'01')", [])
                .unwrap();
        }

        let conn = open(&path).unwrap();

        for table in [
            "chats",
            "messages",
            "reactions",
            "kv",
            "messages_fts",
            "contacts",
        ] {
            let found: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(found, 1, "table {table}");
        }
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        let kept: i64 = conn
            .query_row("SELECT count(*) FROM kv", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 1, "reopening must keep existing rows");
    }
}
