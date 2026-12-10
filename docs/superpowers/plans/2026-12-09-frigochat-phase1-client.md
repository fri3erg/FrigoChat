# FrigoChat Phase 1 — WhatsApp Client Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A fast, light, installed Windows WhatsApp client ("FrigoChat") for text, images, videos and documents,
that links by QR once and reconnects silently afterwards.

**Architecture:** Tauri 2 app. A Rust core library owns a SQLite database (messages, chats, session keys) and talks to
WhatsApp through our own `WaClient` trait, implemented by an adapter over the `whatsapp-rust` crate (fallback: Go
`whatsmeow` sidecar, decided in Task 0). The UI (Svelte + Vite) reads only through Tauri commands and events; it
renders from the local DB first, then the network catches up.

**Tech Stack:** Rust (stable), Tauri 2, `whatsapp-rust`, `rusqlite` (bundled, FTS5), `windows` crate (DPAPI),
Svelte 5 + Vite + TypeScript, `tauri-plugin-notification`, `tauri-plugin-autostart`, `tauri-plugin-single-instance`.

**Spec:** `docs/superpowers/specs/2026-12-09-frigochat-design.md` — read it before starting.

## Global Constraints

- App name: `FrigoChat`. Bundle identifier: `com.frigochat.app`. Data dir: `%APPDATA%\FrigoChat\`
  (DB: `frigochat.db`, media: `media\`).
- Windows 11 only. Installer: NSIS via `tauri build`.
- QR scan only on first link; every later start reconnects without QR.
- Supported content: text, images, videos, documents (send + receive), groups, replies, reactions, read ticks.
- Stickers (added 10 December 2026): shown, and favourites/recents can be sent. No sticker making.
- Not supported: audio, voice notes, calls, status, polls, location, vector-animated stickers. Shown as placeholders
  (exact strings in Task 2). Placeholders notify and count as unread.
- Performance: chat list visible from the local DB < 1 s after launch; idle RAM < 150 MB total (app + WebView2).
- No automated sending of any kind (ban risk). Only sends initiated by a user click/Enter.
- Session key columns encrypted with Windows DPAPI (current user scope).
- Slow laptop: prefer plain `cargo test -p <crate>` unit tests; no full-workspace build/test after every step;
  run the whole suite once before each push. Never run two cargo builds at once.
- Commit after every task. Commit messages end with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Restart without QR** — kill the app mid-session, relaunch: must reconnect with no QR (Task 4 test + Task 10 check).
2. **Messages arriving while the PC was off** — offline sync on reconnect must insert them once, no duplicates
   (Task 5 test `offline_batch_dedup`).
3. **Read on phone** — a chat read on the phone must clear the unread badge in the app and not notify (Task 5 test
   `read_elsewhere_clears_unread`, Task 8 test).
4. **Unknown message types** — anything the adapter can't map becomes "Unsupported message — open on phone",
   never a crash or silent drop (Task 2 + Task 3 tests).
5. **Large media / slow network** — media download is lazy and failures show a retry, never block the chat view
   (Task 6 test `media_download_failure_marks_failed`).

---

## File Structure

```
frigochat/
  Cargo.toml                    # workspace: crates/*, src-tauri
  crates/
    frigo-core/                 # pure logic + DB, no Tauri, no network
      src/lib.rs
      src/model.rs              # Chat, Message, MessageKind, MediaRef, Jid
      src/placeholder.rs        # MessageKind -> display text
      src/db/mod.rs             # open(), migrations
      src/db/schema.sql
      src/db/chats.rs
      src/db/messages.rs
      src/db/search.rs          # FTS5
      src/db/kv.rs              # settings + encrypted session blobs
      src/crypto.rs             # DPAPI protect/unprotect
      src/wa.rs                 # WaClient trait, WaEvent enum
      src/sync.rs               # apply WaEvent -> DB, returns UiEvent list
      src/fake.rs               # FakeWaClient (cfg(test) + feature "fake")
    frigo-wa/                   # adapter: whatsapp-rust -> WaClient
      src/lib.rs
      src/store.rs              # library storage trait backed by frigo-core kv
      src/map.rs                # library message types -> MessageKind
  src-tauri/
    src/main.rs                 # setup, plugins, tray, single instance
    src/commands.rs             # Tauri commands
    src/runtime.rs              # owns WaClient, runs event loop, emits UI events
    tauri.conf.json
  ui/
    src/App.svelte
    src/lib/api.ts              # typed wrappers over invoke/listen
    src/lib/ChatList.svelte
    src/lib/Conversation.svelte
    src/lib/Composer.svelte
    src/lib/MessageBubble.svelte
    src/lib/QrScreen.svelte
  spikes/wa-spike/              # Task 0, throwaway, not in workspace
