# Goldfish Annotated Review Report

Status: resolved

**Target:** `docs/waves/2026-12-12-endings-typing.md` (full file), draft at 9f1d551; findings in
`zoom_out_report.md` (Z1 to Z21 from `egm-zoom-out`, I1 to I8 from `egm-inventive-catalyst`).

Every claim a reader made about the code was read at the line it cites before it was classed. Every PROPOSE FIX
below is applied in the resolved file. The resolve skill's approval gate was answered by the operator's standing
rule that only destructive acts are asked first; editing a draft is not one.

## Prioritized Findings & AI Suggestions

### [I1, Z1] `egm-inventive-catalyst`, `egm-zoom-out`: Major. Proofs whose line can appear without the change
* **Affected Scope:** Work Breakdown opening; items 1.2, 1.3 (a), 1.5, 3.3; the BUG-087 proof
* **Discrepancy Description:** void runs judged after the fact and without a bound; lines that a build without the change can print (`src/agent.rs:2457-2467`, `:1652-1665`, `:2482-2483`; `src/lib.rs:1015-1018`).
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at the cited lines: an empty `text` check holds on an emptied control, and a passing `finish` keeps no arguments.
* ***Proposed Edit:*** the Work Breakdown opening now defines a precondition line and a mechanism line per proof, the void run (no precondition line, or an overlap with the other engine) and a bound of three void runs. 1.2's mechanism line is the `why:` line `lacks: summary_missing, checks_failed`; 1.3's is a passing `finish` that keeps `"absent":true`, which the base cannot print. Item 1.5 is merged into 1.2, which forces the empty summary. Item 3.3 is removed, and BUG-090 (c) is listed as a part left open. BUG-087 now expects `needs_operator` or `answered`, never a limit.

### [I2] `egm-inventive-catalyst`: Major. Item 2.5 would undo BUG-087's guard
* **Affected Scope:** item 2.5
* **Discrepancy Description:** `reads_repeat` alternates with `ok` on purpose (`src/agent.rs:2527-2532`); clearing a refusal on `ok` would let a window that does not change run to a limit.
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `:2527-2532` and `:2651-2664`; the existing test checks codes only (`:4588-4592`).
* ***Proposed Edit:*** 2.5 clears only refusals that report a window's state (`window_covered`, `window_not_foreground`, `focus_moved`); a loop guard and every other code are never cleared. The test "`reads_repeat`, `ok` with the same answer, `reads_repeat` ends the run as today" was added.

### [I3] `egm-inventive-catalyst`: Major. An absence taken at face value
* **Affected Scope:** item 1.3
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** the row's own case is "it was there, now it is gone" (`docs/BUGS.md:1211`).
* ***Proposed Edit:*** an absence must be anchored to a presence seen earlier in the same objective. A reading with no lines counts as not read. An absence check covers no changed control. A never-seen absence is refused with `absent_unseen`, and a read-only proof was added for it.

### [I4, Z8, Z4] `egm-inventive-catalyst`, `egm-zoom-out`: Major. Where keys go is checked apart from the send
* **Affected Scope:** items 3.1 and 1.4
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/desktop.rs:241-251` (the engine reads each act's target window), `:1454-1492` (`do_keys` has no front check), `:1840-1853` (`front_moved` lets a dialog of the same program through), and `src/tools.rs:3101-3116` (the compact answer builds a fixed set of keys).
* ***Proposed Edit:***
  * **Item 1.4:** the input acts' reports carry the `window_id` the engine already reads. `compact_execute_report` is named as a seam. `objective`'s lines are tested through a function of the answer.
  * **Item 3.1:** the keyboard tools take an optional expected `window`, and `do_keys` compares at the first key with `front_moved`'s rule. A front changed by the objective's own key passes. Wave 3 now names its dependency on item 1.4.
  * **Item 1.4's part (b):** it stays, marked as derived from the row.

### [I5, Z6, Z20] `egm-inventive-catalyst`, `egm-zoom-out`: Major. Item 4.2 mixes causes and cannot tell a fix from luck
* **Affected Scope:** items 4.2 and 4.3
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/agent.rs:160-162` and `:1455-1457`: a line of more than 80 characters is pasted. BUG-057 and BUG-102 happened in a browser's developer console.
* ***Proposed Edit:***
  * **Item 4.2:** narrowed to BUG-090 (b). BUG-057 and BUG-102 go to "not reached" with the reason.
  * **Its witness:** the page's own count of what it received. Its passing check is a `text` check on the field, not OCR.
  * **Its after-proof:** five runs out of five. With no loss in five runs at `Before`, the item is `waiting`.
  * **Item 4.3:** gains the positive control (autocorrect on first). Z20's point that the row is already answered by `mismatch` is DECLINED: the row's own "Next" asks for these runs to close it.

