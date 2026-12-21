# Motus as one product: desktop, link between machines, and builds

*   **Author:** Dyam Marcano
*   **Status:** Reviewed draft (eight Goldfish reviewers, 2026-11-25); waiting for the operator's approval
*   **Date:** 2026-11-25
*   **Review record:** [motus-one-product.review.md](motus-one-product.review.md)

--------------------------------------------------------------------------------

## Overview

Motus drives one Windows desktop for AI agents. This design makes Motus one product with three capabilities:

1. **Desktop**: capture, pointer and keyboard on this machine (exists today).
2. **Link**: the operator's machines pair with each other, authenticate with mutual TLS, exchange messages, hand
   each other tasks and, with a grant, call each other's desktop tools.
3. **Build**: run Cargo under a governor (job cap, target directory outside the project, sccache, run records,
   cleanup), on this machine or on a paired one.

Capabilities 2 and 3 exist today as working logic in a separate product (called "the source" below). Its logic is
re-homed into this repository: file by file, renamed, adapted to Motus's rules (edition 2024, `unsafe` only in the
Win32 crate, no output except through the caller's sink). It is not a git merge and it carries no legacy readers.

## Decisions already taken by the operator (2026-11-25)

| # | Decision | Operator's words (translated) |
|---|---|---|
| OD-1 | One product, named Motus. The source's name appears nowhere in it. | "I do not want the name of that application or library to appear … the commercial name of the whole product will be Motus." |
| OD-2 | Everything is new: own protocol, labels, certificates, folders, ports, variables, commands. No migration, no compatibility. Machines pair from zero. | "Everything new." |
| OD-3 | Two Motus instances; one can pass a demand or hand control to the other; communication, connection and remote build come inside Motus. | "I have two instances of Motus. I can pass it a demand or pass control to another instance." |

The source, Commander (which embeds it) and the second machine that runs it today are not touched by this work.

## Glossary

One term per thing; the document uses no synonyms for these.

| Term | Meaning |
|---|---|
| machine | A Windows computer where `motus run` is running. |
| peer | Another machine this one has paired with. |
| target | The machine a call acts on. |
| sender | The machine a call comes from. |
| caller | Who invoked a tool on a machine: `Local` (an agent on this machine), `Peer` (a paired machine) or `Task` (the process Motus started for a task). |
| agent | An AI agent session (for example one Claude Code session). Nothing else is called an agent. |
| agent host | The program an agent runs in (Claude Code, Codex). |
| engine | The part of the `motus` library that owns the hooks, the scheduler, the emergency stop and the journal. |
| link | The authenticated connection between two paired machines. |
| grant | One permission a machine gives a peer. |
| task | A piece of work one machine hands to another, carried out there by a process Motus starts. |
| capture | One still image of a screen, window or region. |
| the person | The human at the keyboard of a machine. |
| emergency stop | The tray's "Pause agents": every caller is refused until "Resume agents". |
| mTLS | Mutual TLS: both ends present a certificate. |
| DPAPI | Windows Data Protection API; seals bytes for the current Windows user. |

## The Problem

The operator works with AI agents on two Windows machines. Today:

- An agent on machine A cannot ask anything of machine B through Motus. Motus listens only on `127.0.0.1`.
- Pairing, messages and remote builds exist, but in another product with another install, config folder and command
  set. The operator wants one product (OD-1).
- When work belongs on the other machine (the application runs there, the build is faster there), the operator
  carries it by hand.

Three defects of today's engine stand in the way and are fixed first, because a second machine makes each worse:

- An agent that connects through `motus mcp stdio` gets its own engine (`src/app.rs:124-127`). The tray's emergency
  stop does not reach it, and its actions can interleave with another engine's ([BUG-008](../BUGS.md)).
- A tool call whose future is dropped (client cancel, connection lost) leaves the action running on its blocking
  thread while the scheduler turn is released (`src/desktop.rs:498`, `:543`) ([BUG-009](../BUGS.md)).
- A capture does not pass through the engine: it ignores the emergency stop and leaves no record
  (`src/mcp.rs:253-273`) ([BUG-010](../BUGS.md)).

## Goals

Each goal names the check that decides it.

| Goal | Statement | Check |
|---|---|---|
| G1 | One workspace, one binary `motus`. A program that embeds only the engine (`default-features = false`) compiles no gRPC and no TLS code. | `tests/boundary.rs`: `cargo tree -p motus --no-default-features -e normal` names none of tonic, prost, rustls, ring, rcgen. |
| G2 | Two machines on one local network pair with one command each and a compared nine-digit code. No file is carried by hand; no private key crosses the network. | CUJ 1 observed on two machines; an in-process test asserts the private key bytes never appear in what is sent. |
| G3 | A peer holds only the grants the person gave it, and the pairing prompt shows the fixed sentence of each grant. | Unit test: the prompt text equals the grant table of this document; a call without its grant returns `grant_missing:<grant>`. |
| G4 | A message and a task can be sent to a peer; a task has an id, a state, a timeout and a result summary. | CUJ 2 and CUJ 6 observed on two machines. |
| G5 | Cargo runs under the governor locally and on a peer, and the target never exceeds its own job cap. | CUJ 4; unit test: effective jobs = min(request, target policy). |
| G6 | A peer's desktop tools are reached through one MCP server per peer. The person at the target sees which peer acts, can stop that peer, and their input pauses it. | CUJ 3 observed on two machines with a person at the target. |
| G7 | The target records every call from a peer and no record line holds typed text or pixels. | Test: after N calls `remote.jsonl` has N lines and none contains the typed string. |
| G8 | Every refusal and every outcome carries a fixed code. | Test: one case per row of the code table; a tool or method with no row fails the test. |
| G9 | The source's name appears in no tracked file. | `tests/boundary.rs` greps `git ls-files` content, case-insensitive, with the needle assembled at runtime. |
| G10 | One engine per machine: every caller passes the same scheduler, emergency stop, rate limit and record. | Test: with `motus run` up, a call through `motus mcp stdio` is refused under the emergency stop. |

