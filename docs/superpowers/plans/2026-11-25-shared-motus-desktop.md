# Shared Motus Desktop Implementation Plan
<!-- rev:001 (RFC 3339) 2026-11-25T00:18:46Z -->

> **For agentic workers:** Required sub-skill: use `superpowers:executing-plans` to implement this plan task by task.

**Goal:** Make one central Motus process serve multiple chat clients through a fair task queue, local clipboard tools, and a paired phone inbox for operator comments.

**Architecture:** `motus run` owns one engine and serves MCP over loopback HTTP and a Windows named pipe. `motus mcp stdio` relays the host's MCP stream to that central process; per-client task leases serialize a whole desktop task. A separate authenticated LAN-only web inbox lets the operator address a comment to a repository/session, which is returned with the next task acquisition before desktop access.

**Tech Stack:** Rust 2024, Tokio named pipes, rmcp async read/write transport, Hyper, Windows clipboard APIs in `win32`, DPAPI-protected local history.

**Spec:** `docs/superpowers/specs/2026-11-24-shared-motus-desktop-design.md`

## Global Constraints

- Windows only; current-user local named pipe and same-private-LAN phone access.
- Keep the MCP desktop-control endpoint loopback-only; the phone service is separate and comment-only.
- A stdio client must not create a second desktop engine or input monitor.
- Every desktop and clipboard operation requires a FIFO task lease; the lease releases explicitly, on disconnect, or after five minutes with no request.
- Clipboard history records only explicit Motus copy/read calls, stores at most 100 Unicode-text entries, and protects them with current-user DPAPI.
- Keep all native Windows clipboard and named-pipe operations behind safe wrappers; do not log clipboard content.
- Do not add or run automated tests for this task. Run Motus itself through the documented runtime acceptance path and report the raw observations.

## Review Focus

1. A client disconnects while owning a lease or waiting in FIFO; a later client must acquire without a stale owner or ticket.
2. A lease expires after five minutes idle while a task is paused; subsequent desktop calls must require reacquisition.
3. The central process is absent, or a named-pipe client disconnects mid-frame; stdio must exit cleanly and must not create a local engine.
4. A refused paste occurs while human input has priority; it must leave the current clipboard unchanged and must not persist copied text in the action journal.
5. An unpaired LAN client tries to list sessions or post a comment; both operations must be refused, and pairing grants no desktop-control route.

---

### Task 1: Shared task coordinator and operator inbox

**Files:**
- Create: `src/coordination.rs`
- Create: `src/operator_inbox.rs`
- Modify: `src/config.rs`, `src/engine.rs`, `src/mcp.rs`, `src/desktop.rs`, `src/lib.rs`

**Interfaces:**
- `ClientSession`: one opaque session ID and an optional repository label set by `desktop_acquire`.
- `TaskCoordinator::acquire(client_id, repository) -> LeaseGrant`: FIFO wait until the caller owns the task lease; return the lease ID and pending comments for the repository.
- `TaskCoordinator::release(client_id, lease_id)`, `TaskCoordinator::check_and_renew(client_id)`, `TaskCoordinator::disconnect(client_id)`, and `TaskCoordinator::queue_status(client_id)`.
- `OperatorInbox::post(target, text)`, `OperatorInbox::pending(repository, session_id)`, and `OperatorInbox::mark_delivered(ids)`; retain pending comments across process restarts.
- `MotusMcp` receives shared state plus one `ClientSession`; `desktop_acquire`, `desktop_release`, and `desktop_queue` are public MCP tools. Every desktop/clipboard tool checks lease ownership before reading or changing the desktop.

- [ ] Add the FIFO lease state, unique tickets, lease renewal, disconnect cleanup, and five-minute inactivity expiry.
- [ ] Add local comment storage addressed by repository or session ID; deliver each comment once when a matching task acquires the desktop.
- [ ] Gate existing desktop tools through the shared coordinator and include pending comments in the successful `desktop_acquire` result.
- [ ] Update the MCP instructions and README to require acquire, inspect returned operator comments, perform the task, and release.
- [ ] Run Motus and exercise two independent MCP sessions: first acquires, second waits; release the first and observe the second acquire. Exercise disconnect cleanup using the same running program.
- [ ] Commit `feat: serialize Motus desktop tasks and deliver operator comments`.

### Task 2: Central named-pipe MCP server and stdio relay

**Files:**
- Create: `src/pipe.rs`
- Create: `crates/desktop/win32/src/pipe.rs`
- Modify: `src/app.rs`, `src/server.rs`, `src/engine.rs`, `src/mcp.rs`, `crates/desktop/win32/src/lib.rs`, `Cargo.toml`

