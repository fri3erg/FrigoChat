//! The user's to-dos, kept from their own chat by the check.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::model::Jid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    ProbablyDone,
    Done,
    Dismissed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Open => "open",
            State::ProbablyDone => "probably_done",
            State::Done => "done",
            State::Dismissed => "dismissed",
        }
    }

    pub fn parse(s: &str) -> Result<State> {
        Ok(match s {
            "open" => State::Open,
            "probably_done" => State::ProbablyDone,
            "done" => State::Done,
            "dismissed" => State::Dismissed,
            _ => bail!("unknown to-do state {s:?}"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Todo {
    pub id: i64,
    /// The id the user's PCs share.
    pub uid: String,
    pub text: String,
    pub category: String,
    pub due: Option<String>,
    pub state: State,
    pub evidence: Option<String>,
    pub created: i64,
    /// When it was last changed: for a closed one, when it was closed.
    pub changed: i64,
    /// The due time a reminder was sent for.
    #[serde(skip)]
    pub reminded: Option<String>,
}

pub struct NewTodo<'a> {
    pub text: &'a str,
    pub category: &'a str,
    pub due: Option<&'a str>,
    pub source_chat: &'a Jid,
    pub source_id: &'a str,
}

const COLUMNS: &str = "id, text, category, due, state, evidence, created, changed, reminded, uid";
/// Soonest due first, a day without a time at the end of that day; then those without one, oldest first.
const BY_DUE: &str =
    "due IS NULL, CASE WHEN length(due) = 10 THEN due || 'T23:59' ELSE due END, created, id";

fn todo(r: &Row) -> rusqlite::Result<Todo> {
    let state: String = r.get(4)?;
    Ok(Todo {
        id: r.get(0)?,
        text: r.get(1)?,
        category: r.get(2)?,
        due: r.get(3)?,
        state: State::parse(&state).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, e.into())
        })?,
        evidence: r.get(5)?,
        created: r.get(6)?,
        changed: r.get(7)?,
        reminded: r.get(8)?,
        uid: r.get(9)?,
    })
}

/// Returns the new to-do's id, or `None` when one with the same source and text exists.
pub fn add(conn: &Connection, new: &NewTodo, now: i64) -> Result<Option<i64>> {
    let added = conn
        .prepare_cached(
            "INSERT INTO todos (text, category, due, state, source_chat, source_id, created, changed, uid)
             VALUES (?1, ?2, ?3, 'open', ?4, ?5, ?6, ?6, lower(hex(randomblob(8))))
             ON CONFLICT (source_id, text) DO NOTHING",
        )?
        .execute((new.text, new.category, new.due, &new.source_chat.0, new.source_id, now))?;
    Ok((added == 1).then(|| conn.last_insert_rowid()))
}

/// Changes the fields given; `due: Some(None)` clears the due time.
pub fn update(
    conn: &Connection,
    id: i64,
    text: Option<&str>,
    category: Option<&str>,
    due: Option<Option<&str>>,
    now: i64,
) -> Result<()> {
    conn.execute(
        "UPDATE todos SET text = coalesce(?2, text), category = coalesce(?3, category),
         due = CASE WHEN ?4 THEN ?5 ELSE due END, changed = ?6 WHERE id = ?1",
        (id, text, category, due.is_some(), due.flatten(), now),
    )?;
    Ok(())
}

pub fn set_state(
    conn: &Connection,
    id: i64,
    state: State,
    evidence: Option<&str>,
    now: i64,
) -> Result<()> {
    conn.execute(
        "UPDATE todos SET state = ?2, evidence = ?3, changed = ?4 WHERE id = ?1",
        (id, state.as_str(), evidence, now),
    )?;
    Ok(())
}

/// The open and probably-done to-dos, the ones due soonest first, then the oldest.
pub fn listed(conn: &Connection) -> Result<Vec<Todo>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM todos WHERE state IN ('open', 'probably_done')
             ORDER BY {BY_DUE}"
        ))?
        .query_map([], todo)?
        .collect::<rusqlite::Result<_>>()?)
}

/// The open and probably-done to-dos, and those closed since a time.
pub fn shown(conn: &Connection, since: i64) -> Result<Vec<Todo>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM todos WHERE state IN ('open', 'probably_done') OR changed >= ?1
             ORDER BY {BY_DUE}"
        ))?
        .query_map([since], todo)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Notes that a reminder was sent for this due time. Not a change the user made.
pub fn set_reminded(conn: &Connection, id: i64, due: &str) -> Result<()> {
    conn.execute("UPDATE todos SET reminded = ?2 WHERE id = ?1", (id, due))?;
    Ok(())
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Todo>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM todos WHERE id = ?1"),
            [id],
            todo,
        )
        .optional()?)
}

