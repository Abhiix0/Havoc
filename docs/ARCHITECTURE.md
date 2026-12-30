# Architecture

Ghost owns the local execution authority.

```mermaid
flowchart TD
    Desktop[Desktop IDE] --> Core[Shared Rust core]
    Client[Local agent] -->|stdio| MCP[havoc-mcp]
    MCP -->|Windows named pipe| Desktop
    Core --> Discovery[Project discovery]
    Core --> Orchestration[Experiment orchestration]
    Orchestration --> Source[Source mutation]
    Orchestration --> Runtime[Runtime fault injection]
    Source --> Execution[Execution and isolation]
    Runtime --> Execution
    Execution --> Project[Authorized project snapshot]
    Execution --> Analysis[Evidence and findings]
    Analysis --> Storage[Local persistence]
    Orchestration --> Storage
```

| Boundary | Responsibility |
|---|---|
| Desktop presentation | Tauri 2 with React, TypeScript and Vite. Monaco and xterm.js are selected for source/diff and terminal views. The UI presents authorization, run status and reports. |
| MCP interface | rmcp 3.17.1 handles stdio. Version 2 private JSON frames carry typed operations and replies over one logon-scoped pipe. The client checks the version, sequential request ID and operation-specific response within the 32 KiB request and 256 KiB reply limits. Ghost checks the live project capability, generation and identity before returning scoped projections. The desktop Lab shares admission, Coordinator and Registry with native actions. The Coordinator reserves the ID before preflight. Native preparation waits for the tracked task and MCP clients poll by ID. Only native commands handle approval and Start. |
| Core and discovery | Rust owns execution policy and domain behavior. Inspect project structure, manifests and test conventions without running project commands. |
| Orchestration | Plan, authorize, prepare, activate, observe, stop, clean and evaluate. Preserve outcome and cancellation state across interfaces. |
| Execution and isolation | Tokio supports managed asynchronous work. Execution enforces target scope, snapshots, process ownership, budgets and cleanup. The [safety requirements](SAFETY.md) govern both interfaces. |
| Source mutation | Tree-sitter supports syntax-aware candidate selection. Apply changes to the snapshot and capture diffs and test evidence. |
| Runtime fault injection | The implemented fixture path applies request-index faults to a fixed loopback dependency in a network-disabled container. It records request, activation and owned-service lifecycle evidence. Broader development targets remain proposed. |
| Evidence and findings | Link raw observations to signals, findings and deterministic remediation. Preserve provenance and report incomplete evidence. |
| Local persistence | SQLite is the selected local store for experiment records and evidence. Redact before storage and restrict report disclosure. |

The [decision record](DECISIONS.md) keeps crate boundaries, interface coordination, isolation details and experiment schemas open.

Failure Intelligence reads durable experiment observations through a transport-independent Rust boundary. Mutation conclusions require a valid baseline and comparable test outcomes. Runtime attribution requires the approved fault to appear in the observed request timeline. Summary-only history and generic execution failures cannot establish application behaviour or a specific cause.

Trusted local Python projects use the same mutation adapter and coordinator as built-in fixtures. The approved workload selects one fixed unittest discovery directory. Mutants are derived from one verified baseline snapshot during preparation. Comparable test identities and outcomes support the mutation verdict and are recorded with the existing stage evidence.

The fixture coordinator in `havoc-core` shares an active-run reservation across mutation and runtime experiments. Tauri owns native confirmation and delegates exact-plan approval consumption to the core. A durable lifecycle intent precedes fixture preparation. The adapters commit baseline and experiment transitions before starting the associated workloads, and record typed observations before admitting the next stage. The registry remains authoritative for cleanup. Restart marks unfinished experiments interrupted, and verified reconciliation appends a cleanup transition without changing the previous observations.

## Imported source experiments

Rust derives readiness profiles during scoped discovery. Preview coverage
is independent of selectable mutation IDs. The desktop can request a
runner preference. Preparation repeats compatibility checks on the
immutable baseline. Node uses a fixed isolated test harness with an explicit
file list and Python uses fixed unittest discovery. Each stage runs in a
fresh container. Comparable outcomes require matching test identities,
adapter and dependency context. Legacy evidence without an adapter retains
its unittest meaning.

The native artifact picker grants a separate directory capability.
`dependency_lock` verifies the local closure and derives a bounded inventory.
`isolation::offline_python` handles both wheel and npm profiles. Approval
covers the project, manifest, lock, artifacts, installer, inventory and
pinned runtime. The coordinator reserves ownership before provisioning.
Only a cleaned, published and rehashed payload with a production binding
can be selected. Legacy opaque cache records remain ineligible. Restart
requires reselecting the matching folder. Removing a verified idle payload
uses registry ownership and recovery. Experiment authorization is separate.

Python mounts the payload at `/dependencies`. Node receives a nested
read-only mount at `/workspace/node_modules` on a mount point created in
the owned snapshot. The approved project directory is never the mount
point. The runner and project tests share an interpreter in the container,
so evidence assumes trusted code. No imported runtime target is enabled.
