# Development roadmap

**Phase 00 status:** Complete. See the [Phase 00 completion report](migration/PHASE_00_REPORT.md).

**Phase 01 status:** Complete on Windows x64. Repository-owner native-launch verification passed.

**Phase 02 status:** Complete on Windows x64. Native directory selection, read-only discovery, project switching and the Rust and frontend quality gates passed.

**Phase 09 status — PARTIAL / OWNER ACCEPTANCE PENDING.** The Windows Ghost IDE supports independent file inspection, scoped mutation discovery and preparation, and project-aware persisted history. Phase 09-R also corrects diagnostic freshness, contextual navigation, source presentation, sensitive-path exclusions, and mutation lifecycle accounting. The real Docker suite and a repeated runtime matrix passed with existing limits. The earlier runtime baseline timeout was not reproduced and its cause remains unresolved. The ESLint upgrade cleared the reported minimatch advisories. Historical scanner matches were traced to demo and test inputs, and existing Rust dependency warnings remain.

Native WebView2 verification at 125% covered all seven workspaces at four window sizes, scoped execution and approval expiry, and persisted history beyond the first global page. Windows scaling at 100% and 150%, Linux core tests, and Windows file-symlink coverage remain unverified in this environment. Native Docker-unavailable and unresolved-recovery project-switching journeys still need dedicated verification. Owner review and hands-on acceptance are pending.

**X02 offline provisioning.** Analysis exposes a local wheel picker, separate native authorization and explicit provisioning. Registry v9 binds the verified payload to its project, inputs, installer and pinned Python runtime. Legacy v7 payloads have no production binding. Re-select the folder after restart for verification. Python unittest accepts an exact reverified wheel binding. Pytest remains gated pending an approved wheel closure. Idle removal requires fresh verification, no pending work and ownership-checked cleanup. Native acceptance remains outstanding.

**X04 Node.** The owner approved only inert local hash-locked tarballs. Dependency-free JS and erasable TS experiments passed with one killed mutant and one survivor. The nested npm experiment `c2de82d3-cf72-4057-831b-57c1f6a22886` verified read-only ESM and CJS resolution and the same score. During a combined repeat, experiment `a460cceb-a791-4059-9ecb-90b7fd99981d` recorded a 28,456 ms passing baseline, one timeout and one unrun mutant. Cleanup was verified. Native acceptance and stable timing remain open.

**X03 unittest verification.** The first wheel-backed run passed its baseline but timed out on both mutants. A repeat with unchanged limits (`56c8c1a2-eb14-4384-abc8-dad62cc6bb7f`) passed the baseline and recorded one killed mutant and one survivor. The registry was reopened to check all three stage bindings and the finding. Full native acceptance is outstanding.

**X02 Docker regression.** In `real_selected_projects_run_comparable_unittest_experiments`, run `9bbbf8bb-224f-4254-adbf-00ec31022db5` passed with one killed and one survived. The next baseline (`df60937a-15f4-4d53-a5e9-a0ce56e7cc62`) timed out after 22,109 ms. Both mutants stayed unrun, the score was absent and cleanup was verified. The cause remains unconfirmed. Keep the existing execution limits.

A subsequent isolated rerun passed three imported tests. Experiment `fefcf85f-0e22-47be-834a-093de902b4a2` recorded a passing baseline, one inconclusive mutant with unverified cleanup and one unrun mutant. Windows connected standby events 506 and 507 spanned 14:57:48 to 18:06:30 on 2026-12-28. Resource `4582451d-d8b6-41f6-911a-26df79cb0961` remained in recoveryRequired. Reopening the retained registry and running the ownership-checked coordinator reconciled it with zero pending resources. This does not explain the earlier short timeouts.

**X02 release blocker.** An imported-unittest cancellation and restart regression left an owned resource pending after the first reconciliation. A later ownership-checked recovery cleared it. Three focused reruns passed. The original failure remains unexplained, and the regression now reports the blocker and resource identity on recurrence.

