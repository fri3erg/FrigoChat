//! The emojis the user picked last.

use anyhow::Result;
use rusqlite::Connection;

use super::kv;

const KEY: &str = "ui.emoji_recents";
const KEPT: usize = 27;

/// Newest first.
pub fn recents(conn: &Connection) -> Result<Vec<String>> {
    let stored = kv::get(conn, KEY)?;
    Ok(stored
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default())
}

pub fn used(conn: &Connection, emoji: &str) -> Result<()> {
    let mut all = recents(conn)?;
    all.retain(|e| e != emoji);
    all.insert(0, emoji.into());
    all.truncate(KEPT);
    kv::put(conn, KEY, &serde_json::to_vec(&all)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_recents_have_no_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        assert!(recents(&conn).unwrap().is_empty());
        for emoji in ["😂", "🙏", "😂"] {
            used(&conn, emoji).unwrap();
        }
        assert_eq!(recents(&conn).unwrap(), ["😂", "🙏"]);
        for i in 0..40 {
            used(&conn, &i.to_string()).unwrap();
        }
        let all = recents(&conn).unwrap();
        assert_eq!((all.len(), all[0].as_str()), (KEPT, "39"));
    }
}