/// A to-do as the user's PCs tell each other about it: all of it, so the newer one can win.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub uid: String,
    pub text: String,
    pub category: String,
    pub due: Option<String>,
    pub state: String,
    pub evidence: Option<String>,
    pub source_chat: String,
    pub source_id: String,
    pub created: i64,
    pub changed: i64,
}

const RECORD: &str =
    "uid, text, category, due, state, evidence, source_chat, source_id, created, changed";

fn record(r: &Row) -> rusqlite::Result<Record> {
    Ok(Record {
        uid: r.get(0)?,
        text: r.get(1)?,
        category: r.get(2)?,
        due: r.get(3)?,
        state: r.get(4)?,
        evidence: r.get(5)?,
        source_chat: r.get(6)?,
        source_id: r.get(7)?,
        created: r.get(8)?,
        changed: r.get(9)?,
    })
}

/// The to-dos changed here since they were last posted to the other PC, oldest change first.
pub fn unposted(conn: &Connection) -> Result<Vec<Record>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {RECORD} FROM todos WHERE posted IS NULL OR changed > posted ORDER BY changed, id"
        ))?
        .query_map([], record)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Notes that the to-do was posted as it was at `changed`.
pub fn mark_posted(conn: &Connection, uid: &str, changed: i64) -> Result<()> {
    conn.execute(
        "UPDATE todos SET posted = max(coalesce(posted, ?2), ?2) WHERE uid = ?1",
        (uid, changed),
    )?;
    Ok(())
}

/// Takes a to-do from the other PC when it is new here or changed later. Returns whether it did.
pub fn merge(conn: &Connection, r: &Record) -> Result<bool> {
    State::parse(&r.state)?;
    let changed = conn
        .prepare_cached(
            "INSERT INTO todos (uid, text, category, due, state, evidence, source_chat, source_id, created, changed, posted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
             ON CONFLICT (uid) DO UPDATE SET text = excluded.text, category = excluded.category,
                 due = excluded.due, state = excluded.state, evidence = excluded.evidence,
                 changed = excluded.changed, posted = excluded.changed
             WHERE excluded.changed > todos.changed
             ON CONFLICT DO NOTHING",
        )?
        .execute((
            &r.uid, &r.text, &r.category, &r.due, &r.state, &r.evidence, &r.source_chat, &r.source_id,
            r.created, r.changed,
        ))?;
    Ok(changed > 0)
}

