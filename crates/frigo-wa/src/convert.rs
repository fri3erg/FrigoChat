//! Turns library events into the app's events.

use std::collections::HashMap;

use base64::{Engine, prelude::BASE64_STANDARD};
use frigo_core::mentions;
use frigo_core::model::{Ack, Chat, Jid, Message, MessageKind, Origin, UNDECRYPTABLE};
use frigo_core::unix_now;
use frigo_core::wa::WaEvent;
use whatsapp_rust::Server;
use whatsapp_rust::prelude::MessageExt;
use whatsapp_rust::types::call::{CallAction, IncomingCall, MissedCall};
use whatsapp_rust::types::events::{
    ArchiveUpdate, ContactUpdate, FavoriteStickerUpdate, MarkChatAsReadUpdate, MuteUpdate,
    PinUpdate, Receipt,
};
use whatsapp_rust::types::message::{MessageInfo, MessageSource};
use whatsapp_rust::types::presence::ReceiptType;
use whatsapp_rust::wacore::stanza::groups::GroupParticipantInfo;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::waproto::{protobuf::Message as _, whatsapp as wa};

use crate::map::{self, Change};

type LibJid = whatsapp_rust::Jid;

/// What is needed to act on a message later: reply, react, mark as read, download.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub chat: Jid,
    pub id: String,
    /// The addresses exactly as WhatsApp gave them, which receipts and reactions must use.
    pub raw_chat: String,
    pub raw_sender: String,
    pub from_me: bool,
    /// The encoded message, for media only.
    pub payload: Option<Vec<u8>>,
}

/// A sticker from the user's favourites or recents.
#[derive(Debug, Clone, PartialEq)]
pub struct StickerSource {
    pub hash: String,
    pub payload: Vec<u8>,
    /// `None` leaves what is already known.
    pub favorite: Option<bool>,
    pub last_used: i64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Converted {
    pub stickers: Vec<StickerSource>,
    pub events: Vec<WaEvent>,
    pub sources: Vec<Source>,
}

/// WhatsApp uses two addresses for one person: the phone number and a private id ("LID"). The app keys
/// chats by phone number whenever it is known, so one person never shows up as two chats.
#[derive(Default)]
pub struct Converter {
    phone_of_lid: HashMap<String, String>,
    me: Option<Jid>,
    /// Calls that are ringing, by id.
    ringing: HashMap<String, Ringing>,
}

struct Ringing {
    from: Jid,
    video: bool,
    ts: i64,
}

impl Converter {
    pub fn learn(&mut self, lid_user: &str, phone_user: &str) {
        self.phone_of_lid.insert(lid_user.into(), phone_user.into());
    }

    /// Records both addresses of one person, in either order.
    pub fn learn_pair(&mut self, a: &LibJid, b: &LibJid) {
        if a.is_lid() && b.is_pn() {
            self.learn(&a.user, &b.user);
        } else if a.is_pn() && b.is_lid() {
            self.learn(&b.user, &a.user);
        }
    }

    pub fn set_me(&mut self, phone: Option<&LibJid>, lid: Option<&LibJid>) {
        if let (Some(phone), Some(lid)) = (phone, lid) {
            self.learn_pair(phone, lid);
        }
        if let Some(me) = phone.or(lid) {
            self.me = Some(self.jid(me));
        }
    }

    /// Whether the user is one of these members.
    pub fn includes_me(&self, members: &[GroupParticipantInfo]) -> bool {
        members.iter().any(|m| {
            let addresses = [Some(&m.jid), m.phone_number.as_ref()];
            (addresses.into_iter().flatten()).any(|a| Some(self.jid(a)) == self.me)
        })
    }

    /// The other kind of address of the same person, if known.
    pub fn other_address(&self, raw: &LibJid) -> Option<String> {
        let user = raw.to_user_jid();
        if user.is_lid() {
            let phone = self.phone_of_lid.get(user.user.as_str())?;
            return Some(LibJid::new(phone.as_str(), Server::Pn).to_string());
        }
        let lid = self
            .phone_of_lid
            .iter()
            .find(|(_, p)| **p == user.user.as_str())?
            .0;
        Some(LibJid::new(lid.as_str(), Server::Lid).to_string())
    }

    /// The chat a message belongs to. One sent to a broadcast list is an ordinary message for those who get it.
    pub fn chat_of(&self, source: &MessageSource) -> Jid {
        match &source.broadcast_list_owner {
            Some(_) if !source.is_from_me => self.jid(&source.sender),
            _ => self.jid(&source.chat),
        }
    }

    /// The app's id for an address.
    pub fn jid(&self, raw: &LibJid) -> Jid {
        let user = raw.to_user_jid();
        match self.phone_of_lid.get(user.user.as_str()) {
            Some(phone) if user.is_lid() => {
                Jid(LibJid::new(phone.as_str(), Server::Pn).to_string())
            }
            _ => Jid(user.to_string()),
        }
    }

    /// People are known by phone number, so mentions of their private id would stay numbers.
    fn mention_by_phone(&self, message: &mut Message) {
        if let Some(text) = &mut message.text {
            *text = self.by_phone(text);
        }
    }

    fn by_phone(&self, text: &str) -> String {
        mentions::replace(text, |lid| self.phone_of_lid.get(lid).cloned())
    }

    fn learn_source(&mut self, source: &MessageSource) {
        if let Some(alt) = &source.sender_alt {
            self.learn_pair(&source.sender, alt);
        }
        if let Some(alt) = &source.recipient_alt
            && !source.is_group
        {
            self.learn_pair(&source.chat, alt);
        }
    }

