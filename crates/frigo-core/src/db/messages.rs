//! Messages and their reactions.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;

use crate::model::{Ack, Jid, MediaRef, MediaState, Message, MessageKind, Origin, UNDECRYPTABLE};

const COLUMNS: &str = "id, chat, sender, from_me, ts, kind, text, quoted_id, \
                       media_mime, media_size, media_path, media_state, status, edited, forwarded, origin";

#[derive(Debug, PartialEq)]
pub enum Stored {
    New,
    /// The readable message took the place of one that could not be decrypted.
    Replaced,
    StatusRaised,
    Unchanged,
}

/// Storing the same message again changes nothing, except that its status can advance.
pub fn store(conn: &Connection, msg: &Message) -> Result<Stored> {
    let Some(old) = get(conn, &msg.chat, &msg.id)? else {
        write(conn, msg)?;
        return Ok(Stored::New);
    };
    // Senders choose the ids of their messages, so it may be somebody else's.
    let same_sender = old.from_me == msg.from_me && old.sender.may_be(&msg.sender);
    if is_undecryptable(&old) && !is_undecryptable(msg) && same_sender {
        write(conn, msg)?;
        return Ok(Stored::Replaced);
    }
    Ok(if raise_status(conn, &msg.chat, &msg.id, msg.status)? {
        Stored::StatusRaised
    } else {
        Stored::Unchanged
    })
}

fn is_undecryptable(msg: &Message) -> bool {
    matches!(&msg.kind, MessageKind::Unsupported { type_name } if type_name == UNDECRYPTABLE)
}

fn write(conn: &Connection, msg: &Message) -> Result<()> {
    let media = msg.media.as_ref();
    conn.prepare_cached(&format!(
        "INSERT INTO messages ({COLUMNS})
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT (chat, id) DO UPDATE SET
             sender = excluded.sender, kind = excluded.kind, text = excluded.text,
             quoted_id = excluded.quoted_id, media_mime = excluded.media_mime,
             media_size = excluded.media_size, media_path = excluded.media_path,
             media_state = excluded.media_state, status = max(status, excluded.status),
             origin = coalesce(excluded.origin, origin)"
    ))?
    .execute(params![
        msg.id,
        msg.chat.0,
        msg.sender.0,
        msg.from_me,
        msg.ts,
        serde_json::to_string(&msg.kind)?,
        msg.text,
        msg.quoted_id,
        media.map(|m| &m.mime),
        media.map(|m| m.size as i64),
        media.and_then(|m| m.local_path.as_ref()),
        media.map(|m| state_name(m.state)),
        msg.status as i64,
        msg.edited,
        msg.forwarded,
        msg.origin.map(|o| o.as_str()),
    ])?;
    Ok(())
}

/// Returns whether the status changed. It never goes back: confirmations can arrive out of order.
pub fn raise_status(conn: &Connection, chat: &Jid, id: &str, status: Ack) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "UPDATE messages SET status = ?3 WHERE chat = ?1 AND id = ?2 AND from_me AND status < ?3",
        )?
        .execute((&chat.0, id, status as i64))?;
    Ok(changed > 0)
}

/// Marks a message as not sent, unless WhatsApp has confirmed it after all.
pub fn set_failed(conn: &Connection, chat: &Jid, id: &str) -> Result<bool> {
    let changed = conn
        .prepare_cached(
            "UPDATE messages SET status = ?3 WHERE chat = ?1 AND id = ?2 AND status = ?4",
        )?
        .execute((&chat.0, id, Ack::Failed as i64, Ack::Pending as i64))?;
    Ok(changed > 0)
}

pub fn set_media(
    conn: &Connection,
    chat: &Jid,
    id: &str,
    state: MediaState,
    path: Option<&str>,
) -> Result<()> {
    conn.prepare_cached(
        "UPDATE messages SET media_state = ?3, media_path = ?4 WHERE chat = ?1 AND id = ?2",
    )?
    .execute((&chat.0, id, state_name(state), path))?;
    Ok(())
}

/// Changes the text of a message, if `by` wrote it: ids are chosen by senders. Returns whether it did.
pub fn edit(conn: &Connection, chat: &Jid, id: &str, by: &Jid, text: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE messages SET text = ?4, edited = 1
         WHERE chat = ?1 AND id = ?2 AND sender = ?3 AND text IS NOT ?4 AND kind <> ?5",
        (
            &chat.0,
            id,
            &by.0,
            text,
            serde_json::to_string(&MessageKind::Deleted)?,
        ),
    )?;
    Ok(changed > 0)
}

