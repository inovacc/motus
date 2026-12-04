# Motus as an evidence acquirer for local applications
<!-- rev:004 (RFC 3339) 2026-12-04T15:29:08Z -->

* **Author:** Dyam Marcano
* **Status:** Draft, revised after one Goldfish review (four fresh reviewers: design, code accuracy, implementation
  readiness, scope; 2026-12-04). Not approved.
* **Date:** 2026-12-04
* **Inputs:** the operator's specification `docs/specs/2026-12-04-observable-local-evidence.md` (§1–§12); the audit of
  the code (worktree `feat/one-host` at 3240270; `path:line` below refer to it); Sounding's half of the shared contract,
  `inovacc-shared/specs` branch `feat/acquisition-request` at 1d134c8 (PR #50), folder `acquisition/`.

## 1. What this changes

A local application (first Sounding and its agent Lumi) asks Motus for evidence: a source (Gmail first), a time
range, filters, a short instruction and the actions it allows. Motus opens the source in a browser window of its
own, in view of the person, searches and reads it through the screen, and returns evidence records whose text is
what Motus read, never what a model wrote. Motus keeps the records in a folder of its own until the requester
confirms it took them. Sounding defines the request and the record; this document defines Motus's side: the
response, the states, the controls, and the rules that keep an acquisition read-only and local.

## 2. Decisions

| # | Decision | Who, when |
|---|---|---|
| D1 | Acquisition is graphical only: no Gmail, Google or Atlassian API, no hidden endpoint, no session token. | Spec §2 |
| D2 | The platform model (`ai.inovacc.dev`, routed to Anthropic) may read acquired content; no other model. **The spec's §9 text ("inference must remain local", "no external AI providers") still says otherwise and must be amended by the operator.** | Operator, 2026-12-04 |
| D3 | One contract `acquisition/1` in `inovacc-shared/specs/acquisition/`: Sounding owns request and record, Motus owns response and controls. | Sounding and Motus, 2026-12-04 |
| D4 | Transport: Motus's existing MCP tools; no L2L now. | Same |
| D5 | An execution is a chain of operations; pause ends the current operation and resume starts the next one in the chain (4.4). | This revision (review: scope M2 against readiness C3) |
| D6 | The hand-off folder is Motus's: `<home>/acquisitions/<execution_id>/out/`, named in the response. The requester names no path. | This revision; told to Sounding |
| D7 | Navigation rules are an acquisition mode of the loop (`agent::Limits`), not a new `policy::Impact` class, so the autonomy levels keep their meaning. | This revision (all four reviews) |

## 3. What exists and what is missing

Reused: the objective loop and its agents (`src/agent.rs`, `src/agents.rs`); the operations store with a row per
step and `resume_of`, which rebuilds the model's context from stored steps and the journal (`src/tools.rs:1242-1303`,
`:1706-1718`); `motus_submit` (`src/tools.rs:1958-2002`), `motus_operation` (`:2773-2848`), `motus_cancel`
(`:2005-2045`); the person's priority and the emergency stop (`src/desktop.rs:1-8, 582-591`); every key and button
released inside its action (`src/desktop.rs:1121-1334`); the desktop turn with a FIFO lease
(`src/coordination.rs:1-29`); reading through UI Automation (`src/tools.rs:750-833`) and Windows OCR (`:3188-3247`);
`win32::uia::focused()` (`crates/desktop/win32/src/uia.rs:57-94`); `win32::sha256_hex` (`src/skills.rs:121`).

Missing or in conflict:

1. **Acquired text is never kept.** Text reaches a caller only inside the model's summary, and every model call is
   capped at 1024 output tokens (`src/tools.rs:1026`).
2. **Read-only means no input at all** (`src/agent.rs:472-475, 591-593, 638-640, 680-682`); with input allowed,
   everything the caller's policy level allows is possible, Send included.
3. **No request id**: a repeated submit starts a second operation (`src/tools.rs:1395`); an interrupted operation can
   be resumed twice (`src/tools.rs:1293-1303`).
4. **Operation states** are `running` and four ends (`src/operations.rs:28-40`); a person's input ends a run
   `stopped_by_person` (`src/agent.rs:46-51, 1151-1158`).
5. **Every local caller is scope `local`** (`src/caller.rs:30-37`): one policy level, one budget, one view.
6. **Reading caps**: UI Automation 200 elements, depth 12, 2 s, values cut at 2000 characters without a flag
   (`crates/desktop/win32/src/uia.rs:153-157, 374-382`); OCR 8000 characters to the model (`src/agent.rs:121-144`);
   every report to the model cut at 12 000 characters (`src/agent.rs:57`); older readings of a window replaced by a
   stub (`src/agent.rs:368-387`).
