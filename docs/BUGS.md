# Motus library: defects
<!-- rev:055 (RFC 3339) 2026-12-03T19:54:50Z -->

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

## BUG-018: no action and no capture can be proven in the test VM, because the test runs in session 0

- **Found:** 2026-12-02, Windows 10 linked clone driven by Planchet (runs `r2`, `s5`; scripts
  `.scripts/14-A_test_stage_run_slice.ps1`, `05-A_run_vm_usb_test.ps1` in the operator's home).
- **Observed:** Planchet's guest agent is a service, so the test executables run in session 0. There
  `Hand::state()` stays `session_locked` (`the input desktop is 'unavailable'`), so
  `hand_presses_a_button_without_the_pointer_and_leaves_its_evidence` never starts its action, and a screen capture
  fails with `BitBlt failed: Access is denied`. The same test on the host's interactive desktop
  (`.scripts/20-A_test_host_hand_press.ps1`) exits 0 and leaves two pictures and a record per action.
- **Effect:** everything that goes through `Desktop::run` (every action, the evidence pictures, `windows_control_act`)
  is proven only on the operator's own desktop, never in a clean machine. Reads through AutoItX are not affected.
- **Also (run `s8b`):** the two live UI Automation tests (`uia::tests::the_items_of_a_list_view_...`,
  `tools::tests::an_inspect_names_the_reader_of_each_row_...`) find no element in session 0 even with the
  fixture shown; on the host both pass (`.scripts/27-A_test_host_uia_live.ps1`, exit 0).
- **Owed:** Planchet runs a step in the guest's interactive session (a logged-on user), then the `alone-` steps of
  the slice runner move there. Not a Motus code defect: Motus refusing in session 0 is the intended behaviour.

- **Read on 2026-12-02, run s10b (after s10 gave no events at all):** the dialog fixture cannot be made visible in
  the VM. `ShowWindow` reported it was not visible before, `SetWindowPos(SWP_SHOWWINDOW)` returned `Ok`, and the
  style read back was `0x94000000`: no `WS_VISIBLE`. The two UI Automation tests that need a visible window
  (`uia::tests::the_items_of_a_list_view...`, `tools::tests::an_inspect_names_the_reader_of_each_row...`) fail there
  for that reason and pass on the host. This fits session 0 and is not a second cause.
- **2026-12-02, run `s13` (not committed, self-verified same-model):** Planchet now runs a step in the logged-on
  user's session (`"session": "interactive"`, base snapshot `base-3`, `planchet run --logon win10`; scripts
  `.scripts/67-A_run_vm_usb_interactive.ps1`, `68-A_test_stage_run_interactive.ps1`). In that run the VM steps ended
  `win32-autoitx` 25 passed, `motus-slice` 37 passed, `motus-earlier` 9 passed, `motus-hand-read` 1 passed, 0 failed:
  both UI Automation tests named above passed there, and the screen capture test was no longer skipped. The `alone-`
  action tests are in run `s14`.
- **Run `s15` (same day):** seven steps, 0 failed: the four above plus, each as its own step,
  `hand_presses_a_button_without_the_pointer_and_leaves_its_evidence` (two pictures and a record in the guest's
  `C:\work\motus-home\evidence`), `hand_checks_writes_and_selects_without_the_pointer_and_reads_each_back` and
  `a_real_picture_of_the_screen_is_a_png_file_in_the_folder`. Actions through `Desktop::run` and a screen capture
  have now run in a clean Windows 10 machine. Not run there: `motus_execute` with a model (no key in the guest),
  Windows 7 and 11. The evidence pictures stayed in the clone, which is destroyed at the end of the run; none was
  looked at.

## BUG-019: `SetProcessDpiAwarenessContext` refused made the engine fail to start

- **Found:** 2026-12-02, VM run `r2`: `Hand::start` failed with `Access is denied` in a process that was already
  per-monitor aware.
