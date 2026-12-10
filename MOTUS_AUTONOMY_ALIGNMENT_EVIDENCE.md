# Alignment scout evidence — Motus autonomy worktree

## Reused verified probes from orchestrator
- Branch `feat/autonomy-missions`; dirty files: README.md, src/mcp.rs, src/tools.rs; untracked MOTUS_AUTONOMY_AUDIT_REPORT.md, MOTUS_AUTONOMY_BENCHMARK.md, MOTUS_AUTONOMY_GUIDE.md (dispatch probe).
- `cargo fmt --all -- --check` exit 0; `git diff --check` exit 0 (dispatch probe).
- Latest `cargo test -j1 -p motus` exit 0: 482 unit passed, 28 ignored, 3 acquisition contract passed, 8 boundary passed, 0 doctests (dispatch probe). These are automated test results, not live mission behavior.
- `task run -- status` with isolated MOTUS_HOME printed endpoint `http://127.0.0.1:47321/mcp`, `listening yes` (dispatch probe); startup/status only.

## Direct repository observations
- HEAD `9c94c28`, branch `feat/autonomy-missions`; `git status --short --branch` confirms the above dirty/untracked files. `git log -5 --oneline` shows HEAD is merge PR #55, preceded by cargo fmt/lint work. HEAD is also `origin/main` and `main`; no feature commits are on this branch yet (`git log` output).
- Worktree `.git` points to `B:/platform/inovacc/motus/.git/worktrees/inovacc_motus_autonomy-missions/`; its refs and reflog were absent. Shared packed-refs lists many local branches. Packed-refs contains tags v0.1.0 and v0.1.1 and only `origin/main` (b8ee190). Ahead/behind is unknown because this feature branch has no upstream ref. No gh probe supplied: remote PR/CI/issues unknown.
- Rust/Cargo workspace: root Cargo.toml:3-9 lists root plus win32/build/link/cli; packages `motus`, `win32`, `build`, `link`, `cli` each have `publish = false` at their manifest lines 16-20, 1-5 respectively. No project-prefix naming deviation. Taskfile.yml:13-44 defines build/run/test tasks.
- Docs inventory: README.md exists (rev 011, 2026-12-06); docs/INSTALL.md rev003 (2026-12-04); docs/KNOWN_LIMITATIONS.md rev014 (2026-11-27); docs/CREDENTIAL.md rev004 (2026-12-04); docs/designs/observable-evidence.md rev004 (2026-12-04); docs/designs/motus-one-product.md dated 2026-11-25; docs/COMMANDS.md exists. No docs/ROADMAP.md, docs/BACKLOG.md, docs/ISSUES.md, or docs/.project analysis artifacts in `rg --files docs`.
- Audit report lines 3-5 dates itself 2026-12-06 and names base revision 9c94c28 and uncommitted changes; benchmark lines 3-4 and guide lines 3-4 name same date/base-plus-worktree. These are explicitly scoped; not stale by HEAD delta. They are untracked, therefore not shipped/merged.

## Drift / claims attacked
- CONTRADICTION candidate: README.md:6 says input “stops the moment” the operator touches keyboard/mouse. `src/desktop.rs:3-6` says physical input stops an action “at the next step”; `src/desktop.rs:360` scopes stop before irreversible action. This contradicts immediate-stop wording at least for an in-flight step. Runtime latency not measured.
- README.md:12 says input pauses the agent. Source `src/desktop.rs:1840`, `1993` and `src/acquisition.rs:3047` implement/check physical-input pause paths; no live objective was run, so runtime guarantee remains unverified.
- README.md:14 says nothing leaves machine except built-in agent model calls. This scan did not audit all network paths/transports; cannot falsify or verify this broad guarantee.
- MOTUS_AUTONOMY_AUDIT_REPORT.md:44 and benchmark:30-42 describe compact bounded summaries and synthetic measurements; latest tests prove covered assertions only. Benchmark:44-57 explicitly marks live workload unmeasured. No checkoff claimed.
- Promised-but-absent: none established. The autonomy guide/report are untracked additions; their planned future work is explicitly labeled as next work, not a shipped promise.

## Open questions
- Current `origin` tracking/ref status, tags, reflog, GitHub PR/CI/issues unavailable in this worktree probe / dispatch.
- No independent build probe was provided (tests/format checks only); no live autonomous mission, real AI usage/accounting, desktop timing, restart recovery, or live 1/10/100 workload was tested.
- Whether user intent “stops the moment” means cancel an in-flight operation or prevent the next action requires a precise product contract; source establishes next-step cancellation, not instantaneous interruption.

## Root worktree delta (2026-12-06)

- Since this scout snapshot, `src/mcp.rs`, `src/tools.rs`, `src/operations.rs`, `src/ai.rs`, `src/policy.rs`, `src/capabilities.rs`, and `README.md` changed. The audit report, guide and synthetic benchmark are also present as untracked deliverables. The work remains uncommitted on `feat/autonomy-missions`.
- `motus_mission_submit` now defines a strict `mission/1` contract, stores sanitized scope and authorization metadata in operations schema 14, shares an aggregate model-request counter and deadline with child-agent runs, and records mission request/token usage. Interactive, supervised and diagnostic modes remain unsupported; token limit is per agent run.
- Latest recorded command: `cargo test -q -j2 -p motus` printed 492 passed, 28 ignored, 3 acquisition-contract tests, 8 boundary tests and 0 doctests. These are command facts only.
- `task run -- status` printed `listening yes` after the latest code changes. It checked status only; no objective was submitted and no live inference ran.
- The HTTP MCP test rejects `mission/2` without starting an objective. No valid mission, remote inference, visual payload, account attribution, email/chat scenario, or 1/10/100 remote-vision workload has been observed.
- The fail-closed Platform AI host check and child-agent cancellation propagation were included in the latest recorded unit run. The build gate then permitted the CLI status command.