    pub fn message(&mut self, msg: &wa::Message, info: &MessageInfo) -> Converted {
        let mut out = Converted::default();
        self.learn_source(&info.source);
        if !is_chat(&info.source.chat) {
            return out;
        }
        let (chat, sender) = (self.chat_of(&info.source), self.jid(&info.source.sender));
        if !info.source.is_from_me && !info.push_name.is_empty() {
            out.events.push(WaEvent::ContactName {
                jid: sender.clone(),
                name: info.push_name.to_string(),
                saved: false,
            });
        }
        if let Some(reaction) = msg.get_base_message().reaction_message.as_option() {
            out.events.extend(reaction_event(
                &chat,
                sender,
                reaction.key.as_option(),
                reaction.text.as_deref(),
            ));
            return out;
        }
        match map::change(msg) {
            Some(Change::Edit { id, text }) => {
                let text = self.by_phone(&text);
                out.events.push(WaEvent::Edited {
                    chat,
                    id,
                    by: sender,
                    text,
                });
                return out;
            }
            Some(Change::Pin { id, secs }) => {
                out.events.push(match secs {
                    Some(secs) => WaEvent::MessagePinned {
                        chat,
                        id,
                        until: info.timestamp.as_secs() + i64::from(secs),
                    },
                    None => WaEvent::MessageUnpinned { chat, id },
                });
                return out;
            }
            Some(Change::Delete { id }) => {
                out.events.push(WaEvent::Deleted {
                    chat,
                    id,
                    by: sender,
                });
                return out;
            }
            None => {}
        }
        if !map::is_content(msg) {
            return out;
        }
        out.sources.push(source(&chat, &info.id, &info.source, msg));
        let mut message = build(
            msg,
            &info.id,
            chat,
            sender,
            info.source.is_from_me,
            info.timestamp.as_secs(),
            if info.source.is_from_me {
                Ack::Sent
            } else {
                Ack::Delivered
            },
        );
        // Only the phone and this FrigoChat may give the assistant orders: linking a device is how accounts are stolen.
        if info.source.is_from_me {
            message.origin = Some(match info.source.sender.device {
                0 => Origin::Phone,
                number => Origin::Device(number.into()),
            });
        }
        self.mention_by_phone(&mut message);
        out.events.push(WaEvent::Message(message));
        out
    }

    /// A message that arrived but could not be read. The real one may follow under the same id.
    pub fn undecryptable(&mut self, info: &MessageInfo) -> Converted {
        let mut out = Converted::default();
        self.learn_source(&info.source);
        if !is_chat(&info.source.chat) {
            return out;
        }
        let empty = wa::Message::default();
        let (chat, sender) = (self.chat_of(&info.source), self.jid(&info.source.sender));
        out.sources
            .push(source(&chat, &info.id, &info.source, &empty));
        let ack = if info.source.is_from_me {
            Ack::Sent
        } else {
            Ack::Delivered
        };
        let mut message = build(
            &empty,
            &info.id,
            chat,
            sender,
            info.source.is_from_me,
            info.timestamp.as_secs(),
            ack,
        );
        message.kind = MessageKind::Unsupported {
            type_name: UNDECRYPTABLE.into(),
        };
        out.events.push(WaEvent::Message(message));
        out
    }

    pub fn receipt(&mut self, receipt: &Receipt) -> Vec<WaEvent> {
        self.learn_source(&receipt.source);
        if !is_chat(&receipt.source.chat) {
            return Vec::new();
        }
        let chat = self.jid(&receipt.source.chat);
        let status = match receipt.r#type {
            ReceiptType::ReadSelf => {
                return vec![WaEvent::ReadElsewhere {
                    chat,
                    up_to_ts: receipt.timestamp.as_secs(),
                }];
            }
            ReceiptType::Delivered => Ack::Delivered,
            // In a group this is one member; WhatsApp shows "read" only once everybody has read it.
            ReceiptType::Read | ReceiptType::Played if receipt.source.chat.is_group() => {
                Ack::Delivered
            }
            ReceiptType::Read | ReceiptType::Played => Ack::Read,
            _ => return Vec::new(),
        };
        let ack = |id: &_| WaEvent::Ack {
            chat: chat.clone(),
            id: ToString::to_string(id),
            status,
        };
        receipt.message_ids.iter().map(ack).collect()
    }

    pub fn marked_read(&self, update: &MarkChatAsReadUpdate) -> Option<WaEvent> {
        (update.action.read == Some(true)).then(|| WaEvent::ReadElsewhere {
            chat: self.jid(&update.jid),
            up_to_ts: update.timestamp.as_secs(),
        })
    }

    pub fn contact(&mut self, update: &ContactUpdate) -> Option<WaEvent> {
        for other in [&update.action.lid_jid, &update.action.pn_jid]
            .into_iter()
            .flatten()
        {
            if let Ok(other) = other.parse() {
                self.learn_pair(&update.jid, &other);
            }
        }
        let name = [&update.action.full_name, &update.action.first_name]
            .into_iter()
            .flatten()
            .find(|n| !n.trim().is_empty())?;
        Some(WaEvent::ContactName {
            jid: self.jid(&update.jid),
            name: name.clone(),
            saved: true,
        })
    }

    pub fn mute(&self, update: &MuteUpdate) -> WaEvent {
        let until = match update.action.muted {
            Some(true) => update.action.mute_end_timestamp.map_or(i64::MAX, mute_end),
            _ => 0,
        };
        WaEvent::Muted {
            chat: self.jid(&update.jid),
            until,
        }
    }

