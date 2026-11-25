# Motus library: defects
<!-- rev:008 (RFC 3339) 2026-11-25T21:36:02Z -->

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

## BUG-007: `cargo clippy --all-targets -- -D warnings` fails on `main`

- **Found:** 2026-11-25, building `feat/type-file` from `main` at f1785d1.
- **Observed:** two `clippy::too_many_arguments` errors, both from b63cb0f (#3): `record_frames` with 8 arguments
  (`src/recording.rs:151`) and `Desktop::new` with 9 (`src/desktop.rs:265`). `cargo test` is unaffected.
- **Owed:** group the arguments (a recording options struct, an engine parts struct) so the lint gate passes again;
  not an `#[allow]`.
- **Impact:** the person sees the pointer move with no purpose while an agent works, and each move is a real input
  in the person's session.

## BUG-008: an action reports `completed` although the input never reached the target

- **Found:** 2026-11-25, session `ubuntu`, provisioning a guest in VMware Workstation 25H2 (25.0.0) on Windows 11;
  library at 4c6373f, host built from `examples/host.rs`.
- **Observed:** `mouse_click`, `keyboard_press_keys` and `keyboard_type_text` aimed at the guest console inside the
  VMware Workstation window all returned `completed`; the guest did not react (an installer button under the
  pointer, Tab, Ctrl+G). The same with the VMware window forced to the foreground, and with `SendInput` hardware
  scancodes sent outside Motus. Input to VMware's own interface (menus, dialogs, title bar) arrived normally.
- **Cause:** not established inside Motus. Measured only: VMware does not hand injected Windows input to the guest.
  Motus's verification reads typed text back where it can; nothing checks that a click or a key had any effect.
- **Owed:**
  - An action whose target shows no change says so (for example `no_visible_change`, from a capture before and
    after) instead of a bare `completed`.
  - The VMware guest console recorded in [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md), or served by M-5.
- **Impact:** the agent proceeds on a success that did not happen; in the run above it cost three attempts and a
  change of method before anyone knew. Notes and measurements: [proposals/VNC_GUEST_INPUT.md](proposals/VNC_GUEST_INPUT.md).