Completion line: **KEEP GOING** — implementation and live acceptance work remain open; the current environment also reports `build: wait` / `critical` for a fresh application build.


## Fresh scout pass (2026-12-06, current uncommitted tree)

- HEAD `9c94c28` on `feat/autonomy-missions`; dirty source changes are in `README.md`, `src/{ai,capabilities,mcp,operations,policy,tools}.rs`; four autonomy evidence/report files are untracked. Commands: `git status --short --branch`; `git rev-parse --short HEAD`; `git log -5 --oneline`.
- Recent committed focus is Cargo formatting/lint, ending at merge PR #55; tags `v0.1.0`, `v0.1.1`. `origin` URL exists, but this pass did not query GitHub PR/CI/issues or remote freshness. Branch has no upstream shown by `git status --short --branch`; ahead/behind unknown.
- Build/test freshness: no new compile/build/test run in this pass. Reused prior report only: `MOTUS_AUTONOMY_AUDIT_REPORT.md:66` records a prior 492-test command, explicitly not live mission behavior. Current source is newer/dirty than that invocation, so current run result is unknown.
- Analysis inventory: no `docs/ROADMAP.md`, `docs/BACKLOG.md`, `docs/ISSUES.md`, `docs/.project/MATURITY.md`, `COMPLETION.md` or `ALIGNMENT.md` found in prior scanner inventory; existing project docs include `README.md`, `docs/INSTALL.md`, `docs/KNOWN_LIMITATIONS.md`, `docs/CREDENTIAL.md`, `docs/designs/*`, `docs/COMMANDS.md` (prior inventory evidence in this file at lines 13-14). Task runner is `Taskfile.yml` (`cargo run` task at lines 24-39). Rust package names `motus`, `win32`, `build`, `link`, `cli`; all manifests set `publish = false` (Cargo.toml:17,20; crates/desktop/win32/Cargo.toml:2,5; crates/build/Cargo.toml:2,5; crates/link/Cargo.toml:2,5; crates/cli/Cargo.toml:2,5). No prefixed names.
- CONTRADICTION: autonomy guide still says `max_tokens` is per-agent-run and no strict mission-wide cap (`MOTUS_AUTONOMY_GUIDE.md:59-60`), while current dirty source now has `MissionAiBudget.token_limit` and `tokens_remaining` (`src/tools.rs:1125-1173`), dynamically checks `mission_token_limit` before calls (`src/tools.rs:1210`), and contract metadata still labels `max_tokens_per_agent_run` (`src/tools.rs:2814`). The audit report's “Next implementation work” still says strict aggregate token budgeting is future work (`MOTUS_AUTONOMY_AUDIT_REPORT.md:75`), while source is being changed. These docs need reconciliation after implementation stabilizes. Current source has a three-argument budget constructor (`src/tools.rs:1136`); any runtime/build status remains unknown.
- ATTACKED: README's input-priority copy says input “pauses the agent” (`README.md:13`); source checks physical-input pause in acquisition before steps (`src/acquisition.rs:1132-1134,1213-1215`) and checks events during desktop action (`src/desktop.rs:3-6`); no live latency/cancellation test in this scout. Its concrete event-delivery boundary is stated in README:6 and source `src/desktop.rs:3-6`.
- PROMISED-BUT-ABSENT: none established by this read-only pass. The new autonomy docs remain untracked, not merged.
- Open: no live mission, real model usage/accounting, remote route attribution, visual workload, or restart exercise is recorded. No current `gh` PR/CI/issue status. No current build semaphore probe supplied.

Completion line: KEEP GOING — source changes and docs are mid-update, and live autonomy execution remains unobserved.

## Refresh after implementation advanced (2026-12-06; supersedes the prior token-cap drift note)

- Source now carries the aggregate mission token cap in shared `MissionAiBudget` (`src/tools.rs:1125-1183`); `LiveModel` refuses subsequent calls when measured usage is exhausted (`src/tools.rs:1210-1213`) and caps each output allowance to remaining measured tokens, at most 1024 (`src/tools.rs:1243-1248`). Contract metadata uses `max_tokens` (`src/tools.rs:2817`). The mission schema says provider-reported input tokens are measured after a reply (`src/mcp.rs:459-460`). The cap is measured, not an absolute ceiling: input tokens become known after the provider response, so one in-flight call may exceed the configured aggregate; guide states this caveat at `MOTUS_AUTONOMY_GUIDE.md:59-62`, and audit report at `MOTUS_AUTONOMY_AUDIT_REPORT.md:46`.
- Earlier contradiction recorded in the “Fresh scout pass” section above is now superseded: the guide describes the aggregate cap (`MOTUS_AUTONOMY_GUIDE.md:59-62`), audit implementation narrative describes it (`MOTUS_AUTONOMY_AUDIT_REPORT.md:46`), and the follow-up list has been updated. Prior 492-test result remains a report of an earlier source snapshot (`MOTUS_AUTONOMY_AUDIT_REPORT.md:66`); no tests were run for this refresh.
- Reused orchestrator runtime probe (provided by parent): `task run -- status`, with `CARGO_TARGET_DIR=C:\cargo-target\motus-autonomy-missions`, `JOBS=1`, printed endpoint `http://127.0.0.1:47321/mcp` and `listening yes`; recorded at `MOTUS_AUTONOMY_AUDIT_REPORT.md:70`. This is a real application startup/status invocation; no valid mission was submitted, no remote model request or live desktop action was observed, so mission behavior remains unproven.
- Reused orchestrator hygiene probes (provided by parent): `cargo fmt` and `git diff --check` had clean output. These are formatting/diff facts only; they say nothing about runtime correctness.
- Current branch remains `feat/autonomy-missions` at HEAD `9c94c28`, dirty with source edits and untracked autonomy docs/evidence (`git status --short --branch`, current probe). The implementation docs are still untracked and thus not merged/shipped. Completion line: KEEP GOING — startup was exercised, but mission execution and external attribution/accounting were not.