    pub fn pin(&self, update: &PinUpdate) -> WaEvent {
        WaEvent::Pinned {
            chat: self.jid(&update.jid),
            at: (update.action.pinned == Some(true)).then(|| update.timestamp.as_secs().max(1)),
        }
    }

    pub fn archive(&self, update: &ArchiveUpdate) -> WaEvent {
        WaEvent::Archived {
            chat: self.jid(&update.jid),
            archived: update.action.archived == Some(true),
        }
    }

    /// Follows a call from ringing to its end. Returns a message if nobody answered, here or on the phone.
    pub fn call(&mut self, call: &IncomingCall) -> Option<WaEvent> {
        match &call.action {
            CallAction::Offer {
                call_id, is_video, ..
            } => {
                // Who calls is said by the server in `call.from`; the caller writes the rest, so even a
                // group call goes to the chat with the caller.
                let from = self.jid(&call.from);
                if Some(&from) != self.me.as_ref() {
                    let ringing = Ringing {
                        from,
                        video: *is_video,
                        ts: call.timestamp.map_or_else(unix_now, |t| t.as_secs()),
                    };
                    self.ringing.insert(call_id.clone(), ringing);
                }
                None
            }
            CallAction::Terminate {
                call_id, reason, ..
            } => {
                let call = self.ringing.remove(call_id)?;
                // Answered or refused on another device.
                if reason.as_deref().is_some_and(|r| r.ends_with("_elsewhere")) {
                    return None;
                }
                Some(missed(call_id, call))
            }
            _ => None,
        }
    }

    /// A call that came while this PC was offline.
    pub fn missed_call(&mut self, call: &MissedCall) -> WaEvent {
        let from = self.jid(&call.from);
        let video = (self.ringing.remove(&call.call_id)).is_some_and(|r| r.video);
        let call_ended = Ringing {
            from,
            video,
            ts: call.timestamp.as_secs(),
        };
        missed(&call.call_id, call_ended)
    }

    pub fn history(&mut self, sync: &wa::HistorySync) -> Converted {
        let mut out = Converted::default();
        for pair in &sync.phone_number_to_lid_mappings {
            self.learn_strings(pair.pn_jid.as_deref(), pair.lid_jid.as_deref());
        }
        for c in &sync.conversations {
            self.learn_strings(Some(&c.id), c.lid_jid.as_deref());
            self.learn_strings(Some(&c.id), c.pn_jid.as_deref());
        }
        for person in &sync.pushnames {
            if let (Some(Ok(jid)), Some(name)) =
                (person.id.as_ref().map(|j| j.parse()), &person.pushname)
                && !name.is_empty()
            {
                let jid = self.jid(&jid);
                out.events.push(WaEvent::ContactName {
                    jid,
                    name: name.clone(),
                    saved: false,
                });
            }
        }
        for conversation in &sync.conversations {
            self.conversation(conversation, &mut out);
        }
        for (list, favorite) in [
            (&sync.recent_stickers, None),
            (&sync.favorite_stickers, Some(true)),
        ] {
            out.stickers
                .extend(list.iter().filter_map(|s| synced_sticker(s, favorite)));
        }
        out
    }

    fn learn_strings(&mut self, a: Option<&str>, b: Option<&str>) {
        if let (Some(Ok(a)), Some(Ok(b))) = (a.map(str::parse), b.map(str::parse)) {
            self.learn_pair(&a, &b);
        }
    }

    fn conversation(&mut self, c: &wa::Conversation, out: &mut Converted) {
        let Ok(raw_chat) = c.id.parse::<LibJid>() else {
            return;
        };
        if !is_chat(&raw_chat) {
            return;
        }
        let chat = self.jid(&raw_chat);
        out.events.push(WaEvent::ChatUpsert(Chat {
            jid: chat.clone(),
            name: [&c.name, &c.display_name]
                .into_iter()
                .flatten()
                .find(|n| !n.is_empty())
                .cloned()
                .unwrap_or_default(),
            is_group: raw_chat.is_group(),
            unread: c.unread_count.unwrap_or(0),
            last_ts: c
                .conversation_timestamp
                .or(c.last_msg_timestamp)
                .unwrap_or(0) as i64,
            last_preview: String::new(),
            muted: false,
            pinned: false,
            archived: false,
            left: false,
        }));
        if let Some(end) = c.mute_end_time.filter(|end| *end != 0) {
            out.events.push(WaEvent::Muted {
                chat: chat.clone(),
                until: mute_end(end as i64),
            });
        }
        let mut messages: Vec<_> = c
            .messages
            .iter()
            .filter_map(|entry| entry.message.as_option())
            .collect();
        // Oldest first, so that messages sent in the same second are stored in the right order.
        if let [first, .., last] = messages[..]
            && first.message_timestamp > last.message_timestamp
        {
            messages.reverse();
        }
        for web in messages {
            self.history_message(web, &raw_chat, &chat, out);
        }
    }

