//! Names of people and groups.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use crate::mentions;
use crate::model::Jid;

/// Returns whether the stored name changed. A `saved` name is never replaced by one that isn't.
pub fn put(conn: &Connection, jid: &Jid, name: &str, saved: bool) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "INSERT INTO contacts (jid, name, saved) VALUES (?1, ?2, ?3)
             ON CONFLICT (jid) DO UPDATE SET name = excluded.name, saved = excluded.saved
             WHERE excluded.saved >= saved AND (excluded.name <> name OR excluded.saved > saved)",
        )?
        .execute((&jid.0, name, saved))?;
    Ok(changed > 0)
}

/// The name to show for a person or group; the phone number when there is none. A name that people chose for
/// themselves starts with `~`, because anybody can call themselves anything.
pub fn display_name(conn: &Connection, jid: &Jid) -> Result<String> {
    Ok(known_name(conn, jid)?.unwrap_or_else(|| fallback_name(jid)))
}

/// Shows the people mentioned in a text by name.
pub fn name_mentions(conn: &Connection, text: &str) -> String {
    mentions::replace(text, |number| {
        ["s.whatsapp.net", "lid"].iter().find_map(|server| {
            known_name(conn, &Jid(format!("{number}@{server}")))
                .ok()
                .flatten()
        })
    })
}

/// The name the user saved for somebody in their address book, if they did.
pub fn saved_name(conn: &Connection, jid: &Jid) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT name FROM contacts WHERE jid = ?1 AND saved")?
        .query_row([&jid.0], |r| r.get(0))
        .optional()?)
}

fn known_name(conn: &Connection, jid: &Jid) -> Result<Option<String>> {
    let found: Option<Option<String>> = conn
        .prepare_cached(
            "SELECT coalesce(
                 (SELECT name FROM contacts WHERE jid = ?1 AND saved),
                 (SELECT nullif(name, '') FROM chats WHERE jid = ?1),
                 (SELECT '~' || name FROM contacts WHERE jid = ?1))",
        )?
        .query_row([&jid.0], |r| r.get(0))
        .optional()?;
    Ok(found.flatten())
}

fn fallback_name(jid: &Jid) -> String {
    match jid.0.split_once('@') {
        Some((number, "s.whatsapp.net")) => format!("+{number}"),
        Some((_, "g.us")) => "Group".into(),
        Some((_, "broadcast")) => "Broadcast list".into(),
        _ => "Unknown".into(),
    }
}