## Latest current-source test command (parent-provided probe, 2026-12-06)

- `cargo test -j2 -p motus` exited 0. Runner output: 492 unit tests passed, 28 ignored, 3 acquisition contract tests passed, 8 boundary tests passed, 0 doc tests. This was run after the aggregate token budget edits. This is a machine command fact only; it is not evidence that the feature matches user intent or behaves correctly in a live mission.
- No valid mission was submitted. Live model routing, actual aggregate usage/cost accounting, vision payload behavior, desktop mission actions, cancellation and restart behavior remain unobserved.
- No source or docs drift update is implied by this command; previous startup probe and aggregate token cap caveat remain current per the parent-provided evidence above.

## Visual-question budget wiring and latest commands (parent-provided probes, 2026-12-06)

- The objective dispatch passes the shared mission budget and operation ID into `screen_capture_for_operation` (`src/tools.rs:1463-1471`). Its `ask` branch invokes `look` with both (`src/tools.rs` near the `screen_capture_for_operation` body; call at approximately line 5320 in current tree). `look` reserves a shared model request and output allowance via `MissionAiBudget::begin_request` (`src/tools.rs:5239-5240`), uses an operation-derived ID (`src/tools.rs:5242-5249`), records successful answer usage (`src/tools.rs:5258-5260`), and the model path records successful answer usage too (`src/tools.rs:1253-1255`). Shared-budget assertions check request counts, token accounting, reduced output allowance and refusal after exhaustion (`src/tools.rs:6810-6867`). These are source/test command facts; no live visual request was run.
- Latest parent-provided test command: `cargo test -j1 -p motus`, exit 0; runner output 492 unit tests passed, 28 ignored, 3 acquisition contract tests passed, 8 boundary tests passed, 0 doc tests. Latest parent-provided `task run -- status` compiled `motus`/`cli` and printed `endpoint http://127.0.0.1:47321/mcp`, `listening yes`. These are machine command outcomes only, not proof of intended or live mission behavior.
- No valid mission was submitted, and no remote visual inference was sent. Mission routing, image transfer, provider accounting/attribution, and desktop action behavior remain unobserved in a live mission. Aggregate measured token cap still allows one active request to push reported input usage above the cap because provider input usage arrives after the response; see `src/mcp.rs:459-460`, `MOTUS_AUTONOMY_GUIDE.md:59-62`, `MOTUS_AUTONOMY_AUDIT_REPORT.md:46`.

## Platform AI contract / correlation refresh (parent-provided source inspection, 2026-12-06)

- The local Platform AI contract is `B:\\platform\\inovacc-core\\ai\\apps\\cloudflare\\workers\\api\\ai\\CONTRACT.md`, endpoint `POST /v1/chat/completions`. It specifies required client `X-Operation-Id` on mutating calls (`CONTRACT.md:92`), echoed `x-operation-id` (`CONTRACT.md:140`), optional endpoint headers including `x-route-id`, `x-usage-input-tokens`, and `x-usage-output-tokens` (`CONTRACT.md:142-143`), and that response headers carry service-computed values (`CONTRACT.md:146-149`). Current contract header says newest `2.47.0` is built but unreleased (`CONTRACT.md:14-15`); deployed state was not checked.
- Motus sends `X-Operation-Id` and receives `x-model`, `x-route-id`, and `retry-after` in `src/ai.rs:440-477`; `Reply` has no separate server-issued request-ID field (`src/ai.rs:168-177`). Mission model calls use operation-derived identifiers (`src/tools.rs:1220-1230`, `src/tools.rs:5242-5249`). The inspected client source therefore establishes client correlation and route metadata only; no separate server-issued request ID is observed. Provider response IDs/usage headers are not established as separately consumed by this source path.
- Reused parent runtime probe after MCP-description edits: `task run -- status` recompiled `motus` and `cli`, then printed endpoint `http://127.0.0.1:47321/mcp` and `listening yes`. This is a startup/status command fact only. No valid mission or remote visual request was submitted; live mission behavior remains unobserved.

## MCP stdio runtime contract probe (parent-provided, 2026-12-06)

- An isolated current-worktree `motus.exe mcp stdio --own-engine` process, with `MOTUS_HOME` pointed at a temporary data folder, completed MCP `initialize` and `tools/list` with exit 0. It listed 57 tools including `motus_mission_submit` and its mission schema keys. No tool was invoked, so this proves only that the isolated binary served its MCP initialization/tool catalog; no mission was submitted and no desktop/model action occurred.
- A separate `motus mcp stdio` call forwarded to the already-running user server and listed 56 tools without `motus_mission_submit`. Inference from the differing lists: the existing active server predates this worktree's mission tool. This does not establish anything about that server's mission behavior beyond the missing listed tool.

