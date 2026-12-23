# M-106: the front window is known at the start, and every input is checked where it is sent
<!-- rev:004 (RFC 3339) 2026-12-22T16:53:36Z -->

Status: reviewed by two fresh readers (EGM zoom-out and codebase details) and judged once by Codex, 2026-12-22;
findings applied below; no code. Read on main e0e6fbc.

## Why

Operator, 2026-12-22 (translated): "I want to know, always, when Motus opens, which window is active and in
front. First, and AutoIt did that, take the metadata of the open window, always, deterministically, and know
whether the work you were doing was in that window or in another."

Who uses the result: the caller of an objective (a session, an automation, the operator). After this change no
input the agent sends (keys, text, click, wheel, drag, pointer move) leaves without a check against its target, and the report says which window was in front at each
act.

Seen on 2026-12-22, version rc.47: a wheel scroll of a read-only objective went to a browser instead of the target
window (BUG-294). Before #395 a typed text went to whatever window was in front (BUG-284).

## What exists

| Fact | Where |
|---|---|
| The front window is read from the system with no model: id, pid, process, menu owner; `None` in a moment of transition | `crates/desktop/win32/src/window.rs:326`, `:338` |
| `windows_list` reads it at each call and answers `foreground_window_id` and `foreground_process` | `src/tools.rs:1049`, `src/window_act.rs:931` |
| **Keys and text:** the engine compares at the moment of sending, by process (a dialog of the same program passes), codes `window_not_foreground` / `window_closed`, both windows named by id and process | `src/desktop.rs:2086`, `:2100`; argument `window` at `src/mcp.rs:246`, `:351` |
| **Click:** the engine refuses when another window is under the point, at each press, code `window_covered` | `src/desktop.rs:2361`; argument `window` at `src/mcp.rs:226` |
| The agent passes `window` on a typed text when `typing_window()` is known, on a key press when `self.front` is known | `src/agent.rs:3566`, `:3573` |
| The click by label reads the list twice (by id) and passes `window` on the click | `src/agent.rs:3381`, `:3411`, `:3423` |
| `browser_go` activates, then compares before each key, code `focus_moved` | `src/agent.rs:3713` |
| After a `window_not_foreground` refusal the next keys are refused with `activate_first` and the exact call | `src/agent.rs:5823`, `:6359` |
| Each step that ran carries `person_before`; the report carries `in_front_at_end` and per-step `program` | `src/agent.rs:6413`, `:6132`, `:6514` |
| A control act on a Win32 control goes by window id and selector, with no pointer and no keyboard | `src/agent.rs:2485` |

## The gap

| Input | Today | Where |
|---|---|---|
| Wheel, drag, pointer move | `mouse_scroll`, `mouse_drag`, `mouse_move` have no window argument and no check | `src/mcp.rs:309`, `:329`; `src/desktop.rs:122`, `:145` |
| Read back | one unguarded wheel turn per view, in a loop | `src/agent.rs:2891` |
| Control act on an accessibility element | a click with no `window`, then `ctrl+a`, then a text, none checked | `src/agent.rs:2537` |
| Click by control (selector) | no `window` on the click | `src/agent.rs:3049` |
| Keys of `browser_go` | carry no `window` (compared by the agent just before, not at the send) | `src/agent.rs:3700` |
| Key press or text with no known target | sent with no comparison | `src/agent.rs:3482` |
| Front window at the start | recorded only when the run lists before it acts | `src/agent.rs:3476` |
| `keyboard_type_file` | always sent with no window | `src/tools.rs:7131` |

## Design

The check lives where the input is sent, in the engine, not in the agent: a reading in the agent followed by a
separate send leaves time between the two, and an act that sends several inputs would be checked only once.

1. **Pointer acts get the click's test.** `mouse_scroll`, `mouse_drag` and `mouse_move` take an optional
   `window`; `Action::Scroll`, `Action::Drag` and `Action::Move` carry it as `aim`, and `aimed` refuses
   with `window_covered` when another window is under the point (for a drag: under the start, and under the end
   before the release). Without the argument nothing changes for an outside caller.
2. **Which test per input.** Keys and text: the front window, by process (`expected_in_front`). Pointer acts:
   the window under the point (`aimed`). A control act on a Win32 control: none, it does not go through the
   front or the pointer. One rule per input, the two existing functions, no third comparison.
