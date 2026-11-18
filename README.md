# motus
<!-- rev:003 (RFC 3339) 2026-11-18T19:26:13Z -->

Windows desktop automation for AI agents, as a Rust library: a local MCP server (Streamable HTTP
on `127.0.0.1`) whose tools capture the screen, list windows, move and click with a human-like
pointer path and type at a human rhythm, and which stops the moment the person touches the
keyboard or mouse. Windows only.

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

## Windows, keys and the tray menu

| Tool | What it does |
|---|---|
| `windows_list` | the visible windows, topmost first |
| `windows_activate` | restores a window and brings it to the front: `window_id` (from `windows_list`) or `name` ("Argand", "notepad"), exactly one. A name is matched against the process name, then the exact title, then a title containing it; a name that fits several windows activates none and returns the candidates |
| `windows_minimize` | minimizes the window `window_id` |
| `keyboard_press_keys` | one key or combination (`ctrl+s`, `shift+tab`). The Windows key is refused, except exactly `win+tab`, the task view; move in it with plain `keyboard_press_keys` arrows, `tab`, `shift+tab`, `enter` and `esc` |
| `keyboard_hold_keys` | holds `hold` (ctrl, shift or alt) while tapping each of `keys` (1 to 20, each a key or `shift+<key>`), then releases in reverse order, always. `hold: "alt"`, `keys: ["tab", "tab"]` walks the window switcher |

The tray icon's menu has "Mantener activo", a checked item that is off at every start. On, Motus
asks Windows to keep the display awake and the idle jiggle runs even when the configuration
turned it off (after 60 s, 2 px). The jiggle never runs during an action or over the person's
input, and stops with the emergency stop. `status` reports `keep_awake`.

## Screenshots around actions

Off by default, set in `config.toml` (`show_config` prints it):

```toml
[capture]
after_success = true   # a screenshot after every action that completed
before_after  = false  # also one before the action (implies the after one)
max_side      = 1568   # longest image side in pixels, 256 to 4096
```

Every action tool (`mouse_move`, `mouse_click`, `mouse_double_click`, `mouse_scroll`,
`mouse_drag`, `keyboard_type_text`, `keyboard_press_keys`, `keyboard_hold_keys`, `windows_activate`,
`windows_minimize`) also takes `capture`: `none`, `after` or
`before_after`, which overrides the configuration for that call. The image is the monitor the
action lands on (the pointer's target; the foreground window's monitor for keys). The result is
the report, then for each capture a labelled text part and the PNG, before then after. A stopped,
failed, refused or replayed action returns no after image; a before image already taken still
comes back. A capture that fails is named in its label and does not fail the action. The journal
gets a `capture_attached` line (which captures, never the image). `status` shows the setting.

Nothing here prints or installs a log subscriber: output goes to the caller's `Lines`, events to
`tracing`. All `unsafe` is confined to `crates/desktop/win32`; the library root is
`#![forbid(unsafe_code)]`.

What runs and what was seen: [docs/WAVE_STATUS.md](docs/WAVE_STATUS.md). What it cannot do:
[docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

Licence: BSD 3-Clause ([LICENSE](LICENSE)).
