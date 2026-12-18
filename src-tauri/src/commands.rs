//! What the interface can ask for. Every command only passes the request on to the runtime.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frigo_agent::check::Every;
use frigo_agent::connect::{self, Link, Target};
use frigo_agent::{Agent, Settings};
use frigo_core::db::messages::Gallery;
use frigo_core::db::stickers::Sticker;
use frigo_core::db::todos::{State as TodoState, Todo};
use frigo_core::db::views::MessageView;
use frigo_core::media;
use frigo_core::model::{Chat, Jid};
use frigo_core::sync::UiEvent;
use frigo_runtime::Runtime;
use serde::Serialize;
use tauri::State;
use tauri::ipc::{InvokeBody, Request};

use crate::agent::{self, Window};

type App<'a> = State<'a, Arc<Runtime>>;
/// Errors are shown to the user, so they carry their causes.
type Answer<T> = Result<T, String>;

fn answer<T>(result: anyhow::Result<T>) -> Answer<T> {
    result.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn get_status(app: App<'_>) -> Answer<Option<UiEvent>> {
    Ok(app.status())
}

#[tauri::command]
pub async fn get_me(app: App<'_>) -> Answer<Option<Jid>> {
    Ok(app.me())
}

#[tauri::command]
pub async fn reconnect(app: App<'_>) -> Answer<()> {
    app.reconnect();
    Ok(())
}

#[tauri::command]
pub async fn logout(app: App<'_>) -> Answer<()> {
    answer(app.logout().await)
}

#[tauri::command]
pub async fn list_chats(app: App<'_>) -> Answer<Vec<Chat>> {
    answer(app.chats())
}

#[tauri::command]
pub async fn get_messages(
    app: App<'_>,
    chat: Jid,
    before_ts: Option<i64>,
    limit: u32,
) -> Answer<Vec<MessageView>> {
    answer(app.messages(&chat, before_ts, limit))
}

#[tauri::command]
pub async fn search_messages(
    app: App<'_>,
    query: String,
    chat: Option<Jid>,
    limit: u32,
) -> Answer<Vec<MessageView>> {
    answer(app.search(&query, chat.as_ref(), limit))
}

#[tauri::command]
pub async fn get_gallery(app: App<'_>, chat: Jid, gallery: Gallery) -> Answer<Vec<MessageView>> {
    answer(app.gallery(&chat, gallery))
}

#[tauri::command]
pub async fn get_message(app: App<'_>, chat: Jid, id: String) -> Answer<Option<MessageView>> {
    answer(app.message(&chat, &id))
}

#[tauri::command]
pub async fn open_chat(app: App<'_>, chat: Jid) -> Answer<()> {
    answer(app.open_chat(Some(chat)))
}

#[tauri::command]
pub async fn close_chat(app: App<'_>) -> Answer<()> {
    answer(app.open_chat(None))
}

#[tauri::command]
pub async fn send_text(
    app: App<'_>,
    chat: Jid,
    text: String,
    quoted: Option<String>,
) -> Answer<MessageView> {
    answer(app.send_text(&chat, &text, quoted))
}

#[tauri::command]
pub async fn resend(app: App<'_>, chat: Jid, id: String) -> Answer<()> {
    answer(app.resend(&chat, &id))
}

#[tauri::command]
pub async fn send_file(
    app: App<'_>,
    chat: Jid,
    path: String,
    caption: Option<String>,
    quoted: Option<String>,
) -> Answer<MessageView> {
    answer(
        app.send_file(&chat, Path::new(&path), caption.as_deref(), quoted)
            .await,
    )
}

#[tauri::command]
pub async fn download_media(app: App<'_>, chat: Jid, id: String) -> Answer<String> {
    let path = answer(app.download(&chat, &id).await)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Opens the file of a message in its Windows program, or shows it in its folder when it could be a program
/// itself.
#[tauri::command]
pub async fn open_media(app: App<'_>, chat: Jid, id: String) -> Answer<()> {
    let path = answer(app.download(&chat, &id).await)?;
    let opened = if media::opens_directly(&path) {
        tauri_plugin_opener::open_path(&path, None::<&str>)
    } else {
        tauri_plugin_opener::reveal_item_in_dir(&path)
    };
    opened.map_err(|e| e.to_string())
}

/// Opens a web address in the browser.
#[tauri::command]
pub async fn open_link(url: String) -> Answer<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("not a web address".into());
    }
    tauri_plugin_opener::open_url(&url, None::<&str>).map_err(|e| e.to_string())
}

pub fn pasted_dir() -> PathBuf {
    std::env::temp_dir().join("FrigoChat-pasted")
}

