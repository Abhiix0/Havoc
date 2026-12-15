# HAVOC

### The IDE for breaking software.

HAVOC is a standalone desktop IDE in development for controlled resilience experiments. Developers and AI coding agents will be able to introduce deliberate failures in isolated project snapshots, observe the consequences and verify recovery.

- **Source Code Chaos** will apply syntax-aware changes and controlled exceptions, run existing tests, and show mutation diffs and test evidence.
- **Runtime Chaos** will exercise authorized development and test targets with controlled dependency errors, latency, malformed responses and managed process interruption.
- **Desktop and MCP** will expose the same local Rust engine, safety policies and evidence pipeline through a dedicated experimentation workstation and an agent interface.

The Windows desktop supports read-only discovery for Python and JavaScript/TypeScript projects. The Execution Lab runs seven HAVOC-owned development fixtures in disposable host workspaces. The Safety Lab runs a separate HAVOC-owned fixture in a restricted Linux container on Windows x64. The Mutation Lab discovers syntax-aware edits in selected projects and runs mutation experiments for built-in Python, JavaScript and TypeScript fixtures. Imported project commands remain unexecuted suggestions. The Runtime Lab runs approved loopback failure scenarios against HAVOC-owned defensive and fragile applications. MCP remains planned.

## Development

From the repository root in PowerShell, with stable Rust, Rustfmt, Clippy, Node.js 24 and the Windows prerequisites installed:

```powershell
npm.cmd ci --prefix apps/desktop
npm.cmd run tauri --prefix apps/desktop -- dev
```

The window should show **Connected to Rust** and both Cargo versions. Choose **Open Project** and select `fixtures/legacy-demo-app` to see the directory tree, package metadata and declared test candidate. **Refresh** rescans the selected folder, and **Close Project** clears the workspace. In **Execution Lab**, choose a fixture and select **Run Fixture**. **Cancel Run** stops an active run. Result labels describe the fixture process and cleanup. The startup terminal shows native build and launch diagnostics. See the [environment audit](docs/development/ENVIRONMENT.md) for Windows prerequisites.

For the Safety Lab, start Docker Desktop in Linux container mode and ensure the pinned Python image is already local. The app never pulls images or falls back to host execution. Select **Prepare isolated fixture**, review the plan, select **Request native approval**, confirm in the Windows dialog, then select **Start isolated fixture**. Use **Check Docker and recover resources** after resolving a cleanup failure.

```powershell
docker image inspect docker.io/library/python@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016
cargo test --locked -p havoc-core --test isolation -- --ignored --test-threads=1
docker image inspect docker.io/library/node@sha256:987aaf3d2df4ec9686fff519d7a4f88b30843b1eed8576c14a045db49fcced96
cargo test --locked -p havoc-core --test mutation_docker -- --ignored --test-threads=1
```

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

In **Mutation Lab**, choose a built-in fixture, prepare a plan, review and approve it in the native dialog, and start the experiment. Python uses the Safety Lab image. JavaScript and TypeScript require the pinned Node image already present locally. TypeScript fixtures use Node's type stripping. The mutation score counts killed and surviving mutants and shows excluded outcomes separately.

For **Runtime Lab**, select an application and fault, prepare the plan, review the request indexes and limits, then approve in the Windows dialog before starting. The runtime fixture uses the same pinned Python image as Safety Lab. The baseline and fault workloads use independent containers and snapshots.

To run a trusted, dependency-free local Python project, open its folder in **Project Explorer**. In **Mutation Lab**, discover and select Python edits, choose unittest discovery at the project root or in `tests/`, and prepare the plan. Review and approve it in the native dialog before starting. Use **Cancel preparation** while the snapshot is being prepared. The runner looks for `test_*.py`. Try the workflow with `fixtures/unittest-project`. Other imported workloads remain discovery-only.

Under **Experiments**, use **Load history** to review local results, test observations, interruptions and cleanup.

Open a history record and choose **Generate report** to review findings, investigation guidance and the supporting stage or lifecycle evidence. Reports are derived locally from stored observations. Historical summaries without detailed observations show the evidence gap.

```powershell
cargo test --locked -p havoc-core --test runtime -- --ignored --test-threads=1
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
