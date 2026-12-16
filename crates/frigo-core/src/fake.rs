//! A scripted stand-in for WhatsApp, for tests.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Result, bail};
use async_trait::async_trait;
use tokio::sync::mpsc::Sender;

use crate::model::{Jid, Message};
use crate::wa::{Picture, WaClient, WaEvent};

pub struct FakeWaClient {
    script: Vec<WaEvent>,
    /// Chat and text of every send; for media, the caption or else the path.
    pub sent: Mutex<Vec<(Jid, String)>>,
    /// Ids of each call to `mark_read`.
    pub read: Mutex<Vec<Vec<String>>>,
    pub connects: AtomicU32,
    /// How often a profile picture was asked for. Everybody has the picture with id "1".
    pub pictures: AtomicU32,
    /// Hashes of the stickers that can be downloaded.
    pub stickers: Vec<String>,
    pub sticker_downloads: AtomicU32,
    ids: AtomicU32,
    pub fail_sends: bool,
    /// Sends never end, as when WhatsApp doesn't confirm them.
    pub never_answers: bool,
    pub fail_downloads: bool,
    /// Groups with only the user in them: those it made, and those a test adds. Others have three people.
    pub alone: Mutex<Vec<Jid>>,
    /// Calls to `group_members_now`.
    pub asked_members: AtomicU32,
}

impl FakeWaClient {
    pub fn new(script: Vec<WaEvent>) -> Self {
        Self {
            script,
            sent: Mutex::default(),
            read: Mutex::default(),
            connects: AtomicU32::new(0),
            pictures: AtomicU32::new(0),
            stickers: Vec::new(),
            sticker_downloads: AtomicU32::new(0),
            ids: AtomicU32::new(0),
            fail_sends: false,
            never_answers: false,
            fail_downloads: false,
            alone: Mutex::default(),
            asked_members: AtomicU32::new(0),
        }
    }

    async fn record(&self, chat: &Jid, text: String) -> Result<()> {
        if self.never_answers {
            std::future::pending::<()>().await;
        }
        if self.fail_sends {
            bail!("scripted send failure");
        }
        self.sent.lock().unwrap().push((chat.clone(), text));
        Ok(())
    }
}

#[async_trait]
impl WaClient for FakeWaClient {
    async fn connect(&self, events: Sender<WaEvent>) -> Result<()> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        for event in &self.script {
            events.send(event.clone()).await?;
        }
        Ok(())
    }

    fn me(&self) -> Option<Jid> {
        Some(Jid("me@s.whatsapp.net".into()))
    }

    fn new_id(&self) -> Result<String> {
        Ok(format!("fake-{}", self.ids.fetch_add(1, Ordering::SeqCst)))
    }

    async fn send_text(
        &self,
        chat: &Jid,
        _id: &str,
        text: &str,
        _quoted: Option<&str>,
    ) -> Result<()> {
        self.record(chat, text.to_string()).await
    }

    async fn send_media(
        &self,
        chat: &Jid,
        _id: &str,
        path: &Path,
        caption: Option<&str>,
        _quoted: Option<&str>,
    ) -> Result<()> {
        let text = caption.map_or_else(|| path.display().to_string(), str::to_string);
        self.record(chat, text).await
    }

    async fn send_sticker(
        &self,
        chat: &Jid,
        _id: &str,
        path: &Path,
        _quoted: Option<&str>,
    ) -> Result<()> {
        self.record(chat, format!("sticker {}", path.display()))
            .await
    }

    async fn available_stickers(&self) -> Result<Vec<String>> {
        Ok(self.stickers.clone())
    }

    async fn download_sticker(&self, _hash: &str, dest: &Path) -> Result<()> {
        self.sticker_downloads.fetch_add(1, Ordering::SeqCst);
        if self.fail_downloads {
            bail!("scripted download failure");
        }
        Ok(std::fs::write(dest, b"fake sticker")?)
    }

    async fn download_media(&self, _msg: &Message, dest: &Path) -> Result<()> {
        if self.fail_downloads {
            bail!("scripted download failure");
        }
        Ok(std::fs::write(dest, b"fake media")?)
    }

    async fn mark_read(&self, _chat: &Jid, ids: &[String]) -> Result<()> {
        self.read.lock().unwrap().push(ids.to_vec());
        Ok(())
    }

    async fn forward(&self, _chat: &Jid, id: &str, to: &Jid, _new_id: &str) -> Result<()> {
        self.record(to, format!("forwarded {id}")).await
    }

    async fn pin_message(&self, chat: &Jid, id: &str, secs: Option<u32>) -> Result<()> {
        self.record(chat, format!("pinned {id} {secs:?}")).await
    }

    async fn group_members(&self, group: &Jid) -> Result<Vec<Jid>> {
        if self.alone.lock().unwrap().contains(group) {
            return Ok(vec![Jid("me@s.whatsapp.net".into())]);
        }
        Ok(["391", "392", "me"]
            .map(|n| Jid(format!("{n}@s.whatsapp.net")))
            .to_vec())
    }

    async fn create_poll(
        &self,
        chat: &Jid,
        question: &str,
        _options: &[String],
        _multiple: bool,
    ) -> Result<String> {
        self.record(chat, format!("poll {question}")).await?;
        Ok(format!("poll-{}", self.ids.fetch_add(1, Ordering::SeqCst)))
    }

    async fn vote(&self, chat: &Jid, poll_id: &str, options: &[String]) -> Result<()> {
        self.record(chat, format!("vote {poll_id} {options:?}"))
            .await
    }

    async fn delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()> {
        self.record(chat, format!("deleted {id}")).await
    }

    async fn edit(&self, chat: &Jid, id: &str, text: &str) -> Result<()> {
        self.record(chat, format!("edited {id} {text}")).await
    }

    async fn react(&self, _chat: &Jid, _id: &str, _emoji: &str) -> Result<()> {
        Ok(())
    }

    async fn picture(&self, _jid: &Jid, known: Option<&str>, dest: &Path) -> Result<Picture> {
        self.pictures.fetch_add(1, Ordering::SeqCst);
        if self.fail_downloads {
            bail!("scripted picture failure");
        }
        if known == Some("1") {
            return Ok(Picture::Unchanged);
        }
        std::fs::write(dest, b"picture")?;
        Ok(Picture::Saved("1".into()))
    }

    async fn set_pinned(&self, _chat: &Jid, _pinned: bool) -> Result<()> {
        Ok(())
    }

    async fn set_archived(&self, _chat: &Jid, _archived: bool) -> Result<()> {
        Ok(())
    }

    async fn set_muted(&self, _chat: &Jid, _until: i64) -> Result<()> {
        Ok(())
    }

    async fn leave_group(&self, _group: &Jid) -> Result<()> {
        Ok(())
    }

    async fn group_members_now(&self, group: &Jid) -> Result<Vec<Jid>> {
        self.asked_members.fetch_add(1, Ordering::SeqCst);
        self.group_members(group).await
    }

    async fn create_group(&self, subject: &str) -> Result<Jid> {
        let group = Jid("100@g.us".into());
        self.record(&group, format!("created group {subject}"))
            .await?;
        self.alone.lock().unwrap().push(group.clone());
        Ok(group)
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
        let (first, second) = (fake.new_id().unwrap(), fake.new_id().unwrap());
        fake.send_text(&me, &first, "hello", None).await.unwrap();
        fake.send_text(&me, &second, "again", None).await.unwrap();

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
            edited: false,
            forwarded: false,
            origin: None,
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