## Non-Goals

*   Reading anything of the source's installation (config, certificates, pairings, variables, logon entry).
*   Changing Commander or the machine that runs its agent.
*   Handing over a task that is already in progress on the sender.
*   Desktop control of a locked session: the target answers `session_locked`. Messages, tasks and builds still work.
*   A relay or any design for machines that are not on one local network. (A VPN that uses private addresses is not
    distinguishable by address; see "Admission".)
*   A grant that a peer can pass on to a third machine.
*   Running builds or tasks as a separate low-privilege Windows user. The grant text states the trust openly.
*   Linux or macOS (deferred: Windows first); the ssh transport; splitting one build across several machines.
*   Live screen streaming; a console dashboard; a local web page; a graphical pairing prompt.
*   The source's bridge into a running Claude Code session through its local pipe (rejected, see Alternative K).

## Decisions this document takes (the operator can overturn any of them)

*   **AD-1. A task is carried out by a process Motus starts** (the runner), configured once by the person at the
    target. The earlier draft's inbox is dropped. Reason: an inbox needs an agent that polls and nothing starts it;
    the runner also removes the per-peer MCP servers from the process that carries a task.
*   **AD-2. Scope kept in full for what OD-3 names**: messages, tasks, remote desktop, remote builds. The pieces
    no journey uses are a last tier (D9) the operator may drop: remote binary update, the plugin writer for three
    agent hosts, the installer, LAN discovery, cache warm-up, pulling a bundle back, pushing an environment pack.
*   **AD-3. Three new packages instead of eight**; one gRPC service instead of six; four grants instead of eight;
    one listening port plus a pairing port instead of three.
*   **AD-4. Recording stays on for peer calls**, under one retention cap for all clips.
*   **AD-5. `rustls` with the `ring` provider** (the other provider needs cmake and NASM on Windows).

## Critical User Journeys (CUJs)

### CUJ 1: Pair two machines

*   **Given**: `motus run` on machines A and B, same local network, never paired.
*   **When**: the person at B runs `motus pair listen`; it prints B's host name and addresses. The person at A runs
    `motus pair dial <B's host name or address>`. Both screens show a nine-digit code. Each person types `yes` if
    the codes match, then answers which grants the other machine gets.
*   **Then**: `motus peer list` on each machine shows the other with exactly the grants given; B's pairing port is
    closed (a second `motus pair dial` from A fails with `unreachable`); `motus link status` on A shows B reachable.

### CUJ 2: Hand a task to the other machine

*   **Given**: A paired with B; B gave A `full`; B's `tasks.toml` names a runner.
*   **When**: the person at A runs `motus task send --peer B "<text>"`.
*   **Then**: A prints a task id and `queued`. On B the runner starts with the text on its standard input.
    `motus task show <id>` on A reaches `done` with a summary of at most 4 KiB, or `failed` with the runner's exit
    code. Every step the runner's agent takes on B's desktop carries that task id in B's step history.

### CUJ 3: Use the other machine's desktop for a spot check

*   **Given**: A paired with B; B gave A `screen` and `desktop`; B's session is unlocked and B's tray is up.
*   **When**: an agent on A calls `screen_capture`, then `mouse_click` with that capture's `view_id`, on the
    `motus-B` MCP server.
*   **Then**: B's tray shows "A is acting"; the action border appears on B; the click lands on B.

### CUJ 3b: The person at the target takes over

*   **Given**: CUJ 3, with a long `keyboard_type_text` from A in progress on B.
*   **When**: the person at B moves the mouse.
*   **Then**: A's call returns status `interrupted`, code `human_paused`, with the count of characters typed.

### CUJ 3c: The person at the target stops one peer

*   **Given**: CUJ 3, with a call from A in progress.
*   **When**: the person at B picks "Stop A" in the tray.
*   **Then**: the call in progress returns code `stopped_by_person`; A's next desktop or capture call returns
    `peer_suspended`; A's messages still arrive; after a restart of Motus on B, A is still suspended.

### CUJ 4: Build on the other machine

*   **Given**: A paired with B; B gave A `full`; `git` is on both machines' `PATH`; the repository on A is clean.
*   **When**: on A, `motus build --on B --release`.
*   **Then**: B runs the real `cargo build --release` under its governor; output lines appear on A as they are
    produced; A exits with Cargo's exit code; B's run record shows `jobs` no higher than B's cap; both run records
    carry the same task id.

### CUJ 5: Embed only the engine

*   **Given**: a program depending on `motus` with `default-features = false`.
*   **When**: it builds.
*   **Then**: G1's check passes and `motus::Hand` works as today.

### CUJ 6: Send a message

*   **Given**: A paired with B; B gave A `message`.
*   **When**: on A, `motus msg send --peer B "<text>"`; on B, `motus msg list --wait`.
*   **Then**: B prints the message with A's name; `motus link log` on B shows the call.

### Traceability

| Goal | Journey | Deliverable |
|---|---|---|
| G1 | CUJ 5 | D1a |
| G2 | CUJ 1 | D3, D4 |
| G3 | CUJ 1 | D3, D4, D5b |
| G4 | CUJ 2, CUJ 6 | D5b, D6 |
| G5 | CUJ 4 | D2a, D8 |
| G6 | CUJ 3, 3b, 3c | D7a, D7b |
| G7 | CUJ 6, CUJ 2 | D5b |
| G8 | CUJ 3b, 3c | D0b, D5a |
| G9 | none (repository property) | D1a |
| G10 | CUJ 3c | D0b, D1b, D1c |

## Technical Plan (Architecture)

### Packages

