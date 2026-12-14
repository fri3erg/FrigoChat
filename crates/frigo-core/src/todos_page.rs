//! `todos.html`: the to-do list as a page that refreshes itself, for a browser tab or the desktop.

use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use rusqlite::Connection;

use crate::db::todos::{self, State, Todo};

/// The order of the sections, and their titles.
const SECTIONS: [(&str, &str); 3] = [
    ("reminder", "Reminders"),
    ("everyday", "Everyday"),
    ("ESN", "ESN"),
];

const STYLE: &str = "
body { background: #000; color: #e8e8e8; font: 16px/1.5 'Segoe UI', system-ui, sans-serif; margin: 0; }
main { max-width: 40rem; margin: 0 auto; padding: 2rem 1.25rem; }
h1 { font-size: 1.5rem; font-weight: 600; margin: 0 0 1.5rem; }
h2 { color: #3fbf6f; font-size: 1rem; font-weight: 600; margin: 1.75rem 0 .5rem; }
ul { list-style: none; margin: 0; padding: 0; }
li { border-left: 3px solid #17703c; padding: .4rem 0 .4rem .75rem; margin: .35rem 0; }
.due { color: #9a9a9a; font-size: .875rem; }
.probably { opacity: .55; border-left-style: dashed; }
.evidence { color: #9a9a9a; font-size: .875rem; font-style: italic; }
footer { color: #6a6a6a; font-size: .8125rem; margin-top: 2.5rem; }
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

fn item(t: &Todo) -> String {
    let probably = t.state == State::ProbablyDone;
    let mut li = format!(
        "<li{}>{}",
        if probably { r#" class="probably""# } else { "" },
        escape(&t.text)
    );
    if let Some(when) = &t.due {
        li += &format!(r#" <span class="due">{}</span>"#, escape(&due(when)));
    }
    if probably {
        let evidence = t.evidence.as_deref().unwrap_or_default();
        li += &format!(
            r#"<div class="evidence">Probably done: {}</div>"#,
            escape(evidence)
        );
    }
    li + "</li>"
}

pub fn render(todos: &[Todo], now: i64) -> String {
    let mut body = String::new();
    for (category, title) in SECTIONS {
        let items: Vec<String> = todos
            .iter()
            .filter(|t| t.category == category)
            .map(item)
            .collect();
        if !items.is_empty() {
            body += &format!("<h2>{title}</h2>\n<ul>\n{}\n</ul>\n", items.join("\n"));
        }
    }
    let others: Vec<String> = todos
        .iter()
        .filter(|t| !SECTIONS.iter().any(|(c, _)| *c == t.category))
        .map(item)
        .collect();
    if !others.is_empty() {
        body += &format!("<h2>Other</h2>\n<ul>\n{}\n</ul>\n", others.join("\n"));
    }
    if todos.is_empty() {
        body += "<p>Nothing to do.</p>\n";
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
<title>To-dos</title>
<style>{STYLE}</style>
</head>
<body>
<main>
<h1>To-dos</h1>
{body}<footer>Updated {updated}. Tick to-dos off in FrigoChat.</footer>
</main>
</body>
</html>
"#
    )
}

/// Writes the page whole: to a file next to it first, then in its place.
pub fn write(conn: &Connection, path: &Path) -> Result<()> {
    let page = render(&todos::listed(conn)?, crate::unix_now());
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
            text: text.into(),
            category: category.into(),
            due: due.map(Into::into),
            state,
            evidence: evidence.map(Into::into),
            created: 1,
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
        assert!(reminder < everyday && everyday < esn, "{page}");
        assert!(page.contains("Tue 15 Dec 10:00"), "{page}");
        assert!(page.contains("Wed 16 Dec"), "{page}");
        assert!(
            page.contains(r#"class="probably""#) && page.contains("Anna got it"),
            "{page}"
        );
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
