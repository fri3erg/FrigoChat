//! A guard in front of the calendar tools a request may use: an event goes only into the user's own calendar, with
//! nobody invited, and a request deletes only the events requests added. Claude Code runs it before those calls and after
//! an event is added, as `frigochat.exe calendar-guard`, with the call on its input.

use std::io::Write;
use std::path::Path;

/// The argument that runs the guard.
pub const GUARD: &str = "calendar-guard";

pub const CREATE: &str = "mcp__claude_ai_Google_Calendar__create_event";
pub const DELETE: &str = "mcp__claude_ai_Google_Calendar__delete_event";

/// Whether Claude may make this call; after an event is added, notes its id in `made`, one a line. `Err` says why not,
/// and Claude reads it.
pub fn guard(call: &str, made: &Path) -> Result<(), String> {
    let call: serde_json::Value =
        serde_json::from_str(call).map_err(|_| "the call could not be read".to_string())?;
    let name = call["tool_name"]
        .as_str()
        .ok_or("the call could not be read")?;
    let after = call["hook_event_name"].as_str() == Some("PostToolUse");
    match name {
        CREATE if after => note(&call["tool_response"], made),
        CREATE => creatable(&call["tool_input"]),
        DELETE => deletable(&call["tool_input"], made),
        _ => Ok(()),
    }
}

/// The calendar a request uses: the user's own.
fn own_calendar(input: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    match input.get("calendarId") {
        None => Ok(()),
        Some(id) if id.as_str() == Some("primary") => Ok(()),
        Some(_) => Err("Only the user's own calendar: leave calendarId out.".into()),
    }
}

fn creatable(input: &serde_json::Value) -> Result<(), String> {
    let input = input.as_object().ok_or("the call could not be read")?;
    own_calendar(input)?;
    for (key, value) in input {
        match key.as_str() {
            "attendees" | "attendeeEmails" | "guestPermissions" => {
                return Err("No guests: an event from a request goes only into the user's own calendar. Add it \
                            without guests and tell the user to invite people themselves."
                    .into());
            }
            "eventType"
                if !matches!(value.as_str(), Some("DEFAULT" | "EVENT_TYPE_UNSPECIFIED")) =>
            {
                return Err("Only ordinary events.".into());
            }
            "visibility" if !matches!(value.as_str(), Some("default" | "private")) => {
                return Err("Not public: leave visibility out.".into());
            }
            "summary"
            | "startTime"
            | "endTime"
            | "allDay"
            | "location"
            | "description"
            | "timeZone"
            | "colorId"
            | "availability"
            | "useDefaultReminders"
            | "overrideReminders"
            | "recurrenceData"
            | "calendarId"
            | "eventType"
            | "visibility"
            | "notificationLevel" => {}
            other => {
                return Err(format!(
                    "{other} can't be set from a request: leave it out."
                ));
            }
        }
    }
    Ok(())
}

/// Notes the id of an added event. Google's answer comes as JSON, in a string or not.
fn note(response: &serde_json::Value, made: &Path) -> Result<(), String> {
    let event = match response {
        serde_json::Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
        other => other.clone(),
    };
    let Some(id) = event["id"]
        .as_str()
        .filter(|id| !id.is_empty() && !id.contains(['\n', '\r']))
    else {
        return Ok(());
    };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(made)
        .map_err(|e| format!("could not note the event: {e}"))?;
    writeln!(file, "{id}").map_err(|e| format!("could not note the event: {e}"))
}

