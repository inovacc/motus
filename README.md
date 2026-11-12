# motus
<!-- rev:002 (RFC 3339) 2026-11-12T22:51:48Z -->

Windows desktop automation for AI agents, as a Rust library: a local MCP server (Streamable HTTP
on `127.0.0.1`) whose tools capture the screen, list windows, move and click with a human-like
pointer path and type at a human rhythm, and which stops the moment the person touches the
keyboard or mouse. Windows only.

The command-line face is `motus.exe` in `inovacc/monorepo` `apps/motus`; another application
embeds the same engine:

```rust
use std::sync::Arc;

let lines: motus::Lines = Arc::new(|line| println!("{line}"));
let stop = motus::Stop::new();          // hand clones to whatever may end the server
let code = motus::run(lines, stop, motus::RunOptions { ctrl_c: false })?;
```

| Function | What it does |
|---|---|
| `run` | serves MCP until the `Stop` handle (or Ctrl+C when `RunOptions::ctrl_c`) |
| `status` | whether a server listens on the configured port (`Ok(0)` yes, `Ok(1)` no) |
| `doctor` | what Motus needs from this Windows session |
| `show_config` | the configuration in effect and where it lives |
| `mcp_setup` | registers the endpoint with Claude Code; the token never reaches the line sink |

Nothing here prints or installs a log subscriber: output goes to the caller's `Lines`, events to
`tracing`. All `unsafe` is confined to `crates/desktop/win32`; the library root is
`#![forbid(unsafe_code)]`.

What runs and what was seen: [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md). What it cannot do:
[docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

Licence: BSD 3-Clause ([LICENSE](LICENSE)).

## The organization index

This repository is listed in [`inovacc-shared/.github-private`](https://github.com/inovacc-shared/.github-private) (`CATALOG.md`, `AGENTS.md`). Every
change here that alters what that index says about it — a crate added, removed or renamed, a feature flag, a build
requirement, the licence, its state, a consumer, the documents to read first — is reflected there in the same piece
of work ([CONTRIBUTING.md §1](https://github.com/inovacc-shared/.github-private/blob/main/CONTRIBUTING.md#1-the-rule-every-change-is-reflected-here)). The work is not finished while the index is stale.
