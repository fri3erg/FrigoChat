//! An app without a window or WhatsApp.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use frigo_core::fake::FakeWaClient;
use frigo_core::model::{Ack, Jid, MediaRef, MediaState, Message, MessageKind};
use frigo_core::wa::WaEvent;
use frigo_core::{db, sync};
use frigo_runtime::Runtime;

use crate::refs::Refs;
use crate::{Agent, Desk, Draft};

pub const ANNA: &str = "391@s.whatsapp.net";

#[derive(Default)]
pub struct FakeDesk {
    pub drafts: Mutex<Vec<Draft>>,
    pub asked: Mutex<Vec<Draft>>,
    /// What it answers to both.
    pub refuses: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl Desk for FakeDesk {
    async fn draft(&self, draft: Draft) -> Result<bool> {
        self.drafts.lock().unwrap().push(draft);
        Ok(!self.refuses.load(std::sync::atomic::Ordering::SeqCst))
    }
    async fn confirm(&self, ask: Draft) -> Result<bool> {
        self.asked.lock().unwrap().push(ask);
        Ok(!self.refuses.load(std::sync::atomic::Ordering::SeqCst))
    }
}

pub struct TestApp {
    pub agent: Arc<Agent>,
    pub desk: Arc<FakeDesk>,
    pub fake: Arc<FakeWaClient>,
    pub dir: tempfile::TempDir,
}

impl TestApp {
    pub fn new(messages: Vec<Message>) -> Self {
        Self::with(FakeWaClient::new(vec![]), messages)
    }

    pub fn with(fake: FakeWaClient, messages: Vec<Message>) -> Self {
        // Not the usual name, which starts with a dot like a private folder.
        let dir = tempfile::Builder::new().prefix("frigo").tempdir().unwrap();
        let conn = db::open(&dir.path().join("t.db")).unwrap();
        for message in messages {
            sync::apply(&conn, WaEvent::Message(message), None).unwrap();
        }
        let (fake, desk) = (Arc::new(fake), Arc::new(FakeDesk::default()));
        let media = dir.path().join("media");
        let runtime = Runtime::new(fake.clone(), &dir.path().join("t.db"), media, |_| {}).unwrap();
        let agent = Agent::new(runtime, desk.clone(), vec![dir.path().join("documents")]);
        Self {
            agent,
            desk,
            fake,
            dir,
        }
    }

    pub fn conn(&self) -> rusqlite::Connection {
        db::open(&self.dir.path().join("t.db")).unwrap()
    }

    pub fn name(&self, jid: &str, name: &str) {
        let event = WaEvent::ContactName {
            jid: Jid(jid.into()),
            name: name.into(),
            saved: true,
        };
        sync::apply(&self.conn(), event, None).unwrap();
    }

    pub fn chat(&self, jid: &str) -> String {
        group(jid)
    }
}

/// The reference of a chat.
pub fn group(jid: &str) -> String {
    Refs::chat(&Jid(jid.into()))
}

pub fn text(id: &str, chat: &str, text: &str, ts: i64) -> Message {
    Message {
        id: id.into(),
        chat: Jid(chat.into()),
        sender: Jid(chat.into()),
        from_me: false,
        ts,
        kind: MessageKind::Text,
        text: Some(text.into()),
        quoted_id: None,
        media: None,
        status: Ack::Delivered,
        reactions: vec![],
        edited: false,
    }
}

pub fn media(mime: &str) -> MediaRef {
    MediaRef {
        mime: mime.into(),
        size: 10,
        local_path: None,
        state: MediaState::NotDownloaded,
    }
}
