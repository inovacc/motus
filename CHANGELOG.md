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
