//! Keeps WhatsApp, the database and the interface in step. Knows nothing about windows, so it can be tested
//! without one.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use frigo_core::db::messages::Gallery;
use frigo_core::db::pictures::{self, Known};
use frigo_core::db::stickers::{self, Sticker};
use frigo_core::db::views::{self, MessageView};
use frigo_core::db::{self, chats, contacts, emojis, kv, messages, search};
use frigo_core::media::outgoing;
use frigo_core::model::{Ack, Chat, Jid, MediaRef, MediaState, Message, MessageKind, Origin};
use frigo_core::sync::{self, ConnState, UiEvent};
use frigo_core::unix_now;
use frigo_core::wa::{Picture, WaClient, WaEvent};
use rusqlite::Connection;
use tokio::sync::mpsc::Receiver;
use tokio::sync::{Notify, Semaphore};

/// The name of the user's chat with themselves.
const OWN_CHAT: &str = "Me (notes to self)";
/// Where the user's address is kept, for when there is no connection.
use frigo_core::db::kv::OWN_ADDRESS;
/// How long WhatsApp lets a message be deleted for everybody.
const DELETE_WITHIN_SECS: i64 = 2 * 86_400 + 12 * 3_600;
/// How long after sending WhatsApp lets a message be edited.
const EDIT_WITHIN_SECS: i64 = 15 * 60;
/// WhatsApp's own limit.
const FORWARD_TO: usize = 5;
const PIN_SECS: [u32; 3] = [86_400, 604_800, 2_592_000];
const FORWARD_PAUSE: Duration = Duration::from_secs(1);
/// Somebody who can be tagged in a group.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Member {
    pub jid: Jid,
    /// What follows the `@` in the text of a message.
    pub tag: String,
    pub name: String,
}

const EVENTS_PER_TRANSACTION: usize = 200;
const PARALLEL_DOWNLOADS: usize = 4;
/// Pictures change rarely, and WhatsApp says when those of contacts do.
const PICTURE_SECS: i64 = 7 * 24 * 3600;
/// Between two requests for pictures, so that scrolling through the chats doesn't flood WhatsApp.
const PICTURE_PAUSE: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 250 });
/// After WhatsApp refuses one.
const PICTURE_BACKOFF: Duration = Duration::from_secs(120);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(300);

pub struct Runtime {
    client: Arc<dyn WaClient>,
    media_dir: PathBuf,
    ui: Box<dyn Fn(UiEvent) + Send + Sync>,
    /// Separate connections, so the interface never waits for a large sync to be stored.
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
    screen: Mutex<Screen>,
    status: Mutex<Option<UiEvent>>,
    outbox: Mutex<VecDeque<Message>>,
    sending: tokio::sync::Mutex<()>,
    downloading: Mutex<HashSet<(Jid, String)>>,
    download_slots: Semaphore,
    retry_now: Notify,
    fetching_stickers: AtomicBool,
    /// Until when not to ask for pictures. Held while asking: one at a time.
    pictures_from: tokio::sync::Mutex<Option<Instant>>,
}

#[derive(Default)]
struct Screen {
    open_chat: Option<Jid>,
    focused: bool,
}

impl Screen {
    /// The chat the user is looking at.
    fn active(&self) -> Option<&Jid> {
        self.open_chat.as_ref().filter(|_| self.focused)
    }
}

impl Runtime {
    /// `ui` receives everything the interface must react to.
    pub fn new(
        client: Arc<dyn WaClient>,
        db_path: &Path,
        media_dir: PathBuf,
        ui: impl Fn(UiEvent) + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        let writer = db::open(db_path)?;
        messages::recover(&writer)?;
        Ok(Arc::new(Self {
            client,
            media_dir,
            ui: Box::new(ui),
            writer: Mutex::new(writer),
            reader: Mutex::new(db::open(db_path)?),
            screen: Mutex::default(),
            status: Mutex::default(),
            outbox: Mutex::default(),
            sending: tokio::sync::Mutex::default(),
            downloading: Mutex::default(),
            download_slots: Semaphore::new(PARALLEL_DOWNLOADS),
            retry_now: Notify::new(),
            fetching_stickers: AtomicBool::new(false),
            pictures_from: tokio::sync::Mutex::default(),
        }))
    }

    // Connection

    /// Stays connected for as long as the app runs.
    pub async fn run(self: Arc<Self>) {
        let mut wait = FIRST_RETRY;
        loop {
            let started = Instant::now();
            let retry = self.session().await;
            if started.elapsed() > LAST_RETRY {
                wait = FIRST_RETRY;
            }
            if retry {
                // Runs out normally, or the user is impatient.
                let _ = tokio::time::timeout(wait, self.retry_now.notified()).await;
            } else {
                self.retry_now.notified().await;
            }
            wait = (wait * 2).min(LAST_RETRY);
        }
    }

    /// Ends the wait before the next attempt to connect.
    pub fn reconnect(&self) {
        self.retry_now.notify_one();
    }

    /// Connects, and stores what arrives until the connection ends for good. Returns whether to try again.
    async fn session(self: &Arc<Self>) -> bool {
        let (tx, rx) = tokio::sync::mpsc::channel(EVENTS_PER_TRANSACTION);
        let (connected, retry) = tokio::join!(self.client.connect(tx), self.receive(rx));
        if let Err(e) = connected {
            tracing::error!("could not connect: {e:#}");
            self.announce(vec![UiEvent::Connection(ConnState::Disconnected {
                reason: format!("{e:#}"),
                retry: true,
            })]);
            return true;
        }
        retry
    }

