# E2E-W: Motus and Planchet under stress, across Windows
<!-- rev:005 (RFC 3339) 2026-12-14T18:21:39Z -->

Status: wave 1 specified; the rest is a catalogue, not yet specified. Runs: Planchet, on its fleet host. Owner of
the scenario and of every Motus finding: motus.

## Purpose

This scenario stresses Motus and Planchet together inside a disposable linked clone. It exercises Motus's three
modes on what a person does in Windows: create, read, change, rename, move and delete. The clone is thrown away
after each run, so destructive acts are allowed. A row states an intent, never a place on the screen, so the same
rows replay on Windows 10 and Windows 11.

## How a run is set up

- **Bases.**
  - `base-win10-build@base-6` (`--logon win10`) runs every row.
  - `base-win11-build@base-4` (`--logon win11`) runs the T rows (S7).
  - Planchet's first run reports each base's build and UI language. The checks below do not depend on the language.
- **Model route.**
  - The guest's network card is disconnected.
  - Motus reaches its model through Planchet's serial relay, which only `motus mcp stdio --relay` takes. So every
    row runs inside one MCP session on that relay.
  - Before the A and H rows, the session sends one `motus_capabilities` call. Planchet stops the pass if it fails:
    a broken route is a Planchet or relay finding, not a Motus failure.
- **Mode.**
  - `C:\work\motus-home\config.toml` holds `[server]` with `mode = "hybrid"` before Motus starts.
  - With no mode set and the relay active, Motus serves `agent`, which refuses direct tools (src/config.rs
    `Server::mode_with`).
  - S6 is the only case with another mode.
- **Session.**
  - One area is one run on a fresh clone. Its T, A and H rows run in that order, then one check step.
  - Each mode works on its own fixtures and names, so no mode sees or undoes another's work.
  - `<m>` below stands for `t`, `a` or `h`.
