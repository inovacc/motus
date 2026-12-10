# Motus autonomous missions: current API and limits

Date: 2026-12-06  
Source revision: `9c94c28` plus the uncommitted `feat/autonomy-missions` changes

## Versioned submission

`motus_mission_submit` accepts the versioned `mission/1` contract and returns a `mission_id`. It
adapts to Motus's existing bounded objective loop and local SQLite operation record. Unknown
fields are rejected so a misspelled permission or limit cannot be silently ignored.

To resume an interrupted mission, pass its `mission_id` as `resume_of`; `objective` may then be
empty. The caller and `allow_mutations` scope must match the original mission. Motus subtracts
recorded model calls, Platform AI requests, tokens and elapsed time from the original limits.
Limits can be narrowed during resume, and that lower ceiling carries forward. A completed,
cancelled, failed or other caller's operation cannot be resumed through this contract.
If a process restart left no persisted aggregate usage summary, Motus refuses the resume rather
than starting over with a fresh budget.

```json
{
  "contract_version": "mission/1",
  "objective": "Read the current window and report whether it shows an error",
  "allow_mutations": false,
  "privacy_policy": "authorized_platform_ai",
  "execution_mode": "autonomous",
  "feedback_policy": "essential_only",
  "context_policy": "isolated",
  "remote_ai_provider": "inovacc_platform",
  "allow_host_inference": false,
  "allow_host_sampling": false,
  "persist_checkpoints": true,
  "max_steps": 12,
  "max_remote_ai_requests": 120,
  "max_duration_ms": 180000,
  "max_tokens": 200000
}
```

For an interrupted mission, add `"resume_of": "<mission_id>"` to the request and omit
`objective` when reusing the stored objective.

`allow_mutations` is required. `privacy_policy: authorized_platform_ai` is a caller declaration
that mission inputs and data needed for remote visual questions may be sent through the configured
Platform AI client. `mission/1` refuses to start unless `ai.base_url` resolves to the exact Platform
AI host used by acquisitions. Motus currently does not redact screen regions before `screen_ask`; do not use
remote visual questions for data the caller is not authorized to disclose.

Read mission state and results with `motus_operation` using `mission_id` as `operation_id`. The
default detail is a compact summary; `standard`, `detailed` and `diagnostic` are explicit opt-ins.
Cancel with `motus_cancel`. Responses from operation reads and synchronous objectives are capped
at 65,536 JSON bytes.

## What `mission/1` guarantees today

- `motus_mission_submit` starts the existing isolated agent loop and persists its operation and
  per-step checkpoints before returning. Sanitized contract version, mode, privacy declaration,
  mutation scope and limits are stored with the operation and returned by `motus_operation`.
- `motus_operation` and `motus_cancel` remain owner-scoped by the existing caller identity.
- Cancelling a parent operation shares its stop flag with a child-agent run; the child stops at its
  next cancellation boundary too.
- Host inference and MCP sampling are rejected; the configured Motus AI client is used, and its
  failure path does not fall back to the caller's model.
- `allow_mutations` is explicit. Existing tool policy, human-priority input and desktop arbitration
  still apply.
- A policy approval for a call with arguments is bound to the SHA-256 of those exact serialized
  arguments. Repeating the tool with changed arguments creates a separate approval request; the
  original approval cannot admit it. The operations database stores the digest, never the typed
  text or raw argument object. The exact arguments are kept separately in a DPAPI-encrypted local
  preview, exposed only by the explicit `motus approvals show <id>` command while the request is
  pending. The command checks that the preview's digest and tool match the pending record.
- When an objective's internal tool call is refused by policy, source now creates a payload-bound
  approval request, stores its preview encrypted, sets the mission cancellation flag, and records
  the interrupted operation with `awaiting_approval` plus the approval ID. The compact operation
  summary carries that ID. Its digest also includes the original mission ID and tool name, so an
  approval cannot transfer to another mission with the same arguments. After approval, an explicit
  `resume_of` starts a new bounded run; the policy gate admits only the same tool arguments once.
  A changed payload requires a new request.
- The main objective loop has bounded steps, duration and per-run tokens. `max_remote_ai_requests`
  applies an aggregate request cap shared with child-agent runs and remote visual questions;
  exhausted calls end with `budget_limit`.
  `max_duration_ms` also shares a deadline with child-agent runs; Motus finishes a tool call already
  in progress before it can stop at the next model boundary.
- `max_tokens` is an aggregate mission cap shared with child-agent runs and remote visual questions,
  alongside the agent loop's per-run cap. Motus reserves each concurrent request's output allowance before it starts and
  limits it to the remaining measured budget. It stops later requests when reported input plus output tokens exhaust it. Input usage is known only
  after a provider reply, so one in-flight request can put the measured total above the cap. Failed
  calls without a usage reply are not included in token totals. Operation usage reports attempted
  text and visual request counts and successful input/output tokens separately by modality. The
  configured cost estimate prices each modality against its own route; the combined amount is null
  when either route has no configured price.
- A process restart marks an executing operation interrupted. Resume is explicit and rereads the
  desktop; Motus does not automatically replay an uncertain external action.

## Deliberate limits

`interactive`, `supervised` and `diagnostic` are rejected as `execution_mode` values. The existing
operation detail levels remain available separately. There is no mission clarification channel,
interactive/supervised mission checkpoint, or automatically resumed durable job. The mission-internal approval pause is present in source and has been compiled, but its pause/approve/resume path has not been exercised end to end. Top-level approval preview, display, denial and changed-payload refusal were exercised separately; see the runtime evidence.

The new MCP tool is registered by the binary built from this worktree. The HTTP Motus process
already running in the inspected session is an older build and does not list
`motus_mission_submit`; starting or replacing that user process is a separate operator action.

The audit's synthetic JSON projections do not measure a live desktop mission, real visual inference,
Platform AI attribution, account usage, or result completeness. Those remain unproven pending an
authorized runtime scenario with controlled data. The production CLI was compiled and its isolated
MCP startup/tool catalog were exercised. No valid mission or mission-internal approval pause/resume was run; those behaviors remain unproven. Top-level approval display and denial were run separately.
