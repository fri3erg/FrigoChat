//! Sending, drafting and changing chats, and the limits for that.

use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, TimeZone};
use frigo_core::db::agent_log::{self, Entry, NOT_CONFIRMED, NOT_SENT, REFUSED};
use frigo_core::db::kv;
use frigo_core::model::{Ack, Chat, Jid};
use frigo_core::sync::{ConnState, UiEvent};
use frigo_core::unix_now;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::read::HIDDEN_OR_SYSTEM;
use crate::{Agent, Draft, Drafted, show};

const SENDS_A_DAY: u32 = 30;
const MOST_FILES: usize = 10;
/// Between two sends to other people.
const PAUSE: Duration = Duration::from_secs(3);
/// Programs that use tools often give up after a minute.
const CALL_WITHIN: Duration = Duration::from_secs(45);
/// For the user to answer, if they want to be asked.
const ASK_WITHIN: Duration = Duration::from_secs(30);
/// Between the files of one send.
const FILE_PAUSE: Duration = Duration::from_secs(1);
const PINNED: usize = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Whether the tools do anything at all.
    pub enabled: bool,
    /// Whether the user is asked before each send.
    pub ask: bool,
    /// How often the to-do check runs.
    #[serde(default)]
    pub check: crate::check::Every,
    /// Whether this PC runs the to-do check: only one of the user's PCs should.
    #[serde(default)]
    pub here: bool,
}

pub(crate) const TURNED_OFF: &str =
    "The assistant is turned off. The user can turn it on in FrigoChat: ⋮ menu, Assistant.";
const ENABLED: &str = "agent.enabled";
const ASK: &str = "agent.ask";
const CHECK: &str = "agent.check";
const HERE: &str = "agent.here";

impl Agent {
    pub fn settings(&self) -> Result<Settings> {
        self.runtime.with_writer(|conn| {
            let on = |key| Ok::<_, anyhow::Error>(kv::get(conn, key)?.is_some_and(|v| v == b"1"));
            let check = kv::get(conn, CHECK)?.and_then(|v| String::from_utf8(v).ok());
            Ok(Settings {
                enabled: on(ENABLED)?,
                ask: on(ASK)?,
                check: crate::check::Every::parse(check.as_deref().unwrap_or_default()),
                // A PC that has run checks before this setting existed stays the one.
                here: match kv::get(conn, HERE)? {
                    Some(v) => v == b"1",
                    None => kv::get(conn, "todo_batch")?.is_some(),
                },
            })
        })
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        self.runtime.with_writer(|conn| {
            for (key, on) in [
                (ENABLED, settings.enabled),
                (ASK, settings.ask),
                (HERE, settings.here),
            ] {
                kv::put(conn, key, if on { b"1" } else { b"0" })?;
            }
            kv::put(conn, CHECK, settings.check.as_str().as_bytes())
        })
    }

    pub fn activity(&self, limit: u32) -> Result<Vec<Entry>> {
        self.runtime
            .with_writer(|conn| agent_log::newest(conn, limit))
    }

    /// Never pass on what was written, or names of files.
    pub(crate) fn log(&self, action: &str, chat: Option<&Jid>, detail: String, result: &str) {
        self.log_as("pc", action, chat, detail, result)
    }

    /// Like [`Self::log`], for another caller.
    pub(crate) fn log_as(
        &self,
        caller: &str,
        action: &str,
        chat: Option<&Jid>,
        detail: String,
        result: &str,
    ) {
        if let Err(e) = self.note_as(caller, action, chat, detail, result) {
            tracing::error!("could not note what the assistant did: {e:#}");
        }
    }

    /// Like [`Self::log`]. Returns the number of the entry.
    fn note(&self, action: &str, chat: Option<&Jid>, detail: String, result: &str) -> Result<i64> {
        self.note_as("pc", action, chat, detail, result)
    }

