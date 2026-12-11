# HAVOC v1 audit

The pre-migration HEAD was `1d0d2e2333cdb5ec58d7b6a06f7acee812a49e6e` on `main`, matching the local `origin/main` tracking ref. Git reported no staged, unstaged or untracked changes. The only remote was `origin` and the existing tag was `v1.0.0`. No tracked GitHub workflows were present. The annotated local tag `legacy-v1` peels to the original HEAD. Its tree contains the extension, backend, demo, Compose file, documentation and MIT license.

## Architecture and technology

- `extension/` packages a Chrome Manifest V3 service worker, content and page scripts, and a Svelte 4 popup. TypeScript, Vite and CRXJS build the package. The worker orchestrates active experiments and passive observations. The build verifier checks that dynamically injected scripts remain classic standalone scripts and that the manifest points to the emitted bridge.
- `extension/src/storage/` uses IndexedDB for runs and related evidence. The extension can optionally send sanitized ship-check results to the backend, resolving or creating a project before ingestion. The backend is outside the local experiment execution path.
- `backend/` uses Go 1.25, Chi, pgx and SQL migrations. It exposes project, health, ship-check and finding routes. An in-memory repository supports handler tests. Compose defines the API and PostgreSQL services.
- `demo-app/` uses the Node.js HTTP server, static HTML/CSS/JavaScript and Node's built-in test runner. Broken and fixed modes supply deterministic examples for browser checks. The demo serves its own endpoints and runs independently of the API.
- Root npm scripts delegated to the three components. Vitest covers the extension, including fake IndexedDB. Go tests cover domain validation, handlers, repositories and opt-in API integration. The Node smoke suite covers server responses, assets, latency and mode behavior.

## Verification

| Command | Result | Observed evidence |
|---|---|---|
| `npm run test:extension` | PASS | 236 tests in 37 files. |
| `npm run test:backend` | PASS | Exit zero after an authorized retry. The first attempt could not access the default Go build cache. |
| `npm run test:demo` | PASS | 8 smoke tests. |
| `npm run build:extension` | PASS | Vite build and standalone-script/manifest verifier exited zero. |
| Live PostgreSQL and browser walkthrough | NOT RUN | No integration environment was provisioned and no interactive browser walkthrough was performed. The Go integration tests have environment gates. |

The v1 README and ship-check guides describe six checks (HTTP failure, latency, input stress, runtime errors, exposed secrets and layout overflow) and a broken-to-fixed walkthrough. Source and tests establish the implementation and automated coverage above. End-to-end readiness and live report synchronization remain historical documentation claims for this audit.

## Migration disposition

Retire the extension package, browser injection and messaging, popup, Go API, SQL persistence, Compose and v1 root scripts. Preserve the repository history, existing tags, MIT license and attribution, standalone demo and useful historical guides. Carry forward evidence provenance, bounded lifecycle, recovery classifications, cleanup and deterministic remediation as concepts and behavioral expectations.

Retirement removes the active v1 installation path. Use the tag for reproducibility. Browser tests and build verification leave live browser compatibility unverified, and simulated demo faults leave production resilience unverified. Browser-specific DOM and tab assumptions do not generalize to processes, project snapshots or dependency targets. Redaction and evidence storage require renewed review for source diffs and process output.

## Retrieve v1

Run `git rev-parse 'legacy-v1^{commit}'` to verify the snapshot and `git show legacy-v1:README.md` to read its setup guide. Use `git worktree add --detach ../havoc-v1 legacy-v1` to inspect the full legacy checkout separately. The recovery tag was created locally.
