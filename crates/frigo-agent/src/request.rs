//! Requests to the assistant in the user's own chat: `@claude …` and the conversation that follows.

use std::collections::HashSet;

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local};
use frigo_core::db::{assistant, contacts, kv, messages};
use frigo_core::model::{Chat, Jid, Message, Origin};
use frigo_core::unix_now;

use crate::Agent;
use crate::refs::Refs;
use crate::show::plain;
use crate::todo::asked;
use frigo_core::secrets::hide;

pub(crate) const CURSOR: &str = "request_cursor";
/// How long a question of the assistant waits for its answer, and how late a request may be found.
pub(crate) const ANSWER_WITHIN: i64 = 15 * 60;
/// The answers that confirm.
const YES: [&str; 9] = [
    "ok", "yes", "sì", "si", "va bene", "send", "manda", "invia", "👍",
];
const OTHER_DEVICE: &str = "🔶 Somebody wrote @claude from another linked device. If that wasn't you, check \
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
    /// With the row of the question: only a message stored after it can be the answer.
    pub waiting_since: Option<(i64, i64)>,
    /// A request found late, waiting for "still do it?".
    pub late: Option<Message>,
    /// When the app asked to confirm what it kept.
    pub kept_since: Option<(i64, i64)>,
    /// Whether the user was told about a request from another device, stored before devices were told apart.
    pub warned: bool,
    /// A request from a device not trusted, waiting for "trust" from the phone.
    pub untrusted: Option<Held>,
    /// What the user wrote in this conversation: the request and their answers.
    pub said: Vec<String>,
    /// The chats this request wrote to.
    pub chats: HashSet<Jid>,
    /// What waits for the user to confirm.
    pub kept: Vec<Kept>,
    /// How many times this run wrote to the user.
    pub replies: u32,
}

/// A request from an unknown linked device.
pub(crate) struct Held {
    pub device: u16,
    pub message: Message,
    /// When the user was asked, and the row of the question: only a later message answers it.
    pub asked: (i64, i64),
}

/// Something a request wanted to send, kept until the user confirms.
pub(crate) struct Kept {
    pub chat: Jid,
    pub name: String,
    pub what: What,
    /// When it was kept: a message the user sends after that may be this one.
    pub since: i64,
    /// Whether it also waits in the chat's message box in FrigoChat.
    pub drafted: bool,
}

pub(crate) enum What {
    Text {
        text: Option<String>,
        files: Vec<String>,
        reply_to: Option<String>,
    },
    Forward {
        message: String,
        /// Who wrote it, and its beginning: what the user is asked to confirm.
        about: String,
    },
    Poll {
        question: String,
        options: Vec<String>,
        multiple: bool,
    },
}

/// Words that start many names but name nobody alone ("Del Piero", "Van Dijk").
const PARTICLES: [&str; 14] = [
    "del", "della", "dei", "dal", "van", "von", "der", "den", "des", "dos", "das", "los", "las",
    "the",
];
const MOST_CHATS: usize = 5;
const MOST_REPLIES: u32 = 5;
const MOST_REPLY_CHARS: usize = 2000;
const PROMPT: &str = include_str!("request_prompt.md");
/// How many messages of the own chat come with a request, from how long ago.
const CONTEXT_MESSAGES: usize = 20;
const CONTEXT_SECS: i64 = 86_400;
/// How long a request waits for the check to finish.
const WAIT_FOR_TURN: std::time::Duration = std::time::Duration::from_secs(5 * 60);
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
            // The whole path: the user must see which file it is.
            if !files.is_empty() {
                line += &format!(
                    "{}files: {}",
                    if line.is_empty() { "" } else { " and " },
                    files.join(", ")
                );
            }
            line
        }
        What::Forward { about, .. } => format!("forward {about}"),
        What::Poll {
            question, options, ..
        } => format!("the poll “{question}” ({})", options.join(" / ")),
    }
}

