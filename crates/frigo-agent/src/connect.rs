//! Telling Claude Code and Claude Desktop about the tools.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

const SERVER: &str = "frigochat";
const CONFIG: &str = "claude_desktop_config.json";
/// Its own name: updating the app ends every program called like the app.
const COPY: &str = "frigochat-mcp.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Code,
    Desktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Added,
    NotAdded,
    NotInstalled,
}

/// Where the copy of the app is that assistants start.
pub fn copy_for_assistants(local_data: &Path) -> PathBuf {
    local_data.join(r"FrigoChat\mcp").join(COPY)
}

/// The app itself, also when this is the copy for assistants.
pub fn app_of(this: &Path) -> PathBuf {
    match this.file_name() {
        Some(name) if name == COPY => {
            let folder = this.parent().and_then(Path::parent).unwrap_or(this);
            folder.join("frigochat.exe")
        }
        _ => this.to_path_buf(),
    }
}

/// Whether that program starts this one, `app`, to reach the tools.
pub fn state(target: Target, app: &Path) -> Link {
    let added = match target {
        Target::Code => {
            let Some(claude) = claude_code() else {
                return Link::NotInstalled;
            };
            // Says which program it starts, or fails.
            let told = run(&claude, &["mcp", "get", SERVER]);
            told.is_ok_and(|about| about.contains(&*app.to_string_lossy()))
        }
        Target::Desktop => {
            let Some(config) = desktop_config() else {
                return Link::NotInstalled;
            };
            let config = std::fs::read_to_string(config).unwrap_or_default();
            has_server(&config, app)
        }
    };
    if added { Link::Added } else { Link::NotAdded }
}

/// Points what was added for an older place of the app to `app`. Leaves alone what the user never added.
pub fn follow(app: &Path) {
    let app_text = app.to_string_lossy();
    if let Some(claude) = claude_code()
        && let Ok(told) = run(&claude, &["mcp", "get", SERVER])
        && !told.contains(&*app_text)
        && let Err(e) = add(Target::Code, app)
    {
        tracing::warn!("could not update the tools in Claude Code: {e:#}");
    }
    let config = desktop_config().and_then(|c| std::fs::read_to_string(c).ok());
    let added = config
        .as_deref()
        .map(|c| -> Value { serde_json::from_str(c).unwrap_or_default() });
    let elsewhere = added
        .is_some_and(|c| !c["mcpServers"][SERVER].is_null() && !has_server(&c.to_string(), app));
    if elsewhere
        && !desktop_is_running()
        && let Err(e) = add(Target::Desktop, app)
    {
        tracing::warn!("could not update the tools in Claude Desktop: {e:#}");
    }
}

pub fn add(target: Target, app: &Path) -> Result<()> {
    match target {
        Target::Code => {
            let claude = claude_code().context("Claude Code is not installed")?;
            // Fails if there is none, which is fine.
            let _ = run(&claude, &["mcp", "remove", "--scope", "user", SERVER]);
            let app = app.to_string_lossy();
            let add = ["mcp", "add", "--scope", "user", SERVER, "--", &app, "mcp"];
            run(&claude, &add).map(|_| ())
        }
        Target::Desktop => {
            let config = desktop_config().context("Claude Desktop is not installed")?;
            ensure!(
                !desktop_is_running(),
                "Close Claude Desktop first (also in the tray), then try again."
            );
            let before = match std::fs::read_to_string(&config) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e).context("could not read the settings of Claude Desktop"),
            };
            let after = with_server(&before, app)?;
            if !before.is_empty() {
                std::fs::write(config.with_extension("json.before-frigochat"), &before)?;
            }
            // Written beside it first, so that it is never half written.
            let new = config.with_extension("json.new");
            std::fs::write(&new, after)?;
            Ok(std::fs::rename(new, config)?)
        }
    }
}

/// The settings of Claude Desktop with the tools added, and everything else as it was.
pub fn with_server(config: &str, app: &Path) -> Result<String> {
    let mut all: Map<String, Value> = match config.trim_start_matches('\u{feff}').trim() {
        "" => Map::new(),
        text => {
            serde_json::from_str(text).context("the settings of Claude Desktop can't be read")?
        }
    };
    let servers = all.entry("mcpServers").or_insert_with(|| json!({}));
    let servers = servers
        .as_object_mut()
        .context("the settings of Claude Desktop have an unknown form")?;
    let server = json!({ "command": app.to_string_lossy(), "args": ["mcp"] });
    servers.insert(SERVER.into(), server);
    Ok(serde_json::to_string_pretty(&all)?)
}

