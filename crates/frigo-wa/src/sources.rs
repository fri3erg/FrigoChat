//! The `message_source` table.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use base64::prelude::*;
use frigo_core::model::{Jid, MessageKind};
use frigo_core::{crypto, placeholder};
use rusqlite::{Connection, OptionalExtension};
use whatsapp_rust::prelude::MessageExt;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::message::StickerMessage;

use crate::convert::{Source, StickerSource};
use crate::map;

pub fn put_all(db: &mut Connection, sources: &[Source]) -> Result<()> {
    let tx = db.transaction()?;
    {
        // A message that could not be read at first may arrive again. Nothing else is replaced: senders choose
        // the ids of their messages, so one could take the place of somebody else's.
        let mut known =
            tx.prepare_cached("SELECT raw_sender FROM message_source WHERE chat = ?1 AND id = ?2")?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO message_source (chat, id, raw_chat, raw_sender, from_me, payload)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (chat, id) DO UPDATE SET payload = excluded.payload
                 WHERE payload IS NULL AND from_me = excluded.from_me AND ?7
                     AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.chat = excluded.chat
                         AND m.id = excluded.id AND json_extract(m.kind, '$.type') = 'deleted')",
        )?;
        for s in sources {
            let payload = s.payload.as_deref().map(crypto::protect).transpose()?;
            let sender: Option<String> = known
                .query_row((&s.chat.0, &s.id), |r| r.get(0))
                .optional()?;
            let same_sender = sender.is_none_or(|old| Jid(old).may_be(&Jid(s.raw_sender.clone())));
            insert.execute((
                &s.chat.0,
                &s.id,
                &s.raw_chat,
                &s.raw_sender,
                s.from_me,
                payload,
                same_sender,
            ))?;
        }
    }
    Ok(tx.commit()?)
}

pub fn put_stickers(db: &mut Connection, stickers: &[StickerSource]) -> Result<()> {
    let tx = db.transaction()?;
    for s in stickers {
        tx.prepare_cached(
            "INSERT INTO stickers (hash, payload, favorite, last_used) VALUES (?1, ?2, coalesce(?3, 0), ?4)
             ON CONFLICT (hash) DO UPDATE SET
                 payload = excluded.payload,
                 favorite = coalesce(?3, favorite),
                 last_used = max(last_used, excluded.last_used)",
        )?
        .execute((&s.hash, crypto::protect(&s.payload)?, s.favorite, s.last_used))?;
    }
    Ok(tx.commit()?)
}

/// For each of the user's stickers, every way to download it: as WhatsApp listed it, or from a message with the
/// same sticker, newest first. The listed links are often old.
pub fn available_stickers(
    db: &Connection,
    now: i64,
) -> Result<HashMap<String, Vec<StickerMessage>>> {
    let decode = |payload: Vec<u8>| -> Result<wa::Message> {
        Ok(whatsapp_rust::waproto::codec::message_decode(
            &crypto::unprotect(&payload)?,
        )?)
    };
    // The user's own entry, and the ways found so far.
    let mut found: HashMap<String, (Option<StickerMessage>, Vec<StickerMessage>)> = HashMap::new();
    let mut listed = db.prepare("SELECT hash, payload FROM stickers")?;
    for row in listed.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (hash, payload) = row?;
        let message = decode(payload)?;
        let ways = map::available_sticker(&message, now).map(map::unchecked);
        let own = map::sticker(message.get_base_message()).cloned();
        found.insert(hash, (own, ways.into_iter().collect()));
    }
    let mut sent = db.prepare(
        "SELECT s.payload, s.from_me FROM messages m
         JOIN message_source s ON s.chat = m.chat AND s.id = m.id
         WHERE m.kind = ?1 AND s.payload IS NOT NULL ORDER BY m.ts DESC",
    )?;
    let kind = serde_json::to_string(&MessageKind::Sticker)?;
    for row in sent.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (payload, from_me): (_, bool) = row?;
        let message = decode(payload)?;
        let Some(sticker) = map::available_sticker(&message, now) else {
            continue;
        };
        let hash = sticker
            .file_sha256
            .as_ref()
            .map(|h| BASE64_STANDARD.encode(h));
        let Some((own, ways)) = hash.and_then(|hash| found.get_mut(&hash)) else {
            continue;
        };
        let same_file = own.as_ref().is_some_and(|own| {
            own.media_key == sticker.media_key && own.file_enc_sha256 == sticker.file_enc_sha256
        });
        // Anybody can send a picture that claims to be one of the user's stickers, so from others the
        // picture itself must match.
        ways.push(if from_me || same_file {
            map::unchecked(sticker)
        } else {
            sticker.clone()
        });
    }
    Ok(found
        .into_iter()
        .map(|(hash, (_, ways))| (hash, ways))
        .filter(|(_, ways)| !ways.is_empty())
        .collect())
}

