//! How the user's PCs tell each other about their to-dos, as messages in a group with only the user.

use serde::{Deserialize, Serialize};

pub use crate::db::todos::Record;

/// Where the group's address is kept, once known. FrigoChat hides that group.
pub const GROUP_KEY: &str = "todo_sync.group";
/// The name of the group, which the other PC finds it by.
pub const GROUP_NAME: &str = "FrigoChat sync";
/// The first line of every message: what it is, for the user who opens the group on their phone.
pub const HEADER: &str = "ðŸ”„ FrigoChat to-dos";
/// To-dos in one message.
pub const PER_MESSAGE: usize = 20;
const VERSION: u32 = 1;

#[derive(Debug, PartialEq)]
pub enum Payload {
    /// To-dos as they are now on the PC that sent them.
    Todos(Vec<Record>),
    /// The PC that sent it wants every to-do again.
    Resend,
}

#[derive(Serialize, Deserialize)]
struct Body {
    v: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    todos: Vec<Record>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    resend: bool,
}

fn text(body: &Body) -> String {
    format!(
        "{HEADER}\n{}",
        serde_json::to_string(body).expect("to-dos turn into JSON")
    )
}

/// The messages that carry these to-dos.
pub fn encode(records: &[Record]) -> Vec<String> {
    records
        .chunks(PER_MESSAGE)
        .map(|chunk| {
            text(&Body {
                v: VERSION,
                todos: chunk.to_vec(),
                resend: false,
            })
        })
        .collect()
}

/// The message that asks for every to-do again.
pub fn resend() -> String {
    text(&Body {
        v: VERSION,
        todos: Vec::new(),
        resend: true,
    })
}

/// Longest text a shared to-do may have.
const MOST_CHARS: usize = 2_000;
/// How far ahead of this PC's clock a change may be: more, and it would win over every later change.
const AHEAD_SECS: i64 = 86_400;

/// Whether a to-do from the other PC looks like one FrigoChat makes.
pub fn in_shape(r: &Record, now: i64) -> bool {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let day = |d: &str| {
        d.len() == 10 && d.split('-').map(str::len).eq([4, 2, 2]) && digits(&d.replace('-', ""))
    };
    let due = r
        .due
        .as_deref()
        .is_none_or(|due| match due.split_once('T') {
            Some((d, t)) => {
                day(d)
                    && t.len() == 5
                    && t.split(':').map(str::len).eq([2, 2])
                    && digits(&t.replace(':', ""))
            }
            None => day(due),
        });
    let short = |s: &str| s.chars().count() <= MOST_CHARS;
    r.uid.len() == 16
        && r.uid.bytes().all(|b| b.is_ascii_hexdigit())
        && !r.text.trim().is_empty()
        && short(&r.text)
        && short(r.evidence.as_deref().unwrap_or_default())
        && r.category.chars().count() <= 40
        && crate::db::todos::State::parse(&r.state).is_ok()
        && due
        && r.created <= now + AHEAD_SECS
        && r.changed <= now + AHEAD_SECS
}

/// What a message of the group says; `None` for anything else.
pub fn decode(text: &str) -> Option<Payload> {
    let json = text.strip_prefix(HEADER)?.trim_start();
    let body: Body = serde_json::from_str(json).ok()?;
    if body.v != VERSION {
        return None;
    }
    Some(match body.resend {
        true => Payload::Resend,
        false => Payload::Todos(body.todos),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(uid: &str) -> Record {
        Record {
            uid: uid.into(),
            text: "buy milk".into(),
            category: "everyday".into(),
            due: Some("2026-12-17".into()),
            state: "open".into(),
            evidence: None,
            source_chat: "me@s.whatsapp.net".into(),
            source_id: "m1".into(),
            created: 1,
            changed: 2,
        }
    }

    #[test]
    fn to_dos_go_in_messages_of_at_most_twenty() {
        let records: Vec<_> = (0..45).map(|i| record(&format!("{i:016x}"))).collect();
        let texts = encode(&records);
        assert_eq!(texts.len(), 3);
        assert!(texts.iter().all(|t| t.starts_with(HEADER)));
        let back: Vec<Record> = texts
            .iter()
            .flat_map(|t| match decode(t) {
                Some(Payload::Todos(r)) => r,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(back, records);
    }

    #[test]
    fn a_resend_is_understood_and_other_text_is_not() {
        assert_eq!(decode(&resend()), Some(Payload::Resend));
        for text in [
            "hello",
            "ðŸ”„ FrigoChat to-dos\nnot json",
            "{\"v\":1,\"resend\":true}",
        ] {
            assert_eq!(decode(text), None, "{text}");
        }
    }
}
