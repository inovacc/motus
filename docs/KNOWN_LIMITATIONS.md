# Motus known limitations
<!-- rev:017 (RFC 3339) 2026-12-18T00:39:37Z -->

- **Physical vs synthetic input.** Only the OS "injected" flag separates them. Input from other
  programs that inject (AutoHotkey, another agent) is ignored as non-human. Input through Remote
  Desktop or a VM console arrives from a driver and counts as the person's.
- **Secure desktop.** Hooks see nothing while UAC or the lock screen is up; actions are refused
  then (`session_locked`) and Windows would drop the input anyway.
- **Elevated windows.** UIPI drops input aimed at a higher-integrity window; the action fails
  with the count of events Windows accepted. Motus never elevates.
- **Capture.** GDI reads the screen as shown. A window another one covers gives its own picture
  (`PrintWindow`), without the menus and dialogs it shows in windows of their own; a window that
  draws nothing that way is refused. Minimized windows are refused, protected content is black. A capture taken immediately after typing can lag one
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
  Windows user (`%LOCALAPPDATA%\Motus\link\identity.key`). That covers a copied disk and other Windows users. A
  program running as the same user can unseal it and act as this machine toward its peers. An identity
  left half made (one of the two files missing) is an error and is not made again; there is no reset
  command yet.
- **Token storage.** The bearer token is sealed with DPAPI for the current Windows user
  (`%LOCALAPPDATA%\Motus\token.dpapi`). DPAPI protects it from other users and from a copied disk,
  not from another process running as the same user, which can unseal it; and Claude Code keeps
  the token in plain text in its own config as a header after `motus mcp setup`.
- **Control pipe.** The pipe `motus run` serves for `motus mcp stdio` is bounded by the Windows user and the
  integrity level: each end checks, before a byte is sent, that the process at the other end runs as the same
  user at an integrity level not lower than its own, and remote clients are refused. Any program running as
  that user at that level can connect and call every tool, as it could already start `motus mcp stdio`
  itself. When the other process cannot be inspected or is lower, the pipe is refused: an elevated
  `motus run` and a normal `motus mcp stdio` do not meet, and the stdio process ends with an error instead
  of starting a second engine. The pipe keeps the access list Windows gives it by default; that check is the
  barrier. The check reads the other process by its id, so a process that ends and whose id Windows gives to
  another process inside that instant would be checked in its place. A process of this user that takes the
  pipe's name before `motus run` starts keeps `motus run` from serving it (it says so and runs without it).
- **Emergency stop on disk.** The stop is the file `emergency_stop` in the data folder, so it survives a
  restart and holds for every program that uses that folder, an embedding host (`Hand`) included. A file that
  cannot be written leaves the stop on in memory only, with a warning in the log; a file whose state cannot
  be read at start counts as on; removing the file by hand while Motus runs does not lift the stop until the
  next start.
- **Reading the screen and the emergency stop.** A capture and each frame of `wait_change` check the stop
  before the pixels are read; a stop set inside that read is not seen by it. `wait_change` drops such a
  frame without comparing it; a capture already under way is returned.
- **Rate limit** is per kind, not per client: requests without the token cannot spend the
  authenticated budget, but two clients that both hold the token share one. A process opening
  connections faster than a client sends its first byte can still get that client dropped as
  the oldest of 16 waiting; 40 silent sockets delayed it 267 ms (2026-11-06).
- **Enforcement.** An agent that can also run shell commands in the same session can still drive
  the GUI without Motus; Motus cannot prevent that.
- **Tool names** use underscores (`mouse_click`), not the dotted `motus.mouse.click` of the brief:
  Claude's tool-name grammar has no dots.
- **An elevated window in front.** Motus runs without elevation, and Windows drops its input to an elevated
  window (UIPI), so input actions are refused with `elevated_window` then. Whether `windows_activate` can
  put another window in front of an elevated one depends on Windows' foreground lock; the answer reads the
  foreground back and says `foreground_refused` when it could not. The foreground is checked once before an
  action, not during it.
- **A window id is a handle.** A window closed and its handle reused between the check and the act can make
  `windows_activate` or `windows_minimize` act on the new window; the read-back then describes that one.
- **The desktop turn** belongs to a `motus mcp stdio` process (the operator agent) or a peer. An HTTP caller
  cannot hold it (each request is its own caller). A holder that keeps calling keeps it: there is no maximum
  turn length, only the 5-minute idle limit, the emergency stop and the person's input first.
- **Held keys and a panic.** `keyboard_hold_keys` releases what it held on a stop, an error or a refusal
  mid-sequence; a panic between a key-down and the release would skip the release.
- **The "who is using Motus" notification** is shown once a call passes the allow-list, the rate limit and
  the desktop turn; a call refused after that for its arguments still counts as use. A declared name is
  cleaned of control, invisible, bidirectional and the common combining-mark ranges (U+0300–036F, 1AB0–1AFF,
  1DC0–1DFF, 20D0–20FF, FE20–FE2F) and cut to 48 characters; marks outside those ranges and look-alike
  letters survive, which is why the sentence also names the caller's kind (this computer or a peer).
- **The clipboard history** is held in memory only (at most 100 entries of up to 1 MiB each), is lost when
  Motus restarts and is cleared by the emergency stop. It is one history for the machine: any local caller
  can read what another local caller copied. Reading the history does not wait for an action in progress.
  A paste interrupted after the clipboard was written leaves that text on the clipboard.
- **An update is trusted as far as the release is.** `motus update`, *Check for updates* and `install.ps1`
  check the downloaded `motus.exe` against the SHA-256 published in the same release. That catches a damaged
  download, not a release whose program and checksum were both replaced by whoever can publish to
  `inovacc/motus`. The program is not code-signed. A signature checked against a key built into Motus is
  BACKLOG M-49.
