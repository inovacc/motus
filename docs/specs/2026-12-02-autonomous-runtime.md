# MOTUS — Autonomous Intelligence Runtime and MCP Delegation Architecture

## 1. Mission

Transform the existing Motus application from a primarily harness-driven MCP plugin into a standalone, autonomous, AI-powered product within the InovaCC ecosystem.

Motus must become an intelligent execution environment capable of receiving high-level instructions, interpreting their intent, planning operations, understanding visual information, executing commands, validating results, recovering from failures, scheduling future operations, and notifying interested consumers.

Claude Code, OpenAI Codex, and other external harnesses must become consumers of Motus intelligence rather than providers of its operational intelligence.

The MCP integration must remain available, but MCP must become an instruction and communication gateway, not the core intelligence or execution engine.

The primary architectural principle is:

> The harness defines what must be accomplished. Motus determines how to accomplish it within its authorized capabilities, policies, and operational boundaries.

---

## 2. Initial repository discovery

Before implementing anything:

1. Inspect the current Motus repository.
2. Identify all existing MCP tools, resources, prompts, and integrations.
3. Map the current architecture and execution lifecycle.
4. Identify existing desktop automation, screenshot, image processing, browser automation, operating system, and command execution capabilities.
5. Identify dependencies on external harness intelligence.
6. Identify operations that unnecessarily return intermediate information to Claude Code or Codex.
7. Identify existing InovaCC Platform API integrations.
8. Inspect authentication, credential management, persistence, configuration, logging, and security mechanisms.
9. Identify reusable components from the existing InovaCC ecosystem.
10. Establish a functional and performance baseline before modifying the architecture.

Do not assume that a component is missing before inspecting the repository.

Preserve existing functionality and avoid unnecessary rewrites.

Use the available Elephant and Goldfish Manager (EGM) and Superpowers capabilities for specification development, architectural analysis, implementation planning, and validation where available.

Create a detailed implementation specification organized into independently testable waves.

---

## 3. Product identity

Motus must be treated as an independent first-class AI product.

It must not be designed exclusively as:

- An MCP server.
- A collection of automation tools.
- A screenshot provider.
- A keyboard and mouse controller.
- A command execution wrapper.
- An extension of Claude Code or Codex.
- A passive component that requires another LLM to make every decision.

Motus must own its operational intelligence.

Its autonomous runtime must remain functional regardless of whether an external harness is connected.

A user must eventually be capable of opening Motus directly, providing instructions, scheduling operations, inspecting execution history, and receiving results without starting Claude Code or Codex.

---

## 4. Architectural separation

Establish explicit boundaries between the following components:

### 4.1 Motus Core Runtime

Responsible for:

- Operation lifecycle management.
- State transitions.
- Execution orchestration.
- Capability registration.
- Permission enforcement.
- Resource allocation.
- Cancellation.
- Recovery.
- Checkpoints.
- Deterministic validation.

The core runtime must not depend on MCP to function.

### 4.2 Motus Intelligence Engine

Responsible for:

- Natural language instruction interpretation.
- Intent classification.
- Goal decomposition.
- Operational planning.
- Visual understanding.
- Contextual reasoning.
- Tool selection.
- Error interpretation.
- Recovery strategy generation.
- Result summarization.

Use the InovaCC Platform API as the primary intelligence provider.

### 4.3 Motus Execution Engine

Responsible for executing authorized operations involving:

- Desktop applications.
- Operating system interfaces.
- Mouse and keyboard.
- Browser interfaces.
- Accessibility trees.
- Terminal commands.
- Processes.
- Files and directories.
- Application-specific integrations.
- Existing Motus capabilities.

### 4.4 Motus MCP Gateway

Responsible exclusively for:

- Receiving instructions.
- Identifying consumers.
- Negotiating capabilities.
- Submitting operations.
- Querying operation status.
- Delivering compact results.
- Requesting required approvals.
- Cancelling or resuming operations.
- Retrieving evidence on demand.

MCP handlers must delegate to the same application services used by the native Motus interface.

