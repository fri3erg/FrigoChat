//! The boundary between the app and whichever library talks to WhatsApp.

use std::path::Path;

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::mpsc::Sender;

use crate::model::{Ack, Chat, Jid, Message};

#[derive(Debug, Clone, PartialEq)]
pub enum WaEvent {
    /// QR payload to render.
    Qr(String),
    Connected,
    Disconnected {
        reason: String,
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
    /// The chat was read on the phone.
    ReadElsewhere {
        chat: Jid,
        up_to_ts: i64,
    },
}

#[async_trait]
pub trait WaClient: Send + Sync {
    async fn connect(&self, events: Sender<WaEvent>) -> Result<()>;
    /// Returns the new message's id, as do the other sends.
    async fn send_text(&self, chat: &Jid, text: &str, quoted: Option<&str>) -> Result<String>;
    async fn send_media(&self, chat: &Jid, path: &Path, caption: Option<&str>) -> Result<String>;
    /// `path` is a WebP file.
    async fn send_sticker(&self, chat: &Jid, path: &Path) -> Result<String>;
    async fn download_media(&self, msg: &Message, dest: &Path) -> Result<()>;
    async fn mark_read(&self, chat: &Jid, ids: &[String]) -> Result<()>;
    /// An empty `emoji` removes the reaction.
    async fn react(&self, chat: &Jid, id: &str, emoji: &str) -> Result<()>;
    async fn logout(&self) -> Result<()>;
}
