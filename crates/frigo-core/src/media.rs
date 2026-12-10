//! How files are sent.

use std::path::Path;

use crate::model::MessageKind;

/// What a file is sent as, and its MIME type. Formats WhatsApp cannot show in the chat go as documents.
pub fn outgoing(path: &Path) -> (MessageKind, String) {
    let mime = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    let kind = match mime.as_str() {
        "image/jpeg" | "image/png" => MessageKind::Image,
        "video/mp4" => MessageKind::Video,
        _ => MessageKind::Document {
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        },
    };
    (kind, mime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_formats_whatsapp_can_show_are_sent_as_media() {
        let document = |name: &str| MessageKind::Document {
            file_name: name.into(),
        };
        for (path, kind, mime) in [
            ("a/b.JPG", MessageKind::Image, "image/jpeg"),
            ("b.mp4", MessageKind::Video, "video/mp4"),
            ("c.svg", document("c.svg"), "image/svg+xml"),
            ("d", document("d"), "application/octet-stream"),
        ] {
            assert_eq!(outgoing(Path::new(path)), (kind, mime.to_string()));
        }
    }
}
