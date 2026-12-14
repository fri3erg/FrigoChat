//! What a WhatsApp message contains, in the app's own terms.

use frigo_core::model::{MediaRef, MediaState, MessageKind};
use whatsapp_rust::download::Downloadable;
use whatsapp_rust::prelude::MessageExt;
use whatsapp_rust::waproto::whatsapp as wa;

/// Photos and videos to be seen once, on the phone: the sender doesn't want a copy kept anywhere.
/// What WhatsApp itself offers first.
const DEFAULT_PIN_SECS: u32 = 7 * 86_400;
const VIEW_ONCE: &str = "view_once";

/// Anything unknown becomes [`MessageKind::Unsupported`], so it still shows up in the chat.
pub fn to_kind(msg: &wa::Message) -> MessageKind {
    if msg.is_view_once() {
        return MessageKind::Unsupported {
            type_name: VIEW_ONCE.into(),
        };
    }
    if let Some(poll) = crate::polls::poll(msg) {
        return poll;
    }
    let m = msg.get_base_message();
    if image(m).is_some() {
        return MessageKind::Image;
    }
    if video(m).is_some() {
        return MessageKind::Video;
    }
    if sticker(m).is_some() {
        return MessageKind::Sticker;
    }
    if let Some(doc) = m.document_message.as_option() {
        let name = [&doc.file_name, &doc.title]
            .into_iter()
            .flatten()
            .find(|n| !n.is_empty());
        return MessageKind::Document {
            file_name: name.cloned().unwrap_or_else(|| "document".into()),
        };
    }
    if let Some(audio) = m.audio_message.as_option() {
        return match audio.ptt {
            Some(true) => MessageKind::VoiceNote {
                secs: audio.seconds.unwrap_or(0),
            },
            _ => MessageKind::Audio,
        };
    }
    if let Some(call) = m.call_log_messsage.as_option() {
        use wa::message::call_log_message::CallOutcome;
        let missed = matches!(
            call.call_outcome,
            Some(
                CallOutcome::MISSED
                    | CallOutcome::SILENCED_BY_DND
                    | CallOutcome::SILENCED_UNKNOWN_CALLER
            )
        );
        return MessageKind::Call {
            video: call.is_video == Some(true),
            missed,
        };
    }
    if m.text_content().is_some() {
        return MessageKind::Text;
    }
    MessageKind::Unsupported {
        type_name: type_name(m).into(),
    }
}

/// Body, or caption for media.
pub fn text(msg: &wa::Message) -> Option<String> {
    let m = msg.get_base_message();
    let caption = image(m)
        .map(|i| &i.caption)
        .or_else(|| video(m).map(|v| &v.caption))
        .or_else(|| m.document_message.as_option().map(|d| &d.caption));
    match caption {
        Some(caption) => caption.clone().filter(|c| !c.is_empty()),
        None => m.text_content().map(str::to_string),
    }
}

pub fn media(msg: &wa::Message) -> Option<MediaRef> {
    if msg.is_view_once() {
        return None;
    }
    let m = msg.get_base_message();
    if let Some(s) = sticker(m) {
        let mime = s.mimetype.clone().unwrap_or_else(|| "image/webp".into());
        return Some(not_downloaded(mime, s.file_length));
    }
    let found = image(m)
        .map(|i| (&i.mimetype, i.file_length))
        .or_else(|| video(m).map(|v| (&v.mimetype, v.file_length)))
        .or_else(|| {
            m.document_message
                .as_option()
                .map(|d| (&d.mimetype, d.file_length))
        });
    let Some((mime, size)) = found else {
        // Voice notes are Opus; other audio is usually MP3.
        let audio = m.audio_message.as_option()?;
        let guess = if audio.ptt == Some(true) {
            "audio/ogg; codecs=opus"
        } else {
            "audio/mpeg"
        };
        let mime = audio.mimetype.clone().unwrap_or_else(|| guess.into());
        return Some(not_downloaded(mime, audio.file_length));
    };
    Some(not_downloaded(
        mime.clone()
            .unwrap_or_else(|| "application/octet-stream".into()),
        size,
    ))
}

fn not_downloaded(mime: String, size: Option<u64>) -> MediaRef {
    MediaRef {
        mime,
        size: size.unwrap_or(0),
        local_path: None,
        state: MediaState::NotDownloaded,
    }
}

