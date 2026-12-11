//! Where profile pictures are kept.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::model::Jid;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Known {
    pub picture_id: Option<String>,
    pub path: Option<String>,
    /// When WhatsApp was last asked.
    pub checked_ts: i64,
}

pub fn get(conn: &Connection, jid: &Jid) -> Result<Option<Known>> {
    Ok(conn
        .prepare_cached("SELECT picture_id, path, checked_ts FROM pictures WHERE jid = ?1")?
        .query_row([&jid.0], |r| {
            Ok(Known {
                picture_id: r.get(0)?,
                path: r.get(1)?,
                checked_ts: r.get(2)?,
            })
        })
        .optional()?)
}

pub fn put(conn: &Connection, jid: &Jid, known: &Known) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO pictures (jid, picture_id, path, checked_ts) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute((&jid.0, &known.picture_id, &known.path, known.checked_ts))?;
    Ok(())
}

/// Makes the next look at this picture ask WhatsApp.
pub(crate) fn expire(conn: &Connection, jid: &Jid) -> Result<()> {
    conn.execute(
        "UPDATE pictures SET checked_ts = 0 WHERE jid = ?1",
        [&jid.0],
    )?;
    Ok(())
}
