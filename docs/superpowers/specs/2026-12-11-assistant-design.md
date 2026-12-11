# FrigoChat assistant: design

Date: 2026-12-11, approved by the user the same day. Extends the [client design](2026-12-09-frigochat-design.md) and includes its phase 2 (the to-do
"secretary"). The shapes of that part are in [frigo-cli-contract](2026-12-10-frigo-cli-contract.md). Where this document
says something else, it wins: there is no list of allowed chats, no scheduled task, no git scan, and sending when the
user asks for it is no longer ruled out.

## Intent

The user wants one assistant (Claude) that works with their WhatsApp: tell it to send people messages and files, tell
it to look at things, and let it keep a to-do list. They reach it in two ways: from Claude on the PC, and from their
own WhatsApp chat ("Me (notes to self)"), also when away from the PC. It answers in that chat, so a conversation is
possible there.

The two are used differently. Sending things to people is mostly asked in Claude Code (VS Code) or Claude Desktop. The
own chat is mostly for the calendar, email, and small changes.

## Goals

- In the own chat, a message that starts with `@claude` is done right away. One without it becomes a to-do.
- The assistant can send text and files to anybody, when the user tells it to.
- The assistant can search and read chats the user asks about.
- From the own chat it can work with the user's calendar and email, and change small things in FrigoChat: mute, pin,
  archive, to-dos.
- Everything runs on the user's Claude subscription, never on an API key.
- The to-do list keeps itself: an automatic check every hour reads the own chat, and only that one. The user forwards
  there whatever else should become a to-do.
- Attachments work everywhere text does: one or several files, with a caption, sent or drafted. They are a big part of
  what the user wants.

## Non-goals

- Changing files or running programs on the PC. The user declined this, because many people have had their WhatsApp
  stolen.
- Answering other people by itself, bulk messages, campaigns.
- Working while the PC is off.
- Voice notes and calls.

## Anti-goals

It has failed, even if it works, when:

- somebody else can give it orders, or a message from somebody else makes it send or reveal something;
- something goes to another person that the user did not ask for;
- the account gets banned for automated sending;
- it costs money beyond the subscription.

## Constraints

- One WhatsApp connection per PC: only the running app can send. It starts with Windows and lives in the tray.
- Windows 11, one user, a slow laptop. Nothing may stay running only for the assistant.
- Claude Code is installed (`%USERPROFILE%\.local\bin\claude.exe`, 2.1.76) and logged in with the subscription.
  Checked on 2026-12-11: `claude -p` without tools, settings or an API key answered in 5.6 s.
- Chat content that the assistant reads goes to Anthropic. The user knows this.
- The repository has a GitHub remote: no real names of chats or people in it.

## Approaches

1. **FrigoChat starts Claude for each request. Chosen by the user.** Nothing runs in between, and the app enforces the
   limits. Costs: 10 to 30 seconds before an answer (an estimate), and each request starts without memory, so recent
   messages are passed along. The user asked for that context explicitly.
2. A Claude session that is always open. Quicker, with its own memory, but uses memory all day and more of the plan as
   the conversation grows, and nobody answers if it closes.
3. A check every few minutes. Simplest, but too slow for a conversation.

Rejected earlier: the Claude API (per-use billing).

## How it fits together

```
 phone / FrigoChat window                    Claude Code on the PC, used by the user
        │ "@claude …" in the own chat                  │
        ▼                                              │
 FrigoChat (running) ── starts ──► claude -p           │
        ▲                             │                │
        │ local pipe, this user only  ▼                ▼
        └──────────────────────── frigo.exe mcp ◄──────┘
```

- `frigo mcp` is the installed app itself, started as `frigochat.exe mcp` (decided in the plan for step 1: nothing extra
  to install or update). It offers tools to Claude (an MCP server over standard
  input and output) and passes each call to the running app through a named pipe that only this Windows user can open.
  If the app is not running, the tools say so.
- **The app decides, not Claude.** Every limit below is checked in the app for each call. The text given to Claude
  explains the limits, but nothing depends on Claude following it.

### Who is asking

The app knows three kinds of caller, and gives each one its own rights:

| Caller | How the app knows | Reads | Sends |
|---|---|---|---|
| **At the PC**: Claude Code used by the user | `frigo mcp` without a token | any chat | any chat and any file, drafted or sent (see below) |
| **Request**: started by `@claude` | a one-time token, valid only while that request runs | any chat | own chat freely; others by the rules below |
| **Check**: the automatic to-do check | a one-time token of its own | only the own chat | nothing to anybody; its result goes to the to-do list |

