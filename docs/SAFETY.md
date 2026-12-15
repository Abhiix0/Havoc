# Safety requirements

These requirements apply to the proposed product and must be verified before enabling the corresponding execution paths.

1. Never intentionally mutate original project files during experiments.
2. Use isolated experimental snapshots.
3. Require user authorization before executing project commands. Include the command and authorized scope in the approval.
4. Never automatically execute imported repositories.
5. Restrict experiments to authorized development and test environments.
6. Exclude production targets by default.
7. Restrict external network access and dependency targets to explicitly authorized scope.
8. Enforce bounded execution duration and resource consumption.
9. Support cancellation and managed resource cleanup. Report cleanup failures.
10. Prevent sensitive credentials from appearing in reports. Redact captured evidence before persistence or disclosure.
11. Enforce identical safety policies for desktop and MCP operations.
12. Never allow AI agents to bypass user authorization.
13. Use Git worktrees for source isolation only. Security isolation requires separate controls.
14. Apply restrictive configuration to containers. Treat container isolation as a bounded control with residual risk.
15. Report unsupported or inconclusive observations explicitly.

## Safety Lab

Phase 04 allows only the built-in fixture under an explicit, single-use native approval. Docker Desktop must use the local Linux engine and the pinned image. The fixture receives only its verified read-only snapshot. It runs without external networking or Linux capabilities, with resource limits and a small writable temporary filesystem. Startup reconciles durable ownership records against Docker. Unverified cleanup blocks new fixture preparation. An unacknowledged container create remains pending even if a listing is empty. Recovery records a positively identified container before requesting removal and verifies its absence before deleting the snapshot.

The Mutation Lab uses the same container controls. A single native approval binds the immutable fixture batch, including its exact snapshot identities, edits, test command, image and execution budgets. Each mutant gets its own verified snapshot and runs only after the baseline passes. Imported-project mutation discovery only reads sources through the native-selected project capability.

The Runtime Lab runs its proxy and managed dependency on container loopback while Docker networking remains disabled. Plans bind both snapshots, the fixture, fault schedule, image and budgets. A managed dependency outage remains in effect through the current observation and its bounded retry. HAVOC verifies readiness before the next observation and reports that restart as HAVOC-driven restoration. Fault application, behaviour, recovery and verified cleanup are reported separately.

The host Execution Lab uses process supervision. The Safety Lab relies on Docker Desktop and the host for isolation. Snapshot exclusions cover known sensitive names and locations. They cannot detect every secret.

Experiment history stores bounded verdicts, source diffs, test identities and validated runtime observations locally. It omits raw child output. Approvals are held in memory. Deleting completed history requires verified cleanup and leaves the ownership records under registry control. An interrupted experiment has no application verdict inferred from cleanup.

The imported execution exception covers trusted, dependency-free local Python projects and an approved `unittest` workload. HAVOC supplies the runner as a fixed argument to the pinned Python interpreter. Original files stay outside the container, and each approved mutant is copied independently from the verified baseline. Project Python shares the runner's interpreter and can interfere with instrumentation. Use this workflow with trusted development code.
