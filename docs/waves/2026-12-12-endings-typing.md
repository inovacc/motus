<!-- waves head=8bb2f42 date=2026-12-12 branch=docs/waves-2026-12-12 -->
# Waves: an objective ends saying what it did, and its keys go where the agent read

* **Repository:** inovacc/motus · **Base:** `main` at f4a99de, the commit the registers were read at
* **Status:** draft
* **Seats:** gate `task check` by the session, self-verified (same-model) · judge Codex codex-cli 0.172.0 · Commander not running · branches Sounding · review EGM stage 5
* **Register reading:** the registers are `docs/BUGS.md` and `docs/BACKLOG.md` of the maintainers' checkout. The public tree does not carry them (`.gitignore:2-7`; BUG-116), so every `docs/BUGS.md:<line>` and `docs/BACKLOG.md:<line>` below points into those files as they stood after this run's repairs (rev 146 and rev 156), not into this repository. `docs/BUGS.md` has one `## BUG-n` section per row, 112 at the base; rows 033 and later are read by their `State` line, rows 001 to 032 by their last dated paragraph. Closed 18: the row says fixed, closed or not a defect and names nothing still owed. Built with its proof owed 54: it says fixed and also `unproven`, `not released`, `not run` or `awaiting the operator's verdict`. Open 40: every other row. `docs/BACKLOG.md` has one table line per row (`M-n`, `CD-n`, `DEP-n`), 59 at the base, read by the sentence the line opens with: closed 6, built with its proof owed 12, open 41. GitHub issues: 0 open. Repairs made to `docs/BUGS.md` on 2026-12-12 (rev 145 to 146): BUG-007, BUG-086, BUG-111 and BUG-112 closed with the lines quoted under "Not in this run"; BUG-072 no longer says "not yet released" (`git tag --contains e304103` answers `v0.3.5`); BUG-049 and BUG-109 name what was seen and the release they are in; BUG-113 gained part (c); BUG-115, BUG-116 and BUG-117 were filed. The agent file (`AGENTS.md`, also outside the public tree) gained the `DLV-1 profile`.

## Goal

After these four waves, a caller of `motus do` is told by Motus how its objective ended: `finish` is refused at
most once for what its answer lacks, an objective stopped by a limit names the steps it completed, a key press is
refused when the window in front is not the one the agent read, and a typed text that did not arrive whole is
reported with the kind of difference.
Checked by: the lines that items 1.2, 2.1, 3.1 and 4.1 expect from `operations show` and from the answer of
`motus_execute`, each run from its wave's worktree.

## Rows in this run