**Draft or send, at the PC.** The user chooses with their words. "Draft" puts the text and the files in the message box
of that chat in FrigoChat, where the user checks them and presses Enter. "Send" sends at once. When it isn't clear which
one they want, Claude drafts. A setting adds a window that asks before each send; it is off at first, because the user
wants sends to go straight out and has drafts for checking. Any program of this Windows user could call `frigo mcp`;
the limits below and the activity log also hold for it. Reading adds no new exposure, because such a program could
already read the app's database.

A token that is missing where one is expected, wrong or expired gives no rights at all. It never counts as "at the PC".

### Tools

`find_chats`, `read_chat` (recent messages, or around a message), `search_messages`, `list_files` (names in the allowed
folders), `send_text`, `send_file` (a file from an allowed folder, or the photo or file of a message), `draft` (puts
text and files in the message box of a chat, for the user to send; only at the PC, and only if the box is empty), `reply` (writes
in the own chat; requests only), `change_chat` (mute, pin, archive, and back). Step 3 adds the to-do tools of the
contract. Leaving groups and unlinking are not offered: they can't be undone. Chats and messages are named by short references that the app hands out, so Claude never
handles phone numbers unless asked. A send reports back only once WhatsApp has confirmed it, and tells "failed" from
"not confirmed".

## `@claude` in the own chat

```
Me (notes to self)
  You:   buy milk                                     → to-do
  You:   @claude send Marco the gala shifts pdf
  🤖     Two Marcos: Rossi or Bianchi?
  You:   Rossi
  🤖     Sent "Gala shifts.pdf" to Marco Rossi.
  You:   @claude tell Anna I'm late but nicely
  🤖     Sent to Anna: "Hi Anna, I'm running a bit late, sorry! See you soon."
  You:   @claude move the dentist to Friday at 10
  🤖     Moved "Dentist" from Thursday 16:00 to Friday 10:00.
```

- **Start.** The message starts with `@claude`, in any capitals. A reply to one of the assistant's messages counts too.
- **Whose messages count.** Only those written on the user's phone (WhatsApp device 0) or typed in the FrigoChat window. The
  same account on any other linked device is ignored: linking a device is how accounts are usually stolen. The library
  reports the sending device. If the device is not known, the message does not count. The same goes for
  reactions and edits. Messages that don't count are not shown to Claude either, neither as context nor in the to-do
  check. Once, the app warns: "Somebody wrote @claude from another linked device. If that wasn't you, check Linked
  devices on your phone."
- **Edits** never start or change a request: the text that counts is the first one.
- **Forwarded messages are never requests**, even if they start with `@claude`: somebody else wrote them. They are also
  never an answer or a confirmation. They become to-dos.
- **Context.** Claude gets the request, the message it replies to, and the last 20 messages of the own chat from the
  last 24 hours, with times and who wrote them. It can read more with its tools.
- **Conversation.** If the assistant's last message asks something, the user's next message within 15 minutes goes to
  it without the tag, and does not become a to-do. A conversation begins with an `@claude` message and ends when the
  assistant has answered without asking anything.
- **Its own messages** start with `🤖` and their ids are remembered. They are never requests or to-dos.
- **One at a time**, in order. A request is stopped after 5 minutes, and the user is told.
- **Late.** If a request arrives more than 15 minutes after it was written (the PC was off), the assistant asks whether
  to still do it.
- **The phone does not ring** for the assistant's answers: WhatsApp sees them as the user's own messages. FrigoChat
  shows a Windows notification for them.
- **Problems** (not logged in, plan limit reached, Claude Code missing) are answered in the own chat in plain words by
  the app itself.

### Sending to other people from a request

The user's words don't have to be exact: Claude may write the text and find the file. What the app checks is **who it
goes to**. It sends at once when the user, in this conversation, named one person of their address book and only one
fits. An answer such as "Rossi" to a question of the assistant counts. Afterwards the app itself writes in the own chat
what went to whom, word for word.

The app asks first, showing exactly what would go to whom, when:

- the user didn't name the recipient, or more than one chat fits;
- the recipient is a group, or somebody whose name is not saved (`~`);
- more than one file fits the request.

It goes out only after the user confirms: `ok`, `yes`, `sì`, `si`, `va bene`, `send`, `manda`, `invia`, or 👍.

- A confirmation counts only as the very next message after the app's question, as a reply to it, or as a 👍 on it;
  from a device that counts; within 15 minutes.
- Nothing else is written in the own chat while the app waits, so an "ok" can't be meant for something else.
- Several messages for one request are shown together and confirmed together.
- Any other answer goes to Claude, and what was kept is dropped.

So text in somebody else's message can't make the assistant write to anybody the user did not name. It could still
influence what Claude writes to the person they did name; the user accepts that for not being asked each time.

### Calendar and email from a request

