# Motus lab: one task, three modes
<!-- rev:001 (RFC 3339) 2026-12-14T18:15:19Z -->

The operator asked for this lab on 2026-12-14. Each task is written once and run three ways on the same virtual
machine:

- **manual:** the harness drives Motus's tools;
- **agent:** Motus's own agent carries out the whole objective;
- **hybrid:** Motus's agent gets a short brief and works out part of it, and the harness gives it the rest of the
  context while it runs.

Each run is kept beside the others, so two things can be compared:

- which mode suits which kind of task;
- how each mode changes as Motus changes.

The folder is versioned with Motus and stays.

## Where it runs

Only in a disposable clone on the VM host planchet manages, never on a person's own desktop. Planchet runs the lab.

From [docs/E2E-W](../docs/e2e/windows-scenario.md) ("How a run is set up") the lab takes:

- the base `base-win10-build@base-6`. Windows 11 is not in the lab yet.
- the serial relay to the model, with `motus mcp stdio --relay`;
- `C:\work\motus-home\config.toml` holding `[server]` / `mode = "hybrid"`, which offers both the direct tools and the
  objectives;
- the check step, run as the interactive user and written to `out:artifacts\checks.txt`.

It does **not** take E2E-W's H rows: their triggers, their correction messages ("Corrección: …") and their H
expected values do not apply here.

**The Motus under test** is one GitHub release. The record names that release's tag and the sha256 of its
`motus.exe`, as launched in the guest.

**The harness** is the Claude session that drives the relay's MCP session. It decides each act in manual mode and
sends the hybrid context.

## A pass

1. A pass is one clone per task, in this order: `registro`, `notas`, `usuarios`, `crud`.
2. Before Motus starts, stage the fixtures for all three letters `t`, `a` and `h` (see *Fixtures*).
3. Open one MCP session on the relay, then send `motus_capabilities`. If it fails, the pass stops: that is a relay
   finding, and no record is written.
4. Run the modes in the order manual, agent, hybrid, each on its own letter.
5. Between modes, close every window the previous mode opened. regedit also keeps the last key it showed: before
   the next mode, set `HKCU\Software\Microsoft\Windows\CurrentVersion\Applets\Regedit` `LastKey` to an empty
   string.
6. After hybrid, close the MCP session and run every check for `t`, `a` and `h` once.
7. Write one record per mode (see *A run record*).

A mode that cannot start for a planchet or relay reason gets no record; log it in planchet's register. A mode that
starts always gets its record, whatever it ends with.

One run per mode is a sample, not a measure. The same task is run again on each later version, and the records are
read side by side.

## The three modes

| Mode | Letter | Who decides each act | How it is driven | Ends |
|---|---|---|---|---|
| manual | `t` | the harness | The harness reads the screen and decides each act itself, sending one MCP `tools/call` per act (`windows_list`, `windows_inspect`, `screen_capture`, `windows_control_act`, `keyboard_*`, `mouse_*`). It works toward `objective`. | `done` when the harness believes the objective is reached; `stopped` at 150 tool calls or 20 minutes; `blocked` when a refusal or the screen leaves no way on. |
| agent | `a` | Motus's agent alone | `motus_execute {"objective": "<objective>"}`. Nothing is sent while it runs. | When the call answers. |
| hybrid | `h` | Motus's agent, given the rest by the harness | 1. `motus_submit {"objective": "<hybrid.brief>"}`. 2. Poll `motus_operation` every 2 s. 3. After the first completed step, send `motus_message {"operation_id": "<id>", "text": "<hybrid.context>"}` once. 4. Poll until the end. | At a terminal status. After 20 minutes, `motus_cancel`, and the record's code is the cancel's. |

How the text is sent:

