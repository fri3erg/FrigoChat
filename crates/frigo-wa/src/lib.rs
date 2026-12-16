//! Talks to WhatsApp through the `whatsapp-rust` library.

pub mod convert;
pub mod map;
pub mod polls;
mod sources;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use frigo_core::media::outgoing;
use frigo_core::model::{Ack, Jid, Message, MessageKind};
use frigo_core::wa::{Checkpoint, Picture, WaClient, WaEvent};
use frigo_core::{db, unix_now, wa};
use rusqlite::Connection;
use tokio::sync::mpsc::{Sender, UnboundedSender};
use tokio::sync::{mpsc, oneshot};
use whatsapp_rust::RunCompletionReason;
use whatsapp_rust::bot::{Bot, BotRunOutcome};
use whatsapp_rust::download::{Downloadable, MediaType};
use whatsapp_rust::features::PresencePolicy;
use whatsapp_rust::http::HttpRequest;
use whatsapp_rust::media::{self, DocumentOptions, ImageOptions, VideoOptions};
use whatsapp_rust::prelude::{
    ChannelEventHandler, Client, Event, MessageExt, MessageId, MessageRef,
};
use whatsapp_rust::store::traits::ProtocolStore;
use whatsapp_rust::types::events::{DecryptFailMode, InboundMessage};
use whatsapp_rust::wacore::proto_helpers::build_quote_context_with_info;
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::waproto::{protobuf::Message as _, protobuf::MessageField, whatsapp as proto};
use whatsapp_rust::{
    AppStateResyncMode, HookResult, InboundDurabilityHook, MessageSecret, PinDuration, PollRef,
    ProfilePictureLookup, ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType,
    SendOptions, SendRequest, WAPatchName, message_range,
};

use crate::convert::{Converted, Converter, Source};
use crate::store::EncryptedStore;

/// Shown on the phone under "Linked devices".
const DEVICE_NAME: &str = "FrigoChat";
/// Each round shows about six QR codes over two to three minutes. Then give up rather than keep
/// reconnecting for ever from an app nobody is looking at.
const QR_ROUNDS: u32 = 10;
/// How long to wait until WhatsApp confirms a message.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// Set once the chats pinned and archived on the phone are known here. Earlier versions ignored them.
const CHAT_STATES_KNOWN: &str = "wa.chat_states_known";

pub struct WhatsAppRust {
    db_path: PathBuf,
    shared: Arc<Shared>,
}

struct Waiting {
    chat: Jid,
    /// Takes the error code, if WhatsApp refused the message.
    answered: oneshot::Sender<Option<String>>,
}

#[derive(Default)]
struct Shared {
    client: Mutex<Option<Arc<Client>>>,
    db: Mutex<Option<Connection>>,
    /// The ways to download each of the user's stickers.
    stickers: Mutex<HashMap<String, Vec<proto::message::StickerMessage>>>,
    /// Members of groups, asked once per run.
    members: Mutex<HashMap<Jid, Vec<(whatsapp_rust::Jid, Jid)>>>,
    /// Messages that WhatsApp has not confirmed yet, by id.
    waiting: Mutex<HashMap<String, Waiting>>,
    running: AtomicBool,
    logging_out: AtomicBool,
}

impl WhatsAppRust {
    pub fn new(db_path: PathBuf) -> Self {
        Self {
            db_path,
            shared: Arc::default(),
        }
    }

    fn client(&self) -> Result<Arc<Client>> {
        lock(&self.shared.client)
            .clone()
            .context("not connected to WhatsApp yet")
    }