/// Every to-do waits to be posted again: the other PC asked for all of them.
pub fn repost_all(conn: &Connection) -> Result<()> {
    conn.execute("UPDATE todos SET posted = NULL", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Jid;

    fn db() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        (dir, conn)
    }

    fn new<'a>(chat: &'a Jid, text: &'a str, due: Option<&'a str>, source: &'a str) -> NewTodo<'a> {
        NewTodo {
            text,
            category: "everyday",
            due,
            source_chat: chat,
            source_id: source,
        }
    }

    #[test]
    fn same_source_and_text_is_added_once() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        assert!(
            add(&conn, &new(&me, "milk", None, "m1"), 10)
                .unwrap()
                .is_some()
        );
        assert_eq!(add(&conn, &new(&me, "milk", None, "m1"), 11).unwrap(), None);
        assert_eq!(listed(&conn).unwrap().len(), 1);
    }

    #[test]
    fn done_and_dismissed_are_not_listed() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        let a = add(&conn, &new(&me, "a", None, "m1"), 10).unwrap().unwrap();
        let b = add(&conn, &new(&me, "b", None, "m2"), 10).unwrap().unwrap();
        set_state(&conn, a, State::Done, None, 11).unwrap();
        set_state(&conn, b, State::Dismissed, None, 11).unwrap();
        assert!(listed(&conn).unwrap().is_empty());
        assert_eq!(get(&conn, a).unwrap().unwrap().state, State::Done);
    }

    #[test]
    fn closed_ones_are_shown_for_a_while() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        let a = add(&conn, &new(&me, "a", None, "m1"), 10).unwrap().unwrap();
        let b = add(&conn, &new(&me, "b", None, "m2"), 10).unwrap().unwrap();
        add(&conn, &new(&me, "c", None, "m3"), 10).unwrap();
        set_state(&conn, a, State::Done, None, 100).unwrap();
        set_state(&conn, b, State::Dismissed, None, 20).unwrap();
        let shown: Vec<_> = shown(&conn, 50)
            .unwrap()
            .into_iter()
            .map(|t| (t.text, t.changed))
            .collect();
        assert_eq!(shown, [("a".to_string(), 100), ("c".to_string(), 10)]);
    }

    #[test]
    fn listed_by_due_then_created() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        add(&conn, &new(&me, "later", None, "m1"), 10).unwrap();
        add(&conn, &new(&me, "soon", Some("2026-12-15T10:00"), "m2"), 20).unwrap();
        let texts: Vec<_> = listed(&conn).unwrap().into_iter().map(|t| t.text).collect();
        assert_eq!(texts, ["soon", "later"]);
    }

    #[test]
    fn a_day_without_a_time_comes_after_that_days_times() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        add(&conn, &new(&me, "by tonight", Some("2026-12-15"), "m1"), 10).unwrap();
        add(
            &conn,
            &new(&me, "at ten", Some("2026-12-15T10:00"), "m2"),
            20,
        )
        .unwrap();
        add(
            &conn,
            &new(&me, "yesterday", Some("2026-12-14T23:00"), "m3"),
            30,
        )
        .unwrap();
        let texts: Vec<_> = listed(&conn).unwrap().into_iter().map(|t| t.text).collect();
        assert_eq!(texts, ["yesterday", "at ten", "by tonight"]);
    }

    #[test]
    fn the_reminded_due_time_is_kept() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        let a = add(&conn, &new(&me, "a", Some("2026-12-15"), "m1"), 10)
            .unwrap()
            .unwrap();
        assert_eq!(get(&conn, a).unwrap().unwrap().reminded, None);
        set_reminded(&conn, a, "2026-12-15").unwrap();
        let t = get(&conn, a).unwrap().unwrap();
        assert_eq!((t.reminded.as_deref(), t.changed), (Some("2026-12-15"), 10));
    }

    #[test]
    fn probably_done_keeps_its_evidence_and_updates_change_fields() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        let a = add(&conn, &new(&me, "a", None, "m1"), 10).unwrap().unwrap();
        update(
            &conn,
            a,
            Some("b"),
            Some("ESN"),
            Some(Some("2026-12-16")),
            11,
        )
        .unwrap();
        set_state(&conn, a, State::ProbablyDone, Some("said so"), 12).unwrap();
        let t = get(&conn, a).unwrap().unwrap();
        assert_eq!(
            (t.text.as_str(), t.category.as_str(), t.due.as_deref()),
            ("b", "ESN", Some("2026-12-16"))
        );
        assert_eq!(
            (t.state, t.evidence.as_deref()),
            (State::ProbablyDone, Some("said so"))
        );
        assert_eq!(listed(&conn).unwrap().len(), 1);
    }
    fn record(uid: &str, text: &str, state: &str, changed: i64) -> Record {
        Record {
            uid: uid.into(),
            text: text.into(),
            category: "everyday".into(),
            due: None,
            state: state.into(),
            evidence: None,
            source_chat: "me@s.whatsapp.net".into(),
            source_id: format!("src-{uid}"),
            created: 5,
            changed,
        }
    }

    #[test]
    fn a_new_to_do_gets_a_shared_id_and_waits_to_be_posted() {
        let (_d, conn) = db();
        let me = Jid("me@s.whatsapp.net".into());
        let a = add(&conn, &new(&me, "a", None, "m1"), 10).unwrap().unwrap();
        let uid = get(&conn, a).unwrap().unwrap().uid;
        assert!(
            uid.len() == 16 && uid.chars().all(|c| c.is_ascii_hexdigit()),
            "{uid}"
        );
        let due: Vec<_> = unposted(&conn)
            .unwrap()
            .into_iter()
            .map(|r| r.uid)
            .collect();
        assert_eq!(due, [uid.clone()]);
        mark_posted(&conn, &uid, 10).unwrap();
        assert!(unposted(&conn).unwrap().is_empty());
        set_state(&conn, a, State::Done, None, 11).unwrap();
        assert_eq!(unposted(&conn).unwrap()[0].state, "done");
    }

    #[test]
    fn a_record_from_the_other_pc_is_taken_when_newer() {
        let (_d, conn) = db();
        assert!(merge(&conn, &record("aa", "milk", "open", 10)).unwrap());
        let listed = listed(&conn).unwrap();
        assert_eq!(
            (listed[0].text.as_str(), listed[0].uid.as_str()),
            ("milk", "aa")
        );
        // What came from there isn't posted back.
        assert!(unposted(&conn).unwrap().is_empty());
        assert!(!merge(&conn, &record("aa", "milk", "done", 9)).unwrap());
        assert!(!merge(&conn, &record("aa", "milk", "open", 10)).unwrap());
        assert!(merge(&conn, &record("aa", "oat milk", "done", 12)).unwrap());
        let t = get(&conn, listed[0].id).unwrap().unwrap();
        assert_eq!(
            (t.text.as_str(), t.state, t.changed),
            ("oat milk", State::Done, 12)
        );
        assert!(merge(&conn, &record("bb", "x", "nonsense", 1)).is_err());
    }

    #[test]
    fn everything_can_be_posted_again() {
        let (_d, conn) = db();
        merge(&conn, &record("aa", "milk", "open", 10)).unwrap();
        repost_all(&conn).unwrap();
        assert_eq!(unposted(&conn).unwrap().len(), 1);
    }
}
