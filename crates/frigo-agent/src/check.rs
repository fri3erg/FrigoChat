//! When the to-do check runs, and how Claude Code is started for it.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, Timelike};
use frigo_core::db::kv;
use frigo_core::unix_now;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::Agent;
use crate::act::TURNED_OFF;
use crate::todo::NOTHING_NEW;

const PROMPT: &str = include_str!("check_prompt.md");
const LAST_CHECK: &str = "todo_last_check";
const TAKES_AT_MOST: Duration = Duration::from_secs(5 * 60);
/// What a run that used no tool within the start limit ends with: it got stuck starting, and nothing was done.
pub(crate) const NOT_STARTED: &str = "Claude Code got stuck starting";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Variables that would make Claude Code use the API instead of the user's subscription.
const NOT_PASSED_ON: [&str; 5] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
];

/// How often the check runs, between 9 and 18.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    #[default]
    Hour,
    TwoHours,
    Never,
}

impl Every {
    pub fn as_str(self) -> &'static str {
        match self {
            Every::Hour => "hour",
            Every::TwoHours => "two_hours",
            Every::Never => "never",
        }
    }

    pub fn parse(s: &str) -> Every {
        match s {
            "two_hours" => Every::TwoHours,
            "never" => Every::Never,
            _ => Every::Hour,
        }
    }
}

/// Whether a check should start now. A little under the hour, so that a minute late doesn't skip one.
pub fn due(now: DateTime<Local>, last: Option<i64>, every: Every, running: bool) -> bool {
    let minutes = match every {
        _ if running => return false,
        Every::Never => return false,
        Every::Hour => 55,
        Every::TwoHours => 115,
    };
    (9..=18).contains(&now.hour()) && last.is_none_or(|last| now.timestamp() - last > minutes * 60)
}

/// [`due`] at this moment.
pub fn due_now(last: Option<i64>, every: Every, running: bool) -> bool {
    due(Local::now(), last, every, running)
}

/// Claude Code with only the check's tools, none of the user's settings, and their subscription.
pub fn command(claude: &Path, folder: &Path) -> tokio::process::Command {
    let tools = ["inbox", "context", "apply", "ask_user"];
    let allowed = tools.iter().map(|t| format!("mcp__frigo__{t}")).collect();
    claude_command(claude, folder, "haiku", allowed, true)
}

/// The Google Calendar tools a request may use: looking up events, adding them, and deleting those a request added (the
/// guard sees to that). Changing them and answering invitations (which writes to other people) stay refused.
const CALENDAR_TOOLS: [&str; 7] = [
    "list_calendars",
    "list_events",
    "get_event",
    "search_events",
    "suggest_time",
    "create_event",
    "delete_event",
];

/// For a request from the own chat: a stronger model, the request tools, and the user's calendar if they connected it
/// to Claude.
pub fn request_command(claude: &Path, folder: &Path) -> tokio::process::Command {
    let frigo = crate::mcp::REQUEST_TOOLS
        .iter()
        .map(|t| format!("mcp__frigo__{t}"));
    let calendar = CALENDAR_TOOLS
        .iter()
        .map(|t| format!("mcp__claude_ai_Google_Calendar__{t}"));
    claude_command(
        claude,
        folder,
        "sonnet",
        frigo
            .chain(calendar)
            .chain(std::iter::once("ToolSearch".to_string()))
            .collect(),
        false,
    )
}

/// Claude Code's settings: FrigoChat itself checks each event before Claude adds it.
fn guarded(mcp: &Path) -> serde_json::Value {
    use crate::calendar::{CREATE, DELETE, GUARD};
    let hook = serde_json::json!([{ "type": "command", "command": format!("\"{}\" {GUARD}", mcp.display()) }]);
    serde_json::json!({ "hooks": {
        "PreToolUse": [{ "matcher": format!("{CREATE}|{DELETE}"), "hooks": hook }],
        "PostToolUse": [{ "matcher": CREATE, "hooks": hook }],
    } })
}

/// FrigoChat's own Claude login, next to the folders it runs Claude in, if the user logged in there: their Claude
/// account, and the apps connected to it, can differ from the one on this PC.
fn own_login(folder: &Path) -> Option<std::path::PathBuf> {
    let own = folder.parent()?.join("claude");
    own.join(".credentials.json").is_file().then_some(own)
}

