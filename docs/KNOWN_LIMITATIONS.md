# Motus known limitations
<!-- rev:009 (RFC 3339) 2026-11-19T04:59:12Z -->

- **Physical vs synthetic input.** Only the OS "injected" flag separates them. Input from other
  programs that inject (AutoHotkey, another agent) is ignored as non-human. Input through Remote
  Desktop or a VM console arrives from a driver and counts as the person's.
- **Secure desktop.** Hooks see nothing while UAC or the lock screen is up; actions and captures are
  refused then (`session_locked`) and Windows would drop the input anyway. A locked or disconnected session
  is read from the session's own state (WTS), not from the input desktop, which names "Default" while
  locked; if that query fails, the input-desktop rule is all there is. The idle jiggle does not run then and
  waits a full quiet period after the session returns. "Mantener activo" follows the same rule: the tray
  thread re-reads the session every 2 s, withdraws its `SetThreadExecutionState` request while the session is
  locked or away (up to 2 s after the lock), and asks again once it is back if the item is still checked.
- **Elevated windows.** UIPI drops input aimed at a higher-integrity window; the action fails
  with the count of events Windows accepted. Motus never elevates.
- **The Windows key.** Refused, except exactly `win+tab` (the task view). `win+shift+tab`,
  `win+r`, `win+d` and every other combination stay refused, and the key cannot be held in a
  sequence.
- **Activating a window.** Windows can refuse to put a window in front: an elevated window,
  or a foreground lock set by policy. `windows_activate` then reports `failed` and names the
  window that stayed in front. The fallback taps Alt once, which can open the menu bar of the
  window in front.
- **Keep awake.** "Mantener activo" asks Windows to keep the display on and moves the pointer
  a little when idle. It does not override a lock that policy imposes (a group policy
  inactivity lock, a managed screen saver with a password).
- **Capture.** GDI reads the screen as shown: a covered window shows its cover, minimized windows
  are refused, protected content is black. A capture taken immediately after typing can lag one
  frame (seen 2026-11-05: the image showed 40 of 41 characters while UI Automation already read
  41).
- **Captures around actions** are a GDI grab of the whole monitor taken right after the action
  returns, so they carry the same one-frame lag as above; the action border is excluded where
  Windows allows. Only the pure decision (which captures a call takes) and the config are unit
  tested; the grab and the image content in a tool result have not been observed headless.
- **Delivered is not done.** `completed` means Windows accepted the events. Typing is read back
  through UI Automation when the focused control exposes its text; password fields and
  controls without a text or value pattern report `not_available`, and pointer actions are
  never read back (`required`).
- **Autocorrect in the target.** An application that rewrites words as they are typed changes
  the result, and the read-back reports `mismatch`. Seen 2026-11-06: Notepad with pt-BR
  autocorrect turned English "an occasional" into "na ocasional". Motus does not undo it.
- **Typing profile** is multi-finger for every call; one- and two-finger timing exists but is
  not selectable yet.
- **Token storage.** The bearer token is sealed with DPAPI for the current Windows user
  (`%APPDATA%\motus\token.dpapi`). DPAPI protects it from other users and from a copied disk,
  not from another process running as the same user, which can unseal it; and Claude Code keeps
  the token in plain text in its own config as a header after `motus mcp setup`.
- **Rate limit** is per kind, not per client: requests without the token cannot spend the
  authenticated budget, but two clients that both hold the token share one. A process opening
  connections faster than a client sends its first byte can still get that client dropped as
  the oldest of 16 waiting; 40 silent sockets delayed it 267 ms (2026-11-06).
- **Enforcement.** An agent that can also run shell commands in the same session can still drive
  the GUI without Motus; Motus cannot prevent that.
- **Tool names** use underscores (`mouse_click`), not the dotted `motus.mouse.click` of the brief:
  Claude's tool-name grammar has no dots.
