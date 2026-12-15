//! Reminders in the own chat when a to-do's due time comes.

use anyhow::Result;
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use frigo_core::db::todos;

use crate::Agent;

/// A reminder more than this late is no use: the PC was off.
const LATE_SECS: i64 = 12 * 3600;

/// When to remind of a due time: at it, or at 9:00 on a day without a time.
fn remind_at(due: &str) -> Option<i64> {
    let at = NaiveDateTime::parse_from_str(due, "%Y-%m-%dT%H:%M")
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(due, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(9, 0, 0)
        })?;
    Some(Local.from_local_datetime(&at).earliest()?.timestamp())
}

/// "18:00" today, "today" for a day, with the day otherwise.
fn due_words(due: &str, now: i64) -> String {
    let today = Local
        .timestamp_opt(now, 0)
        .single()
        .map(|d| d.date_naive().format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    match due.split_once('T') {
        Some((day, time)) if day == today => time.to_string(),
        None if due == today => "today".into(),
        _ => frigo_core::todos_page::due(due),
    }
}

impl Agent {
    /// Reminds, in one message, of the open to-dos whose time has come: once for each due time, and only on the PC
    /// that runs the check. Returns how many.
    pub fn remind(&self, now: i64) -> Result<usize> {
        let settings = self.settings()?;
        if !settings.enabled || !settings.here {
            return Ok(0);
        }
        let Some(own) = self.runtime.own_address() else {
            return Ok(0);
        };
        let open = self.runtime.with_writer(|conn| todos::listed(conn))?;
        let mut due_now = Vec::new();
        for t in open {
            let Some(due) = t.due.clone() else { continue };
            if t.reminded.as_deref() == Some(due.as_str()) {
                continue;
            }
            let Some(at) = remind_at(&due) else { continue };
            if at > now {
                continue;
            }
            // Set after its time, or long gone: noted, without a word.
            let worth = at >= t.changed && now - at <= LATE_SECS;
            self.runtime
                .with_writer(|conn| todos::set_reminded(conn, t.id, &due))?;
            if worth {
                due_now.push((at, t.text, due));
            }
        }
        if due_now.is_empty() {
            return Ok(0);
        }
        due_now.sort();
        let text = match due_now.as_slice() {
            [(_, what, due)] => format!("🤖 Reminder: {what}, due {}", due_words(due, now)),
            many => {
                let lines: Vec<_> = many
                    .iter()
                    .map(|(_, what, due)| format!("• {what}, due {}", due_words(due, now)))
                    .collect();
                format!("🤖 Reminders:\n{}", lines.join("\n"))
            }
        };
        self.say(&own, &text)?;
        self.log_as(
            "check",
            "remind",
            Some(&own),
            format!("{} to-dos", due_now.len()),
            "ok",
        );
        Ok(due_now.len())
    }
}
