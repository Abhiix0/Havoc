# Product

**HAVOC — The IDE for breaking software.**

HAVOC is a local-first workstation for developers, test engineers and AI coding agents investigating how software behaves when assumptions fail. It addresses three recurring problems. Passing tests can miss important boundary cases, dependency failures are difficult to reproduce, and failure reports can leave developers without the evidence needed to verify a fix.

## Experiment types

- **Source Code Chaos** uses syntax-aware mutations, logic and boundary changes and controlled exceptions in an isolated snapshot. Existing tests measure whether changes are detected. Evidence includes mutation diffs and relevant test results.
- **Runtime Chaos** applies bounded failures to authorized HTTP dependencies and managed processes. Examples include latency, malformed responses and controlled interruptions. Later expansion can cover resource and dependency disruption when enforcing budgets and cleanup is feasible.

## Experience

The desktop IDE is dedicated to selecting a project, inspecting an experiment plan, authorizing execution, observing a run and reviewing evidence. General-purpose editing stays with the user's existing development tools. MCP gives coding agents access to the same engine and authorization checks. The user controls execution and disclosure.

Experiments run locally and retain evidence locally by default. Findings trace back to observations, capture uncertainty and provide a concrete way to verify remediation. See the [safety requirements](SAFETY.md) for snapshot integrity, explicit approval, target restrictions, quotas, cancellation and redaction.

## Initial release boundaries

The initial release aims to support selected project ecosystems, existing test commands, a bounded set of source mutations and runtime faults, and local reports from both desktop and MCP. Ecosystem and platform scope depend on validation. Initial non-goals include general-purpose IDE parity, hosted execution, team synchronization, production fault campaigns and broad language coverage.