/// The newest message of a chat and its time, without its content.
pub fn newest(db: &Connection, chat: &Jid) -> Result<Option<(Source, i64)>> {
    Ok(db
        .query_row(
            "SELECT s.id, s.raw_chat, s.raw_sender, s.from_me, m.ts
             FROM messages m JOIN message_source s ON s.chat = m.chat AND s.id = m.id
             WHERE m.chat = ?1 ORDER BY m.ts DESC, m.rowid DESC LIMIT 1",
            [&chat.0],
            |r| {
                let source = Source {
                    chat: chat.clone(),
                    id: r.get(0)?,
                    raw_chat: r.get(1)?,
                    raw_sender: r.get(2)?,
                    from_me: r.get(3)?,
                    payload: None,
                };
                Ok((source, r.get(4)?))
            },
        )
        .optional()?)
}

pub fn get(db: &Connection, chat: &Jid, id: &str) -> Result<Option<Source>> {
    let found = db
        .query_row(
            "SELECT raw_chat, raw_sender, from_me, payload FROM message_source WHERE chat = ?1 AND id = ?2",
            (&chat.0, id),
            |r| {
                Ok(Source {
                    chat: chat.clone(),
                    id: id.into(),
                    raw_chat: r.get(0)?,
                    raw_sender: r.get(1)?,
                    from_me: r.get(2)?,
                    payload: r.get(3)?,
                })
            },
        )
        .optional()?;
    let Some(mut source) = found else {
        return Ok(None);
    };
    source.payload = source
        .payload
        .as_deref()
        .map(crypto::unprotect)
        .transpose()?;
    Ok(Some(source))
}

/// What the app shows for a message, used to quote one that has no stored payload.
pub fn shown_text(db: &Connection, chat: &Jid, id: &str) -> Result<String> {
    let found: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT kind, text FROM messages WHERE chat = ?1 AND id = ?2",
            (&chat.0, id),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, text)) = found else {
        return Ok(String::new());
    };
    let kind: MessageKind = serde_json::from_str(&kind)?;
    Ok(placeholder::display_text(&kind, text.as_deref()))
}

/// Messages that one read receipt can cover.
#[derive(Debug, PartialEq)]
pub struct ReadBatch {
    pub raw_chat: String,
    /// Required in groups only.
    pub raw_sender: Option<String>,
    pub ids: Vec<String>,
}