```text
motus/                package "motus": the engine, Hand, the MCP server (feature "server")
  crates/
    desktop/win32/    all unsafe: input, hooks, capture, tray, DPAPI, free disk space
    link/             identity, peers, grants, pairing, the protocol (generated gRPC types), client, server transport
    build/            the Cargo governor: policy, job cap, managed target directories, sccache, run records, cleanup, bundles
    cli/              the binary "motus": every command, and the node (what a running machine offers its peers)
```

Dependency direction (an arrow reads "depends on"):

```text
cli ──► motus (feature "server") ──► win32
 ├──► link ──► win32 (DPAPI only)
 └──► build ──► win32 (free disk space only)
motus (default-features = false) ──► win32
```

`motus` depends on neither `link`, `build` nor `cli`. The boundary is the package graph, not a Cargo feature,
because features unify across one build. `build` has no network dependency, so the governor's tests compile
without tonic. `link` has no `clap`. A further split waits for a second consumer.

### The seam between the library and the node

The library builds the engine, the MCP server and the tray inside `app::run` (`src/app.rs:12-87`), and only one
input-hook monitor may exist per process (`crates/desktop/win32/src/activity.rs:89-95`). The node therefore runs
inside the `motus run` process and receives a handle; it never builds an engine. The library gains (shape; final
names are fixed in D1b):

```rust
pub enum Caller { Local { session: String }, Peer { name: String }, Task { peer: String, task_id: String } }

#[derive(Clone)]
pub struct EngineHandle { /* private */ }
impl EngineHandle {
    pub async fn call(&self, tool: &str, arguments: serde_json::Value, caller: Caller) -> ToolOutcome;
    pub fn tools(&self) -> Vec<ToolInfo>;            // name, description, JSON schema
    pub fn stop_caller(&self, peer: &str);            // cancels that peer's operations in progress
    pub fn state(&self) -> tokio::sync::watch::Receiver<DesktopState>;
    pub fn tray(&self) -> Option<TrayHandle>;         // None when no tray is up
}

pub trait Extension: Send + 'static {
    fn start(self: Box<Self>, engine: EngineHandle, stop: Stop) -> BoxFuture<'static, Result<(), Error>>;
}

pub fn run_with(lines: Lines, stop: Stop, options: RunOptions, extensions: Vec<Box<dyn Extension>>) -> Outcome;
```

`run(lines, stop, options)` keeps its signature and calls `run_with` with no extension, so embedders
(`examples/host.rs`) do not change.

`EngineHandle::call` does not go through the rmcp router: `ToolRouter::call` needs a request context whose `Peer`
constructor is `pub(crate)` in rmcp 3.5.1. Motus owns a dispatch table instead: `tools::dispatch(name, arguments,
caller)` parses into the existing `*Args` structs and calls the tool bodies, which move out of the `#[tool]`
methods in `src/mcp.rs`. The `#[tool]` methods become one-line wrappers that pass `Caller::Local`. For a `Peer`
caller the arguments are parsed with unknown fields rejected, so an argument the target does not know is an error,
never silently dropped.

What `dispatch` enforces for every caller, in this order: the tool allow-list of the caller kind; a rate limit per
caller (the numbers the HTTP layer uses today for a valid token: bursts of 60, 30 per second; the HTTP layer keeps
its own limit for requests without a token); the engine's state; idempotency keys and `actions_*` results scoped to
the caller; the step record with the caller in it.

### One engine per machine

`motus run` owns the engine. `motus mcp stdio` changes: when a `motus run` is up it forwards every tool call to it
over the control pipe (below) and builds no engine; when none is up it behaves as today and says so on its sink.
`Hand` in another program still builds its own engine; that is the embedder's process and its own choice.

**Control pipe.** `\\.\pipe\motus-control-<user SID>`, created by `motus run` with tokio's named-pipe support (no
`unsafe`), remote clients rejected. JSON lines. It carries: forwarded tool calls from `mcp stdio`; `peer revoke`,
`peer remove`, `peer suspend|resume`; `build cancel`; `task cancel`. A process of the same Windows user can open
it; that is the existing boundary ([KNOWN_LIMITATIONS](../KNOWN_LIMITATIONS.md), "Enforcement").

### Stopping an action in progress

`Desktop::run` spawns the whole run as its own task and awaits its handle, so a dropped caller no longer releases
the scheduler turn or leaves the border up (BUG-009). Each operation gets a cancel flag; `Guard::stopped`
(`src/desktop.rs:986-1008`) checks it beside the activity epoch and the emergency stop. `stop_caller(peer)` sets the
flag of that peer's operations. The outcome is the existing `Interrupted` or `Partial` report with what was
delivered, plus a code.

### Captures and waits

A capture becomes an engine operation with a caller: refused under the emergency stop and for a suspended peer,
written to the step history (area and size, never pixels). For a `Peer` caller the target enforces the budget: longest side
at most 1568 px, at most 3 MiB encoded, at most one capture every 2 s per peer (`link.toml`,
`capture_min_interval_ms`), which keeps `screen` from being a live stream. The action border flashes after the
capture is taken, not during it.

`wait { ms }` (at most 120 000) is not an action: it takes no scheduler turn, shows no border, records no clip and
sends no input. It runs in every state and ends early only on the emergency stop. It returns `{ elapsed_ms,
ended_by, state }`. Unlike BUG-006's first wording it does not end on the person's input: it sends none, and an
agent needs it to wait out `paused_by_human`. `wait_change { region | window, timeout_ms }` polls a capture every
500 ms and reports a change when at least 1 % of the pixels differ by more than 8/255 in luma; it arrives in D1c,
after captures exist outside the `server` feature.

### The protocol

One proto package, `motus.link.v1`, one service. Every method has one row in an authorization table in
`crates/cli/src/node/authz.rs`; a test fails when a method or a tool has no row.