### [I6, Z7] `egm-inventive-catalyst`, `egm-zoom-out`: Major. Item 1.1 is a deny-list
* **Affected Scope:** item 1.1, decision 5
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/agent.rs:1808-1833`: the `question` of `screen_ask`, the `objective` of `agent_run` and the `args` of `command_run` pass as written.
* ***Proposed Edit:***
  * **The change:** an allowlist at any depth, applied also where stored steps are printed (`operation_lines`, the step list of `motus_operation`).
  * **The proof:** it reads a stored operation of this machine read-only, so its line differs before and after with no model involved.
  * **Decision 5:** stored texts are no longer printed, and the stored bytes stay the operator's call.
  * **Element names inside a `selector`:** (d) stays undecided.

### [Z2] `egm-zoom-out`: Major. BUG-105 and BUG-090 read as more closed than their text
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:***
  * **BUG-105:** its first expectation is a part left open, with BUG-117.
  * **BUG-090:** the line now says (a), (c) and (d) are unproven, and that missions do not carry (d) (`docs/BUGS.md:1209`).

### [Z3] `egm-zoom-out`: Major. Item 2.1 rebuilds what the answer already carries
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/tools.rs:3079-3116`: `not_ok`, `steps_not_ok` and `numbers` are in the answer of every ending.
* ***Proposed Edit:*** 2.1 keeps only the offered answer after `not checked: `, and has `objective` print `not_ok`.

### [Z5, I8] `egm-zoom-out`, `egm-inventive-catalyst`: Major. Two engines on one desktop, keys before the guard, the VM
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/control.rs:34-41` and `src/coordination.rs:215-221`.
* ***Proposed Edit:***
  * **Decision 3:** names both risks. A run that overlaps an operation of the other engine is void.
  * **Read-only proofs:** items 1.1 and 1.2 are proven read-only.
  * **No unguarded keys in wave 1:** no wave 1 proof presses keys. 1.3 (a) types (guarded at every key) and presses a button of the page.
  * **Decision 7:** the VM is added.
  * **I8's alt+tab target:** moot. 3.1's proof now brings a window of another program (Notepad, started 15 s after its command) to the front between two acts of the objective.

### [Z9] `egm-zoom-out`: Major. Item 3.2 rebuilds a role map
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `crates/desktop/win32/src/uia.rs:159-201` (`kind_name`) and `:65-70`.
* ***Proposed Edit:*** 3.2 carries `kind_name`, observes the heading, a terminal and a developer console with `windows_inspect` first, and stops at the report if the roles collide.

### [Z10] `egm-zoom-out`: Major. BUG-100 is not built and its proof acts on a real notice
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/agent.rs:235-237`: a request to reach something is excluded from the rule.
* ***Proposed Edit:*** BUG-100 was removed from item 2.2 and is "not reached", with the reason.

### [Z11] `egm-zoom-out`: Major. Lines the commands cannot print as written
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `src/lib.rs:1186-1192` (the tool name is padded to 22 columns) and `crates/cli/src/tool.rs:141-151`, `:355` (indented JSON).
* ***Proposed Edit:***
  * **Printed forms:** the Work Breakdown now states the printed forms and reads "a step line `<tool> <code>`" whatever the padding.
  * **`exec` lines:** they use `"key": value`.
  * **The token comparison:** removed.
  * **Item 2.4:** it expects at most three `elevated_window` lines, and "nothing typed" was removed.

### [Z12] `egm-zoom-out`: Nit. Item 1.2 leaves out the output contract and does not name its code
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:*** `output_contract` is one of the collected lacks. The code is the first lack in a fixed order, which keeps the codes `learning` keys on (`src/learning.rs:23-25`).

### [Z13] `egm-zoom-out`: Nit. The key file can be copied
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:*** decision 3 names both ways to put the key in `P`. Handling the sealed file stays the operator's call.

### [Z14] `egm-zoom-out`: Nit. BUG-056's verdict comes before its observation
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:*** 4.1 builds only BUG-013's counts. BUG-056 goes to "not reached", waiting for what 4.1 reports.

