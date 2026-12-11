// No console window in the installed app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use frigo_runtime::Runtime;
use frigo_wa::WhatsAppRust;
use tauri::{Emitter, Manager, WindowEvent};

/// The one event the interface listens to; it carries a `UiEvent`.
const UI_EVENT: &str = "ui-event";

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| Ok(start(app)?))
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(focused) = event {
                let (app, focused) = (window.app_handle().clone(), *focused);
                tauri::async_runtime::spawn(async move {
                    let runtime = app.state::<Arc<Runtime>>();
                    if let Err(e) = runtime.set_focused(focused) {
                        tracing::error!("could not mark the open chat as read: {e:#}");
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::reconnect,
            commands::logout,
            commands::list_chats,
            commands::get_messages,
            commands::get_message,
            commands::open_chat,
            commands::close_chat,
            commands::get_me,
            commands::send_text,
            commands::resend,
            commands::send_file,
            commands::paste_image,
            commands::download_media,
            commands::open_media,
            commands::open_link,
            commands::react,
            commands::get_picture,
            commands::set_pinned,
            commands::set_archived,
            commands::leave_group,
            commands::list_stickers,
            commands::get_sticker,
            commands::send_sticker,
            commands::get_emoji_recents,
            commands::emoji_used,
        ])
        .run(tauri::generate_context!())
        .expect("FrigoChat could not start");
}

/// Opens the database, so chats can be shown at once, and connects in the background.
fn start(app: &mut tauri::App) -> Result<()> {
    let dir = app.path().data_dir()?.join("FrigoChat");
    std::fs::create_dir_all(&dir)?;
    log_to(&dir.join("frigochat.log"))?;
    // Images pasted last time; the ones sent were copied.
    let _ = std::fs::remove_dir_all(commands::pasted_dir());
    let db = dir.join("frigochat.db");
    let handle = app.handle().clone();
    let runtime = Runtime::new(
        Arc::new(WhatsAppRust::new(db.clone())),
        &db,
        dir.join("media"),
        move |event| {
            if let Err(e) = handle.emit(UI_EVENT, event) {
                tracing::error!("could not reach the window: {e}");
            }
        },
    )
    .context("could not open the database")?;
    app.manage(runtime.clone());
    tauri::async_runtime::spawn(runtime.run());
    // Only now: the window's first commands need the runtime.
    let window = &app.config().app.windows[0];
    tauri::WebviewWindowBuilder::from_config(app.handle(), window)?.build()?;
    Ok(())
}

/// Logs this run only. Never log message text or names.
fn log_to(path: &Path) -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(Mutex::new(File::create(path)?))
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .init();
    Ok(())
}
