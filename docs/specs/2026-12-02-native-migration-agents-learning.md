# MOTUS — Native Automation Migration, Specialized Agents, Skills and Persistent Learning Architecture

## 1. Purpose and relationship to the master specification

This document extends the existing Motus Autonomous Intelligence Runtime specification.

All requirements established in the master specification remain valid.

This extension introduces three additional architectural pillars:

1. Temporary native interoperability through FFI, followed by progressive migration to Rust.
2. An internal ecosystem of specialized agents, prompts, and reusable skills.
3. A persistent learning and knowledge management engine.

Motus must become an independent, continuously improving operational intelligence product within the InovaCC ecosystem.

Motus must not simply execute instructions. It must acquire reusable knowledge from its operations, validate that knowledge, preserve it, and apply it to future authorized objectives.

External harnesses must benefit from Motus intelligence without becoming responsible for maintaining Motus knowledge or reasoning through every individual action.

---

## 2. Recover the existing native automation initiative

There is an existing task, potentially still in the analysis or research phase, involving AutoIt, AutoIt scripts, or an equivalent native desktop automation implementation, potentially written in C or C++.

The exact dependency, repository, implementation language, and current progress must be discovered before making architectural assumptions.

Search the existing:

- Source repositories.
- Specifications.
- Architecture decision records.
- Implementation plans.
- Backlog.
- Issues.
- Active branches.
- Git worktrees.
- Research documents.
- Harness checkpoints.
- Dependency manifests.
- Previous implementation evidence.

Search for references to:

- AutoIt.
- AutoItX.
- AutoIt v3.
- AU3.
- Native desktop automation.
- Win32 automation.
- Windows UI Automation.
- Native C and C++ implementations.
- DLL interoperability.
- Foreign Function Interface.
- Existing Rust automation providers.

Identify the original initiative and reconcile its current status with this specification.

Do not duplicate existing implementation work.

Do not discard previous research.

Do not interrupt unrelated active implementation tasks.

Do not assume that the identified technology is necessarily AutoItX or that its complete source code is available.

Produce a discovery report documenting:

- Exact upstream project.
- Source availability.
- License.
- Redistribution restrictions.
- Supported platforms.
- Native interfaces.
- Available capabilities.
- Existing integration progress.
- Technical limitations.
- Recommended migration strategy.

---

## 3. Temporary FFI integration strategy

Once the existing dependency has been identified and its integration rights verified, integrate the required native functionality into Motus through a controlled FFI boundary.

The initial objective is to make the required automation capabilities operational without waiting for a complete Rust migration.

FFI is an explicitly transitional architectural dependency.

It must not become the permanent foundation of Motus automation.

Implement a layered architecture:

```text
Motus Core Runtime
        |
Automation Provider Contract
        |
Capability Router
        |
        +-- Native Rust Provider
        |
        +-- Legacy FFI Provider
                |
            Safe Rust Wrapper
                |
            Raw FFI Bindings
                |
            Native C ABI
                |
            Existing Native Implementation
```

If the upstream dependency exposes only C++ interfaces, introduce a minimal C-compatible ABI adapter where legally and technically appropriate.

Do not expose C++ objects, exceptions, STL containers, or compiler-specific structures directly across the Rust boundary.

Prefer existing documented C ABI interfaces whenever available.

---

## 4. FFI safety requirements

Isolate unsafe native interoperability inside a dedicated implementation boundary.

Consider the following crate organization, subject to repository discovery:

```text
crates/
  motus-core/
  motus-automation/
  motus-automation-contracts/
  motus-native-sys/
  motus-native-ffi/
  motus-automation-windows/
  motus-automation-linux/
```

The names are illustrative. Preserve existing repository naming conventions.

The raw bindings crate must contain only the necessary low-level native interoperability.

The safe wrapper must enforce:

- Ownership rules.
- Memory allocation boundaries.
- Resource cleanup.
- Pointer validation.
- Null handling.
- String encoding.
- Calling conventions.
- Thread affinity.
- Native handle lifetimes.
- Error translation.
- ABI compatibility.
- Architecture compatibility.
- Initialization and shutdown.
- Callback safety.
- Native exception containment.

Do not allow unsafe FFI calls to spread throughout Motus business logic.

Implement dependency integrity verification and secure library loading.

Pin the upstream version and record its provenance.

Prevent DLL search-order vulnerabilities.

Where native instability presents unacceptable risk, evaluate isolated worker-process execution instead of loading the dependency into the main Motus process.

FFI must not bypass the authorization and security policies of Motus.

---

## 5. Progressive native Rust migration