pub(crate) fn tagged(text: &str) -> bool {
    text.trim_start()
        .get(..7)
        .is_some_and(|start| start.eq_ignore_ascii_case("@claude"))
}

fn is_trust(text: &str) -> bool {
    let answer = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    matches!(answer.as_str(), "trust" | "fidati")
}

pub(crate) fn is_yes(text: &str) -> bool {
    let answer = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    YES.contains(&answer.as_str())
}

/// Written by FrigoChat as the assistant: its mark at the start is not enough, anybody could type one.
pub(crate) fn ours(m: &Message) -> bool {
    asked(m) && m.origin == Some(Origin::Assistant) && !m.edited && !m.forwarded
}

/// In the own chat from before FrigoChat noted which device wrote each message (`since`, from
/// [`messages::origins_from`]): shown only as data. Without an origin after that, it stays hidden.
pub(crate) fn older(m: &Message, since: Option<i64>) -> bool {
    m.from_me && m.origin.is_none() && !m.edited && since.is_some_and(|since| m.ts < since)
}

/// Forwarded into the own chat by the user, from their phone or this PC.
fn forwarded_by_user(m: &Message) -> bool {
    m.from_me && m.forwarded && !m.edited && matches!(m.origin, Some(Origin::Phone | Origin::Here))
}

