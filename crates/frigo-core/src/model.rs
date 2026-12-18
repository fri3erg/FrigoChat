use serde::{Deserialize, Serialize};

/// A WhatsApp address, e.g. `39333...@s.whatsapp.net`, or `...@g.us` for groups.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Jid(pub String);

impl Jid {
    pub fn is_group(&self) -> bool {
        self.0.ends_with("@g.us")
    }

    /// False only if these are surely two people. WhatsApp has two kinds of address for each person, the
    /// phone number and a private id, and it is not always known which belong together.
    pub fn may_be(&self, other: &Jid) -> bool {
        let kind = |jid: &Jid| jid.0.split_once('@').map(|(_, kind)| kind.to_string());
        self == other || kind(self) != kind(other)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub jid: Jid,
    pub name: String,
    pub is_group: bool,
    pub unread: u32,
    /// Unix seconds, like every timestamp in this crate.
    pub last_ts: i64,
    pub last_preview: String,
    pub muted: bool,
    pub pinned: bool,
    pub archived: bool,
    /// A group the user is no longer in.
    pub left: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageKind {
    Text,
    Image,
    Video,
    Sticker,
    Document {
        file_name: String,
    },
    VoiceNote {
        secs: u32,
    },
    Audio,
    Call {
        video: bool,
        missed: bool,
    },
    /// The sender took it back.
    Deleted,
    Poll {
        question: String,
        options: Vec<String>,
        /// Whether several options may be chosen.
        multiple: bool,
    },
    Unsupported {
        type_name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaState {
    NotDownloaded,
    Downloading,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaRef {
    pub mime: String,
    pub size: u64,
    pub local_path: Option<String>,
    pub state: MediaState,
}

/// Delivery status. Ordered: a later variant is further along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ack {
    /// Could not be sent. The numbers are stored in the database.
    Failed = -1,
    Pending = 0,
    Sent = 1,
    Delivered = 2,
    Read = 3,
}

/// Where one of the user's own messages was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Their phone, WhatsApp's device 0.
    Phone,
    /// This FrigoChat.
    Here,
    /// Another linked device, stored before FrigoChat noted which one: never counts.
    Other,
    /// An assistant, through the tools: never the user's own words.
    Assistant,
    /// Another linked device, with WhatsApp's number for it (the phone is 0).
    Device(u16),
}

impl Origin {
    /// As kept in the database.
    pub fn stored(self) -> String {
        match self {
            Origin::Phone => "phone".into(),
            Origin::Here => "here".into(),
            Origin::Other => "other".into(),
            Origin::Assistant => "assistant".into(),
            Origin::Device(number) => format!("device:{number}"),
        }
    }

    pub fn parse(s: &str) -> Option<Origin> {
        match s {
            "phone" => Some(Origin::Phone),
            "here" => Some(Origin::Here),
            "other" => Some(Origin::Other),
            "assistant" => Some(Origin::Assistant),
            _ => s.strip_prefix("device:")?.parse().ok().map(Origin::Device),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub chat: Jid,
    pub sender: Jid,
    pub from_me: bool,
    pub ts: i64,
    pub kind: MessageKind,
    /// Body, or caption for media.
    pub text: Option<String>,
    pub quoted_id: Option<String>,
    pub media: Option<MediaRef>,
    pub status: Ack,
    pub reactions: Vec<(Jid, String)>,
    /// The sender changed the text later.
    #[serde(default)]
    pub edited: bool,
    /// Passed on from another chat.
    #[serde(default)]
    pub forwarded: bool,
    /// Where the user's own message was written; `None` when not known or not theirs.
    #[serde(default)]
    pub origin: Option<Origin>,
}

/// `type_name` of a message that could not be decrypted. The readable one may follow under the same id.
pub const UNDECRYPTABLE: &str = "undecryptable";

#[cfg(test)]
mod tests {
    use super::Origin;

    #[test]
    fn an_origin_is_stored_and_read_back_with_its_device() {
        for origin in [
            Origin::Phone,
            Origin::Here,
            Origin::Other,
            Origin::Assistant,
            Origin::Device(5),
        ] {
            assert_eq!(Origin::parse(&origin.stored()), Some(origin));
        }
        assert_eq!(Origin::Device(12).stored(), "device:12");
        assert_eq!(Origin::parse("device:x"), None);
    }
}