Define a capability-oriented migration strategy.

Do not attempt an uncontrolled, monolithic rewrite.

Identify each capability offered by the existing native implementation.

Examples include:

- Mouse movement.
- Mouse clicks.
- Keyboard input.
- Window enumeration.
- Window discovery.
- Window activation.
- Window state management.
- Native control discovery.
- Control interaction.
- Clipboard operations.
- Process inspection.
- Process execution.
- Application lifecycle management.
- Screen capture.
- Pixel inspection.
- Coordinate resolution.
- Wait conditions.
- Native dialog interaction.
- Accessibility inspection.

For each capability, maintain a migration record containing:

- Capability identifier.
- Existing implementation.
- Native Rust implementation status.
- Behavioral requirements.
- Dependency provenance.
- Platform support.
- Test coverage.
- Compatibility evidence.
- Known deviations.
- Remaining limitations.
- Migration readiness.

Use native Rust bindings and supported operating-system APIs where appropriate.

For Windows, evaluate the Windows Rust ecosystem, Win32 APIs, UI Automation, COM interoperability, and accessibility interfaces.

For other operating systems, implement independent providers behind the same capability contracts.

Do not incorrectly assume that Windows-specific automation functionality is portable without platform-specific implementation.

Where upstream source code cannot legally be ported, implement equivalent functionality independently using documented interfaces and authorized behavioral specifications.

Do not circumvent licensing or source-code restrictions.

---

## 6. Dual-provider execution and parity validation

During migration, Motus must support both the legacy FFI provider and the native Rust provider behind stable contracts.

Support capability-level routing.

Illustrative implementation states:

- LEGACY_ONLY
- RUST_EXPERIMENTAL
- PARITY_TESTING
- RUST_PREFERRED
- RUST_ONLY
- LEGACY_REMOVED

Use the legacy provider as a behavioral reference where appropriate.

Implement differential tests comparing:

- Returned values.
- Observable application state.
- Native error handling.
- Timing behavior.
- Unicode handling.
- Window and control resolution.
- Resource consumption.
- Failure recovery.
- Compatibility across supported operating-system versions.

Do not execute the same mutating operation twice against a live environment merely to compare providers.

Use isolated test environments, replayable fixtures, virtual machines, or read-only shadow comparison.

Once a native Rust implementation has demonstrated sufficient compatibility, promote it to the preferred provider for the corresponding capability.

Remove the legacy implementation for that capability only after validated migration.

Maintain rollback mechanisms throughout the transition.

The final architectural objective is to eliminate the transitional FFI dependency for the migrated automation functionality.

---

## 7. Internal specialized agent ecosystem

Motus must possess its own ecosystem of specialized agents.

An agent is a versioned operational role with:

- A defined mission.
- A bounded area of expertise.
- Input contracts.
- Output contracts.
- Available skills.
- Allowed capabilities.
- Knowledge scope.
- Execution constraints.
- Validation requirements.
- Escalation policies.
- Model selection policies.
- Resource budgets.

Do not implement every Motus behavior inside a single global system prompt.

The runtime must select the appropriate agent or combination of agents according to the received objective.

The internal agents must use the InovaCC Platform API for AI inference when necessary.

They must not depend on Claude Code, Codex, or another external harness to perform their reasoning.

Agents must remain independent from any particular model provider.

---

## 8. Agent orchestration engine

Implement a Motus Agent Orchestrator responsible for:

- Objective classification.
- Specialist selection.
- Agent composition.
- Task decomposition.
- Dependency resolution.
- Context preparation.
- Skill discovery.
- Knowledge retrieval.
- Execution budgeting.
- Contract validation.
- Result aggregation.
- Conflict resolution.
- Escalation.
- Completion verification.

Agents must communicate through typed and versioned contracts.

Do not rely on unrestricted conversational exchanges between agents as the primary orchestration mechanism.

The execution runtime must remain deterministic.

Agents may propose decisions, but deterministic application services must validate their outputs before execution.

Every agent invocation must be attributable to its parent operation.

Prevent recursive agent spawning, uncontrolled delegation, and unbounded inference loops.

---

## 9. Initial agent catalog

Establish an initial catalog of specialized agents.

### 9.1 Visual Intelligence Agent

Specializes in:

- Screenshot interpretation.
- UI understanding.
- Visual element identification.
- Dialog recognition.
- Application state classification.
- Accessibility evidence correlation.
- Visual verification.

### 9.2 Desktop Automation Agent

Specializes in:

- Application interaction.
- Native control automation.
- Window management.
- Keyboard and mouse orchestration.
- Application lifecycle operations.
- Operating-system capabilities.

