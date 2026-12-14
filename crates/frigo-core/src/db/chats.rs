//! The chat list.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

use super::{contacts, messages};
use crate::model::{Chat, Jid};
use crate::{placeholder, unix_now};

/// Pinned chats first, then the newest. Chats where nothing was ever said are left out.
pub fn list(conn: &Connection) -> Result<Vec<Chat>> {
    list_at(conn, unix_now())
}

/// The message pinned at the top of a chat, if its time hasn't run out.
pub fn pinned_message(conn: &Connection, chat: &Jid, now: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT pinned_message FROM chats WHERE jid = ?1 AND pinned_until > ?2",
            (&chat.0, now),
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

pub fn pin_message(conn: &Connection, chat: &Jid, id: &str, until: i64) -> Result<()> {
    ensure(conn, chat)?;
    conn.execute(
        "UPDATE chats SET pinned_message = ?2, pinned_until = ?3 WHERE jid = ?1",
        (&chat.0, id, until),
    )?;
    Ok(())
}

/// Takes it away only if it is the one pinned: another may have been pinned since.
pub fn unpin_message(conn: &Connection, chat: &Jid, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE chats SET pinned_message = NULL, pinned_until = 0 WHERE jid = ?1 AND pinned_message = ?2",
        (&chat.0, id),
    )?;
    Ok(())
}