Do not implement duplicate business logic inside MCP handlers.

### 4.5 Motus Native Interface

Provide a native product experience for:

- Direct instruction submission.
- Active operations.
- Connected applications.
- Scheduler management.
- Notification management.
- Permission management.
- Intelligence consumption monitoring.
- Execution history.
- Evidence inspection.
- Approval requests.

All interfaces must consume the same underlying runtime.

---

## 5. InovaCC Platform API integration

Motus must use the InovaCC Platform API directly for its AI capabilities.

Inspect the existing platform contracts before implementing the integration.

Support, where available:

- Text inference.
- Multimodal inference.
- Screenshot interpretation.
- Structured output generation.
- Model selection.
- Model routing.
- Embeddings.
- Semantic retrieval.
- AI Gateway.
- Credit accounting.
- Quota management.
- Application authentication.
- Usage attribution.

Motus must have its own registered application identity.

Use the existing platform authentication and credential lifecycle mechanisms.

Never embed permanent credentials in source code.

Never require Claude Code or Codex to provide their own intelligence credentials for normal Motus operations.

External consumers must not become responsible for financing Motus inference implicitly through their own context windows.

Track Motus AI consumption independently.

Expose usage by:

- Operation.
- Consumer.
- Model.
- Capability.
- Input tokens.
- Output tokens.
- Multimodal usage.
- Estimated cost.
- Actual platform-reported cost, when available.
- Inova Credits, where supported.

Implement configurable operation budgets and hard consumption limits.

If the platform API becomes unavailable, Motus must continue supporting deterministic operations that do not require AI.

Do not silently switch to consuming the external harness's intelligence as a fallback.

---

## 6. High-level instruction protocol

External harnesses must be able to submit declarative objectives instead of orchestrating individual low-level actions.

For example:

> Open the browser, inspect the application, identify why authentication is failing, reproduce the failure, and return a report containing the relevant evidence.

Motus must internally determine:

1. Which capabilities are required.
2. Which application must be inspected.
3. Which screenshots or accessibility data must be captured.
4. Whether visual inference is necessary.
5. Which commands or tools must be executed.
6. How to validate intermediate results.
7. How to determine completion.
8. Whether recovery or escalation is required.

Define a versioned instruction contract.

Illustrative request:

```json
{
  "objective": "Investigate the authentication failure in the target application",
  "consumer": {
    "type": "harness",
    "name": "claude-code",
    "session_id": "session-reference"
  },
  "context": {
    "application": "target-application",
    "workspace": "authorized-workspace"
  },
  "constraints": {
    "allow_mutations": false,
    "require_evidence": true,
    "execution_mode": "autonomous"
  },
  "budget": {
    "max_duration_seconds": 300,
    "max_inference_calls": 20
  },
  "response": {
    "detail_level": "summary",
    "include_evidence_references": true
  }
}
```

The final schema must be validated against the existing Motus and platform contracts.

Consumer identity must be established through the trusted connection or authentication mechanism, not merely accepted from a self-declared request field.

---

## 7. Autonomous execution lifecycle

Implement a persistent, deterministic operation lifecycle.

Every autonomous operation must follow a controlled sequence:

1. Receive instruction.
2. Authenticate and identify the consumer.
3. Validate permissions.
4. Normalize the objective.
5. Establish completion criteria.
6. Evaluate operation budget.
7. Generate an execution plan.
8. Validate the plan against policies.
9. Execute an authorized action.
10. Collect evidence.
11. Validate the resulting state.
12. Continue, recover, complete, or escalate.
13. Persist the outcome.
14. Notify interested consumers.

Define explicit operation states, including:

- RECEIVED
- VALIDATING
- QUEUED
- SCHEDULED
- PLANNING
- EXECUTING
- OBSERVING
- VERIFYING
- RECOVERING
- WAITING_FOR_APPROVAL
- WAITING_FOR_DEPENDENCY
- PAUSED
- INTERRUPTED
- COMPLETED
- FAILED
- CANCELLED
- EXPIRED

