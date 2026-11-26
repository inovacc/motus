# Motus commands

Written by `motus commands` from the program's own command tree; a test fails when this
page and the tree differ. To change it, change the command and run
`cargo run -p cli -- commands` into this file.

## `motus run`

Serve the MCP tools on 127.0.0.1 until Ctrl+C or Quit in the tray menu

| Option | What it does |
|---|---|
| `--no-tray` | Run without the notification-area icon and its menu |

## `motus status`

Say whether a Motus server listens on the configured port; exit code 0 yes, 1 no

## `motus doctor`

Check what Motus needs from this Windows session

## `motus config`

Show the configuration in effect and where it lives

## `motus mcp stdio`

Serve the MCP tools over stdin and stdout to the process that started this one

## `motus mcp setup`

Register the endpoint with Claude Code; the token is never printed

## `motus build`

Run Cargo under the build governor: jobs capped, target directory under one root, one record per run

| Option | What it does |
|---|---|
| `--jobs` | Ask for at most N compile jobs; the lower of N and the cap (jobs in build.toml) is used. Give it before the Cargo arguments, which are passed untouched |
| `<cargo_args>` | The Cargo arguments. A first word that is not a flag is the Cargo command (test, check, clippy); a flag first, or nothing, means the command is build (--release runs cargo build --release) |

## `motus commands`

Print this program's commands as the Markdown of docs/COMMANDS.md
