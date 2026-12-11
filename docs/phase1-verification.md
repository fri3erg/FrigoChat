# Phase 1 verification

11 December 2026, version 0.1.0, release build installed with the NSIS installer on the target laptop.

| Check | Target | Result |
|---|---|---|
| First start after installing, until the window shows | chat list < 1 s | 1.3 s to the window (the list itself was not timed) |
| Idle memory, private working set of the app and its WebView2 processes | < 150 MB | 131 MB |
| Installer | 1 file | 9.8 MB; adds Start menu and desktop shortcuts and an uninstaller |
| Second start | one copy | shows the window of the running copy |
| Closing the window | goes on in the tray | yes; `--quit` or the tray menu ends it |
| Group message | delivered | yes |
| Notifications | shown, gone when read | yes |
| Search | quick | 17 ms over 23,773 indexed messages |

Still to be checked by the user: start with Windows after a restart without a QR code, messages that arrived while the
PC was off, reading a chat on the phone clears it here, a click on a notification opens its chat.