/// Empties a message, if `by` wrote it. Returns whether it did.
pub fn delete(conn: &Connection, chat: &Jid, id: &str, by: &Jid) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE messages SET kind = ?4, text = NULL, quoted_id = NULL, media_mime = NULL,
             media_size = NULL, media_path = NULL, media_state = NULL, edited = 0
         WHERE chat = ?1 AND id = ?2 AND sender = ?3 AND kind <> ?4",
        (
            &chat.0,
            id,
            &by.0,
            serde_json::to_string(&MessageKind::Deleted)?,
        ),
    )?;
    if changed > 0 {
        conn.execute(
            "DELETE FROM reactions WHERE chat = ?1 AND id = ?2",
            (&chat.0, id),
        )?;
        // It holds the key to download the file again.
        conn.execute(
            "UPDATE message_source SET payload = NULL WHERE chat = ?1 AND id = ?2",
            (&chat.0, id),
        )?;
    }
    Ok(changed > 0)
}

/// Corrects what was still going on when the app was last closed. Call once, at start.
pub fn recover(conn: &Connection) -> Result<()> {
    conn.execute(
        "UPDATE messages SET status = ?1 WHERE status = ?2",
        (Ack::Failed as i64, Ack::Pending as i64),
    )?;
    conn.execute(
        "UPDATE messages SET media_state = ?1 WHERE media_state = ?2",
        (
            state_name(MediaState::NotDownloaded),
            state_name(MediaState::Downloading),
        ),
    )?;
    Ok(())
}

/// Ids of the newest `count` messages from others.
pub(crate) fn newest_incoming(conn: &Connection, chat: &Jid, count: u32) -> Result<Vec<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT id FROM messages WHERE chat = ?1 AND NOT from_me
             ORDER BY ts DESC, rowid DESC LIMIT ?2",
        )?
        .query_map((&chat.0, count), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// An empty `emoji` removes the reaction. Returns whether anything changed.
pub fn react(conn: &Connection, chat: &Jid, id: &str, from: &Jid, emoji: &str) -> Result<bool> {
    let changed = if emoji.is_empty() {
        conn.prepare_cached("DELETE FROM reactions WHERE chat = ?1 AND id = ?2 AND sender = ?3")?
            .execute((&chat.0, id, &from.0))?
    } else {
        conn.prepare_cached(
            "INSERT INTO reactions (chat, id, sender, emoji) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (chat, id, sender) DO UPDATE SET emoji = excluded.emoji
             WHERE excluded.emoji <> emoji",
        )?
        .execute((&chat.0, id, &from.0, emoji))?
    };
    Ok(changed > 0)
}

pub fn get(conn: &Connection, chat: &Jid, id: &str) -> Result<Option<Message>> {
    let row = conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM messages WHERE chat = ?1 AND id = ?2"
        ))?
        .query_row((&chat.0, id), |r| Ok(read(r)))
        .optional()?;
    row.map(|msg| with_reactions(conn, msg?)).transpose()
}

/// The last `limit` messages, or the last ones before `before_ts`; oldest first. Returns a few more when
/// needed to keep messages of the same second together, so that going back never skips one.
pub fn page(
    conn: &Connection,
    chat: &Jid,
    before_ts: Option<i64>,
    limit: u32,
) -> Result<Vec<Message>> {
    let before = before_ts.unwrap_or(i64::MAX);
    conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM messages
         WHERE chat = ?1 AND ts < ?2 AND ts >= (
             SELECT min(ts) FROM (
                 SELECT ts FROM messages WHERE chat = ?1 AND ts < ?2 ORDER BY ts DESC LIMIT ?3))
         ORDER BY ts, rowid"
    ))?
    .query_map((&chat.0, before, limit), |r| Ok(read(r)))?
    .map(|msg| with_reactions(conn, msg??))
    .collect()
}

/// The first `limit` messages after a time; oldest first.
pub fn after(conn: &Connection, chat: &Jid, after_ts: i64, limit: u32) -> Result<Vec<Message>> {
    conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM messages WHERE chat = ?1 AND ts > ?2 ORDER BY ts, rowid LIMIT ?3"
    ))?
    .query_map((&chat.0, after_ts, limit), |r| Ok(read(r)))?
    .map(|msg| with_reactions(conn, msg??))
    .collect()
}

/// The time of the oldest message that has its origin noted: from then on, every message of the user's gets one.
pub fn origins_from(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .prepare_cached("SELECT min(ts) FROM messages WHERE origin IS NOT NULL")?
        .query_row([], |r| r.get(0))?)
}

/// The row number of the last message stored in a chat, 0 without any.
pub fn last_row(conn: &Connection, chat: &Jid) -> Result<i64> {
    Ok(conn
        .prepare_cached("SELECT coalesce(max(rowid), 0) FROM messages WHERE chat = ?1")?
        .query_row([&chat.0], |r| r.get(0))?)
}

