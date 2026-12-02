# Motus library: defects
<!-- rev:026 (RFC 3339) 2026-12-02T04:56:36Z -->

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
- **Fix (2026-11-27, `feat/window-activate`):** `windows_activate` (by id or by name, with the foreground read
  back; `foreground_refused` when the target did not come to front) and `windows_minimize`, written on main's
  dispatch. Not yet seen on a desktop, in particular not against an elevated window in front.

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

## BUG-011: with an elevated window in front, input is dropped and Motus says nothing

- **Found:** 2026-11-26, reported by the specs session from a run of its operator agent on this machine (the
  installed Motus, an older build of another branch); not reproduced by this repository's session.
- **Observed there:** Alt+Esc put the focus on a minimized, elevated Task Manager. From then on Windows dropped
  every injected event: key presses came back `completed` with no effect, a click failed with "the pointer ended
  at … instead of …; something else moved or confined it", and `status` kept saying `available`.
- **Effect:** an agent keeps acting on a desktop that takes none of its input, and its reports say the keys were
  delivered. [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) says UIPI drops such input and that the action fails
  with the count Windows accepted; for keys that is not what was seen.
- **Owed:** before an action, look at the integrity level of the foreground window's process; when it is higher
  than Motus's, refuse the action with a code of its own and say so in `status`. With `windows_activate`
  (backlog M-1) the agent can then put its own window back in front.
- **Test:** the comparison of levels as a pure function; the refusal with a foreground process reported as
  higher.
- **Second occurrence (2026-11-27, reported by the hubblr session, its tickets 127-128):** with no way to bring
  Hubblr forward (BUG-004), an operator agent clicked the taskbar, hit the wrong button and restored an elevated
  Task Manager. From then on clicks and pointer moves came back `failed` ("something else moved or confined it")
  and the agent could not undo what it had done. Hubblr, restored by its own link, stayed under Task Manager, and
  a `screen_capture` of Hubblr's window returned Task Manager's pixels (GDI reads the screen as shown,
  [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md)). Also owed: say, when an action has just brought an elevated
  window to the front, that Motus cannot put it back; and a capture of a window that is covered says so. A
  warning before the click that opens an elevated window is not possible in general (Motus cannot know what a
  click will open); the refusal before the next action is.
- **Third occurrence (2026-11-27, reported by the casement session):** with Task Manager in front (absent from
  `windows_list`, so most likely elevated) every pointer action ended at its taskbar button, (385, 1057), wherever
  it was aimed: a click at (604, 1057) and a move to (900, 500) both ended there. Casement's window could not be
  brought forward. Also owed from this: `windows_list` names the foreground window even when it cannot read it
  (BUG-012), so an elevated window in front is visible to the agent.

- **Fix (2026-11-27, `feat/window-activate`):** every input action (mouse and keyboard) is refused with
  `elevated_window` when the foreground process's integrity level is higher than Motus's, or cannot be read;
  `status` says `foreground_elevated`. `windows_activate` is the way out it names. Not yet seen on a desktop.
  Still owed: saying that a capture of a covered window shows what covers it.

## BUG-012: `windows_list` with `title_contains` hides which window is in front

- **Found:** 2026-11-26, same report.
- **Observed there:** with a title filter, a foreground window that does not match the filter is not in the
  answer, so the agent cannot tell that something else has the focus.
- **Owed:** the answer always says which window is in front (id, process and whether it matched the filter),
  whatever the filter. The title of a window outside the filter is not given.
- **Test:** a filtered list whose foreground window does not match still names the foreground window's id.
- **Fix (2026-11-27, `feat/window-activate`):** the answer carries `foreground_window_id`, `foreground_process`
  and `foreground_matched_filter` whatever the filter, with no title outside it.

## BUG-013: `keyboard_type_text` reports `mismatch` when the text on the screen is exact

- **Found:** 2026-11-27, reported by the casement session (the installed Motus, an older build of another
  branch); not reproduced by this repository's session, and no target application or text was given.
- **Observed there:** the read-back said `mismatch` while a capture showed exactly the text that was typed. It is
  said to happen more than once ("still open").
- **Effect:** an agent cannot trust the verification and either retypes (duplicating text) or ignores it.
- **Where (same session, later the same day):** Casement, a Tauri application (WebView2), the input of its
  assistant panel, a `textarea`, empty before each message; texts of about 20 to 400 characters, the longer ones
  with accented letters and quotes. On every message of at least three runs (2026-11-26 and 2026-11-27); the
  capture showed the exact text and the session's own length check matched.
