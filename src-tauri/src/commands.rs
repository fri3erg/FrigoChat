//! What the interface can ask for. Every command only passes the request on to the runtime.

use std::path::Path;
use std::sync::Arc;

use frigo_core::db::views::MessageView;
use frigo_core::model::{Chat, Jid};
use frigo_core::sync::UiEvent;
use frigo_runtime::Runtime;
use tauri::State;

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
pub async fn send_file(
    app: App<'_>,
    chat: Jid,
    path: String,
    caption: Option<String>,
) -> Answer<MessageView> {
    answer(
        app.send_file(&chat, Path::new(&path), caption.as_deref())
            .await,
    )
}

#[tauri::command]
pub async fn download_media(app: App<'_>, chat: Jid, id: String) -> Answer<String> {
    let path = answer(app.download(&chat, &id).await)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn react(app: App<'_>, chat: Jid, id: String, emoji: String) -> Answer<()> {
    answer(app.react(&chat, &id, &emoji).await)
}
