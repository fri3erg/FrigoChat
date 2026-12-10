//! Reads one chat on request. Never sends, never marks anything as read.
//!
//! `read_chat find <text>`          chats and contacts whose name contains the text
//! `read_chat read <chat> [days]`   members and the messages of the last days (default 14)
//! `read_chat link`                 links a device, showing the QR code in qr.html
//! `read_chat unlink`               removes the linked device and everything stored
//!
//! The session lives in `%LOCALAPPDATA%\FrigoChat\reader`. It keeps, encrypted, the names of
//! contacts and the newest message of each chat. The rest is fetched from the phone each time, so the
//! phone must be online. The phone only answers with what comes before a message it knows, hence the newest.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use frigo_core::db::{self, kv};
use frigo_core::model::Message;
use frigo_core::placeholder;
use frigo_core::wa::{WaClient, WaEvent};
use frigo_wa::{WhatsAppRust, convert::Converter, store::EncryptedStore};
use tokio::time::{Instant, timeout, timeout_at};
use whatsapp_rust::bot::Bot;
use whatsapp_rust::features::PresencePolicy;
use whatsapp_rust::prelude::*;
use whatsapp_rust::store::traits::{DeviceStore, ProtocolStore};
use whatsapp_rust::{AppStateResyncMode, WAPatchName};

const NAMES: &str = "reader.names";
const NEWEST: &str = "reader.newest.";
const PAGE: i32 = 50;
const MAX_PAGES: u32 = 12;

/// Address to (name in the address book, name they chose).
type Names = HashMap<String, (String, String)>;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let dir = PathBuf::from(std::env::var("LOCALAPPDATA")?)
        .join("FrigoChat")
        .join("reader");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("reader.db");
    match args[..] {
        ["link"] => link(&dir, path).await,
        ["unlink"] => unlink(path).await,
        ["find", text] => Reader::open(path).await?.find(text).await,
        ["read", chat] => Reader::open(path).await?.read(chat, 14).await,
        ["read", chat, days] => Reader::open(path).await?.read(chat, days.parse()?).await,
        _ => bail!("usage: read_chat find <text> | read <chat> [days] | link | unlink"),
    }?;
    // The connection's background tasks would keep the process alive.
    std::process::exit(0)
}

struct Reader {
    path: PathBuf,
    client: Arc<Client>,
    queue: async_channel::Receiver<Arc<Event>>,
    converter: Converter,
    names: Names,
    /// Received during this run, from any chat.
    messages: BTreeMap<(i64, String), Message>,
}

impl Reader {
    async fn open(path: PathBuf) -> Result<Self> {
        let store = Arc::new(EncryptedStore::open(&path).await?);
        if !store.exists().await? {
            bail!("not linked: run `read_chat link` and scan the QR code");
        }
        let mut converter = Converter::default();
        for known in store.get_all_lid_mappings().await? {
            converter.learn(&known.lid, &known.phone_number);
        }
        let bot = Bot::builder()
            .with_backend_arc(store)
            .with_presence_policy(PresencePolicy::Manual)
            .build()
            .await?;
        let client = bot.client();
        let (handler, queue) = ChannelEventHandler::unbounded();
        // Dropping the subscription would stop the events; it has to last as long as the process.
        std::mem::forget(client.subscribe_handler(handler));
        drop(tokio::spawn(async move { bot.spawn().await }));
        let saved = kv::get_secret(&db::open(&path)?, NAMES)?;
        let names = saved
            .map(|json| serde_json::from_slice(&json))
            .transpose()?
            .unwrap_or_default();
        let mut reader = Self {
            path,
            client,
            queue,
            converter,
            names,
            messages: BTreeMap::new(),
        };
        timeout(Duration::from_secs(60), reader.connected())
            .await
            .context("could not connect to WhatsApp")??;
        Ok(reader)
    }

