//! The to-dos shared with the user's other PC, through a group with only the user.
//!
//! Each PC posts its changed to-dos there, whole, and takes the newer of each from what the other posts.

use std::time::Duration;

use anyhow::{Result, ensure};
use frigo_core::db::{kv, messages, todos};
use frigo_core::model::{Ack, Jid, MessageKind, Origin};
use frigo_core::todo_sync::{self, GROUP_NAME, Payload};
use frigo_core::unix_now;

use crate::Agent;

use frigo_core::todo_sync::GROUP_KEY as GROUP;
/// The last message of the group read, by the order it was stored in.
const READ: &str = "todo_sync.read";
/// Set once this PC has asked the other for all its to-dos.
const ASKED: &str = "todo_sync.asked";
/// How long WhatsApp may take to accept a post.
const ACCEPTED_WITHIN: Duration = Duration::from_secs(30);

impl Agent {
    /// Takes what the other PC posted and posts what changed here. Returns whether any to-do changed here.
    pub async fn sync_todos(&self) -> Result<bool> {
        let Some(group) = self.sync_group().await? else {
            return Ok(false);
        };
        let changed = self.take_posted(&group)?;
        let asked = self
            .runtime
            .with_writer(|conn| Ok(kv::get(conn, ASKED)?.is_some()))?;
        let due = self.runtime.with_writer(todos::unposted)?;
        if !asked || !due.is_empty() {
            // Somebody added to the group would read every to-do.
            ensure!(
                self.only_me(&group).await?,
                "somebody else is in the group for the to-dos: they are not shared"
            );
        }
        if changed {
            self.write_page();
        }
        if !asked {
            // A PC linked later may not have what was posted before.
            if self.post(&group, &todo_sync::resend()).await? {
                self.runtime
                    .with_writer(|conn| kv::put(conn, ASKED, b"1"))?;
            }
        }
        for (text, records) in todo_sync::encode(&due)
            .iter()
            .zip(due.chunks(todo_sync::PER_MESSAGE))
        {
            if !self.post(&group, text).await? {
                break;
            }
            self.runtime.with_writer(|conn| {
                records
                    .iter()
                    .try_for_each(|r| todos::mark_posted(conn, &r.uid, r.changed))
            })?;
        }
        Ok(changed)
    }

    /// The group, found among the chats or, on the PC that runs the check, made.
    async fn sync_group(&self) -> Result<Option<Jid>> {
        let stored = self.runtime.with_writer(|conn| kv::get(conn, GROUP))?;
        if let Some(group) = stored.and_then(|v| String::from_utf8(v).ok()) {
            return Ok(Some(Jid(group)));
        }
        // Only a group with nobody else in it: somebody could name theirs the same and add the user.
        let named: Vec<Jid> = self
            .runtime
            .chats()?
            .into_iter()
            .filter(|c| c.is_group && !c.left && c.name == GROUP_NAME)
            .map(|c| c.jid)
            .collect();
        let mut found = None;
        for group in named {
            if self.only_me(&group).await? {
                found = Some(group);
                break;
            }
        }
        let group = match found {
            Some(group) => group,
            None if self.settings()?.here => {
                let group = self.runtime.create_group(GROUP_NAME).await?;
                self.runtime.set_archived(&group, true).await?;
                self.runtime.set_muted(&group, None).await?;
                tracing::info!("made the group for the to-dos");
                group
            }
            None => return Ok(None),
        };
        self.runtime
            .with_writer(|conn| kv::put(conn, GROUP, group.0.as_bytes()))?;
        Ok(Some(group))
    }

    /// Applies the posts of the other PC that weren't read yet.
    fn take_posted(&self, group: &Jid) -> Result<bool> {
        self.runtime.with_writer(|conn| {
            let read = kv::get(conn, READ)?
                .and_then(|v| String::from_utf8(v).ok()?.parse().ok())
                .unwrap_or(0);
            let mut changed = false;
            let mut last = read;
            let now = unix_now();
            loop {
                let found = messages::after_place(conn, group, (i64::MIN, last), 200)?;
                let Some((newest, _)) = found.last() else {
                    break;
                };
                last = *newest;
                for (_, message) in &found {
                    // Only what the user's other PC posted: what this PC posted is already here.
                    let theirs = message.from_me && message.origin != Some(Origin::Here);
                    let said = message
                        .text
                        .as_deref()
                        .filter(|_| message.kind == MessageKind::Text);
                    match said.filter(|_| theirs).and_then(todo_sync::decode) {
                        Some(Payload::Todos(records)) => {
                            let fit = records.iter().filter(|r| todo_sync::in_shape(r, now));
                            for record in fit {
                                match todos::merge(conn, record) {
                                    Ok(merged) => changed |= merged,
                                    Err(e) => tracing::warn!("a shared to-do was not taken: {e:#}"),
                                }
                            }
                        }
                        Some(Payload::Resend) => todos::repost_all(conn)?,
                        None => {}
                    }
                }
            }
            if last != read {
                kv::put(conn, READ, last.to_string().as_bytes())?;
            }
            Ok(changed)
        })
    }

    /// Whether the user is the only one in the group.
    async fn only_me(&self, group: &Jid) -> Result<bool> {
        Ok(self.runtime.members(group).await?.is_empty())
    }

    /// Sends one message to the group. Returns whether WhatsApp accepted it.
    async fn post(&self, group: &Jid, text: &str) -> Result<bool> {
        let sent = self.runtime.send_text_by(group, text, None, Origin::Here)?;
        let ack = self
            .runtime
            .outcome(group, &sent.message.id, ACCEPTED_WITHIN)
            .await?;
        Ok(!matches!(ack, Ack::Pending | Ack::Failed))
    }
}