/// `strict`: none of the apps the user connected to Claude. Without it they load, but the permission mode refuses every
/// tool that isn't allowed.
fn claude_command(
    claude: &Path,
    folder: &Path,
    model: &str,
    allowed: Vec<String>,
    strict: bool,
) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(claude);
    // With the user's apps, tool search: only their tools' names load, and Claude looks up the ones it needs.
    let tools = if strict { "" } else { "ToolSearch" };
    command.args(["-p", "--model", model, "--tools", tools]);
    if strict {
        command.arg("--strict-mcp-config");
    }
    command
        .arg("--mcp-config")
        .arg(folder.join("mcp.json"))
        .arg("--settings")
        .arg(folder.join("settings.json"))
        .arg("--allowedTools")
        .args(allowed)
        .args([
            "--setting-sources",
            "",
            "--disable-slash-commands",
            "--no-session-persistence",
        ])
        .args(["--permission-mode", "dontAsk"])
        .current_dir(folder)
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true);
    for key in NOT_PASSED_ON {
        command.env_remove(key);
    }
    if let Some(own) = own_login(folder) {
        command.env("CLAUDE_CONFIG_DIR", own);
    }
    command
}

/// A running check. Ending it, even by a panic or by dropping the future, ends the check's token and lets the next
/// one start.
pub struct Running<'a>(&'a Agent);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.end_check();
        self.0.checking.store(false, Ordering::SeqCst);
    }
}

impl Agent {
    /// Starts a check and its token, unless one is running.
    pub fn begin_check(&self) -> Option<(Running<'_>, String)> {
        self.begin(crate::Caller::Check)
    }

    /// Starts Claude's turn for the check or a request: only one of them runs at a time.
    pub fn begin(&self, caller: crate::Caller) -> Option<(Running<'_>, String)> {
        if self.checking.swap(true, Ordering::SeqCst) {
            return None;
        }
        self.stopping.store(false, Ordering::SeqCst);
        let running = Running(self);
        Some((running, self.start_token(caller)))
    }

    /// Ends the Claude that runs now, a request or the check. Nothing is kept for a later one.
    pub fn stop_claude(&self) {
        if self.checking() {
            self.stopping.store(true, Ordering::SeqCst);
        }
        self.stop.notify_waiters();
    }

    /// A tool was called: the running Claude has started.
    pub fn note_call(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }

    /// How long a run may go without its first tool call. One minute, shorter in tests.
    pub fn set_start_limit(&self, limit: Duration) {
        self.start_limit_ms
            .store(limit.as_millis() as u64, Ordering::SeqCst);
    }

    /// Whether a check is running.
    pub fn checking(&self) -> bool {
        self.checking.load(Ordering::SeqCst)
    }

    /// When the last check ran.
    pub fn last_check(&self) -> Result<Option<i64>> {
        self.runtime.with_writer(|conn| {
            Ok(kv::get(conn, LAST_CHECK)?.and_then(|v| String::from_utf8(v).ok()?.parse().ok()))
        })
    }

    /// Starts Claude Code to update the to-dos, if the own chat has something new, and waits for it. `mcp` is the
    /// program that passes its tools on to the app; `folder` is an empty folder of the app's.
    pub async fn run_check(&self, claude: &Path, mcp: &Path, folder: &Path) -> Result<String> {
        let settings = self.settings()?;
        ensure!(settings.enabled, TURNED_OFF);
        ensure!(
            settings.here,
            "This PC isn't the main device for the to-do check. Turn it on in FrigoChat: ⋮ menu, Assistant."
        );
        if !self.has_new()? {
            return Ok(NOTHING_NEW.into());
        }
        let before = self.applied_batch().unwrap_or(0);
        let Some((running, token)) = self.begin_check() else {
            bail!("a check is running already");
        };
        let ran = self
            .run_claude(claude, mcp, folder, &token, &command, PROMPT)
            .await;
        let ran = ran.map(|said| said.map(|s| s.lines().last().unwrap_or_default().to_string()));
        drop(running);
        let saved = self.applied_batch().unwrap_or(0) > before;
        let (result, answer) = outcome(ran, saved);
        let stamped = self
            .runtime
            .with_writer(|conn| kv::put(conn, LAST_CHECK, unix_now().to_string().as_bytes()));
        if let Err(e) = stamped {
            tracing::warn!("could not note the time of the check: {e:#}");
        }
        self.log_as("check", "check", None, String::new(), &result);
        answer
    }

