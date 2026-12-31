# Motus commands

Written by `motus commands` from the program's own command tree; a test fails when this
page and the tree differ. To change it, change the command and run
`cargo run -p cli -- commands` into this file.

## `motus`

Windows desktop automation for AI agents, with the person's own input always first. Start with `motus do "<objective>"`: Motus's own agent carries it out, and no MCP connection is needed

## `motus do`

Give Motus an objective, here, without any other program. It answers when the objective ended

| Option | What it does |
|---|---|
| `<objective>` | What you want done, in your words. To keep a picture of a window, name its file in the objective: an absolute path on a fixed disk of this computer, ending in .png, of a file that does not exist yet |
| `--read-only` | Motus may look and answer but changes nothing |
| `--browse` | Only read, but may open web addresses and go back and forward in a browser window |
| `--navigate` | With --read-only, may still open a link, a tab, a list item or a tree item to read what is behind it; each such click is marked in the report |
| `--clipboard-secret` | The clipboard holds a secret you put there (a password): a paste goes only into a password field |
| `--paste-file` | A file whose text Motus puts on the clipboard for the objective to paste with ctrl+v, so a text longer than an objective may be is never typed into it; the text the clipboard held is put back after the run (an image or files on it are not) |
| `--vision-route` | The route this objective's pictures of the screen are read by: anthropic/fast, medium, smart or max. Not given: [ai] vision_model, else [ai] model |
| `--agent` | The agent to carry it out, by name. Not given: Motus picks one |
| `--queue-ms` | How long, in milliseconds, the objective waits for the desktop when another program is using it (0 to 960000). Not given: 16 minutes |
| `--max-tokens` | The most tokens the objective may spend on the model, 1000 to 2000000. Not given: 200000 |
| `--timeout-ms` | The most time the objective may take, in milliseconds, 1000 to 600000. Not given: 180000 |
| `--max-steps` | The most requests to the model, 1 to 40. Not given: 24, or the chosen agent's own cap |
| `--urgent` | Ahead of the objectives waiting for the desktop, behind an urgent one that came first; the one running is not cut. For when the person is waiting for the answer |
| `--job` | Run inside the job `motus queue join` gave: the objective does not wait in line again, and the desktop stays held for the next objective of the same job |
| `--operator-asked` | The operator's own words asking for this objective now, as they said them: it starts while they are at the computer, each act waits only for their hands to be off for 3 s, and the words are kept in its record. Only for an objective they asked for |

## `motus queue join`

Wait in line for the desktop and print a job when the turn is yours. Every `motus do --job <job>` then runs inside it, one after another, and no other application gets the desktop in between. It ends with `motus queue leave`, or by itself after five minutes with no objective

| Option | What it does |
|---|---|
| `--app` | The name of the application, as the others see it in the line (at most 48 characters) |
| `--wait-ms` | How long, in milliseconds, to wait in line (0 to 960000). Not given: 16 minutes |

## `motus queue leave`

End a job: the next application in line has the desktop at once

| Option | What it does |
|---|---|
| `<job>` | The job `motus queue join` printed |

## `motus queue list`

Who holds the desktop and who waits, in order

## `motus quiz`

Read the question in front, read-only, into today's quiz folder (quiz\<date>\<NNN>.md in the data folder). Motus never chooses or suggests an answer; `motus quiz answer` selects the option you name. Exit code 0 read, or no question on the page; 1 nothing written

## `motus quiz answer`

Select the option you name on the question motus quiz read last today: its label (A, b, C)) or its whole text, exactly. The page is read again first and must be the same question. Nothing is sent. Exit code 0 the option was seen selected, 1 otherwise

| Option | What it does |
|---|---|
| `<choice>` | The option's label, or its whole text |

## `motus run`

Serve the MCP tools on 127.0.0.1 until Ctrl+C or Quit in the tray menu

| Option | What it does |
|---|---|
| `--no-tray` | Run without the notification-area icon and its menu |

## `motus status`

Say whether a Motus server listens on the configured port, its mode, and this program's version and file beside the running Motus's; exit code 0 yes, 1 no

## `motus doctor`

Check what Motus needs from this Windows session

## `motus update`