- **Fixed in the working tree (not committed):** `win32::make_process_dpi_aware` returns `Ok` when the call fails
  and the thread is already per-monitor aware (`crates/desktop/win32/src/lib.rs`). VM run `r3`: the Hand read test
  passed. No test fails without the fix on the host, where the call succeeds.

## BUG-020: `windows_inspect` gives no `elements` for a hidden or minimized window, and says `ok`

- **Found:** 2026-12-02, slice 8, host run of `uia::tests::the_items_of_a_list_view_are_elements_without_a_window_of_their_own`:
  UI Automation returned an empty list for the hidden fixture and the list items once the same window was shown.
- **Effect:** `elements_code` is `ok` with `element_count: 0` for a window UI Automation cannot see into, which reads
  the same as a window that has no such elements. The classic controls (AutoItX) are read either way.
- **Fixed in the working tree (2026-12-02, not committed, self-verified same model):** `elements_code:
  "window_not_visible"` when the window is hidden or minimized (`win32::uia::Elements::window_visible`).
- **Owed:** a code of its own when the window is not visible (for example `elements_code: "window_not_visible"`),
  decided with the operator, and a test for it. Not checked: a minimized window of a real application.

## BUG-021: a freshly started engine says `paused_by_human` for 60 s with nobody at the machine

- **Found:** 2026-12-02, reported by the operator, who was away from the machine. A `motus-operator` subagent asked
  to type one line gave up after about 70 s: every `status` said `paused_by_human`, "paused because the person is
  using the computer". A second subagent sampled `status` 8 times over 55 s without acting: `resumes_in_ms` fell
  steadily from 58360 to 2172 and never restarted, the pointer stayed at [735,1641], and all five
  `recent_operations` carried `from_previous_run: true`.
- **Cause, inferred (not reproduced in a test):** each subagent gets its own Motus server, so its engine has just
  started; the engine counts its own start as the person's input (`crates/cli/tests/control.rs:9`, the comment in
  `src/hand.rs` "The start counts as the person's input"). The first `status` came about 2 s after that start. No
  physical event arrived during the 55 s. Not checked: a ninth sample showing `available`.
- **Effect:** the state and its sentence name a person who is not there, so an agent concludes it must not act and
  stops; with a subagent per task, every task loses its first minute or fails. The earlier run of the same day shows
  the same shape (two `mouse_click` refused "resumes after 25 s" and "16 s", then one completed).
- **Also:** the installed server's `status` (version 0.1.0) has no `last_physical_event`, no event kind and no
  "since start" reason, so the cause cannot be read from the tool; it also has no `wait` tool although the tool list
  of this worktree has one.
- **Partly fixed in the working tree (2026-12-02, not committed, self-verified same model):** `status` and
  `Hand::state` carry `pause_cause` (`engine_start` or `physical_input`) and the sentence of a pause caused by the
  start says "Motus has just started and no physical input was seen since". The length of the pause is unchanged.
- **Fixed in the tree (2026-12-02, second part):** the start is no longer counted as the person's input. At its
  start the engine asks Windows how long ago the last input was (`GetLastInputInfo`) and the pause runs from that
  moment. A machine nobody touched for the resume time gives an engine that is available at once; a machine in
  use a moment before the start is paused for the rest of the time, with `pause_cause: engine_start` and a
  sentence that says so.
- **Deviation to know:** Windows keeps one time for real and injected input, so input another Motus injected a
  moment before counts as use of the computer until the resume time has passed.
- **Seen on the host, real binary:** with the machine idle for 57 minutes by Windows' count, the `status` of an
  engine about one second old said `available`, `pause_cause` null. The other case (input a moment before the
  start) was not seen.
- **Not done:** a state of its own for the start; a test of both cases (it needs a machine nobody touches).

## BUG-022: a Windows Forms control has kind `other` and no actions, so nothing can act on it

- **Found:** 2026-12-02, by the first real `motus_execute` run on this machine (`.scripts/46-A_prove_motus_execute.py`).
  The window held an edit field and a check box made by Windows Forms. `windows_inspect` listed both with their
  texts, with `kind: other`, `actions: []`, `no_action_reason: unknown_kind`. The objective ended `needs_operator`;
  nothing reached the desktop.
