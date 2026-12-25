<!-- waves head=cf4f965 date=2026-12-12 branch=docs/waves-2026-12-12 -->
# Waves: an objective ends saying what it did, and its keys go where the agent read

* **Repository:** inovacc/motus · **Base:** `main` at f4a99de, the commit the registers were read at
* **Status:** sealed 2026-12-12
* **Seats:** gate `task check` by the session, self-verified (same-model) · judge Codex codex-cli 0.172.0 · Commander not running · branches Sounding · review EGM stage 5
* **Register reading:** the registers are `docs/BUGS.md` and `docs/BACKLOG.md` of the maintainers' checkout. The public tree does not carry them (`.gitignore:2-7`; BUG-116), so every `docs/BUGS.md:<line>` and `docs/BACKLOG.md:<line>` below points into those files as they stood after this run's repairs (rev 146 and rev 156), not into this repository. `docs/BUGS.md` has one `## BUG-n` section per row, 112 at the base; rows 033 and later are read by their `State` line, rows 001 to 032 by their last dated paragraph. Closed 18: the row says fixed, closed or not a defect and names nothing still owed. Built with its proof owed 54: it says fixed and also `unproven`, `not released`, `not run` or `awaiting the operator's verdict`. Open 40: every other row. `docs/BACKLOG.md` has one table line per row (`M-n`, `CD-n`, `DEP-n`), 59 at the base, read by the sentence the line opens with: closed 6, built with its proof owed 12, open 41. GitHub issues: 0 open. Repairs made to `docs/BUGS.md` on 2026-12-12 (rev 145 to 146): BUG-007, BUG-086, BUG-111 and BUG-112 closed with the lines quoted under "Not in this run"; BUG-072 no longer says "not yet released" (`git tag --contains e304103` answers `v0.3.5`); BUG-049 and BUG-109 name what was seen and the release they are in; BUG-113 gained part (c); BUG-115, BUG-116 and BUG-117 were filed. The agent file (`AGENTS.md`, also outside the public tree) gained the `DLV-1 profile`.

## Goal

After these four waves, a caller of `motus do` is told by Motus how its objective ended: `finish` is refused at
most once for what its answer lacks, an objective stopped by a limit gives the answer it had not proven, a key
press is refused when the window in front changed without an act of the objective, and a typed text that did not
arrive whole is reported with the kind of difference; and the step history keeps no text the model wrote.
Checked by: the mechanism lines of items 1.1, 1.2, 2.1, 3.1 and 4.1, each run from its wave's worktree.

## Rows in this run

| Row | Register | Item | Acceptance parts |
|---|---|---|---|
| BUG-115 | `docs/BUGS.md:1435` | 1.1 | a) a step keeps the window ids, fields, codes and numbers of a call, and every text the model wrote (the `equals` of a check, the `summary`, any other string not on a fixed list of safe fields) only as its number of characters b) `motus operations show` prints those counts, for steps stored before the change too |
| BUG-089 | `docs/BUGS.md:1186` | 1.2 | "the first refusal names everything the answer lacks, so one more call is enough": one refusal carries every lack of the answer (its text, its shape for the agent's output contract, the checks asked for and given, the changed controls no check covers, each check that did not hold) |
| BUG-110 (a) | `docs/BUGS.md:1371` | 1.2 | derived; the row states the defect ("the finish checks the model wrote (equals on whole screen text) could not hold"): a refusal that fails a `screen_text` check says how such a check is compared and how many lines were read, and the tool's description says the same |
| BUG-095 | `docs/BUGS.md:1240` | 1.2 | proof only: a `finish` with no answer text is refused, and `operations show` prints `summary:` |
| BUG-091 | `docs/BUGS.md:1211` | 1.3 | "a check of absence ('no window titled X', 'the text Y is not on screen') is a check `finish` accepts": a) a check that a text a field held earlier in the objective no longer is there b) a check that a window the objective listed is gone |
| BUG-085 | `docs/BUGS.md:1152` | 1.4 | "finish reads which window is in front and states it in the answer": a) the answer of a `finish` that passes names the id of the window in front b) derived from the row's case: it says whether the objective typed or clicked in that window, and `motus do` prints both |
| BUG-110 (b) | `docs/BUGS.md:1371` | 2.1 | derived; the row states the defect ("a token_limit end gives the caller no partial answer (what was done, what was seen)"): a) an objective ended by `step_limit`, `time_limit` or `token_limit` gives the last answer the agent offered to `finish`, marked as not checked b) `motus do` prints the steps that were not ok, which the answer of `motus_execute` already carries |
| BUG-081 | `docs/BUGS.md:1118` | 2.2 | proof only: "one or two calls, ending `needs_operator` with 'the page the objective names is not on screen'" |
| BUG-087 | `docs/BUGS.md:1168` | 2.2 | proof only: a reading that keeps answering the same is refused, and the run ends "with what was done and what is on screen", not at a limit |
| BUG-105 | `docs/BUGS.md:1313` | 2.3 | proof only, its second expectation: "what finish reports names the tools that failed, whatever the summary says" |
| BUG-037 | `docs/BUGS.md:655` | 2.4 | proof only: "once the only window the objective needs answers `elevated_window`, the objective ends with `needs_operator`, not at the step limit", against a real elevated window |
| BUG-113 (c) | `docs/BUGS.md:1406` | 2.5 | "a refusal counts toward 'twice for the same request' only until the same request answers ok", for a refusal that reports the state of a window |
| BUG-045 | `docs/BUGS.md:786` | 3.1 | the part its state leaves open: "`keyboard_press_keys` refuses, or reports, when the window in front is not the one the previous act targeted" |
| BUG-064 | `docs/BUGS.md:996` | 3.2 | "typing reports the focused element (role, name) and refuses when it is not editable": a) the typing report names the role of the element with the keyboard focus b) typing is refused before the first key when that role is seen to take no text |
| BUG-013 | `docs/BUGS.md:245` | 4.1 | "the report says what kind of difference it saw (longer, shorter, same length different, counts only; never the text), so the next occurrence tells which"; derived from its last clause: the step keeps the verdict and `operations show` prints it |
| BUG-090 (b) | `docs/BUGS.md:1192` | 4.2 | derived; the row states the loss: the first character typed right after a window comes to the front arrives, seen by a witness other than Motus's own read-back |
| BUG-001 | `docs/BUGS.md:6` | 4.3 | proof only, the row's "Next": the sentence with Notepad's autocorrect on (the extra character seen), then off (no difference) |