```proto
service Link {
  rpc Hello(HelloRequest) returns (HelloReply);                       // paired
  rpc MsgSend(Message) returns (Ack);                                 // message
  rpc ToolCall(ToolCallRequest) returns (ToolCallReply);              // screen or desktop, by tool
  rpc TaskSubmit(TaskRequest) returns (TaskState);                    // full
  rpc TaskStatus(TaskRef) returns (TaskState);                        // full
  rpc TaskCancel(TaskRef) returns (TaskState);                        // full, sender of the task only
  rpc BuildPush(stream BundleChunk) returns (BundleRef);              // full
  rpc BuildRun(BuildRequest) returns (stream BuildEvent);             // full
  rpc BuildCancel(TaskRef) returns (Ack);                             // full, sender of the build only
}
message HelloRequest   { uint32 protocol = 1; string version = 2; string name = 3; }
message HelloReply     { uint32 protocol = 1; string version = 2; string name = 3; repeated string grants = 4;
                         repeated Tool tools = 5; bool runner = 6; }
message Tool           { string name = 1; string description = 2; string schema_json = 3; }
message Message        { string id = 1; string text = 2; string reply_to = 3; }          // text at most 16 KiB
message Ack            { string id = 1; }
message ToolCallRequest{ string task_id = 1; string tool = 2; string arguments_json = 3; string view_id = 4;
                         string idempotency_key = 5; }
message ToolCallReply  { string report_json = 1; bytes png = 2; }                         // png raw, never base64
message TaskRequest    { string task_id = 1; string text = 2; uint32 timeout_s = 3; }     // text at most 64 KiB
message TaskRef        { string task_id = 1; }
message TaskState      { string task_id = 1; string state = 2; int32 exit_code = 3; string summary = 4; }
message BundleChunk    { oneof part { BundleHeader header = 1; bytes data = 2; } }
message BundleHeader   { string task_id = 1; string repository = 2; string commit = 3; uint64 bytes = 4; }
message BundleRef      { string task_id = 1; }
message BuildRequest   { string task_id = 1; repeated string cargo_args = 2; uint32 jobs = 3; }
message BuildEvent     { oneof event { string line = 1; int32 exit_code = 2; } bool stderr = 3; }
```

`task_id` is minted by the sender: one per `task send`, one per `build --on`, one per per-peer MCP server process
for its tool calls. `HelloReply.tools` is the list the peer may call given its grants, so the per-peer server
advertises the target's tools and schemas, not its own. `HelloReply.grants` is what the target gave the caller.
A machine's desktop state is not in `Hello`: only a peer with `screen` or `desktop` learns it, through the `status`
tool, so a peer with only `message` cannot tell when the person is at the keyboard.

**Versions.** `protocol` is 1. A different `protocol` is refused with `incompatible`. Within one protocol, fields
are only added. A code the caller does not know is shown as `failed` with the raw code.

### Codes

Two kinds, never mixed.

**Refusals** (nothing ran): gRPC status plus a `motus-code` trailer.

| Code | gRPC status | Meaning |
|---|---|---|
| `untrusted` | (client side: TLS handshake failed) | The peer does not hold this machine's certificate, or the reverse. |
| `unreachable` | (client side: no connection) | No answer at the peer's address. |
| `incompatible` | `FAILED_PRECONDITION` | Different protocol number. |
| `grant_missing:<grant>` | `PERMISSION_DENIED` | The peer lacks that grant. |
| `peer_suspended` | `PERMISSION_DENIED` | The person stopped this peer from the tray. |
| `tool_not_allowed` | `PERMISSION_DENIED` | The tool is not on the list for peers. |
| `no_tray` | `FAILED_PRECONDITION` | Desktop and capture calls from a peer need the tray up: it is the stop surface. |
| `no_runner` | `FAILED_PRECONDITION` | The target has no task runner configured. |
| `busy` | `RESOURCE_EXHAUSTED` | Rate limit, capture interval, or the task queue (8) is full. |
| `stale_view` | `FAILED_PRECONDITION` | A pointer call named a `view_id` this machine did not issue to this caller in the last 10 minutes. |
| `dirty_tree` | (client side) | `build --on` in a repository with uncommitted changes and no `--include-uncommitted`. |
| `invalid` | `INVALID_ARGUMENT` | Unknown argument, bad idempotency key, key combination that does not parse, file refused. |

**Outcomes** (something ran or was attempted): gRPC `OK`; the report carries `status` (existing) and `code`:
`ok`, `human_paused`, `stopped_by_person`, `emergency_stop`, `session_locked`, `timeout`, `cancelled`, `failed`.
The same `code` field appears on local reports, including the hand-built ones (`text_file::refused`,
`keys::parse`), so local and peer callers branch on one vocabulary.

### Trust

- **Identity.** Each machine creates one self-signed certificate (P-256, valid ten years) on first use and
  uses it as client and as server. The private key is sealed with DPAPI (`win32::dpapi::protect` already takes any
  bytes and any entropy label; label `motus-link-key/1`). There is no certificate authority: a peer is the SHA-256
  of its certificate, and both TLS verifiers accept exactly the stored pins. Names and addresses inside the
  certificate are not checked, so a changed address breaks nothing.
- **What sealing covers.** A copied disk and other Windows users. It does not stop a program running as the same
  user, which can unseal the key and act as this machine toward its peers. Stated in KNOWN_LIMITATIONS.
- **Pairing.** `motus pair listen` opens 47332/tcp for five minutes or one pairing. Both sides send a commitment to
  their offer (name, certificate) before revealing it, then derive the nine-digit code from both offers under the
  label `motus-pair/1`. Each person compares and confirms on their own machine, then chooses the grants the other
  machine gets. Declining stores nothing.
- **Peers.** `%APPDATA%\motus\link\peers\<name>.toml`: name, certificate pin, host name, last address, grants,
  `suspended`. Names match `[a-z0-9-]{1,32}`, never a Windows device name. Written by rename over a temporary file,
  under a lock file, because the CLI, the tray and pairing all write.