/// The part of the message the library can download.
pub fn downloadable(msg: &wa::Message) -> Option<&dyn Downloadable> {
    if msg.is_view_once() {
        return None;
    }
    let m = msg.get_base_message();
    if let Some(i) = image(m) {
        return Some(i);
    }
    if let Some(v) = video(m) {
        return Some(v);
    }
    if let Some(s) = sticker(m) {
        return Some(s);
    }
    if let Some(a) = m.audio_message.as_option() {
        return Some(a);
    }
    m.document_message
        .as_option()
        .map(|d| d as &dyn Downloadable)
}

/// The sticker of a message, unless its link is missing or has expired.
pub fn available_sticker(msg: &wa::Message, now: i64) -> Option<&wa::message::StickerMessage> {
    let found = sticker(msg.get_base_message())?;
    let path = found.direct_path.as_deref()?;
    let complete = found.media_key.is_some() && found.file_enc_sha256.is_some();
    (complete && !has_expired(path, now)).then_some(found)
}

/// The sticker without the checksum of its picture: WhatsApp often lists one of another version of the file,
/// and the library then refuses it. What arrives is still checked with the key and the encrypted checksum.
/// Only where the sender's word is enough for what the picture is.
pub fn unchecked(sticker: &wa::message::StickerMessage) -> wa::message::StickerMessage {
    let mut sticker = sticker.clone();
    sticker.file_sha256 = None;
    sticker
}

/// Links say until when they work: `oe` is a time in hexadecimal Unix seconds.
fn has_expired(path: &str, now: i64) -> bool {
    path.split(['?', '&'])
        .find_map(|part| part.strip_prefix("oe="))
        .and_then(|hex| i64::from_str_radix(hex, 16).ok())
        .is_some_and(|until| until < now)
}

/// Id of the message this one replies to.
pub fn quoted_id(msg: &wa::Message) -> Option<String> {
    context(msg)?.stanza_id.clone()
}

/// Whether it was passed on from another chat.
pub fn forwarded(msg: &wa::Message) -> bool {
    context(msg).is_some_and(|c| c.is_forwarded == Some(true))
}

fn context(msg: &wa::Message) -> Option<&wa::ContextInfo> {
    let m = msg.get_base_message();
    let context = m
        .extended_text_message
        .as_option()
        .map(|t| &t.context_info)
        .or_else(|| image(m).map(|i| &i.context_info))
        .or_else(|| video(m).map(|v| &v.context_info))
        .or_else(|| m.document_message.as_option().map(|d| &d.context_info))
        .or_else(|| m.audio_message.as_option().map(|a| &a.context_info))
        .or_else(|| m.sticker_message.as_option().map(|s| &s.context_info))?;
    context.as_option()
}

/// What a message does to an earlier one.
#[derive(Debug, PartialEq)]
pub enum Change {
    Edit {
        id: String,
        text: String,
    },
    Delete {
        id: String,
    },
    /// For everybody, for so many seconds; `None` unpins it.
    Pin {
        id: String,
        secs: Option<u32>,
    },
}

pub fn change(msg: &wa::Message) -> Option<Change> {
    use wa::message::protocol_message::Type;
    if let Some(pin) = msg.get_base_message().pin_in_chat_message.as_option() {
        use wa::message::pin_in_chat_message::Type as Pin;
        let id = pin.key.as_option()?.id.clone()?;
        let secs = (msg.message_context_info.as_option())
            .and_then(|c| c.message_add_on_duration_in_secs)
            .unwrap_or(DEFAULT_PIN_SECS);
        return match pin.r#type? {
            Pin::PIN_FOR_ALL => Some(Change::Pin {
                id,
                secs: Some(secs),
            }),
            Pin::UNPIN_FOR_ALL => Some(Change::Pin { id, secs: None }),
            _ => None,
        };
    }
    let protocol = msg.get_base_message().protocol_message.as_option()?;
    let id = protocol.key.as_option()?.id.clone()?;
    match protocol.r#type? {
        Type::REVOKE => Some(Change::Delete { id }),
        Type::MESSAGE_EDIT => {
            let text = text(protocol.edited_message.as_option()?)?;
            Some(Change::Edit { id, text })
        }
        _ => None,
    }
}

/// False for messages that only carry protocol traffic or act on another message.
pub fn is_content(msg: &wa::Message) -> bool {
    let m = msg.get_base_message();
    if !matches!(to_kind(m), MessageKind::Unsupported { .. }) {
        return true;
    }
    let internal = m.protocol_message.is_set()
        || m.reaction_message.is_set()
        || m.enc_reaction_message.is_set()
        || m.keep_in_chat_message.is_set()
        || m.pin_in_chat_message.is_set()
        || m.poll_update_message.is_set()
        || m.enc_event_response_message.is_set()
        || m.secret_encrypted_message.is_set()
        || m.album_message.is_set() // Its pictures arrive as separate messages.
        || m.message_history_bundle.is_set()
        || m.message_history_notice.is_set()
        || m.sticker_sync_rmr_message.is_set();
    if internal {
        return false;
    }
    let mut rest = m.clone();
    rest.sender_key_distribution_message.take();
    rest.fast_ratchet_key_sender_key_distribution_message.take();
    rest.message_context_info.take();
    rest != wa::Message::default()
}