## Modality-level budget and latest runtime evidence (parent-provided, 2026-12-06)

- Current `MissionAiBudget` records separate attempted text and visual request counts plus successful input/output token usage per modality (`src/tools.rs:1135-1142`, updates in `src/tools.rs:1227-1236`, operation usage report at `src/tools.rs:1952-1990`). Guide and audit narrative now describe modality-specific counts and tokens (`MOTUS_AUTONOMY_GUIDE.md:65`, `MOTUS_AUTONOMY_AUDIT_REPORT.md:46`). This is source-level accounting. Provider input tokens are reported after a reply; the earlier documented in-flight overage caveat still applies.
- Latest parent-provided `cargo test -j1 -p motus` exited 0; runner: 492 unit tests passed, 28 ignored, 3 acquisition-contract tests passed, 8 boundary tests passed, 0 doc tests. Machine command fact only; it is not proof of live mission behavior.
- Latest parent-provided `task run -- status` compiled `motus` and `cli`, then reported endpoint `http://127.0.0.1:47321/mcp`, `listening yes`. This status call checked the pre-existing server, not a valid mission. Prior isolated current-binary MCP `tools/list` exposed 57 tools including `motus_mission_submit`; the active older server exposed 56 without it (prior runtime evidence above).
- No valid mission or remote visual request was run. Live per-modality accounting, remote image delivery, provider attribution, and desktop mission actions remain unobserved.

## Latest rebuilt binary MCP tool-description probe (parent-provided, 2026-12-06)

- The latest rebuilt `motus.exe` ran `mcp stdio --own-engine` with isolated `MOTUS_HOME`; MCP `initialize` and `tools/list` exited 0. It listed 57 tools, including `motus_mission_submit`; the exposed description includes `max_tokens` and `max_remote_ai_requests`. No tool was invoked. This establishes the rebuilt binary's MCP catalog output only; no objective, model call, visual request, or desktop action was run.

## Modality-specific cost estimate and latest command evidence (parent-provided, 2026-12-06)

- Mission usage now records and prices text and visual token usage against their respective routes (`src/tools.rs:2001-2003`, `mission_cost_of` at `src/tools.rs:2303-2310`). The combined estimate is null if either modality has no configured price; the audit report describes this at line 46. Source also has a focused pricing assertion (`src/tools.rs:6221-6241`). This is local configured-price estimation, not authoritative Platform AI billing reconciliation or observed live cost.
- Latest current-source `cargo test -j1 -p motus` exit 0; runner output: 493 unit tests passed, 28 ignored, 3 acquisition contract tests passed, 8 boundary tests passed, 0 doc tests. This is a machine command fact, not evidence of live mission correctness.
- Latest rebuilt binary MCP `stdio --own-engine` probe with isolated `MOTUS_HOME` listed 57 tools including `motus_mission_submit` with all mission limit documentation; initialize/tools/list completed, no tool invoked. `task run -- status` compiled the CLI but reported the pre-existing older HTTP listener. No valid mission or AI request was run.
- Consequently live mission execution, remote inference/vision, per-modality provider accounting and realized cost remain unobserved.

## Isolated live MCP negative contract-path probe (parent-provided, 2026-12-06)

- The isolated current binary received `motus_mission_submit` with `contract_version: "mission/2"`; handler returned `code: invalid`, detail `contract_version must be mission/1`. Process exit was 0. The invalid version was rejected before operation creation, screen capture, or model request (per the observed handler path).
- This is a live negative contract validation probe only. No valid mission, remote inference, image transfer, or desktop action was run; those behaviors remain unobserved.

## Latest binary and isolated MCP refresh (parent-provided, 2026-12-06)

- After route-cost changes, `task run -- status` reported Cargo's current dev profile `Finished`; the status command then connected to the pre-existing HTTP listener (the older server), not the isolated current-worktree binary. This reports build/status command output only.
- In a separate isolated current-binary MCP session, initialize and `tools/list` exposed 57 tools including `motus_mission_submit`; `tools/call` with `mission/2` returned `invalid` and `contract_version must be mission/1`; process exit 0. This is still only a negative contract probe. No valid mission, model request, or desktop action ran.

## Concurrent output reservation and latest runtime probe (2026-12-06)

- `MissionAiBudget::begin_request` reserves remaining output allowance before a model request starts; `MissionAiReservation::drop` releases it on failure/drop, and `record` releases the reservation while adding provider-reported usage (`src/tools.rs:1197-1304`). The concurrency unit case reserves 80 then 20 tokens from a 100-token budget and releases unused allowance on drop (`src/tools.rs:7145-7167`). Provider-reported input usage remains unknown until response, so measured aggregate input can still exceed the cap.
- `task test -- -p motus` reported 496 unit tests passed, 28 ignored, 3 acquisition-contract tests passed and 8 boundary tests passed. This is runner output only; mission behavior and intent remain unproven by this result.
- `task build -- -p cli` finished with exit 0. The rebuilt binary ran `mcp stdio --own-engine` under isolated `MOTUS_HOME=C:\\temp\\motus-autonomy-runtime-probe`. `initialize` returned server version `0.1.1`; a `motus_mission_submit` call with `mission/2` returned `code: invalid` and `contract_version must be mission/1`. The call created no mission and made no AI request. An incomplete argument probe was rejected by MCP schema deserialization for missing `privacy_policy`.
- No valid mission, remote AI call, image transfer or desktop action was run. End-to-end execution, Platform AI attribution, cancellation and result completeness remain unobserved.