    /// `None` when it took too long and was stopped.
    /// Starts Claude Code with `input` and waits at most 5 minutes. Answers what it printed, or `None` when it took
    /// too long and was stopped.
    pub(crate) async fn run_claude(
        &self,
        claude: &Path,
        mcp: &Path,
        folder: &Path,
        token: &str,
        build: &(dyn Fn(&Path, &Path) -> tokio::process::Command + Sync),
        input: &str,
    ) -> Result<Option<String>> {
        ensure!(claude.is_file(), "Claude Code not found");
        // Listening from here on, and a stop that came before counts.
        let calls = self.calls.load(Ordering::SeqCst);
        let limit = Duration::from_millis(self.start_limit_ms.load(Ordering::SeqCst));
        // Sometimes Claude Code hangs before doing anything: without a single tool call by the limit, it is stuck.
        let stuck = async {
            tokio::time::sleep(limit).await;
            if self.calls.load(Ordering::SeqCst) != calls {
                std::future::pending::<()>().await;
            }
        };
        let stopped = self.stop.notified();
        tokio::pin!(stopped);
        stopped.as_mut().enable();
        if self.stopping.load(Ordering::SeqCst) {
            bail!("stopped by the user");
        }
        std::fs::create_dir_all(folder)?;
        let config = folder.join("mcp.json");
        let servers = serde_json::json!({ "mcpServers": { "frigo": {
            "command": mcp, "args": ["mcp"], "env": { "FRIGO_TOKEN": token } } } });
        std::fs::write(&config, servers.to_string())?;
        std::fs::write(folder.join("settings.json"), guarded(mcp).to_string())?;
        let ran = async {
            let mut child = build(claude, folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .context("Claude Code could not start")?;
            let mut writer = child.stdin.take().context("no input")?;
            writer.write_all(input.as_bytes()).await?;
            drop(writer);
            let waited = tokio::select! {
                waited = tokio::time::timeout(TAKES_AT_MOST, child.wait_with_output()) => waited,
                () = &mut stopped => anyhow::bail!("stopped by the user"),
                () = stuck => anyhow::bail!(NOT_STARTED),
            };
            match waited {
                Ok(output) => {
                    let output = output?;
                    ensure!(
                        output.status.success(),
                        "Claude Code ended with {}",
                        output.status
                    );
                    Ok(Some(
                        String::from_utf8_lossy(&output.stdout).trim().to_string(),
                    ))
                }
                // Dropping it ends it.
                Err(_) => Ok(None),
            }
        }
        .await;
        let _ = std::fs::remove_file(&config);
        ran
    }
}

/// What a check that ended led to, for the activity list and the window. Claude may end well without having
/// saved anything, when a tool was refused.
fn outcome(ran: Result<Option<String>>, saved: bool) -> (String, Result<String>) {
    match ran {
        Ok(Some(answer)) if saved => ("done".into(), Ok(answer)),
        Ok(Some(_)) => (
            "failed: nothing was saved".into(),
            Err(anyhow::anyhow!("the check ended without saving anything")),
        ),
        Ok(None) => (
            "timed out".into(),
            Err(anyhow::anyhow!("the check took more than 5 minutes")),
        ),
        Err(e) => (format!("failed: {}", short(&e)), Err(e)),
    }
}

/// The first line of an error, without anything written in a chat.
fn short(e: &anyhow::Error) -> String {
    e.to_string()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 15, hour, minute, 0)
            .unwrap()
    }

    fn ago(now: DateTime<Local>, minutes: i64) -> Option<i64> {
        Some(now.timestamp() - minutes * 60)
    }

    #[test]
    fn the_request_command_uses_sonnet_and_only_request_tools() {
        let command = request_command(Path::new(r"C:\claude.exe"), Path::new(r"C:\request"));
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into())
            .collect();
        let model = args.iter().position(|a| a == "--model").unwrap();
        assert_eq!(args[model + 1], "sonnet");
        let tools = args.iter().position(|a| a == "--allowedTools").unwrap();
        let allowed: Vec<&str> = args[tools + 1..]
            .iter()
            .take_while(|a| a.starts_with("mcp__"))
            .map(String::as_str)
            .collect();
        assert_eq!(allowed.len(), 20);
        assert!(allowed.contains(&"mcp__frigo__reply") && !allowed.contains(&"mcp__frigo__draft"));
        // Only tool search: without it every connected app's tools load in full, and with many apps that is too long.
        assert!(args.windows(2).any(|w| w == ["--tools", "ToolSearch"]));
        assert!(args.iter().any(|a| a == "ToolSearch"));
        // The calendar: looking up, adding, and deleting what a request added (the guard sees to that).
        let calendar = "mcp__claude_ai_Google_Calendar__";
        for tool in [
            "list_calendars",
            "list_events",
            "get_event",
            "search_events",
            "suggest_time",
            "create_event",
            "delete_event",
        ] {
            assert!(
                allowed.contains(&format!("{calendar}{tool}").as_str()),
                "{tool}"
            );
        }
        for tool in ["update_event", "respond_to_event"] {
            assert!(
                !allowed.contains(&format!("{calendar}{tool}").as_str()),
                "{tool}"
            );
        }
        // The user's connected apps load, so that the calendar does; the permission mode refuses the rest.
        assert!(!args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(
            args.windows(2)
                .any(|w| w == ["--permission-mode", "dontAsk"])
        );
    }

    #[test]
    fn frigochat_checks_each_event_first() {
        let settings = guarded(Path::new(r"C:\Program Files\FrigoChat\frigochat.exe"));
        let command = r#""C:\Program Files\FrigoChat\frigochat.exe" calendar-guard"#;
        let before = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(
            before["matcher"],
            "mcp__claude_ai_Google_Calendar__create_event|mcp__claude_ai_Google_Calendar__delete_event"
        );
        assert_eq!(before["hooks"][0]["command"], command);
        // And after an event is added, so that its id is noted.
        let after = &settings["hooks"]["PostToolUse"][0];
        assert_eq!(
            after["matcher"],
            "mcp__claude_ai_Google_Calendar__create_event"
        );
        assert_eq!(after["hooks"][0]["command"], command);
    }

    #[test]
    fn a_login_of_frigochats_own_is_used_when_there_is_one() {
        let local = tempfile::tempdir().unwrap();
        let folder = local.path().join("request");
        let config = |command: tokio::process::Command| {
            command
                .as_std()
                .get_envs()
                .find(|(key, _)| *key == "CLAUDE_CONFIG_DIR")
                .and_then(|(_, value)| value.map(std::path::PathBuf::from))
        };
        assert_eq!(
            config(request_command(Path::new("claude.exe"), &folder)),
            None
        );
        let own = local.path().join("claude");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join(".credentials.json"), "{}").unwrap();
        assert_eq!(
            config(request_command(Path::new("claude.exe"), &folder)),
            Some(own.clone())
        );
        assert_eq!(
            config(command(
                Path::new("claude.exe"),
                &local.path().join("check")
            )),
            Some(own)
        );
    }

    #[tokio::test]
    async fn a_stop_before_claude_starts_is_not_lost() {
        let app = crate::testing::TestApp::new(vec![]);
        let folder = app.dir.path().join("run");
        // Any file stands in for Claude Code; the command itself would wait a long time.
        let claude = app.dir.path().join("claude.exe");
        std::fs::write(&claude, b"").unwrap();
        fn slow(_: &Path, _: &Path) -> tokio::process::Command {
            let mut command = tokio::process::Command::new("powershell");
            command
                .args(["-NoProfile", "-Command", "Start-Sleep 30"])
                .kill_on_drop(true);
            command
        }
        let (_running, token) = app.agent.begin(crate::Caller::Check).unwrap();
        app.agent.stop_claude();
        let started = std::time::Instant::now();
        let ran = app
            .agent
            .run_claude(&claude, &claude, &folder, &token, &slow, "")
            .await;
        assert!(ran.unwrap_err().to_string().contains("stopped by the user"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    fn sleeping(seconds: u32) -> impl Fn(&Path, &Path) -> tokio::process::Command + Sync {
        move |_, _| {
            let mut command = tokio::process::Command::new("powershell");
            command
                .args(["-NoProfile", "-Command", &format!("Start-Sleep {seconds}")])
                .kill_on_drop(true);
            command
        }
    }

    #[tokio::test]
    async fn a_claude_that_never_uses_a_tool_is_stopped_early() {
        let app = crate::testing::TestApp::new(vec![]);
        app.agent.set_start_limit(Duration::from_secs(2));
        let claude = app.dir.path().join("claude.exe");
        std::fs::write(&claude, b"").unwrap();
        let (_running, token) = app.agent.begin(crate::Caller::Request).unwrap();
        let started = std::time::Instant::now();
        let ran = (app.agent)
            .run_claude(
                &claude,
                &claude,
                &app.dir.path().join("run"),
                &token,
                &sleeping(30),
                "",
            )
            .await;
        assert_eq!(ran.unwrap_err().to_string(), NOT_STARTED);
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    #[tokio::test]
    async fn a_claude_that_uses_a_tool_is_not_stopped_early() {
        let app = crate::testing::TestApp::new(vec![]);
        app.agent.set_start_limit(Duration::from_secs(2));
        let claude = app.dir.path().join("claude.exe");
        std::fs::write(&claude, b"").unwrap();
        let (_running, token) = app.agent.begin(crate::Caller::Request).unwrap();
        let agent = app.agent.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            agent.note_call();
        });
        let ran = (app.agent)
            .run_claude(
                &claude,
                &claude,
                &app.dir.path().join("run"),
                &token,
                &sleeping(4),
                "",
            )
            .await;
        assert!(ran.is_ok(), "{ran:?}");
    }

    #[test]
    fn the_check_gets_no_connected_apps() {
        let command = command(Path::new(r"C:\claude.exe"), Path::new(r"C:\check"));
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into())
            .collect();
        assert!(args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(!args.iter().any(|a| a.contains("Calendar")));
        assert!(args.windows(2).any(|w| w == ["--tools", ""]));
    }

    #[test]
    fn due_only_between_9_and_18() {
        assert!(!due(at(8, 59), None, Every::Hour, false));
        assert!(due(at(9, 0), None, Every::Hour, false));
        assert!(due(at(18, 59), None, Every::Hour, false));
        assert!(!due(at(19, 0), None, Every::Hour, false));
    }

    #[test]
    fn due_every_hour_or_two() {
        let now = at(12, 0);
        assert!(!due(now, ago(now, 50), Every::Hour, false));
        assert!(due(now, ago(now, 56), Every::Hour, false));
        assert!(!due(now, ago(now, 100), Every::TwoHours, false));
        assert!(due(now, ago(now, 116), Every::TwoHours, false));
    }

    #[test]
    fn a_check_is_not_due_while_one_runs() {
        assert!(!due(at(12, 0), None, Every::Hour, true));
    }

    #[test]
    fn a_check_that_saved_nothing_is_not_done() {
        assert_eq!(outcome(Ok(Some("Added 1.".into())), true).0, "done");
        let (result, answer) = outcome(Ok(Some("Added 1.".into())), false);
        assert_eq!(result, "failed: nothing was saved");
        assert!(answer.is_err());
        assert_eq!(outcome(Ok(None), false).0, "timed out");
    }

    #[test]
    fn never_is_never() {
        assert!(!due(at(12, 0), None, Every::Never, false));
    }

    #[test]
    fn the_command_has_no_tools_settings_or_api_key() {
        // SAFETY: no other test reads this variable.
        unsafe { std::env::set_var("ANTHROPIC_API_KEY", "sk-test") };
        let folder = Path::new(r"C:\check");
        let command = command(Path::new(r"C:\claude.exe"), folder);
        let command = command.as_std();
        assert_eq!(command.get_program(), r"C:\claude.exe");
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into())
            .collect();
        let expected = [
            "-p",
            "--model",
            "haiku",
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            r"C:\check\mcp.json",
            "--settings",
            r"C:\check\settings.json",
            "--allowedTools",
            "mcp__frigo__inbox",
            "mcp__frigo__context",
            "mcp__frigo__apply",
            "mcp__frigo__ask_user",
            "--setting-sources",
            "",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--permission-mode",
            "dontAsk",
        ];
        assert_eq!(args, expected);
        assert_eq!(command.get_current_dir(), Some(folder));
        let removed: Vec<String> = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into())
            .collect();
        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
        ] {
            assert!(removed.iter().any(|r| r.eq_ignore_ascii_case(key)), "{key}");
        }
    }
}
