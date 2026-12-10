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

/// Whether a file can be opened with a click. Anything else may be a program, whoever sent it.
pub fn opens_directly(path: &Path) -> bool {
    const HARMLESS: &[&str] = &[
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt",
        "csv", "jpg", "jpeg", "png", "gif", "webp", "heic", "bmp", "mp4", "mov", "avi", "mkv",
        "mp3", "m4a", "ogg", "opus", "wav", "zip", "epub", "ics", "vcf",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| HARMLESS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The file type of a pasted image.
pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_harmless_files_open_directly() {
        for name in ["a.pdf", "A.DOCX", "b.jpg", "c.mp4", "d.txt", "e.zip"] {
            assert!(opens_directly(Path::new(name)), "{name}");
        }
        for name in [
            "a.exe",
            "a.pdf.js",
            "b.lnk",
            "c.docm",
            "d.html",
            "e.bat",
            "f",
            "g.unknown",
        ] {
            assert!(!opens_directly(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn pasted_images_are_recognised_by_content() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\n..."), Some("png"));
        assert_eq!(image_extension(b"\xff\xd8\xff\xe0"), Some("jpg"));
        assert_eq!(image_extension(b"MZ"), None);
    }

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