## Payload-bound approvals and latest runtime (2026-12-06)

- `src/operations.rs` schema 15 adds `approvals.payload_sha256`. The top-level `Tools::decide_at` path hashes serialized call arguments, uses the digest for approval lookup/creation, and does not add raw arguments to the approval row, trail or refusal response. `src/mcp.rs` passes serialized arguments for sensitive mutation/remote-call tools; `src/lib.rs` and `motus approvals` show the digest to the local operator. This is a payload integrity binding, not a readable action preview.
- `task test -- -p motus the_tool_gate_does_not_reuse_an_approval_for_changed_typed_text` reported 1 passed. Its test calls the gate with two different typed-text payloads: approving the first leaves the second denied, and re-submitting the first is admitted. The test does not dispatch an action to the desktop.
- The following `task test -- -p motus` reported 495 passed, 28 ignored, 3 acquisition-contract tests passed and 8 boundary tests passed. These are machine results; they do not prove mission-level approval behavior.
- The initial `task test -- -p cli` run had two control tests fail because the expected tool catalog lacked `motus_mission_submit`. `crates/cli/tests/control.rs` was updated to include the registered method. The subsequent captured output showed 38 CLI unit tests, 2 control tests, 1 demo test, 14 governor tests and 8 peer tests with no failures in those groups; build slot inspection after the process ended reported 0/2 slots in use.
- `task build -- -p cli` rebuilt the current worktree binary. In isolated `MOTUS_HOME=C:\temp\motus-autonomy-live-probe`, `motus.exe mcp stdio --own-engine` answered `status` as version 0.1.1 with automation `available`. The existing isolated database had been created by the previous schema-14 binary; the current engine migrated it to schema 15. Direct SQLite inspection returned `user_version=15` and found `approvals.payload_sha256` in the approvals table.
- No valid mission, remote Platform AI request or desktop mutation occurred. The currently installed/listening user service was not replaced; the normal HTTP endpoint remains on an older build without `motus_mission_submit`.
- Remaining approval gap: the mission's internal `LiveTools` guard still has no approval store or wait-for-approval checkpoint. The mission now has an explicit owner-scoped resume entry point, but it does not pause a live mission for an action-specific decision. The digest binding applies to top-level policy-gated calls and does not itself implement mission-side approval UX.

## Mission resume contract and isolated lookup probe (2026-12-06)

- `mission/1` has an optional `resume_of`; the MCP schema no longer requires `objective` so the stored objective can be reused only when a resume id is supplied. Normal missions still reject an empty objective (`src/mcp.rs:422-434`, `src/tools.rs:2918-2948`).
- Resume lookup is scoped to the caller. The source requires the prior operation to be interrupted, checks its mission contract and mutation scope, subtracts cumulative model calls, attempted remote requests, successful input/output tokens and elapsed time from the stored limits, retains any narrower cap, and refuses if a usage counter is absent (`src/tools.rs:2993-3175`). A missing report after restart is deliberately refused as `mission_usage_unavailable`.
- `task test -- -p motus resumed_mission_limits_subtract_prior_usage_and_never_widen` reported one test executed; the latest `task test -- -p motus mission_` reported 14 tests executed. A parallel full package run reported 497 unit tests passed and one unrelated shared-desktop assertion failed with `desktop_busy`; rerunning that case alone reported one passed. The subsequent serialized `task test -- -p motus -- --test-threads=1` reported 498 unit tests passed, 28 ignored, 3 acquisition-contract tests passed and 8 boundary tests passed. These are runner facts, not proof of live mission behavior.
- The rebuilt CLI's isolated MCP `tools/list` showed `resume_of` as an optional property and listed only `contract_version`, `allow_mutations` and `privacy_policy` as required. With no `objective` and a nonexistent `resume_of`, a `mission/1` call returned `operation_unknown`. This exercised parameter deserialization and owner-scoped lookup only; no mission was created and no model request occurred.
- No valid interrupted operation was resumed. Current end-to-end resume, cross-owner refusal, restart budget recovery with complete usage, and mission-internal approval waiting remain unobserved or unimplemented.

## Encrypted approval preview and mission pause source update (2026-12-06)

- `src/approval_preview.rs` adds DPAPI-protected local preview files with an argument-size limit, safe approval-ID path validation, explicit read/remove functions, and source tests for encryption, ID binding, and path traversal rejection. No plaintext preview is written to the operation DB or notices.
- `Tools::decide_at` now persists encrypted previews for top-level pending policy approvals. `motus approvals show <id>` decrypts only a pending request and checks the preview's tool and payload hash against the DB row; approve, deny, expiry, mismatched payload and unknown ID paths remove preview files where reached.
- The production mission guard now points at the operation store. `LiveTools` creates a one-use digest-bound request when an internal call is denied, writes the encrypted preview before creating a pending DB row, sets the shared cancellation flag, and shares the pending approval ID with child runs. `carry_out` records `interrupted` / `awaiting_approval` and the compact summary exposes the ID. A subsequent `resume_of` is intended to retry the same call through the normal digest gate.
- `crates/cli/src/commands.rs`, `crates/cli/src/main.rs` and `docs/COMMANDS.md` add `motus approvals show <id>`. A projection unit test asserts that the compact operation response includes the approval ID and excludes sensitive arguments.
- These are source observations only. `almanac procs memory verdict --format json` returned `build: wait`, `pressure: critical`, `jobs: 0`; no build, tests, binary invocation, or live mission was run after these edits. Compile correctness and runtime cancellation/approval/resume behavior are open.

