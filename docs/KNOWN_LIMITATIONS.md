# Motus known limitations
<!-- rev:007 (RFC 3339) 2026-11-25T02:23:56Z -->

- **Physical vs synthetic input.** Only the OS "injected" flag separates them. Input from other
  programs that inject (AutoHotkey, another agent) is ignored as non-human. Input through Remote
  Desktop or a VM console arrives from a driver and counts as the person's.
- **Secure desktop.** Hooks see nothing while UAC or the lock screen is up; actions are refused
  then (`session_locked`) and Windows would drop the input anyway.
- **Elevated windows.** UIPI drops input aimed at a higher-integrity window; the action fails
  with the count of events Windows accepted. Motus never elevates.
- **Capture.** GDI reads the screen as shown: a covered window shows its cover, minimized windows
  are refused, protected content is black. A capture taken immediately after typing can lag one
  frame (seen 2026-11-05: the image showed 40 of 41 characters while UI Automation already read
  41).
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
- **Shared-session acceptance is incomplete.** The code has a FIFO task lease, central named-pipe
  MCP listener, and stdio relay, but the two-client lease handoff and disconnect/expiry paths have
  not been exercised end to end in the current runtime session. A successful MCP initialization
  alone does not establish those behaviors.
- **Mobile inbox acceptance is incomplete.** The app serves a separate LAN comment inbox and
  rejects an unpaired `/api/clients` request (HTTP 401 in the observed local runtime). Pairing,
  listing paired sessions, posting a comment, and delivering it on the next matching
  `desktop_acquire` were not exercised; phone behavior remains unproven.
- **Clipboard operations are explicit, not global history.** Only Motus `clipboard_copy` and
  `clipboard_read` calls create entries. Background clipboard changes are not collected. The
  available MCP tools are `clipboard_copy`, `clipboard_read`, `clipboard_history`, and
  `clipboard_paste`; there is no MCP clear-history tool in this version. Actual clipboard reads,
  writes, and paste into a target application were not exercised in the observed runtime session.
- **Screen recordings contain screen content.** Recording is enabled by default and captures the
  target monitor during accepted actions when the recorder is available. Files stay in Motus's
  local data directory. `actions_history` exposes paths when available, and typed text is excluded
  from the sanitized action-step journal; the video itself may still show sensitive content.
- **Action recording was not exercised end to end.** The code and tray state include the recording
  path and a red recording indicator, but this runtime session did not inspect a generated video
  or observe the icon during an action.