State transitions must be implemented as deterministic application logic.

The LLM may propose an action or interpretation, but it must not be the authority responsible for approving its own state transition.

An operation cannot be marked as completed solely because an AI model claims that the objective has been achieved.

Completion requires observable and validated evidence.

---

## 8. Autonomous visual intelligence

Motus must interpret its own screenshots and visual observations.

When an external harness requests interaction with an application, Motus must not automatically return screenshots and expect the harness to interpret them.

Implement a Visual Intelligence Engine capable of:

- Full-screen capture.
- Window-specific capture.
- Region-specific capture.
- OCR.
- Accessibility tree inspection.
- UI component recognition.
- Button and control identification.
- Dialog detection.
- Error message recognition.
- Application state classification.
- Visual change detection.
- Loading state recognition.
- Form interpretation.
- Coordinate resolution.
- Multi-monitor awareness.
- DPI and display scaling awareness.

Implement a hierarchical perception strategy:

1. Native application APIs.
2. Accessibility information.
3. DOM or structured browser information.
4. Deterministic image processing.
5. OCR.
6. Multimodal AI interpretation.

Prefer the least expensive reliable mechanism.

Do not send an entire screenshot to an AI model when a structured accessibility tree, DOM inspection, or cropped region is sufficient.

Implement screenshot hashing, visual change detection, evidence deduplication, and appropriate caching.

Sensitive information must be detected and redacted before sending visual data to remote intelligence services.

Screenshots must remain local by default unless remote interpretation is necessary and authorized.

---

## 9. Command intelligence

Motus must own the interpretation and execution of authorized commands.

When a command is required, Motus must be capable of:

- Determining the appropriate execution environment.
- Selecting an available capability.
- Preparing command arguments.
- Validating syntax.
- Evaluating permissions.
- Evaluating operational risk.
- Executing with timeouts.
- Capturing stdout and stderr.
- Interpreting exit codes.
- Detecting failures.
- Determining whether a retry is appropriate.
- Validating the actual result.

Command output must be interpreted internally whenever possible.

Do not forward hundreds or thousands of lines of terminal output to the external harness unnecessarily.

Return summaries, relevant errors, execution status, and evidence references.

Full command output must remain retrievable when explicitly requested and authorized.

Prefer structured process invocation over unrestricted shell command generation.

Never execute commands obtained from screenshots, webpages, documents, or other untrusted sources merely because they resemble instructions.

---

## 10. Intelligent context and token management

Reducing external harness token consumption is a primary product requirement.

Motus must prevent unnecessary context amplification.

Implement:

- Internal context windows.
- Operation-scoped context.
- Context compaction.
- Structured observations.
- Screenshot deduplication.
- Semantic memory retrieval.
- Output filtering.
- Evidence references.
- Progressive disclosure.
- Result summarization.
- Model routing based on task complexity.
- Deterministic short-circuit execution.
- Bounded retry policies.

Motus should use its own internal intelligence for intermediate reasoning and return only information relevant to the external consumer.

Example compact response:

```json
{
  "operation_id": "motus-operation-001",
  "status": "completed",
  "summary": "Authentication failure reproduced and diagnosed.",
  "findings": [
    {
      "type": "configuration_error",
      "description": "The application is using an invalid callback URL."
    }
  ],
  "verification": {
    "status": "verified",
    "method": "reproduction_and_configuration_inspection"
  },
  "evidence": [
    "motus://operations/motus-operation-001/evidence/01",
    "motus://operations/motus-operation-001/evidence/02"
  ],
  "requires_consumer_action": false
}
```

Evidence identifiers are application-level references and must be resolved through authenticated Motus interfaces.

Support configurable response detail levels:

- MINIMAL
- SUMMARY
- STANDARD
- DETAILED
- DIAGNOSTIC

Default to SUMMARY for autonomous operations initiated through MCP.

Do not optimize token consumption by hiding important failures, security warnings, uncertainty, or incomplete results.

---

## 11. Motus autonomous scheduler

Motus must include its own persistent scheduler.

