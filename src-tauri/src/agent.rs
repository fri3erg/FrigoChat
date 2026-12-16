//! The assistant's side of the app: the window's part in what it does, and `frigochat.exe mcp`.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use frigo_agent::{Agent, Desk, Draft, Drafted, check, connect, pipe};
use frigo_runtime::Runtime;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{oneshot, watch};

use crate::desktop::{self, Outside};

/// `frigochat.exe mcp`: what assistants start to reach the app.
pub const MCP: &str = "mcp";

const DRAFT_EVENT: &str = "agent-draft";
const ASK_EVENT: &str = "agent-ask";
const EXPIRED_EVENT: &str = "agent-ask-expired";
const DRAFT_WITHIN: Duration = Duration::from_secs(10);
/// After a start in the background, the window takes a moment to load.
const READY_WITHIN: Duration = Duration::from_secs(20);

const DETACHED_PROCESS: u32 = 0x8;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// The window, asked for drafts and answers.
pub struct Window {
    app: AppHandle,
    outside: Sender<Outside>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Answer>>>,
    next: AtomicU64,
    /// Set once the window listens: what is said before is lost.
    ready: watch::Sender<bool>,
}

/// What the window says to a draft or a question.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    No,
    /// Something is in the message box, or being sent from it.
    InUse,
    /// The user is writing in that chat.
    Open,
}

#[derive(Clone, Serialize)]
struct Wanted {
    id: u64,
    draft: Draft,
}

impl Window {
    pub fn answer(&self, id: u64, answer: Answer) {
        let waiting = self
            .waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if let Some(waiting) = waiting {
            // Nobody waits any more when the time is up.
            let _ = waiting.send(answer);
        }
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<Answer>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn listening(&self) {
        self.ready.send_replace(true);
    }

    /// `None` when the time is up.
    async fn want(&self, event: &str, draft: Draft, within: Duration) -> Result<Option<Answer>> {
        let mut ready = self.ready.subscribe();
        // Kept to one statement: what `wait_for` returns can't wait across threads.
        let listens = matches!(
            tokio::time::timeout(READY_WITHIN, ready.wait_for(|ready| *ready)).await,
            Ok(Ok(_))
        );
        ensure!(listens, "The window of FrigoChat did not answer.");
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answered, answer) = oneshot::channel();
        self.waiting().insert(id, answered);
        self.app.emit(event, Wanted { id, draft })?;
        let answer = tokio::time::timeout(within, answer).await;
        self.waiting().remove(&id);
        if answer.is_err() {
            // So that nobody answers a question that is no longer asked.
            self.app.emit(EXPIRED_EVENT, id)?;
        }
        Ok(answer.ok().and_then(Result::ok))
    }
}

#[async_trait]
impl Desk for Window {
    async fn draft(&self, draft: Draft) -> Result<Drafted> {
        let ready = Outside::DraftReady {
            chat: draft.chat.clone(),
            name: draft.name.clone(),
        };
        let answer = self.want(DRAFT_EVENT, draft, DRAFT_WITHIN).await?;
        Ok(
            match answer.context("The window of FrigoChat did not answer.")? {
                Answer::Yes => {
                    // Not by showing the window: the user is typing to the assistant, and their next Enter would send
                    // the draft.
                    let _ = self.outside.send(ready);
                    Drafted::Taken
                }
                Answer::Open => Drafted::UserInChat,
                Answer::No | Answer::InUse => Drafted::BoxInUse,
            },
        )
    }

    async fn confirm(&self, ask: Draft, within: Duration) -> Result<Option<bool>> {
        let window = self.app.get_webview_window("main");
        let was_shown = window
            .as_ref()
            .is_some_and(|w| w.is_visible().unwrap_or(false));
        // The question first: until it is there, keys would go to the message box.
        let answer = async {
            let answer = self.want(ASK_EVENT, ask, within);
            tokio::pin!(answer);
            tokio::select! {
                answer = &mut answer => answer,
                () = tokio::time::sleep(Duration::from_millis(300)) => {
                    desktop::show_window(&self.app, None);
                    answer.await
                }
            }
        };
        let answer = answer.await?;
        if !was_shown && let Some(window) = window {
            let _ = window.hide();
        }
        Ok(answer.map(|a| a == Answer::Yes))
    }

    fn answered(&self, text: &str) {
        let shown = frigo_agent::unmarked(text)
            .unwrap_or(text)
            .trim()
            .to_string();
        let _ = self.outside.send(Outside::Answer { text: shown });
    }
}

/// Lets assistants in. They get answers only once the user has turned that on.
pub fn start(app: &AppHandle, runtime: Arc<Runtime>, outside: Sender<Outside>) {
    let window = Arc::new(Window {
        app: app.clone(),
        outside,
        waiting: Mutex::default(),
        next: AtomicU64::new(1),
        ready: watch::Sender::new(false),
    });
    let paths = app.path();
    let folders = [
        paths.desktop_dir(),
        paths.document_dir(),
        paths.download_dir(),
    ];
    // Asks Windows for the Documents folder, which the user may have moved.
    let documents = paths.document_dir().or_else(|_| paths.app_data_dir());
    let folders: Vec<PathBuf> = folders.into_iter().flatten().collect();
    let page = documents
        .map(|d| d.join("todos.html"))
        .unwrap_or_else(|_| "todos.html".into());
    let agent = Agent::new(runtime, window.clone(), folders, page);
    agent.write_page();
    app.manage(window);
    // Assistants added for an older place of the app are pointed to the copy.
    std::thread::spawn(|| match copy_for_assistants() {
        Ok(copy) => connect::follow(&copy),
        Err(e) => tracing::warn!("no copy for assistants: {e:#}"),
    });
    app.manage(agent.clone());
    schedule(app.clone(), agent.clone());
    share_todos(app.clone(), agent.clone());
    serve_requests(agent.clone());
    tauri::async_runtime::spawn(async move {
        let served = async { pipe::serve(agent, &pipe::name()?).await };
        if let Err(e) = served.await {
            tracing::error!("assistants can't reach the app: {e:#}");
        }
    });
}

