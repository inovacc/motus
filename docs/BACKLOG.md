# Motus: backlog
<!-- rev:001 (RFC 3339) 2026-11-16T11:00:14Z -->

Capabilities Motus does not have yet. Defects go in [BUGS.md](BUGS.md); limitations accepted on purpose in
[KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md).

| Id | Missing capability | Found | What it settles |
|---|---|---|---|
| M-1 | `windows_minimize` and `windows_activate` (restore and bring to front, past Windows' foreground lock) on a window id from `windows_list`. Today an agent can list windows but cannot minimize one or put one in front: Win+Down is refused, and clicking taskbar buttons by position brought a third app (Sounding) forward instead of the target. | 2026-11-16, the docket and vagaluz sessions sharing the desktop by turns | The operator's turn rule (2026-11-16): during a turn, the other app is minimized and the working app is brought to the front, by the agent, without a helper outside Motus |
