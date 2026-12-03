# The window map and acting on a control without the pointer

*   **Author:** Dyam Marcano
*   **Status:** Draft, written after the code (slices 1 to 7 ran; slice 8 was running when this was written). Not
    reviewed. Nothing is committed.
*   **Date:** 2026-12-02
*   **Backlog rows:** M-11, M-12, M-13, M-14, M-15 in [../BACKLOG.md](../BACKLOG.md)

--------------------------------------------------------------------------------

## The Problem

An agent that drives a Windows desktop through Motus sees pixels. To press the accept button of a dialog it takes a
capture, guesses where the button is, moves the pointer there and clicks. Each of those steps can go wrong, and none
of them says what the window actually holds.

Windows already knows the answer for classic Win32 windows: every control is a child window with a class, an id, a
state and a text. AutoIt has read and driven those controls for twenty years. Motus used one AutoItX call
(`windows_control_text`, one control per call, the caller had to know the selector beforehand).

The operator's request (2026-12-02, translated):

*   "The part I want is the analysis of the window."
*   "I open a window and I already have all the controls of that component. I do not need to make underlying calls.
    So I can pass it to the model in Motus and it knows what actions to take."
*   "An accept button does not need the mouse moved to it. Maximize, minimize, close do not need a click event.
    AutoIt already knows how to do that."
*   Standing rule: asking about a window component never returns a surprise. Every ending is a known code.

## Overview

Two MCP tools, and one rule about who may change the desktop.

1.  **`windows_inspect`** (read): one call returns the map of a window. The window's own facts, every classic
    control with its state and what can be done with it, the rows of list views and the nodes of tree views, and
    the elements only UI Automation can see.
2.  **`windows_control_act`** (action): carries out one of the actions the map lists on one control, without the
    pointer and without activating the window. It then reads the control back.
3.  **The rule:** AutoItX reads freely. AutoItX changes something only inside an action of Motus's engine
    (`Desktop::run`), so it takes the desktop's turn, yields to the person, obeys the emergency stop, and leaves the
    picture before, the picture after and a record.

## Goals

*   One call gives everything an agent needs to choose its next action on a classic window.
*   The same window in the same state gives the same answer, byte for byte.
*   A standard dialog button is named by its role (`accept`, `cancel`, ...) in any language of Windows.
*   Pressing, checking, writing and selecting need no pointer movement and no foreground window.
*   Every ending of both tools is a report with one code from a published list.
*   The text of a password field is never read, returned or written to disk.

## Non-Goals

*   Acting on elements that have no window of their own (the content of browsers and modern applications). The map
    lists them and says `pointer_only`; the pointer and keyboard tools remain the way to reach them.
*   Selecting a row of a list view or a node of a tree view. The map reads them; it does not act on them yet.
*   Minimize, maximize, restore and close as control actions. Motus already has `windows_minimize`,
    `windows_set_state` and `windows_close` on a window id; the map only says which of them the frame allows.
*   Windows of elevated processes. They are refused with `elevated_window`, as before.
*   macOS and Linux. Deferred: Windows first.

--------------------------------------------------------------------------------

## Technical Plan

### Who reads what

```text
caller (MCP or Hand)
   |
   |  windows_inspect(window)                 windows_control_act(window, selector, action, value)
   v                                              v
tools::windows_inspect  (no turn, read only)   Desktop::run  (turn, person first, emergency stop)
   |                                              |  picture before
   +--> win32::autoitx::window_controls           +--> win32::autoitx::control_act_with
   |       classic controls, window facts,        |       find control, read state, refuse or send,
   |       list rows, tree nodes                  |       wait 200 ms, read the control back
   +--> win32::uia::windowless_elements           |  picture after, record
           elements with no window of their own   v
                                               report with a code
```

`win32::autoitx` is the only module that loads the AutoItX DLL (path from `MOTUS_AUTOITX_DLL`). `win32::uia` is the
only module that talks to UI Automation. The `motus` crate holds no `unsafe` code.

### The map (`windows_inspect`)

Input: `window`, an id from `windows_list`.

The answer has four parts.

