# Shared Motus desktop, clipboard history, and mobile inbox
<!-- rev:001 (RFC 3339) 2026-11-25T00:18:46Z -->

## Intent

Let several chat clients use one Motus desktop without competing for input. A chat reserves the desktop for a task in a FIFO queue, then releases it. The operator can inspect connected clients and leave a comment from a phone; Motus returns that comment to the selected chat before it can act again. Motus also provides explicit text copy, read, history, and paste tools.

## Approaches

1. **One central Motus instance with MCP relays and a small mobile inbox (selected).** `motus run` owns the desktop engine. Every `motus mcp stdio` process relays the host's MCP stream over a current-user named pipe to that process. The same process serves the existing loopback HTTP MCP endpoint and a separate, comment-only mobile page on the local network. This gives every client one scheduler, activity monitor, action journal, indicator, and recording.
2. **One desktop engine per stdio process.** This matches the current code but gives each chat a separate scheduler and input monitor; different chats can act on the same screen at once.
3. **Custom named-pipe RPC and direct phone access to MCP.** A separate IPC schema duplicates tool definitions, and exposing MCP to the phone would grant desktop-control access. The selected design relays existing MCP framing and limits phone access to comments.

For clipboard history, explicit Motus operations were selected over background monitoring so Motus does not collect unrelated clipboard changes. For task scheduling, the operator chose one desktop reservation per chat task rather than one reservation per MCP call.

## Architecture

```mermaid
flowchart LR
  A[Chat A MCP client] --> S1[motus mcp stdio relay]
  B[Chat B MCP client] --> S2[motus mcp stdio relay]
  S1 --> P[Current-user Windows named pipe]
  S2 --> P
  P --> C[motus run: one central engine]
  H[Loopback Streamable HTTP MCP] --> C
  C --> Q[FIFO task queue and shared action scheduler]
  Q --> D[Desktop and clipboard]
  M[Phone browser] --> W[LAN-only comment inbox]
  W --> C
  T[Tray: address and pairing] --> W
```

- `motus run` creates the only `Desktop` engine, starts the named-pipe MCP listener, keeps the existing Streamable HTTP endpoint on loopback, and starts a separate phone inbox service. The HTTP and named-pipe MCP sessions share the same queue and desktop state.
- `motus mcp stdio` becomes a transparent bidirectional relay between the host's stdin/stdout MCP streams and one named-pipe connection. It does not create another engine or input hooks. If the central process is absent, it reports that `motus run` must be started.
- Each MCP connection gets an opaque session ID and a repository label derived from its working directory; `MOTUS_CLIENT_LABEL` can override the label. The phone list shows the repository label, short session ID, last activity, and queue status, never the full local path.
- The tray menu gains `Mostrar dirección móvil`; it displays the current LAN address and a QR/pairing flow. The phone service is separate from MCP, accepts only authenticated list/comment requests, and cannot call desktop tools.
- The phone service is intended for the same private Wi-Fi/LAN. Pairing is required; the named pipe is restricted to the current Windows user. Do not expose the mobile or MCP server to the public internet or add router port forwarding.

## Task queue and operator comments

- `desktop_acquire` places the chat at the end of one FIFO queue and waits for its task lease. `desktop_release` hands the desktop to the next waiter. `desktop_queue` reports the caller's ticket/position and queue length without exposing other client identities.
- All desktop and clipboard tools require a lease. A lease covers capture, window listing, input, clipboard tools, and verification, so another chat cannot alter the screen between a capture and its follow-up action. The existing human-input and emergency-stop rules still apply inside a lease.
- Calls renew the lease. Explicit release or client disconnect releases it immediately; five minutes with no call expires it. The five-minute inactivity period is the proposed default.
- The phone inbox can target a connected session or a repository label. Comments stay in a local pending inbox until the next `desktop_acquire` from that target. That MCP response includes the pending comments before granting the lease, so the chat receives them before it can use desktop tools. Comments are delivered as data; they do not directly execute actions.
- Messages remain queued if their target is disconnected. A repository-targeted message is delivered once to the next matching session that acquires the desktop. The phone UI shows pending/delivered state and timestamps.

## Clipboard behavior

- Add `clipboard_copy`, `clipboard_read`, `clipboard_history`, `clipboard_paste`, and `clipboard_clear_history` MCP tools.
- Support plain Unicode text in the first version. Copy and explicit read calls create history entries; there is no clipboard polling.
- `clipboard_history` returns recent entries with IDs, timestamps, and text. `clipboard_paste` accepts an optional history ID; without one it pastes the current clipboard. A selected historical entry becomes the current clipboard value, as with an ordinary paste.
- Check lease ownership and the human-activity gate before changing the current clipboard. A refused paste leaves the clipboard unchanged.
- Keep at most 100 entries in `%APPDATA%\motus\clipboard-history.jsonl`, encrypt each entry with current-user DPAPI, and remove them with `clipboard_clear_history`. Do not write clipboard text to the operation journal or routine logs. A history call explicitly returns its text to the requesting MCP client.
- Keep native Windows clipboard and named-pipe calls behind safe wrappers in `crates/desktop/win32`.

## Constraints and non-goals

- Windows only; current-user local named pipe and same-private-LAN phone access. No remote IPC, clipboard image/file formats, Win+V history access, cloud sync, background clipboard capture, or mobile desktop controls.
- Every chat must acquire a task lease before desktop or clipboard operations and release it when its task ends.
- The five-minute lease timeout and phone pairing method are proposed defaults; implementation must use an authenticated, least-privilege phone session and keep the MCP desktop-control endpoint loopback-only.
- Local DPAPI encryption protects stored clipboard history for the current Windows user; it does not prevent disclosure when an agent explicitly requests that history.
- A relay identifies its MCP process and repository label; if a host multiplexes multiple conversations through one MCP process, Motus cannot distinguish those conversations without host-provided IDs.

## Runtime acceptance path

Run one central Motus process and two independent stdio clients. Have both request a task lease, show that only the first can use the desktop, release it, and observe the second receive the lease. While holding the first task, copy text, read it, list history, paste a selected entry into a disposable text field, and clear history. From a phone on the same private LAN, pair, view the clients, post a comment to one repo/session, then show the next matching `desktop_acquire` returns the comment before desktop access. Also exercise client disconnect and inactivity lease release, refused paste preserving the clipboard, and local history encryption.