    async fn receive(self: &Arc<Self>, mut events: Receiver<WaEvent>) -> bool {
        let mut retry = true;
        while let Some(first) = events.recv().await {
            let mut batch = vec![first];
            while batch.len() < EVENTS_PER_TRANSACTION
                && let Ok(event) = events.try_recv()
            {
                batch.push(event);
            }
            for event in &batch {
                if let WaEvent::Disconnected { retry: r, .. } = event {
                    retry = *r;
                }
            }
            // WhatsApp delivers each message once, so never drop one because the disk is busy or full.
            let changes = loop {
                match self.store(&batch) {
                    Ok(changes) => break changes,
                    Err(e) => tracing::error!("could not store messages, trying again: {e:#}"),
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            };
            for event in &batch {
                if let WaEvent::Checkpoint(checkpoint) = event {
                    checkpoint.reached();
                }
            }
            let connected = changes.contains(&UiEvent::Connection(ConnState::Connected));
            self.announce(changes);
            if connected {
                self.fetch_stickers();
                if let Err(e) = self.remember_own_address() {
                    tracing::warn!("could not store the user's address: {e:#}");
                }
            }
        }
        retry
    }

    fn store(&self, batch: &[WaEvent]) -> Result<Vec<UiEvent>> {
        let active = lock(&self.screen).active().cloned();
        let conn = lock(&self.writer);
        let tx = conn.unchecked_transaction()?;
        let mut changes = Vec::new();
        for event in batch {
            match sync::apply(&tx, event.clone(), active.as_ref()) {
                Ok(new) => changes.extend(new),
                Err(e) if db::is_temporary(&e) => return Err(e),
                Err(e) => tracing::error!("skipped an event that cannot be stored: {e:#}"),
            }
        }
        tx.commit()?;
        Ok(changes)
    }

    /// Passes changes on to the interface, and tells WhatsApp about messages read on arrival.
    fn announce(&self, changes: Vec<UiEvent>) {
        let active = lock(&self.screen).active().cloned();
        let mut read = Vec::new();
        for change in merge(changes) {
            match &change {
                UiEvent::NewMessage(m) if !m.from_me && Some(&m.chat) == active.as_ref() => {
                    read.push(m.id.clone());
                }
                UiEvent::Qr(_) | UiEvent::Connection(_) | UiEvent::LoggedOut => {
                    *lock(&self.status) = Some(change.clone());
                }
                _ => {}
            }
            (self.ui)(change);
        }
        if let Some(chat) = active {
            self.tell_read(chat, read);
        }
    }

    /// Applies something the user did, and shows it.
    fn apply(&self, event: WaEvent) -> Result<()> {
        let changes = sync::apply(&lock(&self.writer), event, None)?;
        self.announce(changes);
        Ok(())
    }

    /// The last QR code or connection change, for a window that was not there to receive it.
    pub fn status(&self) -> Option<UiEvent> {
        lock(&self.status).clone()
    }

    /// The user's own address, once linked.
    pub fn me(&self) -> Option<Jid> {
        self.client.me()
    }

    pub async fn logout(&self) -> Result<()> {
        self.client.logout().await
    }

    // Reading

    pub fn chats(&self) -> Result<Vec<Chat>> {
        let mut chats = chats::list(&lock(&self.reader))?;
        let hidden = self.hidden()?;
        chats.retain(|c| Some(&c.jid) != hidden.as_ref());
        let own = self.own_address();
        if let Some(chat) = chats.iter_mut().find(|c| Some(&c.jid) == own.as_ref()) {
            chat.name = OWN_CHAT.into();
        }
        Ok(chats)
    }

    /// The user's address, also while not connected.
    pub fn own_address(&self) -> Option<Jid> {
        self.client.me().or_else(|| {
            let stored = kv::get(&lock(&self.reader), OWN_ADDRESS).ok()??;
            Some(Jid(String::from_utf8(stored).ok()?))
        })
    }

    fn remember_own_address(&self) -> Result<()> {
        match self.client.me() {
            Some(me) => kv::put(&lock(&self.writer), OWN_ADDRESS, me.0.as_bytes()),
            None => Ok(()),
        }
    }

    /// Every photo and video, or every file, of a chat. Newest first.
    pub fn gallery(&self, chat: &Jid, gallery: Gallery) -> Result<Vec<MessageView>> {
        let conn = lock(&self.reader);
        messages::gallery(&conn, chat, gallery)?
            .into_iter()
            .map(|m| views::view(&conn, m))
            .collect()
    }

    pub fn messages(
        &self,
        chat: &Jid,
        before_ts: Option<i64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        views::page(&lock(&self.reader), chat, before_ts, limit)
    }

    /// The first `limit` messages after a time; oldest first.
    pub fn messages_after(
        &self,
        chat: &Jid,
        after_ts: i64,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let conn = lock(&self.reader);
        messages::after(&conn, chat, after_ts, limit)?
            .into_iter()
            .map(|m| views::view(&conn, m))
            .collect()
    }

    pub fn message(&self, chat: &Jid, id: &str) -> Result<Option<MessageView>> {
        let conn = lock(&self.reader);
        messages::get(&conn, chat, id)?
            .map(|m| views::view(&conn, m))
            .transpose()
    }

    /// Messages with these words in one chat or in all, newest first.
    pub fn search(&self, query: &str, chat: Option<&Jid>, limit: u32) -> Result<Vec<MessageView>> {
        let hidden = self.hidden()?;
        let conn = lock(&self.reader);
        search::messages(&conn, query, chat, limit)?
            .into_iter()
            .filter(|m| Some(&m.chat) != hidden.as_ref())
            .map(|m| views::view(&conn, m))
            .collect()
    }

    pub fn unread(&self) -> Result<Vec<chats::Unread>> {
        let hidden = self.hidden()?;
        let mut unread = chats::all_unread(&lock(&self.reader))?;
        unread.retain(|u| Some(&u.chat) != hidden.as_ref());
        Ok(unread)
    }

    /// The group the user's PCs share their to-dos in: no chat for the user.
    fn hidden(&self) -> Result<Option<Jid>> {
        let stored = kv::get(&lock(&self.reader), frigo_core::todo_sync::GROUP_KEY)?;
        Ok(stored.and_then(|v| String::from_utf8(v).ok()).map(Jid))
    }

    /// `None` closes the open chat.
    pub fn open_chat(&self, chat: Option<Jid>) -> Result<()> {
        lock(&self.screen).open_chat = chat;
        self.read_active_chat()
    }

    /// Whether the window is in front. Messages count as read only while it is.
    pub fn set_focused(&self, focused: bool) -> Result<()> {
        lock(&self.screen).focused = focused;
        self.read_active_chat()
    }

    fn read_active_chat(&self) -> Result<()> {
        let Some(chat) = lock(&self.screen).active().cloned() else {
            return Ok(());
        };
        let ids = {
            let conn = lock(&self.writer);
            let tx = conn.unchecked_transaction()?;
            let ids = chats::read_all(&tx, &chat)?;
            tx.commit()?;
            ids
        };
        if !ids.is_empty() {
            (self.ui)(UiEvent::ChatsChanged(vec![chat.clone()]));
            self.tell_read(chat, ids);
        }
        Ok(())
    }

    fn tell_read(&self, chat: Jid, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let client = self.client.clone();
        tokio::spawn(async move {
            if let Err(e) = client.mark_read(&chat, &ids).await {
                tracing::warn!("could not mark messages as read: {e:#}");
            }
        });
    }

    // Sending

    /// Stores the message and returns at once; its status changes when WhatsApp has it.
    pub fn send_text(
        self: &Arc<Self>,
        chat: &Jid,
        text: &str,
        quoted: Option<String>,
    ) -> Result<MessageView> {
        self.send_text_by(chat, text, quoted, Origin::Here)
    }

    /// Like [`Self::send_text`], saying who wrote it: what an assistant sends is never the user's own words.
    pub fn send_text_by(
        self: &Arc<Self>,
        chat: &Jid,
        text: &str,
        quoted: Option<String>,
        origin: Origin,
    ) -> Result<MessageView> {
        ensure!(!text.trim().is_empty(), "the message is empty");
        let mut message = self.draft(chat, MessageKind::Text)?;
        message.origin = Some(origin);
        message.text = Some(text.into());
        message.quoted_id = quoted;
        let view = self.queue(message.clone())?;
        self.dispatch_text(message);
        Ok(view)
    }

    /// One at a time, in the order they were written.
    fn dispatch_text(self: &Arc<Self>, message: Message) {
        lock(&self.outbox).push_back(message);
        let this = self.clone();
        tokio::spawn(async move {
            let _turn = this.sending.lock().await;
            let next = lock(&this.outbox).pop_front();
            if let Some(m) = next {
                let text = m.text.as_deref().unwrap_or_default();
                let quoted = m.quoted_id.as_deref();
                let sent = this.client.send_text(&m.chat, &m.id, text, quoted).await;
                this.finish_send(&m, sent);
            }
        });
    }

    /// Tries again to send a message that failed. It keeps its id, so it cannot arrive twice.
    pub fn resend(self: &Arc<Self>, chat: &Jid, id: &str) -> Result<()> {
        let message = messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
        ensure!(
            message.from_me && message.status == Ack::Failed,
            "this message was already sent"
        );
        self.apply(WaEvent::Ack {
            chat: chat.clone(),
            id: id.into(),
            status: Ack::Pending,
        })?;
        match message.media.as_ref().and_then(|m| m.local_path.clone()) {
            Some(path) => self.dispatch_file(message, path.into()),
            None => self.dispatch_text(message),
        }
        Ok(())
    }

    /// Like [`Self::send_text`], for a file.
    pub async fn send_file(
        self: &Arc<Self>,
        chat: &Jid,
        path: &Path,
        caption: Option<&str>,
        quoted: Option<String>,
    ) -> Result<MessageView> {
        self.send_file_by(chat, path, caption, quoted, Origin::Here)
            .await
    }

    /// Like [`Self::send_file`], saying who sent it.
    pub async fn send_file_by(
        self: &Arc<Self>,
        chat: &Jid,
        path: &Path,
        caption: Option<&str>,
        quoted: Option<String>,
        origin: Origin,
    ) -> Result<MessageView> {
        let file = tokio::fs::metadata(path)
            .await
            .with_context(|| format!("cannot read {}", path.display()))?;
        ensure!(file.is_file(), "{} is not a file", path.display());
        let (kind, mime) = outgoing(path);
        let mut message = self.draft(chat, kind)?;
        message.origin = Some(origin);
        message.text = caption.filter(|c| !c.trim().is_empty()).map(str::to_string);
        message.quoted_id = quoted;
        message.media = Some(MediaRef {
            mime,
            size: file.len(),
            local_path: None,
            state: MediaState::Ready,
        });
        let mut kept = path.to_path_buf();
        if !matches!(message.kind, MessageKind::Document { .. }) {
            // Shown in the chat from here on, even if the original is moved or deleted.
            kept = media_path(&self.media_dir, &message);
            create_parent(&kept).await?;
            tokio::fs::copy(path, &kept).await?;
        }
        if let Some(media) = &mut message.media {
            media.local_path = Some(kept.to_string_lossy().into_owned());
        }
        let view = self.queue(message.clone())?;
        self.dispatch_file(message, kept);
        Ok(view)
    }

    fn dispatch_file(self: &Arc<Self>, message: Message, kept: PathBuf) {
        let this = self.clone();
        tokio::spawn(async move {
            let caption = message.text.as_deref();
            let quoted = message.quoted_id.as_deref();
            let (client, chat, id) = (&this.client, &message.chat, &message.id);
            let sent = if message.kind == MessageKind::Sticker {
                client.send_sticker(chat, id, &kept, quoted).await
            } else {
                client.send_media(chat, id, &kept, caption, quoted).await
            };
            this.finish_send(&message, sent);
        });
    }

    // Stickers and emojis

    pub fn stickers(&self) -> Result<Vec<Sticker>> {
        stickers::list(&lock(&self.reader))
    }

    /// Whether stickers are being fetched now.
    pub fn is_fetching_stickers(&self) -> bool {
        self.fetching_stickers.load(Ordering::SeqCst)
    }

    /// Fetches the stickers that are not here yet, one at a time, unless that is already going on.
    pub fn fetch_stickers(self: &Arc<Self>) {
        if !self.is_connected() || self.fetching_stickers.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            if let Err(e) = this.fetch_missing_stickers().await {
                tracing::warn!("could not fetch the stickers: {e:#}");
            }
            this.fetching_stickers.store(false, Ordering::SeqCst);
            (this.ui)(UiEvent::StickersChanged);
        });
    }

    async fn fetch_missing_stickers(&self) -> Result<()> {
        let mut missing: HashSet<String> = (self.stickers()?.into_iter())
            .filter(|s| s.local_path.is_none())
            .map(|s| s.hash)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let available = self.client.available_stickers().await?;
        missing.retain(|hash| available.contains(hash));
        for hash in missing {
            match self.sticker(&hash).await {
                Ok(_) => (self.ui)(UiEvent::StickersChanged),
                Err(e) => tracing::warn!("could not fetch a sticker: {e:#}"),
            }
        }
        Ok(())
    }

    /// Returns the file of one of the user's stickers, fetching it if needed.
    pub async fn sticker(&self, hash: &str) -> Result<PathBuf> {
        let known = stickers::path(&lock(&self.reader), hash)?;
        if let Some(path) = known.map(PathBuf::from).filter(|p| p.is_file()) {
            return Ok(path);
        }
        let name = format!("{}.webp", clean(hash));
        let path = self.media_dir.join("stickers").join(name);
        create_parent(&path).await?;
        let _slot = self.download_slots.acquire().await?;
        if !path.is_file() {
            self.client.download_sticker(hash, &path).await?;
        }
        stickers::set_path(&lock(&self.writer), hash, &path.to_string_lossy())?;
        Ok(path)
    }

    /// Like [`Self::send_text`], for one of the user's stickers.
    pub async fn send_sticker(
        self: &Arc<Self>,
        chat: &Jid,
        hash: &str,
        quoted: Option<String>,
    ) -> Result<MessageView> {
        let path = self.sticker(hash).await?;
        let mut message = self.draft(chat, MessageKind::Sticker)?;
        message.quoted_id = quoted;
        message.media = Some(MediaRef {
            mime: "image/webp".into(),
            size: tokio::fs::metadata(&path).await?.len(),
            local_path: Some(path.to_string_lossy().into_owned()),
            state: MediaState::Ready,
        });
        let view = self.queue(message.clone())?;
        self.dispatch_file(message, path);
        stickers::used(&lock(&self.writer), hash, unix_now())?;
        Ok(view)
    }

    /// The emojis picked last, newest first.
    pub fn emoji_recents(&self) -> Result<Vec<String>> {
        emojis::recents(&lock(&self.reader))
    }

    pub fn emoji_used(&self, emoji: &str) -> Result<()> {
        emojis::used(&lock(&self.writer), emoji)
    }

    fn draft(&self, chat: &Jid, kind: MessageKind) -> Result<Message> {
        Ok(Message {
            id: self.client.new_id()?,
            chat: chat.clone(),
            sender: self.client.me().context("not linked to WhatsApp yet")?,
            from_me: true,
            ts: unix_now(),
            kind,
            text: None,
            quoted_id: None,
            media: None,
            status: Ack::Pending,
            reactions: Vec::new(),
            edited: false,
            forwarded: false,
            origin: Some(Origin::Here),
        })
    }

    fn queue(&self, message: Message) -> Result<MessageView> {
        let (chat, id) = (message.chat.clone(), message.id.clone());
        self.apply(WaEvent::Message(message))?;
        self.message(&chat, &id)?
            .context("the message was not stored")
    }

    /// Whether WhatsApp has a message: its status once it is known, or `Pending` when the time is up.
    pub async fn outcome(&self, chat: &Jid, id: &str, within: Duration) -> Result<Ack> {
        let end = tokio::time::Instant::now() + within;
        loop {
            let message =
                messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
            if message.status != Ack::Pending || tokio::time::Instant::now() >= end {
                return Ok(message.status);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Where the files of messages are kept.
    pub fn media_dir(&self) -> &Path {
        &self.media_dir
    }

    /// For what has its own tables.
    pub fn with_writer<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        f(&lock(&self.writer))
    }

    fn finish_send(&self, message: &Message, sent: Result<()>) {
        let (chat, id) = (message.chat.clone(), message.id.clone());
        let stored = match sent {
            Ok(()) => self.apply(WaEvent::Ack {
                chat,
                id,
                status: Ack::Sent,
            }),
            Err(e) => {
                tracing::warn!("a message was not sent: {e:#}");
                let failed = messages::set_failed(&lock(&self.writer), &chat, &id);
                failed.map(|_| (self.ui)(UiEvent::MessageUpdated { chat, id }))
            }
        };
        if let Err(e) = stored {
            tracing::error!("could not update a sent message: {e:#}");
        }
    }

    /// Sends a message on to other chats, one after the other. Returns the new messages at once; their status
    /// changes when WhatsApp has them.
    pub fn forward(self: &Arc<Self>, chat: &Jid, id: &str, to: &[Jid]) -> Result<Vec<MessageView>> {
        self.forward_by(chat, id, to, Origin::Here)
    }

    /// Like [`Self::forward`], saying who forwarded it.
    pub fn forward_by(
        self: &Arc<Self>,
        chat: &Jid,
        id: &str,
        to: &[Jid],
        origin: Origin,
    ) -> Result<Vec<MessageView>> {
        ensure!(!to.is_empty(), "choose a chat to forward it to");
        ensure!(
            to.len() <= FORWARD_TO,
            "at most {FORWARD_TO} chats at a time"
        );
        let original = messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
        let mut copies = Vec::new();
        for to in to {
            let mut copy = self.draft(to, original.kind.clone())?;
            copy.text = original.text.clone();
            copy.forwarded = true;
            copy.origin = Some(origin);
            // From WhatsApp's copy, so shown once it is fetched like any other.
            copy.media = original.media.clone().map(|media| MediaRef {
                local_path: None,
                state: MediaState::NotDownloaded,
                ..media
            });
            copies.push(copy);
        }
        let views = (copies.iter().cloned())
            .map(|copy| self.queue(copy))
            .collect::<Result<Vec<_>>>()?;
        let (this, chat, id) = (self.clone(), chat.clone(), id.to_string());
        tokio::spawn(async move {
            for (i, copy) in copies.iter().enumerate() {
                if i > 0 {
                    tokio::time::sleep(FORWARD_PAUSE).await;
                }
                let sent = this.client.forward(&chat, &id, &copy.chat, &copy.id).await;
                this.finish_send(copy, sent);
            }
        });
        Ok(views)
    }

    /// Pins a message at the top of a chat for everybody: for 1, 7 or 30 days. `None` unpins it.
    pub async fn pin_message(&self, chat: &Jid, id: &str, secs: Option<u32>) -> Result<()> {
        ensure!(
            secs.is_none_or(|s| PIN_SECS.contains(&s)),
            "WhatsApp pins for 1, 7 or 30 days"
        );
        self.client.pin_message(chat, id, secs).await?;
        self.apply(match secs {
            Some(secs) => WaEvent::MessagePinned {
                chat: chat.clone(),
                id: id.into(),
                until: unix_now() + i64::from(secs),
            },
            None => WaEvent::MessageUnpinned {
                chat: chat.clone(),
                id: id.into(),
            },
        })
    }

    /// The message pinned at the top of a chat, while it is.
    pub fn pinned_message(&self, chat: &Jid) -> Result<Option<MessageView>> {
        let id = chats::pinned_message(&lock(&self.reader), chat, unix_now())?;
        match id {
            Some(id) => self.message(chat, &id),
            None => Ok(None),
        }
    }

    /// The members of a group who can be tagged, by name, without the user.
    pub async fn members(&self, group: &Jid) -> Result<Vec<Member>> {
        ensure!(group.is_group(), "only people in groups can be tagged");
        let members = self.client.group_members(group).await?;
        let me = self.own_address();
        let conn = lock(&self.reader);
        let mut found = Vec::new();
        for jid in members {
            if Some(&jid) == me.as_ref() {
                continue;
            }
            let tag = jid.0.split('@').next().unwrap_or_default().to_string();
            let name = contacts::display_name(&conn, &jid)?;
            found.push(Member { jid, tag, name });
        }
        // Saved names first, then the others, each by name.
        found.sort_by_key(|m| (m.name.starts_with(['~', '+']), m.name.to_lowercase()));
        Ok(found)
    }

    /// Sends a poll: a question with 2 to 12 different options.
    pub async fn create_poll(
        &self,
        chat: &Jid,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<MessageView> {
        self.create_poll_by(chat, question, options, multiple, Origin::Here)
            .await
    }

    /// Like [`Self::create_poll`], saying who made it.
    pub async fn create_poll_by(
        &self,
        chat: &Jid,
        question: &str,
        options: &[String],
        multiple: bool,
        origin: Origin,
    ) -> Result<MessageView> {
        let question = question.trim();
        ensure!(!question.is_empty(), "the poll has no question");
        let options: Vec<String> = options.iter().map(|o| o.trim().to_string()).collect();
        ensure!(
            (2..=12).contains(&options.len()),
            "a poll has 2 to 12 options"
        );
        let mut different = options.clone();
        different.sort();
        different.dedup();
        ensure!(
            different.len() == options.len() && !options.iter().any(String::is_empty),
            "every option must be different and not empty"
        );
        let id = self
            .client
            .create_poll(chat, question, &options, multiple)
            .await?;
        let mut poll = self.draft(
            chat,
            MessageKind::Poll {
                question: question.into(),
                options,
                multiple,
            },
        )?;
        poll.origin = Some(origin);
        (poll.id, poll.status) = (id.clone(), Ack::Sent);
        self.apply(WaEvent::Message(poll))?;
        self.message(chat, &id)?.context("the poll was not stored")
    }

    /// Votes in a poll; no options takes the vote back.
    pub async fn vote(&self, chat: &Jid, poll_id: &str, options: &[String]) -> Result<()> {
        let poll = messages::get(&lock(&self.reader), chat, poll_id)?.context("no such poll")?;
        let MessageKind::Poll {
            options: offered,
            multiple,
            ..
        } = poll.kind
        else {
            bail!("this is not a poll");
        };
        ensure!(
            options.iter().all(|o| offered.contains(o)),
            "the poll has no such option"
        );
        ensure!(
            multiple || options.len() <= 1,
            "only one option may be chosen"
        );
        self.client.vote(chat, poll_id, options).await?;
        let voter = self.client.me().context("not linked to WhatsApp yet")?;
        self.apply(WaEvent::Voted {
            chat: chat.clone(),
            poll_id: poll_id.into(),
            voter,
            from_me: true,
            options: options.to_vec(),
            ts: unix_now(),
        })
    }

    /// Takes back one of the user's own messages, for everybody, while WhatsApp still allows it.
    pub async fn delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()> {
        let message = messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
        ensure!(
            message.from_me,
            "only your own messages can be deleted for everybody"
        );
        ensure!(
            unix_now() - message.ts < DELETE_WITHIN_SECS,
            "too old: WhatsApp no longer lets it be deleted for everybody"
        );
        self.client.delete_for_everyone(chat, id).await?;
        self.apply(WaEvent::Deleted {
            chat: chat.clone(),
            id: id.into(),
            by: message.sender,
        })
    }

    /// Changes the text of one of the user's own text messages, while WhatsApp still allows it.
    pub async fn edit(&self, chat: &Jid, id: &str, text: &str) -> Result<()> {
        let message = messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
        ensure!(message.from_me, "only your own messages can be edited");
        ensure!(
            message.kind == MessageKind::Text,
            "only text messages can be edited"
        );
        ensure!(
            unix_now() - message.ts < EDIT_WITHIN_SECS,
            "too old: WhatsApp lets a message be edited for 15 minutes"
        );
        let text = text.trim();
        ensure!(!text.is_empty(), "the new text is empty");
        self.client.edit(chat, id, text).await?;
        self.apply(WaEvent::Edited {
            chat: chat.clone(),
            id: id.into(),
            by: message.sender,
            text: text.into(),
        })
    }

    /// An empty `emoji` takes the reaction back.
    pub async fn react(&self, chat: &Jid, id: &str, emoji: &str) -> Result<()> {
        let from = self.client.me().context("not linked to WhatsApp yet")?;
        self.client.react(chat, id, emoji).await?;
        self.apply(WaEvent::Reaction {
            chat: chat.clone(),
            id: id.into(),
            from,
            emoji: emoji.into(),
        })
    }

    // Chats

    pub async fn set_pinned(&self, chat: &Jid, pinned: bool) -> Result<()> {
        self.client.set_pinned(chat, pinned).await?;
        self.apply(WaEvent::Pinned {
            chat: chat.clone(),
            at: pinned.then(unix_now),
        })
    }

    pub async fn set_archived(&self, chat: &Jid, archived: bool) -> Result<()> {
        self.client.set_archived(chat, archived).await?;
        self.apply(WaEvent::Archived {
            chat: chat.clone(),
            archived,
        })
    }

    /// `until` is in Unix seconds: 0 to hear the chat again, `None` for always.
    pub async fn set_muted(&self, chat: &Jid, until: Option<i64>) -> Result<()> {
        let until = until.unwrap_or(i64::MAX);
        self.client.set_muted(chat, until).await?;
        self.apply(WaEvent::Muted {
            chat: chat.clone(),
            until,
        })
    }

    /// Whether the user is the only one in a group, as WhatsApp says now.
    pub async fn alone_in(&self, group: &Jid) -> Result<bool> {
        let me = self
            .own_address()
            .context("FrigoChat doesn't know the user's own number yet")?;
        let members = self.client.group_members_now(group).await?;
        Ok(members.iter().all(|m| *m == me))
    }

    /// Makes a group with only the user in it.
    pub async fn create_group(&self, subject: &str) -> Result<Jid> {
        let group = self.client.create_group(subject).await?;
        self.apply(WaEvent::ChatUpsert(Chat {
            jid: group.clone(),
            name: subject.into(),
            is_group: true,
            unread: 0,
            last_ts: unix_now(),
            last_preview: String::new(),
            muted: false,
            pinned: false,
            archived: false,
            left: false,
        }))?;
        Ok(group)
    }

    pub async fn leave_group(&self, group: &Jid) -> Result<()> {
        ensure!(group.is_group(), "this is not a group");
        self.client.leave_group(group).await?;
        self.apply(WaEvent::LeftGroup(group.clone()))
    }

    // Media

    /// The file with the profile picture of a person or group, if there is one.
    pub async fn picture(&self, jid: &Jid) -> Result<Option<PathBuf>> {
        if let (known, true) = self.known_picture(jid)? {
            return Ok(known.path.map(Into::into));
        }
        let mut wait_until = self.pictures_from.lock().await;
        // Somebody else may have asked meanwhile.
        let (known, fresh) = self.known_picture(jid)?;
        let resting = wait_until.is_some_and(|until| Instant::now() < until);
        if fresh || resting || !self.is_connected() {
            return Ok(known.path.map(Into::into));
        }
        tokio::time::sleep(PICTURE_PAUSE).await;

        let part = self.media_dir.join("pictures").join("new.part");
        create_parent(&part).await?;
        let stored = known.path.as_ref().and(known.picture_id.as_deref());
        let mut now = match self.client.picture(jid, stored, &part).await {
            Ok(Picture::Unchanged) => known.clone(),
            Ok(Picture::None) => Known::default(),
            Ok(Picture::Saved(id)) => {
                // A new name for a new picture, or the window would go on showing the old one.
                let name = format!("{}-{}.jpg", clean(&jid.0), clean(&id));
                let path = part.with_file_name(name);
                tokio::fs::rename(&part, &path).await?;
                Known {
                    picture_id: Some(id),
                    path: Some(path.to_string_lossy().into_owned()),
                    checked_ts: 0,
                }
            }
            Err(e) => {
                tracing::warn!("could not get a profile picture: {e:#}");
                *wait_until = Some(Instant::now() + PICTURE_BACKOFF);
                return Ok(known.path.map(Into::into));
            }
        };
        now.checked_ts = unix_now();
        pictures::put(&lock(&self.writer), jid, &now)?;
        if let Some(old) = known.path.filter(|old| now.path.as_ref() != Some(old)) {
            let _ = tokio::fs::remove_file(old).await;
        }
        Ok(now.path.map(Into::into))
    }

    /// A profile picture that is already here.
    pub fn stored_picture(&self, jid: &Jid) -> Result<Option<PathBuf>> {
        Ok(self.known_picture(jid)?.0.path.map(Into::into))
    }

    /// What is stored, and whether that is recent enough.
    fn known_picture(&self, jid: &Jid) -> Result<(Known, bool)> {
        let mut known = pictures::get(&lock(&self.reader), jid)?.unwrap_or_default();
        let mut fresh = known.checked_ts > unix_now() - PICTURE_SECS;
        if known.path.as_ref().is_some_and(|p| !Path::new(p).is_file()) {
            (known.path, fresh) = (None, false);
        }
        Ok((known, fresh))
    }

    fn is_connected(&self) -> bool {
        matches!(
            *lock(&self.status),
            Some(UiEvent::Connection(ConnState::Connected))
        )
    }

    /// Returns the file of a message, fetching it if needed.
    pub async fn download(&self, chat: &Jid, id: &str) -> Result<PathBuf> {
        let message = messages::get(&lock(&self.reader), chat, id)?.context("no such message")?;
        let media = message.media.as_ref().context("this message has no file")?;
        if let (MediaState::Ready, Some(path)) = (media.state, &media.local_path)
            && Path::new(path).is_file()
        {
            return Ok(path.into());
        }
        let key = (chat.clone(), id.to_string());
        if !lock(&self.downloading).insert(key.clone()) {
            bail!("already downloading");
        }
        let result = self.fetch(&message).await;
        lock(&self.downloading).remove(&key);
        let (state, path) = match &result {
            Ok(path) => (MediaState::Ready, path.to_str()),
            Err(_) => (MediaState::Failed, None),
        };
        self.set_media(&message, state, path)?;
        result
    }

    async fn fetch(&self, message: &Message) -> Result<PathBuf> {
        self.set_media(message, MediaState::Downloading, None)?;
        let _slot = self.download_slots.acquire().await?;
        let path = media_path(&self.media_dir, message);
        create_parent(&path).await?;
        self.client.download_media(message, &path).await?;
        mark_as_downloaded(&path);
        Ok(path)
    }

    fn set_media(&self, message: &Message, state: MediaState, path: Option<&str>) -> Result<()> {
        let (chat, id) = (message.chat.clone(), message.id.clone());
        messages::set_media(&lock(&self.writer), &chat, &id, state, path)?;
        (self.ui)(UiEvent::MessageUpdated { chat, id });
        Ok(())
    }
}

/// Combines the list refreshes of a batch into one, and drops repeated updates of one message.
fn merge(changes: Vec<UiEvent>) -> Vec<UiEvent> {
    let mut merged = Vec::new();
    let mut chats = Vec::new();
    let (mut seen_chats, mut seen_messages) = (HashSet::new(), HashSet::new());
    for change in changes {
        match change {
            UiEvent::ChatsChanged(jids) => {
                chats.extend(jids.into_iter().filter(|j| seen_chats.insert(j.clone())));
            }
            UiEvent::MessageUpdated { chat, id } => {
                if seen_messages.insert((chat.clone(), id.clone())) {
                    merged.push(UiEvent::MessageUpdated { chat, id });
                }
            }
            other => merged.push(other),
        }
    }
    if !chats.is_empty() {
        merged.push(UiEvent::ChatsChanged(chats));
    }
    merged
}

/// Where the file of a message is kept: `<chat>/<id>.<type>`, or `<chat>/<id>-<name>` for documents.
/// Senders choose the ids and names, so both are cleaned.
fn media_path(dir: &Path, message: &Message) -> PathBuf {
    let mut file = clean(&message.id);
    match &message.kind {
        MessageKind::Document { file_name } => {
            file.push('-');
            file.push_str(&clean(file_name));
        }
        _ => {
            let mime = message.media.as_ref().map_or("", |m| &m.mime);
            file.push_str(match mime.split(';').next().unwrap_or_default().trim() {
                "image/jpeg" => ".jpg",
                "image/png" => ".png",
                "image/webp" => ".webp",
                "image/gif" => ".gif",
                "video/mp4" => ".mp4",
                "audio/ogg" => ".ogg",
                "audio/mpeg" => ".mp3",
                "audio/mp4" => ".m4a",
                "audio/aac" => ".aac",
                _ => ".bin",
            });
        }
    }
    dir.join(clean(&message.chat.0)).join(file)
}

/// Keeps letters, digits and harmless punctuation, and at most the last 80 characters (the file type is at
/// the end).
fn clean(name: &str) -> String {
    let safe: Vec<char> = name
        .trim_end_matches(['.', ' '])
        .chars()
        .map(|c| match c {
            '.' | '-' | '_' | ' ' | '(' | ')' => c,
            c if c.is_alphanumeric() => c,
            _ => '_',
        })
        .collect();
    safe[safe.len().saturating_sub(80)..].iter().collect()
}

/// Makes the media folder and returns the folders the window may show files from: the folder, and also where
/// it really is when that differs. Windows can keep AppData elsewhere, for example when FrigoChat is started by
/// a packaged (Store) app, and the window checks the real path. The window's list of allowed folders is made
/// at start, before the folder exists, so on a first start it would hold only the redirected path.
pub fn media_folders(media: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(media)
        .with_context(|| format!("could not make {}", media.display()))?;
    let mut folders = vec![media.to_path_buf()];
    let real = media.canonicalize()?;
    if real != media {
        folders.push(real);
    }
    Ok(folders)
}

async fn create_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    Ok(())
}

/// Adds the mark browsers give to downloads, so Windows and Office are careful when opening the file.
fn mark_as_downloaded(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    if let Err(e) = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        tracing::warn!("could not mark a download as coming from the internet: {e}");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use frigo_core::fake::FakeWaClient;
    use frigo_core::model::{MediaRef, MessageKind};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;

    const ANNA: &str = "391@s.whatsapp.net";

    #[test]
    fn media_folders_include_where_the_folder_really_is() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("elsewhere")).unwrap();
        // A way to the folder that is not its real path, as when Windows redirects AppData.
        let media = root.path().join("elsewhere").join("..").join("media");

        let folders = media_folders(&media).unwrap();

        assert!(media.is_dir());
        assert_eq!(folders[0], media);
        assert!(folders.contains(&media.canonicalize().unwrap()));
    }

    struct App {
        runtime: Arc<Runtime>,
        fake: Arc<FakeWaClient>,
        events: UnboundedReceiver<UiEvent>,
        dir: tempfile::TempDir,
    }

    impl App {
        fn new(fake: FakeWaClient) -> Self {
            Self::in_dir(fake, tempfile::tempdir().unwrap())
        }

        fn in_dir(fake: FakeWaClient, dir: tempfile::TempDir) -> Self {
            let fake = Arc::new(fake);
            let (tx, events) = tokio::sync::mpsc::unbounded_channel();
            let ui = move |ev| {
                let _ = tx.send(ev);
            };
            let runtime = Runtime::new(
                fake.clone(),
                &dir.path().join("t.db"),
                dir.path().join("media"),
                ui,
            )
            .unwrap();
            Self {
                runtime,
                fake,
                events,
                dir,
            }
        }

        /// Reads events until one matches.
        async fn until(&mut self, wanted: impl Fn(&UiEvent) -> bool) {
            let found = async {
                loop {
                    let ev = self.events.recv().await.expect("the runtime is alive");
                    if wanted(&ev) {
                        return;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(5), found)
                .await
                .expect("the event never came");
        }

        async fn until_updated(&mut self, id: &str) {
            self.until(|e| matches!(e, UiEvent::MessageUpdated { id: i, .. } if i == id))
                .await;
        }

        fn message(&self, id: &str) -> Message {
            self.runtime.message(&anna(), id).unwrap().unwrap().message
        }
    }

    fn anna() -> Jid {
        Jid(ANNA.into())
    }

    fn msg(id: &str) -> Message {
        Message {
            id: id.into(),
            chat: anna(),
            sender: anna(),
            from_me: false,
            ts: unix_now(),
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

    fn pdf(id: &str, file_name: &str) -> Message {
        Message {
            kind: MessageKind::Document {
                file_name: file_name.into(),
            },
            media: Some(MediaRef {
                mime: "application/pdf".into(),
                size: 10,
                local_path: None,
                state: MediaState::NotDownloaded,
            }),
            ..msg(id)
        }
    }

    fn incoming(messages: Vec<Message>) -> FakeWaClient {
        FakeWaClient::new(messages.into_iter().map(WaEvent::Message).collect())
    }

    #[tokio::test]
    async fn what_is_sent_here_is_marked_here() {
        let app = App::new(FakeWaClient::new(vec![]));
        let sent = app.runtime.send_text(&anna(), "hello", None).unwrap();
        assert_eq!(
            app.message(&sent.message.id).origin,
            Some(frigo_core::model::Origin::Here)
        );
    }

    #[tokio::test]
    async fn send_text_inserts_pending_then_sent() {
        let mut app = App::new(FakeWaClient::new(vec![]));
        let sent = app.runtime.send_text(&anna(), "hello", None).unwrap();
        assert_eq!(sent.message.status, Ack::Pending);
        assert_eq!(app.message(&sent.message.id).status, Ack::Pending);
        assert_eq!(app.runtime.chats().unwrap()[0].last_preview, "hello");

        app.until_updated(&sent.message.id).await;
        assert_eq!(app.message(&sent.message.id).status, Ack::Sent);
        assert_eq!(
            *app.fake.sent.lock().unwrap(),
            vec![(anna(), "hello".into())]
        );
    }

    #[tokio::test]
    async fn a_send_that_fails_is_marked() {
        let mut fake = FakeWaClient::new(vec![]);
        fake.fail_sends = true;
        let mut app = App::new(fake);
        let id = app
            .runtime
            .send_text(&anna(), "hello", None)
            .unwrap()
            .message
            .id;
        app.until_updated(&id).await;
        assert_eq!(app.message(&id).status, Ack::Failed);
    }

    #[tokio::test]
    async fn only_a_failed_message_can_be_sent_again() {
        let mut fake = FakeWaClient::new(vec![]);
        fake.fail_sends = true;
        let mut app = App::new(fake);
        let id = app.runtime.send_text(&anna(), "hello", None);
        let id = id.unwrap().message.id;
        app.until_updated(&id).await;
        let dir = app.dir;
        drop(app.runtime);

        let mut app = App::in_dir(FakeWaClient::new(vec![]), dir);
        app.runtime.resend(&anna(), &id).unwrap();
        assert_eq!(app.message(&id).status, Ack::Pending);
        app.until(|e| matches!(e, UiEvent::MessageUpdated { .. }))
            .await;
        app.until_updated(&id).await;
        assert_eq!(app.message(&id).status, Ack::Sent);
        assert_eq!(app.fake.sent.lock().unwrap().len(), 1);
        assert!(app.runtime.resend(&anna(), &id).is_err());
    }

    #[tokio::test]
    async fn texts_go_out_in_the_order_they_were_written() {
        let mut app = App::new(FakeWaClient::new(vec![]));
        let mut last = String::new();
        for i in 0..20 {
            let sent = app.runtime.send_text(&anna(), &i.to_string(), None);
            last = sent.unwrap().message.id;
        }
        app.until_updated(&last).await;
        let sent = app.fake.sent.lock().unwrap();
        let texts: Vec<_> = sent
            .iter()
            .map(|(_, t)| t.parse::<i32>().unwrap())
            .collect();
        assert_eq!(texts, (0..20).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_photo_is_kept_so_it_can_be_shown_later() {
        let mut app = App::new(FakeWaClient::new(vec![]));
        let original = app.dir.path().join("photo.jpg");
        std::fs::write(&original, b"jpeg").unwrap();
        let sent = app
            .runtime
            .send_file(&anna(), &original, Some("look"), Some("q".into()))
            .await
            .unwrap()
            .message;
        assert_eq!(sent.kind, MessageKind::Image);
        assert_eq!(sent.text.as_deref(), Some("look"));
        assert_eq!(sent.quoted_id.as_deref(), Some("q"));
        app.until_updated(&sent.id).await;

        std::fs::remove_file(&original).unwrap();
        let media = app.message(&sent.id).media.unwrap();
        assert_eq!(media.state, MediaState::Ready);
        assert_eq!(std::fs::read(media.local_path.unwrap()).unwrap(), b"jpeg");
    }

    #[tokio::test]
    async fn a_missing_file_is_refused_before_anything_is_stored() {
        let app = App::new(FakeWaClient::new(vec![]));
        let missing = app.dir.path().join("missing.pdf");
        assert!(
            app.runtime
                .send_file(&anna(), &missing, None, None)
                .await
                .is_err()
        );
        assert!(app.runtime.chats().unwrap().is_empty());
    }

    #[tokio::test]
    async fn media_download_failure_marks_failed() {
        let mut fake = incoming(vec![pdf("1", "a.pdf")]);
        fake.fail_downloads = true;
        let app = App::new(fake);
        app.runtime.session().await;

        assert!(app.runtime.download(&anna(), "1").await.is_err());
        assert_eq!(app.message("1").media.unwrap().state, MediaState::Failed);
    }

    #[tokio::test]
    async fn a_file_is_downloaded_once() {
        let app = App::new(incoming(vec![pdf("1", "a.pdf")]));
        app.runtime.session().await;

        let path = app.runtime.download(&anna(), "1").await.unwrap();
        let media = app.message("1").media.unwrap();
        assert_eq!(media.state, MediaState::Ready);
        assert_eq!(media.local_path.as_deref(), path.to_str());
        assert!(path.ends_with("1-a.pdf"));

        std::fs::write(&path, b"changed").unwrap();
        app.runtime.download(&anna(), "1").await.unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"changed",
            "not fetched again"
        );

        std::fs::remove_file(&path).unwrap();
        app.runtime.download(&anna(), "1").await.unwrap();
        assert!(path.exists(), "fetched again once the file is gone");
    }

    #[tokio::test]
    async fn a_profile_picture_is_asked_for_once_until_it_changes() {
        let app = App::new(FakeWaClient::new(vec![WaEvent::Connected]));
        let asked = || app.fake.pictures.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(app.runtime.picture(&anna()).await.unwrap(), None);
        assert_eq!(asked(), 0, "not while offline");

        app.runtime.session().await;
        let path = app.runtime.picture(&anna()).await.unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"picture");
        app.runtime.picture(&anna()).await.unwrap();
        assert_eq!(asked(), 1);

        app.runtime.apply(WaEvent::PictureChanged(anna())).unwrap();
        assert_eq!(
            app.runtime.picture(&anna()).await.unwrap(),
            Some(path.clone())
        );
        assert_eq!(asked(), 2);

        std::fs::remove_file(&path).unwrap();
        assert!(app.runtime.picture(&anna()).await.unwrap().is_some());
        assert_eq!(asked(), 3, "fetched again once the file is gone");
    }

    #[tokio::test]
    async fn a_refused_picture_stops_further_requests_for_a_while() {
        let mut fake = FakeWaClient::new(vec![WaEvent::Connected]);
        fake.fail_downloads = true;
        let app = App::new(fake);
        app.runtime.session().await;
        for who in ["1@s.whatsapp.net", "2@s.whatsapp.net"] {
            let picture = app.runtime.picture(&Jid(who.into())).await.unwrap();
            assert_eq!(picture, None);
        }
        assert_eq!(
            app.fake.pictures.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }

    #[test]
    fn names_chosen_by_strangers_stay_inside_the_media_folder() {
        let dir = Path::new("media");
        for (id, name) in [
            ("../../x", "..\\..\\evil.exe"),
            ("C:", "C:\\Windows\\a.dll"),
            ("a", "con"),
            ("a", "a.pdf:hidden"),
            ("a", "trailing. . "),
            ("a", &"x".repeat(500)),
        ] {
            let path = media_path(dir, &pdf(id, name));
            let file = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(path.parent(), Some(&*dir.join("391_s.whatsapp.net")));
            assert!(!file.contains([':', '\\', '/']), "{file}");
            assert!(!file.ends_with(['.', ' ']), "{file}");
            assert!(file.len() < 200, "{file}");
        }
        let photo = Message {
            kind: MessageKind::Image,
            media: Some(MediaRef {
                mime: "image/jpeg".into(),
                ..pdf("1", "").media.unwrap()
            }),
            ..msg("3EB0")
        };
        assert!(media_path(dir, &photo).ends_with("3EB0.jpg"));
        for (mime, ending) in [
            ("audio/ogg; codecs=opus", "3EB0.ogg"),
            ("audio/mpeg", "3EB0.mp3"),
            ("audio/mp4", "3EB0.m4a"),
            ("audio/aac", "3EB0.aac"),
        ] {
            let audio = Message {
                kind: MessageKind::Audio,
                media: Some(MediaRef {
                    mime: mime.into(),
                    ..pdf("1", "").media.unwrap()
                }),
                ..msg("3EB0")
            };
            assert!(media_path(dir, &audio).ends_with(ending), "{mime}");
        }
    }

    #[tokio::test]
    async fn list_chats_works_before_connect() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        let dir = app.dir;
        drop((app.runtime, app.fake));

        let app = App::in_dir(FakeWaClient::new(vec![]), dir);
        assert_eq!(app.runtime.chats().unwrap()[0].last_preview, "text 1");
        assert_eq!(app.runtime.status(), None);
    }

    #[tokio::test]
    async fn work_cut_short_by_closing_the_app_is_not_left_hanging() {
        let app = App::new(FakeWaClient::new(vec![]));
        let dir = app.dir;
        let conn = frigo_core::db::open(&dir.path().join("t.db")).unwrap();
        let mut sending = msg("sending");
        (sending.from_me, sending.status) = (true, Ack::Pending);
        let mut loading = pdf("loading", "a.pdf");
        loading.media.as_mut().unwrap().state = MediaState::Downloading;
        for m in [sending, loading] {
            sync::apply(&conn, WaEvent::Message(m), None).unwrap();
        }
        drop(app.runtime);

        let app = App::in_dir(FakeWaClient::new(vec![]), dir);
        assert_eq!(app.message("sending").status, Ack::Failed);
        let media = app.message("loading").media.unwrap();
        assert_eq!(media.state, MediaState::NotDownloaded);
    }

    #[tokio::test]
    async fn opening_a_chat_marks_it_read_here_and_on_the_phone() {
        let mut app = App::new(incoming(vec![msg("1"), msg("2")]));
        app.runtime.session().await;
        assert_eq!(app.runtime.chats().unwrap()[0].unread, 2);

        app.runtime.set_focused(true).unwrap();
        app.runtime.open_chat(Some(anna())).unwrap();
        assert_eq!(app.runtime.chats().unwrap()[0].unread, 0);
        app.until(|e| *e == UiEvent::ChatsChanged(vec![anna()]))
            .await;
        tokio::task::yield_now().await;
        let mut read = app.fake.read.lock().unwrap().concat();
        read.sort();
        assert_eq!(read, ["1", "2"]);
    }

    #[tokio::test]
    async fn the_open_chat_is_read_only_while_the_window_is_in_front() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.open_chat(Some(anna())).unwrap();
        app.runtime.session().await;
        tokio::task::yield_now().await;
        assert_eq!(app.runtime.chats().unwrap()[0].unread, 1);
        assert!(app.fake.read.lock().unwrap().is_empty());

        app.runtime.set_focused(true).unwrap();
        tokio::task::yield_now().await;
        assert_eq!(app.runtime.chats().unwrap()[0].unread, 0);
        assert_eq!(app.fake.read.lock().unwrap().concat(), ["1"]);
    }

    #[tokio::test]
    async fn a_message_arriving_in_the_chat_on_screen_is_read_at_once() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.set_focused(true).unwrap();
        app.runtime.open_chat(Some(anna())).unwrap();
        app.runtime.session().await;
        tokio::task::yield_now().await;
        assert_eq!(app.runtime.chats().unwrap()[0].unread, 0);
        assert_eq!(app.fake.read.lock().unwrap().concat(), ["1"]);
    }

    #[tokio::test]
    async fn my_reaction_shows_at_once() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        app.runtime.react(&anna(), "1", "👍").await.unwrap();
        let me = app.fake.me().unwrap();
        assert_eq!(app.message("1").reactions, vec![(me, "👍".into())]);
    }

    #[tokio::test]
    async fn the_list_is_refreshed_once_per_batch() {
        let mut app = App::new(incoming((0..50).map(|i| msg(&i.to_string())).collect()));
        app.runtime.session().await;
        let mut refreshes = 0;
        while let Ok(ev) = app.events.try_recv() {
            refreshes += matches!(ev, UiEvent::ChatsChanged(_)) as u32;
        }
        assert!(refreshes < 5, "{refreshes}");
    }

    #[tokio::test]
    async fn a_window_opened_late_still_learns_the_status() {
        let app = App::new(FakeWaClient::new(vec![WaEvent::Qr("code".into())]));
        app.runtime.session().await;
        assert_eq!(app.runtime.status(), Some(UiEvent::Qr("code".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn reconnects_by_itself_unless_the_user_must_act() {
        for (retry, expected) in [(true, 2), (false, 1)] {
            let app = App::new(FakeWaClient::new(vec![WaEvent::Disconnected {
                reason: "x".into(),
                retry,
            }]));
            let task = tokio::spawn(app.runtime.clone().run());
            tokio::time::sleep(Duration::from_secs(6)).await;
            let connects = || app.fake.connects.load(std::sync::atomic::Ordering::SeqCst);
            assert_eq!(connects(), expected);
            app.runtime.reconnect();
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert_eq!(connects(), expected + 1, "the user can always ask for it");
            task.abort();
        }
    }

    fn with_stickers(app: &App, hashes: &[&str]) {
        for hash in hashes {
            lock(&app.runtime.writer)
                .execute(
                    "INSERT INTO stickers (hash, payload, favorite) VALUES (?1, x'00', 1)",
                    [hash],
                )
                .unwrap();
        }
    }

    #[tokio::test]
    async fn sending_a_sticker_makes_it_recent() {
        let mut app = App::new(FakeWaClient::new(vec![]));
        with_stickers(&app, &["a/a=", "b"]);

        let view = app.runtime.send_sticker(&anna(), "b", None).await.unwrap();
        app.until_updated(&view.message.id).await;

        let stored = app.message(&view.message.id);
        assert_eq!(
            (stored.kind, stored.status),
            (MessageKind::Sticker, Ack::Sent)
        );
        let sent = app.fake.sent.lock().unwrap()[0].1.clone();
        assert!(sent.starts_with("sticker "), "{sent}");
        let list = app.runtime.stickers().unwrap();
        assert_eq!(list[0].hash, "b");
        assert!(list[0].last_used > 0 && list[1].last_used == 0);
    }

    #[tokio::test]
    async fn a_sticker_is_downloaded_once_and_again_if_its_file_is_gone() {
        let app = App::new(FakeWaClient::new(vec![]));
        with_stickers(&app, &["a/a="]);
        let downloads = || {
            app.fake
                .sticker_downloads
                .load(std::sync::atomic::Ordering::SeqCst)
        };

        let path = app.runtime.sticker("a/a=").await.unwrap();
        assert_eq!(app.runtime.sticker("a/a=").await.unwrap(), path);
        assert_eq!(downloads(), 1);
        std::fs::remove_file(&path).unwrap();
        app.runtime.sticker("a/a=").await.unwrap();
        assert_eq!(downloads(), 2);
        assert!(app.runtime.sticker("unknown").await.is_err());
    }

    #[tokio::test]
    async fn notify_suppressed_when_window_focused_on_chat() {
        for (focused, open, expected) in [(true, true, 0), (true, false, 1), (false, true, 1)] {
            let mut app = App::new(incoming(vec![msg("1")]));
            app.runtime.set_focused(focused).unwrap();
            app.runtime.open_chat(open.then(anna)).unwrap();
            app.runtime.session().await;
            let mut shown = 0;
            while let Ok(event) = app.events.try_recv() {
                shown += usize::from(matches!(event, UiEvent::Notify { .. }));
            }
            assert_eq!(shown, expected, "focused {focused}, open {open}");
            assert_eq!(app.runtime.unread().unwrap().len(), expected);
        }
    }

    #[tokio::test]
    async fn muted_and_archived_chats_are_unread_but_quiet() {
        let quiet = |app: &App| app.runtime.unread().unwrap()[0].quiet;
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        assert!(!quiet(&app));
        app.runtime.set_archived(&anna(), true).await.unwrap();
        assert!(quiet(&app));
        app.runtime.set_archived(&anna(), false).await.unwrap();
        app.runtime
            .apply(WaEvent::Muted {
                chat: anna(),
                until: i64::MAX,
            })
            .unwrap();
        assert!(quiet(&app));
    }

    #[tokio::test]
    async fn stickers_whatsapp_still_has_are_fetched_after_connecting() {
        let mut fake = incoming(vec![]);
        fake.stickers = vec!["a".into(), "not mine".into()];
        let mut app = App::new(fake);
        with_stickers(&app, &["a", "expired"]);

        app.runtime
            .announce(vec![UiEvent::Connection(ConnState::Connected)]);
        app.runtime.fetch_stickers();
        while app.runtime.is_fetching_stickers() {
            app.until(|e| *e == UiEvent::StickersChanged).await;
        }

        let here = |s: &Sticker| (s.hash.clone(), s.local_path.is_some());
        let all: Vec<_> = app.runtime.stickers().unwrap().iter().map(here).collect();
        assert_eq!(all, [("a".into(), true), ("expired".into(), false)]);
        assert_eq!(app.fake.sticker_downloads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn my_own_chat_has_a_name() {
        let me = Jid("me@s.whatsapp.net".into());
        let own = Message {
            chat: me.clone(),
            sender: me,
            from_me: true,
            ..msg("note")
        };
        let app = App::new(incoming(vec![own, msg("1")]));
        app.runtime.session().await;
        let chats = app.runtime.chats().unwrap();
        let name = |jid: &str| &chats.iter().find(|c| c.jid.0 == jid).unwrap().name;
        assert_eq!(name("me@s.whatsapp.net"), OWN_CHAT);
        assert_ne!(name(ANNA), OWN_CHAT);
    }

    #[tokio::test]
    async fn a_chat_can_be_muted_for_a_while_or_always() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        let muted = || app.runtime.chats().unwrap()[0].muted;
        for (until, expected) in [
            (Some(unix_now() + 60), true),
            (Some(0), false),
            (None, true),
            (Some(unix_now() - 1), false),
        ] {
            app.runtime.set_muted(&anna(), until).await.unwrap();
            assert_eq!(muted(), expected, "{until:?}");
        }
    }

    #[tokio::test]
    async fn the_gallery_has_pictures_or_files_newest_first() {
        let file = |id: &str, kind, ts| Message {
            kind,
            ts,
            ..pdf(id, "a.pdf")
        };
        let app = App::new(incoming(vec![
            msg("text"),
            file("photo", MessageKind::Image, 1),
            file("video", MessageKind::Video, 2),
            file("sticker", MessageKind::Sticker, 3),
            pdf("pdf", "a.pdf"),
        ]));
        app.runtime.session().await;
        let ids = |gallery| -> Vec<String> {
            let found = app.runtime.gallery(&anna(), gallery).unwrap();
            found.into_iter().map(|v| v.message.id).collect()
        };
        assert_eq!(ids(Gallery::Pictures), ["video", "photo"]);
        assert_eq!(ids(Gallery::Files), ["pdf"]);
    }

    #[tokio::test]
    async fn a_checkpoint_is_reached_when_everything_before_it_is_stored() {
        let (checkpoint, stored) = frigo_core::wa::Checkpoint::new();
        let events = vec![WaEvent::Message(msg("1")), WaEvent::Checkpoint(checkpoint)];
        let app = App::new(FakeWaClient::new(events));
        let stored = async {
            stored.await.unwrap();
            app.message("1")
        };
        let (_, message) = tokio::join!(app.runtime.session(), stored);
        assert_eq!(message.text.as_deref(), Some("text 1"));
    }

    #[tokio::test]
    async fn only_my_recent_messages_can_be_deleted_for_everyone() {
        let mine = |id: &str, ago: i64| Message {
            from_me: true,
            sender: Jid("me@s.whatsapp.net".into()),
            ts: unix_now() - ago,
            ..msg(id)
        };
        let app = App::new(incoming(vec![
            msg("theirs"),
            mine("old", 3 * 86_400),
            mine("new", 60),
        ]));
        app.runtime.session().await;
        for (id, why) in [("theirs", "only your own"), ("old", "too old")] {
            let error = app
                .runtime
                .delete_for_everyone(&anna(), id)
                .await
                .unwrap_err();
            assert!(error.to_string().contains(why), "{error}");
        }
        app.runtime
            .delete_for_everyone(&anna(), "new")
            .await
            .unwrap();
        assert_eq!(app.message("new").kind, MessageKind::Deleted);
        let recorded = app.fake.sent.lock().unwrap().clone();
        assert_eq!(recorded, [(anna(), "deleted new".to_string())]);
    }

    #[tokio::test]
    async fn the_group_for_the_to_dos_is_hidden() {
        let mut said = msg("1");
        said.text = Some("buy milk".into());
        let app = App::new(incoming(vec![said]));
        app.runtime.session().await;
        let group = app.runtime.create_group("FrigoChat sync").await.unwrap();
        app.runtime
            .apply(WaEvent::Message(Message {
                chat: group.clone(),
                text: Some("milk, as JSON".into()),
                ..msg("g1")
            }))
            .unwrap();
        assert_eq!(
            app.runtime.chats().unwrap().len(),
            2,
            "not hidden before it is the to-dos' group"
        );
        app.runtime
            .with_writer(|conn| kv::put(conn, frigo_core::todo_sync::GROUP_KEY, group.0.as_bytes()))
            .unwrap();
        let chats: Vec<_> = app
            .runtime
            .chats()
            .unwrap()
            .into_iter()
            .map(|c| c.jid)
            .collect();
        assert_eq!(chats, [anna()]);
        let found: Vec<_> = app
            .runtime
            .search("milk", None, 10)
            .unwrap()
            .into_iter()
            .map(|m| m.message.id)
            .collect();
        assert_eq!(found, ["1"]);
        assert!(
            app.runtime
                .unread()
                .unwrap()
                .iter()
                .all(|u| u.chat != group)
        );
    }

    #[tokio::test]
    async fn only_my_recent_text_messages_can_be_edited() {
        let mine = |id: &str, ago: i64| Message {
            from_me: true,
            sender: Jid("me@s.whatsapp.net".into()),
            ts: unix_now() - ago,
            ..msg(id)
        };
        let mut photo = mine("photo", 60);
        photo.kind = MessageKind::Image;
        let app = App::new(incoming(vec![
            msg("theirs"),
            mine("old", 20 * 60),
            photo,
            mine("new", 60),
        ]));
        app.runtime.session().await;
        for (id, text, why) in [
            ("theirs", "x", "only your own"),
            ("old", "x", "too old"),
            ("photo", "x", "only text"),
            ("new", "  ", "empty"),
        ] {
            let error = app.runtime.edit(&anna(), id, text).await.unwrap_err();
            assert!(error.to_string().contains(why), "{error}");
        }
        app.runtime.edit(&anna(), "new", "fixed").await.unwrap();
        let edited = app.message("new");
        assert_eq!(
            (edited.text.as_deref(), edited.edited),
            (Some("fixed"), true)
        );
        let recorded = app.fake.sent.lock().unwrap().clone();
        assert_eq!(recorded, [(anna(), "edited new fixed".to_string())]);
    }

    #[tokio::test(start_paused = true)]
    async fn forwarding_copies_the_message_to_each_chat() {
        let mut photo = pdf("photo", "a.jpg");
        (photo.kind, photo.text) = (MessageKind::Image, Some("look".into()));
        let mut app = App::new(incoming(vec![msg("1"), photo]));
        app.runtime.session().await;
        let (bea, group) = (Jid("392@s.whatsapp.net".into()), Jid("7@g.us".into()));
        let views = app
            .runtime
            .forward(&anna(), "photo", &[bea.clone(), group.clone()]);
        let views = views.unwrap();
        assert_eq!(views.len(), 2);
        let copy = &views[1].message;
        assert_eq!(
            (&copy.chat, &copy.kind, copy.text.as_deref()),
            (&group, &MessageKind::Image, Some("look"))
        );
        assert!(copy.forwarded && copy.from_me);
        assert!(
            copy.media.as_ref().is_some_and(|m| m.local_path.is_none()),
            "not downloaded for it"
        );
        app.until_updated(&copy.id).await;
        let sent = app.fake.sent.lock().unwrap().clone();
        let expected = |to: &Jid| (to.clone(), "forwarded photo".to_string());
        assert_eq!(sent, [expected(&bea), expected(&group)]);
    }

    #[tokio::test]
    async fn at_most_five_chats() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        let six: Vec<Jid> = (0..6)
            .map(|i| Jid(format!("39{i}@s.whatsapp.net")))
            .collect();
        let error = app.runtime.forward(&anna(), "1", &six).unwrap_err();
        assert!(error.to_string().contains("at most 5"));
        assert!(app.runtime.forward(&anna(), "1", &[]).is_err());
        assert!(app.runtime.forward(&anna(), "nothing", &six[..1]).is_err());
    }

    #[tokio::test]
    async fn a_message_can_be_pinned_for_everyone() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        app.runtime
            .pin_message(&anna(), "1", Some(86_400))
            .await
            .unwrap();
        assert_eq!(
            app.runtime
                .pinned_message(&anna())
                .unwrap()
                .unwrap()
                .message
                .id,
            "1"
        );
        assert!(
            app.runtime
                .pin_message(&anna(), "1", Some(5))
                .await
                .is_err()
        );
        app.runtime.pin_message(&anna(), "1", None).await.unwrap();
        assert!(app.runtime.pinned_message(&anna()).unwrap().is_none());
        let recorded = app.fake.sent.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
    }

    #[tokio::test]
    async fn a_poll_can_be_sent_and_voted_in() {
        let app = App::new(incoming(vec![msg("1")]));
        app.runtime.session().await;
        let options = ["Pizza".to_string(), "Sushi".into()];
        for (question, options) in [("", &options[..]), ("Dinner?", &options[..1])] {
            assert!(
                app.runtime
                    .create_poll(&anna(), question, options, false)
                    .await
                    .is_err()
            );
        }
        let twice = ["A".to_string(), "A".into()];
        assert!(
            app.runtime
                .create_poll(&anna(), "Q", &twice, false)
                .await
                .is_err()
        );

        let poll = app
            .runtime
            .create_poll(&anna(), "Dinner?", &options, false)
            .await
            .unwrap();
        let id = poll.message.id.clone();
        assert!(
            app.runtime.vote(&anna(), &id, &options).await.is_err(),
            "only one may be chosen"
        );
        assert!(
            app.runtime
                .vote(&anna(), &id, &["Tacos".into()])
                .await
                .is_err()
        );
        app.runtime.vote(&anna(), &id, &options[1..]).await.unwrap();
        let shown = app.runtime.message(&anna(), &id).unwrap().unwrap();
        let tally = shown.poll.unwrap();
        assert_eq!(tally.mine, ["Sushi"]);
        assert_eq!(tally.options[1].1, ["You"]);
        let recorded = app.fake.sent.lock().unwrap().clone();
        assert_eq!(recorded[0].1, "poll Dinner?");
    }

    #[tokio::test]
    async fn a_poll_without_its_key_still_shows() {
        let mut poll = msg("p");
        poll.kind = MessageKind::Poll {
            question: "Old?".into(),
            options: vec!["Yes".into(), "No".into()],
            multiple: false,
        };
        poll.text = None;
        let app = App::new(incoming(vec![poll]));
        app.runtime.session().await;
        let shown = app.runtime.message(&anna(), "p").unwrap().unwrap();
        assert_eq!(shown.display, "📊 Old?");
        assert_eq!(shown.poll.unwrap().options.len(), 2);
    }

    #[tokio::test]
    async fn the_members_of_a_group_can_be_tagged() {
        let app = App::new(incoming(vec![msg("1")]));
        lock(&app.runtime.writer)
            .execute(
                "INSERT INTO contacts (jid, name, saved) VALUES ('391@s.whatsapp.net', 'Anna', 1)",
                [],
            )
            .unwrap();
        let group = Jid("7@g.us".into());
        let members = app.runtime.members(&group).await.unwrap();
        let shown: Vec<(&str, &str)> = members
            .iter()
            .map(|m| (m.name.as_str(), m.tag.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("Anna", "391"), ("+392", "392")],
            "not the user, names first"
        );
        assert!(
            app.runtime.members(&anna()).await.is_err(),
            "only in groups"
        );
    }
}