/// Groups `ids` into receipts, leaving out the user's own messages and unknown ones.
pub fn read_batches(db: &Connection, chat: &Jid, ids: &[String]) -> Result<Vec<ReadBatch>> {
    let mut batches: BTreeMap<(String, Option<String>), Vec<String>> = BTreeMap::new();
    let mut find = db.prepare_cached(
        "SELECT raw_chat, raw_sender FROM message_source WHERE chat = ?1 AND id = ?2 AND NOT from_me",
    )?;
    for id in ids {
        let found: Option<(String, String)> = find
            .query_row((&chat.0, id), |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((raw_chat, raw_sender)) = found {
            let shared = chat.is_group() || raw_chat.ends_with("@broadcast");
            let sender = shared.then_some(raw_sender);
            batches
                .entry((raw_chat, sender))
                .or_default()
                .push(id.clone());
        }
    }
    Ok(batches
        .into_iter()
        .map(|((raw_chat, raw_sender), ids)| ReadBatch {
            raw_chat,
            raw_sender,
            ids,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(chat: &str, id: &str, sender: &str, from_me: bool, payload: Option<&[u8]>) -> Source {
        Source {
            chat: Jid(chat.into()),
            id: id.into(),
            raw_chat: format!("raw-{chat}"),
            raw_sender: sender.into(),
            from_me,
            payload: payload.map(<[u8]>::to_vec),
        }
    }

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let db = frigo_core::db::open(&dir.path().join("t.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn media_keys_are_stored_encrypted() {
        let (_dir, mut db) = db();
        let photo = source("a", "1", "a", false, Some(b"MEDIA-KEY"));
        put_all(&mut db, std::slice::from_ref(&photo)).unwrap();

        let raw: Vec<u8> = db
            .query_row("SELECT payload FROM message_source", [], |r| r.get(0))
            .unwrap();
        assert!(!raw.windows(9).any(|w| w == b"MEDIA-KEY"));
        assert_eq!(get(&db, &photo.chat, "1").unwrap(), Some(photo));
    }

    #[test]
    fn a_message_readable_on_the_second_try_gains_its_media() {
        let (_dir, mut db) = db();
        let chat = Jid("a".into());
        put_all(&mut db, &[source("a", "1", "a", false, None)]).unwrap();
        put_all(&mut db, &[source("a", "1", "a", false, Some(b"x"))]).unwrap();
        put_all(&mut db, &[source("a", "1", "a", false, None)]).unwrap();
        assert_eq!(
            get(&db, &chat, "1").unwrap().unwrap().payload.as_deref(),
            Some(&b"x"[..])
        );
    }

    #[test]
    fn using_a_favourite_sticker_keeps_it_a_favourite() {
        let (_dir, mut db) = db();
        let sticker = |favorite, last_used| StickerSource {
            hash: "h".into(),
            payload: b"KEY".to_vec(),
            favorite,
            last_used,
        };
        put_stickers(
            &mut db,
            &[sticker(Some(true), 0), sticker(None, 9), sticker(None, 5)],
        )
        .unwrap();
        let row = |db: &Connection| -> (bool, i64) {
            db.query_row("SELECT favorite, last_used FROM stickers", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
        };
        assert_eq!(row(&db), (true, 9));
        put_stickers(&mut db, &[sticker(Some(false), 0)]).unwrap();
        assert_eq!(row(&db), (false, 9));
    }

    #[test]
    fn read_receipts_are_split_by_sender_in_groups_only() {
        let (_dir, mut db) = db();
        let ids: Vec<String> = ["1", "2", "3", "unknown"].map(String::from).to_vec();
        for chat in ["g@g.us", "p@s.whatsapp.net"] {
            let rows = [
                source(chat, "1", "anna", false, None),
                source(chat, "2", "bea", false, None),
                source(chat, "3", "me", true, None),
            ];
            put_all(&mut db, &rows).unwrap();
        }
        let batch = |chat: &str, sender: Option<&str>, ids: &[&str]| ReadBatch {
            raw_chat: format!("raw-{chat}"),
            raw_sender: sender.map(Into::into),
            ids: ids.iter().map(|i| i.to_string()).collect(),
        };

        let group = read_batches(&db, &Jid("g@g.us".into()), &ids).unwrap();
        let person = read_batches(&db, &Jid("p@s.whatsapp.net".into()), &ids).unwrap();

        assert_eq!(
            group,
            vec![
                batch("g@g.us", Some("anna"), &["1"]),
                batch("g@g.us", Some("bea"), &["2"])
            ]
        );
        assert_eq!(person, vec![batch("p@s.whatsapp.net", None, &["1", "2"])]);
    }

    #[test]
    fn nobody_can_replace_what_is_known_of_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = frigo_core::db::open(&dir.path().join("t.db")).unwrap();
        let chat = Jid("391@s.whatsapp.net".into());
        let mut put_by = |sender: &str, id: &str, from_me, payload: Option<&[u8]>| {
            let source = Source {
                chat: chat.clone(),
                id: id.into(),
                raw_chat: chat.0.clone(),
                raw_sender: sender.into(),
                from_me,
                payload: payload.map(<[u8]>::to_vec),
            };
            put_all(&mut db, &[source]).unwrap();
            get(&db, &chat, id).unwrap().unwrap().payload
        };
        // Senders choose the ids of their messages.
        put_by("1@lid", "group", false, None);
        assert_eq!(put_by("2@lid", "group", false, Some(b"another")), None);
        let same = put_by("391@s.whatsapp.net", "group", false, Some(b"same"));
        assert_eq!(same.unwrap(), b"same", "perhaps the same person");
        let mut put = |id: &str, from_me, payload| put_by("1@lid", id, from_me, payload);
        put("mine", true, Some(b"mine"));
        assert_eq!(put("mine", false, Some(b"theirs")).unwrap(), b"mine");
        put("unreadable", true, None);
        assert_eq!(put("unreadable", false, Some(b"theirs")), None);
        assert_eq!(put("unreadable", true, Some(b"mine")).unwrap(), b"mine");
    }

    #[test]
    fn a_deleted_message_stays_empty_when_it_arrives_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = frigo_core::db::open(&dir.path().join("t.db")).unwrap();
        let photo = source("a", "1", "a", false, Some(b"key"));
        put_all(&mut db, std::slice::from_ref(&photo)).unwrap();
        db.execute_batch(
            r#"INSERT INTO messages (chat, id, sender, from_me, ts, kind, status)
               VALUES ('a', '1', 'a', 0, 5, '{"type":"deleted"}', 2);
               UPDATE message_source SET payload = NULL;"#,
        )
        .unwrap();
        put_all(&mut db, &[photo]).unwrap();
        let chat = Jid("a".into());
        assert_eq!(get(&db, &chat, "1").unwrap().unwrap().payload, None);
    }

    #[test]
    fn an_expired_sticker_is_found_in_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = frigo_core::db::open(&dir.path().join("t.db")).unwrap();
        let payload = |hash: u8, key: u8, path: &str| {
            let mut m = wa::Message::default();
            let s = m.sticker_message.get_or_insert_default();
            s.file_sha256 = Some(vec![hash].into());
            s.file_enc_sha256 = Some(vec![key].into());
            s.media_key = Some(vec![key].into());
            s.direct_path = Some(path.into());
            crate::convert::payload(&m).unwrap()
        };
        let name = |hash: u8| BASE64_STANDARD.encode([hash]);
        let chat = Jid("391@s.whatsapp.net".into());
        let listed = |hash, path| StickerSource {
            hash: name(hash),
            payload: payload(hash, 9, path),
            favorite: Some(true),
            last_used: 0,
        };
        let stickers = [1, 2, 3, 4].map(|hash| listed(hash, "/old?oe=1"));
        put_stickers(&mut db, &stickers).unwrap();
        put_stickers(&mut db, &[listed(5, "/good")]).unwrap();
        for (hash, key, from_me) in [(1, 7, true), (2, 7, false), (3, 9, false)] {
            let source = Source {
                chat: chat.clone(),
                id: hash.to_string(),
                raw_chat: chat.0.clone(),
                raw_sender: chat.0.clone(),
                from_me,
                payload: Some(payload(hash, key, "/new")),
            };
            put_all(&mut db, &[source]).unwrap();
            db.execute(
                "INSERT INTO messages (chat, id, sender, from_me, ts, kind, status)
                 VALUES (?1, ?2, ?1, ?3, 5, '{\"type\":\"sticker\"}', 2)",
                (&chat.0, hash.to_string(), from_me),
            )
            .unwrap();
        }

        let found = available_stickers(&db, 100).unwrap();
        // Where from, and whether the picture itself is checked.
        let way = |hash| {
            let way = &found.get(&name(hash))?[0];
            Some((way.direct_path.clone().unwrap(), way.file_sha256.is_some()))
        };
        assert_eq!(way(1), Some(("/new".into(), false)), "sent by the user");
        assert_eq!(
            way(2),
            Some(("/new".into(), true)),
            "anybody can claim to send this sticker"
        );
        assert_eq!(way(3), Some(("/new".into(), false)), "the very same file");
        assert_eq!(way(4), None);
        assert_eq!(
            way(5),
            Some(("/good".into(), false)),
            "from the user's list"
        );
    }
}
