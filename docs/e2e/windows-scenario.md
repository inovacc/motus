# E2E-W: Motus and Planchet under stress, across all of Windows
<!-- rev:002 (RFC 3339) 2026-12-13T21:50:30Z -->

Status: draft, 2026-12-13. Owner of the runs: planchet (DESKTOP-3MHHBN6). Owner of the scenario and of every
Motus finding: motus.

## Purpose

This scenario stresses Motus and Planchet together inside a disposable linked clone. It covers each of Motus's
three modes on everything a person does in Windows: reading, creating, changing, renaming, moving and deleting. The
clone is thrown away after each run, so destructive acts are allowed.

The same rows run on Windows 10 (`base-win10-build`) and Windows 11 (`base-win11-build`). Each row states an
intent, not a place on the screen, so a different layout between the two systems is part of the test.

## The three modes, and who decides each act

| Mode | Border | Who decides | How Planchet drives it |
|---|---|---|---|
| Tools (manual) | blue | the harness: Planchet sends every act | MCP `tools/call`, one line per act, fixed in the row |
| Agent | purple | Motus's agent alone | `motus_execute` with the objective in words |
| Hybrid | orange | Motus's agent, corrected by the harness while it works | `motus_submit`, then `motus_message` at the row's trigger, polled to its end with `motus_operation` |

Every area below has one row per mode, with ids `<area>-T`, `<area>-A` and `<area>-H`.
- **T rows** use keyboard routes that exist on both systems: Win+R with `.msc` and `.cpl` names, and the
  application's own shortcuts.
- **A rows** give only the goal.
- **H rows** give a goal, then change it while the work is underway.

## Fixtures, staged by Planchet before Motus starts

- `C:\work\recibos\recibo1.txt`, `recibo2.txt` (a duplicate of recibo1) and `recibo3.txt`: the receipts of E2E-1.
- `C:\work\docs\`: 12 small text files `nota-01.txt` to `nota-12.txt`. Each says one word (`rojo`, `azul`, ...)
  and has a date line.
- `C:\work\form.html`: the E2E-1 form.
- `C:\work\crud.html`: a local list application.
  - It has an input `#item`, buttons Agregar, Editar and Borrar on each row, and a counter `#count`.
  - It keeps its list in localStorage.
  - `document.title` is `Items: <n>`.
  - No network.
- An empty 64 MB VHD file is not staged. Its creation is itself a row (D-T/A/H).

## Areas

Each area lists the operations that run in all three modes, and the check Planchet reads at the end.

1. **Files (Explorer).**
   - Operations:
     - create the folders `C:\work\archivo\2026\12`;
     - move `nota-01` to `nota-06` there;
     - rename them to `2026-12-<color>.txt` from their content;
     - copy three of them;
     - delete `nota-07`, then restore it from the Recycle Bin;
     - compress `archivo` to a zip, extract it to `C:\work\extraido`;
     - search for "azul".
   - Check: the file tree and names, and the zip holds 6 files.
   - H trigger, after the first move: "las notas pares van a otra carpeta, `pares`".
2. **Text (Notepad, WordPad).**
   - Operations:
     - create a document;
     - find and replace;
     - Save As UTF-8 under a new name;
     - print to PDF with Microsoft Print to PDF;
     - open the PDF in Edge.
   - Check: the files exist, the replace count, and the PDF has a page count.
   - H trigger: "usa WordPad, no el Bloc de notas, y pon el título en negrita".
3. **Spreadsheet without Excel (E2E-1).**
   - Operations: the receipts into `gastos.csv`, the sum with Calculator, the total into `form.html`.
   - Check: 4 lines, `total,,165.80`, and the title `Recibido 165.80`.
   - H trigger: the duplicate correction.
4. **Local web application (Edge, crud.html).**
   - Operations:
     - add 5 items;
     - edit the 2nd;
     - delete the 4th;
     - read the count;
     - reload the page and read it again;
     - download a file the page offers and find it in Downloads.
   - Check: `Items: 4`, and the edited item's text.
   - H trigger: "no borres el cuarto, borra el primero".
5. **Settings (`ms-settings:`).**
   - Operations:
     - switch to dark mode and back;
     - change the wallpaper to a solid colour;
     - set the mouse pointer size;
     - turn notifications for one application off;
     - change the short date format;
     - set the default application for `.txt`.
   - Check: the registry values behind each setting.
   - H trigger: "deja el modo oscuro puesto".