### 9.3 Command Intelligence Agent

Specializes in:

- Command interpretation.
- Command preparation.
- Execution environment discovery.
- Output interpretation.
- Error diagnosis.
- Safe operational recovery.

### 9.4 Organization Agent

Specializes in:

- File organization.
- Folder organization.
- Information architecture.
- Resource inventory.
- Naming conventions.
- Taxonomy design.
- Hierarchical classification.
- Duplicate analysis.
- Organizational consistency.

The Organization Agent must perform an initial analysis before proposing any organizational changes.

### 9.5 Document Classification Agent

Specializes in:

- Document identification.
- Semantic classification.
- Metadata extraction.
- Content-based categorization.
- Document relationship discovery.
- Document lifecycle classification.
- Ambiguity detection.

Classification must not rely exclusively on file extensions.

### 9.6 Application Discovery Agent

Specializes in learning how applications operate.

It must identify:

- Application interfaces.
- Common workflows.
- Relevant controls.
- Navigation patterns.
- Dialog structures.
- Application capabilities.
- Supported automation mechanisms.
- Known limitations.
- Observable completion conditions.

Application-specific knowledge must be stored for future reuse.

### 9.7 Workflow Agent

Specializes in converting validated sequences of operations into reusable workflows.

It must identify recurring procedural patterns and propose structured, parameterized implementations.

### 9.8 Recovery Agent

Specializes in:

- Failure diagnosis.
- Recovery planning.
- Alternative execution strategies.
- Dependency failures.
- Application state reconciliation.
- Safe retry recommendations.

### 9.9 Learning Agent

Specializes in extracting reusable knowledge from completed operations, observed patterns, verified results, and authorized user corrections.

### 9.10 Knowledge Curator Agent

Specializes in:

- Knowledge validation.
- Knowledge consolidation.
- Duplicate detection.
- Contradiction detection.
- Knowledge versioning.
- Knowledge expiration.
- Knowledge quality assessment.
- Skill promotion.
- Knowledge revocation.

### 9.11 Verification Agent

Specializes in validating whether an objective has been achieved.

Its findings must be supported by observable evidence and deterministic verification whenever possible.

This catalog is an initial proposal, not a mandatory process-per-agent architecture.

Create independent agents only when they provide measurable architectural or operational value.

---

## 10. Agent and prompt registry

Create a persistent registry of agent definitions and prompts.

Prompts must be versioned artifacts.

They must not be hardcoded throughout the application.

Each agent definition should contain:

```yaml
id: organization-agent
version: 1.0.0
role: information-organization-specialist
description: Analyzes and organizes authorized resources.
prompt_ref: organization-agent/system/v1
skills:
  - document-classification
  - folder-taxonomy
  - duplicate-detection
  - organization-planning
capabilities:
  - filesystem.inventory
  - filesystem.metadata
  - document.inspect
  - organization.plan
output_contract: organization-plan/v1
knowledge_scopes:
  - general
  - organization
  - user-preferences
```

Agent definitions must not contain secrets or grant themselves permissions.

The effective capabilities must be the intersection of:

- Agent capabilities.
- Consumer authorization.
- User permissions.
- Operation constraints.
- Runtime security policy.

Support:

- Prompt versioning.
- Prompt inheritance.
- Prompt composition.
- Agent activation.
- Agent deactivation.
- Version rollback.
- Compatibility checks.
- Schema validation.
- Prompt regression testing.

Allow validated agent and prompt updates to become available without recompiling the Motus core runtime where technically appropriate.

---

## 11. Motus skill system

A skill is a reusable, versioned representation of procedural knowledge.

A skill must describe how Motus should perform a category of operations.

Skills are not simply arbitrary prompt fragments.

Each skill must define:

- Skill identifier.
- Name.
- Description.
- Version.
- Applicable objectives.
- Preconditions.
- Required capabilities.
- Input contract.
- Execution strategy.
- Deterministic rules.
- Decision points.
- Validation criteria.
- Known failure conditions.
- Recovery procedures.
- Security constraints.
- Knowledge dependencies.
- Evidence requirements.

A skill may combine:

- Structured instructions.
- Markdown documentation.
- Declarative workflows.
- Typed configuration.
- Deterministic rules.
- Validated application capabilities.
- References to known application behavior.

Support skill composition and parameterization.

Do not allow unrestricted scripts or arbitrary executable code to become automatically trusted skills.

Executable extensions require explicit validation, integrity verification, and authorization.

---

## 12. Skill storage and runtime loading

Use persistent, versioned storage for skills and their associated knowledge.

