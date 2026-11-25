# motus
<!-- rev:002 (RFC 3339) 2026-11-25T02:23:56Z -->

Windows desktop automation for AI agents. Motus exposes a local MCP server over Streamable HTTP
on `127.0.0.1` and can relay MCP stdio clients to the same central Windows desktop instance using
a current-user named pipe. Tools capture the screen, list windows, move and click with a
human-like pointer path, type at a human rhythm, and stop when the person uses the keyboard or
mouse. Windows only.

## Shared desktop and MCP clients

Run one central Motus instance for the Windows session. Connect MCP clients through either the
loopback HTTP endpoint or `mcp stdio`; stdio is a relay and does not create a second desktop
engine. Every client must call `desktop_acquire` with a repository/project label before desktop
or clipboard tools, read any `operator_comments` in the response, keep the lease for the task,
and call `desktop_release` when finished. `desktop_queue` reports that client's queue position.
Leases are FIFO and expire after five minutes without a request. Use `status` and `actions_history`
to inspect state and sanitized action steps.

With the Motus CLI installed, start the central instance first, then configure each MCP host to
launch the relay:

```text
motus run
motus mcp stdio
```

The second command is the MCP host's stdio command and expects the first command to remain running.

When tray support is enabled, the tray icon shows green when available, red while an action runs,
and grey when actions are held. Its mobile-address item shows the LAN inbox address and pairing
code. A paired phone can list connected sessions and leave repository- or session-targeted
comments; the next matching `desktop_acquire` returns them before desktop access. The phone inbox
is a comment channel, not an MCP endpoint or desktop-control interface.

## Clipboard and local records

`clipboard_copy`, `clipboard_read`, `clipboard_history`, and `clipboard_paste` operate on plain
Unicode text and require the task lease. History records only explicit Motus copy/read calls;
there is no background clipboard polling. Up to 100 entries are stored locally protected with
Windows DPAPI for the current user. `clipboard_history` returns the text to the requesting MCP
client; treat it as sensitive. This version does not expose a tool to clear history.

When screen recording is enabled in `config.toml` (enabled by default), Motus records the monitor
while each accepted action runs and `actions_history` includes a local clip path when available.
The recording indicator is red while a clip is being captured. Action-step history is sanitized
and excludes typed text; video can show the screen contents, so it remains local and should be
handled as sensitive data.

## Runtime evidence and open checks

On the current Windows installation, the local server returned HTTP 200, an MCP stdio relay
initialized and listed 19 tools, the mobile page returned HTTP 200, and an unpaired request to
`/api/clients` returned HTTP 401. These observations did not exercise two-client lease handoff,
pairing from a phone, posting/delivering a comment, or clipboard copy/read/paste. Those end-to-end
flows remain for operator review; see [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md).

The command-line face is `motus.exe` in `inovacc/monorepo` `apps/motus`; another application
embeds the same engine:

```rust
use std::sync::Arc;

let lines: motus::Lines = Arc::new(|line| println!("{line}"));
let stop = motus::Stop::new();          // hand clones to whatever may end the server
let code = motus::run(lines, stop, motus::RunOptions { ctrl_c: false })?;
```

| Function | What it does |
|---|---|
| `run` | serves MCP until the `Stop` handle (or Ctrl+C when `RunOptions::ctrl_c`) |
| `status` | whether a server listens on the configured port (`Ok(0)` yes, `Ok(1)` no) |
| `doctor` | what Motus needs from this Windows session |
| `show_config` | the configuration in effect and where it lives |
| `mcp_setup` | registers the endpoint with Claude Code; the token never reaches the line sink |

Nothing here prints or installs a log subscriber: output goes to the caller's `Lines`, events to
`tracing`. All `unsafe` is confined to `crates/desktop/win32`; the library root is
`#![forbid(unsafe_code)]`.

What has been observed and what remains unproven: [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md).
Known limitations and unexercised paths: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

Licence: BSD 3-Clause ([LICENSE](LICENSE)).
