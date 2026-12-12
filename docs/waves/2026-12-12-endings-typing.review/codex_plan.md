[PROOF] 1.4: The real-data proof shows only `motus do` output. It does not show the compact answer or the scripted report with and without `in_front_at_end` required by the test description (`docs/waves/2026-12-12-endings-typing.md:130`; `src/tools.rs:3101-3116`).

[PROOF] 2.1: The proof sets `max_steps:3`, so its mechanism is a `step_limit` ending. It does not exercise `time_limit` or `token_limit`, although the item describes all three (`docs/waves/2026-12-12-endings-typing.md:156`; `src/agent.rs:2020-2047`).

[PROOF] 2.5: The described sequence has one `screen_text window_covered` refusal, followed by activation and a successful read. It cannot produce the expected two covered refusals with an `ok` between them (`docs/waves/2026-12-12-endings-typing.md:160`).

[PROOF] 3.1: “Open later” creates another page window, so the proof changes the foreground within the same browser program. The item says that same-program dialogs pass, while the expected result is `window_not_foreground`; this proof does not establish the other-program case it describes (`docs/waves/2026-12-12-endings-typing.md:187`).

[ACCEPTANCE] 2.1: BUG-110 says a `token_limit` end loses the partial answer. The real-data proof forces `step_limit`, leaving that register acceptance unrepresented in the proof (`B:\platform\inovacc\motus\docs\BUGS.md:1377`; `docs/waves/2026-12-12-endings-typing.md:156`).

[ACCEPTANCE] 3.2: BUG-064 asks the report to name both the focused element’s role and name. The item covers role only and explicitly leaves the name out (`B:\platform\inovacc\motus\docs\BUGS.md:1000`; `docs/waves/2026-12-12-endings-typing.md:34,188`).

[MISSING] counts: The plan’s open-row arithmetic is not independently established by its cited excerpts: those excerpts do not support the stated totals of 94 open BUG rows and 53 open backlog rows. The external BUG register now has 115 rows, including BUG-115–117, and the backlog has 59 table rows; the plan counts the three branch-filed rows separately from the base totals (`B:\platform\inovacc\motus\docs\BUGS.md:1435-1465`; `B:\platform\inovacc\motus\docs\BACKLOG.md`; `docs/waves/2026-12-12-endings-typing.md:41-44`). I did not establish the open-row state totals from the registers’ reading rules, so whether 16 + 0 + 11 + 123 matches remains unresolved.

CLEAN: The named register rows and the agent-file boundary rule were read at the supplied external paths; the citations checked for BUG-001, BUG-013, BUG-037, BUG-045, BUG-064, BUG-081, BUG-085, BUG-087, BUG-089, BUG-090, BUG-091, BUG-095, BUG-105, BUG-110, BUG-111, BUG-112, BUG-113, BUG-115, BUG-116, and BUG-117 point to the corresponding row sections. No repository files were changed.