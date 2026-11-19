# Motus library: defects
<!-- rev:004 (RFC 3339) 2026-11-19T04:59:12Z -->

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

## BUG-002: a locked session read as available, and the idle jiggle ran on it

- **Found:** 2026-11-19, on the operator's machine with the session locked (Win+L, `LogonUI.exe` running), library at 4cc269a.
- **Observed:** `motus doctor` printed `input desktop  Interactive`, so `decide()` returned `Available` and
  `Desktop::idle_tick()` ran the idle jiggle (`jiggle_after_seconds = 90`, pointer 2 px and back) every 90 s on the locked
  computer. The person saw the locked display refuse to stay off.
- **Cause:** `win32::session::input_desktop()` (`OpenInputDesktop` + `UOI_NAME`) names "Default" on a locked session, so
  the desktop name is not a lock signal. Nothing else asked the session itself.
- **Change:** `win32::session::session_presence()` reads `WTSQuerySessionInformationW(WTSSessionInfoEx)`: a connect state
  other than `WTSActive` is `Away` (disconnected, switched away), `SessionFlags == WTS_SESSIONSTATE_LOCK` is `Locked`.
  `decide()` checks it right after the emergency stop and before the input desktop (`Unknown` falls back to the desktop
  rule). The jiggle needs `Available`, is re-checked under the scheduler, and a session last seen locked counts as input,
  so nothing fires until a full quiet period after it returns. `screen_capture` refuses with `session_locked`.
  `motus doctor` prints a `session` line.
- **Window-switch line (`ff4e1e9`):** "Mantener activo" had a second way to keep the computer awake: the tray thread's
  `SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)` request, held until the item was unchecked. A 2 s timer on
  that thread now re-reads the session and withdraws the request while it is locked, away or on another desktop
  (`session::keep_display_request`, pure), and asks again after unlock if the item is still checked. Every tool, including
  `windows_activate`, `windows_minimize`, `keyboard_hold_keys` and `win+tab`, goes through `Desktop::run`, which refuses on `state()`.
- **State:** fixed in code, not seen running. Tests cover `decide`, the flag classification and the quiet period; nobody
  has run it on a really locked session.
