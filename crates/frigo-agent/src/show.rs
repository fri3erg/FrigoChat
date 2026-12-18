//! Chats and messages as text for the assistant.

use chrono::{DateTime, Datelike, Local};
use frigo_core::db::views::MessageView;
use frigo_core::model::{Ack, Chat, MessageKind};
use frigo_core::secrets::hide;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::refs::Refs;

const QUOTED_CHARS: usize = 60;
const NAME_CHARS: usize = 100;

/// Without accents and capitals, so "jose" finds "José".
pub fn plain(text: &str) -> String {
    let letters = text.nfd().filter(|c| !is_combining_mark(*c));
    letters.collect::<String>().to_lowercase()
}

pub fn time(ts: i64) -> String {
    let Some(at) = DateTime::from_timestamp(ts, 0) else {
        return "?".into();
    };
    let at = at.with_timezone(&Local);
    let this_year = at.year() == Local::now().year();
    let pattern = if this_year {
        "%-d %b %H:%M"
    } else {
        "%-d %b %Y %H:%M"
    };
    at.format(pattern).to_string()
}

pub fn chat(chat: &Chat) -> String {
    let kind = if chat.is_group { "group" } else { "person" };
    let mut line = format!(
        "{} | {} | {kind} | last message {}",
        Refs::chat(&chat.jid),
        name(&chat.name),
        time(chat.last_ts)
    );
    if chat.unread > 0 {
        line += &format!(" | {} unread", chat.unread);
    }
    for (is, label) in [
        (chat.pinned, "pinned"),
        (chat.muted, "muted"),
        (chat.archived, "archived"),
        (chat.left, "you left this group"),
    ] {
        if is {
            line += &format!(" | {label}");
        }
    }
    line
}

pub fn message(refs: &Refs, view: &MessageView) -> String {
    let m = &view.message;
    let who = |from_me: bool, sender: &str| match from_me {
        true => "You".to_string(),
        false => name(sender),
    };
    let mut line = format!(
        "{} {} {}",
        refs.message(&m.chat, &m.id),
        time(m.ts),
        who(m.from_me, &view.sender_name)
    );
    if let Some(quoted) = &view.quoted {
        let whole = hide(&quoted.display);
        let mut text: String = whole.chars().take(QUOTED_CHARS).collect();
        if text.len() < whole.len() {
            text.push('…');
        }
        line += &format!(" (re: \"{}\")", one_line(&text));
    }
    line.push(':');
    let written = m.text.as_ref().is_some_and(|t| !t.trim().is_empty());
    let label = match &m.kind {
        MessageKind::Text => None,
        MessageKind::Image => Some("[photo]".to_string()),
        MessageKind::Video => Some("[video]".into()),
        MessageKind::Sticker => Some("[sticker]".into()),
        MessageKind::Document { file_name } => Some(format!("[file: {}]", one_line(file_name))),
        _ => Some(view.display.clone()),
    };
    if written {
        line += &format!(" {}", one_line(&view.display));
    }
    if let Some(label) = label {
        line += &format!(" {label}");
    }
    if m.edited {
        line += " [edited]";
    }
    match m.status {
        Ack::Failed => line += " [not sent]",
        Ack::Pending => line += " [being sent]",
        _ => {}
    }
    line
}

/// The name of a person, group or chat. Others choose many of them, so none may look like another part of the answer.
pub fn name(name: &str) -> String {
    let letters = name.chars().map(|c| match c {
        '"' => '\'',
        '|' => '/',
        c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => ' ',
        c => c,
    });
    letters.take(NAME_CHARS).collect()
}

/// Keeps a message on its line, so that its text can't look like another message. Keys and passwords are hidden.
fn one_line(text: &str) -> String {
    let text = hide(text);
    let lines: Vec<&str> = text
        .split([
            '\n', '\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}',
        ])
        .filter(|l| !l.is_empty())
        .collect();
    lines.join(" ⏎ ")
}