pub(crate) fn list_at(conn: &Connection, now: i64) -> Result<Vec<Chat>> {
    let mut chats = conn
        .prepare_cached(
            "SELECT jid, is_group, unread, last_ts, last_preview, muted_until > ?1,
                 pinned_ts > 0, archived, left_group
             FROM chats WHERE last_ts > 0 ORDER BY pinned_ts DESC, last_ts DESC, jid",
        )?
        .query_map([now], |r| {
            Ok(Chat {
                jid: Jid(r.get(0)?),
                name: String::new(),
                is_group: r.get(1)?,
                unread: r.get(2)?,
                last_ts: r.get(3)?,
                last_preview: r.get(4)?,
                muted: r.get(5)?,
                pinned: r.get(6)?,
                archived: r.get(7)?,
                left: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for chat in &mut chats {
        chat.name = contacts::display_name(conn, &chat.jid)?;
        chat.last_preview = contacts::name_mentions(conn, &chat.last_preview);
    }
    Ok(chats)
}

/// Takes over what the phone knows about a chat. Its preview comes from the messages.
pub fn upsert(conn: &Connection, chat: &Chat) -> Result<()> {
    ensure(conn, &chat.jid)?;
    // The phone sends its history in parts, all with the unread count from when it was linked, so a later
    // part must neither bring back messages read since nor hide newer ones.
    conn.prepare_cached(
        "UPDATE chats SET
             name = CASE WHEN ?2 = '' THEN name ELSE ?2 END,
             unread = CASE WHEN ?4 > read_ts THEN max(unread, ?3) ELSE unread END,
             last_ts = max(last_ts, ?4)
         WHERE jid = ?1",
    )?
    .execute((&chat.jid.0, &chat.name, chat.unread, chat.last_ts))?;
    Ok(())
}

/// `at` is when the chat was pinned; `None` unpins it.
pub fn set_pinned(conn: &Connection, chat: &Jid, at: Option<i64>) -> Result<()> {
    ensure(conn, chat)?;
    conn.execute(
        "UPDATE chats SET pinned_ts = ?2 WHERE jid = ?1",
        (&chat.0, at.unwrap_or(0)),
    )?;
    Ok(())
}

/// WhatsApp unpins a chat when it is archived.
pub fn set_archived(conn: &Connection, chat: &Jid, archived: bool) -> Result<()> {
    ensure(conn, chat)?;
    conn.execute(
        "UPDATE chats SET archived = ?2, pinned_ts = iif(?2, 0, pinned_ts) WHERE jid = ?1",
        (&chat.0, archived),
    )?;
    Ok(())
}

pub fn set_left(conn: &Connection, group: &Jid, left: bool) -> Result<()> {
    conn.execute(
        "UPDATE chats SET left_group = ?2 WHERE jid = ?1",
        (&group.0, left),
    )?;
    Ok(())
}

/// Notes which groups the user is still in. Returns the ones that changed.
pub fn set_memberships(conn: &Connection, groups: &[Jid]) -> Result<Vec<Jid>> {
    let mut query = conn.prepare("SELECT jid, left_group FROM chats WHERE is_group")?;
    let known = query
        .query_map([], |r| Ok((Jid(r.get(0)?), r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(Jid, bool)>>>()?;
    let mut changed = Vec::new();
    for (group, left) in known {
        if groups.contains(&group) == left {
            set_left(conn, &group, !left)?;
            changed.push(group);
        }
    }
    Ok(changed)
}

pub fn set_muted(conn: &Connection, chat: &Jid, until: i64) -> Result<()> {
    ensure(conn, chat)?;
    conn.execute(
        "UPDATE chats SET muted_until = ?2 WHERE jid = ?1",
        (&chat.0, until),
    )?;
    Ok(())
}

/// Counts messages up to `up_to_ts` as read. Returns whether the unread count changed.
pub fn mark_read(conn: &Connection, chat: &Jid, up_to_ts: i64) -> Result<bool> {
    ensure(conn, chat)?;
    let before = unread(conn, chat)?;
    conn.prepare_cached(
        "UPDATE chats SET
             read_ts = max(read_ts, ?2),
             unread = min(unread, (SELECT count(*) FROM messages
                                   WHERE chat = ?1 AND ts > ?2 AND NOT from_me))
         WHERE jid = ?1",
    )?
    .execute((&chat.0, up_to_ts))?;
    Ok(unread(conn, chat)? != before)
}

/// Marks everything in the chat as read. Returns the ids of the messages that were not.
pub fn read_all(conn: &Connection, chat: &Jid) -> Result<Vec<String>> {
    ensure(conn, chat)?;
    let ids = messages::newest_incoming(conn, chat, unread(conn, chat)?)?;
    let newest = messages::newest(conn, chat)?.map_or(0, |(ts, ..)| ts);
    mark_read(conn, chat, newest)?;
    Ok(ids)
}

pub(crate) fn add_unread(conn: &Connection, chat: &Jid) -> Result<()> {
    conn.prepare_cached("UPDATE chats SET unread = unread + 1 WHERE jid = ?1")?
        .execute([&chat.0])?;
    Ok(())
}

/// Brings the time and preview up to date with the newest message.
pub(crate) fn refresh_last(conn: &Connection, chat: &Jid) -> Result<()> {
    ensure(conn, chat)?;
    if let Some((ts, kind, text)) = messages::newest(conn, chat)? {
        conn.prepare_cached(
            "UPDATE chats SET last_ts = max(last_ts, ?2), last_preview = ?3 WHERE jid = ?1",
        )?
        .execute((&chat.0, ts, placeholder::preview(&kind, text.as_deref())))?;
    }
    Ok(())
}

pub(crate) struct Attention {
    pub read_ts: i64,
    pub archived: bool,
    pub muted_until: i64,
}

pub(crate) fn attention(conn: &Connection, chat: &Jid) -> Result<Attention> {
    let found = conn
        .prepare_cached("SELECT read_ts, muted_until, archived FROM chats WHERE jid = ?1")?
        .query_row([&chat.0], |r| {
            Ok(Attention {
                read_ts: r.get(0)?,
                muted_until: r.get(1)?,
                archived: r.get(2)?,
            })
        })
        .optional()?;
    Ok(found.unwrap_or(Attention {
        read_ts: 0,
        muted_until: 0,
        archived: false,
    }))
}

fn unread(conn: &Connection, chat: &Jid) -> Result<u32> {
    Ok(conn
        .prepare_cached("SELECT unread FROM chats WHERE jid = ?1")?
        .query_row([&chat.0], |r| r.get(0))?)
}

fn ensure(conn: &Connection, chat: &Jid) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO chats (jid, name, is_group) VALUES (?1, '', ?2) ON CONFLICT DO NOTHING",
    )?
    .execute((&chat.0, chat.is_group()))?;
    Ok(())
}

/// A chat with unread messages.
#[derive(Debug, Clone, PartialEq)]
pub struct Unread {
    pub chat: Jid,
    /// Muted or archived: not worth calling the user.
    pub quiet: bool,
}

pub fn all_unread(conn: &Connection) -> Result<Vec<Unread>> {
    let chats = conn
        .prepare_cached(
            "SELECT jid, archived OR muted_until > ?1 FROM chats WHERE unread > 0 AND last_ts > 0",
        )?
        .query_map([unix_now()], |r| {
            Ok(Unread {
                chat: Jid(r.get(0)?),
                quiet: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(chats)
}
