//! A scripted stand-in for WhatsApp, for tests.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, bail};
use async_trait::async_trait;
use tokio::sync::mpsc::Sender;

use crate::model::{Jid, Message};
use crate::wa::{WaClient, WaEvent};

pub struct FakeWaClient {
    script: Vec<WaEvent>,
    /// Chat and text of every send; for media, the caption or else the path.
    pub sent: Mutex<Vec<(Jid, String)>>,
    pub fail_downloads: bool,
}

impl FakeWaClient {
    pub fn new(script: Vec<WaEvent>) -> Self {
        Self {
            script,
            sent: Mutex::new(Vec::new()),
            fail_downloads: false,
        }
    }

    fn record(&self, chat: &Jid, text: String) -> String {
        let mut sent = self.sent.lock().unwrap();
        sent.push((chat.clone(), text));
        format!("fake-{}", sent.len())
    }
}

#[async_trait]
impl WaClient for FakeWaClient {
    async fn connect(&self, events: Sender<WaEvent>) -> Result<()> {
        for event in &self.script {
            events.send(event.clone()).await?;
        }
        Ok(())
    }

    async fn send_text(&self, chat: &Jid, text: &str, _quoted: Option<&str>) -> Result<String> {
        Ok(self.record(chat, text.to_string()))
    }

    async fn send_media(&self, chat: &Jid, path: &Path, caption: Option<&str>) -> Result<String> {
        let text = caption.map_or_else(|| path.display().to_string(), str::to_string);
        Ok(self.record(chat, text))
    }

    async fn send_sticker(&self, chat: &Jid, path: &Path) -> Result<String> {
        Ok(self.record(chat, path.display().to_string()))
    }

    async fn download_media(&self, _msg: &Message, dest: &Path) -> Result<()> {
        if self.fail_downloads {
            bail!("scripted download failure");
        }
        Ok(std::fs::write(dest, b"fake media")?)
    }

    async fn mark_read(&self, _chat: &Jid, _ids: &[String]) -> Result<()> {
        Ok(())
    }

    async fn react(&self, _chat: &Jid, _id: &str, _emoji: &str) -> Result<()> {
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Ack, MediaRef, MediaState, MessageKind};

    #[tokio::test]
    async fn fake_emits_scripted_events_and_records_sends() {
        let script = vec![WaEvent::Qr("code".into()), WaEvent::Connected];
        let fake = FakeWaClient::new(script.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);

        fake.connect(tx).await.unwrap();
        let me = Jid("me@s.whatsapp.net".into());
        let first = fake.send_text(&me, "hello", None).await.unwrap();
        let second = fake.send_text(&me, "again", None).await.unwrap();

        assert_eq!(rx.recv().await, Some(script[0].clone()));
        assert_eq!(rx.recv().await, Some(script[1].clone()));
        assert_eq!(
            *fake.sent.lock().unwrap(),
            vec![(me.clone(), "hello".to_string()), (me, "again".to_string())]
        );
        assert_ne!(first, second, "every sent message needs its own id");
    }

    #[tokio::test]
    async fn fake_download_writes_a_file_or_fails_on_request() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("photo.jpg");
        let chat = Jid("a@s.whatsapp.net".into());
        let msg = Message {
            id: "1".into(),
            chat: chat.clone(),
            sender: chat,
            from_me: false,
            ts: 0,
            kind: MessageKind::Image,
            text: None,
            quoted_id: None,
            media: Some(MediaRef {
                mime: "image/jpeg".into(),
                size: 1,
                local_path: None,
                state: MediaState::NotDownloaded,
            }),
            status: Ack::Delivered,
            reactions: vec![],
        };
        let mut fake = FakeWaClient::new(vec![]);

        fake.fail_downloads = true;
        assert!(fake.download_media(&msg, &dest).await.is_err());
        assert!(!dest.exists());

        fake.fail_downloads = false;
        fake.download_media(&msg, &dest).await.unwrap();
        assert!(dest.exists());
    }
}