    fn note_as(
        &self,
        caller: &str,
        action: &str,
        chat: Option<&Jid>,
        detail: String,
        result: &str,
    ) -> Result<i64> {
        let entry = Entry {
            ts: unix_now(),
            caller: caller.into(),
            action: action.into(),
            chat: chat.cloned(),
            detail,
            result: result.into(),
        };
        self.runtime
            .with_writer(|conn| agent_log::add(conn, &entry))
    }

    /// Sends text and files at once. With files, the text is the caption of the first one.
    pub async fn send(
        &self,
        chat: &str,
        text: Option<&str>,
        files: &[String],
        reply_to: Option<&str>,
    ) -> Result<String> {
        let chat = self.chat_of(chat)?;
        let draft = self.prepare(&chat, text, files, reply_to).await?;
        for file in &draft.files {
            ensure!(
                !self.is_private(file),
                "\"{}\" is hidden or belongs to a program, so it isn't sent unseen. Draft it instead",
                file.display()
            );
        }
        let others = self.runtime.own_address().as_ref() != Some(&chat.jid);
        if others {
            self.check_limit()?;
        }
        let (jid, detail) = (chat.jid.clone(), about(&draft));
        // Whatever happens, the assistant gets an answer before it gives up, or it might send it again.
        let end = Instant::now() + CALL_WITHIN;
        let asked = self.settings()?.ask;
        if asked {
            match self.desk.confirm(draft.clone(), ASK_WITHIN).await? {
                Some(true) => {}
                Some(false) => {
                    self.log("send", Some(&jid), detail, REFUSED);
                    return Ok("The user chose not to send it.".into());
                }
                None => {
                    self.log("send", Some(&jid), detail, NOT_SENT);
                    return Ok("The user did not answer in time, so nothing was sent.".into());
                }
            }
        }
        // One at a time.
        let Ok(mut last) = tokio::time::timeout_at(end, self.last_send.lock()).await else {
            self.log("send", Some(&jid), detail, NOT_SENT);
            let answer = "Not sent: another send was still going on. Try again in a moment.";
            return Ok(answer.into());
        };
        if others {
            self.check_limit()?;
            if let Some(last) = *last {
                tokio::time::sleep_until(last + PAUSE).await;
            }
        }
        // The user may have changed their mind meanwhile.
        let now = self.settings()?;
        ensure!(now.enabled, TURNED_OFF);
        ensure!(
            asked || !now.ask,
            "The user now wants to be asked before each send. Try again."
        );
        // Noted first: it counts even if this ends early, and nothing goes out that can't be noted.
        let number = self.note("send", Some(&jid), detail, NOT_CONFIRMED)?;
        if others {
            *last = Some(Instant::now());
        }
        let (result, answer) = self.send_now(&draft, end).await;
        if others {
            *last = Some(Instant::now());
        }
        let noted = self
            .runtime
            .with_writer(|conn| agent_log::set_result(conn, number, result));
        if let Err(e) = noted {
            tracing::error!("could not note how a send ended: {e:#}");
        }
        Ok(answer)
    }

