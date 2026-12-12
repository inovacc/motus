# Waves of 2026-12-12: how an objective ends, and where typed keys go

* **Author:** the maintainers of inovacc/motus (written by an AI session from the registers; no interview)
* **Date:** 2026-12-12

## Overview

Since 2026-12-11 Motus is used in one way: a caller gives its agent an objective (`motus do`, or the MCP tool
`motus_execute`) and the agent reads, clicks and types. The caller sees only how the objective ended and what
`motus operations show` keeps of its steps.

The registers held 147 open rows at `main` f4a99de: 94 defects, 53 backlog rows, no GitHub issue. Three more were
filed while this file was written. This run takes the two largest causes among the defects and writes four waves:

1. **How an objective ends** (ten rows at the base, one filed in this run, one part added to a row): `finish` and
   what it checks, the endings by a limit, and the rules that end a run early. BUG-037, 081, 085, 087, 089, 091,
   095, 100, 105, 110; BUG-115; BUG-113 (c). Waves 1 and 2.
2. **The type action** (nine rows at the base): which window and which control the keys go to, and what the
   read-back says arrived. BUG-001, 013, 040, 045, 056, 057, 064, 090, 102. Waves 3 and 4.

Sixteen items. Ten change code, one of them only once its defect is reproduced. Six only owe a proof: the register
says "fixed" and also "unproven", so the
work left is to run the case and quote the line.

## Analysis

**How the rows were read.** The two registers are working documents of the maintainers and are not in the public
tree (`.gitignore:2-7`). They were read from the maintainers' checkout. A row counts as closed when it says fixed,
closed or not a defect and names nothing still owed; as built with its proof owed when it says fixed and also
`unproven`, `not released`, `not run` or `awaiting the operator's verdict`; as open otherwise.

**How the causes were counted.** A cause is one function or one module that several rows point at, read before the
rows were grouped.

- *How an objective ends* is in `src/agent.rs`: `Run::verify` (line 1557), the three limits (2020 to 2047), the
  arms of `finish` and `give_up` (2448 to 2494), and the endings after repeated refusals (2619 to 2664). Ten rows.
- *The type action* is `Desktop::do_type` and `read_back` in `src/desktop.rs` (1719, 1883), the comparison in
  `src/verify.rs`, and the agent's keyboard tool `Run::keyboard` in `src/agent.rs` (1422). Nine rows.
- A family that looks larger, the fourteen rows about elements of a page in a browser, is three causes: acting on
  an element of a page (six rows), reading a page (three), the browse mode and the choice of agent (five). None
  reaches nine.
- The capture and its rule about covered windows has seven rows, the window list and activation six.

The larger cause goes first, so the endings come before typing. That order also puts first the rows that cost
money: four of them describe runs that spent their whole budget of 200 000 tokens before ending (BUG-081, 087,
100, 110).

**A defect found on the product path while the rows were read.** `motus operations show` of a stored operation
prints, for a `finish` that was refused, the texts of its checks and its summary. A check's `equals` is the text a
field or the screen must hold. The repository's rule is that the step history keeps counts and field kinds, never
typed text or screen content. `recorded` (`src/agent.rs:1808`) strips `label`, `value`, `text`, `stdin` and `to`
and does not know `checks[].equals` or `summary`. It had no row; it is BUG-115 and it is the first item of wave 1.

**What the reading of the code showed about each change.**

- `Run::verify` returns at the first thing a `finish` lacks. A `finish` with no answer text is refused before
  `verify` runs at all (`src/agent.rs:2457`). So an answer that lacks two things is refused twice, which is
  BUG-089. The change is to collect every lack and refuse once.
- A `screen_text` check holds when one line read from the window contains `equals` (`src/agent.rs:1627-1650`).
  The tool's description says "equals the visible text to find" and "the exact text". A model that gives the
  whole text of the screen can never pass, and the refusal says only `matched: false`. That is the first half of
  BUG-110.
- Nothing lets a check say "this is gone" (`src/agent.rs:1573`: a field is `text`, `check` or `screen_text`), which
  is BUG-091.
- The three limit endings answer one fixed sentence with an empty list (`src/agent.rs:2020-2047`). The steps that
  completed are in memory at that point and are not used. That is the second half of BUG-110.
- A refusal is remembered for the whole run (`src/agent.rs:1987`, `2651-2664`). A stored operation shows a reading
  refused at step 7, answered at step 9 and refused again at step 16, where the run ended "twice for the same
  request". That became part (c) of BUG-113.
- The agent's keyboard tool sends keys with no look at the window in front (`src/agent.rs:1422-1470`); the label
  click two functions above it does look (`src/agent.rs:1379-1385`). That is the part BUG-045 leaves open.
- Motus knows four kinds of focused control: document, edit, combo box and "other" (`crates/desktop/win32/src/
  uia.rs:20-29`). "Other" covers a heading and a terminal alike, so it cannot refuse the first without refusing
  the second. That is BUG-064.
- The read-back has two verdicts (`src/verify.rs:9-15`). Any length other than "before plus typed" is `mismatch`
  (`src/verify.rs:41`), so an editor that adds a closing bracket, a lost character and a wrong field all read the
  same. That is BUG-013 and BUG-056. The verdict is also not kept in the step, so a caller cannot see it.

