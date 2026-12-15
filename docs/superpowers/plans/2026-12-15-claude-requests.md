# `@claude` in the Own Chat Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** A message in the user's own chat that starts with `@claude`, written on their phone or in this FrigoChat,
starts Claude Code on the subscription, which can read chats, find files and send for the user under the app's rules,
and answers in the own chat with `🤖`; questions become a short conversation there.

**Architecture:** Each message keeps where it was written (`origin`: phone, here, other, unknown). A watcher in the app
looks at new own-chat messages every few seconds; a counted `@claude` message (or an answer inside a conversation)
starts one request: `claude -p --model sonnet` with a token of the new caller **Request**, the request and its context
on standard input, and only the request tools. Sends to other people go out at once only when the user named that one
saved person in the conversation; otherwise the app keeps them, asks in the own chat, and sends them itself after
"ok". One Claude at a time, for requests and the check together.

**Tech Stack:** Rust 2024 (frigo-core, frigo-wa, frigo-runtime, frigo-agent, src-tauri), Svelte 5.

**Spec:** `docs/superpowers/specs/2026-12-11-assistant-design.md`, sections "Who is asking", "`@claude` in the own
chat", "Sending to other people from a request", "How Claude is started", "Settings and log", "What the app must learn
first".

## Global Constraints

- Only messages from the user's phone (WhatsApp device 0) or typed in this FrigoChat count; any other linked device,
  history sync or unknown origin never does. Forwarded messages are never requests, answers or confirmations.
- Once, the app warns in the own chat: "🤖 Somebody wrote @claude from another linked device. If that wasn't you, check
  Linked devices on your phone."
- Context: the request, the message it replies to, and the last 20 counted or `🤖` messages of the own chat from the
  last 24 hours, with times. Request messages and conversation answers never become to-dos.
- Conversation: when the assistant's last answer asks something, the user's next counted message within 15 minutes
  goes to it without the tag.
- Late: a request found more than 15 minutes after it was written is not run; the app asks "Still do it?" and treats
  the answer as a conversation.
- One Claude at a time (requests and the check share the guard); a request is stopped after 5 minutes and the user is
  told in the own chat.
- `claude -p --model sonnet`, empty folder, no built-in tools, no settings, API variables removed, input on stdin.
- Sending from a request: at once only when the chat is a person (not a group), saved in the address book, and the
  user's own counted messages of this conversation name them (their saved name or its first word, accents and
  capitals ignored) and no other chat fits that name; otherwise kept and asked. Confirmation: the very next counted
  message, within 15 minutes, being one of `ok, yes, sì, si, va bene, send, manda, invia, 👍` (case ignored). Any other
  answer drops what was kept and goes to Claude. Polls and forwards to others are always asked.
