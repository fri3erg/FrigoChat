//! Polls: what they ask, and the votes, which only the poll's secret can read.

use frigo_core::model::MessageKind;
use whatsapp_rust::prelude::MessageExt;
use whatsapp_rust::wacore::poll::{
    PollVoteAddressing, PollVoteCiphertext, compute_option_hash, decrypt_poll_vote_with_fallback,
};
use whatsapp_rust::waproto::whatsapp as wa;

/// The question, the options and whether several may be chosen.
pub fn poll(msg: &wa::Message) -> Option<MessageKind> {
    let m = msg.get_base_message();
    let poll = [
        &m.poll_creation_message,
        &m.poll_creation_message_v2,
        &m.poll_creation_message_v3,
    ]
    .into_iter()
    .find_map(|p| p.as_option())?;
    Some(MessageKind::Poll {
        question: poll.name.clone().unwrap_or_default(),
        options: (poll.options.iter())
            .filter_map(|o| o.option_name.clone())
            .collect(),
        // 0 means "as many as you like".
        multiple: poll.selectable_options_count != Some(1),
    })
}

/// The secret that encrypts the votes. It may sit on a wrapper around the poll.
pub fn secret(msg: &wa::Message) -> Option<Vec<u8>> {
    let on = |m: &wa::Message| m.message_context_info.as_option()?.message_secret.clone();
    on(msg)
        .or_else(|| on(msg.get_base_message()))
        .map(Into::into)
}

/// The poll as it is kept, with its secret, so that votes can be read later.
pub fn kept(msg: &wa::Message) -> wa::Message {
    let mut kept = msg.get_base_message().clone();
    if let Some(secret) = secret(msg) {
        kept.message_context_info
            .get_or_insert_default()
            .message_secret = Some(secret.into());
    }
    kept
}

/// A vote in a poll, still encrypted.
pub struct Vote {
    pub poll_id: String,
    pub payload: Vec<u8>,
    pub iv: Vec<u8>,
}

pub fn vote(msg: &wa::Message) -> Option<Vote> {
    let update = msg.get_base_message().poll_update_message.as_option()?;
    let encrypted = update.vote.as_option()?;
    Some(Vote {
        poll_id: update.poll_creation_message_key.as_option()?.id.clone()?,
        payload: encrypted.enc_payload.clone()?.into(),
        iv: encrypted.enc_iv.clone()?.into(),
    })
}

/// Who created the poll and who voted, as WhatsApp addressed them. The other kind of address of each is tried too:
/// people may vote under one while the poll is known under the other.
pub struct Addresses<'a> {
    pub creator: &'a str,
    pub voter: &'a str,
    pub other_creator: Option<&'a str>,
    pub other_voter: Option<&'a str>,
}

/// The options chosen, by name. `None` if the vote can't be read.
pub fn read_vote(
    vote: &Vote,
    poll: &wa::Message,
    options: &[String],
    who: &Addresses<'_>,
) -> Option<Vec<String>> {
    let secret = secret(poll)?;
    let primary = PollVoteAddressing {
        poll_creator_jid: who.creator,
        voter_jid: who.voter,
    };
    let fallback = PollVoteAddressing {
        poll_creator_jid: who.other_creator.unwrap_or(who.creator),
        voter_jid: who.other_voter.unwrap_or(who.voter),
    };
    let ciphertext = PollVoteCiphertext {
        enc_payload: &vote.payload,
        enc_iv: &vote.iv,
    };
    let hashes = decrypt_poll_vote_with_fallback(
        ciphertext,
        &secret,
        &vote.poll_id,
        primary,
        Some(fallback),
    )
    .ok()?;
    let chosen = options.iter().filter(|option| {
        let hash = compute_option_hash(option);
        hashes.iter().any(|h| h[..] == hash[..])
    });
    Some(chosen.cloned().collect())
}

#[cfg(test)]
mod tests {
    use whatsapp_rust::wacore::poll::encrypt_poll_vote_with_secret;

    use super::*;

    const SECRET: [u8; 32] = [7; 32];

    fn poll_message(count: u32) -> wa::Message {
        let mut m = wa::Message::default();
        let p = m.poll_creation_message_v3.get_or_insert_default();
        p.name = Some("Dinner?".into());
        p.selectable_options_count = Some(count);
        for name in ["Pizza", "Sushi"] {
            let mut option = wa::message::poll_creation_message::Option::default();
            option.option_name = Some(name.into());
            p.options.push(option);
        }
        m.message_context_info
            .get_or_insert_default()
            .message_secret = Some(SECRET.to_vec().into());
        m
    }

    #[test]
    fn a_poll_is_converted() {
        let kind = MessageKind::Poll {
            question: "Dinner?".into(),
            options: vec!["Pizza".into(), "Sushi".into()],
            multiple: false,
        };
        assert_eq!(poll(&poll_message(1)), Some(kind));
        let several = poll(&poll_message(0));
        assert!(matches!(
            several,
            Some(MessageKind::Poll { multiple: true, .. })
        ));
        assert_eq!(secret(&kept(&poll_message(1))), Some(SECRET.to_vec()));
        assert_eq!(poll(&wa::Message::default()), None);
    }

    #[test]
    fn a_vote_is_read_with_the_polls_secret() {
        let (creator, voter) = ("111@s.whatsapp.net", "222@lid");
        let chosen = [compute_option_hash("Sushi").to_vec()];
        let (payload, iv) =
            encrypt_poll_vote_with_secret(&chosen, &SECRET, "POLL", creator, voter).unwrap();
        let vote = Vote {
            poll_id: "POLL".into(),
            payload,
            iv: iv.to_vec(),
        };
        let options = ["Pizza".to_string(), "Sushi".into()];
        let who = |creator, voter| Addresses {
            creator,
            voter,
            other_creator: None,
            other_voter: None,
        };
        let read = read_vote(&vote, &poll_message(1), &options, &who(creator, voter));
        assert_eq!(read, Some(vec!["Sushi".to_string()]));
        // Known under the other address.
        let other = Addresses {
            other_voter: Some(voter),
            ..who(creator, "333@s.whatsapp.net")
        };
        assert!(read_vote(&vote, &poll_message(1), &options, &other).is_some());
        let wrong = read_vote(&vote, &poll_message(1), &options, &who(creator, "999@lid"));
        assert_eq!(wrong, None);
        assert_eq!(
            read_vote(
                &vote,
                &wa::Message::default(),
                &options,
                &who(creator, voter)
            ),
            None
        );
    }
}