- **Cause:** `win32::autoitx::kind_of` compared the class name with the system names (`Edit`, `Button`, ...).
  Windows Forms registers its own class over each system one: `WindowsForms10.EDIT.app.0.1a3bcd5_r3_ad1`.
- **Fixed in the working tree:** `base_class` takes the system class out of a `WindowsForms10.<BASE>.app...` name and
  `kind_of` uses it. Same run after the fix: `set_text` and `check` completed, and the read-back gave
  `text: "Motus 2026"`, `check: "checked"` (self-verified, same-model).
- **Still owed:** the same question for other toolkits that put their own class over a system one (Delphi/VCL
  `TEdit`, `TButton`; MFC `Afx:`). Not looked at. A control whose real class is unknown could be asked for it
  (`GetClassLongPtr`/`RealGetWindowClass`) instead of matched by name.

## BUG-023: one model call of `motus_execute` takes about 26 s

- **Found:** 2026-12-02, same runs. `usage.model_ms` against `usage.model_calls`: 76620 ms for 3 calls, 155186 ms
  for 6, 127732 ms for 5, all on `anthropic/fast` with 2000 to 4000 input tokens per call. An objective of two
  actions took 131 s, of which 4 s were Motus's own work.
- **Not known:** where the time goes. Not measured: the same request with `curl`, a call without tools, the time to
  first byte against the whole answer, a second call on the same connection (`ai::Https` opens a new connection per
  call). The operator's own check from their machine did not record a time.
- **Why it matters:** the platform gives a model 60 s to start answering; at 26 s a ten-step objective is over four
  minutes, past the default `timeout_ms` of 180000.
- **Cause, measured 2026-12-02:** not the model. `motus ai check` (22 tokens) took 24.8 s and 24.1 s;
  `curl -4` to the host answered in 0.11 s and `curl -6` gave up after 21.27 s. The host has IPv6 addresses, this
  machine has no IPv6 route, and the client library tries the addresses in the order the resolver gives them.
- **Fixed in the working tree:** `ai::agent()` tries IPv4 addresses first, gives a connect 5 s, and keeps one agent
  for the process. After it: `motus ai check` 5.0 s; the two-action objective 15 s in all, `model_ms` 10980 for 5
  calls (self-verified, same-model).
- **Still owed:** the 5 s of a single `ai check` were not broken down (process start, TLS, the answer).

## BUG-024: a live hand test counts every evidence record in the home it is given (fixed in the tree)

- **Found:** 2026-12-02, VM run `s14`, step `alone-hand_checks_writes_and_selects`: `left: 7, right: 5` at
  `src/hand.rs:429`, "one record per act that reached the engine".
- **Cause:** the test counted every `.json` in `MOTUS_HOME/evidence`; the step before it (`hand_presses_...`) had
  left two there. On the host each test had a fresh folder, so it never showed.
- **Fix:** the test notes what the folder holds before its first act and counts what came after. Run `s15`: the
  step exits 0. The other live tests that read the evidence folder were not checked for the same assumption.

## BUG-025: a VM run ended by timeout with the guest agent ready and no task started (cause not found)

Seen once, 2026-12-02, run `s23` of the Windows 10 linked clone (`base-3`, interactive session). This is a
defect of the test bed (Planchet and the guest agent), kept here because it costs Motus a run.

- The guest agent wrote `service_ready` at 19:28:10Z and nothing after it. No `run_start` in 900 s; `planchet run`
  ended with exit code 2. In every other run of the day `run_start` follows `service_ready` within 4 s.
- A capture of the host at 19:30Z shows that guest logged on at its desktop with nothing running.
- The same staged task, run again 17 minutes later with nothing changed, ran its 7 steps with 0 failed.
- Evidence: `vm-input\reports\motus-autoit-usb-s23-first` (events, serial log, the four logon pictures).
- Not known: whether the guest did not see the task disc or the USB stick. The runner
  (`C:\Users\dyamm\.scripts\112-A`, `131-A`) drops every line of Planchet that is not a step or the end, so
  what the host said in that run is lost. `136-A` keeps the whole output; a runner that keeps it always is the
  first step to a cause.