/// Told to the window when the to-dos may have changed.
pub const TODOS_EVENT: &str = "todos_changed";

/// Looks every minute whether the to-do check is due, and runs it.
fn schedule(app: AppHandle, agent: Arc<Agent>) {
    tauri::async_runtime::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(60));
        loop {
            every.tick().await;
            // Only on the PC that runs the check, like the check.
            if let Err(e) = agent.remind(frigo_core::unix_now()) {
                tracing::warn!("reminding of to-dos failed: {e:#}");
            }
            let Ok(settings) = agent.settings() else {
                continue;
            };
            let last = agent.last_check().ok().flatten();
            let due = check::due_now(last, settings.check, agent.checking());
            if !settings.enabled || !settings.here || !due {
                continue;
            }
            // Without anything new, Claude isn't started at all.
            if !agent.has_new().unwrap_or(false) {
                continue;
            }
            if let Err(e) = self::check(&app, &agent).await {
                tracing::warn!("the to-do check failed: {e:#}");
            }
        }
    });
}

/// Every few seconds, takes the to-dos the other PC changed and posts those changed here.
fn share_todos(app: AppHandle, agent: Arc<Agent>) {
    tauri::async_runtime::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(5));
        // While WhatsApp is away the same failure comes every time: it is logged once.
        let mut failing = String::new();
        loop {
            every.tick().await;
            match agent.sync_todos().await {
                Ok(changed) => {
                    failing.clear();
                    if changed {
                        let _ = app.emit(TODOS_EVENT, ());
                    }
                }
                Err(e) => {
                    let now = format!("{e:#}");
                    if now != failing {
                        tracing::warn!("sharing the to-dos failed: {now}");
                        failing = now;
                    }
                }
            }
        }
    });
}

/// Looks every few seconds for `@claude` in the own chat, and answers one request at a time.
fn serve_requests(agent: Arc<Agent>) {
    tauri::async_runtime::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(3));
        loop {
            every.tick().await;
            let claude = connect::claude_code().unwrap_or_default();
            let folder = std::env::var_os("LOCALAPPDATA")
                .map(|l| PathBuf::from(l).join(r"FrigoChat\request"));
            let (Some(folder), Ok(mcp)) = (folder, std::env::current_exe()) else {
                continue;
            };
            if let Err(e) = agent.serve_request(&claude, &mcp, &folder).await {
                tracing::warn!("a request failed: {e:#}");
            }
        }
    });
}

/// Runs the to-do check now.
pub async fn check(app: &AppHandle, agent: &Agent) -> Result<String> {
    // A missing Claude Code is noted in the activity list by the check itself.
    let claude = connect::claude_code().unwrap_or_default();
    let local = std::env::var_os("LOCALAPPDATA").context("no folder for app data")?;
    let folder = PathBuf::from(local).join(r"FrigoChat\check");
    // This program itself, not the copy for assistants: open Claude programs can keep that copy from being updated,
    // and an old one doesn't pass the check's token on.
    let mcp = std::env::current_exe()?;
    let done = agent.run_check(&claude, &mcp, &folder).await;
    let _ = app.emit(TODOS_EVENT, ());
    done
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
            tokio.block_on(pipe::forward(
                input,
                output,
                &name,
                start_app,
                std::env::var("FRIGO_TOKEN").ok(),
            ))
        });
    // Not by returning: reading the input can't be interrupted.
    std::process::exit(i32::from(passed.is_err()));
}

/// The copy of the app that assistants start, brought up to date if it can be. The installer of an update ends every
/// program with the app's name, and that would leave every open assistant without the tools.
pub fn copy_for_assistants() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").context("no folder for app data")?;
    let copy = connect::copy_for_assistants(local.as_ref());
    let this = std::env::current_exe()?;
    let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).ok();
    if size(&copy) != size(&this)
        || copy.metadata().and_then(|m| m.modified()).ok() < this.metadata()?.modified().ok()
    {
        std::fs::create_dir_all(copy.parent().context("no folder")?)?;
        // A program that is running can't be replaced, but it can be renamed: assistants using the old one keep it,
        // and the next ones start the new one.
        let folder = copy.parent().context("no folder")?;
        // Copies moved aside by earlier updates, once nothing uses them any more.
        for old in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if old
                .file_name()
                .to_string_lossy()
                .starts_with("frigochat-mcp.old")
            {
                let _ = std::fs::remove_file(old.path());
            }
        }
        // Its own name each time: an earlier one may still be in use or locked.
        let aside = folder.join(format!("frigochat-mcp.old-{}.exe", frigo_core::unix_now()));
        let copied = std::fs::copy(&this, &copy).or_else(|_| {
            std::fs::rename(&copy, &aside)?;
            std::fs::copy(&this, &copy)
        });
        if let Err(e) = copied {
            tracing::warn!("could not update the copy for assistants: {e}");
        }
    }
    Ok(copy)
}

fn start_app() -> Result<()> {
    let app = connect::app_of(&std::env::current_exe()?);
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
