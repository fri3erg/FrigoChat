# To-do check: verified on the real account

2026-12-14, FrigoChat built from branch `assistant-step1`, schema 9, Claude Code 2.1.76 on the subscription.

| Step | Result |
|---|---|
| Probe: the check's exact `claude -p` flags with an empty MCP config, prompt "Say ok." | "Ok.", exit 0 |
| First install: the check started the copy for assistants, which open Claude programs kept at an older version | The old copy didn't pass the token on; the tools were refused and the log still said "done". Fixed: the check starts the installed app itself, and a check that saves nothing is logged as failed |
| Own chat: "ricordami di comprare il latte domani alle 18", then a check | inbox 5 messages, apply "added 4"; the test to-do is a `reminder` due 2026-12-15T18:00; `Documents\todos.html` written |
| Own chat: "fatto il latte", then a check | inbox 1 message, apply "done 1"; the test to-do is done and gone from `todos.html` |
| Activity list | Only actions, counts and results (`inbox 5 messages`, `apply added 4 …`, `check done`); no message or to-do text |

The checks were started by the app's own scheduler (the "last check" time was cleared to run them at once), so the
schedule, the token on the pipe, the three tools and `apply` were all exercised end to end.