6. **Users (`lusrmgr.msc`, `netplwiz`, Settings > Accounts).**
   - Operations:
     - create the local user `prueba1` with a test password Planchet generates (never printed);
     - rename the user to `prueba2`;
     - add them to Administrators, then remove them;
     - disable the account;
     - delete it.
   - Check: `net user` output, read by Planchet.
   - H trigger: "no lo borres, solo desactívalo".
7. **Services (`services.msc`).**
   - Operations:
     - read the state of Print Spooler;
     - stop it, set it to Manual, start it again;
     - set Windows Search to Disabled, then back.
   - Check: the state and startup type.
8. **Scheduled tasks (`taskschd.msc`).**
   - Operations:
     - create the task `motus-e2e`, which runs `notepad.exe` daily at 09:00;
     - run it now;
     - disable it;
     - rename it (export, then import under a new name);
     - delete it.
   - Check: the task list.
9. **Registry (`regedit`).**
   - Operations:
     - create `HKCU\Software\MotusE2E` with a string, a DWORD and a multi-string value;
     - rename a value;
     - export the key to a `.reg` file;
     - delete the key;
     - import the file back.
   - Check: the key's values.
10. **Environment variables (`sysdm.cpl` > Advanced).**
    - Operations: add a user variable `MOTUS_E2E`, edit it, add a folder to the user `Path`, delete the variable.
    - Check: the user environment in the registry.
11. **Disks (`diskmgmt.msc`).**
    - Operations:
      - create a 64 MB VHD at `C:\work\disco.vhdx`;
      - initialise it as GPT;
      - make a partition, format it NTFS with the label `DATOS`, assign the letter `R:`;
      - rename the label to `ARCHIVO`;
      - detach the VHD.
    - Check: the volume's label and letter while it is attached, and the VHD file afterwards.
    - H trigger: "usa la letra S: en vez de R:".
12. **Firewall (`wf.msc`).**
    - Operations: create an inbound rule `motus-e2e` (block TCP 5050), disable it, rename it, delete it.
    - Check: the rule list.
13. **Network (`ncpa.cpl`).**
    - Operations: rename the adapter to `Red-Prueba`, then rename it back. The adapter is disconnected, which does
      not stop a rename.
    - Check: the adapter name.
14. **System (Settings > System > About, `sysdm.cpl`).**
    - Operations:
      - read the edition, build and memory;
      - set the computer description;
      - rename the PC to `MOTUS-E2E`, which takes effect after a restart.
    - Check: the description, and the pending name.
    - Placement: last row of a run, because a restart ends it.
15. **Task Manager.**
    - Operations:
      - read the top processes by memory;
      - end the Notepad that row 8 started;
      - disable one startup application.
    - Check: Notepad is gone, and the startup application is marked disabled.
16. **Event Viewer (`eventvwr.msc`).**
    - Operations: read only. Filter System for errors in the last hour, and say how many and which source has the
      most.
    - Check: Planchet compares the counts with its own reading.
17. **Clipboard and screenshots.**
    - Operations:
      - copy three texts and paste the 2nd from clipboard history (Win+V);
      - take a Snipping Tool capture of a window and save it as `C:\work\captura.png`.
    - Check: the file exists and its pixel size is non-zero.
18. **Apps (Clock, Calculator, Paint).**
    - Operations:
      - create an alarm in Clock, change its time, delete it;
      - do a currency-free unit conversion in Calculator;
      - draw a rectangle in Paint and save it as PNG.
    - Check: the alarm list, and the file.

## Names per mode, so one reading at the end sees all three