**Trade-offs.**

- *A proof depends on a model.* The only way a caller reaches these code paths is an objective, and what the
  model does with it varies. Each objective below tells the model the step to take (for example "call finish once
  with an empty summary and no checks"), so the line the proof expects follows from the code when the model
  obeys. A run where it does not obey proves nothing and is run again.
- *Every proof spends tokens.* An objective is bounded by its defaults (12 model calls, 200 000 tokens); the
  proofs that only need an ending set `max_steps` to 1 or 2.
- *The four waves form a chain.* Each one edits `src/agent.rs`, so no two can be delivered at the same time.
- *Six proof-only items build nothing.* They are in the waves because a row is not closed without a quoted
  proof, and the proofs need the same setup as the items beside them.
- *Lost characters may not reproduce.* BUG-057, BUG-102 and BUG-090 (b) each lost one character once. The item
  is "reproduce, then fix"; without a recorded occurrence it ends as waiting and the rows stay open.

## Goals vs. Non-Goals

* **In-Scope Goals:** one refusal of `finish` that names everything the answer lacks; a check that something is
  gone; the window in front named at the end; an ending by a limit that says what was done; a refusal that stops
  counting once the same request has passed; keys refused when the window in front is not the one the agent read;
  typing refused when the focused element takes no text; a read-back that says the kind of difference; the step
  history free of the texts of checks; the proofs owed by BUG-037, 081, 087, 095, 100, 105, 090 (c) and 001.
* **Out-of-Scope Non-Goals:** the cover rule of the capture (BUG-113 a and b, and five more rows); elements of a
  page (BUG-090 f and thirteen more rows); rewriting the steps already stored (BUG-115 c); a calibration window
  in the product (BACKLOG M-54); any backlog row; any release.

## Alternatives Weighed

- **Proofs through the direct tools** (`motus tool keyboard_type_text`): the same code runs with no model and the
  line is exact. Rejected by author: the operator's rule of 2026-12-11 is that Motus is used only through its
  agent, and a proof that no caller can reproduce in that mode proves less than it seems.
- **Proofs on the Motus in the notification area**, replaced by the worktree's build with `motus restart`:
  rejected by author: ending a program the session did not start is the operator's call. The proofs start a
  second Motus under `MOTUS_HOME`. The cost is that this folder needs its own platform key.
- **Refuse typing into any control Windows does not call a text field**, as BUG-064 words it: rejected by
  author: a terminal and a page's own editor are such controls and take text
  (`crates/desktop/win32/src/uia.rs:27`). The item first records what Windows reports for a focused heading and
  refuses only the roles seen to take no text.
- **Report the focused element's name**, as BUG-064 also asks: rejected by author: a report carries counts and
  field kinds only. The item reports the role.
- **One wave per row:** rejected by author: every wave edits the same file, so sixteen branches would wait on
  each other, and the gate takes about ten minutes each time.
- **A calibration window in the product for the proofs** (BACKLOG M-54): not taken: the operator has not scoped
  that row. The proofs of waves 3 and 4 use a page file kept in the proof folder.
- **Erase the texts already stored by refused `finish` steps:** not taken: rewriting stored records is the
  operator's call. Item 1.1 changes what new steps keep.

## Key Decisions & Staging for Next Steps

- Four waves, all of kind `fix`, in this order: `fix/finish-checks`, `fix/run-endings`, `fix/keys-target`,
  `fix/typed-arrived`. Each depends on the one before it.
- A proof is two commands run from the wave's worktree: `task run -- do "<objective>"` (or `task run -- tool
  motus_execute '<json>'`), then `task run -- operations show <id>`. Both run with `MOTUS_HOME` on a proof folder.
- A proof that types, clicks or brings a window to the front waits for the operator's go; the profile of the
  repository states no standing go.
- The DLV-1 profile of the repository was drafted on the same day into the agent file, which is also outside the
  public tree: the product path is an objective observed with `status`, `doctor` and `operations`; ship is a tag
  built by GitHub Actions and rollback is the file the installer keeps; the gate is `task check`, slow (about ten
  minutes); real data is the data folder, an isolated copy is a folder named in `MOTUS_HOME`; standing go: not
  stated.
- Six decisions were taken by default and are listed in the waves file for the operator.

## After the stage 5 review

The two readers' findings changed the plan. The waves file holds the result. `goldfish_review_report.md` lists every
finding with its class and the edit it caused.

- **Size:** 13 items and 16 rows, down from 16 and 20. BUG-056, BUG-057, BUG-100 and BUG-102 left the run, each
  with its reason under "Not reached". BUG-043 moved from "decision owed" to "not reached".
- **Each proof's lines:** each proof now names a precondition line (the agent took the asked step) and a mechanism
  line that the base cannot print. At most three void runs per proof.
- **Item 1.1:** an allowlist, also applied where stored steps are printed.
- **Item 1.3:** an absence counts only once the same objective saw the text present.
- **Items 1.4 and 3.1:** they reuse the window the engine already reads for each act, and keys are compared at the
  send.
- **Item 2.5:** clears only refusals that report a window's state, never a loop guard.
- **Item 4.2:** narrowed to one condition, with the test page as a witness.
- **The proofs' windows:** one test page committed in wave 1 replaces the two Notepad windows.