```

---

### Task 0: Feasibility spike (throwaway)

**Files:**
- Create: `spikes/wa-spike/` (standalone cargo project), `spikes/wa-spike/SPIKE.md`

**Interfaces:**
- Produces: a decision recorded in `SPIKE.md`: **"whatsapp-rust"** or **"whatsmeow sidecar"**, plus notes on the
  exact library API calls for each capability (used by Task 4).

- [ ] **Step 1:** `git init` in `frigochat/`, add `.gitignore` (`target/`, `node_modules/`, `dist/`, `*.db*`), commit
  the docs.
- [ ] **Step 2:** In `spikes/wa-spike`, depend on the latest `whatsapp-rust` (read its README/examples on GitHub and
  docs.rs first). Write a `main.rs` that: prints the QR as text in the terminal, persists the session to a local
  file/sqlite, logs every incoming event type.
- [ ] **Step 3:** Run it, have the user scan the QR. Verify and tick in `SPIKE.md`:
  - [ ] restart the spike → connects with **no QR**
  - [ ] receive text from a contact and from a group
  - [ ] send text to self-chat ("Message yourself")
  - [ ] download an incoming image and an incoming document
  - [ ] upload/send an image and a PDF to self-chat
  - [ ] see a reaction event and a read-receipt event
  - [ ] receive an event when a chat is read on the phone
  - [ ] see how voice notes and calls arrive (event type names)
- [ ] **Step 4:** Decide. All ticked → `whatsapp-rust`. Core items (no-QR restart, text, media) failing → repeat the
  same checklist with a minimal Go `whatsmeow` program; if it passes, decision = sidecar (Go exe bundled as a Tauri
  sidecar, newline-delimited JSON over stdio implementing the same `WaClient` operations). Write the decision and API
  notes into `SPIKE.md`. **Stop and tell the user the result before Task 4.**
- [ ] **Step 5:** Commit `SPIKE.md` (spike code may stay, excluded from the workspace).

---

### Task 1: Workspace, core model, DB schema

**Files:**
- Create: `Cargo.toml`, `crates/frigo-core/{Cargo.toml,src/lib.rs,src/model.rs,src/db/mod.rs,src/db/schema.sql}`
- Test: `crates/frigo-core/src/db/mod.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces:
  - `pub struct Jid(pub String)` (e.g. `"39333...@s.whatsapp.net"`, groups `"...@g.us"`), `impl Jid { fn is_group(&self) -> bool }`
  - `pub struct Chat { jid: Jid, name: String, is_group: bool, unread: u32, last_ts: i64, last_preview: String, muted: bool }`
  - `pub enum MessageKind { Text, Image, Video, Document { file_name: String }, VoiceNote { secs: u32 }, Audio, Call { video: bool, missed: bool }, Unsupported { type_name: String } }`
  - `pub struct MediaRef { mime: String, size: u64, local_path: Option<String>, state: MediaState }`, `pub enum MediaState { NotDownloaded, Downloading, Ready, Failed }`
  - `pub struct Message { id: String, chat: Jid, sender: Jid, from_me: bool, ts: i64, kind: MessageKind, text: Option<String> /* body or caption */, quoted_id: Option<String>, media: Option<MediaRef>, status: Ack /* Pending, Sent, Delivered, Read */, reactions: Vec<(Jid, String)> }`
  - `pub fn db::open(path: &Path) -> Result<Connection>` (WAL mode, `busy_timeout=5000`, runs migrations via `PRAGMA user_version`)
