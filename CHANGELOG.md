# Changelog

Every released version of Motus is listed here, newest first.

**How versions are counted.** Motus follows [Semantic Versioning](https://semver.org). The five packages of this
repository carry one version, changed together in their `Cargo.toml` files. While the version is `0.y.z`:

- `z` goes up for fixes and for changes that break nothing;
- `y` goes up for a new capability, or for any change that breaks a tool, a command, a configuration key or the
  stored data.

A change that a user can notice goes under **Unreleased** in the pull request that makes it. A release moves
those lines under its number and date, sets the version in the `Cargo.toml` files, and is tagged `vX.Y.Z`; the
program attached to the release is built from that tag. `motus --version` prints the number.

## Unreleased

- An acquisition that reaches a sign-in (a password field, or the source's sign-in page such as
  `accounts.google.com`) stops with `waiting_for_person`, keeps nothing of that window, and tells the person with
  a notice naming `motus acquisitions resume <id>`. Left 30 minutes without a resume, it ends
  `person_not_available`.
- An ended acquisition whose requester never confirmed delivery keeps its evidence on this machine for
  `[acquisition] spool_days` (1 to 365, 7 by default); then its readings, records and hand-off folder are
  deleted and its response says `expired`. Swept when Motus starts and at each submit. A paused acquisition
  whose evidence is gone is not taken up again.
- `[acquisition.origins]` in `config.toml` names where a source lives on this machine (`gmail =
  "http://127.0.0.1:8123"` for a local test site): an acquisition opens it and its origin checks follow it. A
  value that is not a scheme, a host and a port rejects the request with `source_not_configured`.
- An acquisition the person's input, the session lock or the emergency stop pauses ends `interrupted`
  with that cause, and `motus acquisitions resume <id>` takes it up again under the same id, once the
  desktop is free for Motus and once per pause. A requester takes up only a pause it asked
  (`motus_cancel` with `pause`, then with `resume`). The duration limit counts executing time only.
- An accepted acquisition starts on the desktop: Motus opens a new Edge window on the source's origin and runs
  the acquirer there with the platform's model, bound to that window (another window is neither listed, read
  nor acted on; input goes only while it is in front). A desktop that is paused or stopped, Edge not found or
  no AI key ends the execution `failed` with that reason, before anything is opened.

- An acquisition is taken only from a requester listed in `[acquisition.requesters]` (`sounding = ["gmail"]`)
  or admitted by the person: an unlisted requester is rejected `requester_not_admitted` and leaves an approval
  request (`motus approvals approve <id>`), which admits that requester for that source from then on. It is
  rejected `model_not_platform` when `ai.base_url` is not the platform's. `[acquisition] mark_read = "deny"`
  rejects a request that asks to open messages; with `allow` (the default) a message it opens is reported as
  marked read (`opening_marks_read`).

- `motus_submit` takes an evidence request of the contract `acquisition/1` (`acquisition`, given alone) from a
  local client that declared its name, and answers the contract's response under `acquisition`. The same
  `request_id` from the same client answers the same execution; another body is rejected `request_id_reused`.
  `motus_operation` reads an acquisition again, for its requester only, with `records_from` / `records_limit`.
  Motus does not read a source yet: an accepted request's execution ends `failed` with `acquirer_not_built`.
  The operations database moves to schema 12 (table `acquisitions`).
- An acquisition keeps what it reads and the records it builds in a spool of its own, `acquisitions/<execution_id>/`
  under the data folder (`handoff_dir` in the response). `motus_operation` pages its records; `motus_cancel` with
  `delivered: true` deletes Motus's copy once the requester took them (limitation `delivered`). The agent loop has
  an acquisition mode (tools `evidence_add`, `evidence_limit`): a record's text is lines Motus read, copied, never
  written by the model, with `content_sha256` over them; fields the model names are listed in `derived_fields`
  and kept out of the step history. The loop is not started on the desktop yet (slice A4).
- The red border stays up for a whole objective: from its first act to its end, however long the model
  thinks between acts, instead of fading between them. It goes 1.5 s after the last act (`indicator.border_linger_ms`
  now defaults to 1500, from 500), and at once on the emergency stop.
- After 30 seconds without an action, the next action that sends input opens with a gesture: the red border
  comes up and the pointer makes a fast, uneven zigzag or an oval of one or two turns that never closes, of a
  random size, then the action runs from where the pointer was. Input from the person during the gesture stops
  the action. The action's report and its step row say which gesture it was (`start_gesture`).
- One Motus per Windows user, in the notification area: `motus mcp stdio` starts it when none is running and
  sends every call to it, instead of building an engine of its own; `--own-engine` keeps the old behaviour.
  `motus run`, `motus` alone or a double click while a Motus runs start nothing more.
- `task install` installs the program from the checkout with `cargo install --locked`.
- The Motus that `motus mcp stdio` starts no longer holds the client's pipes, so the client sees the end of the
  stdio server's output when it closes.
- A failed or refused step of an objective keeps the tool's reason (`detail`, at most 300 characters), and
  `motus operations show` prints it under the step as `why:`.
- `motus ai key set` at a terminal takes the key typed or pasted, showing `aik_` and four characters and masking
  the rest, instead of refusing it; a stored key is named as `aik_` with four characters at each end.

## 0.1.1 - 2026-12-03

- An objective that meets an elevated window (Device Manager, for example) is told `elevated_window` when it tries to act on it, instead of being sent to read it again.
- Motus's model calls trust the Windows certificate store in addition to the built-in roots, and honour HTTPS_PROXY/NO_PROXY and the Windows system proxy when MOTUS_AI_PROXY is not set; a failed certificate or proxy is reported as 	ls: or proxy:.

## 0.1.0 - 2026-12-03

The first public version.

- The MCP server on `127.0.0.1` (Streamable HTTP behind a token) and over stdio: screen capture, the window list,
  the map of a window's controls, pointer, keyboard, and actions on a control without the pointer.
- The person comes first: keyboard or mouse input pauses the agent; a red border marks the screen from half a
  second before an action to half a second after it; a tray icon says who is using Motus.
- Motus's own agent, optional, with a credential of the model platform: `motus do`, `motus_execute`,
  `motus_submit`; operations that can be paused, resumed and cancelled; scheduled jobs; approval by the person of
  what the policy refuses.
- The credential is stored from the tray menu or with `motus ai key set`, sealed with Windows DPAPI.
- Double-clicking `motus.exe` starts the server with the tray icon and no console window.
- Installation by a PowerShell script from the GitHub release, or with `cargo install --git`.
- AutoItX 3.3.18.0 travels inside the program under the AutoIt licence, whose text is in the repository and
  attached to the release.
