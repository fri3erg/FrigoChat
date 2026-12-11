//! What an assistant such as Claude can do with FrigoChat. Every limit is checked here: nothing depends on the
//! assistant following its instructions.

mod read;
mod refs;
mod show;
#[cfg(test)]
mod testing;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use frigo_core::model::Jid;
use frigo_runtime::Runtime;
use serde::Serialize;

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

/// The app's window.
#[async_trait]
pub trait Desk: Send + Sync {
    /// Puts a draft in the message box of its chat. False if something is there already.
    async fn draft(&self, draft: Draft) -> Result<bool>;
    /// Asks the user whether to send this.
    async fn confirm(&self, ask: Draft) -> Result<bool>;
}

pub struct Agent {
    runtime: Arc<Runtime>,
    #[expect(dead_code, reason = "used from the next task on")]
    desk: Arc<dyn Desk>,
    /// Where files are searched.
    folders: Vec<PathBuf>,
    refs: Refs,
}

impl Agent {
    pub fn new(runtime: Arc<Runtime>, desk: Arc<dyn Desk>, folders: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            desk,
            folders,
            refs: Refs::default(),
        })
    }
}
