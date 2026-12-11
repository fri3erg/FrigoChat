//! The assistant's side of the app: the window's part in what it does, and `frigochat.exe mcp`.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use frigo_agent::{Agent, Desk, Draft, connect, pipe};
use frigo_runtime::Runtime;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

use crate::desktop::{self, Outside};

/// `frigochat.exe mcp`: what assistants start to reach the app.
pub const MCP: &str = "mcp";

const DRAFT_EVENT: &str = "agent-draft";
const ASK_EVENT: &str = "agent-ask";
const DRAFT_WITHIN: Duration = Duration::from_secs(10);
const ANSWER_WITHIN: Duration = Duration::from_secs(300);

const DETACHED_PROCESS: u32 = 0x8;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// The window, asked for drafts and answers.
pub struct Window {
    app: AppHandle,
    outside: Sender<Outside>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<bool>>>,
    next: AtomicU64,
}

#[derive(Clone, Serialize)]
struct Wanted {
    id: u64,
    draft: Draft,
}

impl Window {
    /// What the window says about a draft or a question.
    pub fn answer(&self, id: u64, yes: bool) {
        let waiting = self
            .waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if let Some(waiting) = waiting {
            // Nobody waits any more when the time is up.
            let _ = waiting.send(yes);
        }
    }

    async fn want(&self, event: &str, draft: Draft, within: Duration) -> Result<bool> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answered, answer) = oneshot::channel();
        let waiting = || self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        waiting().insert(id, answered);
        self.app.emit(event, Wanted { id, draft })?;
        let answer = tokio::time::timeout(within, answer).await;
        waiting().remove(&id);
        answer
            .ok()
            .and_then(Result::ok)
            .context("The window of FrigoChat did not answer.")
    }
}

#[async_trait]
impl Desk for Window {
    async fn draft(&self, draft: Draft) -> Result<bool> {
        let ready = Outside::DraftReady {
            chat: draft.chat.clone(),
            name: draft.name.clone(),
        };
        let taken = self.want(DRAFT_EVENT, draft, DRAFT_WITHIN).await?;
        if taken {
            // Not by showing the window: the user is typing to the assistant, and their next Enter would send the
            // draft.
            let _ = self.outside.send(ready);
        }
        Ok(taken)
    }

    async fn confirm(&self, ask: Draft) -> Result<bool> {
        desktop::show_window(&self.app, None);
        self.want(ASK_EVENT, ask, ANSWER_WITHIN).await
    }
}

/// Lets assistants in. They get answers only once the user has turned that on.
pub fn start(app: &AppHandle, runtime: Arc<Runtime>, outside: Sender<Outside>) {
    let window = Arc::new(Window {
        app: app.clone(),
        outside,
        waiting: Mutex::default(),
        next: AtomicU64::new(1),
    });
    let paths = app.path();
    let folders = [
        paths.desktop_dir(),
        paths.document_dir(),
        paths.download_dir(),
    ];
    let folders: Vec<PathBuf> = folders.into_iter().flatten().collect();
    let agent = Agent::new(runtime, window.clone(), folders);
    app.manage(window);
    app.manage(agent.clone());
    tauri::async_runtime::spawn(async move {
        let served = async { pipe::serve(agent, &pipe::name()?).await };
        if let Err(e) = served.await {
            tracing::error!("assistants can't reach the app: {e:#}");
        }
    });
}

/// Passes on what an assistant writes to this process, until it stops. Writes only answers.
pub fn forward() -> ! {
    let passed = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|tokio| {
            let (input, output) = (tokio::io::stdin(), tokio::io::stdout());
            let name = pipe::name()?;
            tokio.block_on(pipe::forward(input, output, &name, start_app))
        });
    // Not by returning: reading the input can't be interrupted.
    std::process::exit(i32::from(passed.is_err()));
}

fn start_app() -> Result<()> {
    let app = std::env::current_exe()?;
    if connect::in_a_package() {
        // Started from here, the app might see another copy of its own data. Explorer starts it outside, though with
        // its window.
        Command::new("explorer.exe").arg(app).spawn()?;
        return Ok(());
    }
    let folder = app.parent().context("the app has no folder")?;
    let start = |flags| {
        Command::new(&app)
            .arg(desktop::HIDDEN)
            .current_dir(folder)
            // The assistant must not wait for the app, nor hear it.
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | flags)
            .spawn()
    };
    // Some assistants end everything they have started when they end. That is not always allowed to be avoided.
    start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(0))?;
    Ok(())
}
