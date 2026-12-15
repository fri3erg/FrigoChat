//! Requests to the assistant in the user's own chat: `@claude …` and the conversation that follows.

use anyhow::Result;
use chrono::{DateTime, Local};
use frigo_core::db::{assistant, kv, messages};
use frigo_core::model::{Jid, Message, Origin};
use frigo_core::unix_now;

use crate::Agent;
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
    m.from_me && !m.forwarded && matches!(m.origin, Some(Origin::Phone | Origin::Here))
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
        let sent = self.runtime.send_text(own, text, None)?;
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
}
