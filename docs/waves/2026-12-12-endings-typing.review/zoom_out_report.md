# Stage 5 review: zoom out and inventive catalyst

* **Target:** `docs/waves/2026-12-12-endings-typing.md` (full file), draft at 9f1d551
* **Readers:** `egm-zoom-out` (Skeptical Architect) and `egm-inventive-catalyst`, run at the same time, each with the
  model opus, read-only. Neither had this session's history. Each was given a reading list: the target,
  `concepts_brief.md`, the two registers, the repository's agent file, and the repository at the plan's commit.
* **Date:** 2026-12-12

This file restates the readers' findings in short form. Register text that names a client, a person, a machine or
screen content was left out. Line numbers are lines of the draft at 9f1d551. Code paths are relative to the
repository root.

## Zoom out (Skeptical Architect)

The context is sufficient. The counts add up: 94 + 53 + 0 = 147, 147 + 3 = 150, and 20 + 0 + 12 + 118 = 150. No row
is counted twice.

| # | Severity | Scope | Finding |
|---|---|---|---|
| Z1 | Major | 1.5, 3.3, 2.2 (BUG-087), 1.3 (a) | Some proofs pass on a build without the change. 1.5's read-only objective writes a summary unprompted (`src/lib.rs:1015-1018`). In 3.3, `went_to` is not kept in the step (`src/agent.rs:1459-1462`, `:2551-2556`). For BUG-087, "not `failed (token_limit)`" also holds at `step_limit`. In 1.3 (a), an empty `text` check holds on an emptied control (`src/agent.rs:1652-1662`), and a passing `finish` keeps no arguments (`:2482-2483`) |
| Z2 | Major | BUG-105, BUG-090 | Two rows are read as more closed than their text says. BUG-105's first expectation (refuse an id the last `windows_list` did not give) is not built: `window_ids` is only written (`src/agent.rs:2573-2582`). BUG-090 (a) and (d) are unproven, not closed |
| Z3 | Major | 2.1 | `not_ok`, `steps_not_ok` and `numbers.by_tool` are already in the answer of every ending (`src/tools.rs:3079-3116`). Only the offered answer is new. `objective` prints none of these (`src/lib.rs:1020-1028`) |
| Z4 | Major | 1.4 | Larger than its row. Key acts name no window, so 1.4 would need wave 3's front read. `compact_execute_report` builds a fixed set of keys (`src/tools.rs:3101-3116`). `objective` starts `motus mcp stdio` (`src/lib.rs:1070`), so a scripted run cannot test it |
| Z5 | Major | decisions 2 and 3, wave 1 | A second engine has its own control pipe (`src/control.rs:34-41`) and its own table of desktop turns (`src/coordination.rs:215-221`): the two engines take no turns between them, and the stop of the engine in the notification area does not reach it. 1.3 (a) sends ctrl+a and delete before the key guard of 3.1. 1.1 and 1.2 can be proven read-only. The test VM is not weighed as a channel |
| Z6 | Major | 4.2 | BUG-102's 150-character line is now pasted (`src/agent.rs:160-162`, `:1455-1457`). BUG-057 and BUG-102 happened in a browser's developer console; the proof types into a page field. Narrow 4.2 to BUG-090 (b) |
| Z7 | Major | 1.1 | A deny-list. The `question` of `screen_ask`, the `objective` of `agent_run` and the `args` of `command_run` still reach the step verbatim. Count every string not on a list of safe fields |
| Z8 | Major | 3.1 | The front check exists three times (`src/agent.rs:1379-1385`, `:1534-1544`; `src/desktop.rs:1736-1761`). 3.1 is stricter than `front_moved`, which lets a dialog of the same process through (`src/desktop.rs:1840-1853`). A check in the agent leaves the gap between the check and the send (BUG-040). Check at the first key in `do_keys` instead |
| Z9 | Major | 3.2 | `uia::kind_name` already maps every control type (`crates/desktop/win32/src/uia.rs:159-201`). `windows_inspect` reports kind and class today. Observe a terminal and a developer console as well as the heading |
| Z10 | Major | BUG-100 | The rule cited excludes a request to reach something (`src/agent.rs:235-237`). `reads_repeat` needs the same request (`:2124-2132`). The proof acts on the desktop and could postpone a real restart |
| Z11 | Major | proof cells | `motus tool` prints pretty JSON inside `{"tool","is_error","report"}` (`crates/cli/src/tool.rs:141-151`, `:355`). `show` pads the tool name to 22 columns (`src/lib.rs:1186-1192`). The `agent` line prints `<in> + <out> tokens`. 2.4's count is per window |
| Z12 | Nit | 1.2 | `output_contract` runs only after `verify` (`src/agent.rs:2472-2474`). The code of the single refusal is not named |
| Z13 | Nit | decision 3 | `ai_key.dpapi` opens in another folder for the same user on the same machine (`src/config.rs:492-493`) |
| Z14 | Nit | 4.1 | BUG-056's extra verdict comes before the observation the row waits for |
| Z15 | Nit | decision 4 | Reuse the hand tests' page pattern, which writes field values into the title (`src/hand.rs:1005-1015`) |
| Z16 | Nit | Notepad setup | Windows 11 Notepad may open a second file as a tab |
| Z17 | Nit | 1.1 to 1.3 | OCR of a just-typed line can misread (BUG-093). Steer passing checks to a `text` check |
| Z18 | Nit | BUG-043, BUG-113 (b) | Neither reason matches the row's text |
| Z19 | Nit | Not reached | BUG-101 shares the cause and is owed only a proof |
| Z20 | Nit | 4.3 | The row says the read-back is already right either way |
| Z21 | Nit | lines 54, 111 | `Taskfile.yml:49` has `-j{{.JOBS}}`; the description of `finish` is at `src/agent.rs:604-613`, not 603 |

