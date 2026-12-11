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