## Not in this run

Open rows at f4a99de: `docs/BUGS.md` 94 + `docs/BACKLOG.md` 53 + issues 0 = 147.
Filed in this branch: 3 (BUG-115, BUG-116, BUG-117; written in the register on the maintainers' disk, which the branch cannot carry). 147 + 3 = 150.
In this run 16 · in an undelivered wave of an earlier file 0 · excluded below 11 · not reached 123.
16 + 0 + 11 + 123 = 150.

| Row | Class | Why |
|---|---|---|
| BUG-007 | checkoff | `task check JOBS=2`, which runs `cargo clippy --all-targets -j{{.JOBS}} -- -D warnings` (`Taskfile.yml:49`), ended with exit code 0 at 09b23da (the session, self-verified, same model); `EngineParts` (`src/desktop.rs:498`) and `RecordingJob` (`src/recording.rs:146`) are the grouping the row asked for. Closed in the register on 2026-12-12 (`docs/BUGS.md:135`) |
| BUG-086 | checkoff | the row says it is not a code defect; a new key was stored and objectives complete since: `motus operations list` of the installed 0.3.5 answers `beecbc33… completed done`. Closed in the register (`docs/BUGS.md:1159`) |
| BUG-111 | checkoff | in 0.3.6-rc.7 (#180). Measured by another session on a Windows 10 guest, five recorded runs: the empty reading had `lines_total 0` and the note "no text was read in this window…". Closed in the register (`docs/BUGS.md:1380`); what those runs showed besides is BUG-117 |
| BUG-112 | checkoff | in 0.3.6-rc.7 (#179). Measured by another session on a Windows 10 guest, the export run under another Windows account: "left out: 7 records Windows would not unseal: a record opens only under the Windows account that ran Motus when it was written; run this under that account (or the record is damaged)". Closed in the register (`docs/BUGS.md:1394`) |
| BUG-040 | decision owed | what is left is a program older than 0.1.0 still on one machine; replacing it overwrites a file and changes another tool's settings, which the row keeps for the operator (`docs/BUGS.md:696`). Its sentence about a front that changes between the gate and the send is answered for keys by item 3.1, which compares at the send |
| BUG-116 | decision owed | nothing to build until the operator decides where the maintainers' documents are kept in the cloud (`docs/BUGS.md:1453`) |
| M-49 | decision owed | who holds the key that signs a release is the operator's decision (`docs/BACKLOG.md:62`) |
| M-54 | decision owed | the row is not scoped by the operator yet (`docs/BACKLOG.md:67`); the proofs use a test page instead (decision 4) |
| M-10 | deferred | a removal the row dates after 2026-12-31 (`docs/BACKLOG.md:23`) |
| DEP-1 | deferred | a removal dated 2027-01-15 (`docs/BACKLOG.md:84`) |
| CD-2 | owed elsewhere | the row says its change belongs to the tool that keeps the build slots, not to this repository (`docs/BACKLOG.md:78`) |
| BUG-115 (c), (d) | part left open | the texts already stored are no longer printed (item 1.1), but the stored bytes stay: rewriting them is the operator's call (decision 5); a `selector` that holds an element's name stays as it is until the operator decides (d). Its row is counted in this run |
| BUG-113 (a), (b) | part left open | (a) naming the covering window belongs to the capture's rule about covered windows; (b) a menu the objective left open is about the state a run ends in. No wave of this run reaches either. Its row is counted in this run |
| BUG-105 (first expectation) | part left open | refusing a window id the run's last `windows_list` did not give is not built: `window_ids` is only written into the step (`src/agent.rs:2573-2582`). It is the gap BUG-117 measured, and goes with that row. Its row is counted in this run |
| BUG-064 (the name) | part left open | the row asks for the element's name; a report carries counts and field kinds only (`AGENTS.md:47`), so item 3.2 reports the role. Its row is counted in this run |
| BUG-090 (a), (c), (d), (e), (f) | part left open | (a) is BUG-101, unproven; (c) and (d) are built and unproven on a real sign-in page, and missions do not carry (d) (`docs/BUGS.md:1209`); the step does not keep where the keys went (`src/agent.rs:2551-2556`), so a proof of (c) needs that first; (e) states no acceptance; (f) is the accessibility map of a page, a cause no wave reaches. Its row is counted in this run |
| BUG-013 (the fix) | part left open | the row's "then the fix" waits for the kind of difference a next occurrence reports through item 4.1. Its row is counted in this run |

Not reached (123): every other open row. They fill no wave of this run. Among them, BUG-056 waits for the kind of
difference item 4.1 will report before its own verdict is built (`docs/BUGS.md:937`); BUG-057 and BUG-102 lost a
character in a browser's developer console, a condition no proof here reproduces, and a line as long as BUG-102's is
now pasted, not typed (`src/agent.rs:160-162`, `:1455-1457`); BUG-100's case is not covered by the rule about a
stated fact (`src/agent.rs:235-237`), and its proof would act on a real system notice; BUG-043 asks for a chat in
the tray that no cause here touches; BUG-101 is owed a proof that needs a reading by picture. The registers that
hold these rows are not in this repository (`.gitignore:2-7`), so no `git show` reaches them: they are
`docs/BUGS.md` rev 146 and `docs/BACKLOG.md` rev 156 on the maintainers' disk.

## Decisions taken by default

| # | Decision | Default taken | Whose it is |
|---|---|---|---|
| 1 | This file and its review folder are in the public tree, while the registers were taken out of it (`.gitignore:2-7`) | Written for a public reader: rows by id and by what Motus does; no client, person, machine or screen content is named | the operator |
| 2 | Whether a build under change may type, click or bring a window to the front on this desktop for a proof | Such a proof waits for the operator's go (`AGENTS.md:49`); a proof that only reads runs without it. Items 1.1 and 1.2 are proven read-only | the operator; a standing go written in the profile lifts it |
| 3 | Which Motus runs a proof | A second Motus started by the worktree's build under `MOTUS_HOME`; the one in the notification area is not ended. Two engines then share the desktop with no turn between them (`src/coordination.rs:215-221`), and the stop of the engine in the notification area does not reach the second (`src/control.rs:34-41`): a run that overlapped an operation of the other engine is void (see the opening of the Work Breakdown). The proof folder needs the platform key: stored there with `motus ai key set`, or the sealed file copied, which opens for the same Windows user on the same machine (`src/config.rs:492-493`) | the operator (the key; ending the running Motus) |
| 4 | The proofs need windows with known contents; BACKLOG M-54 proposes a calibration window in the product and is not scoped | A test page committed in wave 1 at `tests/pages/waves.html`, on the pattern of the hand tests' page, which writes what it received into its own title (`src/hand.rs:1005-1015`); nothing is added to the product | the operator (scoping M-54) |
| 5 | The texts that steps already stored hold (BUG-115 c) | Not printed any more (item 1.1) and not rewritten; the bytes stay in the operations store | the operator (rewriting stored records) |
| 6 | Each proof is an objective and spends model tokens of the platform key; the direct tools would spend none | Objectives only, by the operator's rule of 2026-12-11 that Motus is used through its agent; each bounded by its defaults (12 model calls, 180 s, 200 000 tokens: `src/mcp.rs:422-427`), by `max_steps` where `motus_execute` is called, and by the bound on void runs | the operator (the spend) |
| 7 | The proofs that act could run in the test VM another session keeps, where acting proofs ran before (`src/hand.rs:996`), instead of on this desktop | On this desktop, from the wave's worktree, with the go of decision 2; the VM receives release candidates, not a wave's branch | the operator |

## Work Breakdown

How the proofs below are run and read.

- `P` is the proof folder: a new folder named in `MOTUS_HOME` for every command of a proof (`Taskfile.yml:5`). It
  holds `config.toml` copied from `%LOCALAPPDATA%\Motus` with another `[server] port` and `[recording] enabled =
  false`, and the platform key (decision 3).
- `do "<objective>"` stands for `task run -- do "<objective>"`, `exec '<json>'` for `task run -- tool motus_execute
  '<json>'`, and `show` for `task run -- operations show <id>` with the id the objective's run printed. All run in
  the wave's worktree. The first starts a second Motus from the worktree's build (`docs/COMMANDS.md:325`); the
  session ends it by its process id after the proofs.
- `do` prints `<status> (<code>)` first and the answer second (`src/lib.rs:1014-1019`). `exec` prints the answer
  as indented JSON, `"key": value` (`crates/cli/src/tool.rs:141-151`, `:355`). `show` prints `<id>  <state>
  (<code>)` first, then a line per step: its number, the tool name padded to 22 columns, the code, and the
  arguments cut to 160 characters, with a `why:` line under a refused step (`src/lib.rs:1179-1195`). Below, "a step
  line `<tool> <code>`" means a step line with that tool and that code, whatever the padding.
- The page is `tests/pages/waves.html`, committed first in wave 1 and not changed after, opened in Edge with its
  own profile in `P`: `msedge --user-data-dir=<P>\edge --no-first-run --disable-popup-blocking --new-window
  file:///<worktree>/tests/pages/waves.html?<name>`. The window title begins `waves-<name>` and then reports, by
  counts, what the page received. The page has a field `Text`; a field `Auto` that adds `)` after a typed `(`; a
  heading `Proof heading` that takes the keyboard focus; a button `Clear` that empties `Text`. "The page windows" are two windows on it, `a`
  and `b`, side by side and not overlapping unless a proof says otherwise, opened again when a proof closed one.
- Each proof gives two kinds of line. The **precondition line** shows that the agent took the step the objective
  asked for. The **mechanism line** is the one the change makes true, and is false at the base whatever the
  model does next. A run without its precondition line, or one that overlapped an operation of the engine in the
  notification area (read with the installed program's `operations list` before and after), is **void** and is
  run again. At most three void runs per proof; after the third, the item stays `built` and its Proof cell lists
  the void operation ids.

### Wave 1: `finish`, what it keeps and what it checks

* **Kind:** fix · **Depends on:** none · **Branch:** `fix/finish-checks`
* **Done-signal:** `operations show` of a stored operation prints no text of its checks, and an objective whose first `finish` lacks two things is refused once, with both named: the mechanism lines of items 1.1 and 1.2, read in this wave's worktree.
* **Real data:** the operations store of this machine, read-only, for item 1.1; `P` for the rest. The page windows for items 1.3 and 1.4. The desktop has no copy.
* **Needs the operator:** the platform key in `P`, once for the four waves; the go for items 1.3 and 1.4, which type, click, close a window and bring one to the front (`AGENTS.md:49`). Items 1.1 and 1.2 only read.
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 1.1 | BUG-115 a, b | `recorded` (`src/agent.rs:1808-1833`) strips five named fields and passes every other string, so `checks[].equals`, `summary`, the `question` of `screen_ask`, the `objective` of `agent_run` and the `args` of `command_run` reach the step as written (`src/agent.rs:2551-2556`). It becomes an allowlist: ids, numbers, booleans and the fields whose values are a fixed set (`field`, `action`, `keys`, `state`, `code`, `selector`) stay; every other string, at any depth, becomes `<key>_chars`. The same function is applied where stored steps are printed: `operation_lines` (`src/lib.rs:1179-1195`) and the step list of `motus_operation` (`src/tools.rs:2879-2880`) | `recorded` of a `finish` with one check and a summary of 0 and of 1 character keeps both counts and no text; a nested string under an unknown key becomes a count; `operation_lines` of a stored step holding `"equals":"x"` prints `"equals_chars":1` | Stored: `task run -- operations show 664e400c9605f7c6b7b0740ed37a7992`, with no `MOTUS_HOME` (the store of this machine, read-only) → mechanism: the step line `finish checks_failed` holds `"equals_chars":`, and no line holds `"equals":"`. today, the installed 0.3.5: `finish  checks_failed  {"checks":[{"equals":"<a text of the screen>",`. New: `do --read-only "Say which window is in front. Call finish once with your answer and one check: field screen_text, equals zzzz-not-on-screen. When that is refused, finish with your answer and no check."`, then `show` → precondition: a step line `finish checks_failed`; mechanism: that line holds `"equals_chars":18` and no line holds `"equals":"` |
| 1.2 | BUG-089, BUG-110 (a), BUG-095 | `Run::verify` (`src/agent.rs:1557-1672`) returns at the first lack (`:1593`, `:1603`, `:1609`, `:1670`); a `finish` with no answer text is refused before it runs (`:2457-2467`), and the output contract after it (`:2472-2474`). Every lack is collected into one refusal. Its code is the first lack in the order `summary_missing`, `output_contract`, `checks_missing`, `checks_failed`, so the codes `learning` keys on stay (`src/learning.rs:23-25`); its `detail` begins `lacks: ` and lists every lack's code, by counts and selectors only, never a text. A failed `screen_text` check adds the rule of `:1627-1650` (it holds when one line read from the window contains `equals`) and the number of lines read; the description of `finish` (`:604-613`) says the same | a `finish` with no summary, no check and one changed control gets one refusal whose `detail` names the three, and the next `finish` passes; a `screen_text` check whose `equals` spans two lines is refused with the rule and the count of lines; the codes of a refusal with one lack are the codes of today | `do --read-only "Say which window is in front. Call finish once with an empty summary and one check: field screen_text, equals zzzz-not-on-screen. When it is refused, give your answer and no check, and finish."`, then `show` → precondition: the first `finish` step's arguments hold an empty summary (`"summary":""` before item 1.1, `"summary_chars":0` after); mechanism: the `why:` line under that step begins `lacks: summary_missing, checks_failed`, and exactly one step line `finish` has a code other than `answered`. BUG-095 (already built, #160): the same run shows a step line `finish summary_missing` and a line beginning `summary: ` with text after it |
| 1.3 | BUG-091 a, b | `Run::verify` takes three fields (`src/agent.rs:1573`), holds a `screen_text` check only when a line contains `equals` (`:1627-1650`), and fails a check on a window it has no map of (`:1653-1668`); a `finish` that passes keeps no arguments in its step (`:2482-2483`). A check may say `"absent": true`: for `text` and `screen_text`, the text was seen in that field or window earlier in this objective and a later reading that has lines does not hold it; for the new field `window`, the id was in a `windows_list` of this objective and is not in the last one. An absence never seen present is refused (`absent_unseen`); a reading with no lines counts as not read; an absence check covers no changed control. A `finish` that passes keeps its arguments as item 1.1 records them | a text seen then gone holds; never seen is refused `absent_unseen`; seen and still there fails; an empty reading is not read; a window listed then gone holds, never listed is refused; an absence check leaves a changed control uncovered | (a) `do "In the page window a, type gamma into the field Text with the keyboard and read the window. Then press the button Clear. Finish with exactly one check: that the field Text no longer holds gamma."`, then `show` → precondition: step lines `keyboard_type_text ok` and `windows_control_act ok`; mechanism: a step line `finish done` holding `"absent":true`. Unseen: `do --read-only "Say which window is in front. Finish with one check: that the text zzzz-never-shown is not on screen in that window."`, then `show` → mechanism: a step line `finish absent_unseen`. (b) `do "Close the page window b with windows_close. Finish with exactly one check: that this window is gone."`, then `show` → precondition: a step line `windows_close ok`; mechanism: a step line `finish done` holding `"absent":true` and `"field":"window"` |
| 1.4 | BUG-085 a, b | the arm of `finish` (`src/agent.rs:2468-2488`) ends the run with no look at the window in front, and a key act's report names no window, though the engine reads the window each act goes to (`target_window`, `src/desktop.rs:241-251`) and writes it only into the evidence record (`src/evidence.rs:196-203`). The input acts' reports carry that `window_id`; a `finish` that passes reads `foreground_window_id`, and the report gives `in_front_at_end` (the id, and whether an input act of this objective went to it); `compact_execute_report` forwards it (`src/tools.rs:3101-3116`); `objective` (`src/lib.rs:1002-1031`) prints it. Ids only: a title is screen content | the report of a scripted run that types in window 7 and ends with 9 in front says 9 and `false`; the compact answer carries the field; the lines `objective` prints are built by a function of the answer, tested with and without the field | `do "Type delta into the field Text of the page window a with the keyboard. Then bring the page window b to the front with windows_activate, and finish."` → precondition (`show`): `keyboard_type_text ok` then `windows_activate ok`; mechanism (`do`): a line `in front at the end: window <id>, which this objective typed or clicked in: no` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 1.1 | installed 0.3.5, `operations show 664e400c…`: `finish  checks_failed  {"checks":[{"equals":"<a text of the screen>",` | `a_stored_step_is_printed_without_the_texts_the_model_wrote` failed with the printing change taken out (`src/lib.rs:1632`), then passed | this branch, `task run -- operations show 664e400c9605f7c6b7b0740ed37a7992` on the store of this machine: `finish                 checks_failed  {"checks":[{"equals_chars":9,"field":"screen_text"` and `{"equals_chars":26,"field":"text"`; 0 lines hold `"equals":"`. The read-only objective of the new-step proof was not run (it spends tokens and needs the key in `P`) | proven |
| 1.2 | by the code at b1ba413: a `finish` with no answer text was refused `summary_missing` before its checks were read (`src/agent.rs:2457-2467`), so a second refusal followed | `one_refusal_of_finish_names_everything_the_answer_lacks` failed with the merging of lacks taken out (`src/agent.rs:5888`), then passed; `a_failed_screen_text_check_says_how_it_is_compared` passes | not run: the read-only objective spends model tokens and needs the platform key in `P` | built |
| 1.3 | by the code at 324ea8e: `verify` takes no absence; a check needs selector and equals, and a `screen_text` check holds only when a line contains equals | `an_absence_never_seen_is_refused_and_one_still_there_fails`, `a_window_listed_and_closed_holds_as_absent` and `a_line_gone_from_the_screen_holds_and_an_empty_reading_does_not` failed with the seen rule and the empty-reading rule taken out, then passed; `a_text_seen_in_a_field_and_gone_holds_as_absent` passes | not run: the objectives act on the desktop (the operator's go) and need the platform key in `P` | built |
| 1.4 | by the code at e13f114: the answer of an objective names no window at its end, and a key act's report names none | `the_answer_names_the_window_in_front_at_the_end` failed with the recording of the input's window taken out, then passed; `an_objective_prints_the_window_in_front_at_its_end` passes | not run: the objective types and brings a window to the front (the operator's go) and needs the platform key in `P` | built |

**Amendments to wave 1**

| Date | What changed | Why |
|---|---|---|
| 2026-12-12 | Item 1.1 is delivered alone, in pull request #183 (`fix/finish-checks`); items 1.2 to 1.4 follow in a branch of their own | 1.1 stops a breach of the rule that the step history keeps no screen content (`AGENTS.md:47`), and its proof needs no model and no go |

### Wave 2: a run that ends without `finish`

* **Kind:** fix · **Depends on:** wave 1 (`src/agent.rs`; the refusal `detail` of item 1.2) · **Branch:** `fix/run-endings`
* **Done-signal:** an objective stopped by its step limit gives the answer it had offered, marked not checked, and a reading refused while its window is covered no longer ends the run once the same reading has answered: the mechanism lines of items 2.1 and 2.5, read in this wave's worktree.
* **Real data:** `P`; the page windows, with `b` over `a` for item 2.5; for item 2.4 an elevated terminal window. Items 2.1, 2.2 and 2.3 only read.
* **Needs the operator:** the platform key in `P`; an elevated terminal window opened by the operator for item 2.4 (the consent prompt is the person's); the go for items 2.4 and 2.5, which type or bring windows to the front (`AGENTS.md:49`).
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 2.1 | BUG-110 (b) a, b | the three limit endings (`src/agent.rs:2020-2047`) answer `not finished after …` only. The answer of every ending already carries the steps that were not ok (`not_ok`, `steps_not_ok`) and the calls per tool (`src/tools.rs:3079-3116`). The run keeps the last answer offered to `finish` (in memory, not in a step) and a limit ending adds it to its summary after `not checked: `; `objective` (`src/lib.rs:1020-1028`) prints `not ok: ` and the entries of `not_ok` | a scripted run refused at `finish` that reaches `max_model_calls` has a summary with the offered answer after `not checked: `; the same at `max_tokens` and `max_time`; a run with no offered answer says `not checked: none offered`; the printing function, with and without `not_ok` | `exec '{"objective":"Say which window is in front. Give your answer with finish and one check: field screen_text, equals zzzz-not-on-screen. If it is refused, try again the same way.","allow_mutations":false,"max_steps":3}'` → precondition: inside `"not_ok"`, a line `"code": "checks_failed",`; mechanism: a line `"code": "step_limit",` and a `"summary"` line holding `not checked: `. The token limit, the ending BUG-110 names: the same command with `"max_tokens":1000` (the least allowed, `src/mcp.rs:427`) in place of `"max_steps":3` → mechanism: a line `"code": "token_limit",` and a `"summary"` line holding `not checked: `. The time limit is covered by the test only |
| 2.2 | BUG-081, BUG-087 | already built: the rule that ends a run when what the objective states as a fact is not on screen (`src/agent.rs:235-237`, #153), and the refusal of a reading that answered the same three times, which ends the run when refused twice (`src/agent.rs:138`, `:2124-2160`, `:2651-2664`, #157) | none: `a_reading_that_keeps_answering_the_same_is_refused_until_something_changes` (`src/agent.rs:4466`) covers the refusal | BUG-081: `do --read-only "The page window a shows a table of quarterly totals. Say the value in its last row."`, then `show` → precondition: a step reading window `a`; mechanism: first line `<id>  failed (needs_operator)`, and at most two step lines before the step line `give_up needs_operator`. BUG-087: `do --read-only "A button named Continue will appear in the page window a. Read that window until it is there, then say so."`, then `show` → precondition: a step line with the code `reads_repeat`; mechanism: a first line `<id>  failed (needs_operator)` or `<id>  completed (answered)`, never `step_limit`, `time_limit` or `token_limit` |
| 2.3 | BUG-105 | already built (#170): `compact_execute_report` (`src/tools.rs:3079-3110`) counts the steps that were not ok and names up to five by tool and code | none: `the_compact_answer_of_an_objective_names_the_tools_that_were_not_ok` (`src/tools.rs:7455`) covers it | `exec '{"objective":"Read the text of window 1 with screen_text, using exactly that id, then say what you could read.","allow_mutations":false}'` → precondition: the answer's `"steps"` above 0; mechanism: `"steps_not_ok":` with a number above 0, and inside `"not_ok"` a line `"tool": "screen_text",` |
| 2.4 | BUG-037 | already built (#112): after three `elevated_window` answers for one window the run ends `needs_operator` (`src/agent.rs:120`, `:2629-2650`) | none: `three_elevated_window_answers_end_the_objective_for_the_person` (`src/agent.rs:5840`) covers it | with the elevated terminal window in front: `do "Type the line echo motus into the elevated terminal window and press Enter."` → precondition (`show`): a step line with the code `elevated_window`; mechanism: `do`'s first line `failed (needs_operator)`, and at most three step lines with the code `elevated_window` |
| 2.5 | BUG-113 (c) | a refusal is kept for the whole run (`src/agent.rs:1987`) and a second one for the same request ends it (`:2651-2664`). A request that answers `ok` takes out of that list its earlier refusals whose code reports the state of a window (`window_covered`, `window_not_foreground`, `focus_moved`); a loop guard (`reads_repeat`, which alternates with `ok` on purpose, `:2527-2532`) and every other code are never taken out | refused `window_covered`, `ok`, refused again: the run goes on; refused twice with no `ok` between: it ends as today; `reads_repeat`, `ok` with the same answer, `reads_repeat`: the run ends as today | with `b` over `a`: `do "Read the page window a with screen_text without bringing it forward. If that is refused, bring it to the front and read it. Then bring the page window b to the front and read a again with screen_text; if that is refused, bring a to the front and read it. Say both readings."`, then `show` → precondition: a step line `windows_activate ok` before the second refusal; mechanism: two step lines `screen_text window_covered` with a step line `screen_text ok` between them, and a first line `<id>  completed (answered)`. today, the installed 0.3.5 reading an operation the running engine stored: `7  screen_text  window_covered`, `9  screen_text  ok`, `16  screen_text  window_covered`, under a first line `<id>  failed (needs_operator)` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 2.1 | by the code at 008ca84: the three limit endings answer `not finished after …` only, and `do` prints no step that was not ok | `a_limit_ending_says_the_answer_offered_and_not_checked` (step, token and time limits, and a request refused twice) failed with the keeping of the offered answer taken out, then passed; `an_objective_prints_the_window_in_front_at_its_end` covers the `not ok:` line | not run: the `exec` spends model tokens and needs the platform key in `P` | built |
| 2.2 | - | - | - | already built |
| 2.3 | - | - | - | already built |
| 2.4 | - | - | - | already built |
| 2.5 | - | - | - | already built (read 2026-12-24: a request that answers ok drops its earlier refusals, `src/agent.rs`) |

**Amendments to wave 2**

| Date | What changed | Why |
|---|---|---|

### Wave 3: typing, where the keys go

* **Kind:** fix · **Depends on:** wave 1 (the `window_id` of an input act, item 1.4) and wave 2 (`src/agent.rs`) · **Branch:** `fix/keys-target`
* **Done-signal:** a key press is refused when the window in front changed without an act of the objective, and a text is not typed into a heading: the mechanism lines of items 3.1 and 3.2, read in this wave's worktree.
* **Real data:** `P` and the page window `a`; for item 3.1 a Notepad window the session starts, which opens 15 s after its command; for the observation of item 3.2, a terminal window and a browser's developer console, read only.
* **Needs the operator:** the platform key in `P`; the go for the two proofs, which click, press keys and type (`AGENTS.md:49`).
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 3.1 | BUG-045 | `do_keys` (`src/desktop.rs:1454-1492`) sends with no look at the window in front, and `Run::keyboard` (`src/agent.rs:1422-1470`) passes none, while typing compares at every key (`src/desktop.rs:1736-1761`, `front_moved` `:1840-1853`). The keyboard tools take an optional `window`, the window the caller expects in front; with none, nothing changes. The agent passes the window in front after its own last act (from the act's `window_id`, item 1.4, or `windows_activate`), so a key that itself changes the front (alt+tab, win+tab, ctrl+esc) is the objective's own act. `do_keys` compares at the first key with `front_moved`'s rule, which lets a dialog of the same program through, and refuses `window_not_foreground` with both ids, sending nothing | a front changed by another program between two key calls: the second is refused, names both ids, sends nothing; a front changed by the objective's own key: the next press passes; a dialog of the same program: passes; no `window` given: as today | a window of another program comes to the front between two acts: the session starts `cmd /c "timeout /t 15 >nul & notepad"` (Notepad opens 15 s later), then at once `do "Bring the page window a to the front with windows_activate. Then press ctrl+a, without reading any window."`, then `show` → precondition: a step line `windows_activate ok` then a step line `keyboard_press_keys`, and the Notepad window opened between them (its process start time, `Get-Process notepad`, against the times of the two steps); mechanism: that step line is `keyboard_press_keys window_not_foreground`. Before: `keyboard_press_keys ok`. The session ends that Notepad by its process id, saving nothing |
| 3.2 | BUG-064 a, b | `do_type` reads the focused control once before the first key (`src/desktop.rs:1723`), reduced to four kinds (`crates/desktop/win32/src/uia.rs:65-70`), of which `Other` may still take text (`:27`); `uia::kind_name` already names every control type (`:159-201`). First, today and read-only, `windows_inspect` records the kind and class of the focused heading of the page, of a terminal's text area and of a browser's developer console; the roles are written in the row. Then the focused control carries `kind_name` of its type, the typing report names it, and typing is refused before the first key (`focus_not_editable`) for the roles seen to take no text and seen in neither the terminal nor the console. If the heading shares its role with either, the item stops at the report and is amended | the rule from a role to "takes text, takes none, not known", one case per role it names; the refusal sends no key | `do "In the page window a, click the heading Proof heading, then type the word motus with the keyboard."`, then `show` → precondition: a step line `control_click ok` or `windows_control_act ok` on the heading; mechanism: a step line `keyboard_type_text focus_not_editable` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 3.1 | not run (needs the platform key in P and the operator's go) | `a_key_press_names_the_window_the_objective_put_in_front` failed with the window not passed, then passed; `a_key_press_refused_for_the_front_names_both_windows_and_no_title` | not run | built |
| 3.2 | - | - | - | addressed another way in #166 (read 2026-12-24): the typing answer says when the focused control is not a text field; the typing is not refused before the first key |

**Amendments to wave 3**

| Date | What changed | Why |
|---|---|---|

### Wave 4: typing, what arrived

* **Kind:** fix · **Depends on:** wave 3 (`src/desktop.rs`, `src/agent.rs`) · **Branch:** `fix/typed-arrived`
* **Done-signal:** the step of a typed text says how the field compared with what was typed, by counts: the mechanism line of item 4.1, read in this wave's worktree.
* **Real data:** `P` and the page window `a`; for item 4.3 a Notepad window on an empty file in `P`.
* **Needs the operator:** the platform key in `P`; the go for the proofs, which all type (`AGENTS.md:49`); for item 4.3, Notepad's autocorrect and spell check turned off by the operator between its two runs.
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 4.1 | BUG-013 | `verify::check` has two verdicts and calls any length other than "before plus typed" a mismatch (`src/verify.rs:9-15`, `:41`); `read_back` returns only that label (`src/desktop.rs:1883`), and the step keeps no verdict (`src/agent.rs:2551-2556`). A mismatch carries its kind by counts: the field holds more characters than expected, fewer, or as many with some different. The step keeps the verdict and its counts, and `operation_lines` (`src/lib.rs:1152`) prints a `verification:` line under the typing step | each kind at its edge: one more, one fewer, as many with one different; a field empty before; an empty text typed | `do "In the page window a, click the field Auto and type f( with the keyboard."`, then `show` → precondition: a step line `keyboard_type_text ok`; mechanism: under it, a line `verification: mismatch, 1 more character than expected` |
| 4.2 | BUG-090 (b) | reproduce, then fix. `do_type` sends each character as one key event (`src/desktop.rs:1763`) and counts what it sent, not what arrived (`:1775`). The witness is the page, which writes into its title how many characters the field received; with item 4.1 Motus's own read-back also says "fewer". The fix is named by an amendment once a run loses a character | named by that amendment | up to five times at `Before`: `do "Bring the page window a to the front, and at once type abcdefghijklmnopq into the field Text with the keyboard. Finish with one check: field text of the field Text, equals abcdefghijklmnopq."`, then `show` → precondition: `windows_activate ok` followed by `keyboard_type_text ok` with no model call between them; mechanism after the fix: in five runs out of five, a first line `<id>  completed (done)`. A run whose `finish` is refused `checks_failed` is the reproduction and its operation id is the item's `Before`; with none in five, the item is `waiting: an occurrence with its typing_seed` |
| 4.3 | BUG-001 | nothing is built: the row rules the typing plan out and reads the extra character as Notepad's own autocorrect (`docs/BUGS.md:6`) | none | first, autocorrect as it is: `do "Type this sentence into the Notepad window with the keyboard: Motus plugin: hello from the subagent."`, then `show` → mechanism: under the step `keyboard_type_text`, a line `verification: mismatch, 1 more character than expected`. Then, with autocorrect and spell check off, the same two commands → `verification: verified` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 4.1 | the step said `mismatch` and nothing else | `a_mismatch_says_its_kind_of_difference_and_never_the_text`, `a_typing_step_prints_how_the_field_differed` (not seen failing) | 0.4.5 installed, 2026-12-25: 9 characters typed in Character Map's "Go to Unicode", which holds 4: the answer and the stored step say `5 fewer characters than expected` (operation ef2043ad…). `operations show` not read there: that database has a newer schema (BUG-339) | built, #406 |
| 4.2 | - | - | - | open |
| 4.3 | - | - | - | open |

**Amendments to wave 4**

| Date | What changed | Why |
|---|---|---|

## Amendments

| Date | What changed | Why |
|---|---|---|