- Not fixed.

## BUG-026: "Apply the plan <id>" went to the desktop agent, which gave up (fixed in the tree)

Seen 2026-12-02 with the real binary and the real key, on a copy of a made-up folder.

- `motus do "Apply the plan a990941c17"` and `motus do "The person approved the plan a990941c17. Apply it."`
  both ran as agent `desktop`: neither sentence held one of the words that pick the agent `files`. The desktop
  agent listed the windows, tried to inspect seven of them, and ended `needs_operator`. No file moved; the plan
  stayed `approved, 0 of 6 moves made`. Each cost 8 tool calls and about 13 to 16 s of model time.
- Cause: the agent is picked by words of the objective, and the `files` agent's words covered organising a
  folder and not applying a plan.
- Fix: the words now include `the plan`, `files plan`, `el plan`; a test in `agents::tests` picks `files` for
  both sentences.
- Also seen in the same run: every `windows_inspect` answered `autoitx_not_configured`. That is BUG-028.

## BUG-027: an objective that moved files ended `answered` (fixed in the tree)

Seen 2026-12-02: `motus do "The person approved the plan a990941c17. Apply it."` ran as agent `files`, called
`files_apply` once, moved 6 files, and ended `completed (answered)`. `answered` is the code of an objective that
changed nothing; a caller that reads the code would take a move of files for a reading.

- Cause: the ending was `done` only when the finish carried checks of controls, and moving files has none.
- Fix: a `files_apply` that completed makes the ending `done`. No test of the loop covers it: the test world has
  no `files_apply`. Seen once with the model after the fix, on a fresh copy: `files_apply` ok, then `finish done`, the 6 files moved.

## BUG-028: Motus did not carry AutoItX: a Motus with no setting could read no window (fixed in the tree)

Operator, 2026-12-02: AutoItX goes wherever Motus goes; until its code is part of Motus the library ships with
Motus, always. Seen the same day on the host: `motus do` as agent `desktop` got `autoitx_not_configured` from
seven `windows_inspect` calls, because the only way to the library was the variable `MOTUS_AUTOITX_DLL`, set by
hand, and the library was in no place Motus knew.

- Fix: the library is in the repository (`vendor/autoitx/AutoItX3_x64.dll`, the pinned 3.3.18.0 build); the
  build of `cli` copies it beside `motus.exe`; with nothing named, Motus loads the copy beside its own program.
  `MOTUS_AUTOITX_DLL` still names another copy. The SHA-256 check is the same for both.