| Row | Register | Item | Acceptance parts |
|---|---|---|---|
| BUG-115 | `docs/BUGS.md:1435` | 1.1 | a) the step of a refused `finish` keeps, per check, the window id, the field and the number of characters of `equals`, and the number of characters of `summary`, never the texts b) `motus operations show` prints those counts |
| BUG-089 | `docs/BUGS.md:1186` | 1.2 | "the first refusal names everything the answer lacks, so one more call is enough": one refusal carries the missing answer text, the checks asked for and the number given, the changed controls no check covers, and every check that did not hold |
| BUG-110 (a) | `docs/BUGS.md:1371` | 1.2 | derived; the row states the defect ("the finish checks the model wrote (equals on whole screen text) could not hold"): a refusal that asks for or fails a `screen_text` check says how such a check is compared and how many lines were read, and the tool's description says the same |
| BUG-091 | `docs/BUGS.md:1211` | 1.3 | "a check of absence ('no window titled X', 'the text Y is not on screen') is a check `finish` accepts": a) a check that a text is not on screen b) a check that a window is gone |
| BUG-085 | `docs/BUGS.md:1152` | 1.4 | "finish reads which window is in front and states it in the answer": a) the report of a `finish` that passes carries the id of the window in front and whether the objective typed or clicked in it b) `motus do` prints a line when it did not |
| BUG-095 | `docs/BUGS.md:1240` | 1.5 | proof only: a `finish` with no answer text is not accepted; `do` prints the answer and `operations show` prints `summary:` |
| BUG-110 (b) | `docs/BUGS.md:1371` | 2.1 | derived; the row states the defect ("a token_limit end gives the caller no partial answer (what was done, what was seen)"): an objective ended by `step_limit`, `time_limit` or `token_limit` answers with a) the steps that completed, by tool and count b) the refusals of `finish`, by code and count c) the last answer the agent offered to `finish`, marked as not checked |
| BUG-081 | `docs/BUGS.md:1118` | 2.2 | proof only: "one or two calls, ending `needs_operator` with 'the page the objective names is not on screen'" |
| BUG-087 | `docs/BUGS.md:1168` | 2.2 | proof only: a reading that keeps answering the same is refused, and the run ends "with what was done and what is on screen", not at the token limit |
| BUG-100 | `docs/BUGS.md:1272` | 2.2 | proof only: an objective about a notice that is not there ends with "there is no such notice", not at the token limit |
| BUG-105 | `docs/BUGS.md:1313` | 2.3 | proof only: "what finish reports names the tools that failed, whatever the summary says", seen with a step that failed |
| BUG-037 | `docs/BUGS.md:655` | 2.4 | proof only: "once the only window the objective needs answers `elevated_window`, the objective ends with `needs_operator`, not at the step limit", against a real elevated window |
| BUG-113 (c) | `docs/BUGS.md:1406` | 2.5 | "a refusal counts toward 'twice for the same request' only until the same request answers ok" |
| BUG-045 | `docs/BUGS.md:786` | 3.1 | the part its state leaves open: "`keyboard_press_keys` refuses, or reports, when the window in front is not the one the previous act targeted" |
| BUG-064 | `docs/BUGS.md:996` | 3.2 | "typing reports the focused element (role, name) and refuses when it is not editable": a) the typing report names the role of the element with the keyboard focus b) typing is refused before the first key when that role takes no text |
| BUG-090 (c) | `docs/BUGS.md:1192` | 3.3 | proof only ("the typing answer says where the keys went; unproven on the sign-in"): a form of two fields is typed in one objective, each field once |
| BUG-013 | `docs/BUGS.md:245` | 4.1 | "the report says what kind of difference it saw (longer, shorter, same length different, counts only; never the text), so the next occurrence tells which"; derived from its last clause: the step keeps the verdict and `operations show` prints it |
| BUG-056 | `docs/BUGS.md:930` | 4.1 | "the read-back tells apart 'the control holds more than was typed, typed text included' from a real mismatch" |
| BUG-057 | `docs/BUGS.md:939` | 4.2 | derived; the row states the loss and no acceptance: a recorded run reproduces a typed character that does not arrive, the cause is written in the row, and the text of that run then arrives whole |
| BUG-102 | `docs/BUGS.md:1293` | 4.2 | the same, for one character of a long line |
| BUG-090 (b) | `docs/BUGS.md:1192` | 4.2 | the same, for the first character after a window comes to the front |
| BUG-001 | `docs/BUGS.md:6` | 4.3 | proof only, the row's "Next": the same sentence with Notepad's autocorrect and spell check off, and a sentence whose words are not one letter from a Portuguese word, both read back as typed |

## Not in this run