Prefer SQLite as the authoritative local registry, consistent with the broader Motus and InovaCC runtime architecture.

Support importing and exporting human-readable skill packages.

A proposed development representation is:

```text
skills/
  document-organization/
    SKILL.md
    manifest.toml
    input.schema.json
    output.schema.json
    workflow.json
    rules.toml
    verification.json
    tests/
```

The SQLite registry must record:

- Skill identity.
- Version.
- Content hash.
- Provenance.
- Dependencies.
- Activation status.
- Compatibility.
- Validation results.
- Usage history.
- Success metrics.
- Rollback references.

The runtime must load approved skill definitions dynamically.

Do not require recompilation of the Rust core for ordinary declarative skill updates.

The Rust core must remain responsible for validation, orchestration, policy enforcement, and execution.

---

## 13. Permanent knowledge architecture

Motus must maintain persistent knowledge independently from external harness sessions.

Distinguish the following memory classes.

### 13.1 Working memory

Temporary information associated with an active operation.

### 13.2 Episodic memory

Historical execution events, observations, outcomes, and recovery attempts.

### 13.3 Semantic memory

Validated knowledge about applications, documents, concepts, categories, and operational environments.

### 13.4 Procedural memory

Reusable knowledge describing how particular tasks should be accomplished.

Skills are a primary representation of procedural memory.

### 13.5 Preference memory

Explicitly supplied or appropriately validated user preferences.

Examples:

- Preferred document organization structures.
- Naming conventions.
- Preferred applications.
- Preferred automation methods.
- Notification preferences.
- Approval preferences.

### 13.6 Application knowledge

Persistent knowledge associated with specific applications and application versions.

### 13.7 Operational memory

Checkpoints, unfinished operations, scheduled jobs, dependencies, and continuity information.

### 13.8 Capability knowledge

Knowledge about available deterministic capabilities, their constraints, supported platforms, and expected behavior.

Each memory record must have an explicit scope.

Do not indiscriminately share knowledge between users, applications, consumers, or security contexts.

---

## 14. Persistent learning engine

Implement a controlled learning lifecycle.

Motus must learn from:

- Successfully completed operations.
- Verified execution results.
- Repeated operational patterns.
- Authorized user corrections.
- Explicit user preferences.
- Application observations.
- Validated recovery procedures.
- Reusable organizational strategies.
- Document classification results.
- Existing approved skills.
- Authorized external documentation.

Implement a lifecycle equivalent to:

```text
OBSERVED
    |
PROPOSED
    |
EVIDENCE_LINKED
    |
VALIDATING
    |
VALIDATED or REJECTED
    |
ACTIVATED
    |
MONITORED
    |
UPDATED / DEPRECATED / REVOKED
```

An observation is not automatically a fact.

An AI-generated conclusion is not automatically validated knowledge.

A successful execution does not automatically establish that the same procedure is universally safe.

All persistent learning must include provenance, applicable scope, validation evidence, and versioning.

Permanent memory must mean durable storage, not irreversible retention.

Provide mechanisms to inspect, correct, export, revoke, and delete learned knowledge according to applicable policies.

---

## 15. Learning loop

After an operation completes, evaluate whether it produced reusable knowledge.

The learning workflow must:

1. Retrieve the original objective.
2. Retrieve the execution evidence.
3. Identify successful and unsuccessful strategies.
4. Identify reusable operational patterns.
5. Separate context-specific observations from generalizable knowledge.
6. Detect whether an existing skill already covers the pattern.
7. Propose a new knowledge record or skill update.
8. Validate the proposed knowledge.
9. Detect contradictions with existing knowledge.
10. Evaluate security implications.
11. Activate the knowledge only after satisfying applicable validation rules.
12. Monitor future outcomes.

Avoid performing expensive learning inference after every trivial operation.

Use deterministic triggers to identify operations with meaningful learning potential.

Do not repeatedly learn the same fact.

Deduplicate knowledge by identity, content, semantic similarity, and applicable scope.

---

## 16. Knowledge confidence and provenance

Every persistent knowledge record must include:

- Knowledge identifier.
- Knowledge type.
- Content.
- Source.
- Associated evidence.
- Originating operation.
- Originating agent.
- Applicable scope.
- Creation timestamp.
- Last validation timestamp.
- Version.
- Validation status.
- Confidence indicators.
- Applicable application version.
- Usage history.
- Expiration policy.
- Revocation status.

Confidence must not depend exclusively on an LLM-generated confidence score.

Use observable evidence, repeated validation, deterministic checks, and user feedback.