- `motus_capabilities` says where the library is (`from`, `file`) or the code of why it is not there.
- The library is also inside the program (64-bit): with none named and none beside it, Motus writes its copy
  under `%LOCALAPPDATA%\motus\autoitx\<first 16 of the SHA-256>\` and loads that one. So a `motus.exe` copied
  alone, and the test programs, carry it too. The order is: the named copy, the copy beside the program, the
  carried copy.
- Seen with the real binary and no variable, reading a real window with `windows_inspect`: from the build folder
  (copy beside it), from another folder with the library beside it, and from a folder with `motus.exe` alone.
- VM run `s27` (Windows 10 clone, 2026-12-02) gave the guest no `MOTUS_AUTOITX_DLL`: 7 steps, 0 failed, the
  30 `win32` and 78 `motus` tests that read and act on controls among them. The library was on the stick in the
  same folder as the test programs, so that run used the copy beside the program; the copy inside the program
  had been seen on the host only.
- VM run `s28` staged the two test programs and no AutoItX file, and gave no variable: 7 steps, 0 failed, the
  same 30 and 78 tests. In that guest the only AutoItX there was is the copy inside the programs.
- Not done: a 32-bit Motus carries none. Whether Motus may hand the AutoItX file to others is the operator's
  decision (its licence is the AutoIt Team's).

## BUG-029: a press said `ok` with no look at whether anything happened (fixed in the tree)

Seen 2026-12-02 on the host, real binary, the library Motus carries. A window of `vmware.exe` titled
`motus-autoit-usb-s25 - VMware Workstation` had three controls: a label, a `VMwareStaticLink` with the text of an
unrecoverable error, and `[CLASS:Button; INSTANCE:1]` `OK` with the action `press`.

- `windows_control_act` `press` answered `completed`, `ok`, "press done ... the window is still open". A minute
  later the dialog was still there. Motus had not looked at the window after pressing: `ok` meant only that the
  click was sent.
- What was learnt on the third try, after the fix: that first press HAD reached the dialog. Its OK button was
  disabled afterwards (`control_disabled`, nothing sent). The dialog stayed because VMware itself was hung after
  its own error (BUG-030), not because the press was lost. The first reading of this defect ("the press did
  nothing") was wrong.
- The first try of all, on an engine 2 s old, was refused `human_paused` (BUG-021).
- Fix in the tree: before and after a press Motus compares the window (enabled or not, title, each child window
  with whether it is visible and enabled, how many visible windows its thread has). In a dialog (`#32770`) that
  is as it was, the press is made a second way: pointer move, button down, button up, posted to the control at
  its centre. A press after which nothing compared changed answers `failed`, `no_change_seen`.
- Deviations to know: a button whose press changes none of the compared things (it only changes a list's
  contents, say) answers `no_change_seen` although it worked, and in a dialog it is pressed twice. Outside
  dialogs the second way is not tried.
- Not seen: `no_change_seen` and the second way on a real window. The test fixture's buttons now show their
  click in the window title; the tests that press them ran in the VM in `s26` and `s27`, 0 failed.

## BUG-030: VMware Workstation ended VM run `s25` with its own unrecoverable error (mks, access violation)

Seen once, 2026-12-02. Not a defect of Motus or of its tests; kept because it cost a run and left things behind.

- `planchet run` printed `start`, then `stop (hard)`, and ended with exit code 2: "stop failed: DEADMAN: cancelled
  after 120 s while waiting for the VM to stop". No logon, no step ran.
- VMware Workstation was showing "unrecoverable error: (mks) Exception 0xc0000005 (access violation)" for that
  clone (read through Motus, see BUG-029).
- Left behind: the clone's `vmware-vmx` process, hung, holding VNC port 5931, and the dialog on the screen.
  The process was ended by hand (`164-A`); after it `vmrun list` gave 0 and the port was free. The clone's
  folder `D:\Virtual Machines\fleet\work\motus-autoit-usb-s25` was not removed.
- Evidence: `%TEMP%\motus-vm-s25.log` (the whole output of Planchet, kept since runner `146-A`).
- **Second time and cause, 2026-12-02:** run `s41` ended the same way. Both `vmware.log` files show, within one
  second and five to six seconds after power-on: the guest destroys the firmware's first screen, a VNC client
  disconnects, the next VNC connection is added, and the access violation follows. Planchet's `--logon` looked
  over VNC right after the start. Planchet now waits 20 seconds before its first look (its BUG-023). Neither run
  says anything about Motus's code.

## BUG-031: a Windows Forms button could not be pressed: kind `other`, `action_not_available`

- **Found:** 2026-12-02, on the host, by `windows_control_act` `press` on a real Windows Forms window with two
  buttons (script `191-A_prove_press_after_the_pause.py`). Both answers: `refused`, `action_not_available`,
  "a control of kind other in this state does not take press; nothing was sent".
- **Cause:** `kind_of` read the low four bits of a button's style and knew types 0 to 9. A Windows Forms button
  with the default FlatStyle has type 11 (BS_OWNERDRAW); split buttons (12, 13) and command links (14, 15) were
  unknown too. All fell to `other`, which takes no action.
