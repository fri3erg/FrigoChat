//! A guard in front of the calendar tool a request may use: an event goes only into the user's own calendar, with
//! nobody invited. Claude Code runs it before each call, as `frigochat.exe calendar-guard`, with the call on its input.

/// The argument that runs the guard.
pub const GUARD: &str = "calendar-guard";

/// The tool the guard looks at.
pub const CREATE: &str = "mcp__claude_ai_Google_Calendar__create_event";

/// Whether Claude may make this call. `Err` says why not, and Claude reads it.
pub fn guard(call: &str) -> Result<(), String> {
    let call: serde_json::Value =
        serde_json::from_str(call).map_err(|_| "the call could not be read".to_string())?;
    match call["tool_name"].as_str() {
        Some(CREATE) => {}
        Some(_) => return Ok(()),
        None => return Err("the call could not be read".into()),
    }
    let input = call["tool_input"]
        .as_object()
        .ok_or("the call could not be read")?;
    for (key, value) in input {
        match key.as_str() {
            "attendees" | "attendeeEmails" | "guestPermissions" => {
                return Err("No guests: an event from a request goes only into the user's own calendar. Add it \
                            without guests and tell the user to invite people themselves."
                    .into());
            }
            "calendarId" if value.as_str() != Some("primary") => {
                return Err("Only the user's own calendar: leave calendarId out.".into());
            }
            "eventType"
                if !matches!(value.as_str(), Some("DEFAULT" | "EVENT_TYPE_UNSPECIFIED")) =>
            {
                return Err("Only ordinary events.".into());
            }
            "visibility"
                if value.as_str() != Some("default") && value.as_str() != Some("private") =>
            {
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
            | "visibility" => {}
            other => {
                return Err(format!(
                    "{other} can't be set from a request: leave it out."
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(input: &str) -> String {
        format!(r#"{{"tool_name":"{CREATE}","tool_input":{input}}}"#)
    }

    #[test]
    fn an_event_in_the_own_calendar_passes() {
        let plain = r#"{"summary":"Dentista","startTime":"2030-03-08T10:00:00","endTime":"2030-03-08T11:00:00",
            "location":"Via Roma 1","description":"portare la tessera","allDay":false,"useDefaultReminders":true}"#;
        assert_eq!(guard(&call(plain)), Ok(()));
        let primary = r#"{"summary":"a","startTime":"2030-03-08T10:00:00","endTime":"2030-03-08T11:00:00",
            "calendarId":"primary"}"#;
        assert_eq!(guard(&call(primary)), Ok(()));
    }

    #[test]
    fn guests_are_refused() {
        for input in [
            r#"{"summary":"a","startTime":"x","endTime":"y","attendees":[{"email":"someone@example.com"}]}"#,
            r#"{"summary":"a","startTime":"x","endTime":"y","attendeeEmails":["someone@example.com"]}"#,
        ] {
            let refused = guard(&call(input)).unwrap_err();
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
            assert!(guard(&call(input)).is_err(), "{input}");
        }
    }

    #[test]
    fn anything_unreadable_is_refused() {
        assert!(guard("not json").is_err());
        assert!(guard(r#"{"tool_input":{}}"#).is_err());
        assert!(guard(&format!(r#"{{"tool_name":"{CREATE}"}}"#)).is_err());
    }

    #[test]
    fn the_other_calendar_tools_pass() {
        let list = r#"{"tool_name":"mcp__claude_ai_Google_Calendar__list_events","tool_input":{"calendarId":"x"}}"#;
        assert_eq!(guard(list), Ok(()));
    }
}
