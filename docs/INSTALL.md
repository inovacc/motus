# Installing Motus
<!-- rev:019 (RFC 3339) 2026-12-12T02:03:45Z -->

Motus is one program, `motus.exe`, for 64-bit Windows 10 and 11. It needs no administrator rights and no
installer. Pick one of the three ways below.

## 1. PowerShell (the released program)

```powershell
irm https://raw.githubusercontent.com/inovacc/motus/main/scripts/install.ps1 | iex
```

The script:

1. asks GitHub for the latest release of `inovacc/motus`;
2. downloads `motus.exe` and `motus.exe.sha256` from it;
3. compares the SHA-256 of what it downloaded with the published one, and stops if they differ;
4. puts `motus.exe` in `%LOCALAPPDATA%\Programs\Motus` and that folder first on your user `PATH`, and warns when
   `motus` in a terminal still answers from another copy;
5. when a Motus is running from that folder, moves the running file aside (`motus.exe.<date>.bak`), puts the new one
   in its place and runs `motus restart`: the running Motus quits as *Salir de Motus* does and the new one starts.
   A Motus running from another folder is named; with `-UpdateRunning` it is replaced and restarted the same way.
   With `-Autostart`, Motus starts when you sign in.

Open a new terminal afterwards so `PATH` is read again. To read the script before running it, or to choose a
version or a folder:

```powershell
irm https://raw.githubusercontent.com/inovacc/motus/main/scripts/install.ps1 -OutFile install.ps1
.\install.ps1 -Version v0.3.5 -InstallDir C:\Tools\Motus
```

The program is not code-signed. Windows SmartScreen may warn the first time you open it by double click;
"More info", then "Run anyway", starts it. Check the SHA-256 first if you downloaded it by hand:

```powershell
(Get-FileHash .\motus.exe -Algorithm SHA256).Hash
```

## 2. Cargo (built on your machine)

You need a current stable Rust toolchain with the MSVC target (<https://rustup.rs>) and the Visual Studio
C++ build tools.

```powershell
cargo install --git https://github.com/inovacc/motus --locked cli
```

The package is named `cli`; the program it installs is `motus.exe`, in `%USERPROFILE%\.cargo\bin`.
Motus is not on crates.io.

## 3. From a clone

```powershell
git clone https://github.com/inovacc/motus
cd motus
cargo build --release -p cli
.\target\release\motus.exe doctor
```

## After installing

```powershell
motus doctor      # checks the Windows session: desktop, input, capture, recording
motus run         # serves the tools on 127.0.0.1 and shows the tray icon
motus mcp setup   # registers the server with Claude Code
motus config      # the configuration in effect and where its file lives
```

Double-clicking `motus.exe` is `motus run` without a console window: only the tray icon appears. Its menu, in
Spanish for now, opens the panel (*Abrir el panel de Motus*), takes the platform credential (*Credencial de la
plataforma…*), updates Motus (*Buscar actualizaciones*), pauses the agents (*Pausar agentes*) and quits (*Salir de
Motus*).

There is one Motus per Windows user. Started again while one runs, it starts nothing more. `motus mcp stdio`,
which an MCP client launches, sends every call to that Motus and starts it in the notification area when none
is running; with `--own-engine` it starts none and, with no Motus up, works on its own as before.

Motus's own agent (`motus do`, and the `motus_execute` tool) needs a credential:
[CREDENTIAL.md](CREDENTIAL.md). The desktop tools work without one.

## Starting with Windows

```powershell
motus autostart on      # starts this motus.exe (motus run) when you sign in; no administrator rights
motus autostart         # says whether it does, and which program
motus autostart off
```

It is one value, `Motus`, under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Updating a running Motus

*Buscar actualizaciones* in the tray menu, or `motus update`, asks the releases of `inovacc/motus` for a newer
Motus. When there is one it downloads `motus.exe`, checks it against the published SHA-256, renames the running
program to `motus.exe.<version>.bak`, puts the new one at its name and runs `motus restart` from it. `motus update
--check` only says whether one exists.

`motus restart`, run from the new program, asks the Motus that is running to quit (over its control pipe, as
*Salir de Motus* does) and starts the new one in its place. A Motus older than 0.2.1 does not quit on request:
quit it from its tray icon once. `motus serve`, the command's name before 0.1.0, still starts the server with a
notice until 2027-01-31.

Optional: `ffmpeg` on `PATH` lets Motus keep an MP4 of each action.

## Where Motus keeps things

| What | Where |
|---|---|
| Configuration, the sealed credential, the local database | `%LOCALAPPDATA%\Motus` |
| The AutoItX library a lone `motus.exe` unpacks | `%LOCALAPPDATA%\Motus\autoitx` |
| The program, when installed by the script | `%LOCALAPPDATA%\Programs\Motus` |

`motus config` prints the exact paths on your machine.

Motus 0.2 and earlier kept their data in `%APPDATA%\motus`. The first time a newer Motus starts, it copies from there
what `%LOCALAPPDATA%\Motus` lacks (a file already there is kept as it is), notes what it did in
`%LOCALAPPDATA%\Motus\carried-over.txt`, and no longer reads the old folder; `motus status` names it while it
exists. Delete it once you no longer need it.

## Updating

Run the install script again, or `cargo install --git https://github.com/inovacc/motus --locked --force cli`.
Stop Motus first (tray menu, *Salir de Motus*): Windows does not replace a running program.

## Removing

Quit Motus (*Salir de Motus*), delete `motus.exe` (or `cargo uninstall cli`), remove its folder from your user `PATH`, and delete
`%LOCALAPPDATA%\Motus` (and `%APPDATA%\motus`, left by Motus 0.2 and earlier) if you also want its data and the stored credential gone.