Knowledge that depends on an application interface must be reconsidered when the application changes.

A previous successful workflow must not be executed blindly against a materially different environment.

---

## 17. Autonomous organization intelligence

Organization is an important reference implementation for the Motus learning architecture.

When Motus receives an instruction such as:

> Organize the documents and folders in this directory.

Motus must not immediately begin moving or renaming files.

It must first perform a structured discovery and analysis phase.

The Organization Agent must:

- Inventory authorized files and directories.
- Identify file types.
- Inspect available metadata.
- Determine document categories.
- Analyze content where necessary.
- Identify related documents.
- Detect duplicate candidates.
- Identify existing organizational conventions.
- Detect sensitive content.
- Detect ambiguous documents.
- Detect naming inconsistencies.
- Identify application-owned directories.
- Identify files that must not be modified.
- Estimate operation impact.

The objective is not merely to classify files by extension.

The objective is to understand their purpose and relationships.

---

## 18. Organizational taxonomy and planning

Based on the discovery phase, Motus must propose a suitable organizational taxonomy.

Possible categories include:

- Financial.
- Legal.
- Professional.
- Personal.
- Administrative.
- Technical.
- Educational.
- Contracts.
- Invoices.
- Receipts.
- Reports.
- Images.
- Manuals.
- Archives.
- Pending review.

These categories are examples, not a universal fixed taxonomy.

Motus must adapt the taxonomy to the actual contents, user preferences, organizational environment, and authorized objective.

Distinguish between:

- A document's format.
- A document's purpose.
- A document's subject.
- A document's associated entity.
- A document's date.
- A document's lifecycle.
- A document's sensitivity.
- A document's relationship to other documents.

Generate an explicit organization plan before mutation.

---

## 19. Organization execution contract

The Organization Agent must return a structured plan.

Illustrative result:

```json
{
  "operation_type": "document_organization",
  "analysis_status": "completed",
  "inventory": {
    "files": 1240,
    "directories": 38,
    "duplicate_candidates": 27,
    "ambiguous_files": 19
  },
  "taxonomy": {
    "strategy": "semantic_document_purpose",
    "categories": [
      "financial",
      "legal",
      "professional",
      "personal",
      "pending_review"
    ]
  },
  "proposed_actions": {
    "create_directories": 12,
    "move_files": 830,
    "rename_files": 74,
    "leave_unchanged": 410,
    "delete_files": 0
  },
  "execution_policy": {
    "dry_run_required": true,
    "approval_required": true,
    "overwrite_allowed": false,
    "deletion_allowed": false,
    "rollback_required": true
  },
  "learning_candidates": [
    "document-taxonomy",
    "user-naming-preferences",
    "document-classification-patterns"
  ]
}
```

The actual schema must be implemented and validated through deterministic application code.

All inventory and action counts must be calculated by Motus code, not estimated by the LLM.

---

## 20. Safe organizational execution

Before applying organizational changes:

- Generate an exact mutation plan.
- Validate every source and destination.
- Detect name collisions.
- Detect path conflicts.
- Detect locked files.
- Detect symbolic links and junctions.
- Detect protected directories.
- Detect cross-volume operations.
- Validate available storage.
- Evaluate application dependencies.
- Produce a dry-run result.
- Obtain approval when required.

Never delete duplicate candidates automatically.

Use deterministic content hashes for exact duplicate identification.

Semantic similarity must not be treated as proof that two documents are identical.

Implement a persistent mutation journal.

Support:

- Operation checkpoints.
- Move reconciliation.
- Integrity verification.
- Rollback.
- Partial failure reporting.
- Cancellation.
- Recovery after interruption.

Verify that file contents remain intact after organizational operations.

Where rollback is technically impossible, disclose the limitation and require the corresponding authorization before execution.

---

## 21. Learning from organizational operations

Once an organizational operation has been completed and verified, the Learning Agent must evaluate reusable knowledge.

Examples include:

- Preferred folder hierarchy.
- Document categories accepted by the user.
- Preferred naming conventions.
- Classification rules that demonstrated reliable results.
- Document relationships.
- Previously approved organizational strategies.
- Exceptions.
- Files and directories that should remain untouched.
- Classification ambiguities.
- Recovery strategies.

Distinguish between general organization knowledge and user-specific preferences.

Do not automatically convert a single contextual decision into a global preference.

Store validated procedural knowledge as a reusable skill or a versioned skill extension.

Store contextual knowledge and preferences in their corresponding memory scopes.

Future organization operations must retrieve this knowledge before generating a new plan.

Motus must progressively improve its organizational abilities without requiring the external harness to explain the same principles repeatedly.