    fn history_message(
        &mut self,
        web: &wa::WebMessageInfo,
        raw_chat: &LibJid,
        chat: &Jid,
        out: &mut Converted,
    ) {
        let Some(key) = web.key.as_option() else {
            return;
        };
        let Some(id) = &key.id else { return };
        let from_me = key.from_me == Some(true);
        let participant = web
            .participant
            .as_ref()
            .or(key.participant.as_ref())
            .and_then(|p| p.parse::<LibJid>().ok());
        let (sender, raw_sender) = match (&participant, from_me, &self.me) {
            (Some(p), ..) => (self.jid(p), p.to_string()),
            (None, true, Some(me)) => (me.clone(), me.0.clone()),
            (None, true, None) => return,
            (None, false, _) => (chat.clone(), raw_chat.to_string()),
        };
        let ts = web.message_timestamp.unwrap_or(0) as i64;
        let status = match web.status {
            _ if !from_me => Ack::Delivered,
            Some(wa::web_message_info::Status::Read | wa::web_message_info::Status::Played) => {
                Ack::Read
            }
            Some(wa::web_message_info::Status::DeliveryAck) => Ack::Delivered,
            _ => Ack::Sent,
        };
        let empty = wa::Message::default();
        let msg = web.message.as_option().unwrap_or(&empty);
        let missed_call = missed_call_stub(web.message_stub_type);
        if missed_call.is_none() && !map::is_content(msg) {
            return;
        }
        let mut message = build(msg, id, chat.clone(), sender, from_me, ts, status);
        self.mention_by_phone(&mut message);
        if let Some(kind) = missed_call {
            message.kind = kind;
        }
        out.sources.push(Source {
            chat: chat.clone(),
            id: id.clone(),
            raw_chat: raw_chat.to_string(),
            raw_sender,
            from_me,
            payload: payload(msg),
        });
        out.events.push(WaEvent::History(message));
        for reaction in &web.reactions {
            let Some(key) = reaction.key.as_option() else {
                continue;
            };
            let by = match (key.from_me, &key.participant, &self.me) {
                (Some(true), _, Some(me)) => me.clone(),
                (_, Some(p), _) => match p.parse() {
                    Ok(p) => self.jid(&p),
                    Err(_) => continue,
                },
                _ => chat.clone(),
            };
            if let Some(emoji) = reaction.text.clone().filter(|e| !e.is_empty()) {
                out.events.push(WaEvent::Reaction {
                    chat: chat.clone(),
                    id: id.clone(),
                    from: by,
                    emoji,
                });
            }
        }
    }
}

fn missed(id: &str, call: Ringing) -> WaEvent {
    WaEvent::Message(Message {
        id: id.into(),
        chat: call.from.clone(),
        sender: call.from,
        from_me: false,
        ts: call.ts,
        kind: MessageKind::Call {
            video: call.video,
            missed: true,
        },
        text: None,
        quoted_id: None,
        media: None,
        status: Ack::Delivered,
        reactions: Vec::new(),
        edited: false,
        forwarded: false,
        origin: None,
    })
}

pub fn favorite_sticker(update: &FavoriteStickerUpdate) -> StickerSource {
    let a = &update.action;
    let mut m = wa::Message::default();
    let s = m.sticker_message.get_or_insert_default();
    s.url = a.url.clone();
    s.file_sha256 = BASE64_STANDARD
        .decode(&update.filehash)
        .ok()
        .map(Into::into);
    s.file_enc_sha256 = a.file_enc_sha256.clone();
    s.media_key = a.media_key.clone();
    s.mimetype = a.mimetype.clone();
    s.direct_path = a.direct_path.clone();
    s.file_length = a.file_length;
    (s.width, s.height, s.is_lottie) = (a.width, a.height, a.is_lottie);
    StickerSource {
        hash: update.filehash.clone(),
        payload: m.encode_to_vec(),
        favorite: Some(a.is_favorite == Some(true)),
        last_used: 0,
    }
}

fn synced_sticker(from: &wa::StickerMetadata, favorite: Option<bool>) -> Option<StickerSource> {
    let mut m = wa::Message::default();
    let s = m.sticker_message.get_or_insert_default();
    s.url = from.url.clone();
    s.file_sha256 = from.file_sha256.clone();
    s.file_enc_sha256 = from.file_enc_sha256.clone();
    s.media_key = from.media_key.clone();
    s.mimetype = from.mimetype.clone();
    s.direct_path = from.direct_path.clone();
    s.file_length = from.file_length;
    (s.width, s.height, s.is_lottie) = (from.width, from.height, from.is_lottie);
    Some(StickerSource {
        hash: BASE64_STANDARD.encode(from.file_sha256.as_ref()?),
        payload: m.encode_to_vec(),
        favorite,
        // Milliseconds here, seconds everywhere else.
        last_used: from.last_sticker_sent_ts.unwrap_or(0) / 1000,
    })
}

/// Status updates and channels are not part of this app.
fn is_chat(jid: &LibJid) -> bool {
    !jid.is_status_broadcast() && !jid.is_newsletter()
}

fn reaction_event(
    chat: &Jid,
    from: Jid,
    key: Option<&wa::MessageKey>,
    emoji: Option<&str>,
) -> Option<WaEvent> {
    let id = key?.id.clone()?;
    Some(WaEvent::Reaction {
        chat: chat.clone(),
        id,
        from,
        emoji: emoji.unwrap_or_default().into(),
    })
}

fn missed_call_stub(stub: Option<wa::web_message_info::StubType>) -> Option<MessageKind> {
    use wa::web_message_info::StubType::*;
    let video = match stub? {
        CALL_MISSED_VOICE | CALL_MISSED_GROUP_VOICE => false,
        CALL_MISSED_VIDEO | CALL_MISSED_GROUP_VIDEO => true,
        _ => return None,
    };
    Some(MessageKind::Call {
        video,
        missed: true,
    })
}

