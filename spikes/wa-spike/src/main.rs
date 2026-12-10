//! Throwaway feasibility spike (plan Task 0). Logs event types and masked ids only, never message text.
//! `wa-spike`            connect, show the QR in data/qr.html if one is needed, log events
//! `wa-spike --selftest` also send one text, one image and one PDF to the user's own chat
#![recursion_limit = "512"]
use std::{fs, io::Write, sync::Arc, time::Duration};
use whatsapp_rust::{
    download::MediaType,
    media::{self, DocumentOptions, ImageOptions},
    prelude::*,
};

const DATA: &str = "data";

fn say(line: String) {
    println!("{line}");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(format!("{DATA}/events.log")) {
        let _ = writeln!(f, "{line}");
    }
}

/// Keeps the server part and the last 3 characters of the user part.
fn mask(jid: &Jid) -> String {
    let s = jid.to_string();
    let (user, server) = s.split_once('@').unwrap_or((&s, ""));
    let tail: String = user.chars().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
    format!("..{tail}@{server}")
}

fn page(body: &str) {
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=3><title>FrigoChat spike</title>\
         <body style='font-family:sans-serif;text-align:center;background:#fff;color:#111'>{body}"
    );
    let _ = fs::write(format!("{DATA}/qr.html"), html);
}

fn kind(m: &wa::Message) -> &'static str {
    if m.image_message.as_option().is_some() { "image" }
    else if m.video_message.as_option().is_some() { "video" }
    else if m.document_message.as_option().is_some() { "document" }
    else if let Some(a) = m.audio_message.as_option() { if a.ptt == Some(true) { "voice-note" } else { "audio" } }
    else if m.reaction_message.as_option().is_some() { "reaction" }
    else if m.sticker_message.as_option().is_some() { "sticker" }
    else if m.protocol_message.as_option().is_some() { "protocol" }
    else if m.text_content().is_some() { "text" }
    else { "other" }
}

async fn on_message(client: &Arc<Client>, item: &InboundMessage) {
    let (msg, info) = (item.message.get_base_message(), &item.info);
    say(format!(
        "MESSAGE kind={} group={} from_me={} offline={} chat={} sender={} sender_alt={:?}",
        kind(msg), info.source.is_group, info.source.is_from_me, info.is_offline,
        mask(&info.source.chat), mask(&info.source.sender), info.source.sender_alt.as_ref().map(mask),
    ));
    let res = if let Some(i) = msg.image_message.as_option() {
        Some(client.download(i, Default::default()).await)
    } else if let Some(d) = msg.document_message.as_option() {
        Some(client.download(d, Default::default()).await)
    } else {
        None
    };
    match res {
        Some(Ok(b)) => say(format!("  DOWNLOAD ok {} bytes", b.len())),
        Some(Err(e)) => say(format!("  DOWNLOAD FAILED {e}")),
        None => {}
    }
}

async fn selftest(client: Arc<Client>) {
    tokio::time::sleep(Duration::from_secs(10)).await;
    let Some(me) = client.pn().map(|j| j.to_non_ad()) else { return say("SELFTEST no own number".into()) };
    match client.send_text(me.clone(), "FrigoChat spike: text").await {
        Ok(_) => say("SELFTEST text sent".into()),
        Err(e) => say(format!("SELFTEST text FAILED {e}")),
    }
    for (file, ty) in [("sample.png", MediaType::Image), ("sample.pdf", MediaType::Document)] {
        let bytes = match fs::read(format!("{DATA}/{file}")) {
            Ok(b) => b,
            Err(e) => { say(format!("SELFTEST {file} unreadable {e}")); continue }
        };
        let is_image = matches!(ty, MediaType::Image);
        let up = match client.upload(bytes, ty, Default::default()).await {
            Ok(u) => u,
            Err(e) => { say(format!("SELFTEST {file} upload FAILED {e}")); continue }
        };
        let msg = if is_image {
            media::image_message(up, ImageOptions::default().with_mimetype("image/png").with_caption("FrigoChat spike: image"))
        } else {
            media::document_message(up, DocumentOptions::default().with_mimetype("application/pdf").with_file_name("sample.pdf"))
        };
        match client.send_message(me.clone(), msg).await {
            Ok(_) => say(format!("SELFTEST {file} sent")),
            Err(e) => say(format!("SELFTEST {file} send FAILED {e}")),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(DATA)?;
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let run_selftest = std::env::args().any(|a| a == "--selftest");
    say("=== START".into());
    page("<h2>Connecting…</h2>");
    let bot = Bot::builder()
        .with_backend(SqliteStore::open(&format!("{DATA}/spike.db")).await?)
        .on_event(move |event, client| async move {
            match &*event {
                Event::PairingQrCode(q) => {
                    say("QR needed".into());
                    if let Ok(c) = qrcode::QrCode::new(q.code.as_bytes()) {
                        let svg = c.render::<qrcode::render::svg::Color>().min_dimensions(420, 420).build();
                        let svg = svg.find("<svg").map(|i| svg[i..].to_string()).unwrap_or(svg);
                        page(&format!("<h2>WhatsApp &gt; Linked devices &gt; Link a device</h2>{svg}"));
                    }
                }
                Event::Connected(_) => {
                    say("CONNECTED".into());
                    page("<h2>Connected. You can close this tab.</h2>");
                    if run_selftest { tokio::spawn(selftest(client.clone())); }
                }
                Event::Messages(batch) => {
                    for item in batch.messages.iter() { on_message(&client, item).await }
                }
                Event::Receipt(r) => say(format!(
                    "RECEIPT type={:?} chat={} ids={} from_me={}",
                    r.r#type, mask(&r.source.chat), r.message_ids.len(), r.source.is_from_me
                )),
                Event::MarkChatAsReadUpdate(u) => say(format!(
                    "MARK_READ chat={} read={:?} full_sync={}", mask(&u.jid), u.action.read, u.from_full_sync
                )),
                Event::HistorySync(h) => say(format!(
                    "HISTORY type={} chunk={:?} progress={:?} conversations={:?}",
                    h.sync_type(), h.chunk_order(), h.progress(), h.get().map(|x| x.conversations.len())
                )),
                Event::MissedCall(c) => say(format!("MISSED_CALL from={}", mask(&c.from))),
                Event::IncomingCall(c) => say(format!("INCOMING_CALL from={} offline={}", mask(&c.from), c.offline)),
                other => say(format!("EVENT {:?}", other.kind())),
            }
        })
        .build()
        .await?;
    let mut handle = bot.spawn();
    tokio::select! {
        _ = &mut handle => say("BOT ENDED".into()),
        _ = tokio::signal::ctrl_c() => { let _ = handle.shutdown().await; say("SHUTDOWN".into()) }
    }
    Ok(())
}