Not checked by this reader: the class of each row at the base revision; draft pull request #90; which control
type a terminal's text area reports; the Notepad tab setting; the token cost per model call; no command was run.

## Inventive catalyst

Taken as bounds, not raised: proofs as objectives only; the operator's go (`AGENTS.md:49`); a second Motus under
`MOTUS_HOME`; the chain of waves forced by shared files; M-54 unscoped; element names out of reports.

| # | Severity | Scope | False compromise | Resolution proposed |
|---|---|---|---|---|
| I1 | Major | Work Breakdown, every proof | Model variance accepted as a law: void runs are judged after the fact, reruns have no bound, and the 1.2 and 1.3 (a) lines can occur at the base (`src/agent.rs:2457-2467`, `:1652-1665`) | Per proof: a precondition line (the asked step happened) and a mechanism line false at the base whatever the model does; a run is void only without its precondition line; a bound on void runs; keep their operation ids |
| I2 | Major | 2.5, 2.2 | `reads_repeat` alternates with `ok` on purpose (`src/agent.rs:2527-2532`). Under 2.5 the `ok` would clear the first refusal and a window that does not change would never end the run: BUG-087 comes back. The existing test checks codes only (`:4588-4592`) | Only refusals that report the world (`window_covered` and the like) are cleared by a later `ok`; loop guards never are. Add the test "`reads_repeat`, `ok`, `reads_repeat` still ends the run" |
| I3 | Major | 1.3 | An absence taken at face value: a text never on screen and an id never listed would pass, an OCR miss or an empty reading reads as absent, and an absence check could cover a changed control (`src/agent.rs:1583-1608`) | Anchor every absence to a presence seen earlier in the same run; a reading with no lines counts as not read; absence checks do not cover changed controls |
| I4 | Major | 3.1, 1.4 | The check and the send are separate; a fourth identity rule; documented key flows (ctrl+esc, win+tab) would be refused. 1.4 lacks "where the keys went" | The engine already reads the target window of each act (`target_window`, `src/desktop.rs:241-251`): return it in the keyboard report, compare at the send, and refuse only a front that changed without an act of this run. `Acquiring::out_of_scope` is the existing pattern (`src/acquisition.rs:1165-1190`) |
| I5 | Major | 4.2, 4.3 | The after-proof cannot tell a fix from luck; the command reaches one of three conditions; the only witness is Motus's read-back; 4.3 has no positive control | A page that logs what it received; build the suspected condition into it; N clean runs; for 4.3, run the original sentence with autocorrect on first |
| I6 | Major | 1.1 | A deny-list; the `detail` channel carries selectors; decision 5 framed as either/or | An allowlist at any depth, applied also where stored steps are printed (`src/lib.rs:1179-1195`, `motus_operation` detail), so stored texts stop being printed without rewriting the store |
| I7 | Nit | 2.1 | A limit is a hard stop | Before the last call, offer only `finish` and `give_up` |
| I8 | Nit | decision 3 | Two engines share the desktop with no turn between them | Read the operations of the engine in the notification area before and after each acting proof; make the alt+tab target a proof window |

Not checked by this reader: no command was run; whether Start and the task view are listed or inspectable;
Notepad's autocorrect setting; whether `operations list` shows other callers' running operations.
