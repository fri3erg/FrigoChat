# Task 0 result: use `whatsapp-rust` 0.8.0

**Decision: whatsapp-rust** (no Go sidecar). Run on Windows 11, Rust 1.100.1 MSVC, 9–10 December 2026.

## Checklist

| Check | Result |
| --- | --- |
| Restart connects with no QR | Pass: process force-killed, restarted from the saved session |
| Receive text, contact and group | Pass |
| Send text to own chat | Pass, seen on the phone |
| Download an incoming image and document | Pass: sent from the phone to the own chat, 343,699 and 83,569 bytes |
| Send an image and a PDF to own chat | Pass, both open on the phone |
| Reaction and read-receipt events | Pass |
| Event when a chat is read on the phone | Pass: `Receipt` with `ReadSelf` |
| Voice notes | Pass: `audio_message` with `ptt == Some(true)` |
| Calls | **Not observed live.** The library has `MissedCall` and `IncomingCall` events; call-history events did arrive |

Also seen: after a network loss and laptop sleep (about 13 hours) it reconnected by itself and drained the backlog.

The maintainers list Windows as "unqualified" (they run no Windows tests). Pin the version and re-run this checklist
before upgrading.

## Findings for Task 4

1. **`Event::Connected` did not fire in the session that did the pairing**, although history synced. It fired on the
   restart and on the later reconnect. Cause not known. `OfflineSyncCompleted` fired in all three cases, so treat
   either event as connected. Not tested: sending during a pairing session before `Connected`.
2. **`Event::UndecryptableMessage` happens** (2 in about 185 offline items). Show it as `Unsupported`, and replace the
   row if the real message arrives later under the same id.
3. **Chats are addressed by `@lid`**, not by phone number; `MessageSource::sender_alt` / `recipient_alt` carry the
   phone-number form. History may use either form, so the adapter must settle on one id per chat or chats will
   appear twice.
4. **Several devices send receipts for one message**, and receipt senders carry a device suffix (`:40@lid`).
   Use `Jid::to_non_ad()` before comparing.
5. Assume receipt order is not guaranteed (not tested): an ack must never lower a message's status.
6. History arrives in chunks: `sync_type` 0 (first, 400 conversations), 3 (recent, 7 chunks), also 1, 4 and 5.
   Parsing is lazy through `LazyHistorySync::get()` or `stream()`.
7. `protocol_message` covers edits, deletions and internal sync traffic; it must not become a visible message by default.
8. Event handlers can run concurrently, so events need one ordered queue into the sync engine.

## API used

- Build: `Bot::builder().with_backend(store).on_event(|event, client| ..).build().await?`, then `bot.spawn()`;
  stop with `handle.shutdown().await`. `SqliteStore::open(path)` is the stock store; Task 4 wraps key material.
- QR: `Event::PairingQrCode { code, timeout }`. It rotates about six times, then the bot ends; restart it for a new code.
- Own id: `client.pn()`, `client.lid()`.
- Text: `client.send_text(jid, text)`. Any message: `client.send_message(jid, wa::Message)`. Result has `message_id`.
- Media out: `client.upload(bytes, MediaType::Image, Default::default())`, then `media::image_message`,
  `media::video_message` or `media::document_message`, then `send_message`.
- Media in: `client.download(&image_message, Default::default())`; large files: `download_to_writer`.
- Read: `client.mark_as_read(&chat, sender, &[ids])`; groups need the sender.
- React: `client.send_reaction(&message_ref, emoji)`; an empty emoji removes it.
- Incoming: `Event::Messages(batch)`, each item has `message` and `info` (`source`, `id`, `timestamp`, `push_name`,
  `is_offline`). Unwrap with `MessageExt::get_base_message()`.
