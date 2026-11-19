# Motus library: defects
<!-- rev:003 (RFC 3339) 2026-11-15T17:18:58Z -->

Defects to fix in `inovacc-shared/motus`. Limitations accepted on purpose do not go here.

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
  `mismatch`, which is the right answer either way. Useful regardless: record the plan's seed in the report so
  a mismatch can be replayed.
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
