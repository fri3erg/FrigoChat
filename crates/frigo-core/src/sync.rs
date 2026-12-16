//! Turns WhatsApp events into database changes, and says what the interface must refresh.

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::db::messages::{self, Stored};
use crate::db::{chats, contacts, pictures, polls};
use crate::model::{Jid, Message};
use crate::wa::WaEvent;
use crate::{placeholder, unix_now};

/// Messages older than this arrived while the PC was off; they count as unread but raise no notification.
const NOTIFY_WITHIN_SECS: i64 = 120;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum UiEvent {
    /// Chats, or people whose name changed.
    ChatsChanged(Vec<Jid>),
    NewMessage(Message),
    MessageUpdated {
        chat: Jid,
        id: String,
    },
    Qr(String),
    Connection(ConnState),
    LoggedOut,
    PictureChanged(Jid),
    StickersChanged,
    Notify {
        chat: Jid,
        title: String,
        body: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnState {
    Connected,
    /// `retry`: the app tries again by itself.
    Disconnected {
        reason: String,
        retry: bool,
    },
}

/// Stores one event, completely or not at all. `active_chat` is the one the user is looking at.
/// To store many events quickly, call this inside a transaction.
pub fn apply(conn: &Connection, ev: WaEvent, active_chat: Option<&Jid>) -> Result<Vec<UiEvent>> {
    apply_at(conn, ev, active_chat, unix_now())
}

fn apply_at(
    conn: &Connection,
    ev: WaEvent,
    active_chat: Option<&Jid>,
    now: i64,
) -> Result<Vec<UiEvent>> {
    // A savepoint also works inside a transaction, where it undoes only this event.
    conn.execute_batch("SAVEPOINT event")?;
    let events = store(conn, ev, active_chat, now)
        .and_then(|events| Ok(conn.execute_batch("RELEASE event").map(|()| events)?));
    if events.is_err() {
        // Fails only when SQLite has already undone everything.
        let _ = conn.execute_batch("ROLLBACK TO event; RELEASE event");
    }
    events
}

fn store(
    conn: &Connection,
    ev: WaEvent,
    active_chat: Option<&Jid>,
    now: i64,
) -> Result<Vec<UiEvent>> {
    let chat_changed = |changed: bool, chat: Jid| match changed {
        true => vec![UiEvent::ChatsChanged(vec![chat])],
        false => vec![],
    };
    let message_updated = |changed: bool, chat: Jid, id: String| match changed {
        true => vec![UiEvent::MessageUpdated { chat, id }],
        false => vec![],
    };
    Ok(match ev {
        WaEvent::Qr(code) => vec![UiEvent::Qr(code)],
        WaEvent::Connected => vec![UiEvent::Connection(ConnState::Connected)],
        WaEvent::Disconnected { reason, retry } => {
            vec![UiEvent::Connection(ConnState::Disconnected {
                reason,
                retry,
            })]
        }
        WaEvent::LoggedOut => vec![UiEvent::LoggedOut],
        WaEvent::ChatUpsert(chat) => {
            chats::upsert(conn, &chat)?;
            chat_changed(true, chat.jid)
        }
        WaEvent::ContactName { jid, name, saved } => {
            chat_changed(contacts::put(conn, &jid, &name, saved)?, jid)
        }
        WaEvent::Muted { chat, until } => {
            chats::set_muted(conn, &chat, until)?;
            chat_changed(true, chat)
        }
        WaEvent::Pinned { chat, at } => {
            chats::set_pinned(conn, &chat, at)?;
            chat_changed(true, chat)
        }
        WaEvent::Archived { chat, archived } => {
            chats::set_archived(conn, &chat, archived)?;
            chat_changed(true, chat)
        }
        WaEvent::Groups(groups) => match chats::set_memberships(conn, &groups)? {
            changed if changed.is_empty() => vec![],
            changed => vec![UiEvent::ChatsChanged(changed)],
        },
        WaEvent::LeftGroup(group) => {
            chats::set_left(conn, &group, true)?;
            chat_changed(true, group)
        }
        WaEvent::JoinedGroup(group) => {
            chats::set_left(conn, &group, false)?;
            chat_changed(true, group)
        }
        WaEvent::PictureChanged(jid) => {
            pictures::expire(conn, &jid)?;
            vec![UiEvent::PictureChanged(jid)]
        }
        WaEvent::ReadElsewhere { chat, up_to_ts } => {
            chat_changed(chats::mark_read(conn, &chat, up_to_ts)?, chat)
        }
        WaEvent::Message(msg) => message(conn, msg, active_chat, now)?,
        WaEvent::History(msg) => match messages::store(conn, &msg)? {
            Stored::New => {
                chats::refresh_last(conn, &msg.chat)?;
                chat_changed(true, msg.chat)
            }
            stored => known_message(conn, msg, stored)?,
        },
        WaEvent::Edited { chat, id, by, text } => {
            let changed = messages::edit(conn, &chat, &id, &by, &text)?;
            content_changed(conn, changed, chat, id)?
        }
        WaEvent::Deleted { chat, id, by } => {
            let changed = messages::delete(conn, &chat, &id, &by)?;
            content_changed(conn, changed, chat, id)?
        }
        WaEvent::MessagePinned { chat, id, until } => {
            chats::pin_message(conn, &chat, &id, until)?;
            chat_changed(true, chat)
        }
        WaEvent::MessageUnpinned { chat, id } => {
            chats::unpin_message(conn, &chat, &id)?;
            chat_changed(true, chat)
        }
        WaEvent::Voted {
            chat,
            poll_id,
            voter,
            from_me,
            options,
            ts,
        } => {
            let changed = polls::vote(conn, &chat, &poll_id, &voter, from_me, &options, ts)?;
            message_updated(changed, chat, poll_id)
        }
        WaEvent::Checkpoint(_) => vec![],
        WaEvent::Ack { chat, id, status } => {
            let changed = messages::raise_status(conn, &chat, &id, status)?;
            message_updated(changed, chat, id)
        }
        WaEvent::Reaction {
            chat,
            id,
            from,
            emoji,
        } => {
            let changed = messages::react(conn, &chat, &id, &from, &emoji)?;
            message_updated(changed, chat, id)
        }
    })
}

/// The list of chats may be showing it too.
fn content_changed(
    conn: &Connection,
    changed: bool,
    chat: Jid,
    id: String,
) -> Result<Vec<UiEvent>> {
    if !changed {
        return Ok(vec![]);
    }
    chats::refresh_last(conn, &chat)?;
    Ok(vec![
        UiEvent::MessageUpdated {
            chat: chat.clone(),
            id,
        },
        UiEvent::ChatsChanged(vec![chat]),
    ])
}

fn message(
    conn: &Connection,
    msg: Message,
    active_chat: Option<&Jid>,
    now: i64,
) -> Result<Vec<UiEvent>> {
    let stored = messages::store(conn, &msg)?;
    if stored != Stored::New {
        return known_message(conn, msg, stored);
    }
    chats::refresh_last(conn, &msg.chat)?;
    let chat = msg.chat.clone();
    let mut notify = None;
    if !msg.from_me {
        let attention = chats::attention(conn, &chat)?;
        if active_chat == Some(&chat) {
            chats::mark_read(conn, &chat, msg.ts)?;
        } else if msg.ts > attention.read_ts {
            chats::add_unread(conn, &chat)?;
            let silent = attention.archived || attention.muted_until > now;
            if !silent && msg.ts >= now - NOTIFY_WITHIN_SECS {
                notify = Some(notification(conn, &msg)?);
            }
        }
    }
    let mut events = vec![UiEvent::NewMessage(msg), UiEvent::ChatsChanged(vec![chat])];
    events.extend(notify);
    Ok(events)
}

fn known_message(conn: &Connection, msg: Message, stored: Stored) -> Result<Vec<UiEvent>> {
    let updated = UiEvent::MessageUpdated {
        chat: msg.chat.clone(),
        id: msg.id,
    };
    Ok(match stored {
        Stored::Replaced => {
            chats::refresh_last(conn, &msg.chat)?;
            vec![updated, UiEvent::ChatsChanged(vec![msg.chat])]
        }
        Stored::StatusRaised => vec![updated],
        Stored::New | Stored::Unchanged => vec![],
    })
}

fn notification(conn: &Connection, msg: &Message) -> Result<UiEvent> {
    let mut body = crate::secrets::hide(&contacts::name_mentions(
        conn,
        &placeholder::preview(&msg.kind, msg.text.as_deref()),
    ));
    if msg.chat.is_group() {
        body = format!("{}: {body}", contacts::display_name(conn, &msg.sender)?);
    }
    Ok(UiEvent::Notify {
        chat: msg.chat.clone(),
        title: contacts::display_name(conn, &msg.chat)?,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Ack, Chat, MediaRef, MediaState, MessageKind, UNDECRYPTABLE};

    const NOW: i64 = 1_800_000_000;
    const ANNA: &str = "391@s.whatsapp.net";
    const GROUP: &str = "77@g.us";

    struct Db {
        conn: Connection,
        _dir: tempfile::TempDir,
    }

    impl Db {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
            Self { conn, _dir: dir }
        }

        fn apply(&self, ev: WaEvent) -> Vec<UiEvent> {
            apply_at(&self.conn, ev, None, NOW).unwrap()
        }

        fn chat(&self, chat: &str) -> Chat {
            chats::list_at(&self.conn, NOW)
                .unwrap()
                .into_iter()
                .find(|c| c.jid.0 == chat)
                .expect("chat is listed")
        }

        fn message(&self, chat: &str, id: &str) -> Message {
            messages::get(&self.conn, &jid(chat), id).unwrap().unwrap()
        }

        fn ids(&self, before: Option<i64>, limit: u32) -> Vec<String> {
            let page = messages::page(&self.conn, &jid(ANNA), before, limit).unwrap();
            page.into_iter().map(|m| m.id).collect()
        }
    }

    fn jid(s: &str) -> Jid {
        Jid(s.into())
    }

    fn msg(id: &str, ts: i64) -> Message {
        Message {
            id: id.into(),
            chat: jid(ANNA),
            sender: jid(ANNA),
            from_me: false,
            ts,
            kind: MessageKind::Text,
            text: Some(format!("text {id}")),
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
    fn the_origin_is_kept_and_not_lost_by_an_update() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        let first = Message {
            origin: Some(crate::model::Origin::Phone),
            ..msg("1", 10)
        };
        messages::store(&conn, &first).unwrap();
        messages::store(
            &conn,
            &Message {
                status: Ack::Read,
                ..msg("1", 10)
            },
        )
        .unwrap();
        let kept = messages::get(&conn, &jid(ANNA), "1").unwrap().unwrap();
        assert_eq!(kept.origin, Some(crate::model::Origin::Phone));
    }

    fn mine(id: &str, status: Ack) -> Message {
        Message {
            from_me: true,
            sender: jid("me@s.whatsapp.net"),
            status,
            ..msg(id, NOW)
        }
    }

    fn name(who: &str, name: &str, saved: bool) -> WaEvent {
        WaEvent::ContactName {
            jid: jid(who),
            name: name.into(),
            saved,
        }
    }

    fn upsert(unread: u32, last_ts: i64) -> WaEvent {
        WaEvent::ChatUpsert(Chat {
            jid: jid(ANNA),
            name: String::new(),
            is_group: false,
            unread,
            last_ts,
            last_preview: String::new(),
            muted: false,
            pinned: false,
            archived: false,
            left: false,
        })
    }

    fn read(up_to_ts: i64) -> WaEvent {
        WaEvent::ReadElsewhere {
            chat: jid(ANNA),
            up_to_ts,
        }
    }

    fn ack(id: &str, status: Ack) -> WaEvent {
        WaEvent::Ack {
            chat: jid(ANNA),
            id: id.into(),
            status,
        }
    }

    fn react(from: &str, emoji: &str) -> WaEvent {
        WaEvent::Reaction {
            chat: jid(ANNA),
            id: "1".into(),
            from: jid(from),
            emoji: emoji.into(),
        }
    }

    fn notification(events: &[UiEvent]) -> Option<(&str, &str)> {
        events.iter().find_map(|e| match e {
            UiEvent::Notify { title, body, .. } => Some((title.as_str(), body.as_str())),
            _ => None,
        })
    }

    #[test]
    fn new_message_updates_chat_and_unread() {
        let db = Db::new();
        let events = db.apply(WaEvent::Message(msg("1", NOW)));

        assert_eq!(events[0], UiEvent::NewMessage(msg("1", NOW)));
        assert_eq!(events[1], UiEvent::ChatsChanged(vec![jid(ANNA)]));
        assert_eq!(notification(&events), Some(("+391", "text 1")));
        let chat = db.chat(ANNA);
        assert_eq!((chat.unread, chat.last_ts), (1, NOW));
        assert_eq!(chat.last_preview, "text 1");
        assert_eq!(db.message(ANNA, "1"), msg("1", NOW));
    }

    #[test]
    fn every_field_of_a_message_is_kept() {
        let db = Db::new();
        let full = Message {
            kind: MessageKind::Document {
                file_name: "a.pdf".into(),
            },
            quoted_id: Some("0".into()),
            media: Some(MediaRef {
                mime: "application/pdf".into(),
                size: 5_000_000_000,
                local_path: Some("C:/a.pdf".into()),
                state: MediaState::Ready,
            }),
            ..mine("1", Ack::Read)
        };
        db.apply(WaEvent::Message(full.clone()));
        assert_eq!(db.message(ANNA, "1"), full);
    }

    #[test]
    fn my_own_message_from_the_phone_is_not_unread() {
        let db = Db::new();
        let events = db.apply(WaEvent::Message(mine("1", Ack::Sent)));
        assert_eq!(notification(&events), None);
        assert_eq!(db.chat(ANNA).unread, 0);
        assert_eq!(db.chat(ANNA).last_preview, "text 1");
    }

    #[test]
    fn offline_batch_dedup() {
        let db = Db::new();
        for _ in 0..2 {
            for i in 0..50 {
                db.apply(WaEvent::Message(msg(&i.to_string(), NOW - 500 + i)));
            }
        }
        assert_eq!(db.ids(None, 100).len(), 50);
        assert_eq!(db.chat(ANNA).unread, 50);
        assert_eq!(db.apply(WaEvent::Message(msg("0", NOW - 500))), vec![]);
    }

    #[test]
    fn an_older_message_arriving_late_does_not_replace_the_preview() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("new", NOW)));
        db.apply(WaEvent::Message(msg("old", NOW - 60)));
        let chat = db.chat(ANNA);
        assert_eq!(
            (chat.last_ts, chat.last_preview.as_str()),
            (NOW, "text new")
        );
    }

    #[test]
    fn read_elsewhere_clears_unread() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW - 10)));
        assert_eq!(
            db.apply(read(NOW - 5)),
            vec![UiEvent::ChatsChanged(vec![jid(ANNA)])]
        );
        assert_eq!(db.chat(ANNA).unread, 0);
    }

    #[test]
    fn read_elsewhere_keeps_messages_that_came_after_it() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW - 10)));
        db.apply(WaEvent::Message(msg("2", NOW)));
        db.apply(read(NOW - 5));
        assert_eq!(db.chat(ANNA).unread, 1);
    }

    #[test]
    fn a_message_already_read_on_the_phone_is_neither_unread_nor_notified() {
        let db = Db::new();
        db.apply(read(NOW));
        let events = db.apply(WaEvent::Message(msg("1", NOW - 1)));
        assert_eq!(notification(&events), None);
        assert_eq!(db.chat(ANNA).unread, 0);
    }

    #[test]
    fn active_chat_does_not_count_unread() {
        let db = Db::new();
        let active = jid(ANNA);
        let events = apply_at(
            &db.conn,
            WaEvent::Message(msg("1", NOW)),
            Some(&active),
            NOW,
        )
        .unwrap();
        assert_eq!(notification(&events), None);
        assert_eq!(db.chat(ANNA).unread, 0);
    }

    #[test]
    fn old_history_does_not_notify() {
        let db = Db::new();
        let late = db.apply(WaEvent::Message(msg("late", NOW - 121)));
        assert_eq!(notification(&late), None);
        assert_eq!(
            db.chat(ANNA).unread,
            1,
            "missed while offline, still unread"
        );

        let history = db.apply(WaEvent::History(msg("history", NOW)));
        assert_eq!(history, vec![UiEvent::ChatsChanged(vec![jid(ANNA)])]);
        assert_eq!(db.chat(ANNA).unread, 1);
        assert_eq!(db.chat(ANNA).last_preview, "text history");
    }

    #[test]
    fn history_sets_the_unread_count_once() {
        let db = Db::new();
        db.apply(upsert(3, NOW - 60));
        db.apply(WaEvent::History(msg("1", NOW - 60)));
        assert_eq!(db.chat(ANNA).unread, 3);

        chats::mark_read(&db.conn, &jid(ANNA), NOW).unwrap();
        db.apply(upsert(3, NOW - 60));
        assert_eq!(
            db.chat(ANNA).unread,
            0,
            "a later part must not undo reading"
        );
    }

    #[test]
    fn muted_chat_counts_but_does_not_notify_until_the_mute_ends() {
        let db = Db::new();
        let mute = |until| WaEvent::Muted {
            chat: jid(ANNA),
            until,
        };
        db.apply(mute(NOW + 60));
        assert!(chats::list_at(&db.conn, NOW).unwrap().is_empty());
        let events = db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(notification(&events), None);
        let chat = db.chat(ANNA);
        assert_eq!((chat.unread, chat.muted), (1, true));

        db.apply(mute(NOW));
        assert!(!db.chat(ANNA).muted);
        let events = db.apply(WaEvent::Message(msg("2", NOW)));
        assert!(notification(&events).is_some());
    }

    #[test]
    fn voice_note_notifies_with_placeholder_body() {
        let db = Db::new();
        let events = db.apply(WaEvent::Message(Message {
            kind: MessageKind::VoiceNote { secs: 42 },
            text: None,
            ..msg("1", NOW)
        }));
        let (_, body) = notification(&events).unwrap();
        assert_eq!(body, "🎤 Voice note (0:42)");
    }

    #[test]
    fn group_notification_says_who_wrote() {
        let db = Db::new();
        db.apply(name(GROUP, "Trip", true));
        db.apply(name(ANNA, "Anna", false));
        let events = db.apply(WaEvent::Message(Message {
            chat: jid(GROUP),
            ..msg("1", NOW)
        }));
        assert_eq!(notification(&events), Some(("Trip", "~Anna: text 1")));
        assert!(db.chat(GROUP).is_group);
    }

    #[test]
    fn address_book_name_wins_and_a_name_alone_lists_no_chat() {
        let db = Db::new();
        let changed = vec![UiEvent::ChatsChanged(vec![jid(ANNA)])];
        assert_eq!(db.apply(name(ANNA, "~anna~", false)), changed);
        assert_eq!(db.apply(name(ANNA, "~anna~", false)), vec![]);
        assert!(chats::list_at(&db.conn, NOW).unwrap().is_empty());

        db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(db.chat(ANNA).name, "~~anna~");
        db.apply(name(ANNA, "Anna Rossi", true));
        assert_eq!(db.apply(name(ANNA, "~anna~", false)), vec![]);
        assert_eq!(db.chat(ANNA).name, "Anna Rossi");
    }

    #[test]
    fn ack_updates_status() {
        let db = Db::new();
        db.apply(WaEvent::Message(mine("1", Ack::Pending)));
        let updated = vec![UiEvent::MessageUpdated {
            chat: jid(ANNA),
            id: "1".into(),
        }];
        assert_eq!(db.apply(ack("1", Ack::Read)), updated);
        assert_eq!(db.message(ANNA, "1").status, Ack::Read);

        assert_eq!(
            db.apply(ack("1", Ack::Delivered)),
            vec![],
            "never goes back"
        );
        assert_eq!(db.message(ANNA, "1").status, Ack::Read);
        assert_eq!(db.apply(ack("unknown", Ack::Read)), vec![]);
    }

    #[test]
    fn reaction_added_and_removed() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(db.apply(react("a@x", "👍")).len(), 1);
        db.apply(react("b@x", "😂"));
        db.apply(react("a@x", "❤️"));
        let of = |who: &str, emoji: &str| (jid(who), emoji.to_string());
        assert_eq!(
            db.message(ANNA, "1").reactions,
            vec![of("a@x", "❤️"), of("b@x", "😂")]
        );
        db.apply(react("a@x", ""));
        assert_eq!(db.message(ANNA, "1").reactions, vec![of("b@x", "😂")]);
        assert_eq!(db.apply(react("a@x", "")), vec![]);
    }

    #[test]
    fn a_message_shows_who_reacted_with_what() {
        let db = Db::new();
        crate::db::kv::put(
            &db.conn,
            crate::db::kv::OWN_ADDRESS,
            b"390000000001@s.whatsapp.net",
        )
        .unwrap();
        db.apply(name("393331112222@s.whatsapp.net", "Bea", true));
        db.apply(WaEvent::Message(msg("1", NOW)));
        db.apply(react("393331112222@s.whatsapp.net", "😂"));
        db.apply(react("390000000001@s.whatsapp.net", "👍"));
        db.apply(react("393339990000@s.whatsapp.net", "❤️"));
        let page = crate::db::views::page(&db.conn, &jid(ANNA), None, 10).unwrap();
        let by: Vec<(&str, &str)> = page[0]
            .reacted
            .iter()
            .map(|r| (r.name.as_str(), r.emoji.as_str()))
            .collect();
        // The user first, as on the phone.
        assert_eq!(by, [("You", "👍"), ("Bea", "😂"), ("+393339990000", "❤️")]);
    }

    #[test]
    fn the_real_message_replaces_one_that_could_not_be_read() {
        let db = Db::new();
        let unreadable = Message {
            kind: MessageKind::Unsupported {
                type_name: UNDECRYPTABLE.into(),
            },
            text: None,
            ..msg("1", NOW)
        };
        db.apply(WaEvent::Message(unreadable.clone()));
        let events = db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(
            events,
            vec![
                UiEvent::MessageUpdated {
                    chat: jid(ANNA),
                    id: "1".into()
                },
                UiEvent::ChatsChanged(vec![jid(ANNA)])
            ]
        );
        assert_eq!(db.message(ANNA, "1"), msg("1", NOW));
        let chat = db.chat(ANNA);
        assert_eq!((chat.unread, chat.last_preview.as_str()), (1, "text 1"));

        assert_eq!(db.apply(WaEvent::Message(unreadable)), vec![]);
        assert_eq!(db.message(ANNA, "1"), msg("1", NOW));
    }

    #[test]
    fn chats_are_listed_newest_first() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW - 10)));
        db.apply(WaEvent::Message(Message {
            chat: jid(GROUP),
            ..msg("2", NOW)
        }));
        let listed = chats::list_at(&db.conn, NOW).unwrap();
        let order: Vec<_> = listed.iter().map(|c| c.jid.0.as_str()).collect();
        assert_eq!(order, [GROUP, ANNA]);
    }

    #[test]
    fn pages_go_back_without_skipping_messages_of_the_same_second() {
        let db = Db::new();
        for (id, ts) in [("a", 1), ("b", 2), ("c", 2), ("d", 3)] {
            db.apply(WaEvent::History(msg(id, ts)));
        }
        assert_eq!(db.ids(None, 2), ["b", "c", "d"]);
        assert_eq!(db.ids(Some(2), 2), ["a"]);
        assert_eq!(db.ids(Some(1), 2), Vec::<String>::new());
    }

    #[test]
    fn many_events_can_share_one_transaction() {
        let db = Db::new();
        let tx = db.conn.unchecked_transaction().unwrap();
        db.apply(WaEvent::Message(msg("1", NOW)));
        db.apply(WaEvent::Message(msg("2", NOW)));
        tx.rollback().unwrap();
        assert!(chats::list_at(&db.conn, NOW).unwrap().is_empty());
    }

    #[test]
    fn an_event_that_fails_halfway_leaves_nothing_behind() {
        let db = Db::new();
        db.conn.execute("DROP TABLE contacts", []).unwrap();
        let tx = db.conn.unchecked_transaction().unwrap();
        // The notification needs the sender's name, after the message was stored.
        assert!(apply_at(&tx, WaEvent::Message(msg("1", NOW)), None, NOW).is_err());
        db.apply(WaEvent::Message(mine("2", Ack::Sent)));
        tx.commit().unwrap();
        assert_eq!(db.ids(None, 10), ["2"]);
    }

    #[test]
    fn a_failed_message_can_still_turn_out_to_be_sent() {
        let db = Db::new();
        db.apply(WaEvent::Message(mine("1", Ack::Pending)));
        assert!(messages::set_failed(&db.conn, &jid(ANNA), "1").unwrap());
        assert_eq!(db.message(ANNA, "1").status, Ack::Failed);
        db.apply(ack("1", Ack::Delivered));
        assert!(!messages::set_failed(&db.conn, &jid(ANNA), "1").unwrap());
        assert_eq!(db.message(ANNA, "1").status, Ack::Delivered);
    }

    #[test]
    fn a_view_names_the_people_and_the_quoted_message() {
        let db = Db::new();
        db.apply(name(ANNA, "Anna", true));
        db.apply(WaEvent::Message(Message {
            kind: MessageKind::Audio,
            text: None,
            ..msg("1", NOW)
        }));
        let reply = |id: &str, quoted: &str| Message {
            quoted_id: Some(quoted.into()),
            ..msg(id, NOW)
        };
        db.apply(WaEvent::Message(reply("2", "1")));
        db.apply(WaEvent::Message(reply("3", "unknown")));

        let page = crate::db::views::page(&db.conn, &jid(ANNA), None, 10).unwrap();
        assert_eq!(page[0].sender_name, "Anna");
        assert_eq!(page[0].display, "🎵 Audio");
        let quoted = page[1].quoted.as_ref().unwrap();
        assert_eq!(quoted.sender_name, "Anna");
        assert_eq!(quoted.display, "🎵 Audio");
        assert_eq!(page[2].quoted, None);
    }

    fn order(db: &Db) -> Vec<String> {
        let chats = chats::list_at(&db.conn, NOW).unwrap();
        chats.into_iter().map(|c| c.jid.0).collect()
    }

    fn msg_in(chat: &str, id: &str, ts: i64) -> WaEvent {
        WaEvent::Message(Message {
            chat: jid(chat),
            ..msg(id, ts)
        })
    }

    #[test]
    fn pinned_chats_come_first_until_unpinned_or_archived() {
        let db = Db::new();
        for (chat, ts) in [("a@x", 1), ("b@x", 2), ("c@x", 3)] {
            db.apply(msg_in(chat, "1", ts));
        }
        let pin = |chat: &str, at| WaEvent::Pinned {
            chat: jid(chat),
            at,
        };
        db.apply(pin("a@x", Some(10)));
        db.apply(pin("b@x", Some(20)));
        assert_eq!(order(&db), ["b@x", "a@x", "c@x"]);
        assert!(db.chat("a@x").pinned);
        db.apply(pin("b@x", None));
        assert_eq!(order(&db), ["a@x", "c@x", "b@x"]);
        db.apply(WaEvent::Archived {
            chat: jid("a@x"),
            archived: true,
        });
        let a = db.chat("a@x");
        assert!(a.archived && !a.pinned);
    }

    #[test]
    fn an_archived_chat_counts_messages_but_never_notifies() {
        let db = Db::new();
        db.apply(WaEvent::Archived {
            chat: jid(ANNA),
            archived: true,
        });
        let events = db.apply(WaEvent::Message(msg("1", NOW)));
        assert!(!events.iter().any(|e| matches!(e, UiEvent::Notify { .. })));
        assert_eq!(db.chat(ANNA).unread, 1);
        assert!(db.chat(ANNA).archived);
    }

    #[test]
    fn groups_the_user_left_are_known() {
        let db = Db::new();
        db.apply(msg_in(GROUP, "1", NOW));
        db.apply(msg_in("88@g.us", "1", NOW));
        db.apply(WaEvent::Message(msg("1", NOW)));
        let groups = WaEvent::Groups(vec![jid(GROUP)]);
        assert_eq!(
            db.apply(groups.clone()),
            vec![UiEvent::ChatsChanged(vec![jid("88@g.us")])]
        );
        assert_eq!(db.apply(groups), vec![]);
        assert!(db.chat("88@g.us").left && !db.chat(GROUP).left && !db.chat(ANNA).left);
        db.apply(WaEvent::LeftGroup(jid(GROUP)));
        assert!(db.chat(GROUP).left);
    }

    #[test]
    fn mentions_show_names_everywhere() {
        let db = Db::new();
        db.apply(name("393331112222@s.whatsapp.net", "Bea", true));
        let mut first = msg("1", NOW);
        first.text = Some("ask @393331112222".into());
        let events = db.apply(WaEvent::Message(first));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, UiEvent::Notify { body, .. } if body == "ask @Bea"))
        );
        assert_eq!(db.chat(ANNA).last_preview, "ask @Bea");

        let mut reply = msg("2", NOW);
        reply.quoted_id = Some("1".into());
        db.apply(WaEvent::Message(reply));
        let page = crate::db::views::page(&db.conn, &jid(ANNA), None, 10).unwrap();
        assert_eq!(page[0].display, "ask @Bea");
        assert_eq!(page[1].quoted.as_ref().unwrap().display, "ask @Bea");
    }

    #[test]
    fn a_mention_of_the_user_shows_you() {
        let db = Db::new();
        crate::db::kv::put(
            &db.conn,
            crate::db::kv::OWN_ADDRESS,
            b"390000000001@s.whatsapp.net",
        )
        .unwrap();
        let mut first = msg("1", NOW);
        first.text = Some("@390000000001 vieni?".into());
        db.apply(WaEvent::Message(first));
        assert_eq!(db.chat(ANNA).last_preview, "@You vieni?");
        let page = crate::db::views::page(&db.conn, &jid(ANNA), None, 10).unwrap();
        assert_eq!(page[0].display, "@You vieni?");
    }

    #[test]
    fn connection_events_pass_through() {
        let db = Db::new();
        assert_eq!(
            db.apply(WaEvent::Connected),
            vec![UiEvent::Connection(ConnState::Connected)]
        );
        assert_eq!(
            db.apply(WaEvent::Qr("q".into())),
            vec![UiEvent::Qr("q".into())]
        );
        assert_eq!(db.apply(WaEvent::LoggedOut), vec![UiEvent::LoggedOut]);
    }

    #[test]
    fn an_unreadable_message_of_mine_is_not_replaced_by_somebody_else() {
        let db = Db::new();
        let mut unreadable = msg("1", NOW);
        unreadable.from_me = true;
        unreadable.kind = MessageKind::Unsupported {
            type_name: UNDECRYPTABLE.into(),
        };
        unreadable.text = None;
        db.apply(WaEvent::Message(unreadable.clone()));
        db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(db.message(ANNA, "1").kind, unreadable.kind);
    }

    #[test]
    fn an_unreadable_group_message_is_replaced_only_by_its_sender() {
        let by = |sender: &str, kind| Message {
            chat: jid(GROUP),
            sender: jid(sender),
            kind,
            ..msg("1", NOW)
        };
        let unreadable = MessageKind::Unsupported {
            type_name: UNDECRYPTABLE.into(),
        };
        for (sender, replaced) in [
            ("392@s.whatsapp.net", false),
            (ANNA, true),
            ("555@lid", true),
        ] {
            let db = Db::new();
            db.apply(WaEvent::Message(by(ANNA, unreadable.clone())));
            db.apply(WaEvent::Message(by(sender, MessageKind::Text)));
            let now_readable = db.message(GROUP, "1").kind == MessageKind::Text;
            assert_eq!(now_readable, replaced, "{sender}");
        }
    }

    #[test]
    fn only_the_sender_can_edit_or_delete_a_message() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW)));
        let edit = |by: &str, text: &str| WaEvent::Edited {
            chat: jid(ANNA),
            id: "1".into(),
            by: jid(by),
            text: text.into(),
        };
        let delete = |by: &str| WaEvent::Deleted {
            chat: jid(ANNA),
            id: "1".into(),
            by: jid(by),
        };
        assert!(db.apply(edit("392@s.whatsapp.net", "fake")).is_empty());
        assert!(db.apply(delete("392@s.whatsapp.net")).is_empty());
        assert_eq!(db.message(ANNA, "1"), msg("1", NOW));

        assert_eq!(db.apply(edit(ANNA, "at 6")).len(), 2);
        let edited = db.message(ANNA, "1");
        assert_eq!(
            (edited.text.as_deref(), edited.edited),
            (Some("at 6"), true)
        );
        assert_eq!(db.chat(ANNA).last_preview, "at 6");
        assert!(db.apply(edit(ANNA, "at 6")).is_empty(), "the same again");

        let keys = "SELECT count(payload) FROM message_source";
        db.conn
            .execute(
                "INSERT INTO message_source VALUES (?1, '1', ?1, ?1, 0, x'00')",
                [ANNA],
            )
            .unwrap();
        db.apply(delete(ANNA));
        let left: i64 = db.conn.query_row(keys, [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "its file can't be downloaded again");
        let deleted = db.message(ANNA, "1");
        assert_eq!((deleted.kind, deleted.text), (MessageKind::Deleted, None));
        db.apply(edit(ANNA, "back"));
        db.apply(WaEvent::Message(msg("1", NOW)));
        assert_eq!(db.message(ANNA, "1").text, None, "it stays deleted");
        assert_eq!(db.chat(ANNA).last_preview, "🚫 Deleted message");
    }

    #[test]
    fn names_people_chose_themselves_are_marked() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW)));
        db.apply(name(ANNA, "Mamma", false));
        assert_eq!(db.chat(ANNA).name, "~Mamma");
        db.apply(name(ANNA, "Anna", true));
        assert_eq!(db.chat(ANNA).name, "Anna");
    }

    #[test]
    fn a_group_can_be_joined_again() {
        let db = Db::new();
        let mut in_group = msg("1", NOW);
        in_group.chat = jid(GROUP);
        db.apply(WaEvent::Message(in_group));
        db.apply(WaEvent::LeftGroup(jid(GROUP)));
        assert!(db.chat(GROUP).left);
        db.apply(WaEvent::JoinedGroup(jid(GROUP)));
        assert!(!db.chat(GROUP).left);
    }

    #[test]
    fn a_pin_shows_until_it_runs_out_or_is_taken_away() {
        let db = Db::new();
        db.apply(WaEvent::Message(msg("1", NOW)));
        db.apply(WaEvent::Message(msg("2", NOW)));
        let pin = |id: &str, until| WaEvent::MessagePinned {
            chat: jid(ANNA),
            id: id.into(),
            until,
        };
        let pinned = |now| chats::pinned_message(&db.conn, &jid(ANNA), now).unwrap();
        assert_eq!(
            db.apply(pin("1", NOW + 100)),
            [UiEvent::ChatsChanged(vec![jid(ANNA)])]
        );
        assert_eq!(pinned(NOW), Some("1".into()));
        assert_eq!(pinned(NOW + 101), None, "run out");
        db.apply(pin("2", NOW + 100));
        let unpin = |id: &str| WaEvent::MessageUnpinned {
            chat: jid(ANNA),
            id: id.into(),
        };
        db.apply(unpin("1"));
        assert_eq!(pinned(NOW), Some("2".into()), "another one stays");
        db.apply(unpin("2"));
        assert_eq!(pinned(NOW), None);
    }
}
