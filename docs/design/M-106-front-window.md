# M-106: the front window is known at the start and before every input act
<!-- rev:001 (RFC 3339) 2026-12-22T16:45:24Z -->

Status: draft, not reviewed. Read on main e0e6fbc.

## Why

Operator, 2026-12-22 (translated): "I want to know, always, when Motus opens, which window is active and in
front. First, and AutoIt did that, take the metadata of the open window, always, deterministically, and know
whether the work you were doing was in that window or in another."

Who uses the result: the caller of an objective (a session, an automation, the operator). After this change a
run never sends input to a window that is not its own, and its report says where the front window was at each act.

Seen on 2026-12-22, version rc.47: a wheel scroll of a read-only objective went to a browser instead of the target
window (BUG-294); a window reported in front was covered at the next capture (BUG-287); before #395 a typed text
went to whatever window was in front (BUG-284).

## What exists

| Fact | Where |
|---|---|
| The front window is read from the system with no model: id, pid, process, menu owner | `crates/desktop/win32/src/window.rs:338` |
| A listed window carries title, class, bounds, minimized, maximized, topmost | `crates/desktop/win32/src/window.rs:48` |
| `windows_list` reads the front window at each call and keeps nothing | `src/tools.rs:1051` |
| A click by label compares the front window with its target twice, code `window_not_foreground` | `src/agent.rs:3381`, `:3411` |
| A typed text is compared with the run's own window (`typing_window`) | `src/agent.rs:3482` |
| The wheel and the drag send `mouse_scroll` / the drag with no comparison | `src/agent.rs:2765` |
| The run keeps the windows open at its start (`at_start`) but not which one was in front | `src/agent.rs:1596`, `:3476` |
| The ten input tools are one list | `src/agent.rs:453` (`INPUT_TOOLS`) |

So the reading is deterministic already. What is missing is one place that applies it to every input act, a
record of it at the start, and its place in the report.

## Design

1. **One reading, `FrontReading`.** Id, pid, process name, class, bounds, minimized, and the title as a length
   and nothing else. Taken through the existing `windows_list` call of the run's world, so the test desk can
   answer it. The title's text never enters a log, the step history or the report (repository boundary).
2. **At the start.** The first list the run reads fills `front_at_start` next to `at_start`. The report's
   header carries it: id and process.
3. **Before every input act.** One function, `front_gate(tool, target)`, called from the dispatch for each name
   in `INPUT_TOOLS`, replaces the two comparisons of the click by label and adds the missing ones (wheel, drag,
   click by control, pointer move, read back, control act). It answers:
   - the front window is the act's target: go on;
   - the act names no window (a key press): the target is `typing_window()`, as today;
   - the front window is another one: refused, code `window_not_foreground`, with both windows by id and
     process. Nothing is sent.
   `browser_go` and an activation bring their own window to the front and are compared after, not before.
4. **Who moved the front.** When the gate refuses, the answer says whether the person acted since the run's
   last act (Motus already knows: `person not here since Motus last acted`). With the person, the run ends
   `paused_by_human` as today; without, the agent may activate its window once and repeat the act.
5. **In the report.** Each step that sent input carries `front: {id, process}`; a change of front between two
   steps is one line of the summary: step number, from, to, by the run or not.

## What this does not do

- It does not capture, read or store the content of any window.
- It does not bring a window to the front by itself before an act: an activation stays an act the agent asks for.
- It does not change the direct tools (`mouse_scroll`, `keyboard_*`) for a caller outside the agent; their own
  `window` argument stays as it is. Named here so it is not read as covered.

## Tests

- Desk test per input tool: the front window is another one, the act is refused with `window_not_foreground`
  and the world received no input call. Falsified by removing the gate call for that tool.
- The click by label keeps its two refusals (existing tests stay).
- The report of a run with a change of front between two acts holds the line and no title text.

## Proof on the real desktop (the operator's verdict)

An objective that scrolls a list in window A while a second objective, or the operator, brings window B in front
between two acts: the scroll is refused, B receives nothing, and the report names A and B by process. Run by
Motus itself on this desktop with the operator's go, from an installed build.

## Open

- Whether the gate also holds for `--read-only` navigation clicks (#394): proposed yes, same function.
- Whether one automatic activation after a refusal is wanted, or every refusal goes back to the agent.