fn image(m: &wa::Message) -> Option<&wa::message::ImageMessage> {
    m.image_message.as_option()
}

fn video(m: &wa::Message) -> Option<&wa::message::VideoMessage> {
    m.video_message
        .as_option()
        .or_else(|| m.ptv_message.as_option())
}

/// Lottie stickers are vector animations that a browser cannot show, so they stay unsupported.
pub fn sticker(m: &wa::Message) -> Option<&wa::message::StickerMessage> {
    m.sticker_message
        .as_option()
        .filter(|s| s.is_lottie != Some(true))
}

fn type_name(m: &wa::Message) -> &'static str {
    if m.sticker_message.is_set() || m.lottie_sticker_message.is_set() {
        "sticker"
    } else if m.location_message.is_set() || m.live_location_message.is_set() {
        "location"
    } else if m.contact_message.is_set() || m.contacts_array_message.is_set() {
        "contact"
    } else if m.poll_creation_message.is_set()
        || m.poll_creation_message_v2.is_set()
        || m.poll_creation_message_v3.is_set()
    {
        "poll"
    } else if m.event_message.is_set() {
        "event"
    } else {
        "unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::prelude::MessageBuilderExt;
    use whatsapp_rust::waproto::protobuf::MessageField;

    fn msg(fill: impl FnOnce(&mut wa::Message)) -> wa::Message {
        let mut m = wa::Message::default();
        fill(&mut m);
        m
    }

    fn audio(ptt: bool) -> wa::Message {
        msg(|m| {
            let a = m.audio_message.get_or_insert_default();
            a.ptt = Some(ptt);
            a.seconds = Some(42);
        })
    }

    #[test]
    fn voice_note_keeps_its_length_and_other_audio_does_not() {
        assert_eq!(to_kind(&audio(true)), MessageKind::VoiceNote { secs: 42 });
        assert_eq!(to_kind(&audio(false)), MessageKind::Audio);
    }

    #[test]
    fn audio_can_be_downloaded() {
        let mut voice = audio(true);
        let a = voice.audio_message.get_or_insert_default();
        a.mimetype = Some("audio/ogg; codecs=opus".into());
        a.file_length = Some(5000);
        let found = media(&voice).unwrap();
        assert_eq!(
            (found.mime.as_str(), found.size),
            ("audio/ogg; codecs=opus", 5000)
        );
        assert!(downloadable(&voice).is_some());
        assert_eq!(
            media(&audio(false)).unwrap().mime,
            "audio/mpeg",
            "a guess when none is given"
        );
    }

    #[test]
    fn missed_video_call() {
        use wa::message::call_log_message::CallOutcome;
        let call = |video, outcome| {
            msg(|m| {
                let c = m.call_log_messsage.get_or_insert_default();
                c.is_video = Some(video);
                c.call_outcome = Some(outcome);
            })
        };
        assert_eq!(
            to_kind(&call(true, CallOutcome::Missed)),
            MessageKind::Call {
                video: true,
                missed: true
            }
        );
        assert_eq!(
            to_kind(&call(false, CallOutcome::Connected)),
            MessageKind::Call {
                video: false,
                missed: false
            }
        );
    }

    #[test]
    fn image_with_caption() {
        let m = msg(|m| {
            let i = m.image_message.get_or_insert_default();
            i.caption = Some("hi".into());
            i.mimetype = Some("image/png".into());
            i.file_length = Some(1234);
        });
        assert_eq!(to_kind(&m), MessageKind::Image);
        assert_eq!(text(&m).as_deref(), Some("hi"));
        let media = media(&m).unwrap();
        assert_eq!(
            (media.mime.as_str(), media.size, media.state),
            ("image/png", 1234, MediaState::NotDownloaded)
        );
        assert!(downloadable(&m).is_some());
    }

    #[test]
    fn document_inside_a_caption_wrapper() {
        let doc = msg(|m| {
            let d = m.document_message.get_or_insert_default();
            d.file_name = Some("a.pdf".into());
            d.caption = Some("read this".into());
        });
        let wrapped = msg(|m| {
            m.document_with_caption_message
                .get_or_insert_default()
                .message = MessageField::some(doc)
        });
        assert_eq!(
            to_kind(&wrapped),
            MessageKind::Document {
                file_name: "a.pdf".into()
            }
        );
        assert_eq!(text(&wrapped).as_deref(), Some("read this"));
    }

    #[test]
    fn plain_text_has_no_media() {
        let m = wa::Message::text("ciao");
        assert_eq!(to_kind(&m), MessageKind::Text);
        assert_eq!(text(&m).as_deref(), Some("ciao"));
        assert_eq!(media(&m), None);
        assert_eq!(quoted_id(&m), None);
    }

    #[test]
    fn reply_points_at_the_quoted_message() {
        let m = msg(|m| {
            let t = m.extended_text_message.get_or_insert_default();
            t.text = Some("yes".into());
            t.context_info.get_or_insert_default().stanza_id = Some("ORIGINAL".into());
        });
        assert_eq!(quoted_id(&m).as_deref(), Some("ORIGINAL"));
    }

    #[test]
    fn unknown_types_are_unsupported_but_still_shown() {
        let sticker = msg(|m| m.sticker_message.get_or_insert_default().is_lottie = Some(true));
        let order = msg(|m| m.order_message.get_or_insert_default().order_id = Some("1".into()));
        assert_eq!(
            to_kind(&sticker),
            MessageKind::Unsupported {
                type_name: "sticker".into()
            }
        );
        assert_eq!(
            to_kind(&order),
            MessageKind::Unsupported {
                type_name: "unknown".into()
            }
        );
        assert!(is_content(&sticker));
        assert!(is_content(&order));
        assert!(is_content(&audio(true)));
    }

    #[test]
    fn stickers_with_an_expired_or_missing_link_are_not_available() {
        let with_path = |path: Option<&str>| {
            let m = msg(|m| {
                let s = m.sticker_message.get_or_insert_default();
                s.media_key = Some(vec![1; 32].into());
                s.file_enc_sha256 = Some(vec![2; 32].into());
                s.file_sha256 = Some(vec![3; 32].into());
                s.direct_path = path.map(Into::into);
            });
            available_sticker(&m, 0x1000).map(unchecked)
        };
        assert!(with_path(None).is_none());
        assert!(with_path(Some("/v/a.enc?ccb=1&oe=FFF&_nc_sid=1")).is_none());
        assert!(with_path(Some("/v/a.enc?ccb=1")).is_some());
        let good = with_path(Some("/v/a.enc?ccb=1&oe=1001")).unwrap();
        assert_eq!(good.file_sha256, None);
        assert!(good.file_enc_sha256.is_some());
    }

    #[test]
    fn sticker_can_be_shown_and_downloaded() {
        let m = msg(|m| m.sticker_message.get_or_insert_default().file_length = Some(9));
        assert_eq!(to_kind(&m), MessageKind::Sticker);
        assert_eq!(media(&m).unwrap().mime, "image/webp");
        assert!(downloadable(&m).is_some() && is_content(&m));
    }

    #[test]
    fn internal_traffic_is_not_shown() {
        let key_only = msg(|m| {
            m.sender_key_distribution_message.get_or_insert_default();
            m.message_context_info.get_or_insert_default();
        });
        let reaction = msg(|m| {
            m.reaction_message.get_or_insert_default();
        });
        let protocol = msg(|m| {
            m.protocol_message.get_or_insert_default();
        });
        for hidden in [key_only, reaction, protocol, wa::Message::default()] {
            assert!(!is_content(&hidden));
        }
        // A group's first message carries the sender's key alongside the text.
        let mut first = wa::Message::text("hi");
        first
            .sender_key_distribution_message
            .get_or_insert_default();
        assert!(is_content(&first));
    }

    #[test]
    fn a_view_once_photo_is_never_shown_or_fetched() {
        let once = msg(|m| {
            let image = m.image_message.get_or_insert_default();
            image.view_once = Some(true);
            image.direct_path = Some("/p".into());
            image.media_key = Some(vec![1].into());
        });
        let wrapped = msg(|m| {
            let inner = m.view_once_message_v2.get_or_insert_default();
            inner
                .message
                .get_or_insert_default()
                .video_message
                .get_or_insert_default();
        });
        for message in [once, wrapped] {
            let kind = MessageKind::Unsupported {
                type_name: "view_once".into(),
            };
            assert_eq!(to_kind(&message), kind);
            assert_eq!(media(&message), None);
            assert!(downloadable(&message).is_none());
            assert!(is_content(&message));
        }
    }
}