fn has_server(config: &str, app: &Path) -> bool {
    let config: Value = serde_json::from_str(config).unwrap_or_default();
    config["mcpServers"][SERVER]["command"] == *app.to_string_lossy()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

/// Where Claude Code is installed, if it is.
pub fn claude_code() -> Option<PathBuf> {
    let own = home()?.join(r".local\bin\claude.exe");
    if own.is_file() {
        return Some(own);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path = std::env::split_paths(&path).map(|folder| folder.join("claude.exe"));
    if let Some(found) = on_path.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // The one that comes with the extension for VS Code.
    let extensions = std::fs::read_dir(home()?.join(r".vscode\extensions")).ok()?;
    let mut found: Vec<_> = extensions
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            name.to_string_lossy().starts_with("anthropic.claude-code-")
        })
        .map(|e| e.path().join(r"resources\native-binary\claude.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    found.pop()
}

/// Where Claude Desktop keeps its settings. The file itself may not be there yet.
fn desktop_config() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let accounts = std::fs::read_dir(local.join("Claude-Data"));
    let accounts = accounts.into_iter().flatten().flatten().map(|e| e.path());
    let older = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Claude"));
    let mut folders = accounts.chain(older).filter(|f| f.is_dir());
    folders.next().map(|folder| folder.join(CONFIG))
}

/// Claude Code's program has the same name, so only the place tells.
fn desktop_is_running() -> bool {
    let list = "(Get-Process claude -ErrorAction SilentlyContinue).Path";
    let found = run(
        Path::new("powershell"),
        &["-NoProfile", "-NonInteractive", "-Command", list],
    );
    found.is_ok_and(|paths| {
        (paths.lines())
            .any(|p| p.contains(r"\WindowsApps\Claude_") || p.contains(r"\AnthropicClaude\"))
    })
}

/// Whether this runs inside a packaged app, such as Claude Desktop from its installer. Windows may give programs
/// started there their own copy of the app data.
pub fn in_a_package() -> bool {
    let mut length = 0;
    // SAFETY: without a buffer, it only says how long the name is, or that there is none.
    let found = unsafe { GetCurrentPackageFullName(&mut length, None) };
    found != APPMODEL_ERROR_NO_PACKAGE
}

/// What the program says, or its complaint.
fn run(program: &Path, args: &[&str]) -> Result<String> {
    use std::os::windows::process::CommandExt;
    // Not in the folder this program was started in: Claude Code obeys the settings of the folder it runs in.
    let here = std::env::current_exe()?;
    let here = here.parent().context("this program has no folder")?;
    let done = Command::new(program)
        .args(args)
        .current_dir(here)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let said = String::from_utf8_lossy(&done.stdout).into_owned();
    ensure!(
        done.status.success(),
        "{}{said}",
        String::from_utf8_lossy(&done.stderr)
    );
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_run_in_the_folder_of_this_one() {
        let said = run(Path::new("cmd"), &["/C", "cd"]).unwrap();
        let here = std::env::current_exe().unwrap();
        assert_eq!(Path::new(said.trim()), here.parent().unwrap());
    }

    #[test]
    fn the_server_is_added_and_the_rest_kept() {
        let app = Path::new(r"C:\a b\frigochat.exe");
        let new = with_server("", app).unwrap();
        assert!(has_server(&new, app) && !has_server(&new, Path::new("other.exe")));

        let before =
            r#"{"z":1,"mcpServers":{"other":{"command":"x"}},"preferences":{"b":[2],"a":null}}"#;
        let after = with_server(before, app).unwrap();
        assert!(has_server(&after, app));
        let mut value: Value = serde_json::from_str(&after).unwrap();
        let servers = value["mcpServers"].as_object_mut().unwrap();
        assert_eq!(servers.remove(SERVER).unwrap()["args"], json!(["mcp"]));
        assert_eq!(value.to_string(), before, "also in the same order");
        assert_eq!(with_server(&after, app).unwrap(), after);
    }

    #[test]
    fn a_broken_config_is_left_alone() {
        let app = Path::new("frigochat.exe");
        for broken in ["{", "[]", r#"{"mcpServers": 5}"#] {
            assert!(with_server(broken, app).is_err(), "{broken}");
            assert!(!has_server(broken, app));
        }
    }

    #[test]
    fn tests_do_not_run_in_a_package() {
        assert!(!in_a_package());
    }

    #[test]
    fn the_copy_for_assistants_starts_the_real_app() {
        let real = Path::new(r"C:\x\FrigoChat\frigochat.exe");
        assert_eq!(app_of(real), real);
        let copy = Path::new(r"C:\x\FrigoChat\mcp\frigochat-mcp.exe");
        assert_eq!(app_of(copy), real);
        assert_eq!(copy_for_assistants(Path::new(r"C:\x")), copy);
    }
}