**Interfaces:**
- `pipe::serve(shared_state, shutdown)` accepts multiple clients and serves the same `MotusMcp` API over each named-pipe stream.
- `win32::pipe::server(name)` creates a named-pipe listener with access limited to the current Windows user; `win32::pipe::connect(name)` opens its client.
- `mcp_stdio` relays bidirectionally between stdin/stdout and the central named pipe; it reports a clear error if `motus run` is not present.
- `motus run` starts HTTP and named-pipe listeners over the same `Arc<ServerState>` and shuts both down with the existing `Stop` handle.

- [ ] Implement and wire the current-user named-pipe wrapper and central accept loop using rmcp's async read/write transport.
- [ ] Replace the per-process engine creation in `mcp_stdio` with a transparent MCP stream relay; keep protocol bytes on stdout and diagnostics on stderr.
- [ ] Run one central process plus two separate stdio client processes; confirm both initialize and list the same Motus tools, then acquire/release through the shared queue.
- [ ] Commit `feat: route Motus stdio through the central named pipe`.

### Task 3: Explicit clipboard tools and encrypted local history

**Files:**
- Create: `src/clipboard.rs`
- Create: `crates/desktop/win32/src/clipboard.rs`
- Modify: `src/config.rs`, `src/engine.rs`, `src/desktop.rs`, `src/mcp.rs`, `crates/desktop/win32/src/lib.rs`

**Interfaces:**
- `win32::clipboard::read_text() -> Result<String, ClipboardError>` and `write_text(&str) -> Result<(), ClipboardError>` expose Unicode text only.
- `ClipboardHistory::record(text)`, `recent(limit)`, `get(id)`, and `clear()` maintain at most 100 entries at `%APPDATA%\motus\clipboard-history.jsonl`; each entry is DPAPI protected.
- MCP tools: `clipboard_copy(text)`, `clipboard_read()`, `clipboard_history(limit)`, `clipboard_paste(history_id?)`, and `clipboard_clear_history()`.
- Paste with a history ID sets that entry as the current clipboard only after lease and human-priority checks, then sends Ctrl+V through Motus's action path. Paste without an ID uses the current clipboard.

- [ ] Add safe Unicode clipboard wrappers and explicit local history persistence with DPAPI; errors do not emit clipboard text to logs.
- [ ] Add MCP copy/read/history/paste/clear tools; exclude text from operation and step journals.
- [ ] Run the central app and exercise explicit copy, read, history lookup, selected-entry paste into a disposable text field, and clear. Preserve the operator's prior clipboard contents around the manual run.
- [ ] Commit `feat: add explicit clipboard tools and protected history`.

### Task 4: Paired mobile comment inbox and tray address

**Files:**
- Create: `src/mobile.rs`
- Create: `src/assets/mobile-inbox.html`
- Create: `crates/desktop/win32/src/network.rs`
- Modify: `src/config.rs`, `src/app.rs`, `src/coordination.rs`, `crates/desktop/win32/src/tray.rs`, `crates/desktop/win32/src/lib.rs`

**Interfaces:**
- A separate mobile service binds only to private LAN IPv4 addresses, independent of the loopback MCP listener.
- Routes: `GET /` serves the mobile page; `POST /api/pair` exchanges a short-lived code for a comment-only session; `GET /api/clients` lists repository/session labels and queue state; `POST /api/comments` posts to a repository or session inbox.
- `TrayEvent::ShowMobileAddress` opens a dialog containing the current LAN URL and pairing code. The service never exposes MCP desktop-control methods.

- [ ] Implement the mobile page, one-time pairing, short-lived authenticated comment-only API, request-size limits, and per-IP pairing rate limits.
- [ ] Bind only private LAN addresses and expose those addresses and the pairing flow through a new tray item.
- [ ] Run the central app, pair a browser client on the same machine, list sessions, post a comment, then acquire from a matching MCP session and observe that comment before desktop access. Leave the actual smartphone connection for the operator to inspect if this environment has no phone attached.
- [ ] Commit `feat: add paired mobile operator inbox`.

### Task 5: Runtime integration, documentation, and publication

**Files:**
- Modify: `README.md`, `docs/WAVE_STATUS.md`, `docs/KNOWN_LIMITATIONS.md`
- Update the local CLI consumer's Motus submodule pointer only after this library branch has a commit.

- [ ] Update the usage guide with the central process lifecycle, queue acquire/release, phone pairing, comment delivery, clipboard tools, and privacy limits; refresh revision markers on edited living docs.
- [ ] Install the CLI from the updated local submodule into the normal Cargo root after closing only the old Motus binary that blocks replacement; run the central app and the runtime acceptance path without running automated tests.
- [ ] Inspect `git diff --check`, the local server output, the two-client queue observations, the clipboard behavior, and the paired web inbox result; report any smartphone-only step the environment could not exercise.
- [ ] Commit the docs/integration changes, push `feat/clipboard-history` to `inovacc/motus`, and report the remote branch URL and any behavior still unproven.