### [Z15, Z16, Z17] `egm-zoom-out`: Nit. Proof setup
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:***
  * **Z15:** the proofs use one page committed at `tests/pages/waves.html`, on the hand tests' pattern (`src/hand.rs:1005-1015`).
  * **Z16:** the page windows replace the two Notepad windows; Notepad remains only for 4.3, with one window.
  * **Z17:** passing checks are `text` checks or absences anchored to a reading.

### [Z18] `egm-zoom-out`: Nit. Reasons that do not match BUG-043 and BUG-113 (b)
* ***AI Suggestion:*** PROPOSE FIX
* ***Justification:*** read at `docs/BUGS.md:755-766`: the row names no pull request and no outside decision.
* ***Proposed Edit:***
  * **BUG-043:** moved from "decision owed" to "not reached".
  * **BUG-113 (b):** its reason now says it is about the state a run ends in.
  * **The counts:** excluded 12 → 11; not reached 118 → 123.

### [Z19] `egm-zoom-out`: Nit. BUG-101 fits item 2.2
* ***AI Suggestion:*** DECLINE
* ***Justification:*** its proof needs a run that reads by picture (`screen_ask`), which no objective here asks for. It is named under "not reached".

### [Z21] `egm-zoom-out`: Nit. Citation slips
* ***AI Suggestion:*** PROPOSE FIX
* ***Proposed Edit:*** `Taskfile.yml:49` is quoted with `-j{{.JOBS}}`, and the description of `finish` is cited at `src/agent.rs:604-613`.

### [I7] `egm-inventive-catalyst`: Nit. Keep the last model call for `finish` or `give_up`
* ***AI Suggestion:*** DECLINE
* ***Justification:*** it changes the agent's behaviour beyond what BUG-110 asks for. Item 2.1 gives the caller the offered answer in every limit ending.

## Counts

* PROPOSE FIX: 17 groups.
* DECLINE: 3 (Z19, Z20, I7).
* CONTEST: 0. ESCALATE: 0.

The resolved file has four waves, 13 items and 16 rows: 16 + 0 + 11 + 123 = 150.

## Codex


Codex `codex exec -s read-only` with the "Plan" prompt of `judge.md`, on the resolved file at cf4f965.

* **First run:** inconclusive. Codex's file read was cut short, and it looked for a `docs/ROADMAP.md` this repository
  does not have, so it judged nothing (exit 0).
* **Second run:** the same prompt, plus the sentence that the repository has no roadmap and that the file is read
  in line ranges. Its answer is `codex_plan.md`: seven findings and a `CLEAN:` line on the row citations.

| Codex finding | Answer |
|---|---|
| [PROOF] 1.4: the proof shows only `do` output, not the compact answer | Answered, not changed. `motus do` prints from the compact answer: `objective` calls `motus_execute` through `engine_call` (`src/lib.rs:1012`), and `motus_execute_for_mcp` returns `compact_execute_report` (`src/tools.rs:3067-3073`). So the `do` line can exist only if the compact answer carries the field. The "with and without" cases are the test's, not the proof's |
| [PROOF] 2.1 and [ACCEPTANCE] 2.1: only `step_limit` is proven; BUG-110 names `token_limit` | Applied. A second command with `"max_tokens":1000` (the least allowed, `src/mcp.rs:427`) expects `"code": "token_limit",` and `not checked: `. The time limit is covered by the test only |
| [PROOF] 2.5: the sequence cannot give two `window_covered` refusals with an `ok` between them | Contested. The objective asks for four readings: `a` while covered (refused), `a` brought forward (`ok`), `b` brought forward, then `a` read again with the same request (refused a second time). That is two refusals of one request with an `ok` between them; at the base the second one ends the run (`src/agent.rs:2651-2664`). Listed for the operator: Codex reads one refusal, this file reads two |
| [PROOF] 3.1: `Open later` opens a window of the same program, which `front_moved` lets through | Applied. The proof now brings forward a window of another program: Notepad, started by the session 15 s after its command, between the `windows_activate` step and the key press. Its precondition line is the Notepad process's start time between the two steps |
| [ACCEPTANCE] 3.2: BUG-064 asks for the name too | Answered, not changed. The name is listed as a part left open under "Not in this run", because a report carries counts and field kinds only (`AGENTS.md:47`) |
| [MISSING] counts: 94 and 53 not established from the cited excerpts | Answered, not changed. The counts come from the readings stated in the header line (`Register reading`), at rev 145 and rev 156. Codex did not recount them, so they are listed as not checked by Codex in the pull request |

Codex left no finding marked CRITICAL.
