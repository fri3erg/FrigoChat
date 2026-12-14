# Assistant step 1: verification

14 December 2026, installed release build, the user's own PC.

| Check | Result |
|---|---|
| `frigochat.exe mcp` without the app's help | `initialize` and `tools/list` (8 tools) answered at once, without starting the app |
| Turned off | a tool call answers that the assistant is off; nothing in the activity log |
| Added to Claude Code | `claude mcp get frigochat`: user scope, connected, the installed program |
| Added to Claude Desktop | its settings keep their other keys and gain `mcpServers.frigochat` |
| A real request | `claude -p` (Haiku, only `find_chats` and `draft` allowed) found the own chat and drafted text with a file there in 11 s; nothing was sent |
| Activity log | `find_chats, 1 chat, ok` and `draft, text, 1 file, drafted`; no text, names or file names |
| The app restarts while an assistant is connected | the next call was answered 0.6 s later; the app had been started again, hidden |
| One copy | after the restart there was one app and no leftover |
| Memory | 49 MB for the app itself, as before |

Not checked by hand: the window that asks before a send (browser checks only), and a first real send to somebody,
which is for the user to ask for.
