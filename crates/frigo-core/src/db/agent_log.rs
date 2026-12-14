//! What the assistant did, for the user to look at and for the limits.

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::model::Jid;

const KEPT_SECS: i64 = 90 * 24 * 3600;
/// The results of a send that reached nobody.
pub const NOT_SENT: &str = "not sent";
pub const REFUSED: &str = "refused by the user";
/// It may have reached them.
pub const NOT_CONFIRMED: &str = "not confirmed";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub ts: i64,
    pub caller: String,
    pub action: String,
    pub chat: Option<Jid>,
    pub detail: String,
    pub result: String,
}

/// Returns the number of the entry.
pub fn add(conn: &Connection, entry: &Entry) -> Result<i64> {
    conn.prepare_cached(
        "INSERT INTO agent_log (ts, caller, action, chat, detail, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute((
        entry.ts,
        &entry.caller,
        &entry.action,
        entry.chat.as_ref().map(|c| &c.0),
        &entry.detail,
        &entry.result,
    ))?;
    let number = conn.last_insert_rowid();
    conn.prepare_cached("DELETE FROM agent_log WHERE ts < ?1")?
        .execute([entry.ts - KEPT_SECS])?;
    Ok(number)
}

pub fn set_result(conn: &Connection, number: i64, result: &str) -> Result<()> {
    conn.execute(
        "UPDATE agent_log SET result = ?2 WHERE id = ?1",
        (number, result),
    )?;
    Ok(())
}

pub fn newest(conn: &Connection, limit: u32) -> Result<Vec<Entry>> {
    Ok(conn
        .prepare_cached(
            "SELECT ts, caller, action, chat, detail, result FROM agent_log ORDER BY id DESC LIMIT ?1",
        )?
        .query_map([limit], |r| {
            Ok(Entry {
                ts: r.get(0)?,
                caller: r.get(1)?,
                action: r.get(2)?,
                chat: r.get::<_, Option<String>>(3)?.map(Jid),
                detail: r.get(4)?,
                result: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// How many sends may have reached somebody since a time, leaving out the user's own chat.
pub fn sends_since(conn: &Connection, ts: i64, own: Option<&Jid>) -> Result<u32> {
    Ok(conn.query_row(
        "SELECT count(*) FROM agent_log
         WHERE ts >= ?1 AND action IN ('send', 'forward', 'poll') AND chat IS NOT ?2 AND result NOT IN (?3, ?4)",
        (ts, own.map(|o| &o.0), NOT_SENT, REFUSED),
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ts: i64, chat: &str, result: &str) -> Entry {
        Entry {
            ts,
            caller: "pc".into(),
            action: "send".into(),
            chat: Some(Jid(chat.into())),
            detail: "text".into(),
            result: result.into(),
        }
    }

    #[test]
    fn the_newest_come_first_and_old_ones_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        let now = 100 * 24 * 3600;
        for ts in [0, now - 1, now] {
            add(&conn, &entry(ts, "a", "sent")).unwrap();
        }
        assert_eq!(
            newest(&conn, 10).unwrap(),
            [entry(now, "a", "sent"), entry(now - 1, "a", "sent")]
        );
        assert_eq!(newest(&conn, 1).unwrap().len(), 1);
    }

    #[test]
    fn only_sends_that_may_have_reached_somebody_count() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        for (ts, chat, result) in [
            (5, "a", "sent"),
            (10, "a", "sent"),
            (11, "a", "not confirmed"),
            (12, "a", NOT_SENT),
            (13, "a", REFUSED),
            (14, "me", "sent"),
        ] {
            add(&conn, &entry(ts, chat, result)).unwrap();
        }
        let me = Jid("me".into());
        assert_eq!(sends_since(&conn, 10, Some(&me)).unwrap(), 2);
        assert_eq!(sends_since(&conn, 10, None).unwrap(), 3);
    }
}