Whether a newer Motus is published; without --check, put it in place of this program and restart the running Motus from it. Exit code 0 up to date or updated, 1 a newer one exists (--check)

| Option | What it does |
|---|---|
| `--check` | Only say whether a newer one exists; change nothing |

## `motus restart`

Quit the Motus that is running and start this program in its place, as after an update. Exit code 0 started, 1 the running Motus is too old to quit on request

## `motus autostart`

Whether Motus starts when you sign in to Windows (the user's Run key, no administrator rights). Without an action, the state

## `motus autostart on`

Start this program, `motus run`, when you sign in

## `motus autostart off`

Do not start Motus when you sign in

## `motus autostart status`

Say whether it starts, and which program

## `motus keycast`

The keys pressed, shown near the bottom of the screen (on unless hidden here). Without an action, the state

## `motus keycast show`

Show what Motus types and does on controls, not the person's keys (the default)

## `motus keycast hide`

Hide them until `motus keycast show`

## `motus keycast capture`

Whether they appear in screen captures and recordings (off by default)

| Option | What it does |
|---|---|
| `<state>` | on to let captures and recordings hold them, off to keep them out |

## `motus keycast status`

Say whether they are shown and whether captures hold them

## `motus grid`

The grid Motus names places by, shown over the window in front with the cell it acts in lit (off unless shown here). Without an action, the state

## `motus grid show`

Show it on the screen; a running Motus takes it within a second

## `motus grid hide`

Hide it (the default)

## `motus grid status`

Say whether it is shown

## `motus targets`

The component Motus is about to act on, outlined just before each act (off unless shown here). Without an action, the state

## `motus targets show`

Show it on the screen; a running Motus takes it within a second

## `motus targets hide`

Hide it (the default)

## `motus targets status`

Say whether it is shown

## `motus config`

Show the configuration in effect and where it lives

## `motus debug`

The debugger mode: whether Motus records its model calls (debug.record_prompts), where, and how many records there are

| Option | What it does |
|---|---|
| `--export` | Write every record as JSON lines, oldest first, to this file (`-` for this output): the prompts in plain text, for fine-tuning |
| `--sizes` | What each recorded call sent, in characters by part (rules, tool definitions, the model's own words, the tools' answers) and the tokens it cost; then the totals. Counts only |

## `motus trail`

What the policy decided: refusals, your approvals, and calls that sent something out. Newest first

| Option | What it does |
|---|---|
| `--tool` | Only the decisions about this tool |
| `--denied` | Only the refusals |
| `--most` | How many lines |

## `motus calls`

Every call Motus received: who asked, which tool, how it ended and how long it took; never what was typed or read. Oldest first

| Option | What it does |
|---|---|
| `--caller` | Only the calls of this caller (as the list names it) |
| `--most` | How many lines |
| `--follow` | Keep printing each new call as it comes, until stopped (Ctrl+C) |

## `motus calls summary`

What the calls cost, per tool: how many, the share that ended ok, and the 50th, 95th and 99th percentile of the time of those. Tool names and numbers only. Reads the log on disk and starts nothing

| Option | What it does |
|---|---|
| `--caller` | Only the calls of this caller (as the list names it) |
| `--hours` | Only the calls of the last so many hours |
| `--phases` | Where the time of each kind of event went, stage by stage, read from the timings file |

## `motus measure list`

The cases, each with what it measures

## `motus measure run`

Run one case, or `all`: once, then so many times more; print the first run apart and the 50th, 95th and 99th percentile of the rest, and add the result to `measure.jsonl` of the data folder

| Option | What it does |
|---|---|
| `<case>` | The case, as `motus measure list` names it, or `all` |
| `--times` | How many runs after the first (1 to 1000) |

## `motus measure report`

The last result of each case measured on this machine

## `motus approvals`

What callers asked to do above their autonomy level, bound to the exact argument payload, and your answer. Previews are encrypted locally and shown only on request. Without a word: the list

## `motus approvals list`

The last requests and their state

## `motus approvals approve`

Let that caller make that call once, within 10 minutes

| Option | What it does |
|---|---|
| `<id>` | The request's id, as the refused call and the list give it |

## `motus approvals deny`

Refuse the request

| Option | What it does |
|---|---|
| `<id>` | The request's id, as the refused call and the list give it |

## `motus approvals show`

Show the exact sensitive arguments of one pending request

| Option | What it does |
|---|---|
| `<id>` | The request's id |

## `motus skills`

The skills in Motus's skills folder and whether you approved them. Without a word: the list

## `motus skills list`

Every skill with its version, state, uses and the start of its SHA-256

## `motus skills approve`

Let objectives use the skill with the content it has now. A skill that changes is proposed again

| Option | What it does |
|---|---|
| `<name>` | The skill's name |

## `motus skills disable`

Keep objectives from using the skill

| Option | What it does |
|---|---|
| `<name>` | The skill's name |

## `motus tool`

Call one MCP tool of the running Motus, with the same gate and desktop turn as an MCP client. Without a name: the tools. Prints the report as JSON; exit code 0 answered, 1 refused or failed, 2 arguments that cannot be read

| Option | What it does |
|---|---|
| `<name>` | The tool, as listed by `motus tool` |
| `<arguments>` | Its arguments as one JSON object, as '{"x": 10, "y": 20}'. Not given: {} |
| `--batch` | Read the calls from standard input, one JSON object per line ({"tool": "...", "arguments": {...}}), and run them in this one process: a desktop turn taken by one call holds for the next ones and ends with the process. One JSON line per call |
| `--images` | Write each image a call returns to this folder, as NNN-<tool>.png, and give its path in the report line |

## `motus clipboard copy`

Put text on the clipboard: standard input, or the file given. At most 1 MiB of UTF-8

| Option | What it does |
|---|---|
| `--file` | Read the text from this file instead of standard input |

## `motus clipboard read`

Print the text on the clipboard (nothing when it is empty or not text)

## `motus clipboard paste`

Put text on the clipboard and paste it with Ctrl+V, in the window in front or the one given, inside one desktop turn

| Option | What it does |
|---|---|
| `--file` | Read the text from this file instead of standard input |
| `--window` | Bring this window to the front first: an id from windows_list |
| `--name` | Bring this application or window title to the front first ("notepad") |

## `motus operations`

Your operations: the last 20. With show: one of them, step by step

## `motus operations list`

The last 20: id, state, code, objective

## `motus operations show`

One operation: what was asked, how it ended, what it cost, each step with its tool and code

| Option | What it does |
|---|---|
| `<id>` | The operation's id |

## `motus operations summary`

What the objectives cost: how many, how they ended, and the 50th and 95th percentile of their time, of the model's share, of its calls and of its tokens. Of every caller; numbers only. Reads the store on disk and starts nothing

| Option | What it does |
|---|---|
| `--hours` | Only the operations begun in the last so many hours |

## `motus acquisitions resume`

Take up an acquisition paused by your input, the session lock, the emergency stop or its requester: it runs again under the same id, once the desktop is free for Motus

| Option | What it does |
|---|---|
| `<id>` | The acquisition's execution id |

## `motus panel`

Write what Motus keeps as one page: what waits for you, operations, usage, schedule, learning, agents, skills, memory, applications, plans

| Option | What it does |
|---|---|
| `--open` | Show the page once it is written |

## `motus apps`

What Motus knows about applications, from every caller. Without a word: every note

## `motus apps list`

Every note: id, application, the version it was written for, kind, caller, text

## `motus apps show`

The notes about one application

| Option | What it does |
|---|---|
| `<application>` | The executable's file name, as notepad.exe |

## `motus apps forget`

Revoke a note: it is kept and no longer given to anything

| Option | What it does |
|---|---|
| `<id>` | The note's id |

## `motus files`

The plans to organise a folder, and your approval of one. Without a word: the list

## `motus files list`

Every plan: id, approved or not, moves made, folder

## `motus files show`

Every move of a plan, from and to

| Option | What it does |
|---|---|
| `<id>` | The plan's id |

## `motus files approve`

Approve the plan exactly as it is now. A plan that changes afterwards is not approved

| Option | What it does |
|---|---|
| `<id>` | The plan's id |

## `motus learning`

What Motus's rules noted from ended objectives, and your answer to what they propose. Without a word: the list

## `motus learning list`

Every learning: id, state, caller, in how many operations it was seen, what it says

## `motus learning approve`

Validate a proposed learning: that caller's later objectives are given it, as data

| Option | What it does |
|---|---|
| `<id>` | The learning's id |

## `motus learning reject`

Reject a proposed learning: it is kept and never proposed again

| Option | What it does |
|---|---|
| `<id>` | The learning's id |

## `motus learning revoke`

Take back a learning you validated

| Option | What it does |
|---|---|
| `<id>` | The learning's id |

## `motus memory`

What Motus remembers, from every caller: read it, export it, revoke or remove a record. Without a word: the valid records

## `motus memory list`

The records: id, kind, version, owner, subject, text, origin, uses

| Option | What it does |
|---|---|
| `--all` | Show the revoked records too |

## `motus memory export`

Every record, revoked ones too, one JSON object per line

## `motus memory forget`

Revoke a record: it is kept and no longer given to anything

| Option | What it does |
|---|---|
| `<id>` | The record's id |

## `motus memory delete`

Remove a record for good. It cannot be brought back

| Option | What it does |
|---|---|
| `<id>` | The record's id |

## `motus mcp stdio`

Serve the MCP tools over stdin and stdout to the process that started this one. Every call is forwarded to the one Motus in the notification area, which is started when none is up; this process has no engine of its own unless that Motus cannot be started

| Option | What it does |
|---|---|
| `--own-engine` | Do not start a Motus in the notification area: with none up, this process has its own engine |
| `--port` | Serve on this serial port (COM1 to COM256, opened at 115200 8N1) instead of stdin and stdout: for a machine with no network, such as a virtual machine whose port is a named pipe on its host. The session ends only with the line {"jsonrpc":"2.0","method":"notifications/motus/exit"}: a serial line carries no close, so a host that shuts its end without that line leaves Motus waiting |
| `--relay` | Send Motus's model calls over this serial port to a relay on the host, which adds the key and makes the call (for a machine with no network). No key is needed in this machine |

## `motus mcp setup`

Register the endpoint with Claude Code; the token is never printed

## `motus build`

Run Cargo under the build governor: jobs capped, target directory under one root, one record per run

| Option | What it does |
|---|---|
| `--jobs` | Ask for at most N compile jobs; the lower of N and the cap (jobs in build.toml) is used. Give it before the Cargo arguments, which are passed untouched |
| `<cargo_args>` | The Cargo arguments. A first word that is not a flag is the Cargo command (test, check, clippy); a flag first, or nothing, means the command is build (--release runs cargo build --release). The words target and doctor first are the governor's own commands, so a Cargo command with either name cannot be given here |

## `motus build target list`

List the managed target directories (workspace, size, last used); directories without a valid marker are listed apart as not managed

## `motus build target clean`

Show which managed target directories would be deleted and, with --delete, delete them: never anything without Motus's marker, a link, or the current workspace's own

| Option | What it does |
|---|---|
| `--delete` | Delete what was selected. Without it the command only prints what it would delete |
| `--dry-run` | Print what would be deleted and delete nothing. This is what the command does unless --delete is given |
| `--older-than` | Select managed directories not used for more than DAYS days. With neither this nor --max-total-gb nor --all, the limits of build.toml (max_age_days, max_total_gb) apply |
| `--max-total-gb` | Select the least recently used managed directories until the managed ones fit in GB gigabytes |
| `--all` | Select every managed directory, whatever its age or size (the current workspace's is still kept) |

## `motus build target stats`

Totals: managed directories, size, free space on the root's volume, the last runs

## `motus build doctor`

Check what the governor needs: real Cargo, root, free space, sccache, settings; exit code 0 when no check failed, 1 otherwise

## `motus build vm-suite`

Build the workspace's test programs and write the set a virtual machine runs into a new folder: the programs and suite.json (one step per test that waits for a desktop, alone, with a data folder of its own; what tests/vm-suite.toml leaves out, with why; each file's SHA-256)

| Option | What it does |
|---|---|
| `--out` | The folder the set is written to; missing or empty |
| `--jobs` | At most N compile jobs (the cap in build.toml still applies) |

## `motus pair listen`

Wait for one other machine to pair: prints this machine's name and addresses, opens the pairing port for five minutes or one pairing, and closes it. Makes this machine's identity on first use

| Option | What it does |
|---|---|
| `--port` | The port to listen on (default 47332) |
| `--name` | The name this machine gives itself to the other (default: the host name, lower-cased, reduced to a-z, 0-9 and -) |
| `--replace` | Replace a peer of the same name that has another certificate (its old grants are not kept) |

## `motus pair dial`

Pair with the machine listening at HOST or HOST:PORT

| Option | What it does |
|---|---|
| `<target>` | The listening machine: a host name or address, with a port after a colon if it is not 47332 |
| `--name` | The name this machine gives itself to the other (default: the host name, lower-cased, reduced to a-z, 0-9 and -) |
| `--replace` | Replace a peer of the same name that has another certificate (its old grants are not kept) |

## `motus peer list`

List the peers: name, pin, host, last address, grants, suspended. A peer whose file cannot be trusted is shown with the reason and no grants

## `motus peer grant`

Give a peer grants: message, screen, desktop, full. Shows the sentence of each and asks for yes

| Option | What it does |
|---|---|
| `<name>` | The peer's name |
| `<grants>` | What to give: message, screen, desktop, full |
| `--yes` | Do not ask for yes |

## `motus peer revoke`

Take grants away from a peer. The peer file changes at once and every later check reads it; there is no running node yet to stop work already in progress

| Option | What it does |
|---|---|
| `<name>` | The peer's name |
| `<grants>` | What to take away: message, screen, desktop, full |

## `motus peer remove`

Delete a peer's file. The peer is unknown from then on; there is no running node yet to end work already in progress

| Option | What it does |
|---|---|
| `<name>` | The peer's name |

## `motus peer suspend`

Mark a peer suspended in its file. Nothing acts on the mark yet: there is no running node

| Option | What it does |
|---|---|
| `<name>` | The peer's name |

## `motus peer resume`

Clear the suspended mark of a peer

| Option | What it does |
|---|---|
| `<name>` | The peer's name |

## `motus peer set-address`

Set the address to dial a peer at when its host name does not resolve

| Option | What it does |
|---|---|
| `<name>` | The peer's name |
| `<address>` | An IP address, with or without a port |

## `motus ai key set`

Store the key (aik_ and 64 hexadecimal characters), sealed for this Windows user. Piped in, it is read from standard input; at a terminal it is typed or pasted, showing aik_ and four characters and a * for each other one. It is never taken from the command line, and is printed only as aik_ with four characters at each end

## `motus ai check`

Make one small model call with the stored key and say which route served it and the tokens it used. Each run costs a few tokens. Exit code 0 answered, 1 with the code of why not

## `motus ai models`

The routes Motus may ask for, which one the configuration and each agent name, and what each was used for here (operations, model calls, tokens). Nothing is sent to the platform

## `motus ai judge`

Say whether the pictures of an ended objective were read right: the verdict is kept with the route that read them, and `motus ai models` counts it per route. Judging again replaces it. Exit code 0 kept, 1 refused with its reason

| Option | What it does |
|---|---|
| `<operation>` | The operation's id (motus operations list) |
| `<verdict>` | right or wrong |

## `motus system`

Which Windows this is, in the one line Motus gives its own agent: Windows 10 or 11, version, build, architecture, interface language, and whether it is a virtual machine. Read from Windows, no network

## `motus commands`

Print this program's commands as the Markdown of docs/COMMANDS.md

## `motus aicontext`

Describe this program to an AI assistant: every command with its usage, description and options, as Markdown (the default), a shorter Markdown (--compact) or JSON (--json). Changes nothing

| Option | What it does |
|---|---|
| `--json` | Write JSON: tool, version, description, commands with their flags and subcommands, and global_flags when there are any. A positional argument is marked positional |
| `--compact` | Shorter Markdown: one line per command |

## `motus cmdtree`

Draw the command tree: each command with its usage, description and options (--brief: one line each), or one command (--command), or JSON (--json). Changes nothing

| Option | What it does |
|---|---|
| `--json` | Write JSON: the whole tree, or with --command that command's subtree |
| `--brief` | A compact tree with a short description per command |
| `--command` | Only this command, by name or by path (`build target list`) |
