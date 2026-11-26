# motus
<!-- rev:004 (RFC 3339) 2026-11-26T13:02:43Z -->

Windows desktop automation for AI agents, as a Rust library: a local MCP server (Streamable HTTP
on `127.0.0.1`, or stdio for one parent process) whose tools capture the screen, list windows,
move and click with a human-like pointer path and type at a human rhythm, and which stops the
moment the person touches the keyboard or mouse. Windows only.

The program `motus` is the package `crates/cli` of this repository (`cargo run -p cli -- status`);
its commands are listed in [docs/COMMANDS.md](docs/COMMANDS.md). Another application embeds the
same engine:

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
`default-features = false` (the `server` feature carries the MCP and HTTP dependencies; `features = ["capture"]`
adds `Hand::capture` and the PNG encoder, nothing of the server). A program that runs beside the server in its
process passes `motus::Extension`s to `motus::run_with` and calls the tools through the `EngineHandle` it is given,
naming the `motus::Caller`. Example:
[examples/host.rs](examples/host.rs).

Nothing here prints or installs a log subscriber: output goes to the caller's `Lines`, events to
`tracing`. All `unsafe` is confined to `crates/desktop/win32`; the library root is
`#![forbid(unsafe_code)]`.

Each accepted agent action is recorded as a local MP4 under the Motus data directory
(`[recording]`, on by default at 5 fps). Recording runs `ffmpeg`, which must be on `PATH`.

Build and test: `cargo build`, `cargo test`, `cargo clippy --all-targets -- -D warnings`.

What runs and what was seen: [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md). What it cannot do:
[docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

Licence: BSD 3-Clause ([LICENSE](LICENSE)).