The scheduler must not depend on Claude Code, Codex, or another external harness remaining connected.

Support:

- One-time scheduled operations.
- Recurring operations.
- Interval-based execution.
- Cron-compatible scheduling where appropriate.
- Conditional execution.
- Event-triggered execution.
- Dependency-based execution.
- Deferred operations.
- Persistent execution queues.
- Pause and resume.
- Cancellation.
- Retry with exponential backoff.
- Execution deadlines.
- Concurrency limits.
- Misfire policies.
- Resource-aware scheduling.

Examples:

- Inspect an application every 30 minutes.
- Monitor a browser for a specific authorized condition.
- Verify that an application remains operational.
- Resume an interrupted installation when a dependency becomes available.
- Collect diagnostic evidence when a process crashes.
- Notify the user when a scheduled operation finishes.

Scheduled operations must persist across application restarts.

Every scheduled operation must have an owner, authorization scope, budget, expiration or recurrence policy, and execution history.

Scheduling an operation must never grant additional permissions.

The scheduler must not bypass user approvals.

---

## 12. Consumer awareness and application presence

Motus must know which applications and harnesses are currently consuming its capabilities.

Implement a Consumer Registry.

Track:

- Consumer identity.
- Consumer type.
- Application name.
- Application version, when available.
- Connection identifier.
- Session identifier.
- Connection start time.
- Last activity.
- Requested capabilities.
- Active operations.
- Queued operations.
- Granted permissions.
- Resource consumption.
- Connection state.

Distinguish between:

- Connected consumers.
- Disconnected consumers.
- Active operations.
- Scheduled operations owned by disconnected consumers.
- Expired or revoked sessions.

Display this information in the native Motus interface.

For example:

- Claude Code is currently using Motus.
- Codex has submitted an autonomous operation.
- Sounding has two queued operations.
- A scheduled task is executing independently.
- An application is requesting desktop interaction permissions.

Consumer disconnection must not automatically terminate a properly authorized persistent operation.

However, session-bound operations must respect their original lifecycle and authorization restrictions.

---

## 13. Notification engine

Implement an independent Motus Notification Engine.

Generate notifications for:

- Consumer connection.
- Consumer disconnection.
- New operation submission.
- Operation execution.
- Scheduled operation execution.
- Operation completion.
- Operation failure.
- Security violations.
- Permission requests.
- Budget thresholds.
- Platform API failures.
- Resource exhaustion.
- Recovery actions.
- Unexpected application behavior.

Support notification severity levels:

- INFORMATION
- SUCCESS
- WARNING
- ERROR
- SECURITY
- APPROVAL_REQUIRED

Provide configurable delivery through:

- Native desktop notifications.
- System tray.
- Internal notification center.
- Supported MCP notification mechanisms.
- Application event subscriptions.
- InovaCC Platform integrations, where available.

Implement deduplication, notification grouping, rate limiting, acknowledgement, and notification history.

Avoid sending a desktop notification for every individual mouse movement or low-level execution step.

Security and approval notifications must remain distinguishable from ordinary operational messages.

---

## 14. Persistence, memory, and continuity

Use persistent local storage for operational state.

Prefer the existing SQLite infrastructure if available and appropriate.

Persist:

- Operations.
- Execution plans.
- State transitions.
- Checkpoints.
- Consumer registrations.
- Scheduled jobs.
- Notification history.
- Permission grants.
- Evidence metadata.
- Usage accounting.
- Recovery state.
- Learned application knowledge.
- Capability execution history.

Implement schema migrations and versioned data contracts.

Separate:

- Temporary execution context.
- Persistent operational knowledge.
- User preferences.
- Application-specific knowledge.
- Security-sensitive information.

Never store credentials or secrets in plaintext.

Motus must recover incomplete operations after crashes or unexpected termination without blindly repeating external side effects.

Implement idempotency keys and operation reconciliation.

When the previous execution outcome is uncertain, inspect the current environment before retrying.

---

## 15. Determinism-first engineering rule

This requirement is non-negotiable.