**Phase 08 status:** Verified on Windows x64. Investigation reports were checked against persisted imported mutation evidence and real Docker runtime observations. Native WebView2 opened a finding and resolved its supporting unittest evidence. Owner acceptance is pending.

**Phase 07 status:** Verified on Windows x64 with Docker Desktop Linux containers. Three consecutive imported Python unittest experiments produced a passing baseline, one killed mutant, one surviving mutant, and verified cleanup. Native verification covered folder selection, explicit approval, preparation cancellation, and history after restart. Imported execution is limited to trusted, dependency-free Python unittest projects. Owner acceptance is pending.

**Phase 06 status:** Verified on Windows x64. Three consecutive real Docker matrices passed all seven faults. The native Runtime Lab verified authorization, latency and retry observations, cancellation, and cleanup after an interrupted run. The historical container remains untouched because its durable ownership record is unavailable. Owner acceptance is pending.

**Phase 05 status:** Complete for read-only Python and JavaScript/TypeScript discovery and for controlled Windows x64 fixture runs. Python, JavaScript and TypeScript fixtures passed native Docker verification. Owner acceptance is pending.

**Phase 04 status:** Complete for HAVOC-owned fixtures on Windows x64 with Docker Desktop Linux containers. Native authorization, isolation, cancellation, timeout and restart cleanup were verified. Owner acceptance is pending.

**Phase 03 status:** Complete on Windows x64. Native fixtures, bounded output and process-tree cleanup passed verification. Owner acceptance is pending.

| Phase | Name | Objective | Major deliverables | Dependencies | Exit criteria |
|---|---|---|---|---|---|
| 00 | Rebirth | Preserve v1 and establish product direction | Recovery tag, migration commits, historical archive, fixture and canonical docs | Existing Git repository | Original history retrievable, integrity checks pass and tree is clean |
| 01 | Foundation | Make the selected stack buildable | Minimal core and desktop entry points, development checks | 00 | Reproducible build, passing quality gates and verified native Rust IPC |
| 02 | Project Intelligence | Inspect projects without execution | Manifest discovery, ecosystem and test-command candidates | 01 | Supported projects recognized and unsupported input reported |
| 03 | Execution Engine | Supervise HAVOC-owned fixture processes | Bounded output, timeouts, cancellation, Windows Job Object cleanup and restricted desktop controls | 01, 02 | Managed runs demonstrate correct termination and bounded output in controlled tests |
| 04 | Isolation and Safety | Enforce experiment boundaries | Snapshot protection, authorization, network and resource policies, cleanup | 03 | Safety tests demonstrate original files are preserved and out-of-scope operations are blocked |
| 05 | Source Code Chaos | Evaluate resilience to source changes | Syntax-aware operators, snapshot diffs and baseline/mutated test results | 02, 04 | Supported operators produce traceable results on authorized fixture runs |
| 06 | Runtime Chaos | Observe behavior under bounded failures | Dependency fault and managed-process adapters, restoration evidence | 04 | Fault activation, cancellation and cleanup are verified |
| 07 | Experiment Engine | Unify source and runtime lifecycles | Shared planning, orchestration, state and local records | 05, 06 | Both experiment families use a common lifecycle with traceable terminal states |
| 08 | Failure Intelligence | Explain observed failures | Signals, evidence-backed findings, deterministic remediation and uncertainty | 07 | Findings link to observations and inconclusive cases remain explicit |
| 09 | Ghost IDE | Investigate a project from one persistent desktop workspace | Read-only analysis, plan review, execution, findings, evidence, reports, history and preferences | 07, 08 | Users can complete and review an authorized experiment from the desktop |
| 10 | MCP Integration | Enable agent access through shared policy | MCP tools and authorization parity tests | 07, 08, 09 | Agent workflows obey the same controls and report model |
| 11 | Validation and Hardening | Verify release behavior and safety | Benchmark runs, regression coverage, platform and failure-path validation | 09, 10 | Release checks pass on supported platforms and known limitations are recorded |
| 12 | Public Release | Publish the validated initial product | Release packages, user guides and changelog | 11 | Distributed artifacts and documented setup verified |