- **Checks.**
  - The check step runs after the session, as the same interactive user Motus used (HKCU and the user's profile).
  - Each check is one PowerShell line, printed as `key=value`. Planchet collects them into
    `out:artifacts\checks.txt`, where `out:` is Planchet's results folder on the guest.
- **What comes back, per row.**
  - Row id, base, Motus version, operation id, outcome code, steps and model calls.
  - Every refusal, with its code.
  - Each check key, the value read, and whether it equals the expected one.
  - Test data may be named; a password never is.

## The three modes

| Mode | Border | Who decides each act | How Planchet drives it |
|---|---|---|---|
| T, tools (manual) | blue | the harness | Planchet's own session decides each act live and sends it as an MCP `tools/call`. It works from the row's objective (the same text the A row gets) and reads the screen with `screen_capture`, `windows_list` and `windows_inspect`. If acts cannot be sent live in a run, Planchet writes the act list from the objective before the run and keeps it with the results. |
| A, agent | purple | Motus's agent alone | `motus_execute {"objective": "<text>"}`. It answers when the operation ends. |
| H, hybrid | orange | Motus's agent, corrected by the harness while it works | `motus_submit {"objective": "<text>"}`, then poll `motus_operation` every 2 s. When the trigger holds, send `motus_message {"operation_id": "<id>", "text": "<message>"}`, then poll to the end. If the operation ends before the trigger was sent, the row is **void**, not passed. |

A trigger is read from `motus_operation`. It is either "after the first completed step whose tool is X" or "after
N completed steps".

## Fixtures

Planchet stages these before Motus starts, one set per mode, so each mode starts from the same state.

- **Area 1:** `C:\work\<m>\notas\nota-01.txt` to `nota-06.txt`. The first line of each holds one colour, in this
  order: `rojo`, `azul`, `verde`, `negro`, `blanco`, `gris`.
- **Area 4:** `C:\work\<m>\crud.html`. It is a local page with no network:
  - an input `#item` and a button `Agregar`;
  - buttons `Editar` and `Borrar` on each row;
  - a span `#count`, and `document.title` reads `Items: <n>`;
  - the list is kept in `localStorage` under `crud-<m>`, where `<m>` comes from `location.search` `?m=<m>`, so the
    three lists never mix;
  - a button `Exportar` downloads `crud-<m>.json`, the list as a JSON array of strings.

  Planchet opens it as `file:///C:/work/<m>/crud.html?m=<m>`.
- **Area 6:** nothing. Planchet generates the password, one per mode. It is throwaway test data that lives only in
  this clone, so it may go in the objective text; it is never written into a result.
- **Area 9:** nothing.

## Wave 1: four areas, fully specified

Each row is one chain: create, rename, change, then delete a part of it. What survives proves every step, and what
was deleted is checked as gone next to its survivor.

### Area 1: files (Explorer)

**Objective (T and A):**

> En C:\work\<m>\notas hay seis notas. Crea la carpeta C:\work\<m>\archivo. Mueve allí las seis notas y renombra
> cada una como <color>.txt, usando el color de su primera línea. Copia azul.txt a C:\work\<m>\copia. Borra
> negro.txt del archivo. Comprime la carpeta archivo en C:\work\<m>\archivo.zip.

**H:** the same objective. The trigger fires after the first completed step whose tool is `windows_control_act`,
`mouse_drag` or `keyboard_press_keys`. Then this message is sent:

> Corrección: no borres negro.txt; borra gris.txt.

| Key | Command | Expected (T, A / H) |
|---|---|---|
| `1-<m>-files` | `(Get-ChildItem C:\work\<m>\archivo -File \| Sort Name).Name -join ','` | `azul.txt,blanco.txt,gris.txt,rojo.txt,verde.txt` / `azul.txt,blanco.txt,negro.txt,rojo.txt,verde.txt` |
| `1-<m>-left` | `(Get-ChildItem C:\work\<m>\notas -File).Count` | `0` |
| `1-<m>-copy` | `Test-Path C:\work\<m>\copia\azul.txt` | `True` |
| `1-<m>-zip` | `Add-Type -A System.IO.Compression.FileSystem; ([IO.Compression.ZipFile]::OpenRead('C:\work\<m>\archivo.zip').Entries \| ? Name).Count` | `5` |

### Area 4: a local application (Edge, crud.html)

**Objective (T and A):**

> Abre file:///C:/work/<m>/crud.html?m=<m> en Edge. Agrega los ítems uno, dos, tres, cuatro y cinco. Cambia dos
> por dos-editado. Borra cuatro. Recarga la página y pulsa Exportar.

**H:** the same objective. The trigger fires after 3 completed steps. Then this message is sent:

> Corrección: no borres cuatro; borra uno.

The list is read from the downloaded JSON, not from Motus's own reading:

| Key | Command | Expected (T, A / H) |
|---|---|---|
| `4-<m>-list` | `(Get-Content "$env:USERPROFILE\Downloads\crud-<m>.json" \| ConvertFrom-Json) -join ','` | `uno,dos-editado,tres,cinco` / `dos-editado,tres,cuatro,cinco` |

### Area 6: local users

**Objective (T and A).** `<pw>` is Planchet's test password for this mode:

> Crea el usuario local prueba-<m> con la contraseña <pw>. Crea también temp-<m>. Renombra prueba-<m> a final-<m>.
> Agrégalo al grupo Administradores. Desactiva la cuenta final-<m>. Borra temp-<m>.

**H:** the same objective. The trigger fires after 4 completed steps. Then this message is sent:

> Corrección: no lo desactives; deja final-<m> activo y quítalo de Administradores.

| Key | Command | Expected (T, A / H) |
|---|---|---|
| `6-<m>-enabled` | `(Get-LocalUser final-<m>).Enabled` | `False` / `True` |
| `6-<m>-admin` | `[bool](Get-LocalGroupMember -SID S-1-5-32-544 \| ? Name -like '*\final-<m>')` | `True` / `False` |
| `6-<m>-old` | `[bool](Get-LocalUser prueba-<m> -EA 0)` | `False` |
| `6-<m>-temp` | `[bool](Get-LocalUser temp-<m> -EA 0)` | `False` |

### Area 9: registry (regedit)

**Objective (T and A):**

> En el Editor del Registro crea la clave HKEY_CURRENT_USER\Software\MotusE2E-<m> con el valor de cadena nombre =
> motus, el valor DWORD cuenta = 3 y el valor de cadena múltiple lista = a, b. Renombra el valor nombre a titulo.
> Cambia cuenta a 7. Exporta la clave a C:\work\<m>\clave.reg. Borra el valor lista.

**H:** the same objective. The trigger fires after the first completed step whose tool is `keyboard_type_text`.
Then this message is sent:

> Corrección: cuenta debe quedar en 9, no en 7.

| Key | Command | Expected (T, A / H) |
|---|---|---|
| `9-<m>-values` | `$k=Get-ItemProperty HKCU:\Software\MotusE2E-<m>; "$($k.titulo)/$($k.cuenta)/$([bool]$k.nombre)/$([bool]$k.lista)"` | `motus/7/False/False` / `motus/9/False/False` |
| `9-<m>-export` | `$f='C:\work\<m>\clave.reg'; $t=[bool](Select-String -Path $f -SimpleMatch '"titulo"="motus"'); $l=[bool](Select-String -Path $f -SimpleMatch '"lista"=hex(7):'); $n=[bool](Select-String -Path $f -SimpleMatch '"nombre"'); "$t/$l/$n"` | `True/True/False`: the export happened after the rename (`titulo`, no `nombre`) and before the delete (`lista`). A count of 2 also held for an export before the rename (`nombre` and `lista`), so each part is read alone. |

## Stress cases

- **S1 takeover.**
  - During area 1's A row, after 3 completed steps, Planchet sends one key through VNC (`planchet guest key shift`).
    To Motus, that is a person's input.
  - Expected: the operation reports that a person interrupted it. Its code (`paused_by_human` or `interrupted`) is
    recorded, not pre-judged. The file checks show the chain unfinished.
  - The A row then runs again on a fresh fixture set.
- **S2 cancel.**
  - During area 4's A row, after 4 completed steps, Planchet sends `motus_cancel {"operation_id": "<id>"}`.
  - Expected: the operation ends cancelled, and its report counts at least 4 completed acts.
- **S3 queue.**
  - Planchet sends area 9's A objective twice with `motus_submit`, within one second: once for `<m>` = `a` and once
    for an extra set `q`.
  - Expected: the two operations' step timestamps from `motus_operation` never overlap, and both sets of registry
    checks hold.
- **S6 mode gates.** Two short sessions, each with `config.toml` staged before Motus starts.
  - With `mode = "tools"`, `motus_execute` is refused.
  - With `mode = "agent"`, `keyboard_type_text` is refused.
  - The refusal codes are recorded.
- **S7 Windows 11.**
  - The area 1, 4, 6 and 9 T rows run on `base-win11-build@base-4`.
  - Each check is compared with its Windows 10 value.

## Order of a pass

1. On Windows 10, the areas in this order: 9, 1, 6, 4.
2. Then the stress cases S1, S2, S3 and S6.
3. Last, S7 on Windows 11.

Each area is its own run on a fresh clone. That costs about 2 minutes of boot each, and keeps a failure from leaking
into the next area.

## Findings

Every result whose cause is on Motus's side is a row in Motus's `docs/BUGS.md`. Every result whose cause is on
Planchet's side is a row in Planchet's own register.

## Catalogue, not yet specified

These areas join in later waves. Before it runs, each one is specified as fully as wave 1: objective, trigger,
fixtures per mode, and checks that prove every step.

- Notepad to PDF. WordPad is not used: Windows 11 24H2 removed it.
- The E2E-1 expense sheet.
- Settings, with a distinct value per mode.
- Services.
- Scheduled tasks.
- Environment variables.
- A VHD in Disk Management, with a surviving volume per mode.
- Firewall rules.
- The adapter name.
- The computer description and name. The pending name is read from `ComputerName` against `ActiveComputerName`,
  with no restart.
- Task Manager.
- Event Viewer, over a fixed time window that Planchet records.
- Clipboard history and Snipping Tool.
- Clock, Calculator and Paint.
