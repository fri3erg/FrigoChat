# To-do sync between PCs: design and plan

Approved by the user on 2026-12-16 ("yeah build it"), including creating the group on their account.

## Why

The user runs FrigoChat on two PCs. To-dos live in each PC's own database, so the second PC's board is empty.
They want one list: a change on either PC shows on the other.

## Approaches considered

- **A pinned message in the own chat, edited:** WhatsApp allows edits for 15 minutes only. Ruled out.
- **Lines in the own chat:** clutters the chat the user lives in, and the assistant watches it. Ruled out.
- **Google Drive file:** needs a Google login in FrigoChat on both PCs. More work, more to break. Ruled out.
- **A hidden WhatsApp group with only the user (chosen):** nothing new to log into, end-to-end encrypted,
  works while one PC is off (it catches up from the group).

## Design

- **The group.** Named `FrigoChat sync`, with no one but the user. The PC that runs the check (`agent.here`)
  creates it when none is known, then archives and mutes it. The other PC finds it by that exact name among its
  groups. Its address is kept in kv `todo_sync.group`. FrigoChat hides it: chat list, notifications, the
  assistants' chat search.
- **Shared ids.** Each to-do gets `uid` (16 hex characters). The local integer `id` stays for the window and the
  assistant.
- **State, not steps.** A post carries the full current record of each changed to-do: uid, text, category, due,
  state, evidence, source_chat, source_id, created, changed. Applying one is idempotent: the newer `changed` wins
  (ties: keep what is there). Records arriving for an unknown uid insert it.
- **What to post.** Column `posted` holds the `changed` value last posted. Rows with `changed > posted` (or no
  `posted`) are due. Applying a record from the group sets `posted = changed`, so nothing echoes back.
  A post is marked done only once WhatsApp accepted the message.
- **The message.** Text: first line `🔄 FrigoChat to-dos`, then JSON `{"v":1,"todos":[…]}`, at most 20 records
  a message. `{"v":1,"resend":true}` asks the other PC to post everything again: sent once by a PC that has
  found the group but never applied anything from it (a PC linked after the first posts may not get them).
- **Reading.** The group's messages are read in the order stored (rowid), from a cursor in kv
  `todo_sync.read`. Messages that don't parse are skipped.
- **The loop.** Every 5 seconds: find or create the group, apply what's new, post what's due. When something was
  applied, the window is told the to-dos changed and `todos.html` is rewritten. It runs whether or not the
  assistant is on: it only moves data. The check and the reminders stay on the main PC.

## Left to the builder

Names of functions and modules; how the loop is wired in `src-tauri/src/agent.rs`.

## Plan

1. **Database (frigo-core).** `v12_todo_sync.sql`: `uid TEXT`, `posted INTEGER`, fill uid for existing rows,
   unique index on uid. `todos::add` makes a uid. New: `Record`, `unposted`, `mark_posted`, `merge` (newer wins),
   `repost_all`. Tests: merge inserts, newer wins, older ignored, merged rows aren't unposted, add makes a uid.
2. **Format (frigo-core `todo_sync`).** `encode(&[Record]) -> Vec<String>` in chunks of 20, `RESEND` text,
   `decode(&str) -> Option<Payload>`. Tests: round trip, chunks, other text is `None`.
3. **Group calls.** `WaClient::create_group(subject) -> Jid`, runtime `create_group`, fake records it.
4. **The sync (frigo-agent `todo_sync.rs`).** `Agent::sync_todos() -> Result<bool>`: find or create the group,
   read and apply, resend when asked, post. Tests with the fake client: main PC creates the group and posts;
   a received record is applied and not posted back; a resend reposts all; the other PC doesn't create a group.
5. **Hiding.** The group is left out of the chat list, notifications and `find_chats`.
6. **Wiring.** A 5-second loop in `src-tauri/src/agent.rs`; emit `todos_changed` when something was applied.
7. **Live check** on the main PC: the group is created, archived, and the to-dos are posted.