- **Fix:** types 11, 12 and 14 are push buttons, 13 and 15 default push buttons
  (`crates/desktop/win32/src/autoitx.rs`, `kind_of`).
- **Left open:** a Windows Forms check box or radio button is owner-drawn as well and its style does not say so;
  it reads as a push button, a press toggles it, and because the window's look does not change the answer is
  `no_change_seen`. Telling them apart needs UI Automation's control type.
- **Second part, 2026-12-02:** probe `194-A_probe_winforms_buttons.py` showed the three Windows Forms kinds
  answer the same to the style (type 11), WM_GETDLGCODE (0x2000) and BM_GETCHECK (0, also after a click). For a
  button of type 11 Motus now asks UI Automation for the control type and the mark (`win32::uia::marked`), and
  `check` / `uncheck` on one go through UI Automation's Toggle or Select (`win32::uia::mark`).
- **State:** fixed in the tree; no test of its own in the suite (the fixture windows are not owner-drawn), seen
  only with the proof script on a real Windows Forms window.

## BUG-032: the VM tests made a new linked clone for every run

- **Found:** 2026-12-02, by the operator: the number of linked-clone instances was out of control; work on one
  instance is one instance until it ends, not one per run.
- **Cause:** the test runner calls `planchet run` with a new `--name` each time; Planchet clones per run and
  destroys at the end, and the runs that failed (`s25`, `s41`, the earlier route and logon probes) left theirs.
- **Fix:** Planchet `run --instance` (its BUG-024); the runner names the one instance `motus-vmtest`, which is put
  back to its clean snapshot before each run. The leftover folders are removed only on the operator's word.

## BUG-033: an objective cannot act on a field of a page: the loop clicks only classic controls