    /// Returns the result for the log, and the answer for the assistant.
    async fn send_now(&self, draft: &Draft, end: Instant) -> (&'static str, String) {
        let name = show::name(&draft.name);
        if !matches!(
            self.runtime.status(),
            None | Some(UiEvent::Connection(ConnState::Connected))
        ) {
            let why = "Not sent: FrigoChat is not connected to WhatsApp right now. Nothing else was tried.";
            return (NOT_SENT, why.into());
        }
        let count = draft.files.len().max(1);
        for done in 0..count {
            if done > 0 {
                tokio::time::sleep(FILE_PAUSE).await;
            }
            let rest = count - done - 1;
            let failure = match self.send_part(draft, done, end).await {
                Ok(Ack::Pending) if count == 1 => {
                    let answer = "WhatsApp has not confirmed it yet. Don't send it again: the user can see in \
                                  FrigoChat whether it went out.";
                    return (NOT_CONFIRMED, answer.into());
                }
                Ok(Ack::Pending) => {
                    let answer = format!(
                        "To \"{name}\": {done} of {count} files confirmed. File {} is not confirmed yet and may still \
                         arrive. The other {rest} were not sent. Don't send files 1 to {} again; send only the rest, \
                         if the user still wants them.",
                        done + 1,
                        done + 1,
                    );
                    let result = if done == 0 {
                        NOT_CONFIRMED
                    } else {
                        "partly sent"
                    };
                    return (
                        result,
                        answer.replace("The other 0 were not sent. ", "").replace(
                            &format!("The other {rest} were not sent"),
                            &format!("{rest} were not sent"),
                        ),
                    );
                }
                Ok(Ack::Failed) => {
                    "WhatsApp did not take it; the user can try again in FrigoChat".to_string()
                }
                Ok(_) => continue,
                Err(e) => format!("{e:#}"),
            };
            if done == 0 {
                let answer = format!("Not sent: {failure}. Nothing else was tried.");
                return (NOT_SENT, answer);
            }
            let answer = format!(
                "To \"{name}\": {done} of {count} files sent. File {} failed: {failure}. The {rest} after it were not \
                 sent. Don't send the first {done} again.",
                done + 1
            );
            return ("partly sent", answer);
        }
        let with = match draft.files.len() {
            0 => String::new(),
            1 => ", with 1 file".into(),
            n => format!(", with {n} files"),
        };
        ("sent", format!("Sent to \"{name}\"{with}."))
    }

    /// Sends the text, or the file with this number, and waits for WhatsApp.
    async fn send_part(&self, draft: &Draft, number: usize, end: Instant) -> Result<Ack> {
        // The text and the reply go with the first file.
        let text = Some(draft.text.as_str()).filter(|t| number == 0 && !t.is_empty());
        let quoted = draft.quoted.clone().filter(|_| number == 0);
        let sent = match draft.files.get(number) {
            Some(file) => {
                self.runtime
                    .send_file_by(
                        &draft.chat,
                        file,
                        text,
                        quoted,
                        frigo_core::model::Origin::Assistant,
                    )
                    .await?
            }
            None => self.runtime.send_text_by(
                &draft.chat,
                &draft.text,
                quoted,
                frigo_core::model::Origin::Assistant,
            )?,
        };
        // It is on its way: not knowing more doesn't mean that it failed.
        let outcome = self
            .runtime
            .outcome(&draft.chat, &sent.message.id, end - Instant::now());
        Ok(outcome.await.unwrap_or(Ack::Pending))
    }