    fn with_db<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut db = lock(&self.shared.db);
        if db.is_none() {
            *db = Some(db::open(&self.db_path)?);
        }
        f(db.as_mut().expect("opened above"))
    }

    /// The members of a group, as WhatsApp addresses them; asked once per run.
    async fn members(&self, group: &Jid) -> Result<Vec<(whatsapp_rust::Jid, Jid)>> {
        if let Some(known) = lock(&self.shared.members).get(group) {
            return Ok(known.clone());
        }
        let raw: whatsapp_rust::Jid = group.0.parse().context("not a WhatsApp address")?;
        let client = self.client()?;
        let found = client.groups().fetch_metadata(&raw).await?;
        let mut members = Vec::new();
        for member in &found.participants {
            let address = member.jid.to_non_ad();
            // The app knows people by phone number.
            let mut phone = member.phone_number.as_ref().map(|p| p.to_non_ad());
            if phone.is_none() && address.is_lid() {
                phone = (client.get_lid_pn_entry(&address).await.ok().flatten())
                    .map(|e| whatsapp_rust::Jid::new(&*e.phone_number, whatsapp_rust::Server::Pn));
            }
            let app = Jid(phone.as_ref().unwrap_or(&address).to_string());
            members.push((address, app));
        }
        lock(&self.shared.members).insert(group.clone(), members.clone());
        Ok(members)
    }

    fn source(&self, chat: &Jid, id: &str) -> Result<Source> {
        self.with_db(|db| sources::get(db, chat, id))?
            .with_context(|| format!("message {id} is not known"))
    }

    /// Sends, and remembers how to act on the new message later.
    async fn send(&self, chat: &Jid, id: &str, message: proto::Message) -> Result<()> {
        let client = self.client()?;
        let to: whatsapp_rust::Jid = chat.0.parse().context("not a WhatsApp address")?;
        let payload = convert::payload(&message);
        let options = SendOptions::default().with_message_id(MessageId::new(id)?);
        let (answered, answer) = oneshot::channel();
        let waiting = Waiting {
            chat: chat.clone(),
            answered,
        };
        lock(&self.shared.waiting).insert(id.into(), waiting);
        let sent = match client
            .send(SendRequest::new(&to, message).with_options(options))
            .await
        {
            Ok(sent) => sent,
            Err(e) => {
                lock(&self.shared.waiting).remove(id);
                return Err(e.into());
            }
        };
        let me = client
            .lid()
            .or_else(|| client.pn())
            .context("not logged in")?;
        let source = Source {
            chat: chat.clone(),
            id: id.into(),
            raw_chat: sent.to.to_string(),
            raw_sender: me.to_user_jid().to_string(),
            from_me: true,
            payload,
        };
        // The message is already on its way, so failing here must not look like a failed send.
        if let Err(e) = self.with_db(|db| sources::put_all(db, &[source])) {
            tracing::error!("could not record a sent message: {e:#}");
        }
        // So far it was only written to the connection, which may be dead.
        match tokio::time::timeout(ANSWER_WITHIN, answer).await {
            Ok(Ok(None)) => Ok(()),
            Ok(Ok(Some(code))) => bail!("WhatsApp refused the message (error {code})"),
            Ok(Err(_)) => bail!("the connection was lost before WhatsApp had the message"),
            Err(_) => bail!("WhatsApp did not confirm the message"),
        }
    }

    /// The address the phone knows a chat by, and its newest message.
    fn chat_state(&self, chat: &Jid) -> Result<(whatsapp_rust::Jid, Option<(Source, i64)>)> {
        let newest = self.with_db(|db| sources::newest(db, chat))?;
        let raw = newest.as_ref().map_or(&chat.0, |(s, _)| &s.raw_chat);
        Ok((raw.parse().context("not a WhatsApp address")?, newest))
    }

    fn quote(&self, chat: &Jid, id: &str) -> Result<proto::ContextInfo> {
        let source = self.source(chat, id)?;
        let quoted = match &source.payload {
            Some(payload) => whatsapp_rust::waproto::codec::message_decode(payload)?,
            None => {
                let mut m = proto::Message::default();
                m.conversation = Some(self.with_db(|db| sources::shown_text(db, chat, id))?);
                m
            }
        };
        let (raw_chat, raw_sender) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        Ok(build_quote_context_with_info(
            id,
            &raw_sender,
            &raw_chat,
            &raw_chat,
            &quoted,
        ))
    }
}

impl WhatsAppRust {
    async fn download(&self, media: &dyn Downloadable, dest: &Path) -> Result<()> {
        // Download beside the destination, so a half-finished file is never mistaken for the real one.
        let mut part = dest.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part)?;
        let done = match self
            .client()?
            .download_to_writer(media, file, Default::default())
            .await
        {
            Ok(file) => {
                drop(file);
                std::fs::rename(&part, dest).map_err(Into::into)
            }
            Err(e) => Err(anyhow!(e)),
        };
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done
    }
}