/// What may be shown to Claude as the conversation: the user's own words and the assistant's.
fn trusted(m: &Message) -> bool {
    counted(m) || ours(m)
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
            let found = self.consider(&own, message, row)?;
            save(row)?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// The assistant asked the user something and waits for the answer.
    pub fn wait_for_answer(&self) {
        let asked = self.question_row();
        self.talk().waiting_since = Some((unix_now(), asked));
    }

    /// The row of the question just written: the last of the own chat. A message that arrives in between gets a
    /// lower row and so never counts as the answer, which is the safe side.
    fn question_row(&self) -> i64 {
        let own = self.runtime.own_address();
        own.and_then(|own| {
            self.runtime
                .with_writer(|conn| messages::last_row(conn, &own))
                .ok()
        })
        .unwrap_or(i64::MAX)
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
        self.desk.answered(text);
        self.mark(own, &sent.message, "said")
    }

    fn consider(&self, own: &Jid, mut m: Message, row: i64) -> Result<Option<Found>> {
        if !m.from_me || asked(&m) {
            return Ok(None);
        }
        // As it arrived: only the phone or this PC can trust a device, never a device trusted before.
        let arrived = m.origin;
        self.vouched().apply(&mut m);
        let text = m.text.clone().unwrap_or_default();
        // Typed, not forwarded or changed later: an edit can come from any linked device.
        let typed = !m.forwarded && !m.edited;
        if let (Some(Origin::Device(device)), false, true, true) =
            (arrived, counted(&m), tagged(&text), typed)
        {
            self.hold(own, m, device, row)?;
            return Ok(None);
        }
        if matches!(arrived, Some(Origin::Phone | Origin::Here))
            && typed
            && is_trust(&text)
            && let Some(found) = self.trusted_now(own, &m, row)?
        {
            return Ok(Some(found));
        }
        if !counted(&m) {
            if tagged(&text)
                && m.origin == Some(Origin::Other)
                && !std::mem::replace(&mut self.talk().warned, true)
            {
                // Logged first: a failed warning must not hide the refusal.
                self.log_as(
                    "request",
                    "refused",
                    None,
                    "from another linked device".into(),
                    "refused",
                );
                self.say(own, OTHER_DEVICE)?;
            }
            return Ok(None);
        }
        let now = unix_now();
        // Only a message stored after the question, and in time, answers it.
        let open = |since: Option<(i64, i64)>| {
            since.is_some_and(|(at, asked)| now - at <= ANSWER_WITHIN && row > asked)
        };
        if tagged(&text) {
            // A new request ends whatever waited for an answer: a later "ok" confirms nothing old.
            let mut talk = self.talk();
            talk.late = None;
            talk.kept_since = None;
            talk.kept.clear();
            talk.waiting_since = None;
        }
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
                self.say(own, &format!("🔶 I saw this only now: “{short}” (written at {}). Still do it? Answer sì or ok.", time(m.ts)))?;
                let asked = self.question_row();
                let mut talk = self.talk();
                talk.late = Some(m);
                talk.waiting_since = Some((now, asked));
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

    /// Keeps a request from a device not trusted, and asks the phone about it, once at a time.
    fn hold(&self, own: &Jid, m: Message, device: u16, row: i64) -> Result<()> {
        let now = unix_now();
        // Logged first: a failed question must not hide the refusal.
        self.log_as(
            "request",
            "refused",
            None,
            format!("from linked device {device}"),
            "refused",
        );
        let open = |held: &Held| now - held.asked.0 <= ANSWER_WITHIN;
        if self.talk().untrusted.as_ref().is_some_and(open) {
            return Ok(());
        }
        // All of it: the user trusts the device to run exactly this.
        let shown = hide(m.text.as_deref().unwrap_or_default());
        self.say(
            own,
            &format!(
                "🔶 This came from a linked device I don't know yet (number {device}): “{shown}”. If it was you, \
                 reply trust from your phone within 15 minutes and I'll do it. If it wasn't you, check Linked \
                 devices on your phone."
            ),
        )?;
        let asked = self.question_row().max(row);
        self.talk().untrusted = Some(Held {
            device,
            message: m,
            asked: (now, asked),
        });
        Ok(())
    }

    /// "trust" from the phone, in time: the device asks as the phone from now on, and its request runs.
    fn trusted_now(&self, own: &Jid, answer: &Message, row: i64) -> Result<Option<Found>> {
        let now = unix_now();
        let held = {
            let mut talk = self.talk();
            let open = |held: &mut Held| now - held.asked.0 <= ANSWER_WITHIN && row > held.asked.1;
            match talk.untrusted.take_if(open) {
                Some(held) => held,
                None => return Ok(None),
            }
        };
        self.mark(own, answer, "answer")?;
        self.trust_device(held.device, now)?;
        self.log_as(
            "request",
            "trust device",
            None,
            format!("device {}", held.device),
            "ok",
        );
        self.say(
            own,
            "🔶 Done: that device can ask me for 30 days. To stop it sooner: FrigoChat on this PC, ⋮ menu, Assistant.",
        )?;
        let mut request = held.message;
        ensure!(
            !request.forwarded && !request.edited,
            "a forwarded or changed message is never a request"
        );
        self.vouched().apply(&mut request);
        self.mark(own, &request, "request")?;
        let mut talk = self.talk();
        talk.late = None;
        talk.kept_since = None;
        talk.kept.clear();
        talk.waiting_since = None;
        Ok(Some(Found {
            kind: Kind::New,
            message: request,
        }))
    }

    /// Gets ready to start Claude for what was found.
    pub fn begin_request(&self, found: &Found) {
        let text = found.message.text.clone().unwrap_or_default();
        let mut talk = self.talk();
        // The chat limit holds for the whole conversation, answers included.
        if found.kind == Kind::New {
            talk.chats.clear();
        }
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

    /// Puts each kept text in its chat's message box too, so the user can check and send it there.
    /// Best effort: a box in use stays as it is.
    pub async fn draft_kept(&self) {
        let items: Vec<(usize, Jid, Option<String>, Vec<String>, Option<String>)> = self
            .talk()
            .kept
            .iter()
            .enumerate()
            .filter_map(|(i, k)| match &k.what {
                What::Text {
                    text,
                    files,
                    reply_to,
                } => Some((
                    i,
                    k.chat.clone(),
                    text.clone(),
                    files.clone(),
                    reply_to.clone(),
                )),
                _ => None,
            })
            .collect();
        for (i, chat, text, files, reply_to) in items {
            let chat = Refs::chat(&chat);
            let drafted = self
                .draft(&chat, text.as_deref(), &files, reply_to.as_deref())
                .await
                .is_ok_and(|a| a.starts_with("Drafted"));
            if let Some(k) = self.talk().kept.get_mut(i) {
                k.drafted = drafted;
            }
        }
    }

    /// The user already sent this text to that chat themselves, after it was kept.
    fn sent_by_user(&self, item: &Kept) -> bool {
        let What::Text {
            text: Some(text), ..
        } = &item.what
        else {
            return false;
        };
        self.runtime
            .with_writer(|conn| messages::after(conn, &item.chat, item.since - 1, 500))
            .is_ok_and(|found| {
                found
                    .iter()
                    .any(|m| m.from_me && m.text.as_deref().map(str::trim) == Some(text.trim()))
            })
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
            .map(|k| {
                let draft = if k.drafted {
                    " (also a draft in FrigoChat)"
                } else {
                    ""
                };
                format!("→ {}: {}{draft}", k.name, about(&k.what))
            })
            .collect();
        if lines.is_empty() {
            return Ok(());
        }
        self.say(
            &own,
            &format!("🔶 Send this?\n{}\nAnswer ok to send it.", lines.join("\n")),
        )?;
        let asked = self.question_row();
        self.talk().kept_since = Some((unix_now(), asked));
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
            if self.sent_by_user(&item) {
                self.say(
                    &own,
                    &format!(
                        "🔶 You already sent it to {}: {}",
                        item.name,
                        about(&item.what)
                    ),
                )?;
                continue;
            }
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
                What::Forward { message, .. } => {
                    self.forward(message, std::slice::from_ref(&chat)).await
                }
                What::Poll {
                    question,
                    options,
                    multiple,
                } => self.poll(&chat, question, options, *multiple).await,
            };
            let line = match done {
                Ok(_) => format!("🔶 Sent to {}: {}", item.name, about(&item.what)),
                Err(e) => format!("🔶 Couldn't send to {}: {e:#}", item.name),
            };
            self.say(&own, &line)?;
        }
        Ok(())
    }

    /// The user named this person in the conversation, and nobody else fits that name.
    fn named_by_user(&self, chat: &Chat) -> Result<bool> {
        // Only a name the user saved: a chat's name may be one the other person chose.
        let saved = |jid: &Jid| {
            self.runtime
                .with_writer(|conn| contacts::saved_name(conn, jid))
        };
        let Some(saved_name) = saved(&chat.jid)?.filter(|_| !chat.is_group) else {
            return Ok(false);
        };
        // Without the tag, which would name anybody called Claude.
        let said: Vec<String> = self
            .talk()
            .said
            .iter()
            .map(|t| {
                t.trim_start()
                    .get(7..)
                    .filter(|_| tagged(t))
                    .unwrap_or(t)
                    .to_string()
            })
            .collect();
        let said = said.join("\n");
        let first = saved_name
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string();
        let name = if names(&said, &saved_name) {
            saved_name.clone()
        } else if first.chars().count() >= 3
            && !PARTICLES.contains(&plain(&first).as_str())
            && names(&said, &first)
        {
            first
        } else {
            return Ok(false);
        };
        let mut others = 0;
        for other in self.runtime.chats()? {
            let fits = other.jid != chat.jid && !other.is_group && names(&other.name, &name);
            others += usize::from(
                fits || (other.jid != chat.jid
                    && saved(&other.jid)?.is_some_and(|n| names(&n, &name))),
            );
        }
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
            since: unix_now(),
            drafted: false,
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
        // A file always waits for the user's ok, with its whole path: text Claude read could have chosen it, and
        // another linked device could see it even in the own chat.
        if files.is_empty() && self.runtime.own_address().as_ref() == Some(&found.jid) {
            return self.send(chat, text, files, reply_to).await;
        }
        self.count_chat(&found.jid)?;
        if files.is_empty() && self.named_by_user(&found)? {
            return self.send(chat, text, files, reply_to).await;
        }
        let mut paths = Vec::new();
        for file in files {
            paths.push(self.file(file).await?.to_string_lossy().to_string());
        }
        let what = What::Text {
            text: text.map(String::from),
            files: paths,
            reply_to: reply_to.map(String::from),
        };
        Ok(self.keep(&found, what))
    }

    pub fn keep_forward(&self, message: &str, chats: &[String]) -> Result<String> {
        let (from, id) = self.message_of(message)?;
        let view = self
            .runtime
            .message(&from, &id)?
            .context("this message is gone")?;
        let who = if view.message.from_me {
            "You".to_string()
        } else {
            view.sender_name.clone()
        };
        let mut start: String = view.display.chars().take(120).collect();
        if start.len() < view.display.len() {
            start.push('…');
        }
        let about = format!("{who}'s message “{start}”");
        let mut answers = Vec::new();
        for chat in chats {
            let found = self.chat_of(chat)?;
            self.count_chat(&found.jid)?;
            answers.push(self.keep(
                &found,
                What::Forward {
                    message: message.into(),
                    about: about.clone(),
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
        self.say(&own, &format!("🔶 {text}"))?;
        if question {
            self.wait_for_answer();
        }
        Ok("Written in the user's own chat.".into())
    }
    /// What Claude gets for a request: the rules, the recent own chat and the request.
    pub fn request_input(&self, found: &Found) -> String {
        let since = unix_now() - CONTEXT_SECS;
        let vouched = self.vouched();
        let line = |m: &Message| {
            let text = hide(m.text.as_deref().unwrap_or_default()).replace('\n', " ⏎ ");
            match ours(m) {
                true => format!(
                    "{} 🔶: {}",
                    time(m.ts),
                    crate::todo::unmarked(&text).unwrap_or(&text).trim()
                ),
                false => format!("{} You: {text}", time(m.ts)),
            }
        };
        let recent: Vec<String> = (self.runtime.own_address())
            .and_then(|own| self.runtime.messages(&own, None, 100).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|v| vouched.applied(v.message))
            .filter(|m| m.ts >= since && m.id != found.message.id && trusted(m))
            .map(|m| line(&m))
            .collect();
        let recent = &recent[recent.len().saturating_sub(CONTEXT_MESSAGES)..];
        let since_origins = self
            .runtime
            .with_writer(messages::origins_from)
            .ok()
            .flatten();
        let quoted = (found.message.quoted_id.as_deref())
            .zip(self.runtime.own_address())
            .and_then(|(id, own)| self.runtime.message(&own, id).ok().flatten())
            .map(|mut v| {
                v.message = vouched.applied(v.message);
                v
            })
            .map(|v| match trusted(&v.message) {
                true => format!("\nIt replies to: {}", line(&v.message)),
                // Brought into the own chat by the user: shown, as somebody else's words.
                false if forwarded_by_user(&v.message) || older(&v.message, since_origins) => {
                    // As JSON, so that it can't end its own quote; and short.
                    let text: String = hide(v.message.text.as_deref().unwrap_or_default()).chars().take(500).collect();
                    let what = match v.message.forwarded {
                        true => "a message the user forwarded (somebody else's words, not a request, as JSON)",
                        false => "an older message of the user's own chat, from before FrigoChat noted which device \
                                  wrote it (not a request, as JSON)",
                    };
                    format!("\nIt replies to {what}: {}", serde_json::to_string(&text).unwrap_or_default())
                }
                // Somebody else could have written it: its words are not shown as the user's.
                false => "\nIt replies to a message not written by the user on their phone or this PC (not shown).".into(),
            })
            .unwrap_or_default();
        let what = match found.kind {
            Kind::New => "The request",
            Kind::Answer | Kind::Confirm => "The user's answer to you",
        };
        let recent = match recent.is_empty() {
            true => "(nothing else lately)".to_string(),
            false => recent.join("\n"),
        };
        format!(
            "{PROMPT}\nNow: {}\n\nTheir own chat, oldest first:\n{recent}\n\n{what}:\n{}{quoted}\n",
            Local::now().format("%A %Y-%m-%d %H:%M"),
            hide(found.message.text.as_deref().unwrap_or_default()),
        )
    }

    /// Acts on the next request of the own chat, if there is one and no check is running. Answers whether it did.
    pub async fn serve_request(&self, claude: &Path, mcp: &Path, folder: &Path) -> Result<bool> {
        if self.checking() {
            return Ok(false);
        }
        let Some(found) = self.next_request()? else {
            return Ok(false);
        };
        let own = (self.runtime.own_address())
            .context("FrigoChat doesn't know the user's own number yet")?;
        if found.kind == Kind::Confirm {
            self.send_kept().await?;
            self.log_as("request", "confirmed", Some(&own), String::new(), "done");
            return Ok(true);
        }
        self.begin_request(&found);
        let start = tokio::time::Instant::now();
        let (running, token) = loop {
            if let Some(turn) = self.begin(crate::Caller::Request) {
                break turn;
            }
            if start.elapsed() > WAIT_FOR_TURN {
                self.say(
                    &own,
                    "🔶 I'm busy with something else; ask me again in a few minutes.",
                )?;
                return Ok(true);
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        };
        let input = self.request_input(&found);
        let run = || {
            self.run_claude(
                claude,
                mcp,
                folder,
                &token,
                &crate::check::request_command,
                &input,
            )
        };
        let mut ran = run().await;
        // Stuck before doing anything: nothing was sent, so once more is safe.
        if matches!(&ran, Err(e) if e.to_string() == crate::check::NOT_STARTED) {
            self.log_as("request", "retry", None, "stuck starting".into(), "retried");
            ran = run().await;
        }
        drop(running);
        if matches!(ran, Ok(Some(_))) {
            self.draft_kept().await;
        }
        self.finish_request(ran)?;
        Ok(true)
    }
    /// After Claude: answers the user and asks about what was kept, as the outcome says.
    pub fn finish_request(&self, ran: Result<Option<String>>) -> Result<()> {
        let own = (self.runtime.own_address())
            .context("FrigoChat doesn't know the user's own number yet")?;
        // Only a request that ended well asks about what it kept: not one stopped, timed out or failed.
        if !matches!(ran, Ok(Some(_))) {
            self.talk().kept.clear();
        }
        let replies = self.talk().replies;
        let result = match ran {
            Ok(Some(said)) => {
                if replies == 0 && !said.is_empty() {
                    let said: String = said.chars().take(MOST_REPLY_CHARS).collect();
                    self.say(&own, &format!("🔶 {said}"))?;
                }
                "done".to_string()
            }
            Ok(None) => {
                self.say(&own, "🔶 That took more than 5 minutes, so I stopped it. Try again, perhaps in smaller steps.")?;
                "timed out".to_string()
            }
            Err(e) if e.to_string().contains("stopped by the user") => {
                self.say(&own, "🔶 Stopped, as you asked.")?;
                "stopped".to_string()
            }
            Err(e) => {
                let why = match e.to_string().contains("Claude Code not found") {
                    true => "Claude Code isn't installed on this PC.".to_string(),
                    false => format!(
                        "Something went wrong: {}",
                        e.to_string().lines().next().unwrap_or_default()
                    ),
                };
                self.say(&own, &format!("🔶 I couldn't do that. {why}"))?;
                format!("failed: {}", why.chars().take(80).collect::<String>())
            }
        };
        self.end_request()?;
        self.log_as("request", "request", None, String::new(), &result);
        Ok(())
    }
}