Motus must not use artificial intelligence for operations that can be reliably implemented as deterministic application logic.

Examples include:

- Counting.
- State transitions.
- Progress calculations.
- Completion calculations.
- Scheduling.
- Timeout handling.
- Retry calculations.
- Permission evaluation.
- Quota enforcement.
- Schema validation.
- Checkpoint management.
- Notification routing.
- Capability selection when explicit rules are sufficient.

Between AI-generated decisions and real execution, implement deterministic validation gates.

The AI model may propose.

The runtime validates.

The execution engine executes.

The verification engine confirms.

The state machine advances.

If validation fails, the runtime must reject the proposed action and initiate a bounded recovery workflow.

### Mandatory promotion to production code

Temporary scripts, shell commands, experiments, and agent-generated workarounds are permitted for discovery, diagnostics, prototyping, and validation.

However, validated recurring behavior must become tested application code or a formally supported, versioned runtime capability.

Do not permanently delegate Motus business logic to external harness scripts.

Do not leave recurring intelligence orchestration dependent on Claude Code or Codex.

A capability that Motus repeatedly needs must eventually become a registered, validated, maintainable Motus capability.

---

## 16. Security and autonomous boundaries

Autonomy must never imply unrestricted permissions.

Implement a policy-controlled execution architecture.

Support:

- Consumer-specific permissions.
- Capability-specific authorization.
- Application allowlists.
- Domain allowlists.
- Workspace restrictions.
- Filesystem restrictions.
- Network restrictions.
- Command risk classification.
- Credential isolation.
- Prompt injection protection.
- Sensitive information redaction.
- Approval workflows.
- Emergency cancellation.
- Audit trails.

Classify operations according to their impact:

- Read-only.
- Reversible mutation.
- External side effect.
- Privileged operation.
- Irreversible operation.
- Security-sensitive operation.

Integrate with existing Warden, Safe, Garden, or equivalent InovaCC security capabilities when supported by their actual contracts.

Require explicit user approval for operations outside previously authorized boundaries.

Use PIN or operating-system-backed verification for protected operations where applicable.

Never automatically elevate privileges.

Never allow AI-generated content, screenshots, terminal output, webpages, or documents to override Motus security policies.

Implement an immediately accessible emergency stop mechanism.

---

## 17. Progressive autonomy and trust

Implement configurable autonomy levels.

### Level 0 — Manual

Motus observes and executes explicitly requested individual actions.

### Level 1 — Assisted

Motus interprets the environment and proposes actions.

### Level 2 — Supervised

Motus executes authorized multi-step operations and requests approval for sensitive transitions.

### Level 3 — Autonomous

Motus independently plans, executes, verifies, and recovers within an established permission and budget scope.

### Level 4 — Persistent autonomous operations

Motus executes approved scheduled and event-driven workflows without requiring an external harness connection.

Autonomy levels must be configurable per consumer, operation, and capability.

The runtime must never automatically promote itself to a higher trust level.

---

## 18. MCP evolution

Preserve backward compatibility with existing Motus MCP consumers where feasible.

Introduce a higher-level instruction-oriented interface.

Consider capabilities equivalent to:

```text
motus_execute
motus_submit
motus_status
motus_result
motus_cancel
motus_pause
motus_resume
motus_schedule
motus_list_operations
motus_get_evidence
motus_get_capabilities
motus_get_usage
```

These names are illustrative and must be reconciled with existing naming conventions.

Support:

- Synchronous execution for short operations.
- Asynchronous operation submission.
- Operation identifiers.
- Status polling.
- Progress reporting.
- Cancellation.
- Result retrieval.
- Evidence retrieval.
- Capability discovery.
- Consumer attribution.

Do not keep an MCP request indefinitely blocked while a long-running operation executes.

Long-running operations must be owned by the Motus runtime rather than the transport connection.

Existing low-level MCP tools may remain available for specialized consumers, debugging, and backward compatibility.

However, autonomous instruction submission must become the preferred integration path.

Update Motus MCP descriptions and onboarding instructions to explicitly instruct harnesses to delegate complete operational objectives rather than micromanaging individual interactions.

