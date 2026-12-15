//! Requests to the assistant in the user's own chat: `@claude …` and the conversation that follows.

use std::collections::HashSet;

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local};
use frigo_core::db::{assistant, kv, messages};
use frigo_core::model::{Chat, Jid, Message, Origin};
use frigo_core::unix_now;

use crate::Agent;
use crate::refs::Refs;
use crate::show::plain;
use crate::todo::asked;

const CURSOR: &str = "request_cursor";
/// How long a question of the assistant waits for its answer, and how late a request may be found.
pub(crate) const ANSWER_WITHIN: i64 = 15 * 60;
/// The answers that confirm.
const YES: [&str; 9] = [
    "ok", "yes", "sì", "si", "va bene", "send", "manda", "invia", "👍",
];
const OTHER_DEVICE: &str = "🤖 Somebody wrote @claude from another linked device. If that wasn't you, check \
                            Linked devices on your phone.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A new request, starting with `@claude`.
    New,
    /// The user's answer to a question of the assistant.
    Answer,
    /// "ok" to what the app kept for the user to confirm.
    Confirm,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub kind: Kind,
    pub message: Message,
}

/// Where the conversation in the own chat stands.
#[derive(Default)]
pub(crate) struct Talk {
    /// Since when the assistant waits for an answer.
    pub waiting_since: Option<i64>,
    /// A request found late, waiting for "still do it?".
    pub late: Option<Message>,
    /// When the app asked to confirm what it kept.
    pub kept_since: Option<i64>,
    /// Whether the user was told about a request from another device.
    pub warned: bool,
    /// What the user wrote in this conversation: the request and their answers.
    pub said: Vec<String>,
    /// The chats this request wrote to.
    pub chats: HashSet<Jid>,
    /// What waits for the user to confirm.
    pub kept: Vec<Kept>,
    /// How many times this run wrote to the user.
    pub replies: u32,
}

/// Something a request wanted to send, kept until the user confirms.
pub(crate) struct Kept {
    pub chat: Jid,
    pub name: String,
    pub what: What,
}

pub(crate) enum What {
    Text {
        text: Option<String>,
        files: Vec<String>,
        reply_to: Option<String>,
    },
    Forward {
        message: String,
    },
    Poll {
        question: String,
        options: Vec<String>,
        multiple: bool,
    },
}

const MOST_CHATS: usize = 5;
const MOST_REPLIES: u32 = 5;
const MOST_REPLY_CHARS: usize = 2000;
const KEPT: &str = "the app asks the user in their own chat before sending, and sends it itself if they confirm. \
                    Don't send it again; tell the user what you prepared.";

/// `text` with the name in it as a whole word or words.
fn names(text: &str, name: &str) -> bool {
    let words = |s: &str| {
        plain(s)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let (said, name) = (words(text), words(name));
    !name.is_empty() && said.windows(name.len()).any(|w| w == name.as_slice())
}

fn about(what: &What) -> String {
    match what {
        What::Text { text, files, .. } => {
            let mut line = text
                .as_deref()
                .map(|t| format!("“{t}”"))
                .unwrap_or_default();
            let names: Vec<&str> = files
                .iter()
                .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f))
                .collect();
            if !names.is_empty() {
                line += &format!(
                    "{}files: {}",
                    if line.is_empty() { "" } else { " and " },
                    names.join(", ")
                );
            }
            line
        }
        What::Forward { .. } => "a forwarded message".into(),
        What::Poll { question, .. } => format!("the poll “{question}”"),
    }
}

pub(crate) fn tagged(text: &str) -> bool {
    text.trim_start()
        .get(..7)
        .is_some_and(|start| start.eq_ignore_ascii_case("@claude"))
}

pub(crate) fn is_yes(text: &str) -> bool {
    let answer = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    YES.contains(&answer.as_str())
}

/// Written by the user on their phone or in this FrigoChat, in their own words.
fn counted(m: &Message) -> bool {
    // An edit can come from any linked device: an edited message never counts.
    m.from_me && !m.forwarded && !m.edited && matches!(m.origin, Some(Origin::Phone | Origin::Here))
}