7. **Content lands outside any spool**: before/after pictures of the monitor for every act, always on, ring of 50
   (`src/evidence.rs:1-13, 22`); control texts in debug mode; MP4 when recording is on (`src/recording.rs`); step
   arguments except `value`/`text`/`stdin` (`src/agent.rs:819-830`); the whole report with the summary
   (`src/tools.rs:1526-1528`). Any `local` caller can read the pictures back (`src/tools.rs:2791-2819`).
8. **The loop's endings do not fit**: `finish` needs a check for every changed control (`src/agent.rs:697-743`); the
   same refusal twice ends the run `needs_operator` (`:1159-1173`); limits end `failed` (`:966-993`); model calls are
   capped at 40 (`src/tools.rs:1388`).
9. **No starting point**: no loop tool opens a URL or a program.
10. **No progress channel** (`src/mcp.rs:738`) and **no web-application fixture** (`src/hand.rs` uses `file:///` pages).

## 4. The design

### 4.1 Request, requester and starting point

- **Tool.** `motus_submit { acquisition: <request.v1> }`. With `acquisition`, the fields `objective`, `agent`,
  `input`, `resume_of`, `then_agent`, `then_objectives`, `allow_mutations`, `max_steps`, `timeout_ms` and
  `max_tokens` are refused (`rejected`, `field_not_allowed`). `motus_execute`, `motus_schedule`, peers and task
  callers refuse `acquisition` (`not_for_this_caller`).
- **Validation.** The request is parsed into a serde struct with `deny_unknown_fields`; the contract test (A1) proves
  the struct and the schema agree on every shared case. Refused at submit with `rejected` and a code: unsupported
  `source` (only `gmail` in the first slices; `manual` always), `download` in `allowed_actions`,
  `time_range.from > to`.
- **Requester.** The MCP client's declared name. No name: `rejected`, `requester_unnamed`. A name is admitted only if
  `[acquisition.requesters]` in `config.toml` lists it with the sources it may read; the first request of an unlisted
  requester leaves an approval request for the person (the existing approvals, `motus approvals approve <id>`),
  which adds it. Names are self-declared; this is the local trust level and the contract says so. Sounding and
  Lumi declare one name, `sounding`, so either can poll what the other submitted.
- **Idempotency.** Key `(requester, request_id)`, unique in the store, inserted in the same transaction as the
  operation, with `request_sha256` over the request's canonical JSON (RFC 8785). Same key and hash: the existing
  execution is answered. Same key, other hash: `rejected`, `request_id_reused`. Keys live as long as the row.
- **Model.** Refused with `model_not_platform` unless the configured AI base URL's host is the platform's and the
  route is the configuration's own (agent overrides ignored).
- **Starting point.** Each source maps to an origin in code (`gmail` → `https://mail.google.com`), which the test
  fixture overrides through configuration. Motus opens a new Edge window on that origin with a fixed launcher in
  code; the model never types an address. The execution is bound to that window: reads and acts on any other
  window are refused (`window_not_in_scope`), except the sign-in check of 4.4.

### 4.2 Readings and records

- **Readings.** Every `windows_inspect` and `screen_text` the model asks for, on the execution's window, is kept as a
  reading in the spool: an id, the time, the address-bar text, and numbered lines. `screen_text` lines are the OCR
  lines, uncapped in the spool (the 8000-character cap applies only to what the model sees). `windows_inspect` lines
  are its elements in walk order, one per element, `name` then `value`; the caller's application notes
  (`src/tools.rs:1192-1213`) are not part of a reading. The answer the model sees carries `reading_id` and the line
  numbers. Each reading records whether it was cut (element cap, depth, time, value cut, OCR cap); the value cut
  becomes a flag in `win32::uia`. A reading is scanned for secrets when it is taken: a match is replaced by
  `[redacted]` in the spool and in what the model sees, and the reading carries a limitation.
