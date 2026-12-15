# Proposed architecture

This design is proposed. Phase 00 introduces no implementation.

```mermaid
flowchart TD
    Desktop[Desktop IDE] --> Core[Shared Rust core]
    MCP[MCP server] --> Core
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
| MCP interface | Rust rmcp SDK exposes experiment planning, execution and read operations through shared core policy. Agent requests require the same authority as desktop actions. |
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
