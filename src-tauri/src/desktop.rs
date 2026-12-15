//! What the app does outside its window: the tray icon, notifications, starting with Windows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context, Result};
use frigo_core::model::Jid;
use frigo_core::sync::UiEvent;
use frigo_core::toast::{self, Toasts};
use frigo_runtime::Runtime;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// Starts the app without showing its window.
pub const HIDDEN: &str = "--hidden";
/// Ends the app that is running.
pub const QUIT: &str = "--quit";
/// Tells the interface to open a chat; it carries the chat's address.
const OPEN_CHAT_EVENT: &str = "open-chat";
const TRAY: &str = "main";

/// What this part of the app has to know.
pub enum Outside {
    Happened(UiEvent),
    /// The assistant put a draft in this chat.
    DraftReady {
        chat: Jid,
        name: String,
    },
    /// The assistant wrote to the user in their own chat.
    Answer {
        text: String,
    },
}

/// Returns where to send what happens. `dir` is the app's folder.
pub fn start(app: &AppHandle, dir: &Path) -> Result<Sender<Outside>> {
    let open = MenuItem::with_id(app, "open", "Open FrigoChat", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    TrayIconBuilder::with_id(TRAY)
        .icon(icon(app, false)?)
        .tooltip("FrigoChat")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app, None),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle(), None);
            }
        })
        .build(app)?;

    let (tx, events) = channel();
    let (app, dir) = (app.clone(), dir.to_path_buf());
    // Its own thread: Windows may take a while, and messages must not wait for it.
    std::thread::spawn(move || follow(&app, &dir, &events));
    Ok(tx)
}

/// Brings the window to the front, on a chat if given.
pub fn show_window(app: &AppHandle, chat: Option<Jid>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let shown = window
        .show()
        .and_then(|()| window.unminimize())
        .and_then(|()| window.set_focus());
    let opened = chat.map_or(Ok(()), |chat| app.emit(OPEN_CHAT_EVENT, chat));
    if let Err(e) = shown.and(opened) {
        tracing::error!("could not show the window: {e}");
    }
}

fn follow(app: &AppHandle, dir: &Path, events: &Receiver<Outside>) {
    let mut toasts = toasts(app, dir)
        .inspect_err(|e| tracing::error!("there will be no notifications: {e:#}"))
        .ok();
    let mut dotted = false;
    while let Ok(first) = events.recv() {
        let mut chats_changed = false;
        for event in std::iter::once(first).chain(events.try_iter()) {
            match event {
                Outside::Answer { text } => {
                    let own = runtime(app).and_then(|r| r.own_address());
                    let shown = toasts
                        .as_mut()
                        .zip(own)
                        .map(|(t, own)| t.show_answer(own, &text));
                    if let Some(Err(e)) = shown {
                        tracing::error!("could not show a notification: {e:#}");
                    }
                }
                Outside::DraftReady { chat, name } => {
                    let shown = toasts.as_mut().map(|t| t.show_draft(chat, &name));
                    if let Some(Err(e)) = shown {
                        tracing::error!("could not show a notification: {e:#}");
                    }
                }
                Outside::Happened(UiEvent::Notify { chat, title, body }) => {
                    let picture = runtime(app).and_then(|r| r.stored_picture(&chat).ok().flatten());
                    let shown = toasts
                        .as_mut()
                        .map(|t| t.show(chat, &title, &body, picture.as_deref()));
                    if let Some(Err(e)) = shown {
                        tracing::error!("could not show a notification: {e:#}");
                    }
                }
                Outside::Happened(UiEvent::ChatsChanged(_)) => chats_changed = true,
                Outside::Happened(_) => {}
            }
        }
        if chats_changed && let Err(e) = update_unread(app, &mut toasts, &mut dotted) {
            tracing::error!("could not update the tray icon: {e:#}");
        }
    }
}

fn update_unread(app: &AppHandle, toasts: &mut Option<Toasts>, dotted: &mut bool) -> Result<()> {
    let Some(runtime) = runtime(app) else {
        return Ok(());
    };
    let unread = runtime.unread()?;
    let dot = unread.iter().any(|u| !u.quiet);
    if let Some(toasts) = toasts {
        toasts.keep_only(&unread.into_iter().map(|u| u.chat).collect::<HashSet<_>>());
    }
    if dot != *dotted {
        let tray = app.tray_by_id(TRAY).context("no tray icon")?;
        tray.set_icon(Some(icon(app, dot)?))?;
        *dotted = dot;
    }
    Ok(())
}

/// Not there yet while the app starts.
fn runtime(app: &AppHandle) -> Option<Arc<Runtime>> {
    app.try_state::<Arc<Runtime>>().map(|r| r.inner().clone())
}

fn toasts(app: &AppHandle, dir: &Path) -> Result<Toasts> {
    let icon: PathBuf = dir.join("icon.png");
    std::fs::write(&icon, include_bytes!("../icons/128x128.png"))?;
    let app_id = &app.config().identifier;
    toast::register(app_id, "FrigoChat", &icon)?;
    let app = app.clone();
    Toasts::new(app_id, move |chat| show_window(&app, Some(chat)))
}

/// The app's icon, with a red dot if there is something to read.
fn icon(app: &AppHandle, dot: bool) -> Result<Image<'static>> {
    let plain = app.default_window_icon().context("the app has no icon")?;
    let (width, height) = (plain.width(), plain.height());
    let mut rgba = plain.rgba().to_vec();
    if dot {
        let radius = width as f32 * 0.24;
        let (cx, cy) = (width as f32 - radius, radius);
        for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % width, i as u32 / width);
            let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            let cover = (radius - distance + 0.5).clamp(0.0, 1.0);
            let under = f32::from(pixel[3]) / 255.0 * (1.0 - cover);
            let alpha = cover + under;
            if cover > 0.0 {
                for (channel, red) in pixel.iter_mut().zip([255.0, 69.0, 58.0]) {
                    *channel = ((red * cover + f32::from(*channel) * under) / alpha) as u8;
                }
                pixel[3] = (alpha * 255.0) as u8;
            }
        }
    }
    Ok(Image::new_owned(rgba, width, height))
}

/// Starts the app with Windows from the first run on. If the user turns that off, it stays off.
pub fn start_with_windows() -> Result<()> {
    let user = windows_registry::CURRENT_USER;
    let ours = user.create(r"Software\FrigoChat")?;
    let run = user.create(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
    let first_time = ours.get_u32("StartsWithWindows").is_err();
    // Written again each time, because the app may have moved.
    if first_time || run.get_string("FrigoChat").is_ok() {
        let exe = std::env::current_exe()?;
        run.set_string("FrigoChat", format!("\"{}\" {HIDDEN}", exe.display()))?;
        ours.set_u32("StartsWithWindows", 1)?;
    }
    Ok(())
}
