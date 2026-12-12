# HAVOC

### The IDE for breaking software.

HAVOC is a standalone desktop IDE in development for controlled resilience experiments. Developers and AI coding agents will be able to introduce deliberate failures in isolated project snapshots, observe the consequences and verify recovery.

- **Source Code Chaos** will apply syntax-aware changes and controlled exceptions, run existing tests, and show mutation diffs and test evidence.
- **Runtime Chaos** will exercise authorized development and test targets with controlled dependency errors, latency, malformed responses and managed process interruption.
- **Desktop and MCP** will expose the same local Rust engine, safety policies and evidence pipeline through a dedicated experimentation workstation and an agent interface.

The Windows desktop supports read-only discovery for Python and JavaScript/TypeScript projects. The Phase 03 Execution Lab runs seven HAVOC-owned development fixtures in disposable local workspaces. Imported project commands remain unexecuted suggestions. Experiments and MCP remain planned.

## Development

From the repository root in PowerShell, with stable Rust, Rustfmt, Clippy, Node.js 24 and the Windows prerequisites installed:

```powershell
npm.cmd ci --prefix apps/desktop
npm.cmd run tauri --prefix apps/desktop -- dev
```

The window should show **Connected to Rust** and both Cargo versions. Choose **Open Project** and select `fixtures/legacy-demo-app` to see the directory tree, package metadata and declared test candidate. **Refresh** rescans the selected folder, and **Close Project** clears the workspace. In **Execution Lab**, choose a fixture and select **Run Fixture**. **Cancel Run** stops an active run. Result labels describe the fixture process and cleanup. The startup terminal shows native build and launch diagnostics. See the [environment audit](docs/development/ENVIRONMENT.md) for Windows prerequisites.

```powershell
cargo fmt --all -- --check
cargo check --locked --workspace
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
npm.cmd run typecheck --prefix apps/desktop
npm.cmd run lint --prefix apps/desktop
npm.cmd test --prefix apps/desktop
npm.cmd run build --prefix apps/desktop
cargo build --locked -p havoc-desktop --features custom-protocol
```

Frontend tests mock Tauri invocation. Native Windows x64 verification covered all seven fixture scenarios, bounded live output, cancellation and shutdown with a live descendant, and read-only project discovery. GitHub Actions is configured to compile the native build and run the quality gates.

Build a Windows installer with `npm.cmd run tauri --prefix apps/desktop -- build`. A debug NSIS installer was generated. Installation remains untested. If the workspace drive is short on disk space, set `$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'havoc-cargo-target'` before running Cargo or Tauri, with TEMP on a drive that has space.

The tested toolchain was Rust 1.99.0 with Node.js 24.13.0 and npm 11.6.2. The lockfiles pin Tokio 1.54.1, windows-sys 0.61.2, tempfile 3.27.0, Serde 1.0.229, Tauri 2.12.4 (build crate 2.7.3), Tauri API 2.12.5, Tauri CLI 2.13.0, React 19.3.1, TypeScript 5.9.3 and Vite 7.3.8. The Rust runtime and JavaScript API share the 2.12 minor version. Vitest 4.1.12, React Testing Library 16.3.3, user-event 14.6.1 and jsdom 27.4.0 cover component behavior. ESLint 10.0.0 runs with typescript-eslint 8.75.0.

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
