# Lumi chat for Motus

This Tauri host embeds the shared Lumi `LumiPanel` and implements its `PanelHost` through Motus's local MCP server. The panel source is the `shared/specs` submodule pinned by this worktree; initialize it after cloning with:

```powershell
git submodule update --init shared/specs
```

## Run

From the Motus repository root:

```powershell
task run:chat
```

The normal run uses the CSP in `tauri.conf.json`. It allows local scripts and styles, Tauri IPC, and local/data images; it denies objects, frames and base-URL changes. Do not add inline scripts or styles to the chat UI.

For visual debugging only, run:

```powershell
task run:chat -- --visual-debug
```

`--visual-debug` removes the webview CSP and disables content protection for the chat windows so a developer can inspect them. Close the app and relaunch without the flag to return to the default policy.

Platform AI authorization starts on for each Lumi session; `/autorizar off` blocks new requests for the rest of that session. `/acciones on|off` controls whether a mission may change the desktop or page and starts off. Lumi's readiness badge reads whether Motus can load its sealed credential and whether a valid HTTPS route and model are configured; it does not probe remote service availability. Motus operation steps are sent to Lumi as content-free progress events.

The top strip moves the borderless Lumi window. The video drop area accepts local MP4, MOV, M4V, WebM, MKV and AVI files. Lumi reads duration and media tracks locally with `ffprobe`, then requests Platform AI's estimate. Enter a job price ceiling and explicitly authorize the upload/job in Lumi. The client re-estimates immediately before upload, streams 64 MiB parts to `/v1/uploads`, completes the upload, creates a `/v1/knowledge/jobs` job with the approved ceiling, polls it, downloads the resulting archive and asks Platform AI for a reviewable Spanish procedure. The plan does not execute until the person selects **Iniciar pasos**; desktop changes still require `/acciones on` for the current session. The job ceiling does not cover separate temporary-storage charges, which the interface discloses.

The local-file flow requires FFmpeg's `ffprobe` to read media duration and track metadata. YouTube and Instagram page URLs are not supported by this local-file path; Platform's public-URL collection route only fetches public file bytes and does not turn a social-media page into a video stream. The authentication challenge handoff remains a separate feature.

The host does not collect passwords or authentication codes. Use Motus's existing credential setup in its tray menu; this chat does not implement the separate authentication-challenge handoff feature.
