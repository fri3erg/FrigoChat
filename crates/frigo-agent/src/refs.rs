//! Short names for chats and messages. They are made from the address, so one never points to something else later.

use std::collections::HashMap;
use std::sync::Mutex;

use frigo_core::model::Jid;
use sha2::{Digest, Sha256};

/// Remembers the messages shown so far: their addresses can't be worked out from the reference. `None` is one that two
/// messages share. Senders choose the ids of their messages, so somebody could look for such a pair.
#[derive(Default)]
pub struct Refs(Mutex<HashMap<String, Option<Message>>>);

type Message = (Jid, String);

impl Refs {
    pub fn chat(jid: &Jid) -> String {
        format!("c-{}", short(&[jid.0.as_bytes()]))
    }

    pub fn message(&self, chat: &Jid, id: &str) -> String {
        let name = format!("m-{}", short(&[chat.0.as_bytes(), &[0], id.as_bytes()]));
        self.remember(name.clone(), (chat.clone(), id.into()));
        name
    }

    fn remember(&self, name: String, message: Message) {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let one = known.entry(name).or_insert_with(|| Some(message.clone()));
        if one.as_ref() != Some(&message) {
            *one = None;
        }
    }

    pub fn find_message(&self, name: &str) -> Option<(Jid, String)> {
        let known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.get(name).cloned().flatten()
    }
}

/// The first 8 characters of the hash in base 32.
fn short(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    let start = hash.finalize()[..5]
        .iter()
        .fold(0u64, |all, byte| all << 8 | u64::from(*byte));
    let digit = |i: u32| b"abcdefghijklmnopqrstuvwxyz234567"[(start >> (35 - 5 * i) & 31) as usize];
    (0..8).map(|i| digit(i) as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_stay_the_same_and_differ() {
        let jid = |s: &str| Jid(s.into());
        let a = Refs::chat(&jid("391@s.whatsapp.net"));
        assert_eq!(a, Refs::chat(&jid("391@s.whatsapp.net")));
        assert_ne!(a, Refs::chat(&jid("392@s.whatsapp.net")));
        assert_eq!(a.len(), 10);

        let refs = Refs::default();
        let first = refs.message(&jid("a"), "1");
        assert_ne!(first, refs.message(&jid("b"), "1"));
        assert_eq!(refs.find_message(&first), Some((jid("a"), "1".into())));
        assert_eq!(Refs::default().find_message(&first), None);
    }

    #[test]
    fn a_reference_two_messages_share_is_refused() {
        let jid = |s: &str| Jid(s.into());
        let refs = Refs::default();
        let name = refs.message(&jid("a"), "1");
        refs.remember(name.clone(), (jid("a"), "1".into()));
        assert!(refs.find_message(&name).is_some(), "the same one again");
        refs.remember(name.clone(), (jid("b"), "2".into()));
        assert_eq!(refs.find_message(&name), None);
        refs.remember(name.clone(), (jid("a"), "1".into()));
        assert_eq!(refs.find_message(&name), None, "it stays unclear");
    }
}
