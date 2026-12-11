# Phase 00 completion report

**Status:** Complete. The repository is ready for Phase 01. Phase 00 delivered the migration, documentation and a standalone legacy benchmark.

## Git references

- Original HEAD and verified annotated `legacy-v1` target are both `1d0d2e2333cdb5ec58d7b6a06f7acee812a49e6e`.
- The legacy audit is `f0d6604ffe38d35d45b76437dac810e66553bdcf`.
- The engineering knowledge record is `fd2f756382e29924b53c3a1beafa006704fad736`.
- The retirement commit is `99624151b92748f3eb2301367267a94a92647ef8`.
- The product direction commit and last pre-report HEAD is `6249387e56cb53e2b5b456ab651982ec7a53367f`.
- The commit introducing this report is the Phase 00 completion reference. Run `git log -1 --format=%H -- docs/migration/PHASE_00_REPORT.md` to resolve it.

The original commit remains an ancestor. The existing `v1.0.0` tag was preserved. No migration action rewrote history or pushed commits or tags.

## Migration outcome

- Retired tracked `extension/` and `backend/`, including Chrome MV3 packaging, browser messaging, popup, Go API, Dockerfile and PostgreSQL migrations. Removed Compose, root npm wrappers, and the standalone v1 backend and extension setup guides. There were no tracked CI workflows to retire.
- Preserved the MIT license byte for byte, Git attribution and all tracked demo code, package metadata and smoke tests. The demo is now at `fixtures/legacy-demo-app/`. Its README points to the new location and the historical walkthrough.
- Archived architecture, changelog, demo, end-to-end walkthrough and ship-check documents in `docs/legacy/`. Each document identifies the v1 snapshot as the context for its instructions. Machine-local source hyperlinks were converted to historical source references.
- Preserved the behavior of the evidence pipeline, lifecycle, recovery, resource cleanup, redaction and deterministic remediation in the [engine knowledge record](ENGINE_KNOWLEDGE.md). The [legacy audit](LEGACY_AUDIT.md) records retrieval and baseline testing.
- Created the [product definition](../PRODUCT.md), [proposed architecture](../ARCHITECTURE.md), [safety requirements](../SAFETY.md), [roadmap](../ROADMAP.md) and [decision record](../DECISIONS.md). Replaced the [root introduction](../../README.md).

## Verification

| Check and command | Result | Evidence |
|---|---|---|
| `git cat-file -t legacy-v1`, `git rev-parse 'legacy-v1^{commit}'`, `git ls-tree legacy-v1` | PASS | Annotated tag, original commit and legacy tree confirmed. |
| `git merge-base --is-ancestor`, `git log --reverse`, `git status --porcelain` | PASS | Original ancestry, ordered migration history and clean pre-report tracked state verified. |
| `npm run test:extension`, `npm run build:extension` | PASS | 236 tests and manifest/build checks passed. |
| `npm run test:backend` | PASS | Default suite passed after rerunning with access to the Go cache. |
| Live browser and PostgreSQL integration | NOT RUN | No live integration environment was provisioned. |
| `npm run test:demo`, `npm test --prefix fixtures/legacy-demo-app` | PASS | Eight smoke tests passed before and after the move. |
| `git ls-files`, `git diff --name-status`, `git diff --exit-code legacy-v1 HEAD -- LICENSE`, fixture blob comparisons | PASS | Tracked retirement verified. Historical docs and the fixture were located at their new paths. Fixture code, manifest and tests and the MIT license match v1. |
| `ConvertFrom-Json`, `git check-ignore --no-index`, relative Markdown link and archive-notice checks | PASS | Fixture manifest parsed. Ignore rules cover generated files and local secrets, and admit lockfiles and source. Relative link targets exist and historical documents carry notices. |
| `git grep` for stale legacy references and credential patterns, `git diff --check` | PASS | Active stale-reference scan found only the explicit PostgreSQL retirement decision. New documents had no credential-pattern matches. Diff whitespace passed. |

The working directory retains ignored local legacy files, including local backend configuration, extension dependencies and extension build output. They remain outside the tracked tree. The tracked tree contains no generated files, additional dependencies or Phase 01 scaffolding.

## Readiness and open decisions

No mandatory migration blockers remain. The demo smoke suite verifies its server behavior. Browser and live database behavior remain unverified, and the demo's HAVOC 2.0 compatibility remains unvalidated.

Windows-first distribution and Python plus JavaScript/TypeScript support remain proposals. Crate boundaries, desktop-to-MCP coordination, isolation controls, dependency versions, experiment schema, mutation operators and runtime fault mechanisms remain open. See the [decision record](../DECISIONS.md).