    async fn connected(&mut self) -> Result<()> {
        let (me, lid) = (self.client.pn(), self.client.lid());
        self.converter.set_me(me.as_ref(), lid.as_ref());
        loop {
            let event = self.queue.recv().await?;
            match &*event {
                // Comes after the messages missed since the last run.
                Event::OfflineSyncCompleted(_) => break,
                Event::PairingQrCode(_) | Event::LoggedOut(_) => {
                    bail!("no longer linked: run `read_chat unlink`, then `read_chat link`")
                }
                event => {
                    self.take(event);
                }
            }
        }
        // WhatsApp delivers these only once.
        save_newest(&db::open(&self.path)?, self.messages.values())
    }

    async fn load_contacts(&mut self) -> Result<()> {
        // Contact names only come as a whole, so they are asked for only when needed.
        let client = self.client.clone();
        let resync = tokio::spawn(async move {
            client
                .resync_app_state(
                    [WAPatchName::CriticalUnblockLow],
                    AppStateResyncMode::Snapshot,
                )
                .await
                .is_ok()
        });
        self.listen(Duration::from_secs(8)).await;
        if !resync.await? {
            eprintln!("contact names could not be refreshed");
        }
        self.save_names()?;
        Ok(())
    }

    async fn find(&mut self, text: &str) -> Result<()> {
        self.load_contacts().await?;
        let wanted = text.to_lowercase();
        for group in self.client.groups().list_participating().await? {
            let name = group.subject.unwrap_or_default();
            if name.to_lowercase().contains(&wanted) {
                println!("{} | group | {name}", group.id);
            }
        }
        for (jid, (saved, chosen)) in &self.names {
            if !jid.ends_with("@g.us")
                && format!("{saved}\n{chosen}")
                    .to_lowercase()
                    .contains(&wanted)
            {
                println!(
                    "{jid} | person | {}",
                    if saved.is_empty() { chosen } else { saved }
                );
            }
        }
        Ok(())
    }

