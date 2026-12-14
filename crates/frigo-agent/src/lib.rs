//! What an assistant such as Claude can do with FrigoChat. Every limit is checked here: nothing depends on the
//! assistant following its instructions.

mod act;
pub mod connect;
mod mcp;
pub mod pipe;
mod read;
mod refs;
mod show;
#[cfg(test)]
mod testing;
mod todo;
#[cfg(test)]
mod todo_tests;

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
}

impl Agent {
    pub fn new(runtime: Arc<Runtime>, desk: Arc<dyn Desk>, folders: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            desk,
            folders,
            refs: Refs::default(),
            last_send: tokio::sync::Mutex::default(),
            most_bytes: 100_000_000,
            pending: std::sync::Mutex::default(),
        })
    }
}