fn time(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|at| at.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

impl Agent {
    /// The next message of the own chat the assistant must act on, if any. Each message is looked at once.
    pub fn next_request(&self) -> Result<Option<Found>> {
        let Some(own) = self.runtime.own_address() else {
            return Ok(None);
        };
        let settings = self.settings()?;
        let last = self
            .runtime
            .with_writer(|conn| messages::last_row(conn, &own))?;
        let cursor = self.runtime.with_writer(|conn| {
            Ok(kv::get(conn, CURSOR)?.and_then(|v| String::from_utf8(v).ok()?.parse::<i64>().ok()))
        })?;
        let save = |row: i64| {
            self.runtime
                .with_writer(|conn| kv::put(conn, CURSOR, row.to_string().as_bytes()))
        };
        // What was written before, or while the assistant was off or on another PC, is never acted on.
        let (Some(start), true, true) = (cursor, settings.enabled, settings.here) else {
            save(last)?;
            return Ok(None);
        };
        let rows = self
            .runtime
            .with_writer(|conn| messages::after_place(conn, &own, (i64::MIN, start), 500))?;
        for (row, message) in rows {
            let found = self.consider(&own, message)?;
            save(row)?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// The assistant asked the user something and waits for the answer.
    pub fn wait_for_answer(&self) {
        self.talk().waiting_since = Some(unix_now());
    }

    pub(crate) fn talk(&self) -> std::sync::MutexGuard<'_, Talk> {
        self.talk.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mark(&self, own: &Jid, message: &Message, role: &str) -> Result<()> {
        self.runtime
            .with_writer(|conn| assistant::mark(conn, own, &message.id, role))
    }

    /// Writes in the own chat as the assistant. Its messages are never requests or to-dos.
    pub(crate) fn say(&self, own: &Jid, text: &str) -> Result<()> {
        let sent = self
            .runtime
            .send_text_by(own, text, None, Origin::Assistant)?;
        self.mark(own, &sent.message, "said")
    }

    fn consider(&self, own: &Jid, m: Message) -> Result<Option<Found>> {
        if !m.from_me || asked(&m) {
            return Ok(None);
        }
        let text = m.text.clone().unwrap_or_default();
        if !counted(&m) {
            if tagged(&text)
                && m.origin == Some(Origin::Other)
                && !std::mem::replace(&mut self.talk().warned, true)
            {
                self.say(own, OTHER_DEVICE)?;
                self.log_as(
                    "request",
                    "refused",
                    None,
                    "from another linked device".into(),
                    "refused",
                );
            }
            return Ok(None);
        }
        let now = unix_now();
        let open =
            |since: Option<i64>| since.is_some_and(|s| now - s <= ANSWER_WITHIN && m.ts >= s - 60);
        let late = {
            let mut talk = self.talk();
            let waiting = open(talk.waiting_since);
            talk.late.take().filter(|_| waiting)
        };
        if let Some(late) = late {
            self.talk().waiting_since = None;
            self.mark(own, &m, "answer")?;
            return Ok(is_yes(&text).then_some(Found {
                kind: Kind::New,
                message: late,
            }));
        }
        if open(self.talk().kept_since) {
            self.talk().kept_since = None;
            self.mark(own, &m, "answer")?;
            let kind = if is_yes(&text) {
                Kind::Confirm
            } else {
                Kind::Answer
            };
            return Ok(Some(Found { kind, message: m }));
        }
        if tagged(&text) {
            self.mark(own, &m, "request")?;
            if now - m.ts > ANSWER_WITHIN {
                let short: String = text.chars().take(120).collect();
                self.say(own, &format!("🤖 I saw this only now: “{short}” (written at {}). Still do it? Answer sì or ok.", time(m.ts)))?;
                let mut talk = self.talk();
                talk.late = Some(m);
                talk.waiting_since = Some(now);
                return Ok(None);
            }
            self.talk().waiting_since = None;
            return Ok(Some(Found {
                kind: Kind::New,
                message: m,
            }));
        }
        if open(self.talk().waiting_since) {
            self.talk().waiting_since = None;
            self.mark(own, &m, "answer")?;
            return Ok(Some(Found {
                kind: Kind::Answer,
                message: m,
            }));
        }
        Ok(None)
    }

    /// Gets ready to start Claude for what was found.
    pub fn begin_request(&self, found: &Found) {
        let text = found.message.text.clone().unwrap_or_default();
        let mut talk = self.talk();
        talk.chats.clear();
        talk.replies = 0;
        match found.kind {
            Kind::New => talk.said = vec![text],
            Kind::Answer => talk.said.push(text),
            Kind::Confirm => {}
        }
        if found.kind != Kind::Confirm {
            talk.kept.clear();
        }
    }

    /// After Claude: asks the user to confirm what was kept, if anything.
    pub fn end_request(&self) -> Result<()> {
        let own = self
            .runtime
            .own_address()
            .context("FrigoChat doesn't know the user's own number yet")?;
        let lines: Vec<String> = self
            .talk()
            .kept
            .iter()
            .map(|k| format!("→ {}: {}", k.name, about(&k.what)))
            .collect();
        if lines.is_empty() {
            return Ok(());
        }
        self.say(
            &own,
            &format!("🤖 Send this?\n{}\nAnswer ok to send it.", lines.join("\n")),
        )?;
        self.talk().kept_since = Some(unix_now());
        Ok(())
    }

    /// Sends what the user confirmed, and says what went to whom.
    pub async fn send_kept(&self) -> Result<()> {
        let own = self
            .runtime
            .own_address()
            .context("FrigoChat doesn't know the user's own number yet")?;
        let kept = std::mem::take(&mut self.talk().kept);
        ensure!(!kept.is_empty(), "nothing is waiting to be sent");
        for item in kept {
            let chat = Refs::chat(&item.chat);
            let done = match &item.what {
                What::Text {
                    text,
                    files,
                    reply_to,
                } => {
                    self.send(&chat, text.as_deref(), files, reply_to.as_deref())
                        .await
                }
                What::Forward { message } => {
                    self.forward(message, std::slice::from_ref(&chat)).await
                }
                What::Poll {
                    question,
                    options,
                    multiple,
                } => self.poll(&chat, question, options, *multiple).await,
            };
            let line = match done {
                Ok(_) => format!("🤖 Sent to {}: {}", item.name, about(&item.what)),
                Err(e) => format!("🤖 Couldn't send to {}: {e:#}", item.name),
            };
            self.say(&own, &line)?;
        }
        Ok(())
    }

    /// The user named this person in the conversation, and nobody else fits that name.
    fn named_by_user(&self, chat: &Chat) -> Result<bool> {
        let unsaved = chat.name.starts_with(['~', '+']) || chat.name.trim().is_empty();
        if chat.is_group || unsaved {
            return Ok(false);
        }
        let said = self.talk().said.join("\n");
        let first = chat
            .name
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let name = if names(&said, &chat.name) {
            chat.name.clone()
        } else if first.chars().count() >= 2 && names(&said, &first) {
            first
        } else {
            return Ok(false);
        };
        let others = (self.runtime.chats()?.into_iter())
            .filter(|c| c.jid != chat.jid && !c.is_group && names(&c.name, &name))
            .count();
        Ok(others == 0)
    }

    fn count_chat(&self, chat: &Jid) -> Result<()> {
        let mut talk = self.talk();
        ensure!(
            talk.chats.contains(chat) || talk.chats.len() < MOST_CHATS,
            "at most {MOST_CHATS} chats a request"
        );
        talk.chats.insert(chat.clone());
        Ok(())
    }

    fn keep(&self, chat: &Chat, what: What) -> String {
        self.talk().kept.push(Kept {
            chat: chat.jid.clone(),
            name: chat.name.clone(),
            what,
        });
        format!("Kept for “{}”: {KEPT}", chat.name)
    }

    /// A send asked for in the own chat: at once to the own chat or to the one person the user named; otherwise kept.
    pub async fn request_send(
        &self,
        chat: &str,
        text: Option<&str>,
        files: &[String],
        reply_to: Option<&str>,
    ) -> Result<String> {
        let found = self.chat_of(chat)?;
        if self.runtime.own_address().as_ref() == Some(&found.jid) {
            return self.send(chat, text, files, reply_to).await;
        }
        self.count_chat(&found.jid)?;
        if self.named_by_user(&found)? {
            return self.send(chat, text, files, reply_to).await;
        }
        let what = What::Text {
            text: text.map(String::from),
            files: files.to_vec(),
            reply_to: reply_to.map(String::from),
        };
        Ok(self.keep(&found, what))
    }

    pub fn keep_forward(&self, message: &str, chats: &[String]) -> Result<String> {
        self.message_of(message)?;
        let mut answers = Vec::new();
        for chat in chats {
            let found = self.chat_of(chat)?;
            self.count_chat(&found.jid)?;
            answers.push(self.keep(
                &found,
                What::Forward {
                    message: message.into(),
                },
            ));
        }
        Ok(answers.join("\n"))
    }

    pub fn keep_poll(
        &self,
        chat: &str,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<String> {
        let found = self.chat_of(chat)?;
        self.count_chat(&found.jid)?;
        let what = What::Poll {
            question: question.into(),
            options: options.to_vec(),
            multiple,
        };
        Ok(self.keep(&found, what))
    }

    /// Writes to the user in their own chat; with `question`, their next message comes back.
    pub fn reply(&self, text: &str, question: bool) -> Result<String> {
        let own = self
            .runtime
            .own_address()
            .context("FrigoChat doesn't know the user's own number yet")?;
        let text = text.trim();
        ensure!(!text.is_empty(), "the reply is empty");
        ensure!(
            text.chars().count() <= MOST_REPLY_CHARS,
            "at most {MOST_REPLY_CHARS} characters"
        );
        {
            let mut talk = self.talk();
            if talk.replies >= MOST_REPLIES {
                bail!("at most {MOST_REPLIES} replies a request");
            }
            talk.replies += 1;
        }
        self.say(&own, &format!("🤖 {text}"))?;
        if question {
            self.wait_for_answer();
        }
        Ok("Written in the user's own chat.".into())
    }
}
