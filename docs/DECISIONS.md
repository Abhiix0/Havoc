# Architecture decisions

## Established

- Retain the existing repository and Git history.
- Retire the Chrome extension architecture and remote Go/PostgreSQL backend.
- Adopt a desktop-first product with a shared Rust engine.
- Use Tauri, React and TypeScript for the desktop interface.
- Provide MCP integration through the same engine.
- Support both Source Code Chaos and Runtime Chaos.
- Preserve deterministic, evidence-backed analysis.
- Prefer local-first execution and storage.
- Derive investigation findings from immutable local stage observations using versioned rules. Refer to exact experiment stages, preserve uncertainty when comparisons fail, and read current cleanup independently. Keep remediation advisory.

- Phase 06 uses a loopback-only fixture adapter in the existing pinned Python image. Rust owns scheduling, authorization, Docker orchestration and classification. The in-container HTTP adapter uses the Python standard library. A Rust Hyper proxy would need a separately built and verified Linux executable, and a general-purpose fault injector would add routing capabilities beyond the fixture boundary.

## Proposed

- Phase 07 shares fixture admission and recovery. The existing family adapters retain baseline gates, verdicts and bounded evidence. Both use the existing single-use approval primitive and Docker stage checks. Local history stores summaries separately from resource ownership. The registry remains the authority for cleanup. An empty Docker listing leaves an unacknowledged create unresolved.
- Imported execution requires independent validation of a restricted Python unittest workflow. The fixture coordinator alone does not authorize imported workloads.

- Windows-first distribution.
- Python and JavaScript/TypeScript as the initial supported project ecosystems.

## Unresolved

- Exact Rust crate boundaries and desktop-to-MCP coordination model.
- Isolation implementation details, including how each supported platform enforces the safety requirements.
- Exact dependency versions.
- Experiment schema.
- Supported mutation operators and runtime fault mechanisms.
