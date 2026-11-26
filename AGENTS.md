# AGENTS.md: inovacc/motus
<!-- rev:010 (RFC 3339) 2026-11-26T15:14:07Z -->

Motus is a Rust library for Windows desktop automation by AI agents: an MCP server (HTTP on `127.0.0.1` or stdio)
and an in-process API (`motus::Hand`), where the person's own input always takes priority. What it is and how it is
embedded: [README.md](README.md). The workspace rules of `B:\platform` ([AGENTS.md](../../AGENTS.md)) apply first;
this file adds to them.

## Layout

- `src/`: the library; `src/lib.rs` is the public surface and is `#![forbid(unsafe_code)]`.
- `crates/desktop/win32/`: the Win32 bindings (input, hooks, capture, tray). All `unsafe` lives here.
- `crates/link/`: what Motus knows about the machines it trusts (package `link`): this machine's certificate with its key sealed, the peer files, the grants. Pairing runs over plain TCP; the protocol (proto/motus/link/v1/link.proto, compiled by build.rs without protoc) and its transport run over gRPC and TLS with pinned certificates (rustls, ring provider only). No command line, no dependency on the engine. The commands are in crates/cli (pair.rs, peer.rs); firewall.ps1 at the root makes the inbound rules and is run by the person, elevated.
- `crates/build/`: the Cargo governor (package `build`): job cap, target directories under one root with a marker, run records, cleanup of its own directories, a doctor, sccache, `build.toml`. No network, no command line, no dependency on the engine; `crates/cli/src/{build,target,doctor}.rs` are its commands.
- `crates/cli/`: the program `motus` (package `cli`): the command line only; it calls the library. Its commands
  are [docs/COMMANDS.md](docs/COMMANDS.md), written by `motus commands`; a test fails when the page and the
  command tree differ.
- `tests/boundary.rs`: the engine alone (`--no-default-features`) pulls no gRPC, no TLS and no command-line package, as a dependency or a build dependency.
- `examples/host.rs`: an embedding host for `Hand` and `run`.
- `demo/`: three Cargo projects the governor's demo cases build (`crates/cli/tests/demo.rs`); outside the workspace.
- Own workspace and `Cargo.lock` ([Cargo.toml](Cargo.toml)); the `server` feature (default) carries the MCP and
  HTTP dependencies. `cargo build`, `cargo test` and `cargo clippy` with no `-p` cover the three packages.

## Commands

Every command of this repository is a task of [Taskfile.yml](Taskfile.yml); `task --list` names them all.

```powershell
$env:CARGO_TARGET_DIR = 'C:\cargo-target\motus-main'
task build
task test                      # narrow: task test -- -p cli control
task lint
task lint:engine               # the engine alone, and with only `capture`
task fmt:check
task check                     # test, lint, lint:engine, fmt:check
task run -- status
```

Before a task that compiles, follow the memory verdict and the build semaphore of the global instructions; the
Taskfile takes neither. A `run` task starts the program on the real data folder unless `MOTUS_HOME` is set.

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