#[async_trait]
impl WaClient for WhatsAppRust {
    async fn connect(&self, events: Sender<WaEvent>) -> Result<()> {
        if self.shared.running.swap(true, Ordering::SeqCst) {
            bail!("already connecting");
        }
        let store = match EncryptedStore::open(&self.db_path).await {
            Ok(store) => Arc::new(store),
            Err(e) => {
                self.shared.running.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        let link = Link {
            db_path: self.db_path.clone(),
            shared: self.shared.clone(),
            store,
            events,
            converter: Converter::default(),
            connected: false,
            groups_named: false,
            stored: HashSet::new(),
        };
        tokio::spawn(link.run());
        Ok(())
    }

    fn me(&self) -> Option<Jid> {
        let client = self.client().ok()?;
        let me = client.pn().or_else(|| client.lid())?;
        Some(Jid(me.to_user_jid().to_string()))
    }

    fn new_id(&self) -> Result<String> {
        Ok(self.client()?.generate_message_id().to_string())
    }

    async fn send_text(
        &self,
        chat: &Jid,
        id: &str,
        text: &str,
        quoted: Option<&str>,
    ) -> Result<()> {
        let mut message = proto::Message::default();
        // People written as @ and their number are told that they were tagged.
        let (text, tagged) = match chat.is_group() && text.contains('@') {
            // Without the members it goes as it is: an @ may be part of an email address.
            true => tag(
                text,
                &self.members(chat).await.unwrap_or_else(|e| {
                    tracing::warn!("could not get the members of a group: {e:#}");
                    Vec::new()
                }),
            ),
            false => (text.to_string(), Vec::new()),
        };
        if quoted.is_none() && tagged.is_empty() {
            message.conversation = Some(text);
        } else {
            let body = message.extended_text_message.get_or_insert_default();
            body.text = Some(text);
            let mut context = match quoted {
                Some(quoted) => self.quote(chat, quoted)?,
                None => proto::ContextInfo::default(),
            };
            context.mentioned_jid = tagged.iter().map(ToString::to_string).collect();
            body.context_info = MessageField::some(context);
        }
        self.send(chat, id, message).await
    }

    async fn send_media(
        &self,
        chat: &Jid,
        id: &str,
        path: &Path,
        caption: Option<&str>,
        quoted: Option<&str>,
    ) -> Result<()> {
        let client = self.client()?;
        let context = quoted
            .map(|id| self.quote(chat, id).map(Box::new))
            .transpose()?;
        let bytes = tokio::fs::read(path)
            .await
            .with_context(|| format!("cannot read {}", path.display()))?;
        let (kind, mime) = outgoing(path);
        let caption = caption.map(str::to_string);
        let message = match kind {
            MessageKind::Image => {
                let upload = client
                    .upload(bytes, MediaType::Image, Default::default())
                    .await?;
                let mut options = ImageOptions::default().with_mimetype(mime);
                options.caption = caption;
                options.context_info = context;
                media::image_message(upload, options)
            }
            MessageKind::Video => {
                let upload = client
                    .upload(bytes, MediaType::Video, Default::default())
                    .await?;
                let mut options = VideoOptions::default().with_mimetype(mime);
                options.caption = caption;
                options.context_info = context;
                media::video_message(upload, options)
            }
            _ => {
                let upload = client
                    .upload(bytes, MediaType::Document, Default::default())
                    .await?;
                let name = match kind {
                    MessageKind::Document { file_name } => file_name,
                    _ => String::new(),
                };
                let mut options = DocumentOptions::default()
                    .with_mimetype(mime)
                    .with_file_name(name);
                options.caption = caption;
                options.context_info = context;
                media::document_message(upload, options)
            }
        };
        self.send(chat, id, message).await
    }

    async fn send_sticker(
        &self,
        chat: &Jid,
        id: &str,
        path: &Path,
        quoted: Option<&str>,
    ) -> Result<()> {
        let context = quoted
            .map(|id| self.quote(chat, id).map(Box::new))
            .transpose()?;
        let bytes = tokio::fs::read(path)
            .await
            .with_context(|| format!("cannot read {}", path.display()))?;
        // An animated WebP says so in the flags of its first chunk.
        let animated = bytes.get(12..16) == Some(b"VP8X")
            && bytes.get(20).is_some_and(|flags| flags & 0x02 != 0);
        let upload = self
            .client()?
            .upload(bytes, MediaType::Sticker, Default::default())
            .await?;
        // A sticker's fields are those of an image, so let the library fill them in from the upload.
        let image =
            media::image_message(upload, ImageOptions::default().with_mimetype("image/webp"));
        let image = image
            .image_message
            .into_option()
            .context("the library built no image")?;
        let mut message = proto::Message::default();
        let sticker = message.sticker_message.get_or_insert_default();
        sticker.url = image.url;
        sticker.direct_path = image.direct_path;
        sticker.media_key = image.media_key;
        sticker.media_key_timestamp = image.media_key_timestamp;
        sticker.file_sha256 = image.file_sha256;
        sticker.file_enc_sha256 = image.file_enc_sha256;
        sticker.file_length = image.file_length;
        sticker.mimetype = image.mimetype;
        sticker.is_animated = Some(animated);
        if let Some(context) = context {
            *sticker.context_info.get_or_insert_default() = *context;
        }
        self.send(chat, id, message).await
    }

    async fn download_media(&self, msg: &Message, dest: &Path) -> Result<()> {
        let payload = self
            .source(&msg.chat, &msg.id)?
            .payload
            .context("this message has no media")?;
        let message = whatsapp_rust::waproto::codec::message_decode(&payload)?;
        if let Some(sticker) = map::sticker(message.get_base_message()) {
            return self.download(&map::unchecked(sticker), dest).await;
        }
        let media = map::downloadable(&message).context("this message has no media")?;
        self.download(media, dest).await
    }

    async fn available_stickers(&self) -> Result<Vec<String>> {
        let path = self.db_path.clone();
        // Its own connection: this takes a while.
        let found = tokio::task::spawn_blocking(move || {
            sources::available_stickers(&db::open(&path)?, unix_now())
        })
        .await??;
        let hashes = found.keys().cloned().collect();
        *lock(&self.shared.stickers) = found;
        Ok(hashes)
    }

    async fn download_sticker(&self, hash: &str, dest: &Path) -> Result<()> {
        if lock(&self.shared.stickers).is_empty() {
            self.available_stickers().await?;
        }
        let ways = lock(&self.shared.stickers).get(hash).cloned();
        let mut result = Err(anyhow!("WhatsApp no longer has this sticker"));
        for sticker in ways.unwrap_or_default() {
            result = self.download(&sticker, dest).await;
            if result.is_ok() {
                break;
            }
        }
        result
    }

    async fn mark_read(&self, chat: &Jid, ids: &[String]) -> Result<()> {
        let client = self.client()?;
        for batch in self.with_db(|db| sources::read_batches(db, chat, ids))? {
            let raw_chat = batch.raw_chat.parse()?;
            let sender = batch.raw_sender.map(|s| s.parse()).transpose()?;
            let ids: Vec<&str> = batch.ids.iter().map(String::as_str).collect();
            client
                .mark_as_read(&raw_chat, sender.as_ref(), &ids)
                .await?;
        }
        Ok(())
    }

    async fn forward(&self, chat: &Jid, id: &str, to: &Jid, new_id: &str) -> Result<()> {
        let source = self.source(chat, id)?;
        let message = match &source.payload {
            // A file goes from WhatsApp's copy: nothing is downloaded or uploaded.
            Some(payload) => {
                whatsapp_rust::waproto::codec::message_decode(payload)?.prepare_for_forward()
            }
            None => {
                let text = self.with_db(|db| sources::shown_text(db, chat, id))?;
                let mut message = proto::Message::default();
                message.conversation = Some(text);
                message.prepare_for_forward()
            }
        };
        self.send(to, new_id, message).await
    }

    async fn pin_message(&self, chat: &Jid, id: &str, secs: Option<u32>) -> Result<()> {
        let source = self.source(chat, id)?;
        let (raw_chat, raw_sender) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        let target = MessageRef::new(
            &raw_chat,
            MessageId::new(id)?,
            Some(&raw_sender),
            source.from_me,
        )?;
        let client = self.client()?;
        match secs {
            None => client.unpin_message(&target).await?,
            Some(86_400) => client.pin_message(&target, PinDuration::Hours24).await?,
            Some(604_800) => client.pin_message(&target, PinDuration::Days7).await?,
            Some(2_592_000) => client.pin_message(&target, PinDuration::Days30).await?,
            Some(other) => bail!("WhatsApp pins for 1, 7 or 30 days, not {other} seconds"),
        };
        Ok(())
    }

    async fn group_members(&self, group: &Jid) -> Result<Vec<Jid>> {
        Ok(self
            .members(group)
            .await?
            .into_iter()
            .map(|(_, app)| app)
            .collect())
    }

    async fn create_poll(
        &self,
        chat: &Jid,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<String> {
        let client = self.client()?;
        let to: whatsapp_rust::Jid = chat.0.parse().context("not a WhatsApp address")?;
        let count = if multiple { 0 } else { 1 };
        let created = client.polls().create(to, question, options, count).await?;
        let (sent, creator, secret) = created.into_parts();
        // Kept with its secret, or the votes couldn't be read.
        let mut kept = (*sent.message).clone();
        kept.message_context_info
            .get_or_insert_default()
            .message_secret = Some(secret.into_bytes().to_vec().into());
        let id = sent.message_id.to_string();
        let source = Source {
            chat: chat.clone(),
            id: id.clone(),
            raw_chat: sent.to.to_string(),
            raw_sender: creator.to_non_ad().to_string(),
            from_me: true,
            payload: Some(kept.encode_to_vec()),
        };
        self.with_db(|db| sources::put_all(db, &[source]))?;
        Ok(id)
    }

    async fn vote(&self, chat: &Jid, poll_id: &str, options: &[String]) -> Result<()> {
        let source = self.source(chat, poll_id)?;
        let message = whatsapp_rust::waproto::codec::message_decode(
            source
                .payload
                .as_deref()
                .context("only the phone can vote in this poll")?,
        )?;
        let secret = polls::secret(&message).context("only the phone can vote in this poll")?;
        let secret = MessageSecret::try_from(secret.as_slice())?;
        let (raw_chat, creator) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        let target = MessageRef::new(
            &raw_chat,
            MessageId::new(poll_id)?,
            Some(&creator),
            source.from_me,
        )?;
        let poll = PollRef::new(target, &creator, &secret)?;
        self.client()?.polls().vote(&poll, options).await?;
        Ok(())
    }

    async fn delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()> {
        let source = self.source(chat, id)?;
        let (raw_chat, raw_sender) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        let target = MessageRef::new(
            &raw_chat,
            MessageId::new(id)?,
            Some(&raw_sender),
            source.from_me,
        )?;
        self.client()?.revoke_message(&target).await?;
        Ok(())
    }

    async fn edit(&self, chat: &Jid, id: &str, text: &str) -> Result<()> {
        let source = self.source(chat, id)?;
        let (raw_chat, raw_sender) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        let target = MessageRef::new(
            &raw_chat,
            MessageId::new(id)?,
            Some(&raw_sender),
            source.from_me,
        )?;
        let mut content = proto::Message::default();
        content.conversation = Some(text.into());
        self.client()?
            .edit_message(whatsapp_rust::EditRequest::new(target, content))
            .await?;
        Ok(())
    }

    async fn react(&self, chat: &Jid, id: &str, emoji: &str) -> Result<()> {
        let source = self.source(chat, id)?;
        let (raw_chat, raw_sender) = (source.raw_chat.parse()?, source.raw_sender.parse()?);
        let target = MessageRef::new(
            &raw_chat,
            MessageId::new(id)?,
            Some(&raw_sender),
            source.from_me,
        )?;
        self.client()?.send_reaction(&target, emoji).await?;
        Ok(())
    }

    async fn picture(&self, jid: &Jid, known: Option<&str>, dest: &Path) -> Result<Picture> {
        let client = self.client()?;
        let raw: whatsapp_rust::Jid = jid.0.parse().context("not a WhatsApp address")?;
        let target = match jid.is_group() {
            true => ProfilePictureTarget::Group(&raw),
            false => ProfilePictureTarget::Contact(&raw),
        };
        let request = ProfilePictureRequest::new(target, ProfilePictureType::Preview);
        let picture = match client.pictures().lookup(request.existing_id(known)).await? {
            ProfilePictureLookup::Found(picture) => picture,
            ProfilePictureLookup::Unchanged => return Ok(Picture::Unchanged),
            _ => return Ok(Picture::None),
        };
        let answer = client
            .http_client()
            .execute(HttpRequest::get(&picture.url))
            .await?;
        ensure!(
            answer.status_code == 200,
            "the picture server answered {}",
            answer.status_code
        );
        tokio::fs::write(dest, answer.body).await?;
        Ok(Picture::Saved(picture.id))
    }

    async fn set_pinned(&self, chat: &Jid, pinned: bool) -> Result<()> {
        let client = self.client()?;
        let (raw, _) = self.chat_state(chat)?;
        match pinned {
            true => client.chat_actions().pin_chat(&raw).await?,
            false => client.chat_actions().unpin_chat(&raw).await?,
        }
        Ok(())
    }

    async fn set_archived(&self, chat: &Jid, archived: bool) -> Result<()> {
        let client = self.client()?;
        let (raw, newest) = self.chat_state(chat)?;
        // Tells the phone which messages the user had seen when archiving.
        let range = match &newest {
            None => None,
            Some((source, ts)) => {
                let sender = source.raw_sender.parse()?;
                let id = MessageId::new(source.id.as_str())?;
                let message = MessageRef::new(&raw, id, Some(&sender), source.from_me)?;
                Some(message_range(*ts, None, [(message, *ts)]))
            }
        };
        match archived {
            true => client.chat_actions().archive_chat(&raw, range).await?,
            false => client.chat_actions().unarchive_chat(&raw, range).await?,
        }
        Ok(())
    }

    async fn set_muted(&self, chat: &Jid, until: i64) -> Result<()> {
        let client = self.client()?;
        let (raw, _) = self.chat_state(chat)?;
        match until {
            0 => client.chat_actions().unmute_chat(&raw).await?,
            i64::MAX => client.chat_actions().mute_chat(&raw).await?,
            // Milliseconds here.
            until => {
                client
                    .chat_actions()
                    .mute_chat_until(&raw, until.saturating_mul(1000))
                    .await?;
            }
        }
        Ok(())
    }

    async fn leave_group(&self, group: &Jid) -> Result<()> {
        let raw: whatsapp_rust::Jid = group.0.parse().context("not a WhatsApp address")?;
        Ok(self.client()?.groups().leave(raw).await?)
    }

    async fn group_members_now(&self, group: &Jid) -> Result<Vec<Jid>> {
        lock(&self.shared.members).remove(group);
        self.group_members(group).await
    }

    async fn create_group(&self, subject: &str) -> Result<Jid> {
        let options = whatsapp_rust::GroupCreateOptions::new(subject);
        let created = self.client()?.groups().create_group(options).await?;
        Ok(Jid(created.metadata.id.to_string()))
    }

    async fn logout(&self) -> Result<()> {
        let client = self.client()?;
        self.shared.logging_out.store(true, Ordering::SeqCst);
        let report = client.logout().await;
        tracing::info!("logout: {:?}", report.deregistration);
        Ok(())
    }
}

/// Why a connection ended for good; the library itself handles ordinary reconnects.
enum End {
    /// The account is no longer linked: forget it and show a QR code.
    Unlinked,
    /// Nobody scanned the code in time.
    QrExpired,
    /// Trying again is pointless until the user does something.
    Stop(String),
    /// Worth trying again later.
    Lost(String),
}

/// The background task that owns the connection.
struct Link {
    db_path: PathBuf,
    shared: Arc<Shared>,
    store: Arc<EncryptedStore>,
    events: Sender<WaEvent>,
    converter: Converter,
    connected: bool,
    groups_named: bool,
    /// Messages already stored through the [`Inbox`], which the library announces a second time.
    stored: HashSet<(String, String)>,
}

/// Messages are confirmed to WhatsApp only once they are stored here. Otherwise the ones being stored when the
/// app ends would be lost: WhatsApp sends each message until it is confirmed, and then never again.
struct Inbox(UnboundedSender<Delivery>);

struct Delivery {
    messages: Vec<InboundMessage>,
    stored: oneshot::Sender<()>,
}

#[async_trait]
impl InboundDurabilityHook for Inbox {
    async fn on_messages(&self, _client: Arc<Client>, batch: &[InboundMessage]) -> HookResult {
        let (stored, wait) = oneshot::channel();
        let messages = batch.to_vec();
        self.0
            .send(Delivery { messages, stored })
            .map_err(|_| "the connection has ended")?;
        Ok(wait.await?)
    }
}

impl Link {
    async fn run(mut self) {
        let (reason, retry) = match self.run_until_stopped().await {
            Ok(end) => end,
            Err(e) => (format!("{e:#}"), true),
        };
        tracing::warn!("WhatsApp connection stopped: {reason}");
        lock(&self.shared.client).take();
        lock(&self.shared.waiting).clear();
        self.shared.running.store(false, Ordering::SeqCst);
        self.emit(WaEvent::Disconnected { reason, retry }).await;
    }

    /// Returns why it stopped, and whether trying again can help.
    async fn run_until_stopped(&mut self) -> Result<(String, bool)> {
        let mut qr_rounds = 0;
        loop {
            match self.session().await? {
                End::Unlinked => {
                    self.store.clear().await?;
                    self.converter = Converter::default();
                    self.groups_named = false;
                    qr_rounds = 0;
                    self.emit(WaEvent::LoggedOut).await;
                }
                End::QrExpired if qr_rounds + 1 < QR_ROUNDS => qr_rounds += 1,
                End::QrExpired => return Ok(("the QR code was not scanned".into(), false)),
                End::Stop(reason) => return Ok((reason, false)),
                End::Lost(reason) => return Ok((reason, true)),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// Runs one client until it ends for good.
    async fn session(&mut self) -> Result<End> {
        self.connected = false;
        self.shared.logging_out.store(false, Ordering::SeqCst);
        let (deliver, mut inbox) = mpsc::unbounded_channel();
        let bot = Bot::builder()
            .with_backend_arc(self.store.clone())
            .with_device_props(DevicePropsOverride::new().with_os(DEVICE_NAME))
            // Announcing "available" all day would show the user as online and silence their phone.
            .with_presence_policy(PresencePolicy::Manual)
            .with_inbound_durability_hook(Inbox(deliver))
            .build()
            .await?;
        let client = bot.client();
        // One ordered queue that never drops: the default callbacks run concurrently.
        let (handler, queue) = ChannelEventHandler::unbounded();
        let _subscription = client.subscribe_handler(handler);
        for known in self.store.get_all_lid_mappings().await? {
            self.converter.learn(&known.lid, &known.phone_number);
        }
        self.converter
            .set_me(client.pn().as_ref(), client.lid().as_ref());
        *lock(&self.shared.client) = Some(client.clone());

        let mut end = None;
        let mut handle = bot.spawn();
        let outcome = loop {
            tokio::select! {
                biased;
                Some(delivery) = inbox.recv() => self.deliver(delivery).await,
                event = queue.recv() => match event {
                    Ok(event) => self.handle(&client, &event, &mut end).await?,
                    Err(_) => break (&mut handle).await,
                },
                outcome = &mut handle => break outcome,
            }
        };
        while let Ok(event) = queue.try_recv() {
            self.handle(&client, &event, &mut end).await?;
        }
        if self.shared.logging_out.load(Ordering::SeqCst) {
            return Ok(End::Unlinked);
        }
        Ok(end.unwrap_or_else(|| match outcome {
            BotRunOutcome::Completed(RunCompletionReason::ShutdownRequested) => {
                End::Stop("shut down".into())
            }
            other => End::Lost(format!("{other:?}")),
        }))
    }

    async fn handle(
        &mut self,
        client: &Arc<Client>,
        event: &Event,
        end: &mut Option<End>,
    ) -> Result<()> {
        match event {
            Event::PairingQrCode(qr) => self.emit(WaEvent::Qr(qr.code.clone())).await,
            Event::PairingQrCodesExhausted(_) => *end = Some(End::QrExpired),
            Event::PairSuccess(_) => self
                .converter
                .set_me(client.pn().as_ref(), client.lid().as_ref()),
            // `Connected` does not always come in the session that did the pairing; the end of the offline
            // sync does (see spikes/wa-spike/SPIKE.md).
            Event::Connected(_) | Event::OfflineSyncCompleted(_) => self.on_connected(client).await,
            Event::Disconnected(_) => {
                self.connected = false;
                lock(&self.shared.waiting).clear();
                self.emit(WaEvent::Disconnected {
                    reason: "connection lost, reconnecting".into(),
                    retry: true,
                })
                .await;
            }
            Event::ServerAck(ack) if ack.class.as_deref().is_none_or(|c| c == "message") => {
                let waiting = lock(&self.shared.waiting).remove(&ack.id);
                if let Some(Waiting { chat, answered }) = waiting
                    && answered.send(ack.error.clone()).is_err()
                    && ack.error.is_none()
                {
                    // It took so long that the message is shown as not sent.
                    let (id, status) = (ack.id.clone(), Ack::Sent);
                    self.emit(WaEvent::Ack { chat, id, status }).await;
                }
            }
            Event::LoggedOut(_) => *end = Some(End::Unlinked),
            Event::TemporaryBan(_) => {
                *end = Some(End::Stop(
                    "WhatsApp has temporarily blocked this account".into(),
                ))
            }
            Event::ClientOutdated(_) => {
                *end = Some(End::Stop(
                    "WhatsApp no longer accepts this version of the app".into(),
                ));
            }
            Event::Messages(batch) => {
                for item in batch.messages.iter() {
                    if !self.stored.remove(&key(item)) {
                        let converted = self.converter.message(&item.message, &item.info);
                        self.publish(converted).await;
                        self.read_vote(item).await;
                    }
                }
            }
            Event::UndecryptableMessage(m)
                if !matches!(m.decrypt_fail_mode, DecryptFailMode::Hide) =>
            {
                let converted = self.converter.undecryptable(&m.info);
                self.publish(converted).await;
            }
            Event::HistorySync(sync) => {
                // Large: decoding and encrypting a chunk would otherwise stall other tasks.
                let converted =
                    tokio::task::block_in_place(|| sync.get().map(|s| self.converter.history(s)));
                match converted {
                    Some(converted) => self.publish(converted).await,
                    None => tracing::error!("a part of the chat history could not be read"),
                }
            }
            Event::Receipt(receipt) => {
                for event in self.converter.receipt(receipt) {
                    self.emit(event).await;
                }
            }
            Event::MarkChatAsReadUpdate(update) => {
                if let Some(event) = self.converter.marked_read(update) {
                    self.emit(event).await;
                }
            }
            Event::ContactUpdate(update) => {
                if let Some(event) = self.converter.contact(update) {
                    self.emit(event).await;
                }
            }
            Event::FavoriteStickerUpdate(update) => {
                let stickers = vec![convert::favorite_sticker(update)];
                self.publish(Converted {
                    stickers,
                    ..Default::default()
                })
                .await;
            }
            Event::MuteUpdate(update) => self.emit(self.converter.mute(update)).await,
            Event::PinUpdate(update) => self.emit(self.converter.pin(update)).await,
            Event::ArchiveUpdate(update) => self.emit(self.converter.archive(update)).await,
            Event::PictureUpdate(update) => {
                let jid = self.converter.jid(&update.jid);
                self.emit(WaEvent::PictureChanged(jid)).await;
            }
            Event::GroupUpdate(update) => {
                let group = self.converter.jid(&update.group_jid);
                match &*update.action {
                    GroupNotificationAction::Subject { subject, .. } => {
                        self.emit(group_name(&group, subject)).await;
                    }
                    GroupNotificationAction::Create { .. } => self.joined(client, group),
                    GroupNotificationAction::Add { participants, .. }
                        if self.converter.includes_me(participants) =>
                    {
                        self.joined(client, group);
                    }
                    GroupNotificationAction::Remove { participants, .. }
                        if self.converter.includes_me(participants) =>
                    {
                        self.emit(WaEvent::LeftGroup(group)).await;
                    }
                    GroupNotificationAction::Delete { .. } => {
                        self.emit(WaEvent::LeftGroup(group)).await;
                    }
                    _ => {}
                }
            }
            Event::IncomingCall(call) => {
                if let Some(event) = self.converter.call(call) {
                    self.emit(event).await;
                }
            }
            Event::MissedCall(call) => {
                let event = self.converter.missed_call(call);
                self.emit(event).await;
            }
            _ => {}
        }
        Ok(())
    }

    async fn on_connected(&mut self, client: &Arc<Client>) {
        self.converter
            .set_me(client.pn().as_ref(), client.lid().as_ref());
        if !self.connected {
            self.connected = true;
            self.emit(WaEvent::Connected).await;
        }
        if !self.groups_named {
            self.groups_named = true;
            tokio::spawn(learn_chat_states(self.db_path.clone(), client.clone()));
            let (client, events) = (client.clone(), self.events.clone());
            tokio::spawn(async move {
                match client.groups().list_participating().await {
                    Ok(groups) => {
                        let ids = groups.iter().map(|g| Jid(g.id.to_string())).collect();
                        let _ = events.send(WaEvent::Groups(ids)).await;
                        for group in groups {
                            if let Some(subject) = &group.subject {
                                let _ = events
                                    .send(group_name(&Jid(group.id.to_string()), subject))
                                    .await;
                            }
                        }
                    }
                    Err(e) => tracing::warn!("could not list the groups: {e}"),
                }
            });
        }
    }

    /// The user is in this group from now on.
    fn joined(&self, client: &Arc<Client>, group: Jid) {
        let (client, events) = (client.clone(), self.events.clone());
        // Not here: the answer may come only after the events that are waiting.
        tokio::spawn(async move {
            let _ = events.send(WaEvent::JoinedGroup(group.clone())).await;
            let Ok(raw) = group.0.parse() else { return };
            match client.groups().fetch_metadata(&raw).await {
                Ok(found) => {
                    if let Some(subject) = &found.subject {
                        let _ = events.send(group_name(&group, subject)).await;
                    }
                }
                Err(e) => tracing::warn!("could not get the name of a new group: {e}"),
            }
        });
    }

    /// A vote in a poll is encrypted with the poll's secret, kept when the poll arrived.
    async fn read_vote(&mut self, item: &InboundMessage) {
        let Some(vote) = polls::vote(&item.message) else {
            return;
        };
        let source = &item.info.source;
        let chat = self.converter.chat_of(source);
        let poll = match self.with_db(|db| sources::get(db, &chat, &vote.poll_id)) {
            Ok(Some(poll)) => poll,
            // A poll from before this version, or from history: only the phone can show its votes.
            _ => return,
        };
        let Some(payload) = poll.payload else { return };
        let Ok(message) = whatsapp_rust::waproto::codec::message_decode(&payload) else {
            return;
        };
        let Some(MessageKind::Poll { options, .. }) = polls::poll(&message) else {
            return;
        };
        let Ok(creator) = poll.raw_sender.parse::<whatsapp_rust::Jid>() else {
            return;
        };
        let voter = source.sender.to_non_ad();
        let (creator_text, voter_text) = (creator.to_non_ad().to_string(), voter.to_string());
        let (other_creator, other_voter) = (
            self.converter.other_address(&creator),
            self.converter.other_address(&voter),
        );
        let who = polls::Addresses {
            creator: &creator_text,
            voter: &voter_text,
            other_creator: other_creator.as_deref(),
            other_voter: other_voter.as_deref(),
        };
        match polls::read_vote(&vote, &message, &options, &who) {
            Some(chosen) => {
                let event = WaEvent::Voted {
                    chat,
                    poll_id: vote.poll_id,
                    voter: self.converter.jid(&voter),
                    from_me: source.is_from_me,
                    options: chosen,
                    ts: item.info.timestamp.as_secs(),
                };
                self.emit(event).await;
            }
            None => tracing::warn!("a vote in a poll could not be read"),
        }
    }

    fn with_db<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut db = lock(&self.shared.db);
        if db.is_none() {
            *db = Some(db::open(&self.db_path)?);
        }
        f(db.as_mut().expect("opened above"))
    }

    async fn deliver(&mut self, delivery: Delivery) {
        if self.stored.len() > 10_000 {
            // Left over from connections that ended in between. A repeated message changes nothing.
            self.stored.clear();
        }
        for item in &delivery.messages {
            let converted = self.converter.message(&item.message, &item.info);
            self.publish(converted).await;
            self.read_vote(item).await;
            self.stored.insert(key(item));
        }
        let (checkpoint, reached) = Checkpoint::new();
        self.emit(WaEvent::Checkpoint(checkpoint)).await;
        tokio::spawn(async move {
            if reached.await.is_ok() {
                let _ = delivery.stored.send(());
            }
        });
    }

    /// Records how to act on the messages before announcing them.
    async fn publish(&mut self, converted: Converted) {
        while let Err(e) = self.record(&converted) {
            tracing::error!("could not record messages: {e:#}");
            if !db::is_temporary(&e) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        for event in converted.events {
            self.emit(event).await;
        }
    }

    fn record(&self, converted: &Converted) -> Result<()> {
        if !converted.sources.is_empty() || !converted.stickers.is_empty() {
            tokio::task::block_in_place(|| {
                let mut db = lock(&self.shared.db);
                if db.is_none() {
                    *db = Some(db::open(&self.db_path)?);
                }
                let db = db.as_mut().expect("opened above");
                sources::put_all(db, &converted.sources)?;
                sources::put_stickers(db, &converted.stickers)
            })?;
        }
        Ok(())
    }

    async fn emit(&self, event: WaEvent) {
        // Fails only when the app is closing.
        let _ = self.events.send(event).await;
    }
}

/// Asks once for everything the phone has pinned or archived; changes after that come by themselves.
async fn learn_chat_states(db_path: PathBuf, client: Arc<Client>) {
    let learn = async {
        if db::kv::get(&db::open(&db_path)?, CHAT_STATES_KNOWN)?.is_some() {
            return Ok(());
        }
        let report = client
            .resync_app_state([WAPatchName::RegularLow], AppStateResyncMode::Snapshot)
            .await?;
        ensure!(report.all_synced(), "WhatsApp did not send all of them");
        db::kv::put(&db::open(&db_path)?, CHAT_STATES_KNOWN, b"1")
    };
    if let Err(e) = learn.await {
        tracing::warn!("could not get the pinned and archived chats: {e:#}");
    }
}

/// People are written in the app's texts as `@` and their phone number; WhatsApp wants the address it knows
/// them by in the group. Returns the text to send and the members tagged in it.
fn tag(text: &str, members: &[(whatsapp_rust::Jid, Jid)]) -> (String, Vec<whatsapp_rust::Jid>) {
    let mut sent = String::with_capacity(text.len());
    let mut tagged = Vec::new();
    let mut done = 0;
    while let Some(at) = text[done..].find('@').map(|a| a + done) {
        let end =
            (text[at + 1..].find(|c: char| !c.is_ascii_digit())).map_or(text.len(), |e| at + 1 + e);
        let number = &text[at + 1..end];
        // Not part of an email address.
        let free = !text[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let member = members
            .iter()
            .find(|(_, app)| app.0.split('@').next() == Some(number));
        sent.push_str(&text[done..at]);
        match member {
            Some((raw, _)) if free && !number.is_empty() => {
                sent.push('@');
                sent.push_str(&raw.user);
                if !tagged.contains(raw) {
                    tagged.push(raw.clone());
                }
            }
            _ => sent.push_str(&text[at..end]),
        }
        done = end;
    }
    sent.push_str(&text[done..]);
    (sent, tagged)
}

fn key(item: &InboundMessage) -> (String, String) {
    let source = &item.info.source;
    let from = format!("{} {}", source.chat, source.sender);
    (from, item.info.id.to_string())
}

fn group_name(jid: &Jid, subject: &str) -> wa::WaEvent {
    WaEvent::ContactName {
        jid: jid.clone(),
        name: subject.into(),
        saved: true,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_members_written_after_an_at_are_tagged() {
        let member =
            |raw: &str, app: &str| (raw.parse::<whatsapp_rust::Jid>().unwrap(), Jid(app.into()));
        let members = [
            member("111@lid", "391@s.whatsapp.net"),
            member("222@s.whatsapp.net", "222@s.whatsapp.net"),
            member("333@lid", "333@lid"),
        ];
        let (text, tagged) = tag(
            "hi @391 and @222 @391, not 333 or @3911 or a@391.it @333",
            &members,
        );
        assert_eq!(
            text,
            "hi @111 and @222 @111, not 333 or @3911 or a@391.it @333"
        );
        let tagged: Vec<String> = tagged.iter().map(ToString::to_string).collect();
        assert_eq!(tagged, ["111@lid", "222@s.whatsapp.net", "333@lid"]);
        assert_eq!(tag("no one", &members), ("no one".into(), vec![]));
    }
}