- Tables: `chats`, `messages` (PK `(chat, id)`), `reactions`, `kv (key TEXT PK, value BLOB)`, `messages_fts` (FTS5 over `text`).

- [ ] **Step 1: Failing test** `open_creates_schema_and_is_idempotent`: open a temp DB twice; assert tables
  `chats, messages, reactions, kv, messages_fts` exist and `PRAGMA journal_mode` = `wal`, `user_version` = 1.
- [ ] **Step 2:** `cargo test -p frigo-core` → compile error (fail).
- [ ] **Step 3:** Implement model + `db::open` + `schema.sql` (`include_str!`).
- [ ] **Step 4:** `cargo test -p frigo-core` → PASS.
- [ ] **Step 5:** Commit `feat(core): model and sqlite schema`.

---

### Task 2: Placeholder text

**Files:**
- Create: `crates/frigo-core/src/placeholder.rs`

**Interfaces:**
- Produces: `pub fn display_text(kind: &MessageKind, text: Option<&str>) -> String` and
  `pub fn preview(kind: &MessageKind, text: Option<&str>) -> String` (one line, max 80 chars, for the chat list).

- [ ] **Step 1: Failing tests** with these exact strings:
  - `VoiceNote{secs:42}` → `"🎤 Voice note (0:42) — open on phone"`; `secs:125` → `"🎤 Voice note (2:05) — open on phone"`
  - `Audio` → `"🎵 Audio — open on phone"`
  - `Call{video:false,missed:true}` → `"📞 Missed voice call — check phone"`; `video:true,missed:true` → `"📞 Missed video call — check phone"`; `missed:false` → `"📞 Voice call"` / `"📞 Video call"`
  - `Unsupported{..}` → `"Unsupported message — open on phone"`
  - `Image` with caption `"hi"` → `"hi"`; `Image` without caption → `"📷 Photo"`; `Video` → `"🎬 Video"`; `Document{file_name:"a.pdf"}` → `"📄 a.pdf"`
  - `preview` of a 200-char text → 80 chars ending in `"…"`, newlines replaced by spaces.
- [ ] **Step 2:** `cargo test -p frigo-core placeholder` → fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** PASS. **Step 5:** Commit `feat(core): placeholders for unsupported content`.

---

### Task 3: WaClient trait, events, fake client

**Files:**
- Create: `crates/frigo-core/src/wa.rs`, `crates/frigo-core/src/fake.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum WaEvent {
      Qr(String),                     // QR payload to render
      Connected, Disconnected { reason: String }, LoggedOut,
      ChatUpsert(Chat),               // names, groups, from history sync
      Message(Message),               // new or history-synced
      Ack { chat: Jid, id: String, status: Ack },
      Reaction { chat: Jid, id: String, from: Jid, emoji: String /* "" = removed */ },
      ReadElsewhere { chat: Jid, up_to_ts: i64 },  // read on phone
  }
  #[async_trait] pub trait WaClient: Send + Sync {
      async fn connect(&self, events: tokio::sync::mpsc::Sender<WaEvent>) -> Result<()>;
      async fn send_text(&self, chat: &Jid, text: &str, quoted: Option<&str>) -> Result<String /* msg id */>;
      async fn send_media(&self, chat: &Jid, path: &Path, caption: Option<&str>) -> Result<String>;
      async fn download_media(&self, msg: &Message, dest: &Path) -> Result<()>;
      async fn mark_read(&self, chat: &Jid, ids: &[String]) -> Result<()>;
      async fn react(&self, chat: &Jid, id: &str, emoji: &str) -> Result<()>;
      async fn logout(&self) -> Result<()>;
  }
  ```
- `FakeWaClient`: scripted events (`FakeWaClient::new(Vec<WaEvent>)`), records sends in `sent: Mutex<Vec<(Jid,String)>>`,
  `fail_downloads: bool`. Behind feature `fake` so `src-tauri` tests can use it.

- [ ] **Step 1: Failing test** `fake_emits_scripted_events_and_records_sends`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** PASS. **Step 5:** Commit `feat(core): WaClient trait and fake`.

---

### Task 4: DPAPI + whatsapp-rust adapter