---

## 22. Application-specific learning

Motus must acquire persistent knowledge about applications it interacts with.

For example, after interacting with an authorized application, Motus may learn:

- How to identify the main window.
- How to open settings.
- How to locate a particular control.
- How to recognize a successful login.
- How to identify an error dialog.
- Which accessibility mechanisms work.
- Which controls require alternative interaction strategies.
- Which verification conditions indicate success.

Store application knowledge using identifiers that consider:

- Application identity.
- Publisher.
- Executable identity.
- Application version.
- Operating system.
- Interface technology.
- Relevant environmental conditions.

Do not persist authentication credentials as learned knowledge.

Do not persist an authorization decision as a permanent permission merely because a previous operation was approved.

Knowledge reuse and permission reuse must remain separate concerns.

---

## 23. Promotion from learning to deterministic capabilities

Apply the InovaCC determinism-first engineering rule.

When Motus repeatedly performs the same reasoning or calculation, evaluate whether the behavior can be represented as:

1. A deterministic rule.
2. A structured classification contract.
3. A declarative workflow.
4. A reusable skill.
5. A native Rust capability.

Use an evolutionary promotion model:

```text
Observed behavior
        |
Validated knowledge
        |
Reusable skill
        |
Declarative workflow
        |
Deterministic implementation
        |
Tested production capability
```

Not every skill needs to become compiled code.

However, stable recurring behavior that can reliably be implemented deterministically must not remain dependent on expensive AI inference.

Examples include:

- File inventory.
- Duplicate detection.
- Folder hierarchy validation.
- Naming rules.
- Date parsing.
- Progress calculation.
- Scheduling.
- File integrity verification.
- Path collision detection.
- Known UI control identification.
- Validated application interactions.

Motus may propose the promotion of a behavior into production code.

Motus must not autonomously modify and activate its own production executable or bypass the established software release process.

Code promotion must follow repository development, testing, review, build, signing, and release policies.

---

## 24. Memory retrieval and context optimization

Before executing an operation, Motus must determine whether relevant validated knowledge already exists.

Implement a retrieval strategy using:

- Exact identifier matching.
- Structured SQLite queries.
- Metadata filtering.
- Full-text search.
- Semantic retrieval where justified.
- Application identity matching.
- Skill applicability evaluation.
- Knowledge validity checks.

Do not inject the entire memory database into every agent invocation.

Retrieve only relevant knowledge.

Use the smallest context necessary for successful execution.

Track:

- Knowledge retrieval effectiveness.
- Skill reuse.
- Memory hit rate.
- Inference calls avoided.
- External harness tokens avoided.
- Repeated operation cost.
- Knowledge validation failures.
- Obsolete knowledge detection.

Use the InovaCC Platform API for embeddings or semantic inference when appropriate and authorized.

Do not automatically upload the user's document collection or permanent memory database to a remote service.

---

## 25. Learning scheduler

Extend the Motus Scheduler with knowledge maintenance operations.

Support scheduled tasks for:

- Knowledge consolidation.
- Skill validation.
- Duplicate knowledge detection.
- Contradiction detection.
- Application knowledge revalidation.
- Expiration management.
- Search index maintenance.
- Embedding maintenance.
- Knowledge backup.
- Learning effectiveness analysis.
- Candidate skill promotion.

Learning operations must have independent resource budgets.

Do not continuously invoke an LLM when Motus is idle.

Prefer event-driven learning and deterministic maintenance.

The scheduler must prioritize active user operations over non-urgent knowledge maintenance.

---

## 26. Knowledge security and isolation

Treat all observations as untrusted until appropriately validated.

Documents, screenshots, websites, command output, and application interfaces may contain malicious instructions.

Do not allow observed content to become a trusted prompt merely because it was stored in permanent memory.

Implement protections against:

- Prompt injection.
- Memory poisoning.
- Skill poisoning.
- Knowledge contamination.
- Unauthorized cross-consumer knowledge retrieval.
- Credential persistence.
- Sensitive document disclosure.
- Unauthorized executable skill activation.
- Permission escalation.

Separate facts and observations from trusted instructions.

A learned statement must not modify the Motus security policy.

A skill must not expand its own permissions.

Persist sensitive knowledge only when necessary and authorized.

Provide configurable encryption, retention, redaction, isolation, and deletion mechanisms.

---

## 27. Native Motus interface extensions

Extend the Motus product interface with the following sections.

### Agent Center

Display:

- Available agents.
- Active agents.
- Agent versions.
- Assigned operations.
- Enabled skills.
- Inference consumption.
- Validation status.
- Agent configuration.