## Current binary smoke and authorization boundary (2026-12-06)

- After completing the test-only `LiveTools` initializer and correcting the notice timestamp type, `cargo build -j2 -p cli` exited 0 in `C:\cargo-target\motus-autonomy-missions`. This compiles the production CLI and engine; it does not compile the `cfg(test)` target or establish behavior.
- The rebuilt CLI `approvals show --help` printed the new command shape. `motus ai models` exited 0 and listed the configured Platform AI host and routes without calling the service. A current-user `ai_key.dpapi` file exists in the default Motus data folder; its contents were not read and the credential was not validated.
- `motus doctor` exited 0 and reported an interactive input desktop and available hooks. This checked environment prerequisites; it did not operate the desktop.
- The rebuilt binary ran `mcp stdio --own-engine` in isolated `MOTUS_HOME=C:\temp\motus-autonomy-approval-mcp-real`. MCP `initialize` and `tools/list` exited 0; the process reported `[state] available`, listed 57 tools including `motus_mission_submit`, and its live description contained `awaiting_approval` and `motus approvals show`. No mission tool was called, no remote AI request was sent and no desktop input was issued.
- A full real mission and a proposed sensitive action have not been exercised. The agent asked for authorization to use synthetic data in Notepad and Platform AI; that scope is still pending. At the time of this section, no action was invoked. The later “Current binary approval refusal and preview scenario” supersedes the earlier statement about preview/deny: the top-level refusal, preview display and denial cleanup were run there. Mission-internal pause, approval, resume, remote inference and real UI interaction remain unproven.

## Current binary approval refusal and preview scenario (2026-12-06)

- Ran `python C:\temp\motus-approval-e2e.py` against `C:\cargo-target\motus-autonomy-missions\debug\motus.exe`, with isolated `MOTUS_HOME=C:\temp\motus-autonomy-approval-e2e-real`, `[policy] level = 0`, recording off, and synthetic text `Synthetic approval preview marker 7E89`.
- The real MCP `tools/call` returned `action=keyboard_type_text`, `status=refused`, `code=policy_denied`, and an approval ID. The CLI `motus approvals show <id>` exited 0 and displayed the synthetic preview. `motus approvals deny <id>` exited 0; the corresponding `approval-previews/<id>.dpapi` file no longer existed.
- Captured structured result: `mcp_exit=0`, `show_exit=0`, `synthetic_preview_visible=true`, `deny_exit=0`, `preview_exists_after_deny=false`, `desktop_input_permitted=false`, `platform_ai_called=false`. This exercises the application binary, MCP transport, policy refusal, encrypted preview read, CLI denial, and cleanup. The level-0 policy denied before any desktop input; no remote inference was invoked.
- It does not exercise a valid mission, mission-internal approval pause, approving and resuming, Platform AI, or real UI interaction. Those remain unobserved; do not count this as mission completion evidence.

## Current binary payload-binding scenario (2026-12-06)

- Ran `python C:\temp\motus-payload-binding-e2e.py` against the current worktree binary in isolated `MOTUS_HOME=C:\temp\motus-autonomy-payload-binding-e2e`, with policy level 0 and synthetic text payloads.
- First MCP call refused `Payload A synthetic marker` with `policy_denied`; CLI `approvals approve <id>` returned exit 0. A second MCP call with `Payload B changed synthetic marker` also returned `policy_denied` and a different approval ID. The second request was denied with the CLI. Structured result: both MCP process exits 0; first approval CLI exit 0; changed payload refused; `approval_id_changed=true`; second denial CLI exit 0; `desktop_input_permitted=false`; `platform_ai_called=false`.
- This is a real current-binary/MCP/CLI run for approval issuance, explicit approval, changed-payload refusal and distinct approval binding. The approved action was deliberately not replayed, so desktop dispatch after approval is untested. No mission or remote inference ran.

## Current binary mission route fail-closed scenario (2026-12-06)

- Ran `python C:\temp\motus-mission-route-failclosed-e2e.py` against the current worktree binary in isolated `MOTUS_HOME=C:\temp\motus-mission-route-failclosed-e2e`. The `mission/1` arguments were otherwise valid; the isolated config set `ai.base_url = https://example.invalid`.
- MCP returned `status=refused`, `code=model_not_platform`, and the detail that `mission/1` only sends to `https://ai.inovacc.dev`. A direct SQLite lookup of `operations` found 0 matching mission rows. Structured result says `platform_request_sent=false` and `desktop_input_permitted=false`.
- This is an actual fail-closed route-policy path through the current binary. It does not prove valid Platform AI authentication, a live request, mission execution, or the provider outage/expiry behavior.

## Current binary missing Platform AI credential scenario (2026-12-06)

- Ran `python C:\temp\motus-mission-missing-key-e2e.py` against the current worktree binary with isolated `MOTUS_HOME=C:\temp\motus-mission-missing-key-e2e`, default Platform AI host, and no `ai_key.dpapi` file.
- A validly shaped `mission/1` call returned `status=refused`, `code=ai_key_missing`, detail `no key is stored; pipe it to motus ai key set`. SQLite contained 0 operations matching the objective. Structured result says `ai_key_file_present=false`, `platform_request_sent=false`, and `desktop_input_permitted=false`.
- This proves the missing-credential preflight path in the isolated scenario. It does not establish whether the user's separate default Motus key is valid, and it does not prove live Platform AI authentication or service behavior.

