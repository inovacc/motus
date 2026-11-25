# Goldfish review record: Motus as one product

Status: resolved

**Target:** `design_draft.md` (full file, 717 lines), resolved into [motus-one-product.md](motus-one-product.md).
**Date:** 2026-11-25. Eight read-only reviewers with no conversation history: zoom-out, inventive catalyst,
comprehension, design, structural, style, implementation readiness, codebase details.

Findings that several reviewers raised are listed once. Category is one of PROPOSE FIX (applied), CONTEST,
ESCALATE (the operator's call), DECLINE.

## Blockers

| Finding | Raised by | Category | Resolution in the document |
|---|---|---|---|
| The rule keeping a task from reaching a third machine depends on the agent sending an id | catalyst, zoom-out, design, comprehension, readiness | PROPOSE FIX | Tasks run in a runner process without per-peer servers; an environment guard on the outbound commands; the rest stated as accepted exposure ("Tasks") |
| "Enforced in one place" is false: each `mcp stdio` builds its own engine (`src/app.rs:124-127`) | catalyst, design, codebase | PROPOSE FIX | "One engine per machine", control pipe, D1c; recorded as BUG-008 |
| `call_tool` cannot go through the rmcp router (`Peer::new` is `pub(crate)` in rmcp 3.5.1) | design, codebase, zoom-out | PROPOSE FIX | Motus-owned dispatch table ("The seam"), Alternative I |
| `run` cannot host a node; no interface between library and node | design, readiness, codebase | PROPOSE FIX | `EngineHandle`, `Extension`, `run_with` |
| Closing a connection does not stop an action; a dropped call releases the scheduler (`src/desktop.rs:498`, `:543`) | design, codebase, catalyst | PROPOSE FIX | "Stopping an action in progress", D0b; recorded as BUG-009 |
| Task delivery has no mechanism (the inbox needs an agent that polls) | zoom-out, catalyst, comprehension, readiness | PROPOSE FIX | AD-1: runner per task; Alternative K |
| No protocol schema | readiness | PROPOSE FIX | Proto text in "The protocol" |
| No map from source files to Motus files | readiness, codebase, comprehension | PROPOSE FIX | "What comes from the source" |
| No control channel from the CLI to the running machine | readiness, design | PROPOSE FIX | Control pipe |
| `capture_id` has no store | readiness, codebase, design, zoom-out | PROPOSE FIX | `view_id` ring per caller, labelled a guard against mistakes |
| A git bundle does not carry uncommitted work | readiness, codebase | PROPOSE FIX | `dirty_tree`, `--include-uncommitted` |
| Goals not measurable; alternatives rejected only by ruling; traceability gaps | structural | PROPOSE FIX | Goals table with checks; technical reasons; traceability table |
| `wait` through `Desktop::run` would hold the scheduler, record and show the border | readiness, codebase | PROPOSE FIX | `wait` is not an action ("Captures and waits") |

## Majors

| Finding | Raised by | Category | Resolution |
|---|---|---|---|
| Eight packages, six services, UDP discovery, three ports for two machines | zoom-out | PROPOSE FIX, partly CONTEST | Three packages, one service, dial by host name, one port plus the pairing port. Contest of "two packages": `build` stays separate so the governor's tests compile without the network stack (package graph in "Packages") |
| Eight grants, five of them full trust; `host` contradiction | zoom-out, catalyst, comprehension, design | PROPOSE FIX | Four grants |
| `keyboard_type_file` lets a peer exfiltrate files; `actions_history` shows other callers' steps | zoom-out, design | PROPOSE FIX | Tool list for peers; history and keys per caller |
| Captures bypass the engine (`src/mcp.rs:253-273`); caps enforced on the caller's side | design | PROPOSE FIX | Captures through the engine, budget on the target; BUG-010 |
| Desktop state leaks to any paired peer through `Link.State` | design | PROPOSE FIX | State only through the `status` tool |
| Rate limits live in the HTTP layer (`src/server.rs`) | zoom-out, design, readiness, codebase | PROPOSE FIX | Rate limit in dispatch |
| `[link]`/`[build]` tables break `deny_unknown_fields` | design, readiness, codebase | PROPOSE FIX | Separate files |
| Address ranges cannot identify a VPN; binding to interfaces needs code nobody owns | design, codebase | PROPOSE FIX | Firewall rule plus a private-range filter, stated as a second layer |
| No rule for two versions; no address resolution after pairing | design | PROPOSE FIX | "Versions"; "Finding a peer after pairing" |
| Refusals conflated with outcomes | design, readiness, codebase | PROPOSE FIX | "Codes", two tables |
| Sealing with DPAPI overstated; a certificate authority makes every signed leaf the machine | design | PROPOSE FIX | Pinned self-signed certificate; "What sealing covers" |
| Tray cannot carry per-peer items; language; "Stop" semantics; emergency stop lost on restart | design, readiness, codebase, catalyst | PROPOSE FIX | "The person at the target" |
| Recording off for peers is backwards | catalyst | PROPOSE FIX | AD-4 |
| `remote.jsonl` compacted to 256 entries contradicts G7 | readiness, zoom-out | PROPOSE FIX | Rotation by size |
| No failure modes, no rollback of on-disk state, rollout default unstated | structural, design, comprehension | PROPOSE FIX | "Failure modes", "Rollout", "Rollback" |
| The plan ends with two products installed | zoom-out | PROPOSE FIX | "End state" |
| Branches not on `main` overlap the plan | readiness | PROPOSE FIX | "Branches not on `main`" |
| D8 (update, plugin, installer), warm, pull-bundle, environment pack are outside the problem | zoom-out | ESCALATE | Kept as tier D9 at the operator's option (AD-2): the operator asked for all of the source's logic |
| Remote desktop is a second path to what tasks do; ship `screen` only | zoom-out | ESCALATE | Kept: the operator asked to "pass control" (OD-3) |
| Builds should be last, or justified | zoom-out | CONTEST | The governor depends only on D1a and delivers a local capability with no link ("Detailed Implementation Plan") |
| Deliverables too large; order problems; missing files and tests | readiness | PROPOSE FIX | Nineteen-row table, one pull request each |
| Dependency and edition conflicts (`ring`, edition, `toml`, code generation, `clap` in a library) | codebase | PROPOSE FIX | AD-5, "Build size", `link` has no `clap` |
| One vocabulary, glossary, slogans, undefined abbreviations | style, comprehension | PROPOSE FIX | Glossary; one term per thing |
| A second `motus` binary beside the one in another repository | readiness, codebase | ESCALATE | Not decided here: retiring that binary is in another repository and is the operator's act |

## Nits

Applied: item 10 dropped (DPAPI already takes any label); `COMMANDS.md` generated instead of compared; the peer
name grammar; the `self` peer removed; the unused discovery key exchange dropped; `png` behind a `capture` feature.
Declined: cost figures were removed instead of sourced; the boundary test still runs `cargo tree`, with `--locked
--offline` to be added in D1a.