**Files:**
- Create: `crates/frigo-core/src/crypto.rs`, `crates/frigo-core/src/db/kv.rs`, `crates/frigo-wa/src/{lib.rs,store.rs,map.rs}`

**Interfaces:**
- Consumes: `WaClient`, `WaEvent`, `MessageKind`, `db::open`, `SPIKE.md` API notes.
- Produces: `crypto::protect(&[u8]) -> Result<Vec<u8>>`, `crypto::unprotect(&[u8]) -> Result<Vec<u8>>` (DPAPI
  `CryptProtectData`/`CryptUnprotectData`, current user); `kv::get_secret/put_secret(conn, key, &[u8])` (encrypt at
  rest); `kv::get/put` for plain settings. `frigo_wa::WhatsAppRust::new(db_path: PathBuf) -> Self` implementing
  `WaClient`; `map::to_kind(&LibMessage) -> MessageKind` (anything unknown → `Unsupported { type_name }`).
  (If Task 0 chose the sidecar: `frigo_wa::Sidecar::spawn(exe: PathBuf, db_path)` instead, same trait.)

- [ ] **Step 1: Failing tests:** `dpapi_roundtrip` (protect ≠ plaintext, unprotect == plaintext);
  `secret_stored_encrypted` (raw `kv.value` does not contain the plaintext bytes); `map` tests for voice note
  (with seconds), audio, call (missed video), image with caption, unknown type → `Unsupported`.
- [ ] **Step 2:** fail. **Step 3:** implement; the library's storage trait goes in `store.rs`, all key material via
  `put_secret`.
- [ ] **Step 4:** `cargo test -p frigo-core -p frigo-wa` → PASS.
- [ ] **Step 5 (manual, with user):** tiny `examples/link.rs` in `frigo-wa`: link via QR, quit, run again → no QR. Record result.
- [ ] **Step 6:** Commit `feat(wa): whatsapp-rust adapter with DPAPI session store`.

---

### Task 5: Sync engine (events → DB)

**Files:**
- Create: `crates/frigo-core/src/sync.rs`, `src/db/chats.rs`, `src/db/messages.rs`

**Interfaces:**
- Produces: `pub enum UiEvent { ChatsChanged(Vec<Jid>), NewMessage(Message), MessageUpdated { chat: Jid, id: String }, Qr(String), Connection(ConnState), LoggedOut, Notify { chat: Jid, title: String, body: String } }`;
  `pub fn apply(conn: &Connection, ev: WaEvent, active_chat: Option<&Jid>) -> Result<Vec<UiEvent>>`;
  `chats::list(conn) -> Vec<Chat>` (ordered by `last_ts` desc); `messages::page(conn, chat, before_ts: Option<i64>, limit: u32) -> Vec<Message>` (oldest→newest in result).
- Rules: insert is idempotent on `(chat,id)`; incoming not-from-me message increments `unread` unless `chat == active_chat`;
  `Notify` only for incoming, not muted, not from history sync older than 2 minutes, and not the active chat;
  `ReadElsewhere` sets `unread = 0` and emits `ChatsChanged`; `preview` from Task 2 fills `last_preview`.