fn deletable(input: &serde_json::Value, made: &Path) -> Result<(), String> {
    let input = input.as_object().ok_or("the call could not be read")?;
    own_calendar(input)?;
    for (key, value) in input {
        match key.as_str() {
            "eventId" | "calendarId" => {}
            "notificationLevel" if value.as_str() == Some("NONE") => {}
            "notificationLevel" => return Err("Tell nobody: set notificationLevel to NONE.".into()),
            other => {
                return Err(format!(
                    "{other} can't be set from a request: leave it out."
                ));
            }
        }
    }
    let id = input
        .get("eventId")
        .and_then(|id| id.as_str())
        .unwrap_or_default();
    let noted = std::fs::read_to_string(made).unwrap_or_default();
    if id.is_empty() || !noted.lines().any(|line| line == id) {
        return Err("A request can delete only events requests added. Tell the user to delete this one themselves."
            .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(input: &str) -> String {
        format!(r#"{{"hook_event_name":"PreToolUse","tool_name":"{CREATE}","tool_input":{input}}}"#)
    }

    fn made() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("events.txt");
        (dir, file)
    }

    /// Google's answer to an added event, as Claude Code passes it on: JSON in a string.
    fn added(id: &str) -> String {
        let response = serde_json::json!({ "id": id, "status": "confirmed" }).to_string();
        serde_json::json!({ "hook_event_name": "PostToolUse", "tool_name": CREATE,
            "tool_input": { "summary": "a" }, "tool_response": response })
        .to_string()
    }

    fn delete(id: &str, calendar: Option<&str>) -> String {
        let mut input = serde_json::json!({ "eventId": id, "notificationLevel": "NONE" });
        if let Some(calendar) = calendar {
            input["calendarId"] = calendar.into();
        }
        serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": DELETE, "tool_input": input }).to_string()
    }

    #[test]
    fn only_events_a_request_added_can_be_deleted() {
        let (_dir, file) = made();
        assert!(
            guard(&delete("abc", None), &file).is_err(),
            "nothing added yet"
        );
        assert_eq!(guard(&added("abc"), &file), Ok(()));
        assert_eq!(guard(&added("def"), &file), Ok(()));
        assert_eq!(guard(&delete("abc", None), &file), Ok(()));
        assert_eq!(guard(&delete("def", Some("primary")), &file), Ok(()));
        let refused = guard(&delete("someone-elses", None), &file).unwrap_err();
        assert!(refused.contains("only events"), "{refused}");
        assert!(guard(&delete("abc", Some("work@example.com")), &file).is_err());
    }

    #[test]
    fn a_delete_tells_nobody_and_sets_nothing_else() {
        let (_dir, file) = made();
        guard(&added("abc"), &file).unwrap();
        let call = |input: serde_json::Value| {
            serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": DELETE, "tool_input": input }).to_string()
        };
        assert_eq!(
            guard(&call(serde_json::json!({ "eventId": "abc" })), &file),
            Ok(())
        );
        // Guests the user added later would get a cancellation by email.
        let loud = call(serde_json::json!({ "eventId": "abc", "notificationLevel": "ALL" }));
        assert!(guard(&loud, &file).is_err());
        let other = call(serde_json::json!({ "eventId": "abc", "sendUpdates": "all" }));
        assert!(guard(&other, &file).is_err());
    }

    #[test]
    fn an_event_in_the_own_calendar_passes() {
        let with_level =
            r#"{"summary":"a","startTime":"x","endTime":"y","notificationLevel":"NONE"}"#;
        assert_eq!(guard(&call(with_level), &made().1), Ok(()));
        let plain = r#"{"summary":"Dentista","startTime":"2030-03-08T10:00:00","endTime":"2030-03-08T11:00:00",
            "location":"Via Roma 1","description":"portare la tessera","allDay":false,"useDefaultReminders":true}"#;
        assert_eq!(guard(&call(plain), &made().1), Ok(()));
        let primary = r#"{"summary":"a","startTime":"2030-03-08T10:00:00","endTime":"2030-03-08T11:00:00",
            "calendarId":"primary"}"#;
        assert_eq!(guard(&call(primary), &made().1), Ok(()));
    }

    #[test]
    fn guests_are_refused() {
        for input in [
            r#"{"summary":"a","startTime":"x","endTime":"y","attendees":[{"email":"someone@example.com"}]}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","attendeeEmails":["someone@example.com"]}"#,
        ] {
            let refused = guard(&call(input), &made().1).unwrap_err();
            assert!(refused.contains("guests"), "{refused}");
        }
    }

    #[test]
    fn other_calendars_and_sharing_are_refused() {
        for input in [
            r#"{"summary":"a","startTime":"x","endTime":"y","calendarId":"team@group.calendar.google.com"}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","visibility":"public"}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","attachments":[{"fileUrl":"https://example.com"}]}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","addGoogleMeetUrl":true}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","eventType":"OUT_OF_OFFICE"}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","somethingNew":1}"#,
        ] {
            assert!(guard(&call(input), &made().1).is_err(), "{input}");
        }
    }

    #[test]
    fn anything_unreadable_is_refused() {
        assert!(guard("not json", &made().1).is_err());
        assert!(guard(r#"{"tool_input":{}}"#, &made().1).is_err());
        assert!(guard(&format!(r#"{{"tool_name":"{CREATE}"}}"#), &made().1).is_err());
    }

    #[test]
    fn the_other_calendar_tools_pass() {
        let list = r#"{"tool_name":"mcp__claude_ai_Google_Calendar__list_events","tool_input":{"calendarId":"x"}}"#;
        assert_eq!(guard(list, &made().1), Ok(()));
    }
}