- **Found:** 2026-12-03, VM run `s136`, `a_real_objective_fills_a_form_in_a_page_in_edge`, Motus's own model (paid).
- **Seen:** the objective was to type Ana in the field Nombre, Lisboa in the field Ciudad and press Guardar in a page shown
  by Edge. The model asked `control_click` on `[CLASS:Chrome_RenderWidgetHostHWND; INSTANCE:1]` (the whole page: its middle),
  then `windows_control_act set_text` with the selectors `Nombre` and `Ciudad`, both answered `control_not_in_map`. The page
  ended as `form:|Ana|open:end` (Ana typed into Ciudad, the field under the page's middle) and the objective ended `failed`,
  `token_limit` (120 000).
- **Cause (read from the steps, not yet from the code):** `windows_inspect` shows the page's fields as accessibility elements
  with a name and a place, but `control_click` and `windows_control_act` take only the selector of a classic control. A page
  has one classic control: itself.
- **Not the cause:** the pointer and the keyboard (the same form is filled by `hand_moves_the_pointer_to_fields_found_by_name_in_a_page_in_edge`,
  which reads the elements' places itself).
- **Fix (2026-12-03):** an element with a name, a place and on the screen gets the selector `[ELEMENT:<kind>; NAME:<name>]`
  (a second one with the same kind and name: `; N:2`) and enters the loop's map of the window, so `control_click`,
  `control_scroll`, `control_drag` and the checks at `finish` (field `text` = its value) take it. An edit offers `set_text`
  (click, select all, type) and a button, link, check box, radio button, menu, tab, list or tree item offers `press`
  (click), both through `windows_control_act`.
- **Seen (self-verified, same-model, not reviewed):** run `s137`, selectors only: Ana in the right field, then
  `token_limit`. Run `s138`, with the actions and 200 000 tokens: `completed`/`done`, the page's title
  `form:Ana|Lisboa|saved:end`, 12 model calls, 154 951 input tokens. The model clicked and typed; it did not ask `set_text`,
  so that action is seen only in a unit test.
- **Left:** an element with no name cannot be pointed at; 155 000 tokens for a three-field form is a cost to bring down
  (the whole map is sent again after every act).
  2026-12-03: a later reading of a window now replaces the earlier ones of the same window in the history sent to the
  model. A report's `usage` now says it (`history_chars_sent`, `history_chars_not_sent`, summed over the model calls).
  VM run `s146`, a stand-in model that reads the window between its acts as the real one did: 103 684 characters sent,
  99 050 not sent, in 11 calls (49 % less). Characters, not billed tokens.
- **State:** fixed, not reviewed.

## BUG-034 — `set_text` on a page's element answered ok and typed nothing

- **Found:** 2026-12-03, VM run `s140` (real objective, form in Edge). The model asked `windows_control_act set_text` on
  `[ELEMENT:edit; NAME:Nombre]` and `…Ciudad]`, both answered `ok`, pressed Guardar, and the page's title was
  `form:||saved:end`: the fields were empty. The checks at `finish` did not hold and the run ended `needs_operator`,
  so the failure was not reported as a success.
- **Cause:** the action is three acts (click, select all, type) and all three carried the step's idempotency key;
  Motus's journal answers a repeated key with the record of the first act, so only the click ran. The unit test of
  the action used a stand-in world with no journal, so it could not see it.
- **Fix:** each part has a key of its own (`<step key>.1`, `.2`, `.3`); the unit test asserts the keys differ.
- **Seen (self-verified, same-model):** VM run `s143`, a stand-in model, no network: one `windows_inspect`, `set_text` on
  Nombre and Ciudad, `press` on Guardar, `finish` with a check on each field: `done`, the page's title
  `form:Ana|Lisboa|saved:end` (it failed in `s142` before the fix of BUG-035). Not seen with the real model: the
  platform answered `quota_exceeded` in `s141`.
- **State:** fixed, not reviewed.
- **Seen with the real model (self-verified, same-model):** VM run `s148`, 2026-12-03, the objective of
  `a_real_objective_fills_a_form_in_a_page_in_edge`: the model chose `windows_list`, one `windows_inspect`, `set_text` on
  Nombre and on Ciudad, `press` on Guardar, `windows_inspect`, `finish`; every step `ok`; the page's title
  `form:Ana|Lisboa|saved:end`. Seven model calls (twelve in `s138`, by pointer and keyboard). The token numbers of the
  run were not read: the test's output was cut in the run's log before its usage line.

## BUG-035 — the first reading of a browser's window has no fields of its page

- **Found:** 2026-12-03, VM run `s142` (stand-in model): after one `windows_inspect` of Edge's window,
  `windows_control_act` on `[ELEMENT:edit; NAME:Nombre]` answered `control_not_in_map`. The real model met the same in
  `s138` and `s140` (its first click refused, a second `windows_inspect`, then the fields were there) and paid a
  model call for it.
- **Cause (read from the runs, not from the browser's code):** the browser builds the accessibility tree of its page
  only after it is first asked.
- **Fix:** the loop reads a window that has a `Chrome_RenderWidgetHostHWND` control a second time, 800 ms later, the
  first time it reads it in a run. `windows_inspect` called from outside the loop is unchanged: its caller reads twice.
- **Seen (self-verified, same-model):** VM run `s143`, a stand-in model, no network: one `windows_inspect`, `set_text` on
  Nombre and Ciudad, `press` on Guardar, `finish` with a check on each field: `done`, the page's title
  `form:Ana|Lisboa|saved:end` (it failed in `s142` before the fix of BUG-035). Not seen with the real model: the
  platform answered `quota_exceeded` in `s141`.
- **State:** fixed, not reviewed.
- **Seen with the real model (self-verified, same-model):** VM run `s148`, 2026-12-03, the objective of
  `a_real_objective_fills_a_form_in_a_page_in_edge`: the model chose `windows_list`, one `windows_inspect`, `set_text` on
  Nombre and on Ciudad, `press` on Guardar, `windows_inspect`, `finish`; every step `ok`; the page's title
  `form:Ana|Lisboa|saved:end`. Seven model calls (twelve in `s138`, by pointer and keyboard). The token numbers of the
  run were not read: the test's output was cut in the run's log before its usage line.