## Current binary unreadable Platform AI credential scenario (2026-12-06)

- Ran `python C:\temp\motus-mission-unreadable-key-e2e.py` against the current worktree binary with isolated `MOTUS_HOME=C:\temp\motus-mission-unreadable-key-e2e`, default Platform AI host, and a synthetic invalid DPAPI byte fixture in `ai_key.dpapi`.
- A validly shaped `mission/1` call returned `status=refused`, `code=ai_key_unreadable` (`CryptUnprotectData failed: The parameter is incorrect`). SQLite contained 0 operations matching the objective. The structured result reports `platform_request_sent=false` and `desktop_input_permitted=false`.
- This exercises the unreadable-key preflight with a deliberately invalid local fixture. It does not read or validate the user's actual credential and does not cover server-side invalid/expired-key responses.

## Current binary privacy opt-in refusal scenario (2026-12-06)

- Ran `python C:\temp\motus-mission-privacy-optin-e2e.py` against the current binary in isolated `MOTUS_HOME=C:\temp\motus-mission-privacy-optin-e2e`, with no AI key and `privacy_policy=local_only`.
- The validly shaped request returned `status=refused`, `code=invalid`, detail `privacy_policy must be authorized_platform_ai`; SQLite had 0 matching operations. The AI key remained absent, and the captured result says no Platform request or desktop input occurred.
- This tests the contract's explicit remote-data-authorization gate only; it does not exercise prompt injection or content filtering during an authorized mission.

## Reproducible isolated mission preflight harness (2026-12-06)

- Added `scripts/verify_autonomy_preflights.py`. Command: `python scripts/verify_autonomy_preflights.py C:\cargo-target\motus-autonomy-missions\debug\motus.exe`.
- The script runs the current Windows CLI over MCP stdio in fresh temporary `MOTUS_HOME` folders, then checks each SQLite operation table. It covers wrong host, missing key, unreadable synthetic DPAPI bytes, and `privacy_policy=local_only`; it does not build, call Platform AI, or send desktop input.
- First invocation exposed a harness cleanup defect: Python's SQLite connection was still open while `TemporaryDirectory` removed its files (`WinError 32`). The script now closes the connection explicitly. The repeated command returned exit 0 and printed four real runtime refusals: `model_not_platform`, `ai_key_missing`, `ai_key_unreadable`, and `invalid`, each with `operation_rows=0`. This is runtime evidence for those preflight refusals only, not a valid mission.
- Read-only credential metadata check: `%APPDATA%\motus\ai_key.dpapi` exists, length 294 bytes, modified 2026-12-04 14:05:02 -03:00. The value was not read. File presence says nothing about DPAPI decryptability, Platform AI acceptance, quota, or deployed route.

## Current binary execution-mode runtime probe (2026-12-06)

- Ran `python C:\temp\motus-mission-modes-e2e.py` with a new temporary data folder per mode and validly shaped `mission/1` requests.
- The current binary refused all three audit modes: `interactive`, `supervised`, and `diagnostic`; each returned `status=refused`, `code=invalid`, detail `execution_mode must be autonomous`, and 0 matching operation rows. Each MCP process exited 0.
- This is runtime evidence that T06 is currently not delivered. No model request or desktop input occurred. It is not an implementation of those modes.

## Current binary `motus_cancel` contract check (2026-12-06)

- Updated the MCP tool description to distinguish normal cancellation from `pause=true`, explain that the active tool finishes before the next model/tool boundary, and state the separate resume entry points for `mission/1` and acquisitions. It also says other operation types have no resume contract.
- Built the CLI in `C:\cargo-target\motus-localdata` and launched its real `mcp stdio --own-engine` process with an isolated temporary `MOTUS_HOME`. MCP `initialize` and `tools/list` returned exit code 0; the returned `motus_cancel` description contained the new pause and resume instructions.
- Rebuilt after correcting the `pause` argument schema. A second isolated MCP `initialize`/`tools/list` run returned exit code 0; the live schema description listed resume routes for mission/1, legacy objectives and acquisitions, and stated that other operation types have no resume contract.
- This run only reads the MCP catalog. It did not submit, cancel, pause, or resume an operation. Runtime pause latency and actual mission resume remain unobserved.

## Visible live Notepad input smoke test (2026-12-06)

Purpose: demonstrate the currently connected Motus desktop-control path visibly, while leaving the pre-existing unsaved Notepad document untouched. No Platform AI call or mission submission was made.