/// Unix seconds when a mute ends. WhatsApp sends milliseconds in some places and seconds in others, and a
/// negative number for "always".
fn mute_end(raw: i64) -> i64 {
    const MILLIS_FROM: i64 = 100_000_000_000;
    match raw {
        ..0 => i64::MAX,
        MILLIS_FROM.. => raw / 1000,
        _ => raw,
    }
}

pub fn payload(msg: &wa::Message) -> Option<Vec<u8>> {
    // With its secret, which the votes need.
    if crate::polls::poll(msg).is_some() {
        return Some(crate::polls::kept(msg).encode_to_vec());
    }
    map::media(msg).map(|_| msg.get_base_message().encode_to_vec())
}

fn source(chat: &Jid, id: &str, source: &MessageSource, msg: &wa::Message) -> Source {
    Source {
        chat: chat.clone(),
        id: id.into(),
        raw_chat: source.chat.to_string(),
        raw_sender: source.sender.to_user_jid().to_string(),
        from_me: source.is_from_me,
        payload: payload(msg),
    }
}

fn build(
    msg: &wa::Message,
    id: &str,
    chat: Jid,
    sender: Jid,
    from_me: bool,
    ts: i64,
    status: Ack,
) -> Message {
    Message {
        id: id.into(),
        chat,
        sender,
        from_me,
        ts,
        kind: map::to_kind(msg),
        text: map::text(msg),
        quoted_id: map::quoted_id(msg),
        media: map::media(msg),
        status,
        reactions: Vec::new(),
        edited: false,
        forwarded: map::forwarded(msg),
        origin: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::Timestamp;
    use whatsapp_rust::prelude::MessageBuilderExt;
    use whatsapp_rust::waproto::protobuf::MessageField;

    const PHONE: &str = "393331112222@s.whatsapp.net";
    const LID: &str = "100200300@lid";
    const GROUP: &str = "12036300@g.us";

    fn lib(s: &str) -> LibJid {
        s.parse().unwrap()
    }

    fn app(s: &str) -> Jid {
        Jid(s.into())
    }

    fn info(chat: &str, sender: &str, alt: Option<&str>) -> MessageInfo {
        let mut info = MessageInfo::default();
        info.id = "M1".into();
        info.timestamp = Timestamp::from_secs(1_700_000_000).unwrap();
        info.source.chat = lib(chat);
        info.source.sender = lib(sender);
        info.source.sender_alt = alt.map(lib);
        info.source.is_group = chat.ends_with("@g.us");
        info
    }

    fn receipt(chat: &str, kind: ReceiptType) -> Receipt {
        Receipt::builder()
            .source(info(chat, "100200300:40@lid", None).source)
            .message_ids(vec!["M1".into()])
            .timestamp(Timestamp::from_secs(1_700_000_050).unwrap())
            .r#type(kind)
            .offline(false)
            .build()
    }

    fn only_message(c: &Converted) -> &Message {
        let mut found = c.events.iter().filter_map(|e| match e {
            WaEvent::Message(m) | WaEvent::History(m) => Some(m),
            _ => None,
        });
        let first = found.next().expect("a message");
        assert!(found.next().is_none());
        first
    }

    #[test]
    fn one_person_with_two_addresses_is_one_chat() {
        let mut c = Converter::default();
        let by_lid = c.message(
            &wa::Message::text("a"),
            &info(LID, "100200300:7@lid", Some(PHONE)),
        );
        let by_phone = c.message(&wa::Message::text("b"), &info(PHONE, PHONE, None));

        assert_eq!(only_message(&by_lid).chat, app(PHONE));
        assert_eq!(only_message(&by_phone).chat, app(PHONE));
        // Receipts and reactions must go to the address the message really came from.
        assert_eq!(by_lid.sources[0].raw_chat, LID);
        assert_eq!(by_lid.sources[0].raw_sender, LID);
    }

    #[test]
    fn own_messages_say_which_device_wrote_them() {
        let mut c = Converter::default();
        let mut origin = |sender: &str, from_me: bool| {
            let mut i = info(PHONE, sender, None);
            i.source.is_from_me = from_me;
            only_message(&c.message(&wa::Message::text("a"), &i)).origin
        };
        assert_eq!(
            origin("393331112222:0@s.whatsapp.net", true),
            Some(Origin::Phone)
        );
        assert_eq!(
            origin("393331112222:5@s.whatsapp.net", true),
            Some(Origin::Device(5))
        );
        assert_eq!(origin(PHONE, false), None);
    }

    #[test]
    fn an_unknown_lid_is_kept_as_is() {
        let c = Converter::default();
        assert_eq!(c.jid(&lib("100200300:7@lid")), app(LID));
    }

    #[test]
    fn group_message_carries_its_sender_and_their_name() {
        let mut c = Converter::default();
        let mut i = info(GROUP, LID, Some(PHONE));
        i.push_name = "Anna".into();
        let out = c.message(&wa::Message::text("ciao"), &i);

        assert_eq!(
            out.events[0],
            WaEvent::ContactName {
                jid: app(PHONE),
                name: "Anna".into(),
                saved: false
            }
        );
        let m = only_message(&out);
        assert_eq!(
            (&m.chat, &m.sender, m.ts),
            (&app(GROUP), &app(PHONE), 1_700_000_000)
        );
        assert_eq!(out.sources[0].payload, None, "only media needs its payload");
    }

    #[test]
    fn mentions_by_private_id_become_phone_numbers() {
        let mut c = Converter::default();
        c.learn("100200300", "393331112222");
        let text = wa::Message::text("@100200300 and @999999999");
        let live = c.message(&text, &info(PHONE, PHONE, None));
        assert_eq!(
            only_message(&live).text.as_deref(),
            Some("@393331112222 and @999999999")
        );
    }

    #[test]
    fn media_payload_can_be_decoded_again() {
        let mut m = wa::Message::default();
        m.image_message.get_or_insert_default().direct_path = Some("/x".into());
        let out = Converter::default().message(&m, &info(PHONE, PHONE, None));
        let payload = out.sources[0].payload.as_ref().unwrap();
        assert_eq!(
            whatsapp_rust::waproto::codec::message_decode(payload).unwrap(),
            m
        );
    }

    #[test]
    fn reaction_targets_the_original_message() {
        let mut m = wa::Message::default();
        let r = m.reaction_message.get_or_insert_default();
        r.key.get_or_insert_default().id = Some("TARGET".into());
        r.text = Some("👍".into());
        let out = Converter::default().message(&m, &info(GROUP, PHONE, None));
        let expected = WaEvent::Reaction {
            chat: app(GROUP),
            id: "TARGET".into(),
            from: app(PHONE),
            emoji: "👍".into(),
        };
        assert_eq!(out.events, vec![expected]);
    }

    #[test]
    fn status_updates_are_ignored() {
        let out = Converter::default().message(
            &wa::Message::text("x"),
            &info("status@broadcast", PHONE, None),
        );
        assert!(out.sources.is_empty() && out.events.is_empty());
    }

    #[test]
    fn undecryptable_message_becomes_a_placeholder() {
        let out = Converter::default().undecryptable(&info(PHONE, PHONE, None));
        assert_eq!(
            only_message(&out).kind,
            MessageKind::Unsupported {
                type_name: UNDECRYPTABLE.into()
            }
        );
    }

    #[test]
    fn receipts() {
        let mut c = Converter::default();
        c.learn("100200300", "393331112222");
        let ack = |chat: &str, status| {
            vec![WaEvent::Ack {
                chat: app(chat),
                id: "M1".into(),
                status,
            }]
        };

        assert_eq!(
            c.receipt(&receipt(LID, ReceiptType::Delivered)),
            ack(PHONE, Ack::Delivered)
        );
        assert_eq!(
            c.receipt(&receipt(LID, ReceiptType::Read)),
            ack(PHONE, Ack::Read)
        );
        assert_eq!(
            c.receipt(&receipt(GROUP, ReceiptType::Read)),
            ack(GROUP, Ack::Delivered)
        );
        assert_eq!(
            c.receipt(&receipt(LID, ReceiptType::ReadSelf)),
            vec![WaEvent::ReadElsewhere {
                chat: app(PHONE),
                up_to_ts: 1_700_000_050
            }]
        );
        assert_eq!(c.receipt(&receipt(LID, ReceiptType::Sender)), vec![]);
    }

    #[test]
    fn mute_end_handles_every_form() {
        assert_eq!(mute_end(-1), i64::MAX);
        assert_eq!(mute_end(1_700_000_000), 1_700_000_000);
        assert_eq!(mute_end(1_700_000_000_000), 1_700_000_000);
    }

    #[test]
    fn missed_call_is_a_message_in_the_callers_chat() {
        let mut c = Converter::default();
        c.learn("100200300", "393331112222");
        let call = MissedCall::new(
            lib("100200300:3@lid"),
            "CALL".into(),
            Timestamp::from_secs(5).unwrap(),
            whatsapp_rust::types::call::MissedReason::Remote,
        );
        let WaEvent::Message(m) = c.missed_call(&call) else {
            panic!()
        };
        assert_eq!(
            (m.chat, m.kind),
            (
                app(PHONE),
                MessageKind::Call {
                    video: false,
                    missed: true
                }
            )
        );
    }

    #[test]
    fn synced_stickers_keep_their_kind_and_can_be_downloaded() {
        let sticker = |hash: &[u8], used| {
            let mut s = wa::StickerMetadata::default();
            s.file_sha256 = Some(hash.to_vec().into());
            s.direct_path = Some("/s".into());
            s.last_sticker_sent_ts = used;
            s
        };
        let mut sync = wa::HistorySync::default();
        sync.recent_stickers.push(sticker(b"a", Some(7_999)));
        sync.favorite_stickers.push(sticker(b"b", None));
        sync.favorite_stickers.push(wa::StickerMetadata::default());

        let found = Converter::default().history(&sync).stickers;

        assert_eq!(found.len(), 2, "one without a hash cannot be identified");
        assert_eq!(
            (
                found[0].hash.as_str(),
                found[0].favorite,
                found[0].last_used
            ),
            ("YQ==", None, 7)
        );
        assert_eq!(
            (
                found[1].hash.as_str(),
                found[1].favorite,
                found[1].last_used
            ),
            ("Yg==", Some(true), 0)
        );
        let message = whatsapp_rust::waproto::codec::message_decode(&found[0].payload).unwrap();
        assert_eq!(map::to_kind(&message), MessageKind::Sticker);
    }

    #[test]
    fn history_becomes_chats_and_already_counted_messages() {
        let web = |id: &str, from_me: bool, text: Option<&str>| {
            let mut w = wa::WebMessageInfo::default();
            let key = w.key.get_or_insert_default();
            key.id = Some(id.into());
            key.from_me = Some(from_me);
            w.message_timestamp = Some(100);
            if let Some(text) = text {
                w.message = MessageField::some(wa::Message::text(text));
            }
            w
        };
        let mut mine = web("A", true, Some("hi"));
        mine.status = Some(wa::web_message_info::Status::Read);
        let mut reaction = wa::Reaction::default();
        reaction.key.get_or_insert_default().from_me = Some(false);
        reaction.text = Some("❤️".into());
        mine.reactions.push(reaction);
        let mut call = web("B", false, None);
        call.message_stub_type = Some(wa::web_message_info::StubType::CALL_MISSED_VIDEO);
        let notice = web("C", false, None);

        let mut conversation = wa::Conversation::default();
        conversation.id = LID.into();
        conversation.pn_jid = Some(PHONE.into());
        conversation.name = Some("Anna".into());
        conversation.unread_count = Some(3);
        conversation.conversation_timestamp = Some(100);
        for w in [mine, call, notice] {
            let mut entry = wa::HistorySyncMsg::default();
            entry.message = MessageField::some(w);
            conversation.messages.push(entry);
        }
        let mut sync = wa::HistorySync::default();
        sync.conversations.push(conversation);
        let mut c = Converter::default();
        c.set_me(Some(&lib("39000@s.whatsapp.net")), Some(&lib("999@lid")));

        let out = c.history(&sync);

        let WaEvent::ChatUpsert(chat) = &out.events[0] else {
            panic!()
        };
        assert_eq!(
            (&chat.jid, chat.name.as_str(), chat.unread, chat.last_ts),
            (&app(PHONE), "Anna", 3, 100)
        );
        let WaEvent::History(hi) = &out.events[1] else {
            panic!()
        };
        assert_eq!(
            (&hi.sender, hi.status),
            (&app("39000@s.whatsapp.net"), Ack::Read)
        );
        let heart = WaEvent::Reaction {
            chat: app(PHONE),
            id: "A".into(),
            from: app(PHONE),
            emoji: "❤️".into(),
        };
        assert_eq!(out.events[2], heart);
        let WaEvent::History(missed) = &out.events[3] else {
            panic!()
        };
        assert_eq!(
            missed.kind,
            MessageKind::Call {
                video: true,
                missed: true
            }
        );
        assert_eq!(out.events.len(), 4, "system notices are not messages");
        assert_eq!(out.sources.len(), 2);
    }

    #[test]
    fn history_comes_out_oldest_first_whichever_way_it_is_sent() {
        let entry = |id: &str, ts: u64| {
            let mut web = wa::WebMessageInfo::default();
            let key = web.key.get_or_insert_default();
            key.id = Some(id.into());
            key.from_me = Some(false);
            web.message_timestamp = Some(ts);
            web.message.get_or_insert_default().conversation = Some(id.into());
            let mut entry = wa::HistorySyncMsg::default();
            entry.message = MessageField::some(web);
            entry
        };
        // "b" and "c" were sent in the same second: only their place in the list says which came first.
        let oldest_first = [entry("a", 1), entry("b", 2), entry("c", 2)];
        let newest_first = [entry("c", 2), entry("b", 2), entry("a", 1)];
        for messages in [oldest_first, newest_first] {
            let mut conversation = wa::Conversation::default();
            conversation.id = PHONE.into();
            conversation.messages = messages.into();
            let mut sync = wa::HistorySync::default();
            sync.conversations.push(conversation);

            let out = Converter::default().history(&sync);

            let ids: Vec<_> = out
                .events
                .iter()
                .filter_map(|e| match e {
                    WaEvent::History(m) => Some(m.id.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(ids, ["a", "b", "c"]);
        }
    }

    fn call(action: CallAction) -> IncomingCall {
        IncomingCall::builder()
            .from(lib("100200300@lid"))
            .stanza_id("S".into())
            .timestamp(Timestamp::from_secs(5).unwrap())
            .offline(false)
            .action(action)
            .build()
    }

    fn offer(id: &str, by: &str, group: Option<&str>) -> IncomingCall {
        call(CallAction::Offer {
            call_id: id.into(),
            call_creator: lib(by),
            caller_pn: None,
            caller_country_code: None,
            device_class: None,
            joinable: false,
            is_video: true,
            audio: vec![],
            group_jid: group.map(lib),
        })
    }

    fn end(id: &str, reason: Option<&str>) -> IncomingCall {
        call(CallAction::Terminate {
            call_id: id.into(),
            call_creator: lib("100200300@lid"),
            reason: reason.map(Into::into),
            duration: None,
            audio_duration: None,
        })
    }

    #[test]
    fn a_call_nobody_answered_becomes_a_message() {
        let mut c = Converter::default();
        c.learn("100200300", "393331112222");
        c.set_me(Some(&lib("399@s.whatsapp.net")), None);
        for (reason, missed) in [
            (None, true),
            (Some("timeout"), true),
            (Some("accepted_elsewhere"), false),
            (Some("rejected_elsewhere"), false),
        ] {
            assert_eq!(c.call(&offer("C", "100200300@lid", None)), None);
            let event = c.call(&end("C", reason));
            assert_eq!(event.is_some(), missed, "{reason:?}");
            if let Some(WaEvent::Message(m)) = event {
                let kind = MessageKind::Call {
                    video: true,
                    missed: true,
                };
                assert_eq!((m.chat, m.kind, m.ts), (app(PHONE), kind, 5));
            }
            assert_eq!(c.call(&end("C", None)), None, "only once");
        }
        let mut mine = offer("MINE", "399@s.whatsapp.net", None);
        mine.from = lib("399@s.whatsapp.net");
        c.call(&mine);
        assert_eq!(c.call(&end("MINE", None)), None);
    }

    #[test]
    fn edits_and_deletions_act_on_the_earlier_message() {
        use wa::message::protocol_message::Type;
        let change = |kind, text: Option<&str>| {
            let mut m = wa::Message::default();
            let p = m.protocol_message.get_or_insert_default();
            p.r#type = Some(kind);
            p.key.get_or_insert_default().id = Some("OLD".into());
            if let Some(text) = text {
                p.edited_message.get_or_insert_default().conversation = Some(text.into());
            }
            let out = Converter::default().message(&m, &info(PHONE, PHONE, None));
            assert!(out.sources.is_empty());
            out.events
        };
        assert_eq!(
            change(Type::MESSAGE_EDIT, Some("at 6")),
            [WaEvent::Edited {
                chat: app(PHONE),
                id: "OLD".into(),
                by: app(PHONE),
                text: "at 6".into()
            }]
        );
        assert_eq!(
            change(Type::REVOKE, None),
            [WaEvent::Deleted {
                chat: app(PHONE),
                id: "OLD".into(),
                by: app(PHONE),
            }]
        );
        assert!(change(Type::EPHEMERAL_SETTING, None).is_empty());
    }

    #[test]
    fn a_message_to_a_broadcast_list_is_in_the_chat_of_its_sender() {
        let mut info = info("123@broadcast", PHONE, None);
        info.source.broadcast_list_owner = Some(lib(PHONE));
        let mut m = wa::Message::default();
        m.conversation = Some("Buon Natale".into());
        let out = Converter::default().message(&m, &info);
        let Some(WaEvent::Message(message)) = out.events.last() else {
            panic!()
        };
        assert_eq!(message.chat, app(PHONE));
        assert_eq!(out.sources[0].chat, app(PHONE));
        assert_eq!(out.sources[0].raw_chat, "123@broadcast");
    }

    #[test]
    fn the_user_is_found_among_members_by_either_address() {
        let mut c = Converter::default();
        c.set_me(Some(&lib("399@s.whatsapp.net")), Some(&lib("555@lid")));
        let member = |jid: &str| vec![GroupParticipantInfo::builder().jid(lib(jid)).build()];
        assert!(c.includes_me(&member("555@lid")));
        assert!(c.includes_me(&member("399@s.whatsapp.net")));
        assert!(!c.includes_me(&member("556@lid")));
    }

    #[test]
    fn a_caller_cannot_pass_for_somebody_else() {
        let mut c = Converter::default();
        c.learn("100200300", "393331112222");
        // The server says who calls; the rest of the offer is written by the caller.
        c.call(&offer("C", "555@lid", None));
        let Some(WaEvent::Message(m)) = c.call(&end("C", None)) else {
            panic!()
        };
        assert_eq!((m.chat, m.sender), (app(PHONE), app(PHONE)));

        let mut lying = offer("D", "100200300@lid", Some("7@g.us"));
        if let CallAction::Offer { caller_pn, .. } = &mut lying.action {
            *caller_pn = Some(lib("399@s.whatsapp.net"));
        }
        c.call(&lying);
        // Nor does a caller nobody knows yet get to say which number is theirs.
        let mut unknown = lying.clone();
        unknown.from = lib("777@lid");
        c.call(&unknown);
        assert_eq!(c.jid(&lib("777@lid")), app("777@lid"));
        c.call(&lying);
        let Some(WaEvent::Message(m)) = c.call(&end("D", None)) else {
            panic!()
        };
        assert_eq!((m.chat, m.sender), (app(PHONE), app(PHONE)));
    }

    #[test]
    fn forwarded_messages_are_marked() {
        let mut m = wa::Message::default();
        let text = m.extended_text_message.get_or_insert_default();
        text.text = Some("hi".into());
        text.context_info.get_or_insert_default().is_forwarded = Some(true);
        let out = Converter::default().message(&m, &info(PHONE, PHONE, None));
        let Some(WaEvent::Message(message)) = out.events.last() else {
            panic!()
        };
        assert!(message.forwarded);
    }

    #[test]
    fn a_pin_acts_on_the_earlier_message() {
        use wa::message::pin_in_chat_message::Type;
        let pin = |kind, secs: Option<u32>| {
            let mut m = wa::Message::default();
            let p = m.pin_in_chat_message.get_or_insert_default();
            p.r#type = Some(kind);
            p.key.get_or_insert_default().id = Some("OLD".into());
            m.message_context_info
                .get_or_insert_default()
                .message_add_on_duration_in_secs = secs;
            Converter::default()
                .message(&m, &info(PHONE, PHONE, None))
                .events
        };
        let until = 1_700_000_000 + 86_400;
        let pinned = WaEvent::MessagePinned {
            chat: app(PHONE),
            id: "OLD".into(),
            until,
        };
        assert_eq!(pin(Type::PIN_FOR_ALL, Some(86_400)), [pinned]);
        let week = 1_700_000_000 + 7 * 86_400;
        let pinned = WaEvent::MessagePinned {
            chat: app(PHONE),
            id: "OLD".into(),
            until: week,
        };
        assert_eq!(pin(Type::PIN_FOR_ALL, None), [pinned]);
        let unpinned = WaEvent::MessageUnpinned {
            chat: app(PHONE),
            id: "OLD".into(),
        };
        assert_eq!(pin(Type::UNPIN_FOR_ALL, None), [unpinned]);
    }
}