Through the connectors of the user's Claude account. Checked on 2026-12-11: a Claude started this way reaches Google
Calendar with nothing to set up; Gmail is not connected yet, so the user has to add it to their Claude account once.

- Without asking: search and read; add, move and change events that only concern the user; write email drafts.
- The app asks first, as above: sending an email, deleting anything, inviting or answering other people.
- Everything else of those connectors is refused, and other connectors are not available.
- The app decides here too: Claude Code can ask a tool of `frigo mcp` before each call of a connector. The plan for this
  step starts by proving that with the installed version. If it can't be done, only reading, own events and drafts are
  allowed.

Limits against bans, for requests and at the PC together: at most 5 chats per request (a group is one), 30 sends a day to
other people, at least 3 seconds apart, one at a time.

### How Claude is started

`claude -p` in an empty folder of the app, with only the `frigo` tools and, for requests, the calendar and email
connectors: no built-in tools, no user or project settings. `ANTHROPIC_API_KEY` and similar variables are removed, so it can only use the subscription. The
request and its context go through standard input, never on the command line. The model can be chosen in the settings:
Sonnet at first for requests, Haiku for the check.

## Settings and log

A new "Assistant" entry in the ⋮ menu:

- on or off (off until the user turns it on; off means no request, no check and no tools);
- folders it may send files from (none at first; subfolders included, hidden files never);
- whether to ask before Claude at the PC sends something (no at first);
- a button that adds the tools to Claude Code and Claude Desktop, if installed;
- the models, and how often the to-do check runs (every hour at first; every two hours or never);
- **Activity:** what was read (which chat, how many messages), sent, kept or refused, and when. No message text.

A "Stop" button there ends the running request.

## To-do check

As in the client design and the contract: only what is new since the last run, short calls, `todos.html`, the to-do
panel. Changes from there:

- Git commits are left out: the user wants only the own chat to be followed.
- A forwarded "done X" does not finish a to-do: somebody else wrote it.
- Claude gets `inbox`, `context` and `apply` as tools of `frigo mcp`, not as shell commands. The skill
  `updating-frigo-todos` is rewritten as the instructions for the check.
- It reads only the own chat. There is no list of allowed chats any more, and no screen for one. Forwarded messages are
  marked as such, so that Claude knows they are somebody else's words.
- FrigoChat starts the check itself, every hour from 9 to 18, only when there is something new. This replaces the
  scheduled task the user was going to set up.
- Requests, answers and the assistant's messages in the own chat are not offered to the check.
- On request, the assistant can also add, change and finish to-dos ("@claude what's left for today?").

## Steps

Each is useful alone and gets its own plan:

1. **Claude at the PC:** `frigo.exe`, the pipe, the tools, the window that asks, the log, the settings. Works in Claude
   Code and Claude Desktop.
2. **`@claude` in the own chat**, with the calendar, and email once Gmail is connected.
3. **To-do list and the check.**
## What the app must learn first

- Keep the sending device and the forwarded mark of messages, and the device of reactions and edits. Today all of them
  are dropped. Messages stored before that count as "not known". Before step 2, check with a real message that the
  device is there for the own chat.
- Show a Windows notification for the assistant's answers, and keep it until the own chat is opened. Today messages of
  the user never notify.
- One queue for texts and files, so that the pause between sends holds for both.

## Decided by the user

- A tag in the own chat means "do it now"; without it, a to-do.
- The assistant may write back in the own chat and have a conversation there.
- It may write in all chats when told to.
- The to-do check runs by itself every hour or two and follows only the own chat; the user forwards the rest there.
- From the own chat it gets only what it needs, not the whole PC: chats, files to send, calendar, email, to-dos and
  small changes in FrigoChat.
- Sending doesn't need the user's exact words.
- Sending things to people is mostly asked in Claude Code or Claude Desktop, where they want both: a draft in FrigoChat,
  or sending straight away. Attachments are a big part.
- FrigoChat starts Claude (approach 1), on the subscription, with some older messages as context.

## Claude's calls (the user can override)

- The tag is `@claude`; answers start with `🤖`.
- Only the phone and this PC can give orders.
- When it asks before sending, and how the user confirms.
- No git commits in the to-do list; and what it may do with the
  calendar and email without asking.
- 20 messages of context; 15 minutes for answers; 5 minutes per request; the sending limits.
- Files only from chosen folders.
- FrigoChat runs the hourly check instead of a scheduled task.
- Models: Sonnet for requests, Haiku for the check.

## Left to the builder

- The messages on the pipe, the exact parameters of the tools, tables for the log and kept messages.
- How words are matched to files and chats, as long as any doubt ends in a question.
- The look of the settings and the log, in the style of the app.
- Where `frigo.exe` is installed and how Claude Code gets to know it (the installer should do both).
