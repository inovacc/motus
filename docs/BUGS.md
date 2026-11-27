# Motus library: defects
<!-- rev:019 (RFC 3339) 2026-11-26T16:44:10Z -->

Defects to fix in `inovacc/motus`. Limitations accepted on purpose do not go here.

## BUG-001: typing with a corrected typo left an extra character in Notepad

- **Found:** 2026-11-06, live check of the Claude Code plugin (monorepo `.scripts/64-ZH_live_motus_plugin.ps1`,
  log `64-ZH_live_motus_plugin_testhome.log`), library at 1f00f47, Windows 11 Notepad, ABNT2 layout.
- **Observed:** `keyboard_type_text` with "Motus plugin: hello from the subagent." (38 chars, prose, so
  `typing::plan` allowed typos) reported `typos_corrected: 1` and its own verification `mismatch`. Notepad
  read back through UI Automation (independent of Motus): "Motus plugin: hello from the subagente."
  (39 chars, an extra `e` before the full stop).
- **Ruled out (2026-11-06, reading the code):** the plan. `typing::tests::every_plan_replays_to_the_exact_text`
  replays every plan for US, ABNT2 and ES, three profiles and 150 seeds per text, to the exact text; and no
  typo kind (A-E), with or without a lost Backspace, produces a trailing `e`: each leaves a misplaced
  consonant instead.
- **Leading hypothesis, not yet tested:** Notepad's own autocorrect, not Motus. Notepad 11.2607.14.0 runs with a
  Portuguese UI ("Bloco de notas") and the pt-BR input language; "subagent" is not a Portuguese word and
  "subagente" is, one letter away, and the change appeared exactly where a word ends and "." follows, which is
  where autocorrect fires. The earlier proof 59-ZH (English-only text) matched exactly.
