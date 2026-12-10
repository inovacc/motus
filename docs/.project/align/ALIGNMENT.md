<!-- align head=9c94c28 date=2026-12-08 branch=feat/autonomy-missions -->
# Motus — Alignment Brief

**Headline:** Lumi chat/video exists as uncommitted work. A real recording was uploaded twice under the user's per-job cap, but neither analysis produced a reviewable plan; a Motus chat mission returned `give_up`.

## Verified state
- Worktree: `feat/autonomy-missions`, HEAD `9c94c28`, many dirty/untracked files including the complete `crates/chat/` feature — _proof:_ `git status --short --branch`, `git log -1 --oneline`.
- Lumi's source starts Platform AI authorization as enabled and desktop mutations disabled — _proof:_ `crates/chat/ui/main.tsx:39,52` and status badge at `:374-376`. The running window displayed “Platform AI autorizada · acciones bloqueadas”. The source-built duplicate-submit guard is newer than the running process.
- The supplied MP4 was locally inspected as 83.136 seconds, 3840×2160, 802 MiB. The live estimate was USD 0.243981. Two uploads/jobs were submitted with that maximum; each exceeded the five-minute processing follow-up window, so Lumi stopped polling. Platform AI offers no cancel route in this code path; jobs may still run under their accepted cap. No plan was received and no third job was started.
- A meeting-context mission was sent through Lumi. Motus returned a completed operation containing `give_up`; the chat rendered diagnostics and no usable summary. No repeated mission was submitted.
- `videoSubmittingRef` guards duplicate submissions and the processing timer starts after upload acceptance in source (`crates/chat/ui/main.tsx:~220-285`); latest changes are not rebuilt. `pnpm --dir crates/chat/ui test` previously reported 8 passing tests, before the latest blocked-state wording edit. This is a machine result, not a human verdict.
- Memory verdict: 4.7 GiB available, build `wait` because the workspace governor requires 8 GiB. The stale Lumi process was stopped; no current branch `motus-chat.exe` is running.

## The line
No confirmed project ambition tier or fresh horizon artifact is available; distance to project completion is unknown. This brief records observed results for the authorized Lumi test only.

## Drift and bugs
- `crates/chat/README.md` still says the person must enter video duration, while `inspect_video` obtains it locally with `ffprobe` (`crates/chat/src/main.rs:94-125,197`).
- The installed global Motus executable is older than this worktree and still presents the pause action; the worktree tray source removes that item. The installed executable was not replaced.
- Lumi's blocked-state estimate error referred to `/autorizar on`, a command the UI does not expose. Source now says to restart Lumi to restore the session default; compile/runtime observation is pending.
- The meeting-context mission's `give_up` reason is unknown. It is recorded in `docs/BUGS.md`; no root cause is asserted.

## Open questions / unverified
- Will the latest source compile and launch under the memory gate?
- Will Platform AI complete either remote video job, and what would its plan contain? No result is available to inspect.
- Why did the meeting-context mission give up, and can it produce a useful result without another authorized request?
- Is the README and remaining documentation aligned with all current dirty feature work? Full inventory and a delivery-weight measurement were not run.
