# HAVOC

### The IDE for breaking software.

HAVOC is a local Windows desktop IDE for investigating how software responds to controlled failures. Rust enforces execution policy, prepares isolated snapshots, records observations in SQLite and derives findings and reports. The Ghost workspace supports read-only discovery for Python and JavaScript/TypeScript projects without Docker.

- **Test coverage** discovers syntax-aware edits. Execution supports HAVOC-owned Python, JavaScript and TypeScript fixtures and trusted local Python unittest and Node test projects. Both imported runners can use separately approved offline dependencies.
- **Application resilience** applies seven bounded faults to HAVOC-owned defensive and fragile applications. For selected local HTTP applications, see [imported runtime acceptance](#imported-runtime-acceptance).
- **Findings** and **History** link investigations to recorded evidence. Workload outcomes and cleanup status are independent.

## Local MCP in Ghost (Windows x64, acceptance pending)

From the repository root in PowerShell, use the same Cargo target directory for both binaries.

```powershell
npm.cmd ci --prefix apps/desktop
cargo build --locked --release -p havoc-mcp
$target = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
Join-Path $target 'release\havoc-mcp.exe'
python.exe -I -B fixtures/compatibility/create.py
python.exe -I -B fixtures/compatibility/create_runtime.py
npm.cmd run tauri --prefix apps/desktop -- dev
```

For a debug server use `cargo build --locked -p havoc-mcp` and the debug subdirectory. Open a trusted project with Ghost's picker, for example a disposable copy of `fixtures/unittest-project`. Enable **Settings > AI Agent Connections** for this launch. Use **Copy configuration** to copy the two-line TOML block into your local [Codex configuration](https://developers.openai.com/codex/mcp/) manually. Replace this example path with the printed executable path.

```toml
[mcp_servers.havoc]
command = "D:\\work\\HAVOC\\target\\release\\havoc-mcp.exe"
```

1. Start a fresh Codex session. Call `havoc_status` with `{}`. Match the six digits against Ghost, verify the project and choose Pair or Reject. Example pending response shape is `{"state":"pairingRequired","code":"123456"}`.
2. Use `havoc_project` with `{}`, then `havoc_discover_mutations` with `{"scope":{"kind":"project"},"runner":"unittest"}`. For file or directory scope include a safe relative `path`. Node uses `nodeTest`. Resolve missing offline dependencies in Ghost.
3. Call `havoc_prepare_mutation` with the same scope, `runner` set to `{"kind":"unittest","discovery":"projectRoot"}` or `{"kind":"nodeTest"}`, and `selectedIds` containing one to six distinct selectable IDs. Unittest also supports `testsDirectory`. For `havoc_prepare_runtime` use the imported HTTP configuration below with the tool schema's entry, profile, port, variable, readinessPath, readinessStatus, readinessMs, pollMs, path, method, expectedStatus, assertion, requestMs, count and fault. Ghost supplies project identity.
4. Preparation returns an admitted `data.planId`. Poll `havoc_get_experiment` with that ID as `experimentId`. Wait for `awaitingReview` before passing it as `planId` to `havoc_request_review`. Check the lifecycle outcome and cleanup separately. In Ghost choose **Review agent experiment**, inspect the exact plan, authorize in the native dialog and separately press **Start**. Pairing and review alone cannot run a workload.
5. Use `experimentId` for `havoc_get_experiment`, `havoc_get_report` and `havoc_get_evidence` (also supply a returned `reference`, e.g. `{"kind":"stage","index":0}`). `havoc_list_history` accepts offset up to 10000, limit 1 to 20 and optional family sourceMutation or runtimeFault. Only `havoc_cancel_experiment` with the initiating session's experimentId can request agent cancellation. Check cleanup separately in Ghost. Fix code with your own editor, rediscover and obtain fresh approval.

If unavailable, check Ghost, project selection, executable location and listener state. Reconnect and pair again after disconnect. Inspect unknown outcomes in Ghost before retrying. See [safety](docs/SAFETY.md) for disclosure and revocation. Codex CLI reached pending pairing with the release server and native Ghost. Paired execution still needs owner acceptance.

## Development

From the repository root in PowerShell, with stable Rust, Rustfmt, Clippy, Node.js 24 and the Windows prerequisites installed:

```powershell
npm.cmd ci --prefix apps/desktop
npm.cmd run tauri --prefix apps/desktop -- dev
```

For a disposable practice project, run this once from the repository root in PowerShell.

```powershell
$sample = Join-Path $env:TEMP ("havoc-sample-" + [guid]::NewGuid())
Copy-Item -LiteralPath fixtures/unittest-project -Destination $sample -Recurse
Write-Output $sample
```

On **Welcome**, choose **Open Project** and confirm the printed folder in the Windows picker. Use **Settings > Environment > Check again** to verify the Linux engine and pinned images independently. This check does not reconcile resources. If admission is blocked, inspect **Recovery** and the owned resource records before retrying recovery.

**Overview** shows capabilities and retrieves the latest persisted investigation associated with the project identity. **History** applies project and investigation filters before pagination. In **Analysis**, inspect source, open **Testing Opportunities**, choose a project, directory, or file scope, and select eligible candidates before using **Review experiment**. Rust verifies the complete execution snapshot independently of the discovery scope. Python discovery uses `test_*.py` at the root or in `tests/`. Node discovery accepts up to 16 root or `tests/` files named `*.test.*` or `*.spec.*` using `node:test`. See the [environment audit](docs/development/ENVIRONMENT.md) for Windows prerequisites.

For execution, start Docker Desktop in Linux container mode and make the appropriate pinned image available locally. HAVOC does not pull images or fall back to host execution. Python and runtime fixtures use the Python image. JavaScript and TypeScript fixtures use the Node image.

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

In **Experiments**, choose **Prepare Experiment**. Review the snapshot, selected edits or fault schedule, execution sequence and isolation limits. Request native approval, confirm in Windows and then explicitly start the experiment. A changed plan requires fresh approval. Imported snapshot preparation and active execution have separate cancellation controls. If cleanup remains unresolved, inspect **Recovery**, resolve the blocker and choose **Recheck Docker and recover owned resources**.

For a built-in scenario, use **Explore Diagnostic Fixtures**. In **Application resilience**, choose the defensive or fragile application and a fault. Baseline and fault workloads use independent containers and snapshots.

Inspect **Results** for the baseline, workload and cleanup. The mutation detection rate counts changes detected by tests out of all detected and missed changes. Exclusions are separate. This is not line or branch coverage. To improve the sample, inspect a missed edit, use **Copy investigation prompt** if helpful, and change only the disposable tests. Rediscover the same edits, review a fresh plan, authorize and explicitly start again. In **History**, select a record and choose **Open Findings**. Follow evidence references or choose **Open Investigation Report**. Reports use recorded observations. Older records without project identity remain accessible in all-local history.

```powershell
cargo test --locked -p havoc-core --test runtime -- --ignored --test-threads=1
```

Frontend tests mock Tauri invocation. Phase 09 native testing used Windows x64 and WebView2 at 125% display scaling. See the [roadmap](docs/ROADMAP.md) for outstanding acceptance checks. GitHub Actions is configured to compile the native build and run the quality gates.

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

## Imported runtime acceptance

Use trusted, disposable local projects and the pinned images above. From the repository root run

```powershell
$examples = python.exe -I -B fixtures/compatibility/create_runtime.py
$examples
npm.cmd run tauri --prefix apps/desktop -- dev
```

| Folder under the printed path | Entry point | Separate provisioning |
| --- | --- | --- |
| stdlib | server.py | None |
| python | server.py | wheels |
| js | server.mjs | None |
| ts | server.ts | None, erasable types only |
| npm | server.mjs | tarballs |

1. Open **stdlib** with **Open Project**. Check Overview and recovery status. For a dependency-backed project, first verify the missing dependency message, then use the matching offline setup below and recheck prerequisites.
2. In **Experiments** open **Application resilience**. Choose **Imported application**, the listed file, port 8080 and `DEPENDENCY_URL`. Keep readiness GET `/ready` at 200 within 3000 ms, polling every 50 ms. Use five GET requests to `/fragile`, expected 200, **Exact synthetic JSON**, 600 ms each. Choose **HTTP 503**. Confirm the example values only after checking the application.
3. **Prepare runtime plan**, review identities and limits, **Request runtime approval** and decline once. Prepare again. Approve only the reviewed inputs and explicitly **Start runtime experiment** before expiration. Provisioning approval grants no runtime permission.
4. Check the healthy baseline, confirmed injection on request two, application HTTP 502, removal and subsequent HTTP 200 responses. Inspect Findings, observation references and cleanup separately. Repeat with `/resilient` to observe the fallback. Restart HAVOC, reopen the same folder and check History. Repeat for each row. On another run cancel and wait for verified cleanup. Stop if recovery is blocked.
5. Compare the original files and Docker inventory. Never remove resources by name. Missing observations leave the assessment inconclusive. Successful native owner acceptance is pending.

The application must bind to `HOST` and `PORT` and make one GET per workload request to the generated dependency URL. The only variable choices are `DEPENDENCY_URL`, `PAYMENT_SERVICE_URL` and `INVENTORY_SERVICE_URL`. Requests use local paths and GET or POST with a fixed synthetic POST body. The healthy dependency returns `{"value":42}`. No arbitrary commands, external URLs, redirects, user headers, host ports, project environment loading by HAVOC or online installs are supported.

Each stage uses one owned, network-disabled container with a read-only snapshot and optional verified payload. The driver and proxy use loopback. The synthetic service communicates through a private process channel or Node worker. These processes share the container trust boundary. This profile excludes untrusted code, production services, Compose, framework build steps and native dependencies.

Docker coverage includes HTTP 503 on all five rows. The fragile Python and resilient JavaScript examples also exercise fixed latency, connection interruption, malformed responses, dependency unavailability, owned service termination and deterministic intermittent failure. Other profile and fault combinations need independent verification.

## Imported project acceptance

Phase X implementation is closed for the profiles below. Native owner
acceptance and release approval remain outstanding. The [roadmap](docs/ROADMAP.md)
records unresolved timing, missing runtime observations and restart recovery failures.

Analysis reports runner prerequisites and selectable edits. Readiness grants
no execution permission. For both offline profiles, Docker tests verified
payload reuse across registry reopen. The immutable experiment plan binds
the project, runner, pinned runtime, dependency inputs and payload digests.
The baseline and every mutant must use the same verified dependency identity.

Start Docker Desktop with the pinned Linux images already present. From the
checkout root, generate disposable projects in a fresh temporary directory.
Review the source and artifacts before granting any approval. No third-party
packages are needed for these examples.

```powershell
$examples = python.exe -I -B fixtures/compatibility/create.py
Write-Output $examples
npm.cmd run tauri --prefix apps/desktop -- dev
```

| Project folder | Runner | Offline artifact folder | Supported source |
| --- | --- | --- | --- |
| `fixtures/unittest-project` in this checkout | unittest | None | Python |
| `python` under the printed path | unittest | `wheels` | Python |
| `js` or `ts` | `node:test` | None | js, mjs, cjs, erasable ts, mts, cts |
| `npm` | `node:test` | `tarballs` | Same Node subset |

Real pytest, Jest, Vitest, JSX and TSX execution remains deferred. HAVOC
does not acquire artifacts online, run npm lifecycle scripts, load native
npm dependencies or target external services.

Open one project folder. For a dependency-backed case, complete the matching
setup below first. In Analysis select Testing Opportunities, scope to the subject file
and discover edits. Check the selected runner. Choose the comparison and
addition edits. Configure Test coverage, use root discovery for Python,
review the test files and dependency identity, decline once and prepare
again. Authorize the fresh plan and explicitly Start. For the generated
projects expect a passing boundary test, a killed comparison, a surviving
addition and 1/2 detected. Check stage evidence, cleanup and Findings.
Restart, reopen the same folder and check History. Reselect the same
artifact directory to verify the cached payload before repeating.

### Offline Python provisioning

Use one exact numeric pin per line in root `requirements.txt`. Blank lines
and full-line comments are allowed. Keep only `havoc-wheels.lock.json` and its named wheels
in the artifact directory. Hashes identify bytes and cannot establish trust.

Open the generated `python` folder in the desktop. In **Analysis > Tests & Setup**,
choose the sibling `wheels` folder. Check the Python version, wheel hashes,
input digest and quota. Reject the native dialog once and prepare again.
Authorize the new plan, then select **Provision** within the displayed lifetime.
Authorization alone starts no workload. After publication, select the folder
again to verify the cached payload. Repeat after restart. A source-only edit
does not invalidate it. A changed manifest requires a matching lock. To reclaim space, reselect the
original folder on the matching project, then select **Remove cached payload**.
This action is unavailable during recovery or a pending experiment. A damaged
payload requires investigation and is deliberately left in place.

The supported input is a dedicated folder of pure Python `py3-none-any`
wheels with contiguous stored or deflated regular file entries, without
ZIP extras, data descriptors or explicit directory entries. Limits include
64 wheels, 8 MiB per archive, 32 MiB including installer files and 32 MiB
expanded. The approved publisher and code must be trusted. After
verifying a wheel folder for a trusted project, rediscover Python mutations
in Analysis. Select up to six, choose root or tests/ unittest discovery,
review the matching input and payload hashes, authorize the experiment
separately and select Start. The isolated runner adds /workspace first and
appends /dependencies after the standard library. Project code shares the
interpreter and can affect instrumentation. Treat findings as development
observations.

### Offline npm provisioning

Only use a trusted single-package project. Provide root `package.json` and
`package-lock.json` version 3 with exact numeric x.y.z pins and SHA-512
integrity for every transitive package. Use a dedicated folder holding local
tarballs and `havoc-npm.lock.json`. For example, replace the hash placeholders
below with lowercase SHA-256 of the exact file bytes.

```json
{
  "schema": 1,
  "manifest_sha256": "<package.json hash>",
  "lock_sha256": "<package-lock.json hash>",
  "tarballs": [
    {"path":"node_modules/helper","filename":"helper.tgz","sha256":"<helper.tgz hash>"},
    {"path":"node_modules/helper/node_modules/child","filename":"child.tgz","sha256":"<child.tgz hash>"}
  ]
}
```

Use **Analysis > Tests & Setup > Choose npm tarball folder**. Review the
hashes, authorize and explicitly provision. Reselect the folder for a fresh
verification. Discover mutations, select a compatible edit, review the exact
files and payload, authorize the experiment and choose Start. The runner uses
Node's built-in test API inside one fresh container per stage. Trusted tests
share the runner process. Type stripping performs no type checking.

The initial profile supports small unscoped packages with portable regular
UTF-8 files under `package/` in gzip-compressed USTAR archives. Limits include
64 packages, 64 KiB per manifest, lock or mapping, 8 MiB per tarball,
32 MiB total compressed and inflated tar streams, 2048 files and 8 MiB for
the complete transfer frame. Use canonical npm registry URL identities in
the lock. HAVOC never retrieves them. No links, lifecycle installation,
native binaries, workspaces, peer or optional dependencies, npm commands,
copied host modules or credentials are supported. Only the approved payload
is mounted at `/workspace/node_modules` and the mount is read-only.
