//! The user's favourite and recent stickers.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sticker {
    /// Base64 SHA-256 of the file.
    pub hash: String,
    pub favorite: bool,
    /// Unix seconds; 0 if never.
    pub last_used: i64,
    pub local_path: Option<String>,
}

/// Favourites first, then the most recently used.
pub fn list(conn: &Connection) -> Result<Vec<Sticker>> {
    let stickers = conn
        .prepare_cached(
            "SELECT hash, favorite, last_used, local_path FROM stickers
             WHERE favorite OR last_used > 0 ORDER BY favorite DESC, last_used DESC, hash",
        )?
        .query_map([], |r| {
            Ok(Sticker {
                hash: r.get(0)?,
                favorite: r.get(1)?,
                last_used: r.get(2)?,
                local_path: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(stickers)
}

/// Where the file is, if it was ever downloaded. Fails if there is no such sticker.
pub fn path(conn: &Connection, hash: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT local_path FROM stickers WHERE hash = ?1",
        [hash],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| anyhow::anyhow!("no such sticker"))
}

pub fn set_path(conn: &Connection, hash: &str, path: &str) -> Result<()> {
    conn.execute(
        "UPDATE stickers SET local_path = ?2 WHERE hash = ?1",
        (hash, path),
    )?;
    Ok(())
}

pub fn used(conn: &Connection, hash: &str, ts: i64) -> Result<()> {
    conn.execute(
        "UPDATE stickers SET last_used = max(last_used, ?2) WHERE hash = ?1",
        (hash, ts),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favourites_first_then_recent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        for (hash, favorite, last_used) in [
            ("old", 0, 5),
            ("favourite", 1, 0),
            ("new", 0, 9),
            ("used favourite", 1, 3),
            ("no longer a favourite", 0, 0),
        ] {
            conn.execute(
                "INSERT INTO stickers (hash, payload, favorite, last_used) VALUES (?1, x'00', ?2, ?3)",
                (hash, favorite, last_used),
            )
            .unwrap();
        }
        let hashes = || -> Vec<String> {
            let all = list(&conn).unwrap();
            all.into_iter().map(|s| s.hash).collect()
        };
        assert_eq!(hashes(), ["used favourite", "favourite", "new", "old"]);
        used(&conn, "old", 20).unwrap();
        assert_eq!(hashes(), ["used favourite", "favourite", "old", "new"]);
    }
}
