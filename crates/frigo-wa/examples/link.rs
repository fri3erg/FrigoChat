//! Checks the adapter against a real account. Prints event types and counts only, never names or text.
//!
//! `link <folder> <seconds>`           connect, stay for that long after connecting, print a summary
//! `link <folder> <seconds> --logout`  the same, then unlink the device
//!
//! While a QR code is needed it is shown in `<folder>/qr.html`, which refreshes itself.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use frigo_core::model::{Message, MessageKind};
use frigo_core::wa::{WaClient, WaEvent};
use frigo_wa::WhatsAppRust;
use tokio::time::{Instant, sleep_until};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().context("missing folder")?);
    let stay = Duration::from_secs(args.get(1).context("missing seconds")?.parse()?);
    std::fs::create_dir_all(dir)?;

    let client = WhatsAppRust::new(dir.join("link.db"));
    let (tx, mut events) = tokio::sync::mpsc::channel(256);
    client.connect(tx).await?;

    let mut counts = BTreeMap::<String, u32>::new();
    let mut chats = HashSet::new();
    let mut with_media: Option<Message> = None;
    let mut end = Instant::now() + Duration::from_secs(1800);
    let mut connected = false;
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            _ = sleep_until(end) => break,
        };
        let Some(event) = event else {
            println!("the connection task ended");
            break;
        };
        let label = match event {
            WaEvent::Qr(code) => {
                page(dir, &qr(&code)?)?;
                "Qr".into()
            }
            WaEvent::Connected => {
                if !connected {
                    connected = true;
                    end = Instant::now() + stay;
                    page(dir, "<h2>Linked. You can close this page.</h2>")?;
                }
                println!("connected");
                "Connected".into()
            }
            WaEvent::Disconnected { reason, .. } => {
                println!("disconnected: {reason}");
                "Disconnected".into()
            }
            WaEvent::LoggedOut => {
                println!("logged out");
                "LoggedOut".into()
            }
            WaEvent::Message(m) => message("Message", m, &mut chats, &mut with_media),
            WaEvent::History(m) => message("History", m, &mut chats, &mut with_media),
            WaEvent::ChatUpsert(c) => format!("ChatUpsert group={}", c.is_group),
            WaEvent::ContactName { saved, .. } => format!("ContactName saved={saved}"),
            WaEvent::Muted { until, .. } => format!("Muted on={}", until != 0),
            WaEvent::Ack { status, .. } => format!("Ack {status:?}"),
            WaEvent::Reaction { .. } => "Reaction".into(),
            WaEvent::ReadElsewhere { .. } => "ReadElsewhere".into(),
            WaEvent::Pinned { .. } => "Pinned".into(),
            WaEvent::Archived { archived, .. } => format!("Archived {archived}"),
            WaEvent::Groups(groups) => format!("Groups {}", groups.len()),
            WaEvent::LeftGroup(_) => "LeftGroup".into(),
            WaEvent::JoinedGroup(_) => "JoinedGroup".into(),
            WaEvent::Edited { .. } => "Edited".into(),
            WaEvent::Deleted { .. } => "Deleted".into(),
            WaEvent::MessagePinned { .. } => "MessagePinned".into(),
            WaEvent::MessageUnpinned { .. } => "MessageUnpinned".into(),
            WaEvent::Voted { .. } => "Voted".into(),
            WaEvent::Checkpoint(checkpoint) => {
                checkpoint.reached();
                "Checkpoint".into()
            }
            WaEvent::PictureChanged(_) => "PictureChanged".into(),
        };
        *counts.entry(label).or_default() += 1;
    }

    for (label, n) in &counts {
        println!("{n:6}  {label}");
    }
    let hidden = chats.iter().filter(|c| c.ends_with("@lid")).count();
    println!(
        "{} chats with messages, {hidden} without a known phone number",
        chats.len()
    );
    if let Some(m) = with_media {
        let file = dir.join("media.bin");
        match client.download_media(&m, &file).await {
            Ok(()) => println!(
                "downloaded a file of {} bytes",
                std::fs::metadata(&file)?.len()
            ),
            Err(e) => println!("download failed: {e:#}"),
        }
        let _ = std::fs::remove_file(&file);
    }
    if args.iter().any(|a| a == "--logout") {
        client.logout().await?;
        let unlinked = async {
            while let Some(event) = events.recv().await {
                if event == WaEvent::LoggedOut {
                    return true;
                }
            }
            false
        };
        println!(
            "unlinked: {:?}",
            tokio::time::timeout(Duration::from_secs(20), unlinked).await
        );
    }
    Ok(())
}

fn message(
    what: &str,
    m: Message,
    chats: &mut HashSet<String>,
    media: &mut Option<Message>,
) -> String {
    chats.insert(m.chat.0.clone());
    let kind = match &m.kind {
        MessageKind::Unsupported { type_name } => format!("unsupported:{type_name}"),
        kind => format!("{kind:?}")
            .split([' ', '{'])
            .next()
            .unwrap_or_default()
            .to_string(),
    };
    // The newest small file: old ones may have been deleted from WhatsApp's servers.
    let newer = media.as_ref().is_none_or(|old| old.ts < m.ts);
    if newer && m.media.as_ref().is_some_and(|f| f.size < 5_000_000) {
        *media = Some(m);
    }
    format!("{what} {kind}")
}

fn qr(code: &str) -> Result<String> {
    let image = qrcode::QrCode::new(code)?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(420, 420)
        .build();
    Ok(format!(
        "<h2>Phone: WhatsApp, Linked devices, Link a device</h2>{image}"
    ))
}

fn page(dir: &Path, body: &str) -> Result<()> {
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=3><title>FrigoChat</title>\
         <body style='font-family:sans-serif;text-align:center;background:#fff;color:#111'>{body}"
    );
    Ok(std::fs::write(dir.join("qr.html"), html)?)
}
