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
