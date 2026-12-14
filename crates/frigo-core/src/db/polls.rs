//! Votes in polls.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use super::contacts;
use crate::model::Jid;

/// A poll as it stands.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tally {
    /// Each option with the names of those who chose it, in the poll's order.
    pub options: Vec<(String, Vec<String>)>,
    /// What the user chose.
    pub mine: Vec<String>,
}

/// Stores a vote, unless a newer one of the same person is known. No options takes the vote back. Returns whether
/// anything changed.
pub fn vote(
    conn: &Connection,
    chat: &Jid,
    poll: &str,
    voter: &Jid,
    from_me: bool,
    options: &[String],
    ts: i64,
) -> Result<bool> {
    let known: Option<i64> = conn
        .query_row(
            "SELECT ts FROM poll_votes WHERE chat = ?1 AND poll_id = ?2 AND voter = ?3",
            (&chat.0, poll, &voter.0),
            |r| r.get(0),
        )
        .optional()?;
    if known.is_some_and(|known| known > ts) {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM poll_votes WHERE chat = ?1 AND poll_id = ?2 AND voter = ?3",
        (&chat.0, poll, &voter.0),
    )?;
    if !options.is_empty() {
        conn.execute(
            "INSERT INTO poll_votes (chat, poll_id, voter, from_me, options, ts) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (&chat.0, poll, &voter.0, from_me, serde_json::to_string(options)?, ts),
        )?;
    }
    Ok(true)
}

pub fn tally(conn: &Connection, chat: &Jid, poll: &str, options: &[String]) -> Result<Tally> {
    let mut tally = Tally {
        options: options.iter().map(|o| (o.clone(), Vec::new())).collect(),
        mine: Vec::new(),
    };
    let mut votes = conn.prepare_cached(
        "SELECT voter, from_me, options FROM poll_votes WHERE chat = ?1 AND poll_id = ?2 ORDER BY ts",
    )?;
    let rows = votes.query_map((&chat.0, poll), |r| {
        Ok((Jid(r.get(0)?), r.get::<_, bool>(1)?, r.get::<_, String>(2)?))
    })?;
    for row in rows {
        let (voter, from_me, chosen) = row?;
        let chosen: Vec<String> = serde_json::from_str(&chosen).unwrap_or_default();
        let name = if from_me {
            "You".to_string()
        } else {
            contacts::display_name(conn, &voter)?
        };
        for (option, voters) in &mut tally.options {
            if chosen.contains(option) {
                voters.push(name.clone());
            }
        }
        if from_me {
            tally.mine = chosen;
        }
    }
    Ok(tally)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn polls_and_votes_are_counted() {
        let (_dir, conn) = db();
        let (chat, anna, me) = (
            Jid("7@g.us".into()),
            Jid("391@s.whatsapp.net".into()),
            Jid("me".into()),
        );
        let options = ["Pizza".to_string(), "Sushi".into(), "Tacos".into()];
        vote(&conn, &chat, "p", &anna, false, &options[..2], 5).unwrap();
        vote(&conn, &chat, "p", &me, true, &options[1..2], 6).unwrap();
        let tally = tally(&conn, &chat, "p", &options).unwrap();
        let counted: Vec<usize> = tally.options.iter().map(|(_, v)| v.len()).collect();
        assert_eq!(counted, [1, 2, 0]);
        assert_eq!(tally.options[1].1, ["+391", "You"]);
        assert_eq!(tally.mine, ["Sushi"]);
    }

    #[test]
    fn the_newest_vote_counts() {
        let (_dir, conn) = db();
        let (chat, anna) = (Jid("7@g.us".into()), Jid("391@s.whatsapp.net".into()));
        let options = ["A".to_string(), "B".into()];
        vote(&conn, &chat, "p", &anna, false, &options[1..], 9).unwrap();
        assert!(
            !vote(&conn, &chat, "p", &anna, false, &options[..1], 8).unwrap(),
            "an older one"
        );
        let b = || {
            tally(&conn, &chat, "p", &options).unwrap().options[1]
                .1
                .len()
        };
        assert_eq!(b(), 1);
        vote(&conn, &chat, "p", &anna, false, &[], 10).unwrap();
        assert_eq!(b(), 0, "an empty vote takes it back");
    }
}
