//! `todos.html`: the to-do list as a page that refreshes itself, for a browser tab or the desktop.

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use rusqlite::Connection;

use crate::db::todos::{self, State, Todo};

/// How long finished to-dos stay in sight.
pub const CLOSED_SHOWN_SECS: i64 = 7 * 86_400;
/// The order of the sections of open to-dos, and their titles.
const SECTIONS: [(&str, &str); 3] = [
    ("reminder", "Reminders"),
    ("everyday", "Everyday"),
    ("ESN", "ESN"),
];

const STYLE: &str = "
:root { color-scheme: dark; }
body { background: #000; color: #e3e9e5; font: 17px/1.45 'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif; margin: 0; }
main { max-width: 52rem; margin: 0 auto; padding: 2.5rem 1.5rem 3rem; }
header { display: flex; align-items: baseline; justify-content: space-between; gap: 1rem; flex-wrap: wrap;
  border-bottom: 1px solid #12271b; padding-bottom: 1rem; }
h1 { font: 600 2.25rem Bahnschrift, 'Segoe UI Variable Display', sans-serif; margin: 0; }
.summary { color: #84948a; }
h2 { font: 600 1.05rem Bahnschrift, 'Segoe UI', sans-serif; color: #35a266; margin: 2rem 0 .6rem; }
ul { list-style: none; margin: 0; padding: 0; display: grid; gap: .5rem; }
li { background: #0a1610; border: 1px solid #12271b; border-left: 4px solid #17703c; border-radius: 10px;
  padding: .8rem 1rem; display: grid; grid-template-columns: 1fr auto; gap: .15rem 1rem; }
.what { font-size: 1.1rem; overflow-wrap: anywhere; }
.status { align-self: start; font-size: .8rem; font-weight: 600; padding: .15rem .6rem; border-radius: 999px;
  background: #0b2818; color: #6fd39b; white-space: nowrap; }
.meta { grid-column: 1 / -1; color: #84948a; font-size: .875rem; display: flex; flex-wrap: wrap; gap: .25rem 1.1rem; }
.overdue { color: #ff9b92; font-weight: 600; }
.evidence { grid-column: 1 / -1; color: #b7c4bb; font-style: italic; font-size: .9rem; }
li.probably { border-left-color: #d8a93b; }
li.probably .status { background: #2b2208; color: #f0c766; }
li.closed { opacity: .6; border-left-color: #2a3a30; }
li.closed .what { text-decoration: line-through; text-decoration-color: #84948a; }
li.closed .status { background: #141c17; color: #9aa89f; }
.empty { color: #84948a; font-size: 1.1rem; margin-top: 2rem; }
footer { color: #5d6b62; font-size: .85rem; margin-top: 3rem; }
";

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `Mon 15 Dec 10:00`, or `Mon 15 Dec` without a time; as written when it is neither.
pub fn due(due: &str) -> String {
    if let Ok(at) = NaiveDateTime::parse_from_str(due, "%Y-%m-%dT%H:%M") {
        return at.format("%a %-d %b %H:%M").to_string();
    }
    match NaiveDate::parse_from_str(due, "%Y-%m-%d") {
        Ok(day) => day.format("%a %-d %b").to_string(),
        Err(_) => due.to_string(),
    }
}

/// Whether a due time has passed: a day without a time, once that day is over.
pub fn overdue(due: &str, now: i64) -> bool {
    let Some(now) = DateTime::from_timestamp(now, 0).map(|n| n.with_timezone(&Local).naive_local())
    else {
        return false;
    };
    if let Ok(at) = NaiveDateTime::parse_from_str(due, "%Y-%m-%dT%H:%M") {
        return at < now;
    }
    NaiveDate::parse_from_str(due, "%Y-%m-%d").is_ok_and(|day| day < now.date())
}

fn at(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|at| {
            at.with_timezone(&Local)
                .format("%a %-d %b %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn status(state: State) -> &'static str {
    match state {
        State::Open => "Open",
        State::ProbablyDone => "Probably done",
        State::Done => "Done",
        State::Dismissed => "Dismissed",
    }
}

fn item(t: &Todo, now: i64) -> String {
    let class = match t.state {
        State::Open => "",
        State::ProbablyDone => r#" class="probably""#,
        State::Done | State::Dismissed => r#" class="closed""#,
    };
    let mut meta = Vec::new();
    if let Some(when) = &t.due {
        let late = matches!(t.state, State::Open | State::ProbablyDone) && overdue(when, now);
        meta.push(match late {
            true => format!(
                r#"<span class="overdue">Overdue: {}</span>"#,
                escape(&due(when))
            ),
            false => format!("<span>Due {}</span>", escape(&due(when))),
        });
    }
    meta.push(format!("<span>Added {}</span>", at(t.created)));
    match t.state {
        State::Done => meta.push(format!("<span>Done {}</span>", at(t.changed))),
        State::Dismissed => meta.push(format!("<span>Dismissed {}</span>", at(t.changed))),
        _ => {}
    }
    let mut li = format!(
        r#"<li{class}><span class="what">{}</span><span class="status">{}</span><div class="meta">{}</div>"#,
        escape(&t.text),
        status(t.state),
        meta.join("")
    );
    if t.state == State::ProbablyDone {
        let evidence = t.evidence.as_deref().unwrap_or_default();
        li += &format!(
            r#"<div class="evidence">Probably done: {}</div>"#,
            escape(evidence)
        );
    }
    li + "</li>"
}

fn section(title: &str, items: &[&Todo], now: i64) -> String {
    if items.is_empty() {
        return String::new();
    }
    let items: Vec<String> = items.iter().map(|t| item(t, now)).collect();
    format!("<h2>{title}</h2>\n<ul>\n{}\n</ul>\n", items.join("\n"))
}

pub fn render(todos: &[Todo], now: i64) -> String {
    let open = |t: &&Todo| t.state == State::Open;
    let probably: Vec<&Todo> = todos
        .iter()
        .filter(|t| t.state == State::ProbablyDone)
        .collect();
    let mut body = section("Check these", &probably, now);
    for (category, title) in SECTIONS {
        let items: Vec<&Todo> = todos
            .iter()
            .filter(open)
            .filter(|t| t.category == category)
            .collect();
        body += &section(title, &items, now);
    }
    let others: Vec<&Todo> = todos
        .iter()
        .filter(open)
        .filter(|t| !SECTIONS.iter().any(|(c, _)| *c == t.category))
        .collect();
    body += &section("Other", &others, now);
    let mut closed: Vec<&Todo> = todos
        .iter()
        .filter(|t| matches!(t.state, State::Done | State::Dismissed))
        .collect();
    closed.sort_by_key(|t| std::cmp::Reverse(t.changed));
    body += &section("Done lately", &closed, now);
    let count = todos.iter().filter(open).count();
    if count + probably.len() == 0 {
        body += r#"<p class="empty">Nothing to do.</p>"#;
    }
    let mut summary = format!("{count} open");
    if !probably.is_empty() {
        summary += &format!(", {} to check", probably.len());
    }
    let updated = DateTime::from_timestamp(now, 0)
        .map(|at| at.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default();
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="refresh" content="30">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>To-dos ({count})</title>
<style>{STYLE}</style>
</head>
<body>
<main>
<header><h1>To-dos</h1><span class="summary">{summary}</span></header>
{body}<footer>Updated {updated}. Tick to-dos off in FrigoChat.</footer>
</main>
</body>
</html>
"#
    )
}

/// Writes the page whole: to a file next to it first, then in its place.
pub fn write(conn: &Connection, path: &Path) -> Result<()> {
    let now = crate::unix_now();
    let page = render(&todos::shown(conn, now - CLOSED_SHOWN_SECS)?, now);
    let temporary = path.with_extension("html.tmp");
    std::fs::write(&temporary, page)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::todos::{State, Todo};

    fn todo(
        id: i64,
        text: &str,
        category: &str,
        due: Option<&str>,
        state: State,
        evidence: Option<&str>,
    ) -> Todo {
        Todo {
            id,
            uid: format!("{id:016x}"),
            text: text.into(),
            category: category.into(),
            due: due.map(Into::into),
            state,
            evidence: evidence.map(Into::into),
            created: 1_797_260_000,
            changed: 1_797_268_000,
            reminded: None,
        }
    }

    #[test]
    fn text_is_escaped() {
        let page = render(
            &[todo(
                1,
                "<script>&\"x\"",
                "everyday",
                None,
                State::Open,
                None,
            )],
            0,
        );
        assert!(page.contains("&lt;script&gt;&amp;&quot;x&quot;"), "{page}");
        assert!(!page.contains("<script>"));
    }

    #[test]
    fn grouped_by_category_with_probably_done_marked() {
        let page = render(
            &[
                todo(1, "party", "ESN", None, State::Open, None),
                todo(
                    2,
                    "milk",
                    "everyday",
                    Some("2026-12-15T10:00"),
                    State::ProbablyDone,
                    Some("Anna got it"),
                ),
                todo(3, "call", "reminder", Some("2026-12-16"), State::Open, None),
            ],
            0,
        );
        let (reminder, everyday, esn) = (
            page.find("call").unwrap(),
            page.find("milk").unwrap(),
            page.find("party").unwrap(),
        );
        assert!(
            everyday < reminder && reminder < esn,
            "probably done first, then by category: {page}"
        );
        assert!(page.contains("Tue 15 Dec 10:00"), "{page}");
        assert!(page.contains("Wed 16 Dec"), "{page}");
        assert!(
            page.contains(r#"class="probably""#) && page.contains("Anna got it"),
            "{page}"
        );
    }

    #[test]
    fn closed_ones_show_their_status_and_time() {
        let page = render(
            &[todo(1, "milk", "everyday", None, State::Done, None)],
            1_797_270_000,
        );
        assert!(
            page.contains(r#"class="closed""#) && page.contains("Done"),
            "{page}"
        );
        let finished = DateTime::from_timestamp(1_797_268_000, 0)
            .unwrap()
            .with_timezone(&Local);
        assert!(
            page.contains(&finished.format("%H:%M").to_string()),
            "{page}"
        );
    }

    #[test]
    fn overdue_is_marked() {
        let page = render(
            &[todo(
                1,
                "call",
                "reminder",
                Some("2026-12-14T10:00"),
                State::Open,
                None,
            )],
            1_797_300_000,
        );
        assert!(page.contains("overdue"), "{page}");
    }

    #[test]
    fn refreshes_every_30_seconds() {
        let page = render(&[], 0);
        assert!(page.contains(r#"<meta http-equiv="refresh" content="30">"#));
        assert!(page.contains("Tick to-dos off in FrigoChat."));
    }

    #[test]
    fn written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db")).unwrap();
        let path = dir.path().join("todos.html");
        write(&conn, &path).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("Nothing to do")
        );
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            4,
            "no temporary file left"
        );
    }
}