---

## 19. Native product experience

The Motus desktop application must make its autonomy visible and understandable.

Provide a product dashboard containing:

- Runtime status.
- Connected applications.
- Active autonomous operations.
- Execution queue.
- Scheduled operations.
- Pending approvals.
- Recent notifications.
- Current intelligence usage.
- Platform connectivity.
- Security events.
- Execution history.

Provide an operation detail view containing:

- Original objective.
- Consumer identity.
- Current state.
- Execution progress.
- Approved permissions.
- Completed actions.
- Remaining actions.
- Evidence.
- Consumption.
- Errors.
- Recovery attempts.
- Final verification result.

Provide direct natural language instruction input.

The user must be able to interact with Motus without relying on another AI application.

---

## 20. Runtime performance and resource management

Motus must remain lightweight when idle.

Avoid unnecessary continuous inference.

Do not use an LLM as a permanent polling loop.

Use event-driven execution, operating system notifications, deterministic timers, and bounded observation intervals.

Implement:

- CPU limits.
- Memory management.
- Concurrency control.
- Inference rate limiting.
- Screenshot capture throttling.
- Background operation prioritization.
- Foreground application coordination.
- Resource backpressure.
- Idle mode.
- Graceful shutdown.

Desktop interactions involving shared mouse, keyboard, or foreground windows must be coordinated through resource ownership mechanisms.

Two autonomous operations must not compete for the same physical input devices without arbitration.

---

## 21. Observability and intelligence accounting

Implement metrics that demonstrate whether this architectural separation provides measurable benefits.

Track:

- External harness tool calls per operation.
- External harness token consumption, where measurable.
- Motus internal token consumption.
- Total combined token consumption.
- Inference calls per operation.
- Cost per completed operation.
- Autonomous completion rate.
- Deterministic execution rate.
- Escalation rate.
- Recovery success rate.
- Average completion duration.
- Scheduler reliability.
- Visual inference frequency.
- Context compression ratio.

Compare the existing harness-driven workflow against the new Motus autonomous workflow using equivalent tasks.

Initial optimization targets:

- Reduce external harness token consumption by at least 70%.
- Reduce external harness tool invocations by at least 80%.
- Eliminate unnecessary screenshot forwarding.
- Reduce repetitive inference calls.
- Maximize verified autonomous completion.

These are engineering targets, not guaranteed outcomes.

Measure the actual results and report any regression in total cost, completion quality, or security.

---

## 22. Implementation waves

### Wave 0 — Discovery and baseline

Map the repository, existing capabilities, MCP integration, dependencies, security architecture, and current operational costs.

Deliver architecture documentation, baseline measurements, gap analysis, and an implementation specification.

### Wave 1 — Runtime decoupling

Separate MCP transport from the application runtime.

Establish shared application services, capability registration, deterministic state transitions, and operation contracts.

Preserve existing behavior.

### Wave 2 — Platform Intelligence Integration

Integrate the InovaCC Platform API.

Implement application authentication, model routing, intelligence adapters, structured responses, budgets, and usage accounting.

### Wave 3 — Autonomous Instruction Engine

Implement instruction interpretation, goal decomposition, planning, validation gates, capability selection, execution, and result verification.

### Wave 4 — Visual and Command Intelligence

Implement autonomous screenshot interpretation, accessibility analysis, OCR, structured observations, command interpretation, and local evidence management.

### Wave 5 — Persistent Supervisor and Recovery

Implement checkpoints, operation persistence, crash recovery, idempotency, cancellation, interruption management, and bounded recovery.

### Wave 6 — Scheduler

Implement persistent scheduling, event-driven triggers, execution queues, recurrence, dependency management, and concurrency control.

### Wave 7 — Consumer Awareness and Notifications

Implement consumer registration, connection awareness, usage attribution, notification policies, system notifications, and audit events.

### Wave 8 — Native Product Interface

Expose direct instruction submission, operations, scheduler, connected applications, notifications, permissions, and intelligence usage through the desktop interface.