- **`evidence_add`.** `{ segments: [{reading_id, from_line, to_line}], title?, author?, participants?, event_at?,
  related_entities?, project_context? }`. Each segment is a contiguous range of one spool reading; several segments
  in order join a message read over several scrolls. Motus builds the record:

  | Field | Set by |
  |---|---|
  | `protocol_version`, `request_id`, `execution_id`, `source` | Motus |
  | `evidence_id` | Motus, UUID v4 |
  | `source_locator` | the address bar of the first segment's reading; never the model |
  | `content` | `{kind: text, text, media_type: "text/plain"}`: the segments' lines joined with `\n`, no trailing newline, not normalised |
  | `content_sha256` | SHA-256 of the UTF-8 bytes of `content.text`, lowercase hex (`win32::sha256_hex`) |
  | `acquired_at` | the first segment's reading time |
  | `acquisition_method` | `ui_ocr` if any segment is from `screen_text`, else `ui_text_selection` |
  | `title`, `author`, `participants`, `event_at`, `related_entities`, `project_context` | the model, and each one it gives is listed in `derived_fields` |
  | `sensitivity` | `unknown` |
  | `completeness`, `limitations` | code: `partial` with a limitation when any segment's reading was cut or redacted, or the content is OCR ("recognised by OCR; may contain errors"); else `complete` |
  | `provenance` | `acquirer: "motus"`, `acquirer_version`, and one step per segment: reading id and line range |

  The same segments and locator twice return the existing record. `evidence_limit { code }` adds an execution
  limitation from a closed list (`page_not_loaded`, `attachment_not_acquired`, `transcript_not_shown`, …).
- **Spool.** `<home>/acquisitions/<execution_id>/`: `readings/`, `records/`, `out/`. Files are written to a temporary
  name and renamed. The spool is capped per execution (`[acquisition] spool_max_bytes`).

### 4.3 Navigation without changing anything

An acquisition runs the loop in **acquisition mode** (a field of `agent::Limits`, checked where `allow_mutations` is
checked today). The agent `acquirer` is a built-in definition offering: `windows_inspect`, `screen_text`,
`screen_changed`, `control_click`, `control_scroll`, `windows_control_act` (`set_text` only), `keyboard_press_keys`,
`evidence_add`, `evidence_limit`, `need_person`, `finish`. Not offered: `keyboard_type_text`, `control_drag`,
`screen_ask`, `command_run`, `files_*`, `agent_run`.

| Allowed action | What the loop may do |
|---|---|
| `navigate`, `open` | a left single click on an element of kind hyperlink, list item, tab item, tree item or data row, or on a button named as paging (next, older, newer, back; Spanish and Portuguese forms) |
| `search` | `windows_control_act set_text` on an element of kind `edit` or `combo_box` inside the page's document (never the browser's own controls), whose name is a search name; the text is built by Motus from `filters` and `time_range` (Gmail: `after:`/`before:`, `from:`, keywords), never written by the model |
| `scroll` | `control_scroll` |
| `read`, `select_text` | `windows_inspect`, `screen_text`, `screen_changed` |
| `screenshot` | not in the first slices |

Checks in code, on every act:

- **Origin.** The address-bar text is read before each act; outside the source's origins the act is refused and Motus
  goes back (`alt+left`), with a limitation. A link that opens a new window is refused.
- **Focus.** Before the first typed character, before `enter` and before `space`, `win32::uia::focused()` must be the
  element the act was for (search field, link, list item, tab); otherwise `focus_not_expected` and nothing is sent.
  `focused()` gains the element's name. The `ctrl+a` inside `set_text` is exempt.
- **Keys.** Only `enter`, `tab`, arrows, `pageup`, `pagedown`, `home`, `end`, `escape`, `alt+left`. Every other key,
  single letters and modifier combinations included, is refused (Gmail binds `e` to archive and `#` to delete).
- **Names.** A second layer refuses any element whose name, lowercased and accent-folded, holds a changing verb (send,
  reply, forward, delete, archive, mark, move, label, snooze, star, mute, spam, unsubscribe, block, discard, edit,
  comment, approve, accept, decline, transition, assign, share, create, compose, upload, and their Spanish and
  Portuguese forms), kept in a versioned file. Unnamed buttons are refused. The element under the point is read just
  before the click and must be the mapped one.
- **Refusals** are steps with their code; the run ends `partial` after 10 refusals instead of the "same refusal twice"
  rule.
- **Policy level.** Submitting an acquisition is `External` and needs the caller's level for it; the acts inside are
  checked by the rules above instead of the caller's level.
- **Marking as read.** Opening a message marks it read; the execution says so as a limitation.
  `[acquisition] mark_read = "allow" | "deny"`; with `deny`, `open` is refused and only list views are read.
