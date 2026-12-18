// No console window in the installed app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod commands;
mod desktop;

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::desktop::Outside;
use anyhow::{Context, Result};
use frigo_runtime::Runtime;
use frigo_wa::WhatsAppRust;
use tauri::{Emitter, Manager, WindowEvent};

/// The one event the interface listens to; it carries a `UiEvent`.
const UI_EVENT: &str = "ui-event";

fn main() {
    if std::env::args().nth(1).as_deref() == Some(agent::MCP) {
        agent::forward();
    }
    // Run by Claude Code before a request adds a calendar event: exit code 2 refuses it, with the reason.
    if std::env::args().nth(1).as_deref() == Some(frigo_agent::calendar::GUARD) {
        let mut call = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut call);
        // The events requests added: only these may a request delete.
        let made = std::env::var_os("LOCALAPPDATA")
            .map(|l| std::path::PathBuf::from(l).join(r"FrigoChat\calendar-events.txt"))
            .unwrap_or_default();
        match frigo_agent::calendar::guard(&call, &made) {
            Ok(()) => std::process::exit(0),
            Err(why) => {
                eprint!("{why}");
                std::process::exit(2);
            }
        }
    }
    let quit = std::env::args().any(|a| a == desktop::QUIT);
    tauri::Builder::default()
        // First, so that a second copy ends before it does anything.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if args.iter().any(|a| a == desktop::QUIT) {
                app.exit(0);
            } else if !args.iter().any(|a| a == desktop::HIDDEN) {
                desktop::show_window(app, None);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            if quit {
                // There was nothing to end.
                std::process::exit(0);
            }
            Ok(start(app)?)
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Goes on in the tray.
                api.prevent_close();
                if let Err(e) = window.hide() {
                    tracing::error!("could not hide the window: {e}");
                }
            }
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
            commands::check_now,
            commands::claude_running,
            commands::stop_claude,
            commands::list_todos,
            commands::set_todo_state,
            commands::set_todo_due,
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
            commands::delete_for_everyone,
            commands::edit_message,
            commands::forward,
            commands::pin_message,
            commands::create_poll,
            commands::get_members,
            commands::vote,
            commands::get_pinned_message,
            commands::get_picture,
            commands::set_pinned,
            commands::set_archived,
            commands::leave_group,
            commands::answer_desk,
            commands::desk_ready,
            commands::get_assistant,
            commands::get_links,
            commands::set_assistant,
            commands::trusted_devices,
            commands::forget_device,
            commands::add_to_claude,
            commands::get_activity,
            commands::list_stickers,
            commands::fetch_stickers,
            commands::search_messages,
            commands::get_gallery,
            commands::set_muted,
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
    for folder in frigo_runtime::media_folders(&dir.join("media"))? {
        app.asset_protocol_scope()
            .allow_directory(&folder, true)
            .context("could not let the window show media")?;
    }
    let outside = desktop::start(app.handle(), &dir)?;
    let for_agent = outside.clone();
    let handle = app.handle().clone();
    let runtime = Runtime::new(
        Arc::new(WhatsAppRust::new(db.clone())),
        &db,
        dir.join("media"),
        move |event| {
            // Fails only while the app ends.
            let _ = outside.send(Outside::Happened(event.clone()));
            if let Err(e) = handle.emit(UI_EVENT, event) {
                tracing::error!("could not reach the window: {e}");
            }
        },
    )
    .context("could not open the database")?;
    app.manage(runtime.clone());
    agent::start(app.handle(), runtime.clone(), for_agent);
    tauri::async_runtime::spawn(runtime.run());
    // Only now: the window's first commands need the runtime.
    let window = &app.config().app.windows[0];
    let hidden = std::env::args().any(|a| a == desktop::HIDDEN);
    tauri::WebviewWindowBuilder::from_config(app.handle(), window)?
        .visible(!hidden)
        // A small or enlarged screen may have less room than the usual size.
        .prevent_overflow()
        .center()
        .build()?;
    if !tauri::is_dev()
        && let Err(e) = desktop::start_with_windows()
    {
        tracing::error!("could not set the app to start with Windows: {e:#}");
    }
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