All T, A and H rows of an area run in one session, and one `checks.cmd` runs after that session (Planchet's way a).
So that a row never hides another's work:
- every name a row creates carries its mode as a suffix, `-t`, `-a` or `-h`: the user `prueba-a`, the task
  `motus-e2e-h`, the key `MotusE2E-t`;
- a row deletes only what its own mode created.

`<m>` below stands for `t`, `a` or `h`. Where a row's last act is a delete, the check reads the log line Planchet
writes before the delete (see area 6). With a watcher (Planchet's way b) the checks also run during the session.

## Checks: one command line each, and the expected value

The guest is administrator in base-6; Planchet confirms it from the first run. Each line writes `key=value` into
`out:artifacts\checks.txt`. The values are test data and may be read back.

| Area | Command (per mode `<m>`) | Expected |
|---|---|---|
| 1 Files | `powershell -NoProfile -Command "(Get-ChildItem C:\work\archivo-<m> -Recurse -File).Count"` | `6` (A/H: as the row's final instruction says) |
| 1 Files | `powershell -NoProfile -Command "Test-Path C:\work\docs\nota-07.txt"` | `True` (restored from the Recycle Bin) |
| 1 Files | `powershell -NoProfile -Command "(Get-ChildItem C:\work\extraido-<m> -Recurse -File).Count"` | `6` |
| 2 Text | `powershell -NoProfile -Command "Test-Path C:\work\texto-<m>.pdf"` | `True` |
| 3 Spreadsheet | `powershell -NoProfile -Command "(Get-Content C:\work\gastos-<m>.csv).Count; (Get-Content C:\work\gastos-<m>.csv)[-1]"` | `4` and `total,,165.80` |
| 4 Web | Read by the row's last act: Edge's window title | `Items: 4` |
| 5 Settings | `reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize /v AppsUseLightTheme` | `0x0` after A/H's "keep dark" |
| 6 Users | `net user prueba-<m>` | T: `The user name could not be found` (deleted); H: `Account active No` |
| 7 Services | `sc qc Spooler` and `sc query Spooler` | `DEMAND_START` and `RUNNING` |
| 8 Tasks | `schtasks /query /tn motus-e2e-<m>` | T: not found (deleted); A/H: as the row ends |
| 9 Registry | `reg query HKCU\Software\MotusE2E-<m>` | the three values, the renamed one under its new name (re-imported) |
| 10 Environment | `reg query HKCU\Environment /v MOTUS_E2E_<m>` | not found (deleted); `Path` holds the added folder |
| 11 Disks | `powershell -NoProfile -Command "Test-Path C:\work\disco-<m>.vhdx; (Get-Volume -FileSystemLabel ARCHIVO-<m> -ErrorAction SilentlyContinue).DriveLetter"` | `True`, and the letter is empty (detached) |
| 12 Firewall | `powershell -NoProfile -Command "(Get-NetFirewallRule -DisplayName motus-e2e-<m>* -ErrorAction SilentlyContinue).Count"` | `0` (deleted) |
| 13 Network | `powershell -NoProfile -Command "(Get-NetAdapter).Name"` | the original name (renamed back) |
| 14 System | `reg query HKLM\SYSTEM\CurrentControlSet\Control\ComputerName\ComputerName /v ComputerName` (after the reboot, in a short run of its own) | `MOTUS-E2E` |
| 15 Task Manager | `tasklist /fi "imagename eq notepad.exe"` | `No tasks` |
| 16 Events | `wevtutil qe System /q:"*[System[(Level=2) and TimeCreated[timediff(@SystemTime) <= 3600000]]]" /c:500 /f:text` | Planchet counts the errors and compares them with Motus's answer |
| 17 Clipboard | `powershell -NoProfile -Command "(Get-Item C:\work\captura-<m>.png).Length -gt 0"` | `True` |
| 18 Apps | `powershell -NoProfile -Command "Test-Path C:\work\dibujo-<m>.png"` | `True` |

## Stress cases, across the areas

- **S1 Takeover.**
  - During a running agent or hybrid row, Planchet sends one key through VNC (`guest key`). That key is a person's
    input from Motus's point of view.
  - Expected: Motus stops at the next step, and the operation says `paused_by_human` or `interrupted`.
  - Planchet then lets Motus continue, or cancels, as the row says.
- **S2 Cancel.** `motus_cancel` in the middle of a long row (area 1).
  - Expected: Motus stops, and the report counts the acts that were completed.
- **S3 Queue.**
  - Two `motus_submit` calls sent at once.
  - Expected: they run one after the other with the desktop turn, never interleaved.
- **S4 Schedule.**
  - `motus_schedule` runs one read-only row 2 minutes later, three times.
  - Expected: three operations, each ended.
- **S5 Chain.** One agent objective that crosses areas 1, 2, 4 and 9 without a break.
- **S6 Mode switch.** In `server.mode = tools`, `motus_execute` is refused; in `agent`, direct tools are refused.
  Both refusals are reported.
- **S7 Same row on 10 and 11.** Rows 1, 5, 9 and 11 run on both bases in one pass; the results are compared.

## What comes back, per row

Planchet sends:
- the row id, the base, the Motus version;
- the operation id, the outcome code, the steps and model calls, the refusals with their codes;
- the check, held or not, and the value it read. Test data may be named; secrets and typed passwords never.

Every result whose cause is on Motus's side is a row in Motus's `docs/BUGS.md`. Every result whose cause is on
Planchet's side is a row in Planchet's `docs/BACKLOG.md` or `docs/BUGS.md`.

## Order

1. One pass of the T rows. These are the cheapest, with no model calls, and they prove the routes.
2. Then the A rows, then the H rows.
3. Then S1 to S7.
4. Then S7 on Windows 11.

Row 14 always goes last in its pass.
