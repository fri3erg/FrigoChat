//! Finding messages by their words.

use anyhow::Result;
use rusqlite::Connection;

use super::messages;
use crate::model::{Jid, Message};

/// Messages with every word of `query`, or words starting with them, in one chat or in all. Newest first.
pub fn messages(
    conn: &Connection,
    query: &str,
    chat: Option<&Jid>,
    limit: u32,
) -> Result<Vec<Message>> {
    let wanted = prefixes(query);
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let found = conn
        .prepare_cached(
            "SELECT m.chat, m.id FROM messages_fts f JOIN messages m ON m.chat = f.chat AND m.id = f.id
             WHERE messages_fts MATCH ?1 AND (?3 IS NULL OR m.chat = ?3) ORDER BY m.ts DESC, m.rowid DESC LIMIT ?2",
        )?
        .query_map((wanted, limit, chat.map(|c| &c.0)), |r| {
            Ok((Jid(r.get(0)?), r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found
        .iter()
        .filter_map(|(chat, id)| messages::get(conn, chat, id).transpose())
        .collect()
}

/// The query in the language of the index. Only letters and digits get there, so nothing the user types
/// is taken for an operator.
fn prefixes(query: &str) -> String {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| format!("\"{word}\"*"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Ack, MessageKind, UNDECRYPTABLE};

    struct Db {
        conn: Connection,
        _dir: tempfile::TempDir,
    }

    impl Db {
        fn with(texts: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
            for (i, text) in texts.iter().enumerate() {
                messages::store(&conn, &msg(i, MessageKind::Text, Some(text))).unwrap();
            }
            Self { conn, _dir: dir }
        }

        fn find(&self, query: &str) -> Vec<String> {
            let found = messages(&self.conn, query, None, 10).unwrap();
            found.into_iter().map(|m| m.id).collect()
        }
    }

    fn msg(id: usize, kind: MessageKind, text: Option<&str>) -> Message {
        Message {
            id: id.to_string(),
            chat: Jid("391@s.whatsapp.net".into()),
            sender: Jid("391@s.whatsapp.net".into()),
            from_me: false,
            ts: 1000 + id as i64,
            kind,
            text: text.map(str::to_string),
            quoted_id: None,
            media: None,
            status: Ack::Delivered,
            reactions: vec![],
            edited: false,
            forwarded: false,
            origin: None,
        }
    }

    #[test]
    fn finds_by_prefix() {
        let db = Db::with(&["il frigorifero nuovo", "altro", "Frigo grande"]);
        assert_eq!(db.find("frig"), ["2", "0"], "newest first");
        assert_eq!(db.find("nuo frig"), ["0"], "every word, in any order");
        assert!(db.find("rigo").is_empty());
    }

    #[test]
    fn one_chat_can_be_searched() {
        let db = Db::with(&["frigo"]);
        let elsewhere = Message {
            chat: Jid("77@g.us".into()),
            ..msg(1, MessageKind::Text, Some("frigo"))
        };
        messages::store(&db.conn, &elsewhere).unwrap();
        assert_eq!(db.find("frigo"), ["1", "0"]);
        let found = messages(&db.conn, "frigo", Some(&elsewhere.chat), 10).unwrap();
        assert_eq!(found, [elsewhere]);
    }

    #[test]
    fn diacritics_insensitive() {
        let db = Db::with(&["perché no"]);
        assert_eq!(db.find("perche"), ["0"]);
        assert_eq!(db.find("PERCHÉ"), ["0"]);
    }

    #[test]
    fn placeholders_not_indexed() {
        let db = Db::with(&[]);
        messages::store(&db.conn, &msg(1, MessageKind::Sticker, None)).unwrap();
        messages::store(&db.conn, &msg(2, MessageKind::Image, None)).unwrap();
        for word in ["sticker", "photo", "image"] {
            assert!(db.find(word).is_empty(), "{word}");
        }
    }

    #[test]
    fn files_are_found_by_name() {
        let db = Db::with(&[]);
        let kind = MessageKind::Document {
            file_name: "Bolletta_luce 2026.pdf".into(),
        };
        messages::store(&db.conn, &msg(1, kind, Some("eccola"))).unwrap();
        assert_eq!(db.find("bolletta"), ["1"]);
        assert_eq!(db.find("luce eccola"), ["1"]);
    }

    #[test]
    fn signs_are_not_operators() {
        let db = Db::with(&["a \"quoted\" word", "c'è NOT here"]);
        assert_eq!(db.find("\"quoted"), ["0"]);
        assert_eq!(db.find("not here"), ["1"]);
        assert_eq!(db.find("c'è"), ["1"]);
        for query in ["", "  ", "\"", "*", "😂", "("] {
            assert!(db.find(query).is_empty(), "{query}");
        }
    }

    #[test]
    fn a_message_that_becomes_readable_is_found() {
        let db = Db::with(&[]);
        let unreadable = MessageKind::Unsupported {
            type_name: UNDECRYPTABLE.into(),
        };
        messages::store(&db.conn, &msg(1, unreadable, None)).unwrap();
        messages::store(&db.conn, &msg(1, MessageKind::Text, Some("finalmente"))).unwrap();
        assert_eq!(db.find("finalmente"), ["1"]);
    }
}
