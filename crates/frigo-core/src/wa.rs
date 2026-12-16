//! The boundary between the app and whichever library talks to WhatsApp.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::mpsc::Sender;
use tokio::sync::oneshot;

use crate::model::{Ack, Chat, Jid, Message};

#[derive(Debug, Clone, PartialEq)]
pub enum WaEvent {
    /// QR payload to render.
    Qr(String),
    Connected,
    Disconnected {
        reason: String,
        /// False when trying again is pointless until the user does something.
        retry: bool,
    },
    LoggedOut,
    /// Names, groups and chats from history sync.
    ChatUpsert(Chat),
    /// The name of a person or group. `saved` means it comes from the user's address book, which beats the
    /// name people choose for themselves.
    ContactName {
        jid: Jid,
        name: String,
        saved: bool,
    },
    /// Notifications are off until this Unix time: 0 when not muted, `i64::MAX` for always.
    Muted {
        chat: Jid,
        until: i64,
    },
    /// `at` is when the chat was pinned; `None` when it no longer is.
    Pinned {
        chat: Jid,
        at: Option<i64>,
    },
    Archived {
        chat: Jid,
        archived: bool,
    },
    /// Every group the user is in.
    Groups(Vec<Jid>),
    LeftGroup(Jid),
    JoinedGroup(Jid),
    /// A person or group has a new profile picture, or none any more.
    PictureChanged(Jid),
    /// New, or missed while offline.
    Message(Message),
    /// From history sync: already accounted for in the chat's unread count, never notified.
    History(Message),
    Ack {
        chat: Jid,
        id: String,
        status: Ack,
    },
    /// An empty `emoji` removes the reaction.
    Reaction {
        chat: Jid,
        id: String,
        from: Jid,
        emoji: String,
    },
    /// `by` changed the text of a message. Counts only if they wrote it.
    Edited {
        chat: Jid,
        id: String,
        by: Jid,
        text: String,
    },
    /// `by` took a message back. Counts only if they wrote it.
    Deleted {
        chat: Jid,
        id: String,
        by: Jid,
    },
    /// A message pinned at the top of a chat, for everybody, until a time.
    MessagePinned {
        chat: Jid,
        id: String,
        until: i64,
    },
    MessageUnpinned {
        chat: Jid,
        id: String,
    },
    /// A vote in a poll. No options takes it back.
    Voted {
        chat: Jid,
        poll_id: String,
        voter: Jid,
        from_me: bool,
        options: Vec<String>,
        ts: i64,
    },
    Checkpoint(Checkpoint),
    /// The chat was read on the phone.
    ReadElsewhere {
        chat: Jid,
        up_to_ts: i64,
    },
}

/// Tells whoever sent the events when all those before this one are stored.
#[derive(Debug, Clone)]
pub struct Checkpoint(Arc<Mutex<Option<oneshot::Sender<()>>>>);

impl Checkpoint {
    pub fn new() -> (Self, oneshot::Receiver<()>) {
        let (reached, wait) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(reached)))), wait)
    }

    pub fn reached(&self) {
        let sender = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(sender) = sender {
            // Nobody waits any more if the connection has ended.
            let _ = sender.send(());
        }
    }
}

impl PartialEq for Checkpoint {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The profile picture of a person or group.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    /// Stored in the file asked for; this is its id.
    Saved(String),
    /// Still the one already known.
    Unchanged,
    /// There is none, or the user may not see it.
    None,
}

#[async_trait]
pub trait WaClient: Send + Sync {
    /// Starts connecting. `events` is closed when the connection has ended for good.
    async fn connect(&self, events: Sender<WaEvent>) -> Result<()>;
    /// The user's own address, once the account is linked.
    fn me(&self) -> Option<Jid>;
    /// An id for a message about to be sent.
    fn new_id(&self) -> Result<String>;
    async fn send_text(&self, chat: &Jid, id: &str, text: &str, quoted: Option<&str>)
    -> Result<()>;
    async fn send_media(
        &self,
        chat: &Jid,
        id: &str,
        path: &Path,
        caption: Option<&str>,
        quoted: Option<&str>,
    ) -> Result<()>;
    /// `path` is a WebP file.
    async fn send_sticker(
        &self,
        chat: &Jid,
        id: &str,
        path: &Path,
        quoted: Option<&str>,
    ) -> Result<()>;
    /// The user's stickers that WhatsApp still has.
    async fn available_stickers(&self) -> Result<Vec<String>>;
    /// Fetches one of the user's stickers.
    async fn download_sticker(&self, hash: &str, dest: &Path) -> Result<()>;
    async fn download_media(&self, msg: &Message, dest: &Path) -> Result<()>;
    async fn mark_read(&self, chat: &Jid, ids: &[String]) -> Result<()>;
    /// Sends a message of `chat` on to `to`, as WhatsApp's forwarding does, with the id `new_id`.
    async fn forward(&self, chat: &Jid, id: &str, to: &Jid, new_id: &str) -> Result<()>;
    /// Pins a message at the top of a chat for everybody, for so many seconds; `None` unpins it.
    async fn pin_message(&self, chat: &Jid, id: &str, secs: Option<u32>) -> Result<()>;
    /// The members of a group, the user too. Tagged in a text as `@` and their number.
    async fn group_members(&self, group: &Jid) -> Result<Vec<Jid>>;
    /// Sends a poll. Returns its id.
    async fn create_poll(
        &self,
        chat: &Jid,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<String>;
    /// Votes in a poll; no options takes the vote back.
    async fn vote(&self, chat: &Jid, poll_id: &str, options: &[String]) -> Result<()>;
    /// Takes back one of the user's own messages, for everybody in the chat.
    async fn delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()>;
    /// Changes the text of one of the user's own text messages.
    async fn edit(&self, chat: &Jid, id: &str, text: &str) -> Result<()>;
    /// An empty `emoji` removes the reaction.
    async fn react(&self, chat: &Jid, id: &str, emoji: &str) -> Result<()>;
    /// `known` is the id of the picture already stored.
    async fn picture(&self, jid: &Jid, known: Option<&str>, dest: &Path) -> Result<Picture>;
    /// Like everything below, also changes it on the user's phone.
    async fn set_pinned(&self, chat: &Jid, pinned: bool) -> Result<()>;
    async fn set_archived(&self, chat: &Jid, archived: bool) -> Result<()>;
    /// `until` is in Unix seconds: 0 to hear the chat again, `i64::MAX` for always.
    async fn set_muted(&self, chat: &Jid, until: i64) -> Result<()>;
    async fn leave_group(&self, group: &Jid) -> Result<()>;
    /// Like `group_members`, asked of WhatsApp now and not remembered from before.
    async fn group_members_now(&self, group: &Jid) -> Result<Vec<Jid>> {
        self.group_members(group).await
    }
    /// Makes a group with only the user in it, and returns its address.
    async fn create_group(&self, subject: &str) -> Result<Jid>;
    async fn logout(&self) -> Result<()>;
}