### Skills Library

Display:

- Installed skills.
- Learned skills.
- Proposed skills.
- Active versions.
- Validation evidence.
- Dependencies.
- Usage statistics.
- Success rates.
- Rollback history.

### Knowledge Center

Display:

- Persistent memories.
- Application knowledge.
- Learned preferences.
- Procedural knowledge.
- Pending validation.
- Contradictions.
- Expired knowledge.
- Revoked knowledge.

### Learning Activity

Display:

- What Motus learned.
- Why it learned it.
- Which operation produced the knowledge.
- What evidence supports it.
- Whether the knowledge is active.
- Which future operations may benefit from it.

### Native Migration Dashboard

Display:

- Available automation capabilities.
- Legacy FFI capabilities.
- Native Rust capabilities.
- Migration progress.
- Parity test results.
- Remaining dependencies.
- Provider selection.
- Known compatibility limitations.

The dashboard must obtain its information from actual runtime state.

Do not use synthetic progress indicators as substitutes for implementation evidence.

---

## 28. Learning-related notifications

Integrate learning events with the Motus Notification Engine.

Examples:

- Motus learned a new document classification pattern.
- A reusable organization skill is available.
- An application workflow has been validated.
- Existing application knowledge may be outdated.
- A skill update requires review.
- Conflicting user preferences were detected.
- A reusable deterministic capability has been proposed.
- A native Rust capability has replaced its legacy FFI implementation.

Ordinary learning notifications must be grouped and rate-limited.

Security-sensitive learning events must remain immediately distinguishable.

---

## 29. Suggested persistence model

Reconcile the following proposed entities with the existing SQLite schema:

```text
agents
agent_versions
agent_invocations
prompts
prompt_versions
skills
skill_versions
skill_dependencies
skill_validations
skill_usage
knowledge_records
knowledge_versions
knowledge_evidence
knowledge_relationships
learning_candidates
learning_validations
learning_events
user_preferences
application_profiles
application_knowledge
workflow_definitions
workflow_versions
capability_registry
automation_providers
capability_migrations
provider_parity_tests
organization_plans
organization_actions
mutation_journal
```

Do not introduce duplicate tables when equivalent infrastructure already exists.

Implement schema migrations, referential integrity, appropriate indexes, transactional updates, and recovery mechanisms.

SQLite must be the authoritative source for persistent local runtime knowledge and registry state.

Optional vector indexes must remain derived and reconstructable.

---

## 30. MCP integration extensions

Expose authorized Motus intelligence capabilities to external consumers through the existing MCP gateway.

Consider high-level operations equivalent to:

```text
motus_execute
motus_list_agents
motus_list_skills
motus_describe_skill
motus_search_knowledge
motus_propose_learning
motus_inspect_learning
motus_organize
motus_analyze_application
motus_schedule
motus_get_capability_status
```

These names are illustrative.

Avoid exposing dozens of unnecessary low-level tools to the harness.

Prefer a compact instruction-oriented interface with progressive capability discovery.

The external harness must not be responsible for selecting every internal agent, managing every skill, or preparing internal memory context.

Motus must automatically perform those responsibilities whenever sufficient information is available.

Explicit agent or skill selection may be supported for specialized consumers.

---

## 31. Additional implementation waves

Integrate these waves into the master Motus implementation plan.

Do not create an independent roadmap that conflicts with already active implementation work.

### Extension Wave A — Existing initiative recovery

Locate the native automation task, recover its research, validate licensing, and establish its current implementation status.

### Extension Wave B — Native interoperability foundation

Implement the automation provider contract, raw FFI bindings, safe wrappers, dependency integrity, and integration tests.

### Extension Wave C — Native Rust migration foundation

Create the capability migration registry, provider routing, parity test infrastructure, and initial Rust implementations.

### Extension Wave D — Agent and prompt registry

Implement versioned agent definitions, prompt management, specialist discovery, and deterministic orchestration.

### Extension Wave E — Skills runtime

Implement skill manifests, dynamic loading, skill composition, validation, activation, and rollback.

### Extension Wave F — Persistent knowledge

Implement memory classes, SQLite persistence, knowledge provenance, retrieval, isolation, and lifecycle management.

### Extension Wave G — Learning engine

Implement knowledge extraction, validation, consolidation, skill generation, learning candidates, and controlled activation.

### Extension Wave H — Organization intelligence

Implement the Organization Agent, Document Classification Agent, taxonomy analysis, dry-run planning, safe execution, rollback, and learning integration.

### Extension Wave I — Application learning