- **Finding a peer after pairing.** Dial the stored host name; if it does not resolve, the last address that
  worked; `motus peer set-address <name> <address>` when both fail.
- **Grants.** `message`, `screen`, `desktop`, `full`. A peer file that does not parse, or names an unknown grant,
  gives that peer no grants, and `motus peer list` says why (the source's fail-closed rule, kept).
- **Admission.** The listener binds `0.0.0.0:47331`. `firewall.ps1` limits the rule to the local subnet with edge
  traversal blocked; Windows recomputes that subnet when an address changes. In code, a source address outside
  RFC 1918 and link-local is dropped before TLS. This reverses the source, which admitted the 100.64/10 range.
  Address filters cannot tell a VPN or a virtual adapter that uses private addresses from the local network: the
  control is the pinned certificate, and the filter is a second layer.
- **Per-call check.** Each call re-reads the peer file: pin stored, grant present, not suspended.
- **Revocation.** `motus peer revoke|remove` and the tray go through the control pipe to the node, which rewrites
  the peer file, calls `stop_caller`, ends that peer's `BuildRun` streams and kills their process trees and that
  peer's running task.

What a grant means, shown at pairing word for word:

| Grant | Shown to the person |
|---|---|
| `message` | "May send text messages to this machine." |
| `screen` | "May take screenshots of this machine, at most one every two seconds. What is on screen leaves this machine." |
| `desktop` | "May move the pointer, click and type on this machine while the session is unlocked and Motus's tray icon is up. You can stop it from the tray, and your own input pauses it. It cannot type the content of a file." |
| `full` | "May run builds and hand tasks to an AI agent here. Both run code as you: this is the same as letting the other machine sit at this computer. It includes everything above." |

Tools a peer may call: with `screen`: `screen_capture`, `windows_list`, `status`; with `desktop`: `mouse_move`,
`mouse_click`, `mouse_double_click`, `mouse_scroll`, `mouse_drag`, `keyboard_type_text`, `keyboard_press_keys`,
`wait`. Never for a peer: `keyboard_type_file` (it would let a peer type any file the user can read and capture
it), and `actions_status` / `actions_history` beyond the peer's own operations.

### The person at the target

- The tray gains a list of peer lines set by the node through `TrayHandle` (the fixed menu and `Copy` event of
  `tray.rs:53-61` change to carry a string): "<peer> is acting", "<peer> is building",
  "<peer>: task running", and "Stop <peer>" per peer with activity.
  Tray text is English (operator, 2026-12-17).
- "Stop <peer>" sets `suspended` in the peer file: desktop and capture calls are refused, builds and the task
  of that peer are killed. "Resume <peer>" or `motus peer resume` clears it. It survives a restart.
- The emergency stop is written to disk and read at start, so a restart does not clear it.
- Peer calls are recorded as MP4 like local ones. The additive `recording-retention.toml` file sets
  `max_age_days` (default 30) and `max_total_mib` (default 2048) across clips from every caller. Motus removes
  clips older than the age limit, then removes the oldest clips until the combined size is within the cap. It
  keeps the newest clip when that clip alone exceeds the cap. The separate file leaves `config.toml` readable by
  an older Motus during rollback. A clip is published as `.mp4` only after FFmpeg closes it; in-progress
  `.mp4.partial` clips are excluded from the size cap and abandoned partials expire by age.
- A long action by a peer holds the scheduler like a local one; a local agent waits for it. The person's input and
  "Stop <peer>" end it.

### Per-peer MCP servers

`motus mcp serve --peer <name>` is an MCP server over stdio. At start it calls `Hello` and exposes the tools the
target returned, plus `msg_send`, `task_send`, `task_status` and, with `full`, `build_run`. `motus mcp setup --peer
<name>` registers it with Claude Code as `motus-<name>`, so the tools of machine B are `mcp__motus-B__…` and the
agent host's permission rules tell local from remote by name. There is no `machine` argument anywhere.

`view_id`: `screen_capture` and `windows_list` return one (today's `snapshot_id`, now kept in a ring of the last 64
per caller for 10 minutes). A pointer call through a per-peer server must carry one. This catches an agent that
captured one machine and clicks on another by mistake. It is not a security control: the agent chooses the id.

### Tasks

The person at the target writes `%APPDATA%\motus\tasks.toml` once:

```toml
runner = ["claude", "-p", "--mcp-config", "C:\\Users\\<user>\\AppData\\Roaming\\motus\\task-mcp.json",
          "--allowed-tools", "mcp__motus__*"]
timeout_s = 1800
```

For each task Motus starts that command with the text on standard input, wrapped in two fixed lines that give the
sender's name and say the text comes from another machine. `MOTUS_TASK_ID` and `MOTUS_TASK_PEER` are set in its
environment; `motus mcp stdio` reads them and marks its calls `Caller::Task`, which is how the task id reaches the
step history. States: `queued` → `running` → `done` (exit 0) | `failed` (other exit code) | `cancelled` |
`expired` (timeout; the process tree is killed). One task runs at a time; up to 8 wait. The summary is the last
4 KiB of standard output. It is text produced on another machine, so `task show` and `task_status` label it as
such. State is appended to `%APPDATA%\motus\link\tasks.jsonl` by the node only.

The `full` grant means the peer can make this machine run the runner with text it chose. The label on the text
tells the runner's agent where it came from; it is not a control.

**A task that reaches a third machine.** `motus mcp serve --peer`, `motus task send`, `motus msg send` and
`motus build --on` refuse to run when `MOTUS_TASK_ID` is set. That stops the mistake and an agent that follows
injected text into the obvious tools. It does not stop a process that clears the variable or opens its own
connection: `full` is full trust, and the third machine's own grants to this one are what bound the damage. Stated
in KNOWN_LIMITATIONS. Whether Claude Code's `-p` mode honours the tool restriction as written above is checked at
the start of D6 (the flags exist in `claude --help`, 2026-11-25).

### Builds

`build` holds what wraps Cargo: read the policy, choose a target directory under the governor's root and mark it
as managed, run the real `cargo` with the exit code passed through, write a run record, clean only directories it
marked. `motus build <cargo arguments>` is the one entry; nothing is forwarded to Cargo at the root of the command
tree, so `motus run` keeps meaning "serve Motus". The governor works with no link configured.

Settings: `%APPDATA%\motus\build.toml`, parsed by `build` (Motus's `config.toml` is `deny_unknown_fields` and is
not touched, so an older binary and every `Hand` embedder still start). Order: defaults < `build.toml` < the
repository's `motus.toml` < `MOTUS_BUILD_*` variables < command line. A repository file may set `jobs`,
`incremental` and `sccache`, never a path to an executable; on a target it can lower the job cap and never raise it.
`Ctrl+C` uses tokio's signal; a process tree is ended with `taskkill /T /F` as in the source; free disk space is
the one new function in the Win32 crate.

Remote: `motus build --on <peer>` refuses a repository with uncommitted changes (`dirty_tree`). With
`--include-uncommitted` it bundles the commit `git stash create` returns, which touches neither the working tree
nor any ref and leaves out untracked files. The bundle is whole every time. The target unpacks into
`<governor root>\checkouts\<peer>\<repository>-<hash of the sender's path>` and runs with `-j` set to the lower of
the request and its own cap, overriding the repository's own Cargo config. If the stream is lost the sender exits 2.
A build belongs to its sender; only the sender or the person at the target ends it.

### The records on the target

`%APPDATA%\motus\link\remote.jsonl`, one line per call from a peer: time, peer name, certificate pin, source
address, method, grant used, task id, tool name with the audit parameters the step history already keeps (counts
and coordinates, never text or pixels), code, operation id. Rotated at 16 MiB, four files kept; not compacted to
256 entries like the journal. `motus link log` prints it. Tool calls also land in the step history with their
caller; the step history gets the same rotation. `messages.jsonl` keeps `{id, from, text, at, reply_to}`.

### Data flow of one click from a peer

```text
agent on A ── stdio MCP ──► motus mcp serve --peer B                         (cli, on A)
                               │ Link.ToolCall{mouse_click, args, task_id, view_id}     mTLS, 47331
                               ▼
              node on B: source address → certificate pin → peer file (grant "desktop", not suspended)
                               │ tool on the peer list? view_id issued to A? tray up?    remote.jsonl line
                               ▼
              EngineHandle::call("mouse_click", args, Peer{A})  →  dispatch: rate limit, state
                               │ Desktop::run, cancel flag registered for A              tray: "A is acting"   
                               ▼
              report {status, code, operation_id}  →  remote.jsonl result  →  ToolCallReply to A
```

### Failure modes

| Failure | What happens |
|---|---|
| Node or Motus dies during a task | On the next start the node marks `running` tasks `failed` with summary "interrupted by restart"; the runner's process tree was a child and died with it. |
| Target restarts with tasks `queued` | They stay queued and run after the start; their timeout counts from submission. |
| Bundle transfer cut | The partial file is deleted; `BuildPush` fails; nothing is checked out. |
| Disk full on the target | The governor's free-space check refuses the build before Cargo starts; the code is `failed` with the reason. |
| Link lost during `BuildRun` | Sender exits 2. The target keeps building for 30 s, then kills the tree unless the sender reconnected and cancelled or the build ended. |
| Link lost during `ToolCall` | The action runs to its end (it is no longer tied to the caller, BUG-009); the report is in `actions_status` for that caller. |
| Clocks differ | Timeouts are measured on the target only. |
| Peer file corrupt | That peer has no grants; `peer list` shows the parse error. |
| Two Motus versions | Same `protocol`: works, tools come from the target's `Hello`. Different: `incompatible`. |
| Tray failed to start | `no_tray` for desktop and capture calls from peers; everything else works. |

## Alternatives Considered

| # | Alternative | Why not |
|---|---|---|
| A | Keep the source as its own repository under a neutral name, consumed as a submodule | OD-1. Technically: two release cycles and two config folders for one install. |
| B | Serve old and new names for one release | OD-2. Technically: legacy readers and a duplicate protocol registration stay in the code. |
| C | A `machine` argument on the existing tools | Silent default to the local machine; a capture of one machine can feed a click on another; the agent host cannot tell local from remote by tool name. |
| D | Tunnel the MCP HTTP endpoint through the link | Its checks (loopback host, local bearer token) do not describe a peer. |
| E | An overlay network as transport and trust | It could carry the link, but gives no grant per capability; reach beyond the local network is a non-goal. |
| F | Remote Desktop for the desktop part | Its input counts as the person's and pauses agents; no structured tools. |
| G | Run builds and tasks as a low-privilege Windows user now | A second account with its own toolchain on every machine; the grant text states the trust instead. Future work. |
| H | The node as a separate process from `motus run` | Two engines: two schedulers and two emergency stops (the defect of BUG-008). |
| I | An in-memory rmcp session per caller instead of a dispatch table | Works, but the caller identity rides in request extensions and every tool body still needs it passed down; the table makes the allow-list and the caller explicit. |
| J | A certificate authority per machine with leaf certificates | Any leaf the authority signs counts as that machine, and names in the leaf break on an address change. One pinned certificate has neither problem. |
| K | Tasks through an inbox an agent polls, or pushed into a running Claude Code session | The inbox needs an agent already polling and nothing starts it; the push rests on a pipe protocol observed from outside. (AD-1) |
| L | Eight packages, six services, eight grants, LAN discovery | Sized for a fleet; the problem is two machines of one person. Four of the eight grants were each full trust. (AD-3) |

## Non-Functional Requirements

**Security and privacy.** A peer can, with its grants, see the screen and use the pointer and keyboard; with `full`
it runs code as the user. Controls: a compared pairing code; a pinned certificate; four grants with fixed text; a
tool list for peers; a check on every call; suspension and revocation that end work in progress; the tray naming
the peer for desktop, build and task activity; a record of every call; one engine, so the emergency stop reaches
every caller. Accepted exposure, each listed in KNOWN_LIMITATIONS: a program running as the same user (sealed key,
control pipe, the machine itself); private-address VPNs and virtual adapters pass the address filter; `view_id`
and the task-origin guard stop mistakes, not a hostile process; screen content and task summaries from another
machine are untrusted input for the model that reads them.

**Performance and cost.** A capture for a peer is at most 1568 px on its longest side and 3 MiB; the token cost of
a frame is not measured here (N/A: no measurement was taken). The task path sends text and is the default way to
get work done on a peer.

**Build size.** The `cli` package compiles tonic, prost and rustls. G1's check keeps the library's own build as it
is. Versions are fixed from a fresh resolution when D5a starts (newer tonic moved code generation to a separate
crate); `ring` is the provider.

**Rollout.** The link listener starts only when at least one peer is paired; a machine that never pairs opens no
new port. The governor needs no link. Each deliverable is one pull request.

**Rollback.** Reverting a pull request removes the code. On-disk state is additive and in its own files
(`link\`, `build.toml`, `tasks.toml`); `config.toml` is never extended, so an older binary starts. `motus link
reset` (D5b) deletes `link\` and is the way back to "never paired"; it asks before deleting.

**End state.** After D8 the operator's two machines do messages, tasks, desktop calls and builds through Motus.
The source's standalone install is then removed from both machines by the operator; nothing in this plan
uninstalls it. It remains where Commander embeds it until Commander moves (separate work).

## What comes from the source

Paths are relative to the source repository's root. Line counts are as read by the review on 2026-11-25.

| Motus package | Source files (lines) | Notes |
|---|---|---|
| `link` (identity, peers, grants, pairing) | `src/swarm/identity.rs` 133, `certs.rs` 361, `pair.rs` 1172, `grants.rs` 169, `trust.rs` 226; discovery crate `names.rs` 104 | Certificate authority removed (Alternative J). Grant set replaced. Pairing keeps commit-before-reveal; grants move into the pairing session. |
| `link` (protocol, transport) | `src/swarm/grpc.rs` 346, the proto 314, `build.rs` 18 | New proto; one service. |
| `cli` node | `src/swarm/agent.rs` 1491, `src/msg.rs` 372 | The rule "any paired machine may send messages" becomes the `message` grant; the local machine is not a peer. |
| `build` | `src/cargo.rs` 522, `policy.rs` 239, `managed.rs` 294, `cleanup.rs` 453, `sccache.rs` 267, `metrics.rs` 108, `project.rs` 74, `disk.rs` 91, `proc.rs` 112, `doctor.rs` 431; parts of `lib.rs` 1407, `config.rs` 1019, `cli.rs` 812 | `doctor.rs` feeds `motus build doctor`. Variables renamed `MOTUS_BUILD_*`. `directories` replaced by Motus's own paths. |
| `build` (bundles) and `cli` (remote run) | `src/swarm/repo.rs` 274; the run, event-stream and cancel parts of `src/swarm.rs` 1495 | System `git` required on both machines. |
| Tests | `tests/common/mod.rs` (fake `cargo`, sandbox), `tests/passthrough.rs` (13), `tests/grpc.rs`; `demo/{hello,workspace,broken}`, `demo/run_cases.ps1`; `firewall.ps1` | Ported with the code they test. The workspace excludes `demo`. |

Not brought in the first version (last tier, D9, or dropped):

| Source | Decision |
|---|---|
| `src/swarm/update.rs` 407 (remote binary update), logon entry, keep-awake action | D9, operator's option. Keep-awake overlaps the unmerged `feat/window-switch`. |
| Plugin writer crate (about 2 200 lines, a copy of a crate six products share) and `src/plugin.rs` | D9, operator's option. Until then D0c edits the existing `motus-operator` instructions. |
| `install.ps1` | D9, operator's option. |
| Discovery crate (announce, scan; 1 059 lines) and its unused key exchange | D9 without the key exchange; pairing dials a host name. |
| `Warm`, pull-bundle, environment pack (`src/swarm/envpack.rs` 132) | D9; no journey uses them. |
| Splitting one build across machines, ssh nodes (`src/swarm.rs`) | Dropped: non-goals. |
| Bridge into a Claude Code session (about 1 500 lines), terminal dashboard 675, web page 735 | Dropped: non-goals. |
| `Status` call (running jobs, free space) | Folded into `motus link status` through `Hello` later if missed. |

## Branches not on `main`

| Branch | Rule for this plan |
|---|---|
| `fix/locked-session` | Merged or dropped by the operator before D7a: CUJ 3 relies on `session_locked`. |
| `feat/clipboard-history` (PR #4) | Decided before D1b: both change how desktop sessions and callers are held. |
| `feat/capture-around-actions` | Decided before D1b: it adds captures that must go through the engine too. |
| `feat/window-switch` | Decided before D9: it already has "Mantener activo" (keep awake). |

## Detailed Implementation Plan

Each deliverable is one branch and one pull request (`sounding feature`), sized for one slice of work where
possible, and ends with a signal the operator can observe. Before a deliverable starts, its step-by-step plan is
written from this section.

| # | Deliverable | Main files | Done-signal | Depends on |
|---|---|---|---|---|
| D0a | Lint gate (BUG-007): `EngineParts`, `RecordingJob` | `src/desktop.rs`, `src/recording.rs`, `src/engine.rs` | `cargo clippy --all-targets -- -D warnings` exits 0 | none |
| D0b | Run safe to drop, cancel flag per operation (BUG-009); `code` on every report and hand-built refusal | `src/desktop.rs`, `src/mcp.rs`, `src/hand.rs`, `src/text_file.rs` | Test: a dropped call does not let a second action start before the first ends; one test per code | D0a |
| D0c | `wait { ms }` tool and `Hand::wait`; `motus-operator` told to use it (BUG-006) | `src/desktop.rs`, `src/mcp.rs`, `src/hand.rs`, the operator agent's instructions | The operator sees an agent wait with no pointer motion | D0b |
| D0d | Zero-displacement moves do not count, against the previous physical point; last counted event in `status` (BUG-002) | `crates/desktop/win32/src/activity.rs` (a pure function out of the hook), `src/mcp.rs`, `src/hand.rs` | Unit test passes; `status` shows message, device and delta | D0a |
| D1a | Workspace, `crates/cli` binary with today's commands, `tests/boundary.rs`, `docs/COMMANDS.md` generated from the command tree | `Cargo.toml`, `crates/cli/*`, `tests/boundary.rs`, `README.md`, `AGENTS.md` | `cargo run -p cli -- status` prints the endpoint; G1 and G9 checks pass | D0a |
| D1b | Dispatch table, `Caller`, `EngineHandle`, `Extension`, `run_with`; feature `capture` outside `server`; captures through the engine (BUG-010); keys and history per caller; rate limit in dispatch | `src/lib.rs`, `src/tools.rs` (new), `src/mcp.rs`, `src/desktop.rs`, `src/hand.rs`, `src/image.rs`, `src/steps.rs`, `Cargo.toml` | Test: `EngineHandle::call` as `Local` equals the HTTP result for one tool; a capture is refused under the emergency stop | D1a, D0b |
| D1c | Control pipe; `mcp stdio` forwards to the running machine (BUG-008); emergency stop on disk; `wait_change` | `crates/cli/src/control.rs`, `src/app.rs`, `src/desktop.rs` | G10's check; the operator pauses from the tray and a stdio agent is refused | D1b |
| D2a | Governor, local: `motus build`, `build doctor`, `build target list\|clean\|stats`; `build.toml`; free disk space in win32 | `crates/build/*`, `crates/cli/src/build.rs`, `crates/desktop/win32/src/system.rs` and its `Cargo.toml` | `motus build --release` writes to a managed directory and its run record shows `jobs`; `target clean --dry-run` lists only marked directories | D1a |
| D2b | Demo fixtures and their runner | `demo/*` | The runner passes in a sandboxed config | D2a |
| D3 | `link` without network: identity, sealed key, peer files, grants | `crates/link/src/{identity,peers,grants}.rs` | Unit tests: the key is never on disk unsealed; a corrupt or unknown-grant file gives no grants; concurrent writers do not lose a write | D1a |
| D4 | Pairing and its commands; `firewall.ps1` with the program path as a parameter | `crates/link/src/pairing.rs`, `crates/cli/src/{pair,peer}.rs`, `firewall.ps1` | CUJ 1 on two machines | D3 |
| D5a | Proto, pinned-certificate client and server, codes | `crates/link/proto/motus/link/v1/link.proto`, `build.rs`, `src/{client,server,code}.rs` | In-process tests (the address filter is injectable): an unknown certificate is refused; each refusal code round-trips | D3 |
| D5b | Node: admission, authorization table, peer registry, `remote.jsonl`, `Hello`, messages, `motus link status\|log\|reset`, `motus msg` | `crates/cli/src/node/*`, `crates/cli/src/{link,msg}.rs` | CUJ 6 on two machines; `peer revoke` ends an open stream | D5a, D1c |
| D6 | Tasks with the runner | `crates/cli/src/node/tasks.rs`, `crates/cli/src/task.rs`, `src/app.rs` (task caller from the environment) | CUJ 2 on two machines | D5b |
| D7a | Desktop calls from a peer, target side: tool list, `view_id` ring, tray lines, suspend, `no_tray`, clip retention | `crates/cli/src/node/tools.rs`, `crates/desktop/win32/src/tray.rs`, `src/app.rs`, `src/recording.rs` | In-process tests per refusal; B's tray names the peer | D5b |
| D7b | Per-peer MCP server and `mcp setup --peer` | `crates/cli/src/mcp_peer.rs` | CUJ 3, 3b, 3c on two machines with a person at B | D7a |
| D8 | Remote builds: bundle, checkout, `BuildPush\|Run\|Cancel`, `--on`, tray line | `crates/build/src/bundle.rs`, `crates/cli/src/node/build.rs`, `crates/cli/src/build.rs` | CUJ 4 on two machines | D2a, D5b |
| D9 | Operator's option, each its own design note: plugin writer; remote update and logon entry; installer; LAN discovery; warm, pull-bundle, environment pack | — | — | D8 |

D2a and D2b depend only on D1a and can run while D1b and D1c are in review.

### Verification Plan

*   **Build**: `cargo build` for the workspace, after the memory verdict and a build slot; target directory outside
    the repository.
*   **Tests**: the narrow form first (`cargo test -p <package>`), then the workspace. For each new test the tested
    line is broken in the source, the test is run and seen to fail, and the line is restored; the pull request
    names which tests were falsified this way.
*   **Lint**: `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `tests/boundary.rs`.
*   **Coverage**: N/A: no coverage tool is wired into this repository.
*   **Two machines**: each done-signal marked "on two machines" is observed by the operator or with his go. Tests
    written by the author prove nothing about intent; only the operator declares a deliverable done.
*   **Independent check**: build, test and review of each pull request by Codex (through Commander when its
    session is running), not by the session that wrote it.
*   **Record**: each merged deliverable updates `docs/WAVE_STATUS.md` with what was measured and what was not
    observed.

--------------------------------------------------------------------------------

*Drafted and reviewed with EGM*