- While something waits for confirmation, nothing else is written in the own chat (the check's `ask_user` included).
- After sending kept messages, the app writes "🤖 Sent to <name>: “text”" (and file names) word for word.
- At most 5 chats per request; the existing 30-a-day limit and pause hold.
- Answers notify on Windows (the phone doesn't ring for the user's own messages).
- Problems (Claude Code missing, failure, time-out) are answered in the own chat by the app, in plain words.
- Logs hold no message text. Schema changes only by migration 10.

## Rulings made while planning (the spec leaves them open or they need a live probe)

- Calendar and email are not in this plan: whether `claude -p` reaches the account's connectors next to
  `--strict-mcp-config`, and with which tool names, needs a live probe the user deferred. Cost: requests can't touch the
  calendar until a follow-up.
- Edits: the current text is used (the first text isn't kept). A 👍 reaction doesn't confirm (reactions carry no
  device yet); typing 👍 does.
- The model is fixed (Sonnet for requests); no model setting.

## Review Focus

1. A message from another linked device starting `@claude` → nothing runs, one warning. Test `other_devices_cannot_ask`.
2. Text in a chat Claude reads tells it to send somewhere → the app keeps it and asks, because the user didn't name
   that person. Test `a_recipient_the_user_did_not_name_is_asked_first`.
3. "ok" arrives 20 minutes later, or after another message → nothing is sent. Test `a_late_ok_sends_nothing`.
4. Two `@claude` messages quickly → the second waits for the first. Test `requests_run_one_at_a_time`.
5. The check runs during a conversation → request messages and answers are not offered as to-dos. Test
   `requests_never_become_todos`.

---

### Task 1: Where each message was written

**Files:** `crates/frigo-core/src/model.rs`, `db/v10_origin.sql`, `db/mod.rs`, `db/messages.rs`; `crates/frigo-wa/src/convert.rs`;
`crates/frigo-runtime/src/lib.rs` (local sends); every `Message { … }` literal.

**Produces:** `pub enum Origin { Phone, Here, Other }` (serde snake_case); `Message.origin: Option<Origin>` (serde
default); column `messages.origin TEXT` (NULL = unknown), kept on upsert when the new value is NULL.

- Tests: `the_origin_is_kept_and_not_lost_by_an_update` (core), `own_messages_say_which_device_wrote_them` (wa: device
  0 → Phone, the client's own device → Here, 5 → Other, not from me → None, history → None),
  `what_is_sent_here_is_marked_here` (runtime).
- Commit `feat: messages keep where they were written`.

### Task 2: Requests found in the own chat

**Files:** create `crates/frigo-agent/src/request.rs`, `request_tests.rs`; `db/v10_origin.sql` gains
`assistant_messages(chat, id, role)`; `todo.rs` (`offered` leaves out request messages).

**Produces:** `Agent::next_request(&self) -> Result<Option<Found>>` (scans own-chat messages after its own cursor
`request_cursor`; returns a `Found { messages: Vec<Message>, kind: New | Answer | Late | Confirm }`), the conversation
state (`waiting_since: Option<i64>`, `kept: Vec<Kept>`), `Agent::warned_other_device`.

- Tests: `a_tagged_message_from_the_phone_is_a_request`, `other_devices_cannot_ask`, `forwarded_is_never_a_request`,
  `an_answer_within_15_minutes_continues`, `after_15_minutes_it_is_a_todo_again`, `a_late_request_is_asked_first`,
  `requests_never_become_todos`.
- Commit `feat(agent): requests found in the own chat`.

### Task 3: The Request caller and its tools

**Files:** `lib.rs` (`Caller::Request`, its token shares the guard with the check), `mcp.rs` (request tool list:
`find_chats, read_chat, search_messages, get_file, find_files, send, forward, create_poll, change_chat, reply`),
`act.rs` (send gate for requests), `request.rs` (`reply`, `kept`, confirmation).

- Tests: `a_request_can_send_to_the_one_person_named`, `a_recipient_the_user_did_not_name_is_asked_first`,
  `groups_and_unsaved_people_are_asked_first`, `ok_sends_what_was_kept_and_says_so`, `a_late_ok_sends_nothing`,
  `another_answer_drops_what_was_kept`, `at_most_5_chats_a_request`, `nothing_else_is_written_while_waiting`,
  `the_request_tools_are_these` (draft and the to-do tools refused).
- Commit `feat(agent): what a request may do`.

### Task 4: Running a request

**Files:** `request.rs` (`run_request`), `request_prompt.md`, `check.rs` (shared command builder with model and
tools), `src-tauri/src/agent.rs` (watcher every 3 s; notification for 🤖 answers via the Desk), `desktop.rs`.

- Tests: `the_request_command_uses_sonnet_and_only_request_tools`, `the_input_has_the_request_and_its_context`,
  `requests_run_one_at_a_time`, `a_missing_claude_is_said_in_the_own_chat`.
- Commit `feat: @claude runs a request`.

### Task 5: Window

**Files:** `ui/src/lib/Assistant.svelte` (labels for request actions, a "Stop" button while one runs), commands
`stop_request`.

- Browser check: the Stop button shows while a request runs and calls `stop_request`.
- Commit `feat: stop a request from the window`.

### Task 6: Install (no live test now: the user will test later)

- Full suite, install, and tell the user what to try.