    async fn read(&mut self, chat: &str, days: i64) -> Result<()> {
        let raw: Jid = chat
            .parse()
            .context("not a chat address: use `read_chat find` first")?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let since = now - days * 86_400;
        if self.names.values().all(|(saved, _)| saved.is_empty()) {
            self.load_contacts().await?;
        }
        let conn = db::open(&self.path)?;
        let newest = kv::get_secret(&conn, &format!("{NEWEST}{chat}"))?;
        let mut complete = false;
        if let Some(json) = newest {
            let newest: Message = serde_json::from_slice(&json)?;
            let mut before = newest.clone();
            self.messages.insert((newest.ts, newest.id.clone()), newest);
            for _ in 0..MAX_PAGES {
                complete = before.ts < since;
                if complete
                    || !self
                        .ask(&raw, &before.id, before.from_me, before.ts)
                        .await?
                {
                    break;
                }
                let Some(oldest) = self.messages.values().find(|m| m.chat.0 == chat) else {
                    break;
                };
                if oldest.id == before.id {
                    complete = true;
                    break;
                }
                before = oldest.clone();
            }
        } else {
            // Nothing has arrived since linking, and the ids kept for older messages have no dates, so
            // sample them: good for small chats, partial for large ones.
            let mut ids: Vec<(String, bool)> = conn
                .prepare("SELECT id, from_me FROM message_source WHERE chat = ?1")?
                .query_map([chat], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for _ in 0..MAX_PAGES {
                let Some((id, from_me)) = ids.pop() else {
                    break;
                };
                if !self.ask(&raw, &id, from_me, now).await? {
                    break;
                }
                ids.retain(|(id, _)| !self.messages.values().any(|m| m.id == *id));
            }
        }
        let messages: BTreeMap<_, _> = std::mem::take(&mut self.messages)
            .into_iter()
            .filter(|(_, m)| m.chat.0 == chat)
            .collect();
        self.save_names()?;

        if chat.ends_with("@g.us") {
            let group = self.client.groups().fetch_metadata(&raw).await?;
            for p in &group.participants {
                for other in p.phone_number.iter().chain(&p.lid) {
                    self.converter.learn_pair(&p.jid, other);
                }
            }
            println!("# {}", group.subject.unwrap_or_default());
            if let Some(about) = group.description {
                println!("{about}");
            }
            let members: Vec<String> = group
                .participants
                .iter()
                .map(|p| {
                    self.name(
                        &self
                            .converter
                            .jid(p.phone_number.as_ref().unwrap_or(&p.jid))
                            .0,
                    )
                })
                .collect();
            println!("\n{} members: {}", members.len(), members.join(", "));
        } else {
            println!("# {}", self.name(chat));
        }
        println!();
        let mut day = String::new();
        for m in messages.values().filter(|m| m.ts >= since) {
            let (date, time) = local(m.ts)?;
            if date != day {
                println!("## {date}");
                day = date;
            }
            let who = if m.from_me {
                "You".into()
            } else {
                self.name(&m.sender.0)
            };
            let reply = m
                .quoted_id
                .as_ref()
                .and_then(|q| messages.values().find(|o| o.id == *q));
            let reply = reply
                .map(|o| {
                    format!(
                        " (re: {})",
                        self.with_mentions(&placeholder::preview(&o.kind, o.text.as_deref()))
                    )
                })
                .unwrap_or_default();
            let body = self.with_mentions(&placeholder::display_text(&m.kind, m.text.as_deref()));
            println!("{time} {who}{reply}: {body}");
        }
        if !complete {
            println!(
                "\nINCOMPLETE: messages are missing. Check that the phone is online, or retry after a new message."
            );
        }
        Ok(())
    }

    /// Asks the phone for the messages before this one. False if it does not answer.
    async fn ask(&mut self, chat: &Jid, id: &str, from_me: bool, ts: i64) -> Result<bool> {
        let client = self.client.clone();
        client
            .fetch_message_history(chat, id, from_me, ts * 1000, PAGE)
            .await?;
        Ok(self.listen(Duration::from_secs(25)).await)
    }

    /// Takes events until `limit`, or until a moment after the phone sends history. True if it did.
    async fn listen(&mut self, limit: Duration) -> bool {
        let mut until = Instant::now() + limit;
        let mut answered = false;
        while let Ok(Ok(event)) = timeout_at(until, self.queue.recv()).await {
            if self.take(&event) {
                answered = true;
                until = Instant::now() + Duration::from_secs(1);
            }
        }
        answered
    }

    /// True for history.
    fn take(&mut self, event: &Event) -> bool {
        let events = match event {
            Event::HistorySync(sync) => {
                let converted = sync.get().map(|s| self.converter.history(s));
                converted.map(|c| c.events).unwrap_or_default()
            }
            Event::Messages(batch) => {
                let messages = batch.messages.iter();
                messages
                    .flat_map(|m| self.converter.message(&m.message, &m.info).events)
                    .collect()
            }
            Event::ContactUpdate(update) => self.converter.contact(update).into_iter().collect(),
            _ => return false,
        };
        for event in events {
            match event {
                WaEvent::ContactName { jid, name, saved } => {
                    let entry = self.names.entry(jid.0).or_default();
                    *(if saved { &mut entry.0 } else { &mut entry.1 }) = name;
                }
                WaEvent::History(m) | WaEvent::Message(m) => {
                    self.messages.insert((m.ts, m.id.clone()), m);
                }
                _ => {}
            }
        }
        matches!(event, Event::HistorySync(_))
    }

    /// Mentions come as `@` and the number of an address.
    fn with_mentions(&self, text: &str) -> String {
        let mut parts = text.split('@');
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let end = part
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(part.len());
            let (number, rest) = part.split_at(end);
            let known = ["lid", "s.whatsapp.net"].iter().find_map(|server| {
                let jid = self
                    .converter
                    .jid(&format!("{number}@{server}").parse().ok()?)
                    .0;
                let name = self.name(&jid);
                (number.len() > 5 && !name.starts_with(|c: char| c.is_ascii_digit()))
                    .then_some(name)
            });
            out += &format!("@{}{rest}", known.as_deref().unwrap_or(number));
        }
        out
    }