- Acquired the Motus desktop lease `5e04ccdd0971983cdf30a0282eaacc86`; `windows_list` found Notepad window `7865668`.
- Motus `windows_activate` returned `status=completed`, `foreground_is_target=true`, operation `fec238b9dcdd6416569ca1f6bcee2b6a`.
- The existing Notepad tab showed unsaved content, so Motus sent `ctrl+n` to create a separate blank tab. The call returned `status=completed`, operation `7cd21107f7ffcef9fb505197c127a5db`.
- Motus `keyboard_type_text` sent a synthetic 35-character marker to the new tab. The call returned `status=completed`, `chars_typed=35`, operation `7f3c129c5e49415bdb03ae38767d75b9`. A subsequent desktop screenshot visibly showed the marker in the new tab.
- Motus released the desktop lease. The pre-existing unsaved tab was left intact; the new test tab remains unsaved.
- This is direct runtime evidence of window activation, keyboard input and an observed Notepad result. It is not evidence of a single delegated autonomous mission, internal planning, Platform AI routing, recovery, approval, or final-result validation.
- Motus evidence paths returned by the live server (stored under its then-active Roaming home): activation `C:\Users\dyamm\AppData\Roaming\motus\evidence\1796608518406-fec238b9dcdd6416569ca1f6bcee2b6a-2-after.png`; new-tab action `C:\Users\dyamm\AppData\Roaming\motus\evidence\1796608534554-7cd21107f7ffcef9fb505197c127a5db-2-after.png`; typing action `C:\Users\dyamm\AppData\Roaming\motus\evidence\1796608549869-7f3c129c5e49415bdb03ae38767d75b9-2-after.png`. Typed text is not copied into this report.
- After releasing the desktop lease, an SQLite online backup and incremental `robocopy` synced the current Roaming data into `C:\Users\dyamm\AppData\Local\Motus`; the copy reported 16 copied files and 0 failures, including the three action evidence records and PNGs. The old source remains because other Motus processes are still running.

## Fresh scout pass (2026-12-06, current tree after autonomy evidence brief)

- Current `git status --short --branch` reports branch `feat/autonomy-missions`, HEAD `9c94c28`, and dirty files across README, CLI, docs, engine, tests; untracked autonomy report/guide/benchmark, this evidence file, `docs/.project/`, `scripts/verify_autonomy_preflights.py`, and `src/approval_preview.rs`. `git log -5 --oneline --decorate` still ends at merge PR #55; `HEAD` equals `origin/main`, not the feature branch. Current branch has no upstream in status. Packed refs have tags `v0.1.0`, `v0.1.1`, only `origin/main`; no GitHub probe this turn.
- Docs inventory changed since prior scout: `docs/.project/align/ALIGNMENT.md` now exists, header says `head=9c94c28 date=2026-12-06 branch=feat/autonomy-missions` (line 1); `MATURITY.md` and `COMPLETION.md`, ROADMAP, BACKLOG and ISSUES remain absent (`rg --files docs`). Alignment is untracked in git status; it is an in-worktree orientation artifact, not committed/shipped. Its claims cite the current evidence file and audit; tests cited therein are recorded historical run results, not a fresh test probe from this scout.
- Current README rev013 dated 2026-12-06 (`README.md:2`) replaced the earlier immediate-stop sentence with: input takes priority, Motus stops issuing later synthetic events after detection, and already-delivered events cannot be undone (`README.md:4-7`). `src/desktop.rs:3-6,360` supports stopping an action at a later step / before irreversible action; claim is appropriately bounded in wording. Runtime timing remains unknown.
- The audit report records a serialized `task test -- -p motus -- --test-threads=1` result of 498 unit passed, 28 ignored, 3 acquisition contract passed, 8 boundary passed, 0 doctests (`docs/.project/align/ALIGNMENT.md:10`, `MOTUS_AUTONOMY_ALIGNMENT_EVIDENCE.md:133`). This scout did not rerun it; whether any current edits followed that test snapshot is unknown. Separately recorded live MCP refusal/preflight scenarios and a low-level Notepad smoke test are explicitly described in `MOTUS_AUTONOMY_ALIGNMENT_EVIDENCE.md:153-220`; none submits a valid autonomous mission or contacts Platform AI.
- Code/docs now describe the mission/1 API, owner-scoped resume, payload-bound approvals, encrypted local preview and shared request/time/token budgets (`src/mcp.rs:423-466,1831-1847`; `src/tools.rs:1693-1714,1769-1779,1875-1907,3246-3322`; `MOTUS_AUTONOMY_GUIDE.md:54-87`). Unit/source evidence is not live mission proof. A live low-level keyboard smoke is recorded but does not establish autonomy (`MOTUS_AUTONOMY_ALIGNMENT_EVIDENCE.md:210-220`).
- Drift: no new CHECKOFF established for autonomous mission delivery. PROMISED-BUT-ABSENT: none established; guide/report accurately call unsupported modes and live acceptance open. CONTRADICTION: none newly established after README wording correction. STALE-ANALYSIS: no commit delta can be counted for ALIGNMENT (`head` matches); however it is untracked and its currentness after subsequent dirty edits cannot be proven by this scout. The audit report and evidence are also untracked and refer to same-day working-tree snapshots, not committed source.
- ATTACKED: README's input-priority guarantee against `src/desktop.rs:3-6,360` — no false “instant undo” claim remains in the current wording; the code still only proves a later action boundary, and runtime latency was not measured. Tried to falsify README.md:14 (“Nothing leaves the machine except” model calls): this pass did not audit every network/transmission path, so the claim remains unverified. Tried to falsify the mission guide's budget guarantees against `src/tools.rs` and its tests as cited above; no contrary source fact found, but live provider behavior is unmeasured.
- HARD-RULES: none; root and member manifests retain short package names `motus`, `win32`, `build`, `link`, `cli`, each `publish = false` (Cargo.toml:16-20; crates/desktop/win32/Cargo.toml:1-5; crates/build/Cargo.toml:1-5; crates/link/Cargo.toml:1-5; crates/cli/Cargo.toml:1-5). Task runner remains Taskfile.yml:13-44.

Open questions: fresh build/test result after all present edits; GitHub PR/CI/issues and upstream freshness; whether the in-progress ALIGNMENT and audit are current at completion; valid mission execution, mission-internal pause/approve/resume, cancellation timing, real Platform AI route/account usage, live visual workload, and aggregate-budget behavior with actual concurrent calls.
