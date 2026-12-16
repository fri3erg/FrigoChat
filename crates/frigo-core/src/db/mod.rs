pub mod agent_log;
pub mod assistant;
pub mod chats;
pub mod contacts;
pub mod emojis;
pub mod kv;
pub mod messages;
pub mod pictures;
pub mod polls;
pub mod search;
pub mod stickers;
pub mod todos;
pub mod views;

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, ensure};
use rusqlite::{Connection, ErrorCode, TransactionBehavior};

/// Each entry upgrades the schema by one version. Append only; never edit a shipped entry.
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("v2_sync.sql"),
    include_str!("v3_chats.sql"),
    include_str!("v4_stickers.sql"),
    include_str!("v5_search.sql"),
    include_str!("v6_edits.sql"),
    include_str!("v7_agent.sql"),
    include_str!("v8_actions.sql"),
    include_str!("v9_todos.sql"),
    include_str!("v10_origin.sql"),
    include_str!("v11_reminders.sql"),
    include_str!("v12_todo_sync.sql"),
];

/// Opens the database, creating or upgrading the schema as needed.
pub fn open(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // Take the write lock first. One that starts by reading can't wait for another writer, and the
    // encryption keys are written to this file from another connection all the time.
    conn.set_transaction_behavior(TransactionBehavior::Immediate);
    migrate(&mut conn)?;
    Ok(conn)
}

/// Whether storing the same thing again later can work.
pub fn is_temporary(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref::<rusqlite::Error>()
            .and_then(rusqlite::Error::sqlite_error_code),
        Some(
            ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::DiskFull
                | ErrorCode::SystemIoFailure
                | ErrorCode::OutOfMemory
        )
    )
}

fn migrate(conn: &mut Connection) -> Result<()> {
    // Takes the write lock before reading the version, so two processes can't both migrate.
    let tx = conn.transaction()?;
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

    #[test]
    fn the_schema_is_version_12() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(&dir.path().join("v.db")).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 12);
    }

    #[test]
    fn a_transaction_waits_for_another_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let (ours, other) = (open(&path).unwrap(), open(&path).unwrap());
        let count = "SELECT count(*) FROM kv";
        let write = "INSERT INTO kv (key, value) VALUES (?1, x'01')";

        let theirs = other.unchecked_transaction().unwrap();
        theirs.execute(write, ["theirs"]).unwrap();
        std::thread::scope(|s| {
            s.spawn(move || {
                let tx = ours.unchecked_transaction().unwrap();
                // Reading first is what used to make the write fail at once.
                tx.query_row(count, [], |r| r.get::<_, i64>(0)).unwrap();
                tx.execute(write, ["ours"]).unwrap();
                tx.commit().unwrap();
            });
            std::thread::sleep(Duration::from_millis(300));
            theirs.commit().unwrap();
        });
        let both: i64 = other.query_row(count, [], |r| r.get(0)).unwrap();
        assert_eq!(both, 2);
    }
}
