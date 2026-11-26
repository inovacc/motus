# Motus known limitations
<!-- rev:009 (RFC 3339) 2026-11-26T03:45:12Z -->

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
- **Typing a file into an editor.** `keyboard_type_file` presses Enter for each line break and
  Tab for each tab, as a person would. An editor that indents the new line, closes brackets or
  completes words as they are typed (VS Code, most IDEs) adds to what the file holds, and the
  read-back reports `mismatch`. Plain-text targets (Notepad) receive the file as it is. Files
  are limited to 64 KiB of UTF-8 text; at a human rhythm that is already hours of typing.
- **Typing profile** is multi-finger for every call; one- and two-finger timing exists but is
  not selectable yet.
- **Link key.** The private key of this machine's link certificate is sealed with DPAPI for the current
  Windows user (`%APPDATA%\motus\link\identity.key`). That covers a copied disk and other Windows users. A
  program running as the same user can unseal it and act as this machine toward its peers. An identity
  left half made (one of the two files missing) is an error and is not made again; there is no reset
  command yet.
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
