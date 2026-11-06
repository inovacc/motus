# Motus library: defects
<!-- rev:001 (RFC 3339) 2026-11-06T06:33:42Z -->

Defects to fix in `inovacc-shared/motus`. Limitations accepted on purpose do not go here.

## BUG-001: typing with a corrected typo left an extra character in Notepad

- **Found:** 2026-11-06, live check of the Claude Code plugin (monorepo `.scripts/64-ZH_live_motus_plugin.ps1`,
  log `64-ZH_live_motus_plugin_testhome.log`), library at 1f00f47, Windows 11 Notepad, ABNT2 layout.
- **Observed:** `keyboard_type_text` with "Motus plugin: hello from the subagent." (38 chars, prose, so
  `typing::plan` allowed typos) reported `typos_corrected: 1` and its own verification `mismatch`. Notepad
  read back through UI Automation (independent of Motus): "Motus plugin: hello from the subagente."
  (39 chars, an extra `e` before the full stop).
- **Not yet known:** whether the plan itself replays wrong (`typing::replay` on the plan) or a key event
  was mis-delivered (a lost Backspace, a dead-key or layout effect on ABNT2). The seed was not recorded,
  so the run cannot be replayed as is.
- **Next:** record the plan's seed (or the ops) in the operation's report or journal so a mismatch can be
  replayed; property test `replay(plan(text)) == text` over many seeds on the ABNT2 and US layouts; then a
  live run with the seed shown.
- **Impact:** the reported verification already says `mismatch`, so the caller is told; the text in the
  field is still wrong.