    /// Forwards a message to up to 5 chats. Counts as one send for each chat.
    pub async fn forward(&self, message: &str, chats: &[String]) -> Result<String> {
        ensure!(
            (1..=5).contains(&chats.len()),
            "forward to 1 to 5 chats, not {}",
            chats.len()
        );
        let (chat, id) = self.message_of(message)?;
        let to = chats
            .iter()
            .map(|c| self.chat_of(c))
            .collect::<Result<Vec<_>>>()?;
        let own = self.runtime.own_address();
        let others = to.iter().filter(|c| Some(&c.jid) != own.as_ref()).count();
        let asked = self.settings()?.ask;
        if asked {
            let original = self
                .runtime
                .message(&chat, &id)?
                .context("this message is gone")?;
            let names: Vec<String> = to.iter().map(|c| show::name(&c.name)).collect();
            let ask = Draft {
                chat: to[0].jid.clone(),
                name: names.join(", "),
                text: format!("Forward: {}", original.display),
                files: Vec::new(),
                quoted: None,
            };
            let answer = match self.desk.confirm(ask, ASK_WITHIN).await? {
                Some(true) => None,
                Some(false) => Some((REFUSED, "The user chose not to forward it.")),
                None => Some((
                    NOT_SENT,
                    "The user did not answer in time, so nothing was forwarded.",
                )),
            };
            if let Some((result, answer)) = answer {
                for target in &to {
                    self.log("forward", Some(&target.jid), "1 message".into(), result);
                }
                return Ok(answer.into());
            }
        }
        let mut last = self.last_send.lock().await;
        if others > 0
            && let Some(last) = *last
        {
            tokio::time::sleep_until(last + PAUSE).await;
        }
        for _ in 0..others {
            self.check_limit()?;
        }
        let sends = self
            .runtime
            .with_writer(|conn| agent_log::sends_since(conn, unix_now() - 86_400, own.as_ref()))?;
        ensure!(
            sends as usize + others <= SENDS_A_DAY as usize,
            "Limit reached: {SENDS_A_DAY} sends to other people in a day. Forward fewer, or ask the user."
        );
        let now = self.settings()?;
        ensure!(now.enabled, TURNED_OFF);
        ensure!(
            asked || !now.ask,
            "The user now wants to be asked before each send. Try again."
        );
        let mut numbers = Vec::new();
        for target in &to {
            numbers.push(self.note(
                "forward",
                Some(&target.jid),
                "1 message".into(),
                NOT_CONFIRMED,
            )?);
        }
        let jids: Vec<Jid> = to.iter().map(|c| c.jid.clone()).collect();
        let views =
            (self.runtime).forward_by(&chat, &id, &jids, frigo_core::model::Origin::Assistant)?;
        if others > 0 {
            *last = Some(Instant::now());
        }
        drop(last);
        let end = Instant::now() + CALL_WITHIN;
        let mut lines = Vec::new();
        for ((view, target), number) in views.iter().zip(&to).zip(numbers) {
            let within = end.saturating_duration_since(Instant::now());
            let status = self
                .runtime
                .outcome(&target.jid, &view.message.id, within)
                .await;
            let (result, said) = match status.unwrap_or(Ack::Pending) {
                Ack::Pending => (NOT_CONFIRMED, "not confirmed yet: don't forward it again"),
                Ack::Failed => (NOT_SENT, "not sent"),
                _ => ("sent", "forwarded"),
            };
            let _ = self
                .runtime
                .with_writer(|conn| agent_log::set_result(conn, number, result));
            lines.push(format!("\"{}\": {said}", show::name(&target.name)));
        }
        Ok(lines.join("\n"))
    }