- **As built in A4 (branch `feat/acquisition-mode`), where it differs from the above:**
  - `tab` is not one of the keys, and `enter` is admitted only as the act right after the search query was set. This
    stands in for the focus check until `win32::uia::focused()` reports the element's name (slice A4b): with no
    `tab`, focus cannot be walked onto "Send" and then pressed.
  - "In the page's document" is read geometrically: an element whose middle lies inside the browser's
    `Chrome_RenderWidgetHostHWND` area is the page's (`in_page` on its map row).
  - The changing-verb check skips a row of a list whose name is longer than four words (a message row names its
    subject and snippet); buttons are always checked, and a button is clicked only when it is a paging button.
  - The origin is checked before every act through the world (`acquisition_origin`, which reads the address bar
    afresh). A key goes to the window in front, checked against the last window read; binding the execution to one
    window is A4b.
  - Not built yet (A4b): the launcher and the window binding (`window_not_in_scope`), the requester allow-list
    with the person's approval, `model_not_platform`, `mark_read`, refusing a link that opens a new window, and
    starting the loop on the desktop.
- **As built in A4b (merged with #44, 2026-12-04), where it differs from the above:**
  - Built: the window binding (`window_not_in_scope`: another window is neither listed, read nor acted on, and
    input goes only while the bound window is in front, so a link that opened a new window gets nothing); the
    requester allow-list with the person's approval; `model_not_platform`; `mark_read`; and the start on the
    desktop: Motus opens a new Edge window on the source's origin and runs the loop there.
  - Not built: the focus check. `win32::uia::focused()` does not report the element's name, and no act is
    refused with `focus_not_expected`. The A4 stand-in still holds: there is no `tab` key, and `enter` is admitted
    only right after the search query is set.
  - Added after the design: `[acquisition.origins]` (PR #47) names where a source lives on this machine, for a
    local test site. An entry that is not a scheme, a host and a port is rejected with `source_not_configured`.

### 4.4 States and controls

An execution is a chain of operations (D5). `execution_id` is the first operation's id; each pause ends the current
operation and each resume starts the next with `resume_of`, which already rebuilds the model's context from the
stored steps; the resumed run is also told the records the spool holds. `status` is computed from the chain:

| Status | When |
|---|---|
| `accepted` | stored, not started (another acquisition or objective holds the desktop) |
| `executing` | the latest operation is `running` |
| `paused` | the latest operation ended `interrupted`: a pause asked, a restart, the person's input, the session locked, the emergency stop |
| `waiting_for_person` | the latest ended with code `needs_person` |
| `completed` | `finish` with no limitation |
| `partial` | `finish` with a limitation; a limit reached; a model error, `give_up` or 10 refusals with at least one record |
| `failed` | the same with no record |
| `cancelled` | cancelled, with what was kept |

Spec §7 names Planning and Resuming: Planning is the first steps of `executing` (the model's first message is
recorded as the plan, a step), and Resuming is the start of the next operation of the chain.

- **The person's input.** In acquisition mode, `stopped_by_person`, `human_paused`, `session_locked` and
  `emergency_stop` end the operation `interrupted` (not `failed`), with the cause. The loop reads `Desktop::state()`
  before each step, so reading steps notice too. A step interrupted mid-way is recorded with what was sent and never
  repeated.
- **Resume.** A pause caused by the person, the session lock, the stop or a sign-in is lifted only by the person:
  `motus acquisitions resume <id>` (and later the tray). The requester's `motus_cancel {operation_id, resume: true}`
  resumes only a pause the requester asked for, only when `Desktop::state()` is `Available`
  (`desktop_not_available` otherwise), and is classed `External` by `impact_of`. One resume per paused operation (the
  guard missing today).
- **Waiting for a person.** Code moves the run to `needs_person` when the execution's window shows a password field
  or a sign-in origin (`accounts.google.com`); the model can also call `need_person { code }`. A notice with a fixed
  text ("Motus needs you to sign in to Gmail", no screen text) goes to the person. After 30 minutes without a resume
  the execution ends `partial`, `person_not_available`.
- **Clocks.** `max_duration_seconds`, model calls and tokens count across the chain's executing time only.
- **One at a time.** An acquisition takes the desktop through the turn mechanism (`src/coordination.rs`); while an
  acquisition or an ordinary objective drives the desktop, another submit answers `accepted` and starts when the
  desktop is free, in order, at most 3 waiting per requester. A paused acquisition gives the desktop back.
- **As built in A5 (PRs #44 and #45, 2026-12-04), where it differs from the above:**
  - The pause works as described. The person's input, the session lock and the emergency stop end the run
    `interrupted` with that cause. The check comes before every step except `evidence_add` and `evidence_limit`.
  - There is no chain of operations. A resume takes up the same operation under the same `execution_id`: the stored
    operation goes from `interrupted` back to `running` in one transaction, which also enforces one resume per
    pause. The resumed run is told how many records the spool already holds, but not the earlier steps
    (`resume_of` is not used).
  - Resume follows the rules described above: the person's `motus acquisitions resume <id>` lifts any of the
    person's causes; the requester's `motus_cancel {resume: true}` lifts only its own `paused`; both need the
    desktop `Available`. The tray entry is not built.
  - After PR #49, a paused acquisition whose spool was delivered or expired is refused (`operation_state`).
  - Clocks: only the duration is carried across a pause (executing time). Model calls and tokens start again in
    each run.
  - Not built: waiting for a person. Nothing sets `needs_person`: there is no `need_person` tool, no
    detection of a password field or sign-in origin, no notice and no 30-minute end. The status mapping
    `waiting_for_person` exists.
  - Not built: one at a time. A submit while the desktop is not `Available` fails with `desktop_not_available`
    instead of answering `accepted` and waiting its turn.

### 4.5 Response, records and delivery

`schema/response.v1.schema.json` in `acquisition/`, beside Sounding's files; it refers to `evidence-record.v1` by its
`$id`, which every validator resolves from the local files. The tool answer keeps Motus's envelope and puts the
response under its own key: `{ action, status: "completed", code: "ok", acquisition: <response.v1> }`.
`execution_id` is the `operation_id` of the first operation.

- `protocol_version`, `request_id` (null when the request id itself was invalid), `execution_id` (absent when
  `rejected`), `status`, `progress` (`step`, `application`, `action`: the tool and the element's kind only, never a
  name or text; `records_so_far`, `limits_used`), `errors` (`{code, message}`), `limitations` (`{code, detail}`),
  `transitions` (`{status, at, cause}`, derived from the chain), `started_at`, `completed_at` (required in an end
  status), `handoff_dir`, `records_total`.
- **Records are paged**: `motus_operation { operation_id, records_from, records_limit }` returns
  `evidence_records`; a status poll returns progress and counts only.
- **Delivery.** `motus_cancel { operation_id, delivered: true }`, accepted only in an end status, idempotent, classed
  `Reversible`: the spool is deleted, the answer then carries `evidence_records: []` and the limitation `delivered`.
  Without it, the spool is deleted after `[acquisition] spool_days` (default 7), swept at start and at each submit,
  with the limitation `expired`.

### 4.6 What stays local and private

During an acquisition: the before/after pictures of acts go to the spool, not to `evidence/`; recording and debug
control texts are off; step arguments keep only `reading_id`, line ranges and counts for `evidence_add`, and codes
for `need_person` and `evidence_limit`; the operation's `objective` column holds `acquisition <request_id> <source>`,
not the instruction; no memory lookup, learning observation or episodic record; notices have fixed text;
`motus_operation` evidence and resources of an acquisition answer only its requester. Out of the machine: only the
platform model (D2). The daily token budget is keyed by requester.

## 5. Slices

| # | Slice | Done-signal (observable, able to fail) |
|---|---|---|
| A1 | `response.v1` and its cases in `specs/acquisition/`; the schemas vendored in Motus under `contract/acquisition/` with their source commit; a contract test that validates every case of both halves (`jsonschema` with format checking, schemas registered by `$id`, no network), and a test that fails when the vendored copy differs from the pinned commit. | Every `valid-*` passes and every `invalid-*` fails; the test output is posted on specs PR #50. |
| A2 | The request struct, requester, idempotency (schema migration: kind, requester, request_id, request_sha256, unique index), the status of 4.4, the response envelope, paged records. Stand-in model. | Tests: same request twice → one execution; changed body → `request_id_reused`; unnamed requester → `rejected`; every answer validates against `response.v1`; a test-only limit reaches `partial`. |
| A3 | Readings, `evidence_add`, `evidence_limit`, spool, delivery, sweep, the leak rules of 4.6. | On a fixture page with a known text: the record's text equals the fixture's text and its SHA-256 equals a fixed vector; a canary string on the page appears in no file outside the spool and in no `steps` row; `delivered` empties the spool. |
| A4 | Acquisition mode: offered tools, origin, focus, keys, names, refusal count. | One test per input path through the loop with the stand-in model: typing into the address bar refused; focus not on the search field → nothing sent; `tab` then `enter` on "Send" refused; `e` and `#` refused; a link to another origin refused and gone back from. |
| A5 | Pause as an operation end, the person's causes, resume rules, `need_person`, clocks, one at a time. | Unit tests through `Desktop::decide()` for the person's input; in the VM, the emergency-stop file pauses an executing acquisition and `motus acquisitions resume` continues it under the same `execution_id`; the duration limit excludes paused time. |
| A6 | A local HTTP fixture that behaves like Gmail (inbox, search, conversation, two pages, a sign-in page) and logs every request that is not a GET; the Gmail skill (approved by the person before use); run in the VM with the platform model. | Over 3 runs, a request for "last 7 days, keyword X" returns the fixture's expected messages by locator; the fixture's change log stays empty, and a negative control (a deliberate Send) shows the log catches a change. |
| A7 | The real Gmail on the operator's machine, the fictional mandate investigation of §11, with the operator's go. | Observed by the operator. |

Later: Jira, Confluence, Calendar, Chat, Meet and Drive skills and fixtures; screenshots and downloads; MCP progress
notifications; a live view and resume in the tray; a text reader through UI Automation's TextPattern, which has no
element cap.

## 6. Acceptance tests mapped to §11

| §11 item | Where |
|---|---|
| Local request acceptance, duplicate requests, contract compatibility | A1, A2 |
| Evidence extraction, packaging, partial results, timeouts | A2, A3 |
| Authorization enforcement | A2 (requesters), A4 |
| No unauthorized external transmission | A2 (`model_not_platform`), A3 (canary) |
| Pause and resume, emergency stop, manual takeover, termination and recovery | A5 |
| Graphical navigation, search, pagination, authentication | A6 |
| Interface changes | not in A6: fixture variants (moved search box, slow load) come after the first run |
| Gmail, Chat, Jira, Confluence fixtures | Gmail only in A6; the others are not built yet |
| The Sounding-to-Motus workflow | A6 with a test client over `motus mcp stdio`; with Sounding itself once Sounding has an MCP client |

## 7. Risks, limitations and open points

- **D2 against the spec's §9**: the operator's decision stands, the spec text does not match it yet.
- **Name lists are not proof**: the role allow-list fails closed, but a control can be named in a way the lists miss.
- **Reading caps**: in Edge with Gmail, UI Automation often stops before the message body, so OCR is the practical
  path and its records are `partial` by rule.
- **The secret check** flags any run of 24 or more mixed letters and digits (`src/tools.rs:2194-2209`): mail ids and
  reference codes will be redacted and marked.
- **Cost**: every acquisition spends platform tokens; model calls are capped per execution at 120 and tokens at the
  request's share of the daily budget.
- **Self-declared requester names** (4.1).
- **Progress is polled**, not pushed.
- **Sounding is not an MCP client today**; A6 uses a test client.
- **The physical-input path cannot be produced inside the VM** (injected input is not the person's,
  `crates/desktop/win32/src/activity.rs:3-4`); it is tested through `decide()`.

## 8. Review resolution (2026-12-04)

Taken: the leaks of content outside the spool (code accuracy C1, design M9, readiness M7) → 4.6; the end rule that
blocked completion (scope C1) → 4.4 table and `finish` without desktop checks; keyboard and focus bypasses (design
C1, readiness C2, scope C2) → 4.3 checks; injection through links and search (design C2) → origins and search text
built from filters; model pinning (design C3, readiness M15) → `model_not_platform`; the record mapping (design M1,
readiness M8) → 4.2 table, with Sounding's `title`, `ui_ocr` and `derived_fields` (1d134c8); envelope and argument
names (code accuracy M8, readiness M1) → 4.5; requester authorization (design M4) → 4.1; serialization against all
desktop users (readiness M11, design M5) → 4.4 one at a time; paged records and delivery class (design M7,
readiness M12, code accuracy M3) → 4.5; no new impact class (code accuracy M2, scope M6, design M12) → D7; the
starting point (scope M1, readiness M14) → 4.1; untestable done-signals (readiness M5, M16) → section 5.

Chosen between reviews: pause as a chain of operations (scope M2) over a suspended loop with a resume checkpoint
(readiness C3), because the conversation is lost at a restart either way and `resume_of` already rebuilds it; the
hand-off folder chosen by Motus (design M15, readiness C1 option b).

Deferred, with the reason: screenshots and downloads (not needed for the first run); fixture variants and the other
three fixtures (after the first run); TextPattern reading (a new Win32 capability, after OCR proves short).