- **Next (needs the desktop, so only with the operator's go):** type the same sentence with Notepad's
  autocorrect and spell check turned off, and once with a sentence whose words are not one letter from a
  Portuguese word. Matching text there closes this as a Notepad effect; the read-back already reports
  `mismatch`, which is the right answer either way. The plan's seed is in the report since 01077fe
  (`typing_seed`, `src/desktop.rs:907`), so a mismatch can be replayed.
- **Impact:** the reported verification already says `mismatch`, so the caller is told; the text in the
  field is wrong until the cause is known.

## BUG-002: `paused_by_human` with nobody at the computer

- **Found:** 2026-11-15, Vagaluz self-checks driven by the `motus-operator` subagent (motus 0.1.0 at
  `%LOCALAPPDATA%\motus\bin`), three runs between about 16:30 and 17:20 UTC.
- **Observed:** `status` answered `paused_by_human` on every call for 5 minutes and longer. The "resumes in"
  countdown went back to about 59 s again and again, so new non-injected input kept arriving. In one run the
  pointer was seen moving from (1361, 662) to (1487, 614) between two status calls. The operator states nobody was
  using the computer: "Ese es un bug de motus. No hay nadie utilizando la computadora."
- **Where the decision is made:** `crates/desktop/win32/src/activity.rs:52-74`. Every low-level mouse or keyboard
  event without `LLMHF_INJECTED` / `LLKHF_INJECTED` counts as the person's (`record`). That includes zero-distance
  mouse moves and events from any non-injecting source (a jittering or idle wireless mouse or touchpad, a pen or
  touch digitizer, remote-desktop or KVM software, another tool that drives input below `SendInput`).
- **Not known yet:** which source produced those events on this machine. The pointer move above was real, but
  its origin was not seen.
- **Next:**
  - Record, in the hook, which device and message produced each counted event and the pointer delta, and show
    the last counted event in `status`, so a false pause can be traced.
  - Ignore mouse moves with zero displacement (or below a few pixels within one tick) before they count.
- **Test:** a hook-level unit test feeding a zero-delta, non-injected move must not reset the quiet timer.
- **Change on `fix/zero-delta` (2026-11-25, D0d):** the decision is a pure function, `mouse_counts`
  (`crates/desktop/win32/src/activity.rs`): a non-injected `WM_MOUSEMOVE` that leaves the pointer where the
  previous mouse event left it does not count; a button, the wheel and a move that displaces the pointer do.
  The comparison is against the previous mouse event of any origin, not the previous physical one as the design
  table says: after Motus moves the pointer, an idle device reports the new position, and that must not count.
  A move with no displacement still counts while the pointer is on an edge of its clip area (the desktop, or
  the rectangle an application confined it to) or of its monitor, where a person pushing the mouse changes no
  coordinate; it also counts whenever Windows does not answer `GetClipCursor` or the monitor lookup. The first
  move after the monitor starts counts, and a restarted monitor reports no earlier event. Not measured: the
  time those two calls take inside the hook; they run only for a non-injected move that changed no coordinate. Not covered: an application that hides the pointer and puts
  it back at one point after every move (relative mode) while Windows reports that same point in the hook.
  `status` and `Hand::state` show `last_physical_event` (device, message, `dx`, `dy`, `ms_ago`; never which
  key). Unit tests cover the function, not the hook. Not known: whether zero-displacement moves caused the
  pauses of 2026-11-15; a device that jitters by a pixel still pauses Motus, and `last_physical_event` is what
  will show it. Not observed running; this bug stays open until it is.

## BUG-003: a click on "Download JSON" was refused as "Sensitive Information Leakage"

- **Found:** 2026-11-25, session `platform`, `motus-operator` subagent creating the LAB OAuth client of Connect in
  the Google Cloud console (Chrome).
- **Observed:** one `mouse_click` on the button "Download JSON" of the dialog "OAuth client created", at screen
  (805, 806), was denied with the reason "Sensitive Information Leakage". No file was downloaded; the operator
  pressed the button by hand.
- **The operator's ruling (2026-11-25, translated):** "that is not a leak of information. It is simply downloading
  a file to my machine, which is still under my machine's security." A download to the operator's own Downloads
  folder sends the value nowhere: it is not an exfiltration.
- **Where the refusal came from:** the subagent reported it as Claude Code's permission classifier on the tool call
  `mcp__motus__mouse_click`, not as a Motus error. Not confirmed from Motus's own log.
- **Owed:** read Motus's operation log for that call and settle which layer refused it. If Motus: a local download
  the operator asked for must not be classed as a leak. If the harness: Motus cannot change it, so the operator
  flow needs a documented way (an allow rule the operator adds himself, or a Motus action "download to Downloads"
  whose description says where the file goes), and the refusal must reach the caller with that hint.
- **Impact:** a task the operator ordered stops at its last click.

## BUG-004: no way to bring a window to the foreground

- **Found:** 2026-11-25, same run.
- **Observed:** a Casement window covered Chrome. The subagent found no tool to activate a window by its id:
  `alt+tab` focused Casement's terminal instead of Chrome, and `win+tab` and `alt+tab+tab` were refused. It
  worked only after minimising the covering window by clicking its Minimize button.
- **Owed:** an action that brings a listed window (`windows_list` id) to the foreground, and one that minimises
  a window by id, each verified by a fresh `windows_list`. Same capability as [BACKLOG M-1](BACKLOG.md); the
  branch `feat/window-switch` (ff4e1e9, `windows_activate`, `windows_minimize`) is not merged into `main`.
- **Impact:** a run stops, or disturbs another session's window, whenever the target is not already in front.

## BUG-005: a procedure cannot be recorded as video

- **Found:** 2026-11-25, same run. The operator asked for the whole procedure recorded, to review it and repeat
  it by hand.
- **Observed:** the installed Motus has no recording tool. The run fell back to screen captures saved as PNG, one
  after most actions, not a continuous record and not a strict before/after pair per action.
- **Owed:** recording of a run. Merged into `main` at b63cb0f (#3): one local MP4 per accepted agent action
  (`src/recording.rs`, `[recording]` on by default at 5 fps, needs `ffmpeg` on `PATH`) and an append-only step
  history (`src/steps.rs`). Not yet observed on this machine, and the installed build has not been checked for
  it. A capture before and after every action is on the branch `feat/capture-around-actions` (63aeea0), not
  merged.
- **Related:** a capture taken to read one field can hold a secret shown beside it (here the client secret in the
  same dialog as the Client ID). A capture of a named region only, or masking, is owed for that case.

## BUG-006: agents move the pointer back and forth to pass time

- **Found:** 2026-11-25, reported by session `casement` (Casement pid 9920) and recorded as a bug at the
  operator's request. Runs of `/linkedin inbox`, `/linkedin save` and `/linkedin messages save`.
- **Observed:** while an application finishes something long, `motus-operator` agents call `mouse_move` over an
  empty area again and again, with no click, only to let time pass between captures. Their reports say "Pacing
  with pointer moves inside the Lumi panel only". The operator, watching the screen: "No entiendo por qué aparece
  Motus y mueve el mouse de adelante para atrás… No sé por qué." In an earlier run with the network allowed, an
  agent used 29 WebFetch calls to `httpbin.org/delay` as its clock instead: outside traffic nobody asked for.
- **Cause:** Motus has no wait tool. Of its 12 tools (`src/mcp.rs`) none waits; `src/desktop.rs:1014` waits only
  inside an action, between its own steps. The agent definition (`~/.claude/agents/motus-operator.md:20`) says to
  wait only on `paused_by_human` and gives no way to wait for an application.
- **Owed:**
  - A native wait in Motus: for a duration, or until a region or a window changes (or a timeout), that moves no
    pointer, sends no input and makes no network call; it stops on the person's input and the emergency stop like
    any action.
  - `motus-operator` told to use it, and never to pass time with `mouse_move` or a network call.
- **Fix on `feat/wait-tool` (2026-11-25, D0c):** the `wait { ms }` tool and `Hand::wait` (`src/wait.rs`): at most
  120 000 ms, no scheduler turn, border, clip or input, in every state; it ends early only on the emergency stop
  and not on the person's input, because it sends none and an agent needs it to wait out `paused_by_human`
  (design, "wait"). `~/.claude/agents/motus-operator.md` tells the agent to use it. Still owed: the wait until a
  region or a window changes (`wait_change`, D1c); the installed `motus.exe` gets the tool only when it is built
  and installed again. Not observed with an agent on the desktop.

## BUG-007: `cargo clippy --all-targets -- -D warnings` fails on `main`

- **Found:** 2026-11-25, building `feat/type-file` from `main` at f1785d1.
- **Observed:** two `clippy::too_many_arguments` errors, both from b63cb0f (#3): `record_frames` with 8 arguments
  (`src/recording.rs:151`) and `Desktop::new` with 9 (`src/desktop.rs:265`). `cargo test` is unaffected.
- **Owed:** group the arguments (a recording options struct, an engine parts struct) so the lint gate passes again;
  not an `#[allow]`.
- **Impact:** the lint gate of `AGENTS.md` cannot pass on any branch cut from `main`.
- **Fix on `fix/lint-gate` (2026-11-25, not yet on `main`):** `Desktop::new` takes one `EngineParts`
  (`src/desktop.rs`) and `record_frames` one `RecordingJob` (`src/recording.rs`). Machine result on that branch,
  self-verified by the same model: `cargo clippy --all-targets -- -D warnings` exit 0, `cargo test` 71 passed.

## BUG-008: an agent on `mcp stdio` is outside the tray's emergency stop

- **Found:** 2026-11-25, design review of [designs/motus-one-product.md](designs/motus-one-product.md), read from
  the code; not observed running.
- **Observed in code:** `mcp_stdio` builds its own engine (`src/app.rs:124-127`), so each stdio process has its own
  hooks, scheduler and emergency flag (`src/engine.rs:20-55`). Only `run` has the tray (`src/app.rs:77-87`).
- **Effect:** "Pausar agentes" does not stop an agent that came in through stdio (the `motus-operator` path), and
  actions of two engines can interleave.
- **Owed:** one engine per machine: when `motus run` is up, `mcp stdio` forwards its calls to it (design, D1c).
- **Test:** with `run` up and the emergency stop set, a call through `mcp stdio` is refused.
- **Fix on `feat/control-pipe` (D1c, 2026-11-26, self-verified, same model):** `motus run` serves a control pipe
  named after the Windows user (`crates/cli/src/control.rs`), and `motus mcp stdio` looks for it first: when it is
  there and its server runs as the same user, the process builds no engine and forwards every tool call to the
  running one (`motus::mcp_stdio_forward`), as the caller `stdio:<its process id>`. With no pipe it has its own
  engine, as before, and says so on stderr: two stdio processes with no `motus run` up are still two engines. The
  test above is `crates/cli/tests/control.rs`, with both programs started in a temporary data folder. Not observed:
  "Pausar agentes" in the tray refusing a stdio agent on the real desktop.

## BUG-009: a dropped tool call leaves its action running and frees the scheduler

- **Found:** 2026-11-25, same review, read from the code; not observed running.
- **Observed in code:** `Desktop::run` holds the scheduler guard in the caller's future (`src/desktop.rs:498`) and
  runs the action with `spawn_blocking` (`src/desktop.rs:543`). When the future is dropped (client cancels,
  connection lost), the blocking thread keeps sending input, the guard is released so a second action can start
  over it, and lines 544-553 never run, so `executing` stays true and the border stays up.
- **Owed:** run the whole operation as its own task and await its handle; a cancel flag per operation checked where
  the activity epoch is (design, D0b).
- **Test:** drop a call in flight; a second action does not start until the first has ended, and the border hides.
- **Fix on `fix/drop-safe-run` (2026-11-25, D0b):** `Desktop::run` runs the operation as its own task
  (`crate::code::to_end`), so a dropped caller no longer frees the turn; `cancel_running` ends the operation in
  progress by its execution number, checked in `Guard::stopped`; the border and `executing` are cleared by a drop
  guard, so also after a panic; every new report and step carries a `code` (`src/code.rs`), and a report from an
  earlier run gets one when the journal loads. The unit test `dropped_work_keeps_its_turn_until_it_ends` covers
  the mechanism with a lock standing in for the scheduler and no timing; it fails when the task is awaited in
  place. Not observed on a real action: no test drives the desktop.

## BUG-010: a capture ignores the emergency stop and leaves no record

- **Found:** 2026-11-25, same review, read from the code; not observed running.
- **Observed in code:** `screen_capture` does not go through the engine (`src/mcp.rs:253-273`, `:423-471`): no
  state check, no step entry, no border.
- **Owed:** a capture as an engine operation with its caller, refused under the emergency stop, recorded without
  pixels (design, D1b).
- **Fix on `feat/engine-handle` (2026-11-26, D1b):** `Desktop::capture` is the one way to a capture: the emergency
  stop refuses it before any pixel is read, and every capture, taken or refused, is a step with its caller, target
  kind, area, image size and byte count (never a title, never pixels). The border flashes after the pixels are
  read. A test holds the refusal and the step; the check itself was not broken to see the test fail, because that
  would read the real screen. Not observed on a desktop.

## BUG-011: every new Motus process starts paused for the full quiet period

- **Found:** 2026-11-26, session `ubuntu`, dismissing a VMware Workstation error dialog. Windows 11, host with no
  mouse attached; library at 7020d26.
- **Observed:** five `motus-operator` runs refused every action with `paused_by_human` and 47–56 s left. Over the
  same period, `GetLastInputInfo` reported 874 s, then 1305 s, without physical input. A probe with its own
  `WH_MOUSE_LL` / `WH_KEYBOARD_LL` hooks counted 0 non-injected and 0 injected events in 10 s. The operator saw
  no border and no pointer movement.
- **Cause, read from the code:** `last_physical_ms` returns `max(activity.last_physical_ms(), started_ms)`
  (`src/desktop.rs:506`). `started_ms` is the start tick (`:336`), counted as input "since the person just launched
  it" (`:243`). An agent-launched Motus server is not launched by the person, yet it waits out the whole quiet
  period before its first action. An agent that does not wait, or waits less than `resume_after_seconds`, never
  acts.
- **Owed:** count the start as physical input only when a person launched Motus (tray or console), not when an
  MCP client spawned it. Or report the start pause as its own state (`starting`, with `resumes_in_ms`), so the
  agent knows to wait rather than read a person at the computer.
- **Impact:** with an agent that gives up on a pause, Motus cannot act at all. The run above changed method to
  window messages instead, which the operator did not want.
- **Change on `docs/bug-startup-pause-no-cursor` (2026-11-26):** `EngineParts::count_start_as_input` says whether the
  start counts as the person's input. `motus run` (tray or console) and `Hand::start` (an embedding host) pass
  true, as before; `mcp_stdio`, the process an MCP client spawns, passes false, so it is `available` at once. A
  physical event after the start pauses in both modes. `last_physical` is a pure function; tests
  `bug011_an_mcp_client_start_is_available_at_once`, `bug011_a_person_launched_start_pauses_for_the_quiet_period`
  and `bug011_a_physical_event_after_the_start_pauses_both` hold the three cases through `decide`. With no start
  floor, an idle jiggle can run as soon as the process starts. Not observed on a desktop.

## BUG-012: the pointer cannot be moved while VMware Workstation is in the foreground

- **Found:** 2026-11-26, same host and session as BUG-011.
- **Observed outside Motus:**
  - With `vmware.exe` in the foreground, `SetCursorPos` returned `FALSE` with `GetLastError` 0, and three
    `SendInput` absolute moves with clicks returned 3. The pointer stayed at (599, 1346), which is on the second
    monitor: the virtual screen is 1920x1848, with 2 monitors. Enter, Space and Escape sent with `SendInput` did
    not close the VMware dialog.
  - With `explorer` in the foreground, the same `SetCursorPos(300, 600)` returned `TRUE` and the pointer moved.
  - `GetCursorInfo` reports the cursor showing; `SM_MOUSEPRESENT` = 1, and two HID mice are present.
  - The one `motus-operator` run that outlasted the BUG-011 pause reported "Click reported failed; pointer did not
    move".
- **Cause:** likely, not proven: VMware Workstation, while its window is in the foreground, refuses injected pointer
  and key input. A low-level hook that blocks `LLMHF_INJECTED` events also blocks `SetCursorPos`. A click on one of
  VMware's own dialogs therefore cannot be delivered by moving the pointer.
- **Worked outside Motus:** UI Automation finds the dialog's "OK" element (a Pane with its own HWND).
  `PostMessage` with `WM_LBUTTONDOWN`/`WM_LBUTTONUP` at its centre closed the dialog.
- **Owed:** when the pointer cannot reach the target because the foreground window blocks injected input, a click
  is delivered as posted button messages to the window under the point. The report says
  `method: posted` (never a plain `completed`), and an action that can do neither refuses with the reason.
- **Measured on a second VMware dialog (`#32770`, the OK button a `Button` child, control id 7001):** posting only
  `WM_LBUTTONDOWN` and `WM_LBUTTONUP` did not close it; posting `WM_MOUSEMOVE` at the same client point first, then
  `WM_LBUTTONDOWN` (`MK_LBUTTON`), about 120 ms, `WM_LBUTTONUP`, did.
- **Change on `docs/bug-startup-pause-no-cursor` (2026-11-26):** a plain left click (one press) whose pointer did
  not arrive (the "pointer ended at" check, or a failed move) is posted, when the engine is available and no
  physical input arrived: `WindowFromPoint`, then the deepest child through `ChildWindowFromPointEx`, then
  `WM_MOUSEMOVE`, a short pause, `WM_LBUTTONDOWN` and `WM_LBUTTONUP` at the client point (`win32::input::window_at`,
  `post_mouse_move`, `post_left_down`, `post_left_up`). Only when the window belongs to another process, is
  visible and is enabled. The report carries `method: "posted"` and a detail naming the window class; any other case
  fails with the pointer reason plus why nothing was posted. The decision is the pure `click_fallback`; tests
  `bug012_a_missed_plain_left_click_on_an_eligible_window_is_posted` and
  `bug012_every_other_case_fails_with_a_reason`. Not observed on a desktop.
