//! The text shown for each kind of message, including content that only the phone can open.

use crate::model::MessageKind;

const PREVIEW_CHARS: usize = 80;

pub fn display_text(kind: &MessageKind, text: Option<&str>) -> String {
    let caption_or = |label: &str| match text {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => label.to_string(),
    };
    match kind {
        MessageKind::Text => text.unwrap_or_default().to_string(),
        MessageKind::Image => caption_or("📷 Photo"),
        MessageKind::Video => caption_or("🎬 Video"),
        MessageKind::Sticker => "💟 Sticker".into(),
        MessageKind::Document { file_name } => caption_or(&format!("📄 {file_name}")),
        MessageKind::VoiceNote { secs } => {
            format!(
                "🎤 Voice note ({}:{:02}) — open on phone",
                secs / 60,
                secs % 60
            )
        }
        MessageKind::Audio => "🎵 Audio — open on phone".into(),
        MessageKind::Call { video, missed } => match (video, missed) {
            (false, true) => "📞 Missed voice call — check phone".into(),
            (true, true) => "📞 Missed video call — check phone".into(),
            (false, false) => "📞 Voice call".into(),
            (true, false) => "📞 Video call".into(),
        },
        MessageKind::Deleted => "🚫 Deleted message".into(),
        MessageKind::Poll { question, .. } => format!("📊 {question}"),
        MessageKind::Unsupported { type_name } if type_name == "view_once" => {
            "👁 View-once message — open on phone".into()
        }
        MessageKind::Unsupported { .. } => "Unsupported message — open on phone".into(),
    }
}

/// One line of at most 80 characters, for the chat list.
pub fn preview(kind: &MessageKind, text: Option<&str>) -> String {
    let line = display_text(kind, text)
        .replace("\r\n", " ")
        .replace(['\n', '\r'], " ");
    if line.chars().count() <= PREVIEW_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(PREVIEW_CHARS - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(video: bool, missed: bool) -> MessageKind {
        MessageKind::Call { video, missed }
    }

    #[test]
    fn content_the_app_cannot_open_gets_a_placeholder() {
        let cases = [
            (
                MessageKind::VoiceNote { secs: 42 },
                "🎤 Voice note (0:42) — open on phone",
            ),
            (
                MessageKind::VoiceNote { secs: 125 },
                "🎤 Voice note (2:05) — open on phone",
            ),
            (MessageKind::Audio, "🎵 Audio — open on phone"),
            (call(false, true), "📞 Missed voice call — check phone"),
            (call(true, true), "📞 Missed video call — check phone"),
            (call(false, false), "📞 Voice call"),
            (call(true, false), "📞 Video call"),
            (
                MessageKind::Unsupported {
                    type_name: "poll".into(),
                },
                "Unsupported message — open on phone",
            ),
        ];
        for (kind, expected) in cases {
            assert_eq!(display_text(&kind, None), expected);
        }
    }

    #[test]
    fn media_shows_its_caption_or_a_label() {
        let pdf = MessageKind::Document {
            file_name: "a.pdf".into(),
        };
        assert_eq!(display_text(&MessageKind::Image, Some("hi")), "hi");
        assert_eq!(display_text(&MessageKind::Image, None), "📷 Photo");
        assert_eq!(display_text(&MessageKind::Image, Some("")), "📷 Photo");
        assert_eq!(display_text(&MessageKind::Video, None), "🎬 Video");
        assert_eq!(display_text(&pdf, None), "📄 a.pdf");
        assert_eq!(display_text(&MessageKind::Sticker, None), "💟 Sticker");
    }

    #[test]
    fn text_is_shown_unchanged() {
        assert_eq!(display_text(&MessageKind::Text, Some("a\nb")), "a\nb");
    }

    #[test]
    fn preview_is_one_line_of_at_most_80_characters() {
        // Accented letters: counting bytes instead of characters would cut too early or panic.
        let long = preview(&MessageKind::Text, Some(&"è".repeat(200)));
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));

        let exact = "x".repeat(80);
        assert_eq!(preview(&MessageKind::Text, Some(&exact)), exact);
        assert_eq!(preview(&MessageKind::Text, Some("a\nb\r\nc")), "a b c");
    }
}