/// Keeps a pasted image until it is sent. Returns its path.
#[tauri::command]
pub async fn paste_image(request: Request<'_>) -> Answer<String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("no image in the clipboard".into());
    };
    let extension = media::image_extension(bytes).ok_or("this image format cannot be sent")?;
    let name = format!(
        "{}.{extension}",
        std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos())
    );
    let path = pasted_dir().join(name);
    let saved = std::fs::create_dir_all(pasted_dir()).and_then(|()| std::fs::write(&path, bytes));
    saved.map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn forward(
    app: App<'_>,
    chat: Jid,
    id: String,
    to: Vec<Jid>,
) -> Answer<Vec<MessageView>> {
    answer(app.forward(&chat, &id, &to))
}

/// `secs`: 86400, 604800 or 2592000; nothing unpins it.
#[tauri::command]
pub async fn pin_message(app: App<'_>, chat: Jid, id: String, secs: Option<u32>) -> Answer<()> {
    answer(app.pin_message(&chat, &id, secs).await)
}

#[tauri::command]
pub async fn get_pinned_message(app: App<'_>, chat: Jid) -> Answer<Option<MessageView>> {
    answer(app.pinned_message(&chat))
}

#[tauri::command]
pub async fn get_members(app: App<'_>, group: Jid) -> Answer<Vec<frigo_runtime::Member>> {
    answer(app.members(&group).await)
}

#[tauri::command]
pub async fn create_poll(
    app: App<'_>,
    chat: Jid,
    question: String,
    options: Vec<String>,
    multiple: bool,
) -> Answer<MessageView> {
    answer(app.create_poll(&chat, &question, &options, multiple).await)
}

#[tauri::command]
pub async fn vote(app: App<'_>, chat: Jid, poll: String, options: Vec<String>) -> Answer<()> {
    answer(app.vote(&chat, &poll, &options).await)
}

#[tauri::command]
pub async fn edit_message(app: App<'_>, chat: Jid, id: String, text: String) -> Answer<()> {
    answer(app.edit(&chat, &id, &text).await)
}

#[tauri::command]
pub async fn delete_for_everyone(app: App<'_>, chat: Jid, id: String) -> Answer<()> {
    answer(app.delete_for_everyone(&chat, &id).await)
}

#[tauri::command]
pub async fn react(app: App<'_>, chat: Jid, id: String, emoji: String) -> Answer<()> {
    answer(app.react(&chat, &id, &emoji).await)
}