**`window`**: title, class, process, pid, bounds, minimized, maximized (from `windows_list`'s source), plus:

| Field | Source | Meaning |
|---|---|---|
| `client_size` | `GetClientRect` | width and height of the client area |
| `frame_actions` | style bits and state | subset of `minimize`, `maximize`, `restore`, `close`, in that order |
| `focus` | `AU3_ControlGetFocusByHandle` | selector of the focused control, or null |
| `status_bar` | `AU3_StatusbarGetTextByHandle` | text of each part, at most 16 |
| `window_class`, `dialog` | `GetClassNameW` | `dialog` is true only for class `#32770` |
| `default_button` | style `BS_DEFPUSHBUTTON` | selector of the default push button, or null |

**`controls`**: one row per classic control, in the order AutoItX lists the classes (the window's own order), at
most 200. Each row: `reader: "autoitx"`, `class`, `instance`, `selector` (`[CLASS:Button; INSTANCE:2]`),
`position`, `id`, `kind`, `visible`, `enabled`, `default`, `read_only`, `check`, `text` and `text_truncated`.

*   `kind` comes from the class name and the style bits alone: `push_button`, `check_box`, `radio_button`,
    `group_box`, `edit`, `password`, `combo_box`, `list_box`, `label`, `list_view`, `tree_view`, `status_bar`,
    `other`.
*   `actions` is what `windows_control_act` accepts for the row now: `press`; `check` or `uncheck`; `set_text`;
    `select`. When it is empty, `no_action_reason` says why: `hidden`, `disabled`, `read_only`, `already_checked`,
    `no_action`, `unknown_kind`.
*   `role` appears on a push button of a dialog whose control id is one Windows fixes: 1 `accept`, 2 `cancel`,
    3 `abort`, 4 `retry`, 5 `ignore`, 6 `yes`, 7 `no`, 8 `close`, 9 `help`.
*   A password field carries `text_withheld: true` and no text.
*   A list view carries `items` with `row_count`, `column_count`, `rows` (text of each cell), `selected` and
    `truncated`. A tree view carries `items` with `nodes` (`path` such as `#0|#1`, and `text`) and `truncated`.
    Limits: 400 cells, 16 columns, 200 nodes, 8 levels. Unreadable: `items_code: "items_unreadable"`.

**`elements`**: one row per UI Automation element that has no window of its own, at most 200, 12 levels deep, with
a 2 second budget. Each row: `reader: "uia"`, `depth`, `kind`, `name`, `automation_id`, `class`, `position` (screen
pixels), `enabled`, `offscreen`, `value` or `value_withheld`, `actions: []`, `no_action_reason: "pointer_only"`. The
title bar, scroll bars and unnamed containers are left out. `elements_code` is `ok`, `uia_unavailable` or
`not_read`.

**The report** (what the journal keeps): action, window id, status, code, `control_count`, `truncated`,
`element_count`, `elements_code`, `elements_truncated`. No texts.

### Acting (`windows_control_act`)

Input: `window_id`, `selector`, `action`, optional `value`, optional `idempotency_key`.

Order of checks, each with its own code, nothing sent until all pass:

1.  The request: unknown action, a value missing for `set_text` or `select`, a value given to the others, an empty
    value for `select`, a NUL or more than 32 000 UTF-16 units: `invalid`.
2.  The engine: the same refusals as a click (`human_paused`, `emergency_stop`, `session_locked`, `busy`).
3.  The window: `window_gone`, `window_not_responding`, `elevated_window`.
4.  The DLL: the `autoitx_` codes of `windows_control_text`.
5.  The control: `control_not_found`; then its state is read: `control_hidden`, `control_disabled`,
    `action_not_available` (the action is not in the row's `actions`).

Then the act:

| Action | AutoItX call | Read back |
|---|---|---|
| `press` | `AU3_ControlClickByHandle` (left, once, centre) | whether the window still exists |
| `check`, `uncheck` | `AU3_ControlCommandByHandle` `Check` / `UnCheck` | `BM_GETCHECK` equals what was asked |
| `set_text` | `AU3_ControlSetTextByHandle` | the text equals the value; not read for a password field |
| `select` | `ControlCommand` `SelectString` | `GetCurrentSelection` begins with the value, case ignored |

Endings after the checks: `ok`; `option_not_found` (no option begins with the value; selection unchanged);
`control_act_failed` (AutoItX said it did not send); `control_state_not_reached` (sent, and the control read back
does not hold what was asked).

`ok` means the control holds what was asked. It does not mean the application did what the agent wanted with it, so
the report's `verification` stays `required`.

The record on disk keeps the window, the selector, the action and the length of the value. It does not keep the
value, because it can be a password.

### Decisions taken while building, open to the author

These were decided in the code without asking. Each has another defensible answer.

| # | Decided | The other answer | What the decided one costs |
|---|---|---|---|
| D-1 | `role` only inside class `#32770` | give the role by id in any window | a custom-class dialog shows its buttons without roles |
| D-2 | Full window text (`WinGetText`) is not in the map | include it | no single blob to search; it would repeat every control's text and could carry a password field's text |
| D-3 | UI Automation rows are read-only (`pointer_only`) | act on them with UIA patterns (Invoke, Toggle, Value) | a browser or modern application still needs the pointer |
| D-4 | UI Automation runs on every inspect | only when AutoItX finds no known control | up to 2 seconds more per call on a heavy window |
| D-5 | List view items appear twice (`items` on the control and as `elements`) | drop elements under a list or tree control | a longer answer |
| D-6 | A picked radio button offers no action | offer `uncheck` | none known |
| D-7 | List and tree views offer no `select` | select by row index or node path | the pointer is needed to pick a row |

--------------------------------------------------------------------------------

## Alternatives Considered

### UI Automation as the only reader

*   **Pros**: one reader for classic and modern windows; patterns to act with.
*   **Cons**: a tree walk across processes costs milliseconds per property; it has no control id, so no dialog roles;
    the selector AutoIt users know (`[CLASS:Button; INSTANCE:2]`) does not exist there.
*   **Reason for Rejection**: Rejected by author: the operator asked for what AutoIt already does. UI Automation is
    the second reader, for what AutoItX cannot address.

### Let AutoItX act directly, outside the engine

*   **Pros**: less code; faster.
*   **Cons**: two things would change the desktop; an act would ignore the person, the emergency stop and the turn,
    and would leave no evidence.
*   **Reason for Rejection**: Rejected by author: the operator's rule is that Motus is the only thing that changes
    the desktop and that every action leaves a picture before and after.

### One tool per action (`windows_control_press`, `windows_control_check`, ...)

*   **Pros**: each schema is exact (no optional `value`).
*   **Cons**: four more tools for a caller to choose among; the map already says which action fits a control.
*   **Reason for Rejection**: Rejected by author: one tool whose `action` is taken from the map's `actions`.

### The map only in the evidence record (the state before this work)

*   **Pros**: nothing to build.
*   **Cons**: a caller could not ask for it; it existed only in debug mode, after an action.
*   **Reason for Rejection**: Rejected by author: the map is what the model reads before it acts.

--------------------------------------------------------------------------------

## Non-Functional Requirements

*   **Security & Privacy**: a password field's text is never read (map, read-back) and a `set_text` value is never
    written to the record. UI Automation's value is not read when the element says it is a password. Not covered: a
    custom control that draws a password without the password style.
*   **Performance**: one AutoItX call per control and per list cell; limits bound the worst case (200 controls, 400
    cells, 200 nodes, 200 elements, 2 seconds for UI Automation). No timing was measured on a real application.
*   **Rollout & Rollback**: two new tools; no existing tool changes its answer. Removing them removes the feature.

### Future Improvements

*   **Acting on UI Automation rows** (D-3).
*   **Selecting in list and tree views** (D-7).
*   **A test VM step in the guest's interactive session** (BUG-018), so actions are proven on a clean machine.
*   **The other 29 tools** reviewed against the "no surprises" rule.

--------------------------------------------------------------------------------

## Detailed Implementation Plan

All of this is in the working tree of branch `feat/lumi-learning`. Nothing is committed.

### Target Files to Create/Modify

#### 1. `crates/desktop/win32/src/autoitx.rs` (Modify)

*   **Type / Scope**: Rust, the only AutoItX boundary.
*   **Proposed Changes**: `window_controls(WindowId) -> Result<Controls, ControlTextError>`; types `Control`,
    `ControlState`, `Kind`, `Check`, `WindowFacts`, `Items`, `TreeNode`; pure functions `kind_of`, `frame_actions`,
    `role_of`, `actions_of`; `control_act` and `control_act_with(window, selector, Act, value)` with `Act`,
    `ActError` (six own codes) and `Acted`; `test_support` fixtures `dialog`, `framed`, `form`, `lists`, each on its
    own message-pump thread.

#### 2. `crates/desktop/win32/src/uia.rs` (Modify)

*   **Type / Scope**: Rust, the UI Automation boundary.
*   **Proposed Changes**: `windowless_elements(WindowId) -> Result<Elements, Error>`, `Element`, `kind_name`, the
    limits, and its tests.

#### 3. `crates/desktop/win32/src/lib.rs` (Modify)

*   **Type / Scope**: Rust.
*   **Proposed Changes**: `make_process_dpi_aware` returns `Ok` when the call is refused and the thread is already
    per-monitor aware (BUG-019).

#### 4. `src/tools.rs` (Modify)

*   **Type / Scope**: Rust, tool table and outcomes.
*   **Proposed Changes**: table entries `windows_inspect` and `windows_control_act` (32 tools); `windows_inspect`,
    `inspect_outcome`, `windows_control_act`; their tests.

#### 5. `src/mcp.rs` (Modify)

*   **Type / Scope**: Rust, MCP schemas and descriptions.
*   **Proposed Changes**: `InspectArgs`, `ControlActArgs`, the two `#[tool]` methods with every code in the
    description. **Owed:** the description of `windows_inspect` does not yet mention `items`, `elements` and
    `reader`.

#### 6. `src/desktop.rs` (Modify)

*   **Type / Scope**: Rust, the engine.
*   **Proposed Changes**: `Action::ControlAct { window, selector, act, value }`, `Action::control_act` (validates the
    request), `do_control`; the record keeps `value_chars`, not the value.

#### 7. `src/evidence.rs` (Modify)

*   **Type / Scope**: Rust, evidence and the JSON rows.
*   **Proposed Changes**: `control_row` (with `reader`, `actions`, `role`, `items`) and `element_row`.

#### 8. `src/hand.rs` (Modify)

*   **Type / Scope**: Rust, the embedding API.
*   **Proposed Changes**: `Hand::control_act(window, selector, act, value, key)` and two live tests that start a real
    engine.

#### 9. `crates/cli/tests/control.rs` (Modify)

*   **Type / Scope**: integration test.
*   **Proposed Changes**: the expected tool list gains the two tools.

#### 10. `docs/BACKLOG.md`, `docs/BUGS.md` (Modify)

*   **Type / Scope**: documentation.
*   **Proposed Changes**: rows M-11 to M-15; BUG-018 and BUG-019. **Owed:** mark the rows done when the operator
    accepts them; update `docs/AUTOITX-MOTUS-INVENTORY.md` with the functions now used.

### Verification Plan

Machine results are facts, not a verdict. They were produced by the same model that wrote the code; no independent
build ran.

*   **Compilation/Build**: `cargo check --locked -j2 --workspace --tests` (exit 0 at slice 7).
*   **Unit Tests**: `cargo test -p win32 --lib -- autoitx:: uia::` and `cargo test -p motus --lib -- inspect
    control_act` on the host.
*   **Live tests, Windows 10 linked clone**: the same executables with `--include-ignored`, run by Planchet from a
    USB disk (run `s7`: 22, 10, 8 and 1 passed). They run in session 0.
*   **Live tests, interactive desktop**: `hand_presses_a_button...` and `hand_checks_writes_and_selects...` on the
    operator's desktop only (BUG-018); each left its pictures and records.
*   **Not proven**: any real application; radio buttons and list boxes live; a status bar with text; the truncation
    limits; an elevated window against the real DLL; timing; slice 8's result.

--------------------------------------------------------------------------------

*Drafted with EGM*
