# Development roadmap

## X08 imported HTTP experiments

The [owner walkthrough and Docker matrix](../README.md#imported-runtime-acceptance) cover Python, JavaScript, erasable TypeScript and both approved offline payload types. Runtime eligibility is independent of test discovery. Each immutable plan binds a selected entry, snapshot, image, payload, private dependency, probes, workload, fault schedule and limits. The existing authorization, ownership, cleanup and history gates apply. Diagnostic fixture mode remains available.

Native Windows checks reached the approval dialog, dismissal, fresh preparation and discard with Start disabled. Ghost blocked missing wheels and a TSX-only project. The controls were reachable by scrolling at 1220 x 847. A successful owner-approved run, native cancellation, Docker-unavailable and recovery-blocked checks, and native history after restart remain outstanding. The shared container boundary limits this profile to trusted projects. No release approval is implied.

**X08 release blocker.** The request-timeout case first failed before readiness (experiment `961c0eea-854a-4af1-9bcf-588b0d20ce42`). The supervisor reported infrastructure failure with no request rows. No fault ran and cleanup was verified. The cause is unresolved. The isolated rerun and the final 29-test Docker suite passed with unchanged deadlines. Neither establishes a timing fix.

## Phase X implementation closed for supported profiles

At `03dc11c`, the production offline provisioning workflows support approved Python wheels for unittest and approved npm tarballs for JavaScript and erasable TypeScript `node:test`. Both runners also support dependency-free projects. Analysis shows compatibility and prerequisites. The native folder picker, plan review, authorization and explicit Provision step are separate from experiment approval and Start.

Docker tests verified reuse of both payload types across registry reopen. The immutable experiment plan binds the selected project, runner, pinned runtime and exact dependency inputs and payload. Baseline and mutant stages use the same verified dependency identity. See the [supported configurations and owner checks](../README.md#imported-project-acceptance).

**Deferred execution and acquisition.** Real pytest, Jest, Vitest, JSX and TSX execution, native npm dependencies, lifecycle scripts and online artifact acquisition remain outside the supported profiles.

**Release approval remains outstanding.** Successful native owner acceptance is pending. Intermittent execution timing, missing runtime observations and restart reconciliation failures remain unresolved release blockers despite passing reruns. The historical container `9076a6f3b8eb` lacks a durable ownership record and must remain untouched.

## Verification history

**Phase 00 status:** Complete. See the [Phase 00 completion report](migration/PHASE_00_REPORT.md).

**Phase 01 status:** Complete on Windows x64. Repository-owner native-launch verification passed.

**Phase 02 status:** Complete on Windows x64. Native directory selection, read-only discovery, project switching and the Rust and frontend quality gates passed.

**Phase 09 status — PARTIAL / OWNER ACCEPTANCE PENDING.** The Windows Ghost IDE supports independent file inspection, scoped mutation discovery and preparation, and project-aware persisted history. Phase 09-R also corrects diagnostic freshness, contextual navigation, source presentation, sensitive-path exclusions, and mutation lifecycle accounting. The real Docker suite and a repeated runtime matrix passed with existing limits. The earlier runtime baseline timeout was not reproduced and its cause remains unresolved. The ESLint upgrade cleared the reported minimatch advisories. Historical scanner matches were traced to demo and test inputs, and existing Rust dependency warnings remain.

Native WebView2 verification at 125% covered all seven workspaces at four window sizes, scoped execution and approval expiry, and persisted history beyond the first global page. Windows scaling at 100% and 150%, Linux core tests, and Windows file-symlink coverage remain unverified in this environment. Native Docker-unavailable and unresolved-recovery project-switching journeys still need dedicated verification. Owner review and hands-on acceptance are pending.

**X06 and X07 acceptance remains partial.** Scoped discovery returns runner prerequisites, evidence paths and supported extensions. Readiness is advisory. Preparation checks the current inputs and pinned image again. The README includes local acceptance fixtures. No approved pytest, Jest or Vitest closure was available. These adapters remain disabled, as do JSX/TSX execution, native npm artifacts and unsupported application profiles.

The 2026-12-28 Docker matrix verified JS and erasable TS, nested npm dependencies and read-only mounts. npm experiments `1a390629-74c6-409a-be28-e6d32553151b` and `a5a26741-2bd1-424d-87dc-4e03752c6d3a` reused the same payload across registry reopen. The initial Python suite returned an inconclusive cancellation and four unresolved cleanups. The second wheel-backed baseline `89150937-6cfe-4734-a5b5-b45e816c5082` took 19,670 ms and had no score. Ownership-checked reconciliation cleared all pending records in the retained temporary registries `.tmp6BRjio`, `.tmpDmy205`, `.tmpYViZgY` and `.tmpgH6JQ7`. All five imported Python tests then passed under the same deadlines. Wheel experiments `fef45d59-71e2-46b3-a35c-43b9a6f75893` and `a1dd961b-6e49-4c40-9dd6-61456934a273` reused the same payload. Each successful two-edit fixture recorded one assertion kill and one survivor with unchanged SHA-256 source inventories. The first runtime sweep also lacked a fault timeline after the malformed-body case. The isolated repeat passed all seven faults. The final serial Docker regression passed all 22 tests with unchanged limits (TEMP log `havoc-x07-final-docker.log`). Timing and intermittent recovery remain release blockers. See local TEMP logs `havoc-x07-2ed52a7-docker.log`, `havoc-x07-python-retry.log` and `havoc-x07-runtime-retry.log`.

WebView2 checks with the generated examples reached dependency review for both local artifact folders. At compact width the controls were reachable by scrolling. Cancelling the Python authorization returned to the picker controls. JS and TS each exposed the comparison and addition edits and produced immutable plans naming the correct test file. Start was disabled before TS authorization. Cancelling that dialog returned to configuration. JS plan discard returned to configuration with recovery clear. Successful native approvals, execution, cache reuse, restart history, abrupt exit, engine outage and unresolved recovery journeys still require manual acceptance. The automated Docker matrix exercises a separate registry from the native desktop.

**X02 offline provisioning.** Analysis exposes a local wheel picker, separate native authorization and explicit provisioning. Registry v9 binds the verified payload to its project, inputs, installer and pinned Python runtime. Legacy v7 payloads have no production binding. Re-select the folder after restart for verification. Python unittest accepts an exact reverified wheel binding. Pytest remains gated pending an approved wheel closure. Idle removal requires fresh verification, no pending work and ownership-checked cleanup. Native acceptance remains outstanding.

**X04 Node.** The owner approved only inert local hash-locked tarballs. Dependency-free JS and erasable TS experiments passed with one killed mutant and one survivor. The nested npm experiment `c2de82d3-cf72-4057-831b-57c1f6a22886` verified read-only ESM and CJS resolution and the same score. During a combined repeat, experiment `a460cceb-a791-4059-9ecb-90b7fd99981d` recorded a 28,456 ms passing baseline, one timeout and one unrun mutant. Cleanup was verified. Native acceptance and stable timing remain open.

**X03 unittest verification.** The first wheel-backed run passed its baseline but timed out on both mutants. A repeat with unchanged limits (`56c8c1a2-eb14-4384-abc8-dad62cc6bb7f`) passed the baseline and recorded one killed mutant and one survivor. The registry was reopened to check all three stage bindings and the finding. Full native acceptance is outstanding.

**X02 Docker regression.** In `real_selected_projects_run_comparable_unittest_experiments`, run `9bbbf8bb-224f-4254-adbf-00ec31022db5` passed with one killed and one survived. The next baseline (`df60937a-15f4-4d53-a5e9-a0ce56e7cc62`) timed out after 22,109 ms. Both mutants stayed unrun, the score was absent and cleanup was verified. The cause remains unconfirmed. Keep the existing execution limits.

A subsequent isolated rerun passed three imported tests. Experiment `fefcf85f-0e22-47be-834a-093de902b4a2` recorded a passing baseline, one inconclusive mutant with unverified cleanup and one unrun mutant. Windows connected standby events 506 and 507 spanned 14:57:48 to 18:06:30 on 2026-12-28. Resource `4582451d-d8b6-41f6-911a-26df79cb0961` remained in recoveryRequired. Reopening the retained registry and running the ownership-checked coordinator reconciled it with zero pending resources. This does not explain the earlier short timeouts.

**X02 release blocker.** An imported-unittest cancellation and restart regression left an owned resource pending after the first reconciliation. A later ownership-checked recovery cleared it. Three focused reruns passed. The original failure remains unexplained, and the regression now reports the blocker and resource identity on recurrence.

**Phase 08 status:** Verified on Windows x64. Investigation reports were checked against persisted imported mutation evidence and real Docker runtime observations. Native WebView2 opened a finding and resolved its supporting unittest evidence. Owner acceptance is pending.

**Phase 07 status:** Verified on Windows x64 with Docker Desktop Linux containers. Three consecutive imported Python unittest experiments produced a passing baseline, one killed mutant, one surviving mutant, and verified cleanup. Native verification covered folder selection, explicit approval, preparation cancellation, and history after restart. Phase 07 limited imported execution to trusted, dependency-free Python unittest projects. Owner acceptance is pending.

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
| 11 | Beginner-first Ghost, validation and hardening | Guide discovery, experiments, evidence and verification while preserving execution safety | Benchmark runs, regression coverage, platform and failure-path validation | 09, 10 | Release checks pass on supported platforms and known limitations are recorded |
| 12 | Public Release | Publish the validated initial product | Release packages, user guides and changelog | 11 | Distributed artifacts and documented setup verified |

## Phase 10 verification status

**PARTIAL.** Codex CLI 0.180.0 connected to the running Windows desktop through the release stdio server using a process-only configuration. The client received a pairing code. The owner deferred pairing. Paired mutation, runtime, revocation and recovery journeys, the before/after coverage loop, and native authorization and Start acceptance remain open. Cross-user and remote denial have not been exercised.

The previous Docker sweep passed 25 of 29. Each of those four failures passed one isolated run, without a confirmed cause. The 10-R serial sweep passed 16 of 29 across the library and remaining integration targets. Failures included baseline readiness and infrastructure failures, Python timeouts, and missing evidence for the malformed-response finding. The active imported cancellation case passed. Keep the four original regressions and prior timing and recovery blockers open. No execution deadline or evidence requirement changed. No public-release approval.

## Phase 11 verification status

**Partial implementation. Native owner acceptance pending. Public release blocked.** Ghost now guides project entry, test coverage and application resilience, presents recorded evidence and supports fresh configuration from history. Environment checks use the trusted Docker provider independently of admission and ownership recovery. The only new main-window command is `check_environment`. The eleven MCP tools and execution limits are unchanged. Existing profile restrictions and the X07, X08 and Phase 10 timing, evidence and recovery blockers still apply.

The owner previously demonstrated paired Codex discovery, review, native approval and Start for `1218429a-cee6-4902-a64a-b4efb3b2c578` with one detection out of two conclusive changes (50%), evidence and verified cleanup. This supersedes the earlier deferred pairing note. A comparable test-only improvement and fresh owner-approved rerun remain pending.

The Windows serial Docker suite passed 25/29. On npm cache reopen, the comparison timed out after 16,124 ms in `28519b9a-21a0-45b9-9673-0dc05539364a`. The fragile termination baseline in `47d41211-2f60-47d0-b18d-f4a249419fb0` was inconclusive with no timeline. The malformed-response test lacked its expected finding, and the seven-fault matrix lacked the malformed-body fault timeline. All four passed one focused repeat under unchanged limits. The cause remains unresolved. Fixture inventories and Docker IDs matched before and after. Native ownership inspection found zero pending rows and zero snapshot entries.

Windows UI Automation exercised the seven projectless views at 125% system DPI and 100% interface scale, including the fresh engine and pinned-image checks. The custom-protocol release build opened twice with a disposable WebView profile, showed the Rust connection and started with the agent disconnected. The existing dev instance held the exclusive registry, so this did not verify release history or recovery. Project-bound tabs, the other DPI settings, owner authorization and provisioning, restart, recovery and live agent revocation still require acceptance. The npm audit flagged a high-severity ws dependency through jsdom. Full-history Gitleaks found ten historical demo and extension test matches. Cargo Audit, Cargo Deny and Semgrep were unavailable on PATH. No remote CI or release acceptance is claimed.