- **Not known yet:** what UI Automation returns for that `textarea` inside WebView2 (its value, the text of
  another element, an empty value, line ends written differently) and so whether the read-back reads the wrong
  element or compares the right one wrongly. BUG-001 is a different case (the field really differed).
- **Seen again:** 2026-11-27, casement session: on every typing into the Lumi assistant box, `verification:
  mismatch` while the capture shows the exact text. Casement now files every Motus interaction as a penalty
  (`D:\casement\motus\`, with a capture per interaction), so each occurrence has evidence.
- **Owed:** the report says what kind of difference it saw (longer, shorter, same length different, counts only;
  never the text), so the next occurrence tells which; then the fix.

## BUG-014: a locked session reads as `available`, so the idle jiggle and agents keep moving the pointer

- **Found:** 2026-11-27, reported by the operator ("it keeps trying to move the mouse while the account is
  locked") and by the hubblr session (`windows_activate` refused with LockApp.exe in front).
- **Observed:** with the session locked (LogonUI.exe and LockApp.exe running since 01:39), `status` answered
  `"state": "available"`, the idle jiggle had run 183 times, and the pointer sat at the lock screen's centre.
- **Cause:** the lock was read only from the input desktop's name. On Windows 11 the lock screen runs on the
  `Default` desktop, so the name stays `Default` while locked.
- **Fix (2026-11-27, `fix/session-locked`):** `win32::session::input_desktop` also asks Windows' session flag
  (`WTSQuerySessionInformationW`, `WTSSessionInfoEx`, `WTS_SESSIONSTATE_LOCK`); a locked `Default` desktop is
  reported as `Default (session locked)`, the state is `session_locked`, the jiggle does not run (it needs
  `available`) and actions are refused with `session_locked`. Seen on this machine with the session locked:
  `locked=Some(true) input_desktop=Other("Default (session locked)")`. Not yet seen: the installed server
  answering `session_locked` while locked, and the jiggle count holding still.

## BUG-017: two callers on one MCP connection share one turn, and the first release ends it for both

- **Found:** 2026-11-27, reported by the casement session. Two subagents of one Claude session used the same MCP
  connection at once. Agent X called `desktop_acquire` with label `casement` and got a lease (about 17:30). While X
  held it, agent Y called `desktop_acquire` with label `casement-zip` and got "acquired on the first try" with the
  same `lease_id`; Y clicked and released it (about 17:34). X's later `desktop_release` with that id was refused
  `lease_id does not belong to this session or has expired` (`src/tools.rs:776`). X saw Motus's state turn to
  `executing` during one of its own waits: two callers acted on the desktop at once. No reconnect happened.
- **Cause, read in the code (not yet reproduced in a test):** the turn's owner is `caller.rate_key()`
  (`src/tools.rs:765`), which for a local caller is `local:<MCP session>` (`src/caller.rs:48`): one id per
  connection, not per agent. `Turns::try_take` (`src/coordination.rs:227`) treats an acquire from the id that
  already owns the turn as a renewal: it returns the owner's `lease_id` and overwrites the owner's label instead of
  queueing the caller. `release` then ends the turn for every caller on that connection.
- **Effect:** the desktop turn does not separate agents that share a connection, which is the normal shape of an
  agent with subagents; they act at once, a label is silently replaced, and the agent that acquired first cannot
  release what it holds. The one refusal text also covers two causes (expired, not yours).
- **Owed:** a test in `src/coordination.rs` where one id acquires with label `a`, the same id acquires with label
  `b`, and the second is not granted the first's lease. Then decide what identifies a holder: the `lease_id` (a
  secret only the acquirer saw) carried on each act, or a re-acquire from the same id that is refused `busy` with
  the holder's label instead of renewed. Split the release refusal into `lease_expired` and `lease_not_yours`.

## BUG-018: an embedded `Hand` cannot start after its host selected the same DPI context

- **Found:** 2026-12-02, live in Casement while enabling `/debug on`: `Motus could not start:
  SetProcessDpiAwarenessContext failed: Access is denied (HRESULT 0x80070005)`.
- **Cause:** the Windows boundary treated every failed process DPI-awareness call as fatal, including a host
  that had already selected `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` before Motus was started.
- **Fix in source:** after a failed set, compare the current thread's DPI context with per-monitor-v2 and accept
  only an exact match; continue returning the original OS error for a different context. This matches the prior
  implementation at `23a0709` and prevents silently mixing coordinate systems.
- **Still owed:** compile the pinned revision and start Motus from a GUI host that selected the same context;
  also confirm a different context still returns the error. Casement live retry has not yet run against this edit.
