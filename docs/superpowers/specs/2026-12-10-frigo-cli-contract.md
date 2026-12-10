# `frigo` command contract (phase 2)

Date: 2026-12-10. Refines the command shapes the design left to the builder. Used by
`.claude/skills/updating-frigo-todos`, which was tested against a fake with this behaviour.

Goal: an hourly run costs one short call when nothing happened, two or three otherwise.

- `frigo inbox`: everything since the last `apply`, as plain text: a `batch N | now <weekday date time>` line, messages
  grouped by chat (`ref time sender: text`, heading with the chat's default category), commits, then open todos.
  Prints exactly `nothing new` when there are no new messages or commits. Long messages are cut. If there is a lot,
  it returns the oldest part and the next run gets the rest.
- `frigo context REF [--before 10] [--after 3]`: messages around one message, same chat only.
- `frigo apply`: JSON on stdin with `batch` and optional `add`, `update`, `probably_done`, `done`. Saves everything and
  advances the cursor in one transaction, or changes nothing and prints the reason. Regenerates `todos.html`.

Enforced by the command, not left to Claude:

- `inbox` and `context` only ever return allowed chats and the self-chat; voice notes and media appear as placeholders
  and captions.
- `done` is accepted only when `source` is the user's own message in the self-chat; otherwise it is refused.
- Applying the same batch twice does nothing the second time.
- A todo with the same `source` and text is not added twice.
- The allowlist lives in the app's database, never in this repository.
