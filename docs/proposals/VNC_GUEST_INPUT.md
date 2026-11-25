# Proposal: VNC guest-input backend for Motus
<!-- rev:011 (RFC 3339) 2026-11-25T22:48:33Z -->

Living field notes from provisioning the InovaCC Security Appliance (VMware Workstation 25H2,
Ubuntu 26.04.1 guest, 2026-11-25). Operator asked for these to become a Motus feature proposal.

## Where this sits in the repository's records

Read with `main` at 04b3a53 (2026-11-25):

| Record | What it says | Relation |
|---|---|---|
| [BUG-008](../BUGS.md) | an action reports `completed` although the input never reached the VMware guest | the problem this note starts from |
| [BUG-006](../BUGS.md) | no wait tool; owes "a native wait … until a region or a window changes (or a timeout)" | the stall watch below is the same frame comparison with the opposite threshold: build once |
| [M-4](../BACKLOG.md) | "Mantener activo": keep the display awake from the tray | pitfall 14 is the same need, raised automatically while a VNC session is in use |
| [M-5](../BACKLOG.md), [M-6](../BACKLOG.md) | the two capabilities this note proposes | backlog entries; this file is their detail |
| `keyboard_type_file` (#5) | types a text file | what the prototype's `file:` step did by hand; the VNC target should reuse it |

Scope: Motus stays Windows only ([AGENTS.md](../../AGENTS.md)). A VNC target runs on the Windows host and
reaches a display server; nothing here ports Motus to another platform.

Paths under `D:\Projects\inovacc-appliance\` and `.scripts/` are the provisioning run's working files, outside
this repository. The three prototype scripts cited are copied in [prototypes/](prototypes/) as they ran (they
carry that run's paths and are reference material, not part of the library).

## Problem observed

Motus drives the Windows desktop with SendInput. VMware Workstation delivers that input to its
own UI (menus, dialogs, title bar) but **not to the guest console**, even with the VMware window
in the foreground (forced via Alt + `SetForegroundWindow`), after `Ctrl+G`, and with raw
`KEYEVENTF_SCANCODE` input. Motus reported every action `completed`; the guest never reacted.
Evidence: `D:\Projects\inovacc-appliance\evidence\motus\20261125T172218Z-install-click-4\`,
`…T172334Z-kbd-test\`, `…T172452Z-scancode-tab\`.

So a desktop-automation tool that sees "action completed" cannot tell that the target never
received it — a silent failure.

## What worked

VMware's per-VM VNC server, driven over RFB:

```
RemoteDisplay.vnc.enabled = "TRUE"
RemoteDisplay.vnc.port    = "5971"
RemoteDisplay.vnc.ip      = "127.0.0.1"      # localhost only
RemoteDisplay.vnc.password = "<8 chars>"     # VMware rewrites it to RemoteDisplay.vnc.key
```

With it, everything reached the guest: GRUB menu and editor, the installer, the Plymouth LUKS
prompt, GDM login, a root rescue shell. Capture comes from the framebuffer, so it works with the
VMware window minimised or covered, and never captures the host desktop (no host data leaks into
evidence). Prototype: `.scripts/22-A_vnc_drive.py` (vncdotool).

## Pitfalls found (each one cost a retry)

| # | Pitfall | Fix |
|---|---|---|
| 1 | VMware's VNC keymap does not add Shift for uppercase or shifted symbols | send Shift down/up explicitly |
| 2 | vncdotool name `slash` is the **back**slash key; `equal`/`period` are not names | `fslash`; send `=` `.` as literal chars |
| 3 | `-` cannot be a key name in vncdotool (split char) | `minus` |
| 4 | Keysyms map through a US table; a guest with a different layout (BR-ABNT2) decodes symbols differently | per-guest-layout translation table, or switch guest layout during automation |
| 5 | Typing before a field has focus loses the text silently | wait for the field (capture/diff) before typing |
| 6 | Esc-spamming the hidden Ubuntu GRUB menu falls through to the `grub>` prompt | send one Esc, capture, then act |
| 7 | VNC server only exists while the VM runs; connect right after power-on is refused | retry connect with backoff |
| 8 | Password limited to 8 chars (RFB DES auth) | localhost bind + random password + disable after use |
| 9 | Guest on BR-ABNT2, VMware maps keysyms through a US table: `/`→`;`, `;`→`ç`, `[`→dead `´`, `'` and `~` are **dead keys** | translation table "wanted char → US key at that position" (`brtype` step, 1 use) then switch the session to `us` via `gsettings` for the rest of provisioning; restore `br` before handover |
| 10 | A pending dead-key composition (`~^`) survives Ctrl+C and silently eats the next typed text | commit it with Space/Esc before typing; detect it in the capture |
| 12 | A long blind sequence (reset → sleep → type secret → …) stalled at its first step (`vmrun reset soft` never returned) and nobody saw the guest waiting at the LUKS prompt for ~8 min | one screen per step: act, capture, assert the expected screen, then the next step; never chain blind sleeps across a reboot |
| 13 | Guest idle-blank (GNOME screen off) makes VMware destroy the screen; its VNC server then never sends ServerInit, so a normal client hangs on connect and every capture hangs | raw RFB wake: authenticate, send ClientInit, send a key/pointer event without waiting for ServerInit (`25-A_vnc_wake.py`); then connect normally. Motus should time out captures and auto-wake |
| 14 | **Bug (operator, 2026-11-25): the host does not know a VNC session is in use.** VNC input never touches the host's keyboard or mouse, so Windows counts the machine as idle and turns the host display off from time to time while the agent is working | hold `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED \| ES_DISPLAY_REQUIRED)` for the life of the session (done in `22-A_vnc_drive.py`); in Motus: the VNC target must report "in use" to the engine so the host shows it |
| 15 | **Credential exposure (2026-11-25 21:11Z).** A polkit authentication dialog was on screen in one capture; ~10 s later the secret step ran, but the dialog had timed out, so the password was typed into the terminal behind it, in clear, and was captured | a secret may only be typed if a capture taken **in the same call, immediately before** shows the expected masked prompt (compare the prompt region; abort otherwise). Time-limited dialogs (polkit ~ seconds) are never a target after a round trip. On a miss: clear the screen and shell history, delete the capture, rotate the credential (done: `32-A`) |
| 16 | A 40-character passphrase typed into the **graphical** Plymouth prompt was rejected twice in a row, although the same driver had unlocked it several times before, the sealed value was intact, a probe showed keys arriving, and the same typing rendered exactly at the GRUB prompt. After Esc (text prompt) the same passphrase was accepted first time. Cause not established | prefer the text prompt for long secrets (Esc first); count the echoed positions before Enter; a masked field cannot tell "one character lost" from "wrong secret" |
| 11 | Login screens and Plymouth mask input; a wrong secret looks the same as "nothing typed" | probe with 3 harmless chars and capture the dots before sending a secret |

## Proposed Motus feature

A `vnc` target alongside the desktop target, same tool surface so agents need no new vocabulary:

- `target_connect {host, port, password_ref}` — password resolved from the OS secret store
  (DPAPI/Credential Manager), never passed in the call or logged.
- `screen_capture`, `mouse_click`, `keyboard_press_keys` work unchanged against the framebuffer.
- `keyboard_type_text {text | secret_ref, layout}` — layout-aware keysym translation (Shift
  handling, US vs guest layout); `secret_ref` typed text is redacted in history and recording.
- `keyboard_layout {guest: "br-abnt2"}` — server-side keysym→key translation per guest layout,
  with dead-key awareness (never leave a composition pending).
- **Session presence on the host** (pitfall 14): while a VNC target is connected Motus holds the
  host awake (system + display), shows the session in `status` / `actions_status`
  (`target: vnc 127.0.0.1:5971, in use since …`) and in whatever host indicator Motus has (tray /
  overlay), and releases all of it on disconnect or crash. The same idle logic applies to the guest:
  keep its display from blanking, or wake it before each action (pitfall 13).
- `wait_for {region, change | template, timeout}` — act only once the screen is ready (pitfall 5).
- Same evidence model as desktop actions (steps.jsonl + capture + recording), recording from the
  framebuffer.
- Human-priority: pause when the operator types in the VMware console (detectable via VNC
  framebuffer changes not caused by Motus, or VMware's input-grab state).
- Optional helper: `vmware_enable_vnc {vmx}` that writes the localhost-only config while the VM is
  off and seals the password.

Also worth fixing independently: Motus reported `completed` for input that never reached the
target. A post-action capture diff (did anything change?) would have surfaced this immediately.

## Stall watchdog ("insistent mode") — operator request, 2026-11-25

**Problem.** Several times in this run the target sat on one screen for minutes and nobody noticed:
the LUKS prompt after a blocked `vmrun reset` (~8 min), the blanked display, an AIDE job that would
never finish, and finally the unlock prompt after handover. Motus reports each action as `completed`
and then knows nothing about the screen until the next call.

**Feature.** Motus compares the frames it already captures. If the last N frames (default 10) of a
watched region are identical — "no change at all" — the target is **stalled**, and Motus says so
instead of waiting.

- `watch_start {target, region?, frames: 10, interval_s: 3, tolerance: 0}` /
  `watch_status` / `watch_stop`. `tolerance` is the fraction of pixels allowed to differ
  (0 = absolutely identical; a small value forgives a blinking text cursor).
- States: `moving` → `stalled {since, identical_frames, frame}` → `moving-again`. Reported in
  `status` / `actions_status` and pushed as an MCP notification, so the agent gets it without polling.
- **Insistent mode** (`insist: true`): keeps watching for the whole session and, on a stall, runs the
  configured reaction — notify the operator on the host (sound / toast / tray), hand the agent the
  stalled frame, optionally a declared safe nudge (wake key) — then re-arms when the screen moves.
- `wait_for` builds on it: "act when the screen stops changing" and "fail when it has not changed
  for T" are the same comparison with different thresholds.
- A stall is a fact about pixels, not a verdict: a login prompt waiting for its owner is stalled *and*
  correct. The report carries the frame so whoever reads it can tell which.
- **Parts that always move** (operator, 2026-11-25: "the clock in the corner has to be taken into
  account"). With "no change at all" a ticking clock or a blinking cursor hides every stall. Two
  mechanisms: `ignore: [{x,y,w,h}]` for areas known in advance, and **ticker learning** (on by
  default): a change whose bounding box is small (<= 0.5 % of the frame) and that comes back in the
  same place is a ticker; after its 2nd appearance it is masked, reported as `ticker-ignored {box}`
  and stops counting as movement. A change anywhere else still does. Limits to state in the docs:
  a real but tiny, repeating change in one spot (a progress percentage, a spinner) is also learned as
  a ticker — the report lists every learned box so that is visible; a large animated area (video,
  slideshow) never looks stalled and needs an explicit region.
- Guards: a host display that is off or a covered window also yields identical frames — detect and
  report those as `unobservable`, not `stalled` (ties in with pitfalls 13 and 14).

**Prototype.** `.scripts/33-A_motus_stall_watch.py` — Motus `screen_capture` over MCP + pixel
comparison. Measured 2026-11-25: identical image → 0.000000; one new line in a terminal → 0.000465
(detected); synthetic clock ticking every frame → learned and masked at its 2nd appearance, stall still declared, and a real change afterwards reported as `moving-again` (`--selftest`, 4 scenarios); live on the VMware window at the disk-unlock prompt → `STALLED`, 10 identical frames in 20 s.

## Dead-man switch — operator request, 2026-11-25

"If it does not answer within a minute, cancel the operation. It always has to give feedback quickly."

- Every Motus action carries a deadline (default 60 s, per-call override with a low hard cap). Past it
  Motus stops sending input, releases held keys and buttons, and answers `cancelled_deadline` with the
  step it was on and what it did not do. It never keeps typing after the caller has stopped listening.
- A call that *plans* to wait longer than the deadline is refused before it starts; waiting is done
  with `wait_for` / the stall watch, which report on their own.
- Long work on the target is started detached and polled; each poll is a short action with a one-line
  status. This is the agent-facing half of the same rule (`motus-operator` instructions).
- Prototype: `prototypes/22-A_vnc_drive.py` — measured: a call planning 285 s of waiting → refused;
  a call overrunning a 2 s deadline → cancelled at step 1 with 8 steps not run, exit 4; a normal poll → 7 s.

## Security notes

Localhost bind only; random password sealed with DPAPI; disable (`RemoteDisplay.vnc.enabled =
FALSE`, remove `.vnc.key`) before handing the VM over. VNC is a remote-console channel — treat it
as provisioning-only.
