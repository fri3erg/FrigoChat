# FrigoChat — Design

Date: 2026-12-09
Status: draft, awaiting approval

## Intent

The official WhatsApp Desktop app is slow and heavy. The user keeps WhatsApp open all day on their Windows PC, mostly
for text, and uses their "message yourself" chat as a dumping ground for todos and things to remember. They want:

1. A fast, light, installed WhatsApp client for everyday messaging on PC.
2. A "secretary" that turns messages (self-chat + chosen contacts/groups) into a todo list, and ticks items off
   when chats, git commits, or later email show they're done.
3. The todo list visible as an auto-updating HTML file pinned in a browser tab, and inside the app.
4. Later: Google Calendar and Gmail integration.

## Goals

- Phase 1 client: chat list + conversation view; send/receive text, images, videos, documents; groups; replies,
  reactions, read ticks; Windows notifications; tray icon; starts with Windows; local message history with search.
- QR scan once only: session keys persisted locally so the app reconnects silently on every start, like WhatsApp
  Desktop.
- Light: target cold start < 1 s to usable chat list, RAM well under 150 MB idle (official app: 500 MB+).
- Phase 2 secretary: todos from self-chat (every message = candidate todo) and from an allowlist of contacts/groups
  (only requests to the user or promises by the user); categories everyday / ESN / git / reminders; optional due
  time; auto-close when evidence appears; uncertain closes flagged "probably done?" rather than removed.
- Phase 3: reminders with times → Google Calendar events; emails → todos; email replies as done-evidence.

## Non-goals

- Voice/video calls, sending or playing voice notes / audio. These still appear in the chat as clear placeholders so
  the user knows to check the phone: "🎤 Voice note (0:42) — open on phone", "🎵 Audio — open on phone",
  "📞 Missed voice/video call — check phone", "Unsupported message — open on phone" for anything else unknown
  (polls, location, the rare vector-animated stickers, etc.). Placeholders still trigger notifications and count as unread.
- Status/stories, making or editing stickers, broadcast, communities management.
- Multi-account, other platforms (macOS/Linux), mobile.
- Selling/distributing the app.

## Anti-goals (failure even if it "works")

- Heavier or slower than WhatsApp Desktop.
- Having to re-scan the QR on normal restarts.
- Secretary silently deleting todos that weren't actually done.
- Reading or sending anything from chats not on the allowlist to Claude.
- Behaviour that looks like spam/automation to WhatsApp (bulk sending, auto-replies) — raises ban risk.

## Constraints

- Unofficial protocol: WhatsApp Web multi-device protocol via the Rust crate `whatsapp-rust` (port of Go `whatsmeow`).
  Breaks WhatsApp ToS; small ban risk accepted by the user. Keep the client's behaviour human-like (no automated
  sending).
- Linked-device rules set by WhatsApp: unlinked if the phone is offline ~14 days or the device is removed from the
  phone.
