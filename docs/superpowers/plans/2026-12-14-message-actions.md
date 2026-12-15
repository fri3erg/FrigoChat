# Message actions — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A right-click menu on messages with Reply, React, Copy, Forward, Pin, Delete for everybody, and polls that
can be created, shown and voted on.

**Architecture:** Each action goes the way sending already goes: window → Tauri command → `Runtime` → `WaClient` →
adapter over `whatsapp-rust` (`revoke_message`, `pin_message`, `prepare_for_forward`, `polls()`). What arrives from
others (pins, polls, votes, the forwarded mark) is converted in `frigo-wa`, stored by `frigo-core` (migration 8) and
shown by the window.

**Tech Stack:** as the app: Rust, `whatsapp-rust` 29ac459, SQLite, Svelte 5.

**Spec:** no separate design. The user asked on 14 December 2026 for "copy message, delete message for everybody,
pin message, create poll, forward … maybe like rightclicking", and accepted this description:

| Action | How |
|---|---|
| Copy | the text, or the picture of a photo |
| Delete for everybody | own messages, with a confirmation, while WhatsApp still allows it |
| Pin | 24 hours, 7 days or 30 days, shown at the top of the chat for everyone |
| Forward | to one or more chats; files go along, marked as forwarded |
| Polls | create one, see the votes, vote on other people's polls |

## Global Constraints

