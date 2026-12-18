//! What an assistant such as Claude can do with FrigoChat. Every limit is checked here: nothing depends on the
//! assistant following its instructions.

mod act;
pub mod calendar;
pub mod check;
pub mod connect;
mod mcp;
pub mod pipe;
mod read;
mod refs;
mod remind;
mod request;
#[cfg(test)]
mod request_tests;
mod show;
#[cfg(test)]
mod testing;
mod todo;
mod todo_sync;
#[cfg(test)]
mod todo_sync_tests;
#[cfg(test)]
mod todo_tests;
pub mod trust;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use frigo_core::model::Jid;
use frigo_runtime::Runtime;
use serde::Serialize;
use tokio::time::Instant;

pub use crate::act::Settings;
use crate::refs::Refs;
pub use crate::todo::unmarked;

/// Text and files for a chat, ready to be sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Draft {
    pub chat: Jid,
    pub name: String,
    pub text: String,
    pub files: Vec<PathBuf>,
    /// The message it replies to.
    pub quoted: Option<String>,
}

/// What became of a draft.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drafted {
    Taken,
    /// Something is in the message box already.
    BoxInUse,
    /// The user is writing in that chat right now.
    UserInChat,
}

/// The app's window.
#[async_trait]
pub trait Desk: Send + Sync {
    /// Puts a draft in the message box of its chat, if it can.
    async fn draft(&self, draft: Draft) -> Result<Drafted>;
    /// Asks the user whether to send this. `None` if they don't answer in time.
    async fn confirm(&self, ask: Draft, within: Duration) -> Result<Option<bool>>;
    /// The assistant wrote to the user in their own chat: the phone doesn't ring for their own messages.
    fn answered(&self, _text: &str) {}
}

/// Who is using the tools on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// An assistant the user runs on this PC.
    Pc,
    /// The to-do check FrigoChat started, with the token it was given.
    Check,
    /// A request from the own chat (`@claude …`) FrigoChat started, with its token.
    Request,
    /// Somebody with a token that isn't valid: nothing is allowed.
    Nobody,
}

pub struct Agent {
    runtime: Arc<Runtime>,
    desk: Arc<dyn Desk>,
    /// Where files are searched.
    folders: Vec<PathBuf>,
    refs: Refs,
    /// When something was last sent to somebody else. Held while sending.
    last_send: tokio::sync::Mutex<Option<Instant>>,
    /// The largest file to send.
    most_bytes: u64,
    /// The batch the check was shown last, and the place in the own chat it ends at.
    pending: std::sync::Mutex<Option<(u64, (i64, i64))>>,
    /// Where the conversation in the own chat stands.
    talk: std::sync::Mutex<request::Talk>,
    /// The batch the check last wrote to the user about.
    asked: std::sync::Mutex<Option<u64>>,
    todos_page: PathBuf,
    /// Whether a check is running.
    checking: std::sync::atomic::AtomicBool,
    /// The token of the check that is running.
    check_token: std::sync::Mutex<Option<String>>,
    /// Told to end the Claude that runs.
    stop: tokio::sync::Notify,
    /// Set by a stop: one that comes before Claude has started is not lost.
    stopping: std::sync::atomic::AtomicBool,
    /// Tool calls so far, to tell a Claude that started from one stuck before it.
    calls: std::sync::atomic::AtomicU64,
    start_limit_ms: std::sync::atomic::AtomicU64,
    /// Who that token belongs to.
    token_caller: std::sync::Mutex<Caller>,
}

impl Agent {
    /// `todos_page` is where `todos.html` is written.
    pub fn new(
        runtime: Arc<Runtime>,
        desk: Arc<dyn Desk>,
        folders: Vec<PathBuf>,
        todos_page: PathBuf,
    ) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            todos_page,
            desk,
            folders,
            refs: Refs::default(),
            last_send: tokio::sync::Mutex::default(),
            most_bytes: 100_000_000,
            pending: std::sync::Mutex::default(),
            asked: std::sync::Mutex::default(),
            talk: std::sync::Mutex::default(),
            check_token: std::sync::Mutex::default(),
            token_caller: std::sync::Mutex::new(Caller::Check),
            stop: tokio::sync::Notify::new(),
            stopping: std::sync::atomic::AtomicBool::new(false),
            calls: std::sync::atomic::AtomicU64::new(0),
            start_limit_ms: std::sync::atomic::AtomicU64::new(60_000),
            checking: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// A new token for a check, valid until [`Self::end_check`].
    pub fn start_check(&self) -> String {
        self.start_token(Caller::Check)
    }

    /// A new token for `caller`, valid until [`Self::end_check`]. Only one at a time.
    pub fn start_token(&self, caller: Caller) -> String {
        *self.token_caller.lock().unwrap_or_else(|e| e.into_inner()) = caller;
        let mut bytes = [0u8; 32];
        getrandom::getrandom(&mut bytes).expect("Windows gives random bytes");
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        // The prefix only tells the program that passes the tools on which ones to list; the app checks it whole.
        let token = match caller {
            Caller::Request => format!("{}{hex}", mcp::REQUEST_TOKEN),
            _ => hex,
        };
        *self.check_token.lock().unwrap_or_else(|e| e.into_inner()) = Some(token.clone());
        token
    }

    pub fn end_check(&self) {
        *self.check_token.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Who a connection is, from the token it gave, if any.
    pub fn caller(&self, token: Option<&str>) -> Caller {
        let Some(token) = token else {
            return Caller::Pc;
        };
        let current = self.check_token.lock().unwrap_or_else(|e| e.into_inner());
        let same = current.as_deref().is_some_and(|c| {
            c.len() == token.len()
                && c.bytes()
                    .zip(token.bytes())
                    .fold(0, |all, (a, b)| all | (a ^ b))
                    == 0
        });
        match same {
            true => *self.token_caller.lock().unwrap_or_else(|e| e.into_inner()),
            false => Caller::Nobody,
        }
    }
}
