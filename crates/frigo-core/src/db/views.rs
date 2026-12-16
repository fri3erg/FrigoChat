//! Messages with everything the interface needs to draw them.

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use super::polls::{self, Tally};
use super::{contacts, messages};
use crate::model::{Jid, Message, MessageKind};
use crate::placeholder;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageView {
    #[serde(flatten)]
    pub message: Message,
    pub sender_name: String,
    /// The text to show: the body, the caption, or a placeholder.
    pub display: String,
    /// Missing when the message replies to one this app doesn't have.
    pub quoted: Option<Quoted>,
    /// The votes, for a poll.
    pub poll: Option<Tally>,
    /// Who reacted with what: the user first, as "You".
    pub reacted: Vec<Reacted>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reacted {
    pub name: String,
    pub emoji: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quoted {
    pub from_me: bool,
    pub sender_name: String,
    /// One line.
    pub display: String,
}

pub fn view(conn: &Connection, message: Message) -> Result<MessageView> {
    let original = match &message.quoted_id {
        Some(id) => messages::get(conn, &message.chat, id)?,
        None => None,
    };
    let quoted = match original {
        Some(q) => Some(Quoted {
            from_me: q.from_me,
            sender_name: contacts::display_name(conn, &q.sender)?,
            display: contacts::name_mentions(
                conn,
                &placeholder::preview(&q.kind, q.text.as_deref()),
            ),
        }),
        None => None,
    };
    let own = contacts::own_number(conn);
    let mut reacted = Vec::new();
    for (by, emoji) in &message.reactions {
        let mine = own.as_deref() == by.0.split_once('@').map(|(n, _)| n);
        let name = if mine {
            "You".to_string()
        } else {
            contacts::display_name(conn, by)?
        };
        let reaction = Reacted {
            name,
            emoji: emoji.clone(),
        };
        if mine {
            reacted.insert(0, reaction);
        } else {
            reacted.push(reaction);
        }
    }
    Ok(MessageView {
        reacted,
        sender_name: contacts::display_name(conn, &message.sender)?,
        display: contacts::name_mentions(
            conn,
            &placeholder::display_text(&message.kind, message.text.as_deref()),
        ),
        quoted,
        poll: match &message.kind {
            MessageKind::Poll { options, .. } => {
                Some(polls::tally(conn, &message.chat, &message.id, options)?)
            }
            _ => None,
        },
        message,
    })
}

/// Like [`messages::page`].
pub fn page(
    conn: &Connection,
    chat: &Jid,
    before_ts: Option<i64>,
    limit: u32,
) -> Result<Vec<MessageView>> {
    messages::page(conn, chat, before_ts, limit)?
        .into_iter()
        .map(|m| view(conn, m))
        .collect()
}