- Ban risk: forwarding goes to at most 5 chats at a time (WhatsApp's own limit), one after the other, 1 second apart.
- Delete for everybody only on the user's own messages, never older than 2 days and 12 hours; WhatsApp decides in
  the end, and its refusal is shown.
- Nothing is done without the user's click; Delete always asks first.
- Votes of others are only shown as counts and names, as WhatsApp does.
- Copy, Forward and Pin are not offered for placeholders that only the phone can open (voice notes, calls, deleted).
- No real names in the repository. Schema changes only by migration 8.

## Review Focus

1. **A poll whose secret is missing** (created before this version, or from history): shown with its options, voting
   says "vote on the phone" instead of failing (Task 5, `a_poll_without_its_key_still_shows`).
2. **A vote changed or taken back** — only the newest vote of each person counts; an empty vote removes it
   (Task 5, `the_newest_vote_counts`).
3. **Forwarding a photo that is not downloaded** — it goes out from WhatsApp's copy, without downloading
   (Task 3, `a_photo_is_forwarded_without_downloading`).
4. **A pin that has run out** — no longer shown, without anybody unpinning it (Task 4, `an_old_pin_is_not_shown`).
5. **Right-click while text is selected** — Copy copies the selection, not the whole message (Task 1, browser check).

---

### Task 1: The menu, Copy

**Files:** `ui/src/lib/{MessageBubble.svelte,ConversationView.svelte,Menu.svelte,copy.ts}`, `ui/src/App.svelte`, `ui/src/demo.ts`

- Right-click on a bubble (and the `⋯` button that appears on hover, for the keyboard) opens the existing `Menu` with:
  Reply, React…, Copy, Forward…, Pin…/Unpin, Delete for everybody…. Items that don't apply are left out.
- Copy: the selected text if there is a selection inside the bubble, else the shown text; for a ready photo, the
  picture as PNG (drawn on a canvas) and the caption as text. A short "Copied" notice.
- [ ] Browser checks first: the menu's items for a text of mine, a photo of somebody else, a voice note; copying text,
  a selection, and a photo (clipboard read back through the page); Esc closes the menu.
- [ ] Implement, `npm run check`, checks pass, commit `feat(ui): menu on messages, copy`.

### Task 2: Delete for everybody

**Files:** `crates/frigo-core/src/{wa.rs,fake.rs}`, `crates/frigo-runtime/src/lib.rs`, `crates/frigo-wa/src/lib.rs`, `src-tauri/src/{commands.rs,main.rs}`, UI

- `WaClient::delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()>`: adapter builds a `MessageRef` from the
  stored source and calls `revoke_message`, waiting for the server's answer like `send`.
- `Runtime::delete_for_everyone(&self, chat: &Jid, id: &str) -> Result<()>`: refuses others' messages and those older
  than `2 * 86400 + 12 * 3600` s (`"too old: WhatsApp no longer lets it be deleted for everybody"`), then applies
  `WaEvent::Deleted` with the user as `by`.
- [ ] Tests: `only_my_recent_messages_can_be_deleted_for_everyone` (other's → error, 3 days old → error, mine → shown
  as deleted, the fake recorded it).
- [ ] UI: the menu item asks "Delete for everybody?" with the text shortened; command `delete_for_everyone`.
- [ ] Commit `feat: delete for everybody`.

### Task 3: Forward

**Files:** as Task 2, plus `crates/frigo-core/src/{model.rs,db/messages.rs,db/v8_actions.sql}`, `crates/frigo-wa/src/{map.rs,convert.rs}`, `ui/src/lib/Forward.svelte`

- Migration 8 adds `forwarded INTEGER NOT NULL DEFAULT 0` to `messages`; `Message.forwarded: bool`
  (`#[serde(default)]`), filled from `context_info.is_forwarded` of incoming messages; the bubble shows "Forwarded".
- `WaClient::forward(&self, chat: &Jid, id: &str, to: &Jid, new_id: &str) -> Result<()>`: the stored payload (or the
  text) through `prepare_for_forward()`, sent with `send` (which already waits for the server).
- `Runtime::forward(&self, chat: &Jid, id: &str, to: &[Jid]) -> Result<Vec<MessageView>>`: at most 5, 1 s apart,
  each stored as the user's own message with `forwarded: true` and the original kind, text and media.
- [ ] Tests: `forwarding_copies_the_message_to_each_chat`, `at_most_five_chats`, `a_photo_is_forwarded_without_downloading`,
  `forwarded_messages_are_marked` (convert).
- [ ] UI: Forward… opens a dialog with the search field and the chat list (recent first), up to 5 ticked, button
  "Forward"; the result is shown like a send.
- [ ] Assistant: tool `forward(message, chats: [c-…])`, counted like a send in the daily limit.
- [ ] Commit `feat: forward messages`.

### Task 4: Pinned messages

**Files:** as Task 3, `ui/src/lib/PinnedBar.svelte`

- Migration 8 also adds to `chats`: `pinned_message TEXT` (id) and `pinned_until INTEGER NOT NULL DEFAULT 0`.
- Incoming `pin_in_chat_message`: `WaEvent::MessagePinned { chat, id: Option<String> /* None = unpinned */, until }`,
  where `until` = its time + the duration of the message (`message_context_info.message_add_on_duration_in_secs`, 7
  days if missing). Only the newest pin per chat is kept, as on phones that show one.
- `WaClient::pin_message(&self, chat: &Jid, id: &str, duration: Option<u32>) -> Result<()>` (`None` unpins);
  durations 86400, 604800, 2592000.
- [ ] Tests: `a_pin_shows_until_it_runs_out`, `an_old_pin_is_not_shown`, `unpinning_removes_it`.
- [ ] UI: a bar under the header, "📌 text", click → goes to the message; menu "Pin…" (24 hours / 7 days / 30 days)
  and "Unpin".
- [ ] Commit `feat: pinned messages`.

### Task 5: Polls

**Files:** as Task 3, `crates/frigo-core/src/db/polls.rs`, `ui/src/lib/{PollView.svelte,NewPoll.svelte}`

- `MessageKind::Poll { question: String, options: Vec<String>, multiple: bool }` from `poll_creation_message`,
  `_v2`, `_v3`. Its payload is kept (encrypted, like media), because it holds the poll's secret.
- Migration 8 adds `poll_votes (chat, poll_id, voter, options TEXT /* JSON */, ts, PRIMARY KEY (chat, poll_id, voter))`.
- The adapter decrypts each incoming `poll_update_message` with `polls().decrypt_vote` (secret and creator from the
  stored poll), maps the option hashes back to names, and emits
  `WaEvent::Voted { chat, poll_id, voter, options: Vec<String>, ts }`. A vote it can't decrypt is logged and dropped.
- `MessageView.poll: Option<PollView { options: Vec<(String, Vec<String> /* voters' names */)>, mine: Vec<String> }>`.
- `WaClient::create_poll(&self, chat, id, question, options, multiple) -> Result<()>` and
  `WaClient::vote(&self, chat, poll_id, options) -> Result<()>`; the runtime stores the own vote at once.
- [ ] Tests: `polls_and_votes_are_counted`, `the_newest_vote_counts`, `an_empty_vote_takes_it_back`,
  `a_poll_without_its_key_still_shows`, `a_poll_is_converted` (convert), `a_vote_is_decrypted_with_the_polls_secret` (adapter,
  with a vote made by `encrypt_poll_vote` of the library).
- [ ] UI: the poll in the bubble (question, options with bars, counts and who voted on hover, click to vote; tick
  boxes when several may be chosen); a "Poll" item behind the paperclip: question, 2 to 12 options, "Allow several
  answers".
- [ ] Assistant: tool `create_poll(chat, question, options, multiple)`.
- [ ] Commit `feat: polls`.

### Task 6: Install and check

- [x] Whole suite once; build and install with `.superpowers/release.sh`.
- [x] Live, in the own chat only: copy, pin and unpin, a poll with a vote, delete for everybody of a test message.
  Forward one of those to the own chat. Nothing goes to anybody else.
  Verified on 15 December 2026: the user did each action in the window and said they work. The database showed the
  deleted message stored as deleted, one vote on the own chat's test poll, and no pin left after unpinning. Sending, the
  poll and the forward had been done earlier the same day through the assistant tools.
- [x] Commit `docs: message actions verified`.

### Task 5b: Tags (added by the user on 14 December 2026: "also tags")

Taken as tagging people in a group (WhatsApp's mentions); the user can correct that.

- Typing `@` in the message box of a group shows its members (from `groups().fetch_metadata`, kept for the session),
  filtered by what follows; Enter, Tab or a click puts `@Name` in the box.
- Sent as WhatsApp mentions: the text carries `@<number>` and `context_info.mentioned_jid` lists the people; the box
  shows names, and the conversion happens when sending.
- `WaClient::send_text` gains `mentions: &[Jid]`; `Runtime::send_text` takes them from the window.
- [ ] Tests: `mentions_are_sent_with_the_message` (adapter: text and `mentioned_jid`), browser checks for the list.
- [ ] Commit `feat: tag people in groups`.