#[tauri::command]
pub async fn get_picture(app: App<'_>, jid: Jid) -> Answer<Option<String>> {
    let path = answer(app.picture(&jid).await)?;
    Ok(path.map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn set_pinned(app: App<'_>, chat: Jid, pinned: bool) -> Answer<()> {
    answer(app.set_pinned(&chat, pinned).await)
}

#[tauri::command]
pub async fn set_archived(app: App<'_>, chat: Jid, archived: bool) -> Answer<()> {
    answer(app.set_archived(&chat, archived).await)
}

/// `until` is in Unix seconds: 0 to hear the chat again, nothing for always.
#[tauri::command]
pub async fn set_muted(app: App<'_>, chat: Jid, until: Option<i64>) -> Answer<()> {
    answer(app.set_muted(&chat, until).await)
}

#[tauri::command]
pub async fn leave_group(app: App<'_>, group: Jid) -> Answer<()> {
    answer(app.leave_group(&group).await)
}

#[derive(Serialize)]
pub struct Stickers {
    stickers: Vec<Sticker>,
    /// More may come in a moment.
    fetching: bool,
}

#[tauri::command]
pub async fn list_stickers(app: App<'_>) -> Answer<Stickers> {
    Ok(Stickers {
        stickers: answer(app.stickers())?,
        fetching: app.is_fetching_stickers(),
    })
}

/// Some may be available again, after somebody sent them in a chat.
#[tauri::command]
pub async fn fetch_stickers(app: App<'_>) -> Answer<()> {
    app.fetch_stickers();
    Ok(())
}

#[tauri::command]
pub async fn get_sticker(app: App<'_>, hash: String) -> Answer<String> {
    let path = answer(app.sticker(&hash).await)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn send_sticker(
    app: App<'_>,
    chat: Jid,
    hash: String,
    quoted: Option<String>,
) -> Answer<MessageView> {
    answer(app.send_sticker(&chat, &hash, quoted).await)
}

#[tauri::command]
pub async fn get_emoji_recents(app: App<'_>) -> Answer<Vec<String>> {
    answer(app.emoji_recents())
}

#[tauri::command]
pub async fn emoji_used(app: App<'_>, emoji: String) -> Answer<()> {
    answer(app.emoji_used(&emoji))
}

/// The window's answer to a draft or a question of the assistant.
#[tauri::command]
pub fn answer_desk(window: State<'_, Arc<Window>>, id: u64, answer: agent::Answer) {
    window.answer(id, answer);
}

/// The window listens for drafts and questions.
#[tauri::command]
pub fn desk_ready(window: State<'_, Arc<Window>>) {
    window.listening();
}

/// The open and probably-done to-dos, and when the check last ran.
#[derive(Serialize)]
pub struct Todos {
    /// Open and probably done, and those closed in the last week.
    todos: Vec<Todo>,
    last_check: Option<i64>,
    /// Whether a check is running now.
    checking: bool,
    /// Whether checks run on this PC, and how often.
    enabled: bool,
    here: bool,
    every: Every,
}

#[tauri::command]
pub async fn list_todos(agent: State<'_, Arc<Agent>>) -> Answer<Todos> {
    let todos = answer(agent.todos())?;
    let last_check = answer(agent.last_check())?;
    let settings = answer(agent.settings())?;
    Ok(Todos {
        todos,
        last_check,
        checking: agent.checking(),
        enabled: settings.enabled,
        here: settings.here,
        every: settings.check,
    })
}

/// The user ticks a to-do off, dismisses it, or opens it again.
#[tauri::command]
pub async fn set_todo_state(
    app: tauri::AppHandle,
    agent: State<'_, Arc<Agent>>,
    id: i64,
    state: String,
) -> Answer<()> {
    let state = match state.as_str() {
        "open" => TodoState::Open,
        "done" => TodoState::Done,
        "dismissed" => TodoState::Dismissed,
        other => return Err(format!("a to-do can't be set to {other}")),
    };
    answer(agent.set_todo_state(id, state))?;
    let _ = tauri::Emitter::emit(&app, agent::TODOS_EVENT, ());
    Ok(())
}

/// The user sets a to-do's deadline, or removes it with none.
#[tauri::command]
pub async fn set_todo_due(
    app: tauri::AppHandle,
    agent: State<'_, Arc<Agent>>,
    id: i64,
    due: Option<String>,
) -> Answer<()> {
    answer(agent.set_todo_due(id, due.as_deref()))?;
    let _ = tauri::Emitter::emit(&app, agent::TODOS_EVENT, ());
    Ok(())
}

/// Whether Claude is working on a request or the check right now.
#[tauri::command]
pub fn claude_running(agent: State<'_, Arc<Agent>>) -> bool {
    agent.checking()
}

/// Ends the request or check that runs now.
#[tauri::command]
pub fn stop_claude(agent: State<'_, Arc<Agent>>) {
    agent.stop_claude();
}

/// Runs the to-do check now, whatever the time and setting, if the own chat has something new.
#[tauri::command]
pub async fn check_now(app: tauri::AppHandle, agent: State<'_, Arc<Agent>>) -> Answer<String> {
    answer(agent::check(&app, &agent).await)
}

#[tauri::command]
pub async fn get_assistant(agent: State<'_, Arc<Agent>>) -> Answer<Settings> {
    answer(agent.settings())
}

#[derive(Serialize)]
pub struct Links {
    code: Link,
    desktop: Link,
}

/// Whether the Claude programs know the tools. Takes a few seconds.
#[tauri::command]
pub async fn get_links() -> Answer<Links> {
    let links = tauri::async_runtime::spawn_blocking(|| {
        let app = agent::copy_for_assistants()?;
        let state = |target| connect::state(target, &app);
        anyhow::Ok(Links {
            code: state(Target::Code),
            desktop: state(Target::Desktop),
        })
    });
    answer(links.await.map_err(Into::into).flatten())
}

#[tauri::command]
pub async fn set_assistant(
    agent: State<'_, Arc<Agent>>,
    enabled: bool,
    ask: bool,
    check: Every,
    here: bool,
) -> Answer<()> {
    answer(agent.set_settings(Settings {
        enabled,
        ask,
        check,
        here,
    }))
}

/// The linked devices that may ask the assistant in the own chat, trusted from the phone.
#[tauri::command]
pub async fn trusted_devices(
    agent: State<'_, Arc<Agent>>,
) -> Answer<Vec<frigo_agent::trust::Trusted>> {
    answer(agent.trusted_devices())
}

#[tauri::command]
pub async fn forget_device(agent: State<'_, Arc<Agent>>, device: u16) -> Answer<()> {
    answer(agent.forget_device(device))
}

/// Tells one of the Claude programs about the tools.
#[tauri::command]
pub async fn add_to_claude(target: Target) -> Answer<()> {
    let added = tauri::async_runtime::spawn_blocking(move || {
        connect::add(target, &agent::copy_for_assistants()?)
    });
    answer(added.await.map_err(Into::into).flatten())
}

#[derive(Serialize)]
pub struct Activity {
    ts: i64,
    action: String,
    /// Of the chat, if it was about one.
    name: Option<String>,
    detail: String,
    result: String,
}

#[tauri::command]
pub async fn get_activity(
    app: App<'_>,
    agent: State<'_, Arc<Agent>>,
    limit: u32,
) -> Answer<Vec<Activity>> {
    let chats = answer(app.chats())?;
    let name = |jid: &Jid| chats.iter().find(|c| c.jid == *jid).map(|c| c.name.clone());
    let entries = answer(agent.activity(limit))?;
    let activity = entries.into_iter().map(|e| Activity {
        ts: e.ts,
        action: e.action,
        name: e.chat.as_ref().and_then(name),
        detail: e.detail,
        result: e.result,
    });
    Ok(activity.collect())
}
