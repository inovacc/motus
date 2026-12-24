# Motus
<!-- rev:017 (RFC 3339) 2026-12-11T09:59:55Z -->

Motus lets an AI agent use a Windows desktop the way a person does: it looks at the screen, finds
windows and controls, moves the pointer, clicks and types. It runs on your machine as a local
[MCP](https://modelcontextprotocol.io) server, and it stops the moment you touch the keyboard or the mouse.

- **Tools for an agent you already use.** Screen capture, window list, a map of a window's controls, pointer,
  keyboard, and actions on a control without the pointer (press, set text, select).
- **An agent of its own.** Give Motus an objective in your words (`motus do "..."`) and it carries it out,
  checking each step. This needs a credential of the model platform: see [docs/CREDENTIAL.md](docs/CREDENTIAL.md).
- **The person comes first.** Your input pauses the agent. A soft glow on the edge of the screen marks it while it acts, its colour
  saying who decided the act: blue when a harness called a tool, purple when Motus's own agent works on an objective,
  orange when the harness and that agent are talking (`indicator.colour_tools`, `colour_agent`, `colour_hybrid` in
  `config.toml`, as `#RRGGBB`). Motus shows no notification unless one is turned on in
  `config.toml`: `indicator.announce_callers` (which application is using it, "Claude Code (on this computer) is using Motus",
  again only after 5 minutes without it), `announce_acts` (the act and its mode, once per run of acts),
  `announce_notices` (what needs you; the tray menu counts it either way).
- **Local by default.** The server listens on `127.0.0.1` behind a token. Nothing leaves the machine except the
  model calls of Motus's own agent, when you use it.

Windows 10 and 11, 64-bit. Other systems are not supported.

## Two ways to use it

| | Without a credential | With the platform credential |
|---|---|---|
| Who decides the next step | Your own agent (Claude Code or any MCP client) | Motus's built-in agent |
| How you use it | The MCP tools: capture, windows, controls, pointer, keyboard | `motus do "..."`, or the tools `motus_mission_submit`, `motus_execute` and `motus_submit`: one objective, Motus does the rest |
| What it needs | Nothing beyond Motus | A key of the platform and HTTPS to it |
| Cost | None from Motus | Model calls, billed to the key's account |

The credential is optional. Without one, Motus works as an MCP server exactly as it does with one; only the
built-in agent is off, and a call that needs it answers `ai_key_missing` and does nothing. Both ways can be used
on the same machine at the same time.

`server.mode` in `config.toml` says which of the two an MCP client gets:

| Mode | Who drives | The MCP tools offered |
|---|---|---|
| `tools` | Your harness alone | Every tool except the objective ones (`motus_execute`, `motus_mission_submit` and the rest) |
| `agent` | Motus's agent; your harness sends the task and watches | The objective tools, the tools that only look (capture, windows, status), and the line of applications (`motus queue join`, `leave`) |
| `hybrid` (default) | Both together | Every tool |

A tool the mode does not offer is not listed and is refused with `tool_not_allowed`. Motus's own agent is not
limited by the mode.

In `hybrid` the two agents also talk while an operation runs: `motus_message` sends your words to one of your running
operations, its agent reads them before its next model request, and what it answers with `message_caller` is in
`messages_to_caller` of `motus_operation`. The messages live in memory while Motus runs.

**Debugger mode.** With `debug.record_prompts = true`, Motus keeps every request it sends to its model and every
answer, one file per call in `debug\prompts` under its data folder, for fine-tuning. The files are sealed for
your Windows user (DPAPI) because they hold what the model saw on the screen and what it typed. The key is never
in them, and past 2 GiB the oldest go. `motus debug` says whether it is on and how many there are;
`motus debug --export prompts.jsonl` writes them as JSON lines.

## Install

In PowerShell:

```powershell
irm https://raw.githubusercontent.com/inovacc/motus/main/scripts/install.ps1 | iex
```

or with Cargo:

```powershell
cargo install --git https://github.com/inovacc/motus --locked cli
```

Both give you `motus.exe`. Details, checksums, updating and removing: [docs/INSTALL.md](docs/INSTALL.md).

## First steps

```powershell
motus doctor      # what Motus needs from this Windows session
motus run         # serve the tools; an icon appears in the notification area
motus mcp setup   # register the server with Claude Code
```

Double-clicking `motus.exe` does the same as `motus run`, with no console window. There is one Motus per Windows
user: started again while one runs, it starts nothing more. An MCP client that launches `motus mcp stdio` joins
that Motus, and starts it in the notification area when none is running.

To use Motus's own agent, store the credential once and try it:

```powershell
Get-Clipboard | motus ai key set
motus ai check
motus do "Open Notepad and write hello"
```

A console or program Motus opens (`program_start`) answers its window and `close`: end it with `windows_close`
on that window, as its close button does. Never end it by window title (`taskkill /FI "WINDOWTITLE …"`) or by
ending `WindowsTerminal.exe`: Windows Terminal can run many windows and tabs of the person in one process, and on
2026-12-17 a `taskkill` by title ended every session of the machine (BUG-200).

Every command: [docs/COMMANDS.md](docs/COMMANDS.md). What it cannot do yet:
[docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Status

Version 0.1.1, early ([CHANGELOG.md](CHANGELOG.md) lists every version and how they are counted). It has been exercised by its authors in Windows 10 virtual machines; it has had no
independent review. Expect rough edges, and read the limitations before you rely on it.

## Use it as a library

Motus is also a Rust crate. Another program embeds the same engine:

```rust
use std::sync::Arc;

let lines: motus::Lines = Arc::new(|line| println!("{line}"));
let stop = motus::Stop::new();          // hand clones to whatever may end the server
let code = motus::run(lines, stop, motus::RunOptions { ctrl_c: false, tray: true })?;
```

| Function | What it does |
|---|---|
| `run` | serves MCP until the `Stop` handle (or Ctrl+C when `RunOptions::ctrl_c`); `RunOptions::tray` shows the notification-area icon and its menu |
| `mcp_stdio` | serves the same tools over stdin/stdout to the process that started it; no port, no token |
| `status` | whether a server listens on the configured port (`Ok(0)` yes, `Ok(1)` no) |
| `doctor` | what Motus needs from this Windows session |
| `show_config` | the configuration in effect and where it lives |
| `mcp_setup` | registers the endpoint with Claude Code; the token never reaches the line sink |

`motus::Hand` calls the same actions in process, with no server; a program that only needs it takes
`default-features = false` (`features = ["capture"]` adds `Hand::capture` and the PNG encoder). Example:
[examples/host.rs](examples/host.rs).

Nothing here prints or installs a log subscriber: output goes to the caller's `Lines`, events to `tracing`.
All `unsafe` is confined to `crates/desktop/win32`; the library root is `#![forbid(unsafe_code)]`.

## Recording

Each accepted action is recorded as a local MP4 under the Motus data directory (`[recording]` in the
configuration, on by default at 5 fps). The default retention is 30 days and 2048 MiB across completed MP4s;
Motus applies it at startup and after each recording. When size alone exceeds the cap, it removes the oldest
clips first and keeps the newest clip, even if that clip alone is larger than the cap. Retention still runs when
recording is disabled. A clip is written as a `.mp4.partial` file until FFmpeg finishes, so retention skips an
in-progress clip; abandoned partials expire by age. Change `max_age_days` and `max_total_mib` in the additive
`recording-retention.toml` file to change the limits; keeping it separate lets an older Motus read `config.toml`
if the update is rolled back. For example:

```toml
max_age_days = 30
max_total_mib = 2048
```

Recording runs `ffmpeg`, which must be on `PATH`; without it Motus works and records nothing.

## Build and check

```powershell
cargo build
cargo clippy --all-targets -- -D warnings
```

The tests run with Cargo's usual test command.

## Licence

BSD 3-Clause ([LICENSE](LICENSE)) for Motus's own code. Third-party software keeps its own terms
([THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)).
