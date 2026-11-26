# Motus wave status
<!-- rev:024 (RFC 3339) 2026-11-26T00:52:20Z -->

Measured state of the tree, not a plan. "Seen running" means observed on DESKTOP-V9275JM
(Windows 11, two monitors, virtual desktop 2097x2160 at (-177, 0)) through the live check
`B:\monorepo\.scripts\04-ZH_live_motus_notepad.ps1`, an MCP client over HTTP, on 2026-11-05.
"In code since `<commit>`, not observed" (added 2026-11-25) means read from `main` and not yet seen
running. Open defects are in [BUGS.md](BUGS.md); work on branches not merged is listed at the end.

| Wave | State | Evidence |
|---|---|---|
| 0 Discovery | Done in chat. No reusable desktop code in `B:\platform` (probe: `rg --no-ignore` for SendInput / LL hooks / UIA / BitBlt / DPAPI / StreamableHttpService, zero hits; validated with `Argon2`). WinApp CLI not yet analysed. | — |
| 1 Foundation | Executable, Tokio, TOML config created on first start, token, Ctrl+C, CLI `run/status/doctor/config show/mcp setup/mcp status`. No `pause/resume/stop` command; the notification-area icon (`RunOptions::tray`, on by default) has "Pausar agentes", "Reanudar agentes" and "Salir de Motus" (in code since 4cc269a, not observed). | config tests; seen running |
| 2 Desktop model | Per-monitor DPI v2, virtual desktop, window list (title, class, process, frame bounds, cloaked filtered). No UIA element inspection, no snapshot staleness checks. | seen running |
| 3 Human priority | LL mouse + keyboard hooks, injected flag, epoch checked between every step and every 4 ms of waits, pause until quiet period, locked/secure desktop refusal. Emergency stop driven by the tray menu's Pause and Resume (`src/app.rs:82-83`, in code since 4cc269a, not observed). Open: a pause with nobody at the computer ([BUG-002](BUGS.md)). | state tests; **interruption by real physical input not yet observed** |
| 4 Input | SendInput absolute moves with pixel verification, buttons, Unicode typing, Enter/Tab, Backspace; one scheduler lock. `mouse_scroll` (wheel notches in bursts, ≤50 per direction), `mouse_drag` (human motion with the button held; always released), `keyboard_press_keys` (modifiers down in order, up in reverse, scan code and extended flag set; the Windows key, Ctrl+Shift+Esc and Ctrl+Alt+Delete refused). | normalize + keys tests; seen running 2026-11-06 in Notepad (120 lines): 8 notches down took line 1 off screen and 20 up brought it back; drag across line 1 then `backspace` left exactly the other 119 lines; `win+r` refused |
| 5 MCP | Streamable HTTP on 127.0.0.1, bearer token, Origin rejection, loopback Host check (rmcp), 11 tools at the measurement; 12 on `main` since b63cb0f (`actions_history`); 13 with `keyboard_type_file` (reads an absolute path to a UTF-8 text file of at most 64 KiB and types it through the same action as `keyboard_type_text`; also `Hand::type_file`; in code since 16157c6 (#5), not observed). Also stdio for one parent process, no port and no token (`mcp_stdio`, since 1f00f47), and the same actions in process with no server (`motus::Hand`, since 74463ce; `default-features = false` drops the server since 310666b). 14 with `wait` (D0c, `feat/wait-tool`: lets up to 120 000 ms pass with no input, also `Hand::wait`; not observed; the wait for a change on screen is still owed, [BUG-006](BUGS.md)). Milestone 5.4 run end to end (capture, find Notepad, click, type, capture, verify). | seen running: 401 without token; Notepad text read back by UIA equals the 41 typed characters |
| 6b Typing read-back | Before typing, UI Automation reads the focused control (kind, password flag, class, text); after, it re-reads and checks the text was inserted exactly once → `verification`: `verified` / `mismatch` / `focus_moved` / `not_available`. Password fields are never read. Reports carry the field kind, never its content. | verify tests; seen running 2026-11-06: Notepad (`RichEditD2DPT`, document) reported `verified` |
| 6 Capture | GDI BitBlt: desktop, window bounds, region; downscale to 1568 px; PNG. No WGC. | image tests; seen running |
| 7 Motion | Bézier sweep, skewed minimum-jerk speed, tremor, off-target arrival, pause, optional extra correction, exact final pixel. | 9 motion tests over 50–200 seeds |
| 8 Typing | Layout geometry for US, ABNT2 and ES (rows, stagger, fingers, neighbours, dead keys), chosen from the foreground window's keyboard layout; timing from finger travel, same-finger and hand alternation, shift and dead-key strokes, per-word bursts, sentence pauses. Typos A–E (adjacent key, dropped double letter, premature, omitted, swapped), 1–5 per paragraph of six or more words, corrected with real Backspace presses, only for prose going to a non-password document field. A stop inside a correction is reported with the wrong characters left. Typing profile fixed to multi-finger (not configurable yet). Characters are still sent as Unicode. | 9 typing + 4 keyboard tests (plans replay to the exact text over 150 seeds × 3 layouts × 3 profiles); seen running 2026-11-06: 362 Portuguese characters into Notepad, layout `abnt2`, 3 typos corrected, motus `verified`, independent UIA read equal |
| 9 Idle jiggle | After `idle.jiggle_after_seconds` (default 90, 0 = off, minimum 30) with no input of any kind — physical, agent action or previous jiggle — the pointer moves `idle.jiggle_pixels` (default 2) and back. Runs only when `available` and the scheduler is free that instant; if the person moves between nudge and return, the pointer is left to them. `status` reports period, pixels and count. | idle + config tests; seen running 2026-11-06 with a 30 s period: one jiggle at 31 s, pointer back at its start (928,582), state stayed `available`. The 60 ms intermediate position was not observed. On `feat/idle-gestures` (2026-11-26, self-verified, same model): with `idle.jiggle_gestures` (default on) the jiggle is one of three gestures drawn at random, `src/gesture.rs`: the nudge, a quick zigzag from side to side whose strokes differ in length and climb or drop, or one to three loops (`last` says `loops`) that are an oval which never closes (each pass at least 3 px from the one before and the ends apart, except where an edge of the desktop cuts the path short), small or large; the pointer then returns to where it rested, and a touch by the person, the emergency stop or an agent action waiting for its turn ends the gesture where it is, looked at before every step and at least every 8 ms (the look and the step are two calls, so one step can still follow an input by microseconds, as in an agent action). `status` adds `gestures` and `last`. 12 planner tests and 2 for the yielding, each seen failing with its line broken; library suite 97 passed before the merge of main, clippy exit 0. **No gesture was run on the desktop**: how it looks and whether the hook ever counts it as the person are not observed |
| 10 Sessions/recovery | Operation ids; the last 256 reports in memory and in `operations.jsonl` (append, compacted at 1024 lines; no typed text or screen content), reloaded on start and marked `from_previous_run`. Every action takes an optional `idempotency_key` (1–128 visible ASCII): a repeat returns the earlier report marked `replayed`, checked under the scheduler so a duplicate in flight waits and replays; a refused action does not use up its key. No agent sessions or leases. Since b63cb0f, an append-only step history (`steps.jsonl`, typed text recorded only as a character count) read by `actions_history` (the last 25 steps), not observed. | journal tests; seen running 2026-11-06: same key twice, then after a restart — one execution, both repeats returned its operation_id, the third with `from_previous_run`; a key with a space refused |
| 11 Claude Code | `motus mcp setup` written; not yet run against this machine's Claude Code. Used from Claude Code through the plugin and the `motus-operator` subagent. | live plugin check 2026-11-06 ([BUG-001](BUGS.md)); `motus-operator` runs 2026-11-15 and 2026-11-25 ([BUG-002](BUGS.md) to [BUG-006](BUGS.md)) |
| Recording | One local MP4 per accepted agent action, of the target monitor, under the Motus data directory (`recordings`); `[recording]` on by default at 5 fps (1-15); runs `ffmpeg`, which must be on `PATH`. Paths appear in `actions_history`. | in code since b63cb0f, not observed ([BUG-005](BUGS.md)) |
| 12 Hardening | Token sealed with DPAPI for the current user (`token.dpapi`, entropy-bound); a plain `token` from an earlier version is sealed with the same value and removed. Rate limits per kind of request: with the valid token, bursts of 60 and 30/s; without it, bursts of 20 and 10/s, then 429, and the connection is closed. At most 32 connections served at once (one past that is closed); a connection that sends nothing for 5 s is dropped, or sooner once it is the oldest of 16 still waiting for a first byte. | dpapi + token + limit tests; seen running 2026-11-06: plain file removed, sealed file without the token, other entropy refused, 200 with the token and 401 without, token absent from motus output. The first build shared one bucket: a tokenless 4-thread flood left the real client 3 of 50 answers; after the split, under the same flood, 50 of 50. 40 silent sockets blocked the client for over 30 s; with the first-byte timeout it was answered in 5.0 s, and with the 16-pending cap in 267 ms |
| Action border | Operator request 2026-11-06: a red border (`indicator.border_pixels`, default 3, 0 = off, 2–20) around the whole monitor where the action lands (the pointer's target, or the foreground window's monitor for keys), shown only while an action runs; click-through, never focused, excluded from captures (`WDA_EXCLUDEFROMCAPTURE`); `status` reports it. | strips + config tests; seen running 2026-11-06 during the Notepad demo, sampled from outside every 150 ms: visible during each action as four 3 px strips framing 0,0–1920,1080, hidden between actions (4 of 307 samples caught it mid-show with 2–3 strips) |
| 13–15 | Not started. | — |

Machine results (self-verified, same model, 2026-11-06): `cargo test` 65 passed; `cargo clippy --all-targets -D warnings` exit 0.
Run again on 2026-11-25 on `fix/lint-gate` (D0a of [designs/motus-one-product.md](designs/motus-one-product.md),
self-verified, same model): `cargo test` 71 passed; `cargo clippy --all-targets -- -D warnings` exit 0;
`cargo fmt --check` exit 0. Nothing was run on the desktop.
On `fix/drop-safe-run` (D0b, same date, self-verified, same model): `cargo test` 77 passed; clippy with all
targets and with `--no-default-features` exit 0; the six new `code` tests fail with their tested line broken.
New reports and steps carry `code`, and a report loaded from an earlier run gets one from its status; an
operation outlives a dropped caller; `cancel_running` names the execution it saw and has no caller yet. Not
covered by a test: the cancel flag inside a real action, the cleanup after a panic, and the `failed` code of a
typing run Windows refuses part way. Not observed on the desktop. Codex reviewed the first commit (five findings,
fixed in the second).
On `feat/wait-tool` (D0c, same date, self-verified, same model): `cargo test` 82 passed; clippy exit 0. The
`wait` tests run on a paused clock and assert exact times (120, 50 and 0 ms); with three lines of `src/wait.rs`
broken (the limit, the reason of a stop, the end condition) all four failed. A wait is never shorter than asked
and can be longer on a starved runtime; a stop set and cleared within 50 ms is not seen. Codex reviewed the first
commit (three findings, answered in the second). Not covered by a test: the tool through MCP, and the emergency
stop of a running engine ending a wait. Not observed with an agent.
On `fix/zero-delta` (D0d, same date, self-verified, same model): `cargo test` 82 passed in the library and the
eight new `activity` tests in `win32`; clippy exit 0; each new test fails with its tested line broken. A mouse
move with no displacement no longer counts as the person's, unless the pointer is on an edge of its clip area
or of its monitor, or Windows does not answer; `status` shows the last counted event. Codex reviewed it twice
(three findings, then one still open and two new; answered in the second and third commits)
([BUG-002](BUGS.md), still open: the hook itself has no test and nothing was observed running).
On `feat/cli-binary` (D1a, 2026-11-26, self-verified, same model): the program `motus` is the package
`crates/cli` (commands `run`, `status`, `doctor`, `config`, `mcp stdio`, `mcp setup`, `commands`);
[COMMANDS.md](COMMANDS.md) is its own output. `cargo test` now covers the three packages: 82 in the library, 4
in `tests/boundary.rs` (G1, G9; 5 after the review: package families and build dependencies, bytes instead of text, the checkout checked), 4 in `cli`, 15 in `win32`; clippy with all targets exit 0. Seven of the eight
new tests fail with their tested line broken; `the_tree_is_well_formed` was not falsified. Seen running:
`cargo run -p cli -- status` printed the endpoint and `listening yes` against the server already running on
this machine. Not run from the new program: `run`, `doctor`, `config`, `mcp stdio`, `mcp setup`. Until this
change `cargo test` and `cargo clippy` at the root covered only the library package, so the earlier lines above
that say "clippy exit 0" did not lint `win32`'s tests; the one error that hid there (items after a test module
in `activity.rs`, from D0d) is fixed here.

## Not on `main` (2026-11-25)

| Branch | Commits not on `main` | What it carries | State |
|---|---|---|---|
| `feat/window-switch` | 3 | `windows_activate`, `windows_minimize`, Win+Tab, `keyboard_hold_keys`, "Mantener activo" ([BACKLOG](BACKLOG.md) M-1, M-3, M-4; [BUG-004](BUGS.md)) | no pull request; 7 behind `main` |
| `fix/locked-session-window-switch` | 4 | the locked session read from the session's own state, nothing sent or kept awake while locked; built on `feat/window-switch` | no pull request |
| `fix/locked-session` | 1 | the same locked-session fix without the window switch | no pull request |
| `feat/capture-around-actions` | 1 | a capture before and after each action, `[capture]` config, per-call `capture` argument ([BUG-005](BUGS.md)) | no pull request |
| `feat/clipboard-history` | 3 | desktop sessions shared across MCP clients | PR #4 open |
| `docs/index-rule` | 2 | the organization-index rule | PR #1 open |
