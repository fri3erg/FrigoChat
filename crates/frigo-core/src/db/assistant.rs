//! The own-chat messages the assistant used: requests, answers inside a conversation and confirmations. The to-do
//! check leaves them out.

use std::collections::HashSet;

use anyhow::Result;
use rusqlite::Connection;

use crate::model::Jid;

pub fn mark(conn: &Connection, chat: &Jid, id: &str, role: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR IGNORE INTO assistant_messages (chat, id, role) VALUES (?1, ?2, ?3)",
    )?
    .execute((&chat.0, id, role))?;
    Ok(())
}

/// The ids used in a chat.
pub fn used(conn: &Connection, chat: &Jid) -> Result<HashSet<String>> {
    Ok(conn
        .prepare_cached("SELECT id FROM assistant_messages WHERE chat = ?1")?
        .query_map([&chat.0], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_ones_are_used() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        let me = Jid("me@s.whatsapp.net".into());
        mark(&conn, &me, "1", "request").unwrap();
        mark(&conn, &me, "1", "answer").unwrap();
        assert_eq!(used(&conn, &me).unwrap(), HashSet::from(["1".to_string()]));
    }
}
