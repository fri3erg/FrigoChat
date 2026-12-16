//! Settings and secrets.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::crypto;

/// The user's own address, kept for when the app is not connected.
pub const OWN_ADDRESS: &str = "own_address";

pub fn get(conn: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn put(conn: &Connection, key: &str, value: &[u8]) -> Result<()> {
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        (key, value),
    )?;
    Ok(())
}

pub fn remove(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
    Ok(())
}

/// Like [`get`], for values stored with [`put_secret`].
pub fn get_secret(conn: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    get(conn, key)?
        .map(|sealed| crypto::unprotect(&sealed))
        .transpose()
}

/// Stores `value` encrypted.
pub fn put_secret(conn: &Connection, key: &str, value: &[u8]) -> Result<()> {
    put(conn, key, &crypto::protect(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn secret_stored_encrypted() {
        let (_dir, conn) = db();
        let secret = b"noise key bytes";
        put_secret(&conn, "device", secret).unwrap();

        let raw: Vec<u8> = conn
            .query_row("SELECT value FROM kv WHERE key = 'device'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!raw.windows(secret.len()).any(|w| w == secret));
        assert_eq!(
            get_secret(&conn, "device").unwrap().as_deref(),
            Some(&secret[..])
        );
    }

    #[test]
    fn plain_values_can_be_replaced_and_removed() {
        let (_dir, conn) = db();
        assert_eq!(get(&conn, "theme").unwrap(), None);
        put(&conn, "theme", b"dark").unwrap();
        put(&conn, "theme", b"light").unwrap();
        assert_eq!(get(&conn, "theme").unwrap().as_deref(), Some(&b"light"[..]));
        remove(&conn, "theme").unwrap();
        assert_eq!(get(&conn, "theme").unwrap(), None);
    }
}