    fn name(&self, jid: &str) -> String {
        if self
            .client
            .pn()
            .is_some_and(|me| self.converter.jid(&me).0 == jid)
        {
            return "You".into();
        }
        match self.names.get(jid) {
            Some((saved, _)) if !saved.is_empty() => saved.clone(),
            Some((_, chosen)) if !chosen.is_empty() => format!("~{chosen}"),
            _ => jid.split('@').next().unwrap_or(jid).to_string(),
        }
    }

    fn save_names(&self) -> Result<()> {
        kv::put_secret(
            &db::open(&self.path)?,
            NAMES,
            &serde_json::to_vec(&self.names)?,
        )
    }
}

/// Keeps the last message of each chat. `messages` must be the newest there are.
fn save_newest<'a>(
    conn: &rusqlite::Connection,
    messages: impl Iterator<Item = &'a Message>,
) -> Result<()> {
    let mut newest = HashMap::<&str, &Message>::new();
    for m in messages {
        let known = newest.entry(&m.chat.0).or_insert(m);
        if known.ts <= m.ts {
            *known = m;
        }
    }
    for (chat, m) in newest {
        kv::put_secret(conn, &format!("{NEWEST}{chat}"), &serde_json::to_vec(m)?)?;
    }
    Ok(())
}

/// Date and time on this computer's clock.
fn local(ts: i64) -> Result<(String, String)> {
    let time = chrono::DateTime::from_timestamp(ts, 0)
        .context("bad time")?
        .with_timezone(&chrono::Local);
    Ok((
        time.format("%a %Y-%m-%d").to_string(),
        time.format("%H:%M").to_string(),
    ))
}

async fn link(dir: &std::path::Path, path: PathBuf) -> Result<()> {
    let client = WhatsAppRust::new(path.clone());
    let (tx, mut events) = tokio::sync::mpsc::channel(256);
    client.connect(tx).await?;
    let html = dir.join("qr.html");
    let mut opened = false;
    while let Some(event) = events.recv().await {
        match event {
            WaEvent::Qr(code) => {
                let image = qrcode::QrCode::new(code)?
                    .render::<qrcode::render::svg::Color>()
                    .min_dimensions(420, 420)
                    .build();
                page(
                    &html,
                    &format!("<h2>Phone: WhatsApp, Linked devices, Link a device</h2>{image}"),
                )?;
                if !opened {
                    opened = true;
                    Command::new("explorer").arg(&html).spawn()?;
                }
            }
            WaEvent::Connected => {
                page(&html, "<h2>Linked. You can close this page.</h2>")?;
                // Let the first sync finish: it carries the keys that the other commands need.
                let mut messages = vec![];
                let _ = timeout(Duration::from_secs(90), async {
                    while let Some(event) = events.recv().await {
                        if let WaEvent::History(m) | WaEvent::Message(m) = event {
                            messages.push(m);
                        }
                    }
                })
                .await;
                save_newest(&db::open(&path)?, messages.iter())?;
                println!("linked");
                return Ok(());
            }
            WaEvent::Disconnected { reason, .. } => eprintln!("{reason}"),
            _ => {}
        }
    }
    bail!("not linked")
}

async fn unlink(path: PathBuf) -> Result<()> {
    let client = WhatsAppRust::new(path.clone());
    let (tx, mut events) = tokio::sync::mpsc::channel(256);
    client.connect(tx).await?;
    let mut seen = HashSet::new();
    let done = async {
        while let Some(event) = events.recv().await {
            match event {
                WaEvent::Connected if seen.insert("connected") => client.logout().await?,
                WaEvent::LoggedOut | WaEvent::Qr(_) => return Ok(()),
                _ => {}
            }
        }
        bail!("the connection ended first")
    };
    timeout(Duration::from_secs(90), done)
        .await
        .context("WhatsApp did not answer")??;
    db::open(&path)?.execute("DELETE FROM kv WHERE key LIKE 'reader.%'", [])?;
    println!("unlinked");
    Ok(())
}

fn page(file: &std::path::Path, body: &str) -> Result<()> {
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=3><title>FrigoChat</title>\
         <body style='font-family:sans-serif;text-align:center;background:#fff;color:#111'>{body}"
    );
    Ok(std::fs::write(file, html)?)
}