3. **The agent names its target on every send, through one door.** Every input call of the agent (`mouse_click`,
   `mouse_double_click`, `mouse_scroll`, `mouse_drag`, `mouse_move`, `keyboard_type_text`, `keyboard_press_keys`)
   goes through one function that refuses to send a call with no `window` (`window_required`), so a path cannot
   forget it; a test lists the input calls of a desk run and fails on one without it. The wheel (each turn of a read back), the drag, the pointer
   move, the click by selector, and the three sends of a control act on an accessibility element pass the
   window they are for: its click is checked under the point, its `ctrl+a` and its text against the front
   window. The keys of `browser_go` pass the browser window and keep the agent's comparison by exact id before
   each key, since the engine's test is by process. The agent's own list readings before
   a click by label stay as they are.
4. **Keys and text with no known target.** For a key press and for a typed text alike: when neither `self.front` nor `typing_window()` names a window, the agent
   reads the list once and names the window in front as the target if the run has read or acted in it; if it
   has not, the key is refused with `window_required` (the existing answer of `window_required`,
   `src/agent.rs:1720`). No key leaves with no comparison.
5. **At the start, always.** The run reads the front window in its own initialisation, before the model is
   asked anything, and keeps `front_at_start: {id, process}` at the top level of the report, beside `in_front_at_end`.
   `None` (no window in front) is written as such.
6. **In the report.** Each step that sent input carries `front: {id, process}`, taken from the engine's own
   report of that act, next to `person_before` and `program`. No title: the two fields come from
   `foreground_window_id` and `foreground_process`, which hold none. For keys the id is the window that was in
   front at the send, which may be a dialog of the same program and not the target itself; the report says
   "front", not "received by".
7. **Recovery is what exists.** A refusal goes back to the agent. `activate_first` stays as it is, for the two
   key tools after `window_not_foreground`. A pointer refusal is `window_covered`, a different fact (something
   is over the point, the focus may not have moved): its detail already names what covers the window and what
   to do, and it is not folded into `activate_first`. Motus activates nothing by itself. With the person at the machine the engine refuses the act as today and the run ends
   `stopped_by_person`.

## What this does not do

- It captures and stores no content of any window, and no title.
- It does not change `keyboard_type_file`: the agent does not call it (0 uses in `src/agent.rs`), so the
  promise above holds for the agent; a direct caller of that tool stays unchecked. A row of its own if wanted.
- A direct caller that gives no `window` to a pointer tool is not checked: the argument is optional outside
  the agent, so nothing changes for it.
- It does not answer BUG-287 (a window in front and yet covered at the next capture) for keys: keys go to the
  front window whatever covers it on screen.
- `browser_go` keeps its code `focus_moved` for the agent's own comparison.

## Which window receives the wheel

It is a setting of the person, read from the system: `MouseWheelRouting` under `HKCU\Control Panel\Desktop`
(`SPI_GETMOUSEWHEELROUTING`): 0 sends the wheel to the window with the focus, 2 to the window under the
pointer ("scroll inactive windows when I hover over them"). Read on this machine on 2026-12-22: 2. So the test
of point 1 follows the setting: with 2 the window under the point (`aimed`); with 0 the front window (`expected_in_front`); with any other
value (1, the hybrid, whose behaviour is not established here) both tests must pass. The engine reads the setting at each wheel act, in
`crates/desktop/win32`; it is not assumed. The meaning of the three values is from the Windows documentation,
not observed here: the proof on the real desktop below checks it for value 2.

## Tests

- Engine: a scroll, a drag and a move with `window` and another window under the point are refused with
  `window_covered` and send nothing; without `window` they are sent. Falsified by removing the `aim`.
- Agent desk: for each row of "The gap", the world receives the send with its `window`; a read back of three
  views whose second turn is refused stops there and reports two views.
- A key with no known target and a front window the run never read is refused with `window_required`.
- The report holds `front_at_start` when the run's first tool is a scroll, and no title anywhere.

## Proof on the real desktop (the operator's verdict)

An objective scrolls a list in window A while window B is brought over it between two turns: the second turn
is refused, B receives nothing, and the report names A and B by id and process. Run by Motus on this desktop
with the operator's go, from an installed build.

## Review record

Two readers, read-only, 2026-12-22. Applied: the check moved from an agent gate to the engine's send (their C1,
I1); the test per input (C2, I4); the false sentence on `mouse_scroll`'s window argument; keys with no target;
the start read unconditionally; the fields cut to id and process; `stopped_by_person`; recovery left to
`activate_first`; BUG-287 named as not covered. The wheel routing: the setting was read (2); what each value does is from documentation until the proof run.
Codex, one pass: one Critical (a path could forget the optional `window`: answered by the one door of point 3)
and seven Important, applied in rev 004: the accessibility act's three checks, `browser_go` by exact id, text
and keys alike in point 4, pointer refusals kept apart from `activate_first`, the hybrid wheel value, the start
read in initialisation, the promise scoped to what the agent sends. Not checked by the readers: the repository's `AGENTS.md`, which the worktree did not show them.
