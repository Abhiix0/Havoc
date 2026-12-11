# HAVOC

### The IDE for breaking software.

HAVOC is a standalone desktop IDE in development for controlled resilience experiments. Developers and AI coding agents will be able to introduce deliberate failures in isolated project snapshots, observe the consequences and verify recovery.

- **Source Code Chaos** will apply syntax-aware changes and controlled exceptions, run existing tests, and show mutation diffs and test evidence.
- **Runtime Chaos** will exercise authorized development and test targets with controlled dependency errors, latency, malformed responses and managed process interruption.
- **Desktop and MCP** will expose the same local Rust engine, safety policies and evidence pipeline through a dedicated experimentation workstation and an agent interface.

Phase 00 prepares the repository and defines the proposed architecture. HAVOC 2.0 is under development. The desktop application, execution engine and MCP server are planned.

## Documentation

- [Product direction](docs/PRODUCT.md)
- [Proposed architecture](docs/ARCHITECTURE.md)
- [Safety requirements](docs/SAFETY.md)
- [Development roadmap](docs/ROADMAP.md)
- [Architecture decisions](docs/DECISIONS.md)
- [Legacy audit](docs/migration/LEGACY_AUDIT.md) and [engine knowledge](docs/migration/ENGINE_KNOWLEDGE.md)
- [Legacy demonstration benchmark](fixtures/legacy-demo-app/README.md)

## Legacy recovery

The annotated local migration tag `legacy-v1` identifies the original browser extension and Go service. In a repository that has the tag, run `git show legacy-v1:README.md` for the original setup guide or `git worktree add --detach ../havoc-v1 legacy-v1` for a separate checkout. The [legacy audit](docs/migration/LEGACY_AUDIT.md) records the original commit SHA for checkouts without the tag.

## License

[MIT](LICENSE).