    /// Sends a poll. Counts as one send.
    pub async fn poll(
        &self,
        chat: &str,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<String> {
        let chat = self.chat_of(chat)?;
        let others = self.runtime.own_address().as_ref() != Some(&chat.jid);
        let detail = format!("poll, {} options", options.len());
        let asked = self.settings()?.ask;
        if asked {
            let ask = Draft {
                chat: chat.jid.clone(),
                name: show::name(&chat.name),
                text: format!(
                    "Poll: {question}\n{}",
                    options
                        .iter()
                        .map(|o| format!("• {o}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                files: Vec::new(),
                quoted: None,
            };
            let answer = match self.desk.confirm(ask, ASK_WITHIN).await? {
                Some(true) => None,
                Some(false) => Some((REFUSED, "The user chose not to send it.")),
                None => Some((
                    NOT_SENT,
                    "The user did not answer in time, so nothing was sent.",
                )),
            };
            if let Some((result, answer)) = answer {
                self.log("poll", Some(&chat.jid), detail, result);
                return Ok(answer.into());
            }
        }
        let mut last = self.last_send.lock().await;
        if others {
            self.check_limit()?;
            if let Some(last) = *last {
                tokio::time::sleep_until(last + PAUSE).await;
            }
        }
        let now = self.settings()?;
        ensure!(now.enabled, TURNED_OFF);
        ensure!(
            asked || !now.ask,
            "The user now wants to be asked before each send. Try again."
        );
        let number = self.note("poll", Some(&chat.jid), detail, NOT_CONFIRMED)?;
        if others {
            *last = Some(Instant::now());
        }
        let sent = self
            .runtime
            .create_poll_by(
                &chat.jid,
                question,
                options,
                multiple,
                frigo_core::model::Origin::Assistant,
            )
            .await;
        // WhatsApp gives the poll its id only once it is sent: there is nothing to wait for.
        let result = if sent.is_ok() { "sent" } else { NOT_SENT };
        let _ = self
            .runtime
            .with_writer(|conn| agent_log::set_result(conn, number, result));
        sent?;
        Ok(format!("Poll sent to \"{}\".", show::name(&chat.name)))
    }

    /// Puts text and files in the message box of a chat.
    pub async fn draft(
        &self,
        chat: &str,
        text: Option<&str>,
        files: &[String],
        reply_to: Option<&str>,
    ) -> Result<String> {
        let chat = self.chat_of(chat)?;
        let draft = self.prepare(&chat, text, files, reply_to).await?;
        let (name, detail) = (show::name(&chat.name), about(&draft));
        let (result, answer) = match self.desk.draft(draft).await? {
            Drafted::Taken => (
                "drafted",
                format!(
                    "Drafted for \"{name}\" in FrigoChat. It is not sent: the user checks it and sends it there."
                ),
            ),
            Drafted::BoxInUse => (
                "box not empty",
                format!("The message box of \"{name}\" is not empty, so nothing was changed."),
            ),
            Drafted::UserInChat => (
                "user in that chat",
                format!(
                    "The user is writing in the chat with \"{name}\" right now, so nothing was changed."
                ),
            ),
        };
        self.log("draft", Some(&chat.jid), detail, result);
        Ok(answer)
    }

    pub async fn change_chat(
        &self,
        chat: &str,
        mute: Option<&str>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> Result<String> {
        let chat = self.chat_of(chat)?;
        let hours = |n: i64| Some(unix_now() + n * 3600);
        let until = match mute {
            None => None,
            Some("8h") => Some((hours(8), "muted for 8 hours")),
            Some("week") => Some((hours(7 * 24), "muted for a week")),
            Some("always") => Some((None, "muted")),
            Some("off") => Some((Some(0), "not muted")),
            Some(other) => bail!("mute can be 8h, week, always or off, not {other}"),
        };
        if pinned == Some(true) && !chat.pinned {
            let already = self.runtime.chats()?.iter().filter(|c| c.pinned).count();
            ensure!(already < PINNED, "WhatsApp allows three pinned chats");
        }
        let mut now = Vec::new();
        if let Some((until, label)) = until {
            self.runtime.set_muted(&chat.jid, until).await?;
            now.push(label);
        }
        // Archiving unpins, so it goes first.
        if let Some(archived) = archived {
            self.runtime.set_archived(&chat.jid, archived).await?;
            now.push(if archived { "archived" } else { "not archived" });
        }
        if let Some(pinned) = pinned {
            self.runtime.set_pinned(&chat.jid, pinned).await?;
            now.push(if pinned { "pinned" } else { "not pinned" });
        }
        ensure!(
            !now.is_empty(),
            "say what to change: mute, pinned or archived"
        );
        let now = now.join(", ");
        self.log("change_chat", Some(&chat.jid), now.clone(), "done");
        Ok(format!("\"{}\" is now {now}.", show::name(&chat.name)))
    }

    /// Checks everything before anything is done, so that nobody gets half of it.
    async fn prepare(
        &self,
        chat: &Chat,
        text: Option<&str>,
        files: &[String],
        reply_to: Option<&str>,
    ) -> Result<Draft> {
        let text = text.unwrap_or_default().trim();
        ensure!(
            !text.is_empty() || !files.is_empty(),
            "there is no text and no file"
        );
        ensure!(!chat.left, "the user is no longer in this group");
        ensure!(
            files.len() <= MOST_FILES,
            "at most {MOST_FILES} files at a time, not {}",
            files.len()
        );
        let quoted = match reply_to {
            None => None,
            Some(name) => {
                let (of, id) = self.message_of(name)?;
                ensure!(of == chat.jid, "the message to reply to is in another chat");
                Some(id)
            }
        };
        let mut paths = Vec::new();
        for file in files {
            paths.push(self.file(file).await?);
        }
        Ok(Draft {
            chat: chat.jid.clone(),
            name: chat.name.clone(),
            text: text.into(),
            files: paths,
            quoted,
        })
    }

    /// A full path, or the photo or file of a message.
    pub(crate) async fn file(&self, name: &str) -> Result<PathBuf> {
        let path = if name.starts_with("m-") {
            let (chat, id) = self.message_of(name)?;
            self.runtime.download(&chat, &id).await?
        } else {
            let path = Path::new(name);
            ensure!(path.is_absolute(), "\"{name}\" is not a full path");
            // Only looking at a file on a server would tell that server who the user is.
            let on_a_drive = match path.components().next() {
                Some(Component::Prefix(start)) => {
                    matches!(start.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
                }
                _ => false,
            };
            ensure!(on_a_drive, "\"{name}\" is not on this PC");
            path.to_path_buf()
        };
        let about = tokio::fs::metadata(&path)
            .await
            .with_context(|| format!("cannot read \"{name}\""))?;
        ensure!(about.is_file(), "\"{name}\" is not a file");
        ensure!(
            about.len() <= self.most_bytes,
            "\"{name}\" is too large: at most {} MB",
            self.most_bytes / 1_000_000
        );
        Ok(path)
    }

    /// Files that may hold passwords or keys: hidden ones, and those that programs keep for themselves.
    fn is_private(&self, file: &Path) -> bool {
        // Follows links, which could point anywhere.
        let Ok(file) = file.canonicalize() else {
            return true;
        };
        let inside = |folder: Option<PathBuf>| {
            let folder = folder.and_then(|f| f.canonicalize().ok());
            folder.is_some_and(|f| file.starts_with(f))
        };
        if inside(Some(self.runtime.media_dir().into())) {
            return false;
        }
        let variable = |name| std::env::var_os(name).map(PathBuf::from);
        let of_a_program = inside(variable("APPDATA")) || inside(variable("LOCALAPPDATA"));
        // The folder for temporary files is inside those, but what is there was made to be used.
        let temporary = std::env::temp_dir().canonicalize().ok();
        let temporary = temporary.filter(|t| file.starts_with(t));
        if of_a_program && temporary.is_none() {
            return true;
        }
        let parts = file
            .ancestors()
            .take_while(|part| Some(*part) != temporary.as_deref())
            // A drive counts as hidden.
            .filter(|part| part.parent().is_some());
        parts.into_iter().any(|part| {
            let name = part.file_name().unwrap_or_default().to_string_lossy();
            let hidden = std::fs::metadata(part).map_or(true, |about| {
                about.file_attributes() & HIDDEN_OR_SYSTEM != 0
            });
            hidden || name.starts_with('.')
        })
    }

    fn check_limit(&self) -> Result<()> {
        let midnight = Local::now().date_naive().and_hms_opt(0, 0, 0);
        let midnight = midnight.and_then(|m| Local.from_local_datetime(&m).earliest());
        // There is no midnight on some days when the clocks change.
        let since = midnight.map_or_else(|| unix_now() - 24 * 3600, |m| m.timestamp());
        let own = self.runtime.own_address();
        let sends = self
            .runtime
            .with_writer(|conn| agent_log::sends_since(conn, since, own.as_ref()))?;
        ensure!(
            sends < SENDS_A_DAY,
            "Limit reached: {SENDS_A_DAY} sends to other people in a day. Use a draft instead."
        );
        Ok(())
    }
}

/// What the log says about a message.
fn about(draft: &Draft) -> String {
    let files = match draft.files.len() {
        0 => None,
        1 => Some("1 file".to_string()),
        n => Some(format!("{n} files")),
    };
    let text = (!draft.text.is_empty()).then(|| "text".to_string());
    let parts: Vec<String> = text.into_iter().chain(files).collect();
    parts.join(", ")
}

#[cfg(test)]
#[path = "act_tests.rs"]
mod tests;