/// The messages stored after a row, written after a time `place = (time, row)`, with their row number; in the order
/// they were stored.
pub fn after_place(
    conn: &Connection,
    chat: &Jid,
    place: (i64, i64),
    limit: u32,
) -> Result<Vec<(i64, Message)>> {
    conn.prepare_cached(&format!(
        "SELECT rowid, {COLUMNS} FROM messages WHERE chat = ?1 AND ts > ?2 AND rowid > ?3
         ORDER BY rowid LIMIT ?4"
    ))?
    .query_map((&chat.0, place.0, place.1, limit), |r| {
        Ok((r.get::<_, i64>(0)?, read(r)))
    })?
    .map(|row| {
        let (number, msg) = row?;
        Ok((number, with_reactions(conn, msg?)?))
    })
    .collect()
}

/// What the media gallery of a chat shows.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gallery {
    /// Photos and videos.
    Pictures,
    Files,
}

/// Every photo and video, or every file, of a chat. Newest first.
pub fn gallery(conn: &Connection, chat: &Jid, gallery: Gallery) -> Result<Vec<Message>> {
    let kinds = match gallery {
        Gallery::Pictures => ["image", "video"],
        Gallery::Files => ["document", "document"],
    };
    conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM messages
         WHERE chat = ?1 AND media_mime IS NOT NULL AND json_extract(kind, '$.type') IN (?2, ?3)
         ORDER BY ts DESC, rowid DESC"
    ))?
    .query_map((&chat.0, kinds[0], kinds[1]), |r| Ok(read(r)))?
    .map(|msg| msg?)
    .collect()
}

/// Time, kind and text of the newest message.
pub(crate) fn newest(
    conn: &Connection,
    chat: &Jid,
) -> Result<Option<(i64, MessageKind, Option<String>)>> {
    let found: Option<(i64, String, Option<String>)> = conn
        .prepare_cached(
            "SELECT ts, kind, text FROM messages WHERE chat = ?1 ORDER BY ts DESC, rowid DESC LIMIT 1",
        )?
        .query_row([&chat.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    found
        .map(|(ts, kind, text)| Ok((ts, serde_json::from_str(&kind)?, text)))
        .transpose()
}

fn read(r: &Row) -> Result<Message> {
    let media = match r.get("media_mime")? {
        None => None,
        Some(mime) => Some(MediaRef {
            mime,
            size: r.get::<_, i64>("media_size")? as u64,
            local_path: r.get("media_path")?,
            state: parse_state(&r.get::<_, String>("media_state")?)?,
        }),
    };
    Ok(Message {
        id: r.get("id")?,
        chat: Jid(r.get("chat")?),
        sender: Jid(r.get("sender")?),
        from_me: r.get("from_me")?,
        ts: r.get("ts")?,
        kind: serde_json::from_str(&r.get::<_, String>("kind")?).context("message kind")?,
        text: r.get("text")?,
        quoted_id: r.get("quoted_id")?,
        media,
        status: parse_status(r.get("status")?)?,
        reactions: Vec::new(),
        edited: r.get("edited")?,
        forwarded: r.get("forwarded")?,
        origin: r
            .get::<_, Option<String>>("origin")?
            .as_deref()
            .and_then(Origin::parse),
    })
}

fn with_reactions(conn: &Connection, mut msg: Message) -> Result<Message> {
    msg.reactions = conn
        .prepare_cached(
            "SELECT sender, emoji FROM reactions WHERE chat = ?1 AND id = ?2 ORDER BY sender",
        )?
        .query_map((&msg.chat.0, &msg.id), |r| Ok((Jid(r.get(0)?), r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(msg)
}

fn parse_status(n: i64) -> Result<Ack> {
    [
        Ack::Failed,
        Ack::Pending,
        Ack::Sent,
        Ack::Delivered,
        Ack::Read,
    ]
    .into_iter()
    .find(|a| *a as i64 == n)
    .with_context(|| format!("unknown message status {n}"))
}

fn state_name(state: MediaState) -> &'static str {
    match state {
        MediaState::NotDownloaded => "not_downloaded",
        MediaState::Downloading => "downloading",
        MediaState::Ready => "ready",
        MediaState::Failed => "failed",
    }
}

fn parse_state(name: &str) -> Result<MediaState> {
    Ok(match name {
        "not_downloaded" => MediaState::NotDownloaded,
        "downloading" => MediaState::Downloading,
        "ready" => MediaState::Ready,
        "failed" => MediaState::Failed,
        _ => bail!("unknown media state {name}"),
    })
}