- [ ] **Step 1: Failing tests:** `new_message_updates_chat_and_unread`, `offline_batch_dedup` (same 50 messages
  applied twice → 50 rows, unread 50 not 100), `read_elsewhere_clears_unread`, `active_chat_does_not_count_unread`,
  `old_history_does_not_notify`, `voice_note_notifies_with_placeholder_body`, `ack_updates_status`,
  `reaction_added_and_removed`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p frigo-core sync` → PASS.
- [ ] **Step 5:** Commit `feat(core): sync engine`.

---

### Task 6: Tauri shell, runtime and commands

**Files:**
- Create: `src-tauri/` (via `npm create tauri-app` → Svelte + TS, then move frontend to `ui/`), `src-tauri/src/{runtime.rs,commands.rs}`

**Interfaces:**
- Consumes: `WaClient`, `sync::apply`, `chats::list`, `messages::page`.
- Produces Tauri commands (all `async`, return `Result<T, String>`):
  `list_chats() -> Vec<Chat>`, `get_messages(chat: String, before_ts: Option<i64>, limit: u32) -> Vec<Message>`,
  `open_chat(chat: String)` (sets active chat, marks read, calls `mark_read`), `send_text(chat, text, quoted: Option<String>) -> Message`,
  `send_file(chat, path, caption: Option<String>) -> Message` (path from a Tauri file dialog), `download_media(chat, id) -> String /* local path */`,
  `react(chat, id, emoji)`, `search(query: String) -> Vec<Message>` (Task 9), `logout()`.
  Events emitted to UI: `"ui-event"` carrying serialized `UiEvent`.
- Runtime: on startup open DB → UI can call `list_chats` immediately; WhatsApp `connect` runs in a background task;
  sent messages are inserted as `Pending` first, then updated by `Ack`.
- Media: images ≤ 5 MB auto-download when shown; everything else on click. Download failure sets `MediaState::Failed`.

- [ ] **Step 1: Failing tests** (Rust, against `runtime` with `FakeWaClient`, no window): `send_text_inserts_pending_then_sent`,
  `media_download_failure_marks_failed`, `list_chats_works_before_connect`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p frigochat` → PASS.
- [ ] **Step 5:** Commit `feat(app): tauri runtime and commands`.

---

### Task 7: UI

**Files:**
- Create: `ui/src/App.svelte`, `ui/src/lib/{api.ts,ChatList.svelte,Conversation.svelte,Composer.svelte,MessageBubble.svelte,QrScreen.svelte}`

**Interfaces:**
- Consumes: commands + `"ui-event"` from Task 6.
- Layout: left 320 px chat list (name, preview, time, unread badge, group icon); right conversation (bubbles,
  sender names in groups, reply quote, reactions, ticks ✓/✓✓/blue ✓✓, image/video thumbnails, document chip,
  placeholder bubbles in muted italic style with the exact Task 2 text); bottom composer (Enter sends,
  Shift+Enter newline, 📎 attach via dialog, drag-and-drop file, Ctrl+V pasted image → `send_file`).
  QR screen shown only on `UiEvent::Qr`. Light/dark following Windows. Virtualized message list (render only
  visible rows) to keep RAM low.
- Keyboard: Ctrl+K focuses chat search/filter, Esc closes chat, Alt+↑/↓ next/previous chat.
- **Reply by keyboard (user request):** Ctrl+Space in the composer enters reply-select mode: the newest message in the
  open chat gets a highlight outline; ↑/↓ move the highlight (scrolling it into view), Enter or Ctrl+Space again
  attaches it as the reply quote above the composer and returns focus to typing; Esc cancels. With a quote attached,
  Ctrl+Space again re-enters selection starting from the quoted message; Esc in the composer with an empty selection
  removes the quote. Works on placeholder messages too. Note: if Windows has multiple input languages, Ctrl+Space can
  be grabbed by the IME switcher — the shortcut is registered on the window keydown with `preventDefault`; if it
  still doesn't arrive, make it configurable in settings (default stays Ctrl+Space).

- [ ] **Step 1:** Implement components; no frontend unit tests (logic lives in Rust).
- [ ] **Step 2:** `npm run tauri dev`, manual check with the real account: chats load instantly, send text to self,
  send image + PDF, open an image, a voice note shows the placeholder, reply and react work, Ctrl+Space → ↑↑ → Enter
  quotes the third-newest message and the sent reply shows that quote on the phone.
- [ ] **Step 3:** Commit `feat(ui): chat list, conversation, composer, QR screen`.

---

### Task 7b: Stickers and emojis

Added on the user's request, 10 December 2026. Task 4 already maps, downloads and sends stickers and stores the
favourites and recents that WhatsApp syncs when the account is linked (table `stickers`).

**Files:**
- Create: `ui/src/lib/StickerTray.svelte`, `ui/src/lib/EmojiPicker.svelte`, `crates/frigo-core/src/db/stickers.rs`
- Modify: `src-tauri/src/{runtime.rs,commands.rs}`, `ui/src/lib/{api.ts,Composer.svelte,MessageBubble.svelte}`