- Every string is sent as TOML decodes it: `\\` becomes `\`.
- `<m>` is replaced by the mode's letter everywhere: objectives, context, keys and commands.
- `<pw>` is planchet's throwaway password for the mode: 16 characters, with upper case, lower case and digits. It
  lives only in the clone and goes into no record.

A hybrid run whose operation ends before the context is sent is **void**. Its record says so, in `code`.

**Why hybrid sends its context instead of answering questions.** A plain objective tells Motus's agent not to ask
(`src/agent.rs`, the system prompt). Its `ask_clarification` tool is offered only under a `mission/1` contract
(`src/tools.rs`, `allow_clarification`). `message_caller` does not pause the run. So Motus cannot ask the harness
for what is missing yet. Once that lands (BACKLOG M-65), hybrid becomes: Motus asks, the harness answers.

## Fixtures

Planchet copies these for each letter before Motus starts:

| Task | Source in this folder | Goes to |
|---|---|---|
| `notas` | [fixtures/notas/](fixtures/notas/) | `C:\work\<m>\notas\` |
| `crud` | [fixtures/crud.html](fixtures/crud.html) | `C:\work\<m>\crud.html` |
| `usuarios`, `registro` | nothing | — |

About the files:

- **notas:** six files, `nota-01.txt` to `nota-06.txt`. Each is UTF-8 without a BOM. Line 1 is exactly one
  colour, and line 2 is `nota NN`.
- **crud.html:** has not been opened in a browser yet. Planchet's first pass is its first test:
  1. Open the page.
  2. Add an item.
  3. Reload the page.
  4. Click *Exportar*.

  The task is valid only after those four steps were seen working.

## A task file

`tasks/<id>.toml`, one per task:

```toml
id = "notas"
title = "..."
objective = "..."        # manual and agent; every fact in it; <m> replaced
[hybrid]
brief = "..."            # what the result is, without the facts the context carries
context = "..."          # one message, sent after the first completed step
[[check]]
key = "1-<m>-files"
command = "..."          # one Windows PowerShell 5.1 line
expected = "..."         # the same for the three modes
```

Every fact in `objective` is either in `hybrid.brief` or in `hybrid.context`, so a hybrid run can reach the same
expected values.

### How a check is read

- A check reads the result from Windows, never from Motus's report.
- The value is the command's standard output, trimmed.
- If the command throws, the value is `ERROR:<exception type name>`.
- `matched` means the value equals `expected` exactly, string for string.

## A run record

The file is `runs/<YYYY-MM-DD>-<tag>/<task>-<mode>.toml`, from [runs/TEMPLATE.toml](runs/TEMPLATE.toml):

- `<YYYY-MM-DD>` is the UTC date the pass started.
- `<tag>` is the release tag without its leading `v`.
- `<mode>` is the word, not the letter.

For example: `runs/2026-12-15-0.3.6-rc.29/notas-manual.toml`.

Planchet copies the records out of the guest before the clone is thrown away. The records of one pass go into one
branch and one pull request (`sounding feature lab-<date> --kind test`).

A record holds counts, codes, ids and the task's check values. It never holds:

- typed text;
- screen content;
- a window title;
- a password.

## Findings

A result whose cause is on Motus's side becomes a row in Motus's `docs/BUGS.md`, naming the record. A cause on
planchet's side goes to planchet's own register.

## Tasks

| Task | E2E-W area | What it exercises |
|---|---|---|
| [registro](tasks/registro.toml) | 9 | regedit: a key, three value kinds, rename, change, export, delete |
| [notas](tasks/notas.toml) | 1 | Explorer: a folder, a move, a rename by content, a copy, a delete, a zip |
| [usuarios](tasks/usuarios.toml) | 6 | Local users: create, rename, group, disable, delete |
| [crud](tasks/crud.toml) | 4 | Edge: a local page, add, edit, delete, reload, export |

What the checks cannot tell apart:

- **usuarios:** a run that creates `final-<m>` directly, without ever creating `prueba-<m>`, passes. The record's
  step count shows whether that happened.

## Results

One line per task, mode and release, filled from the records once a pass is merged.

| Task | Mode | Release | Code | Checks matched | Steps | Model calls |
|---|---|---|---|---|---|---|