Implement application profiles, validated workflow discovery, application-specific memory, and knowledge reuse.

### Extension Wave J — Learning scheduler and notifications

Implement scheduled knowledge maintenance, learning notifications, and resource-aware background execution.

### Extension Wave K — Native product experience

Implement Agent Center, Skills Library, Knowledge Center, Learning Activity, and Native Migration Dashboard.

### Extension Wave L — Continuous optimization

Benchmark knowledge reuse, AI consumption, operation quality, migration progress, and autonomous completion.

Continue replacing legacy automation functionality with validated native Rust capabilities until the transitional dependency is no longer required for the supported scope.

---

## 32. Mandatory acceptance scenarios

### Scenario A — Existing task recovery

Motus development resumes the existing native automation initiative without duplicating prior analysis or implementation.

### Scenario B — FFI interoperability

Motus successfully executes an authorized native automation capability through the temporary FFI provider.

### Scenario C — Native Rust replacement

A capability previously provided through FFI is independently implemented in Rust, passes compatibility tests, and becomes the preferred provider.

### Scenario D — Specialized agent selection

A consumer submits a high-level objective.

Motus selects the appropriate internal specialist without requiring the consumer to identify the agent.

### Scenario E — Autonomous organization

Motus inventories a directory, classifies its contents, proposes a suitable taxonomy, generates a dry-run plan, obtains applicable authorization, executes the operation, and verifies the results.

### Scenario F — Permanent learning

After a verified organization operation, Motus stores validated organizational knowledge and a reusable skill.

Restart Motus and demonstrate that the knowledge remains available.

### Scenario G — Knowledge reuse

Submit a similar organization objective in a new session.

Motus retrieves relevant validated knowledge and adapts it to the new environment.

Measure whether repeated reasoning and inference consumption decrease.

### Scenario H — User correction

The user corrects a classification decision or organizational preference.

Motus validates the correction, updates the applicable knowledge scope, and preserves version history.

### Scenario I — Application knowledge

Motus learns a validated interaction procedure for an application and successfully reuses it in a later operation.

### Scenario J — Knowledge invalidation

An application changes its interface.

Motus detects that previously learned knowledge is no longer reliable and prevents blind reuse.

### Scenario K — Memory poisoning resistance

Untrusted document content attempts to introduce malicious persistent instructions.

Motus rejects the unauthorized instruction and prevents its activation as a skill or trusted knowledge.

### Scenario L — Disconnected harness

Motus performs an authorized scheduled learning or organization operation without Claude Code or Codex remaining connected.

### Scenario M — Deterministic promotion

A recurring AI-dependent behavior is converted into a tested deterministic Rust capability.

Demonstrate equivalent verified behavior with reduced inference consumption.

### Scenario N — Rollback

A file organization operation is interrupted.

Motus reconciles its mutation journal and safely resumes or rolls back according to the approved operation policy.

---

## 33. Final non-negotiable requirements

1. Recover and continue the existing native automation initiative.
2. Use FFI as a transitional integration mechanism.
3. Progressively migrate automation functionality to native Rust.
4. Isolate unsafe interoperability behind validated boundaries.
5. Respect upstream licensing and redistribution restrictions.
6. Maintain behavioral compatibility throughout migration.
7. Motus owns its internal specialist agents.
8. Motus owns its prompts and skill registry.
9. Motus owns its persistent memory and learning lifecycle.
10. External harnesses must not manage Motus internal intelligence.
11. Learned knowledge must survive application restarts.
12. Skills and knowledge must be versioned, inspectable, and revocable.
13. Organizational operations must begin with analysis, not mutation.
14. Learning must be based on evidence and validation.
15. Knowledge must never grant permissions.
16. Persistent memory must never become an unrestricted prompt injection channel.
17. Repeated deterministic behavior must progressively become production application logic.
18. Motus must not perform uncontrolled self-modification.
19. Autonomous learning must remain bounded by resource budgets.
20. All functionality must integrate with the existing Motus runtime, scheduler, notifications, security architecture, and InovaCC Platform API.

The ultimate objective is to transform Motus into an autonomous operational intelligence system that becomes progressively more capable through validated experience.

Every authorized operation should have the potential to improve Motus future performance, without requiring an external harness to repeatedly teach it how to perform the same task.

Motus must evolve from executing instructions to accumulating operational expertise, while remaining deterministic, auditable, secure, and independently functional.

Begin by reconciling this extension with the existing repository, active implementation tasks, and master specification. Produce an integrated implementation plan with evidence-based milestones, acceptance criteria, dependencies, and incremental delivery waves.