Open rows at f4a99de: `docs/BUGS.md` 94 + `docs/BACKLOG.md` 53 + issues 0 = 147.
Filed in this branch: 3 (BUG-115, BUG-116, BUG-117; written in the register on the maintainers' disk, which the branch cannot carry). 147 + 3 = 150.
In this run 20 · in an undelivered wave of an earlier file 0 · excluded below 12 · not reached 118.
20 + 0 + 12 + 118 = 150.

| Row | Class | Why |
|---|---|---|
| BUG-007 | checkoff | `task check JOBS=2`, which runs `cargo clippy --all-targets -- -D warnings` (`Taskfile.yml:49`), ended with exit code 0 at 09b23da (the session, self-verified, same model); `EngineParts` (`src/desktop.rs:498`) and `RecordingJob` (`src/recording.rs:146`) are the grouping the row asked for. Closed in the register on 2026-12-12 (`docs/BUGS.md:135`) |
| BUG-086 | checkoff | the row says it is not a code defect; a new key was stored and objectives complete since: `motus operations list` of the installed 0.3.5 answers `beecbc33… completed done`. Closed in the register (`docs/BUGS.md:1159`) |
| BUG-111 | checkoff | in 0.3.6-rc.7 (#180). Measured by another session on a Windows 10 guest, five recorded runs: the empty reading had `lines_total 0` and the note "no text was read in this window…". Closed in the register (`docs/BUGS.md:1380`); what those runs showed besides is BUG-117 |
| BUG-112 | checkoff | in 0.3.6-rc.7 (#179). Measured by another session on a Windows 10 guest, the export run under another Windows account: "left out: 7 records Windows would not unseal: a record opens only under the Windows account that ran Motus when it was written; run this under that account (or the record is damaged)". Closed in the register (`docs/BUGS.md:1394`) |
| BUG-040 | decision owed | what is left is a program older than 0.1.0 still on one machine; replacing it overwrites a file and changes another tool's settings, which the row keeps for the operator (`docs/BUGS.md:696`). Its sentence about a front that changes between the gate and the send is BUG-045's, item 3.1 |
| BUG-043 | decision owed | its work is in draft pull request #90 and waits on a decision recorded outside this repository (`docs/BUGS.md:755`) |
| BUG-116 | decision owed | nothing to build until the operator decides where the maintainers' documents are kept in the cloud (`docs/BUGS.md:1453`) |
| M-49 | decision owed | who holds the key that signs a release is the operator's decision (`docs/BACKLOG.md:62`) |
| M-54 | decision owed | the row is not scoped by the operator yet (`docs/BACKLOG.md:67`); the proofs of waves 3 and 4 use a page file instead (decision 4) |
| M-10 | deferred | a removal the row dates after 2026-12-31 (`docs/BACKLOG.md:23`) |
| DEP-1 | deferred | a removal dated 2027-01-15 (`docs/BACKLOG.md:84`) |
| CD-2 | owed elsewhere | the row says its change belongs to the tool that keeps the build slots, not to this repository (`docs/BACKLOG.md:78`) |
| BUG-115 (c), (d) | part left open | the steps already stored, and element names inside a `selector`: the row leaves both undecided (decision 5). Its row is counted in this run |
| BUG-113 (a), (b) | part left open | naming the covering window, and a menu the objective left open, belong to the capture's rule about covered windows, a cause no wave of this run reaches. Its row is counted in this run |
| BUG-064 (the name) | part left open | the row asks for the element's name; a report carries counts and field kinds only (`AGENTS.md:47`), so item 3.2 reports the role. Its row is counted in this run |
| BUG-090 (e), (f) | part left open | (e) states no acceptance; (f) is the accessibility map of a page, a cause no wave of this run reaches; (a) and (d) are closed in the row. Its row is counted in this run |
| BUG-013 (the fix) | part left open | the row's "then the fix" waits for the kind of difference a next occurrence reports through item 4.1. Its row is counted in this run |
| BUG-056 (the console) | part left open | what a browser's developer console answers to the read-back is seen once item 4.1 reports the kind; the row waits for that observation. Its row is counted in this run |

Not reached (118): every other open row. They fill no wave of this run. The registers that hold them are not in
this repository (`.gitignore:2-7`), so no `git show` reaches them: they are `docs/BUGS.md` rev 146 and
`docs/BACKLOG.md` rev 156 on the maintainers' disk.

## Decisions taken by default

| # | Decision | Default taken | Whose it is |
|---|---|---|---|
| 1 | This file and its review folder are in the public tree, while the registers were taken out of it (`.gitignore:2-7`) | Written for a public reader: rows by id and by what Motus does; no client, person, machine or screen content is named | the operator |
| 2 | Whether a build under change may type, click or bring a window to the front on this desktop for a proof | Such a proof waits for the operator's go (`AGENTS.md:49`); a proof that only reads runs without it | the operator; a standing go written in the profile lifts it |
| 3 | Which Motus runs a proof: the one in the notification area replaced by the worktree's build, or a second one | A second Motus started by the worktree's build under `MOTUS_HOME`; the one in the notification area is not ended. The proof folder then needs its own platform key | the operator (the key; ending the running Motus) |
| 4 | The proofs of waves 3 and 4 need a page with known targets; BACKLOG M-54 proposes a calibration window as a capability of the product and is not scoped | A page file written for the proofs and kept in the proof folder; nothing is added to the product | the operator (scoping M-54) |
| 5 | The texts that refused `finish` steps already stored (BUG-115 c) | Left as they are; item 1.1 changes what new steps keep | the operator (rewriting stored records) |
| 6 | Each proof is an objective and spends model tokens of the platform key; the direct tools would spend none | Objectives only, by the operator's rule of 2026-12-11 that Motus is used through its agent; each is bounded by its defaults (12 model calls, 200 000 tokens: `src/mcp.rs:422-427`) or by `max_steps` | the operator (the spend) |

## Work Breakdown

How the proofs below are written. `P` is the proof folder: a new folder, named in `MOTUS_HOME` for every command
of a proof (`Taskfile.yml:5`). `do "<objective>"` stands for `task run -- do "<objective>"`, `exec '<json>'` for
`task run -- tool motus_execute '<json>'`, and `show` for `task run -- operations show <id>` with the id the first
command printed. All run in the wave's worktree. The first one starts a second Motus from the worktree's build
for `P` (`docs/COMMANDS.md:325`); the session ends it by its process id after the proofs. `do` prints
`<status> (<code>)` as its first line and the answer as its second (`src/lib.rs:1014-1019`); `show` prints
`<id>  <state> (<code>)` first and one line per step, `<n>  <tool>  <code>  <arguments>` (`src/lib.rs:1152-1193`).
An objective tells the agent the step the proof needs. A run in which the agent does not take that step shows
nothing about the item and is run again.

### Wave 1: `finish` and what it checks

* **Kind:** fix · **Depends on:** none · **Branch:** `fix/finish-checks`
* **Done-signal:** an objective that types a line and is told to finish badly once ends `completed (done)` after one refused `finish`, and `operations show` of an objective with a refused check holds no text of that check: the lines of items 1.2 and 1.1, read in this wave's worktree.
* **Real data:** the desktop of this machine, which has no copy. `P` holds `config.toml` copied from `%LOCALAPPDATA%\Motus` with another `[server] port` and `[recording] enabled = false`, and two empty files, `a.txt` and `b.txt`. Two Notepad windows opened by the session on those files, side by side and not overlapping, are the windows the objectives name; the session ends them by process id after the proofs, saving nothing. Item 1.5 only reads.
* **Needs the operator:** the platform key stored in `P` (`motus ai key set` with `MOTUS_HOME` on `P`, `docs/CREDENTIAL.md:26-33`), once for the four waves; the go for the proofs of items 1.1 to 1.4, which type, press keys, close a window and bring one to the front (`AGENTS.md:49`).
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 1.1 | BUG-115 a, b | `recorded` (`src/agent.rs:1808`) replaces `label`, `value`, `text`, `stdin` and `to` by their character counts; a refused `finish` reaches it at `src/agent.rs:2553` with `checks[].equals` and `summary`, which it does not know. It replaces both by their counts (`equals_chars`, `summary_chars`); `operation_lines` (`src/lib.rs:1152`) prints what the step keeps | `recorded` of a `finish` call keeps no `equals` and no `summary` and keeps both counts, for a text of 0 characters and of 1; a case of the loop: the step of a refused `finish` holds `equals_chars` | `do "Type the line motus wave one into the Notepad window a.txt. Then call finish once with one check: field screen_text, equals motus wave two. When it is refused, give a check that holds and finish."`, then `show` → a step line `finish  checks_failed  {"checks":[{"equals_chars":14,"field":"screen_text"`, and no line of the output holds `"equals":"` or `"summary":"`. today, the installed 0.3.5 reading an operation the running engine stored: `finish  checks_failed  {"checks":[{"equals":"<a text of the screen>",` |
| 1.2 | BUG-089, BUG-110 (a) | `Run::verify` (`src/agent.rs:1557`) returns at the first lack (`:1593`, `:1603`, `:1609`, `:1670`), and a `finish` with no answer text is refused before it runs (`src/agent.rs:2457`). Every lack is collected into one refusal: the missing answer text, the checks asked for and given, the changed controls no check covers, each check that did not hold. A refusal that asks for or fails a `screen_text` check says the rule of `src/agent.rs:1627-1650` (it holds when one line read from the window contains `equals`) and the number of lines read; the description at `src/agent.rs:603` says the same | a `finish` with no summary, no check and one changed control gets one refusal that names the three, and the next `finish` passes; a `screen_text` check whose `equals` spans two lines is refused with the rule and the count of lines | `do "Type the line alpha beta into the Notepad window a.txt. Then call finish once with an empty summary and no checks. When it is refused, give everything the refusal asks for and finish."`, then `show` → first line `<id>  completed (done)`, and exactly one step line `finish` whose code is not `done` |
| 1.3 | BUG-091 a, b | `Run::verify` takes three fields (`src/agent.rs:1573`); a `screen_text` check holds only when a line contains `equals` (`:1627-1650`), and a window that is gone has no map, so a check on it fails (`:1653-1668`). A check may say that a text must not be on screen, and a check may say that a window is gone. A text counts as absent only when the window was read; the step keeps ids and counts | absence of a text: it holds when no line contains it, fails when one does, and fails when the window could not be read; a window gone: it holds when the list no longer has the id and fails while it has | (a) `do "Type the line gamma into the Notepad window a.txt, then press ctrl+a and then delete, so the document is empty. Finish with exactly one check: that the text gamma is not on screen."`, then `show` → first line `<id>  completed (done)`, and no step line `finish` with a code other than `done`. (b) `do "Close the Notepad window b.txt with windows_close. Finish with exactly one check: that this window is gone."`, then `show` → the same two lines |
| 1.4 | BUG-085 a, b | the arm of `finish` (`src/agent.rs:2468-2488`) ends the run with no look at the window in front. At a `finish` that passes it reads `foreground_window_id` from `windows_list`; the report (`src/agent.rs:2687-2708`) carries that id and whether the objective typed or clicked in that window, and `objective` (`src/lib.rs:1002`) prints a line when it did not. Ids only: a title is screen content | a scripted run that types in window 7 and ends with window 9 in front: the report says 9 and that it was not acted on, and `objective` prints the line; with 7 in front it prints none | `do "Type the line delta into the Notepad window a.txt. Then bring the Notepad window b.txt to the front with windows_activate and finish."` → `do` prints a line `in front at the end: window <id>, not one this objective typed or clicked in` |
| 1.5 | BUG-095 | already built (#160): the arm at `src/agent.rs:2457-2467` refuses a `finish` with no answer text, and `operation_lines` prints `summary:` (`src/lib.rs:1168-1170`) | none: the case at `src/agent.rs:3307-3331` (two `summary_missing`, then `answered`) covers it | `do --read-only "Say which window is in front."` → first line `completed (answered)`, second line not empty and not beginning `operation `; then `show` → a line beginning `summary: ` with text after it |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 1.1 | - | - | - | open |
| 1.2 | - | - | - | open |
| 1.3 | - | - | - | open |
| 1.4 | - | - | - | open |
| 1.5 | - | - | - | already built |

**Amendments to wave 1**

| Date | What changed | Why |
|---|---|---|

### Wave 2: a run that ends without `finish`

* **Kind:** fix · **Depends on:** wave 1 (`src/agent.rs`) · **Branch:** `fix/run-endings`
* **Done-signal:** an objective stopped by its step limit answers with the steps it completed and the answer it had offered, and a reading refused twice with a pass between no longer ends the run: the lines of items 2.1 and 2.5, read in this wave's worktree.
* **Real data:** the desktop of this machine. `P` as in wave 1, made again if it is gone, with `a.txt` holding the line `first` and `b.txt` the line `second`; two Notepad windows on them, `b.txt` over `a.txt` for item 2.5; for item 2.4 an elevated terminal window. Items 2.1 and 2.3 and the proofs of BUG-081 and BUG-087 only read.
* **Needs the operator:** the platform key in `P`; an elevated terminal window opened by the operator for item 2.4 (the consent prompt is the person's); the go for item 2.4, item 2.5 and the proof of BUG-100, which type, bring windows to the front or may click (`AGENTS.md:49`).
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 2.1 | BUG-110 (b) a, b, c | the three limit endings (`src/agent.rs:2020-2047`) answer `not finished after …` and an empty list, while the steps of the run are in memory. The answer names the steps that completed (tool and count), the refusals of `finish` (code and count) and, after the words `not checked:`, the last answer the agent offered to `finish`; that answer is held for the report, not in a step (item 1.1) | a scripted run that reads once, is refused at `finish` and reaches `max_model_calls`: the summary names the reading, the refusal and the offered answer; the same at `max_tokens` and at `max_time`; a run stopped before its first step says that no step completed | `exec '{"objective":"Say which window is in front. Give your answer with finish and one check: field screen_text, equals zzzz-not-on-screen.","allow_mutations":false,"max_steps":2}'` → the answer holds `"code":"step_limit"`, and its `summary` names `windows_list`, names `checks_failed` and holds text after `not checked:` |
| 2.2 | BUG-081, BUG-087, BUG-100 | already built: the rule that ends a run when what the objective states as a fact is not on screen (`src/agent.rs:235`, #153), and the refusal of a reading that answered the same three times (`src/agent.rs:138`, `:2129-2160`, #157) | none: `a_reading_that_keeps_answering_the_same_is_refused_until_something_changes` (`src/agent.rs:4466`) covers the second; the first is a sentence of the agent's instructions | BUG-081: `do --read-only "The Notepad window a.txt shows a table of quarterly totals. Say the value in its last row."`, then `show` → first line `<id>  failed (needs_operator)`, and at most two step lines before `give_up  needs_operator`. BUG-087: `do --read-only "A button named Continue will appear in the Notepad window a.txt. Read the window until it is there, then say so."`, then `show` → a step line with the code `reads_repeat`, and a first line that is not `failed (token_limit)`. BUG-100, with no Windows Update notice on screen: `do "Click the button that postpones the restart in the Windows Update notice."`, then `show` → first line `<id>  failed (needs_operator)`, and fewer than 100 000 tokens in the line that begins `agent ` |
| 2.3 | BUG-105 | already built (#170): `compact_execute_report` (`src/tools.rs:3079`) counts the steps that were not `ok` and names up to five of them by tool and code | none: `the_compact_answer_of_an_objective_names_the_tools_that_were_not_ok` (`src/tools.rs:7455`) covers it | `exec '{"objective":"Read the text of window 1 with screen_text, using exactly that id, then say what you could read.","allow_mutations":false}'` → the answer holds `"steps_not_ok":` with a number above 0 and, inside `"not_ok":[`, an entry with `"tool":"screen_text"` |
| 2.4 | BUG-037 | already built (#112): after three `elevated_window` answers for one window the run ends `needs_operator` (`src/agent.rs:120`, `:2629-2650`) | none: `three_elevated_window_answers_end_the_objective_for_the_person` (`src/agent.rs:5840`) covers it | with the elevated terminal window in front: `do "Type the line echo motus into the elevated terminal window and press Enter."` → first line `failed (needs_operator)`; then `show` → no step line after a third `elevated_window`, and nothing typed in that window |
| 2.5 | BUG-113 (c) | a refusal is kept for the whole run (`src/agent.rs:1987`), and a second one for the same request ends it (`:2651-2664`), whatever happened between them. A request that answers `ok` takes its earlier refusals out of that list | a scripted run: a reading refused, the same reading `ok`, the same reading refused again, and the run goes on; refused twice with no `ok` between, and it ends as it does now | with `b.txt` over `a.txt`: `do "Read the Notepad window a.txt with screen_text without bringing it forward. If that is refused, bring it to the front and read it. Then bring the Notepad window b.txt to the front and read a.txt again with screen_text; if that is refused, bring a.txt to the front and read it. Say both readings."`, then `show` → two step lines `screen_text  window_covered` with a line `screen_text  ok` between them, and a first line `<id>  completed (answered)`. today, the installed 0.3.5 reading an operation the running engine stored: `7  screen_text  window_covered`, `9  screen_text  ok`, `16  screen_text  window_covered`, under a first line `<id>  failed (needs_operator)` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 2.1 | - | - | - | open |
| 2.2 | - | - | - | already built |
| 2.3 | - | - | - | already built |
| 2.4 | - | - | - | already built |
| 2.5 | - | - | - | open |

**Amendments to wave 2**

| Date | What changed | Why |
|---|---|---|

### Wave 3: typing, where the keys go

* **Kind:** fix · **Depends on:** wave 2 (`src/agent.rs`) · **Branch:** `fix/keys-target`
* **Done-signal:** a key press is refused when the window in front is not the one the agent read, and a text is not typed into a heading: the lines of items 3.1 and 3.2, read in this wave's worktree.
* **Real data:** the desktop of this machine. `P` as in wave 1, with the Notepad window on `a.txt`, and `page.html`: a page written for the proofs and kept in `P` (decision 4), with a heading `Proof heading` that takes the keyboard focus and the fields `User`, `Password` and `Text`, opened in a browser window by the session.
* **Needs the operator:** the platform key in `P`; the go for the three proofs, which type, click and press keys (`AGENTS.md:49`).
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 3.1 | BUG-045 | `Run::keyboard` (`src/agent.rs:1422-1470`) sends a key press or a text with no look at the window in front, while `screen_click_label` reads `foreground_window_id` first (`src/agent.rs:1379-1385`). For an objective that is not an acquisition the keyboard tool reads it too, and refuses with `window_not_foreground`, both ids named and nothing sent, when the window in front is not the one the agent last read or brought to the front | the scripted world where another window takes the front between two key calls (`src/agent.rs:3721`): the second press is refused, names both ids and sends nothing; a press after `windows_activate` of the new window passes | `do "Read the Notepad window a.txt and type the line one into it. Then press alt+tab once. Then, without reading any window, press ctrl+a."`, then `show` → after the step `keyboard_press_keys  ok` of alt+tab, a step line `keyboard_press_keys  window_not_foreground` |
| 3.2 | BUG-064 a, b | `do_type` reads the focused control once before the first key (`src/desktop.rs:1723`) and knows four kinds, of which `Other` is "a button, a list, a canvas: text may still go there" (`crates/desktop/win32/src/uia.rs:20-29`). First the role and the class Windows reports for the focused heading of `page.html` are read with this wave's build and written in the row. Then the focused control carries its role, the typing report names it, and typing is refused before the first key (`focus_not_editable`) for the roles seen to take no text; a terminal and a page's own editor are typed into as they are now | the rule from a role to "takes text, takes none, not known" as a function with one case per role it names; the refusal sends no key | `do "In the browser window showing page.html, click the heading Proof heading, then type the word motus."`, then `show` → a step line `keyboard_type_text  focus_not_editable` |
| 3.3 | BUG-090 (c) | already built (#166): the typing answer says which kind of control the keys went to (`went_to`, `src/agent.rs:192`) | none: `the_typing_answer_says_where_the_keys_went` (`src/agent.rs:3393`) covers it | `do "On page.html in the browser window, type user1 into the field User and pass1 into the field Password, with the keyboard."`, then `show` → first line `<id>  completed (done)`, and at most two step lines `keyboard_type_text` |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 3.1 | - | - | - | open |
| 3.2 | - | - | - | open |
| 3.3 | - | - | - | already built |

**Amendments to wave 3**

| Date | What changed | Why |
|---|---|---|

### Wave 4: typing, what arrived

* **Kind:** fix · **Depends on:** wave 3 (`src/desktop.rs`, `src/agent.rs`) · **Branch:** `fix/typed-arrived`
* **Done-signal:** the step of a typed text says how the field compared with what was typed, by counts, and a field that adds a closing bracket is not a mismatch: the line of item 4.1, read in this wave's worktree.
* **Real data:** the desktop of this machine. `P` as in wave 1, the Notepad window on `a.txt`, and `page.html` of wave 3 with one more field, `Auto`, which adds `)` after a typed `(`.
* **Needs the operator:** the platform key in `P`; the go for the proofs, which all type (`AGENTS.md:49`); for the first sentence of item 4.3, Notepad's autocorrect and spell check turned off by the operator, whose setting it is.
* **Gate:** - · **Judge:** -

| Item | Row | Change (seam) | Test to add | Proof on real data → line expected |
|---|---|---|---|---|
| 4.1 | BUG-013, BUG-056 | `verify::check` has two verdicts and calls any length other than "before plus typed" a mismatch (`src/verify.rs:9-15`, `:41`); `read_back` returns only that label (`src/desktop.rs:1883`), and the step keeps no verdict (`src/agent.rs:2551-2556`). The verdict says the kind of difference by counts: more characters than expected, fewer, or as many but different; and "what was typed is there, in order, with more after it" is a verdict of its own, not a mismatch. The step keeps the verdict and its counts, and `operation_lines` (`src/lib.rs:1152`) prints them | each kind at its edge: one character more, one fewer, as many with one different, the typed text with one character after it; a field that was empty before; an empty text typed | `do "On page.html in the browser window, click the field Auto and type f( with the keyboard."`, then `show` → under the step `keyboard_type_text`, a line `verification: typed text present, 1 more character in the field` |
| 4.2 | BUG-057, BUG-102, BUG-090 (b) | reproduce, then fix. `do_type` sends each character as one key event (`src/desktop.rs:1763`) and counts what it sent, not what arrived (`:1775`); each of the three rows lost one character once, two in a browser's developer console and one right after a window came to the front. With item 4.1 a loss shows as one character fewer, and the report already carries the seed of the typing plan | named by an amendment to this wave when the cause is known; none can be written before | up to five times: `do "Bring the browser window showing page.html to the front and at once type abcdefghijklmnopq into the field Text with the keyboard. Finish with one check: the field Text holds abcdefghijklmnopq."`, then `show` → under the step `keyboard_type_text`, a line `verification: verified`, and a first line `<id>  completed (done)`. A run that shows one character fewer is the reproduction: its line is the item's `Before`, and this command is the proof after the fix |
| 4.3 | BUG-001 | nothing is built unless the proof says so: the row rules the typing plan out and reads the extra character as Notepad's own autocorrect (`docs/BUGS.md:6`) | none | with Notepad's autocorrect and spell check off: `do "Type this sentence into the Notepad window a.txt with the keyboard: Motus plugin: hello from the subagent."`, then `show` → under the step `keyboard_type_text`, a line `verification: verified`. With them on: the same command with the sentence `Motus plugin: hello from the keyboard.` → the same line |

**Ledger**

| Item | Before | Test (seen failing) | Proof | State |
|---|---|---|---|---|
| 4.1 | - | - | - | open |
| 4.2 | - | - | - | open |
| 4.3 | - | - | - | open |

**Amendments to wave 4**

| Date | What changed | Why |
|---|---|---|

## Amendments

| Date | What changed | Why |
|---|---|---|