**Interfaces:**
- Produces: `stickers::list(conn) -> Vec<Sticker { hash, favorite, last_used, local_path }>` (favourites first, then most
  recently used); commands `list_stickers()`, `send_sticker(chat, hash) -> Message`, `get_emoji_recents()`.
- Stickers show without a bubble at 160 px and download on sight; animated ones play. The tray downloads its stickers
  when first opened. Sending a sticker moves it to the top of the recents.
- Emoji picker: bundled Unicode list (no network), search by name, recents first, one button in the composer and one on
  a message for reactions. Drawn with the Windows emoji font, so nothing extra to load.

- [ ] **Step 1: Failing tests** (Rust): `favourites_first_then_recent`, `sending_a_sticker_makes_it_recent`,
  `emoji_recents_have_no_duplicates`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** PASS + manual check: a received sticker shows, a favourite from
  the phone can be sent, an emoji can be inserted and used as a reaction.
- [ ] **Step 5:** Commit `feat(ui): stickers and emoji picker`.

---

### Task 8: Notifications, tray, autostart, single instance

**Files:**
- Modify: `src-tauri/src/main.rs`, `src-tauri/tauri.conf.json`, `src-tauri/src/runtime.rs`

**Interfaces:**
- Consumes: `UiEvent::Notify`.
- Behaviour: Windows toast per `Notify` (title = chat name, body = sender + text/placeholder); clicking it opens the
  window on that chat. Closing the window hides to tray (does not quit); tray menu: Open, Quit; tray icon shows a dot
  when total unread > 0. Autostart enabled by default on first run, launched with `--hidden` (starts in tray).
  Second launch focuses the existing window.

- [ ] **Step 1: Failing test:** `notify_suppressed_when_window_focused_on_chat` (runtime-level, fake client).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** PASS + manual check of toast, tray, reboot autostart.
- [ ] **Step 5:** Commit `feat(app): notifications, tray, autostart`.

---

### Task 9: Search

**Files:**
- Create: `crates/frigo-core/src/db/search.rs`

**Interfaces:**
- Produces: `search::messages(conn, query: &str, limit: u32) -> Vec<Message>` (FTS5, prefix matching, newest first,
  diacritics-insensitive via `unicode61 remove_diacritics 2`). UI: search box at top of chat list shows results,
  click jumps to the message.

- [ ] **Step 1: Failing tests:** `finds_by_prefix` ("frig" finds "frigorifero"), `diacritics_insensitive` ("perche" finds "perché"), `placeholders_not_indexed`.
- [ ] **Step 2:** fail. **Step 3:** implement (FTS triggers on insert). **Step 4:** PASS. **Step 5:** Commit.

---

### Task 10: Package and verify

- [ ] **Step 1:** App icon (simple fridge glyph) via `tauri icon`. `npm run tauri build` → NSIS installer in
  `src-tauri/target/release/bundle/nsis/`.
- [ ] **Step 2:** Install on the PC. Verify and write results to `docs/phase1-verification.md`:
  - cold start to chat list < 1 s (stopwatch / log timestamp)
  - idle RAM < 150 MB (Task Manager: FrigoChat + its WebView2 processes)
  - reboot → starts in tray, connects, **no QR**
  - messages sent from phone while PC off appear after boot, no duplicates
  - read a chat on the phone → badge clears in FrigoChat, no toast
- [ ] **Step 3:** Run full `cargo test --workspace` once. Commit `chore: phase 1 release build`.

---

## Next plans (written after Phase 1 ships)

- **Phase 2 — Secretary:** `frigo.exe` CLI (`messages --since-cursor --allowed`, `todos list|add|update|flag-done|close`,
  `cursor set`, `git-commits --since`), allowlist settings screen (self-chat always on, per-chat default category),
  todo panel in the app, `Documents\todos.html` regenerated on every todo change (auto-refresh 30 s),
  Claude Code scheduled hourly 09:00–18:00 with a prompt file in the repo. Claude only sets *probably-done*, except
  explicit "done X"/"fatto X" in self-chat.
- **Phase 3 — Calendar + Gmail:** the same scheduled task creates Calendar events for reminders with times, turns
  emails into todos, and uses replies as done-evidence.
