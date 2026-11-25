# AGENTS.md: inovacc/motus
<!-- rev:001 (RFC 3339) 2026-11-25T16:14:43Z -->

Motus is a Rust library for Windows desktop automation by AI agents: an MCP server (HTTP on `127.0.0.1` or stdio)
and an in-process API (`motus::Hand`), where the person's own input always takes priority. What it is and how it is
embedded: [README.md](README.md). The workspace rules of `B:\platform` ([AGENTS.md](../../AGENTS.md)) apply first;
this file adds to them.

## Layout

- `src/`: the library; `src/lib.rs` is the public surface and is `#![forbid(unsafe_code)]`.
- `crates/desktop/win32/`: the Win32 bindings (input, hooks, capture, tray). All `unsafe` lives here.
- `examples/host.rs`: an embedding host for `Hand` and `run`.
- Own workspace and `Cargo.lock` ([Cargo.toml](Cargo.toml)); the `server` feature (default) carries the MCP and
  HTTP dependencies.

## Commands

```powershell
$env:CARGO_TARGET_DIR = 'C:\cargo-target\motus-main'
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Before a build, follow the memory verdict and the build semaphore of the global instructions.

## Boundaries

- Windows only. No other platform work starts here.
- `publish = false`: never `cargo publish`.
- No `unsafe` outside `crates/desktop/win32`.
- Typed text and screen content never go into a log, report or the step history; reports carry counts and field
  kinds only.
- A change that drives the real desktop (moves the pointer, types, records) is run only with the operator's go.
- Branches and worktrees go through Sounding (workspace rules).

## Records

- [docs/BUGS.md](docs/BUGS.md): defects to fix.
- [docs/BACKLOG.md](docs/BACKLOG.md): capabilities not built yet.
- [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md): limitations accepted on purpose (this repository's
  `ISSUES.md`).
- [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md): what was measured running, per wave, with its date.