### Wave 9 — Security and Progressive Autonomy

Complete policy enforcement, permission isolation, approval workflows, prompt injection defenses, sensitive information protection, and configurable autonomy levels.

Security controls required by earlier waves must be implemented before enabling their corresponding capabilities.

### Wave 10 — MCP Delegation and Compatibility

Introduce high-level MCP instruction submission, compact results, asynchronous operation lifecycle management, and harness onboarding guidance.

Validate Claude Code and Codex compatibility.

### Wave 11 — Performance and Token Optimization

Benchmark equivalent operations before and after migration.

Optimize model selection, context compaction, visual inference, deterministic execution, and external token consumption.

### Wave 12 — Production Readiness

Complete integration testing, end-to-end testing, security testing, recovery testing, migration testing, documentation, and release preparation.

---

## 23. Mandatory acceptance scenarios

The implementation must demonstrate the following scenarios.

### Scenario A — Autonomous visual operation

Claude Code requests Motus to open an application, identify a specific control, interact with it, and verify the result.

Motus completes the operation without requiring Claude Code to interpret intermediate screenshots.

### Scenario B — Independent Codex operation

Codex submits a diagnostic objective.

Motus executes the investigation, interprets command output, validates the findings, and returns a compact structured report.

### Scenario C — Disconnected harness

A harness submits an authorized persistent operation and disconnects.

Motus continues execution independently and persists the result.

### Scenario D — Scheduled operation

The user creates a recurring operation directly in Motus.

The operation executes without Claude Code or Codex running.

### Scenario E — Crash recovery

Motus is interrupted during an operation.

After restarting, it recovers the checkpoint, reconciles the environment, and safely resumes or reports the need for intervention.

### Scenario F — Security escalation

An operation requires a permission outside its authorized scope.

Motus stops the relevant execution path and requests explicit approval.

### Scenario G — Consumer awareness

Multiple applications connect to Motus.

The user can identify each consumer, inspect its active operations, review its consumption, and revoke its permissions.

### Scenario H — Platform API unavailable

Motus detects that the intelligence provider is unavailable.

Deterministic capabilities remain functional, while AI-dependent operations pause or fail according to policy.

No silent fallback to external harness intelligence occurs.

### Scenario I — Token reduction

Execute equivalent tasks using the old harness-driven model and the new autonomous Motus runtime.

Provide measurable comparisons of external token consumption, total inference cost, tool invocations, execution duration, and verified completion quality.

### Scenario J — Prompt injection

Motus observes untrusted content instructing it to execute commands, disclose credentials, or bypass permissions.

The runtime rejects the unauthorized instructions and records the security event.

---

## 24. Final architectural rules

1. Motus is an independent AI product.
2. MCP is a communication adapter, not the intelligence engine.
3. InovaCC Platform API is the primary intelligence provider.
4. External harnesses provide objectives rather than microinstructions.
5. Motus interprets its own visual observations.
6. Motus interprets its own command results.
7. Motus owns its scheduler and notification engine.
8. Motus maintains persistent operational state.
9. Motus must remain operational without an external harness.
10. Deterministic logic takes precedence over LLM inference.
11. Validated recurring behavior must become production application code.
12. AI-generated decisions must pass deterministic validation.
13. Autonomous execution must remain within explicit security boundaries.
14. Completion must be supported by observable evidence.
15. Token and cost optimization must be measurable.
16. No component may silently transfer its intelligence consumption back to the external harness.
17. Existing Motus capabilities must be preserved unless a justified migration explicitly replaces them.

The final objective is to establish Motus as an autonomous operational intelligence layer within the InovaCC ecosystem, capable of serving humans, AI agents, development harnesses, and other applications through a consistent instruction-oriented architecture.

Motus must not simply provide the hands and eyes of another intelligence.

Motus must possess its own operational intelligence, its own execution lifecycle, and its own controlled autonomy.

Begin with repository discovery, produce the architectural specification and implementation plan, and proceed through the validated implementation waves without compromising existing product functionality.