- Windows 11, single user. Laptop is slow — keep builds and tests lean (see user's CLAUDE.md).
- AI processing uses the user's Claude subscription via Claude Code running as a scheduled task on the PC — no API key,
  no per-call billing.

## Approaches considered

- **A. Tauri desktop app (chosen).** Rust core + web-tech UI in the system WebView2, ~10 MB installer, real Windows app
  with tray and autostart. Chosen by the user: installed, light, nice UI.
- B. Rust background service + localhost page in the browser. Lightest and simplest, but lives in a tab, clunkier
  notifications. Rejected: user wants an installed app.
- C. Terminal (TUI) client. Fastest, but poor for images/documents and unpleasant as a daily messenger. Rejected.
- (Dropped early) Native Rust GUI (egui/iced): too slow to build a polished chat UI for little gain.

Secretary brain:
- **Scheduled Claude Code on the PC (chosen by user).** Uses subscription, already has Gmail/Calendar connectors, can
  read git folders directly.
- Claude API from inside the app: per-use billing, API key. Rejected.
- Keyword rules only: free but can't understand messy chat or auto-close. Rejected.

## Architecture

```
 ┌──────────────── Tauri app (always running, tray) ───────────────┐
 │ Rust core: whatsapp-rust session ─► SQLite (messages, chats,    │
 │            media files on disk)      todos, allowlist, cursor)  │
 │ UI (WebView): chats | conversation | todo panel | settings      │
 └──────────────────────────────┬──────────────────────────────────┘
                                │ same SQLite file (WAL mode)
 ┌──────────────────────────────▼──────────────────────────────────┐
 │ Scheduled Claude Code task (hourly 09–18, Windows)              │
 │  reads new messages from allowlisted chats since last cursor,   │
 │  scans git folders for new commits, (phase 3: Gmail/Calendar)   │
 │  → writes todo changes to SQLite via a small CLI of the app     │
 │  → app regenerates todos.html                                   │
 └─────────────────────────────────────────────────────────────────┘
```

- **One SQLite database** in `%APPDATA%\FrigoChat\` is the shared state. The app owns the schema.
- **Interface for Claude:** a small companion CLI (`frigo.exe`, same Rust codebase) so the scheduled task never writes
  SQL directly: `frigo messages --since-cursor --allowed` (JSON out), `frigo todos list`, `frigo todos add/update/close/
  flag-done`, `frigo cursor set`. Keeps the schema private and actions auditable.
- **Session keys** stored in the database/keystore encrypted with Windows DPAPI (current user).
- **todos.html**: regenerated by the app (or `frigo`) whenever todos change; static file with a
  `<meta http-equiv="refresh" content="30">`; default path `Documents\todos.html`, configurable. Grouped by category,
  shows source (chat + time), due time, and "probably done? (evidence)" items with a distinct look. Confirming/
  dismissing happens in the app's todo panel (the HTML file is read-only).
- **Allowlist** edited in app settings: self-chat always on; pick contacts/groups; per-chat default category
  (e.g. ESN groups → ESN).
- **Git folders:** a configurable list of root folders (e.g. `C:\Users\Utente\claude`); every git repo below is
  scanned for commits by the user since the last run.
- **Todo lifecycle:** open → probably-done (flagged with evidence) → done (user confirms, or explicit evidence such as
  the user writing "done X" in self-chat) ; dismissed. Never hard-deleted by Claude.
- **Every todo keeps its source** (message id / commit hash / email id) so duplicates are avoided across runs.

## Phases

1. Client (text + images/videos/documents, groups, notifications, tray, autostart, history, search, QR once).
2. Secretary: `frigo` CLI, allowlist settings, todo panel, todos.html, scheduled Claude task + its prompt, git scan.
3. Calendar + Gmail via the scheduled task's connectors.

Each phase is usable on its own and gets its own implementation plan.

## Decided by the user

- Tauri desktop app, installed, starts with Windows.
- Unofficial WhatsApp protocol, ban risk accepted.
- QR only once.
- Media: images/videos/documents yes; audio/voice/calls no.
- Stickers and emojis (added 10 December 2026): see received stickers, send favourite and recent ones; emoji picker for
  writing and for reactions.
- Self-chat is the main todo inbox; plus permitted contacts/groups.
- Todo categories include everyday, ESN, git, reminders.
- todos.html file pinned in a browser tab.
- Scheduled Claude on the PC is the brain.
- Calendar and email are part of the scope (phase 3).

## Claude's calls (user can override)

- Phase order client → secretary → calendar/email.
- Schedule hourly between 09:00 and 18:00 (user decided); HTML refresh every 30 s; HTML at `Documents\todos.html`.
- Uncertain auto-closes flagged, not removed.
- `frigo` CLI as the only interface for Claude.
- Performance targets above.

## Settled after builder review (Claude's calls)

- **Feasibility spike first.** Phase 1 starts with a throwaway spike proving `whatsapp-rust` can: link via QR and
  reconnect without QR after restart, send/receive text, download/upload an image and a document, list groups,
  receive reactions/read receipts. If it falls short, fallback is a Go `whatsmeow` sidecar process (bundled exe,
  JSON over stdio) behind the same Rust interface; cut scope only if both fail.
- **Session keys:** stored via the library's storage trait implemented on our SQLite DB; key material columns
  wrapped with DPAPI (current user).
- **Two writers:** SQLite in WAL mode with busy timeout; app and `frigo` both may write. `frigo` regenerates
  `todos.html` itself after any todo write; the app also regenerates on its own todo edits and refreshes its panel
  when it sees the DB change.
- **Scheduled task runs only while the user is logged in** (PC awake). A run missed while asleep just processes more
  next time (cursor-based). Claude Code must be logged in and allowed to run `frigo.exe` (permission allowlist
  entry for that one command).
- **Privacy boundary enforced in code:** `frigo messages` only ever returns messages from allowlisted chats + self-chat
  (text and media captions, plus quoted-reply text; never media files). Git: commit messages, repo name, date, and
  changed file names only — no diffs.
- **Done policy:** Claude may only move todos to *probably-done* (with evidence). Exception: the user explicitly
  closing an item in self-chat ("done X", "fatto X") → Claude may mark *done*. Everything else needs the user's tick
  in the app.
- **Linked-device behaviour:** messages read on the phone sync as read in the app; notifications only for messages
  still unread on arrival; when the PC was off, missed messages arrive through the normal offline sync on reconnect.
  Cold start shows the local DB immediately, then connects in the background ("< 1 s" means chat list from local DB).

## Left to the builder

- Frontend framework for the Tauri UI (keep it small: e.g. Svelte or Solid).
- SQLite schema, media cache layout and size limits.
- Exact `frigo` command shapes and JSON formats.
- How the scheduled task is registered (Windows Task Scheduler running `claude -p` vs Claude desktop scheduled
  tasks) — whichever runs reliably with the PC on and user logged in.
- History sync depth on first link.
