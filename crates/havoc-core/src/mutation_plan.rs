//! Immutable plans for compiled-in, dependency-free mutation fixtures.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    mutation::{self, EditError, Mutation},
    registry::{Record, Registry, RegistryError},
    safety::{
        FIXTURE_IMAGE, FIXTURE_IMAGE_ID, ImageIdentity, NetworkPolicy, ProjectScope, ResourceId,
        ResourceLimits, ScopeKind, SnapshotIdentity,
    },
    snapshot::{self, SnapshotError},
    source::{self, Language},
};

pub const MAX_MUTANTS: usize = 6;
pub const MAX_EXPERIMENT_MS: u32 = 35_000;
pub const NODE_IMAGE_ID: &str =
    "sha256:987aaf3d2df4ec9686fff519d7a4f88b30843b1eed8576c14a045db49fcced96";
pub const NODE_IMAGE: &str = "docker.io/library/node@sha256:987aaf3d2df4ec9686fff519d7a4f88b30843b1eed8576c14a045db49fcced96";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fixture {
    Python,
    JavaScript,
    TypeScript,
}

impl Fixture {
    pub const ALL: [Self; 3] = [Self::Python, Self::JavaScript, Self::TypeScript];

    fn source(self) -> (&'static str, Language, &'static str) {
        match self {
            Self::Python => (
                "subject.py",
                Language::Python,
                "def eligible(value):\n    return value >= 10\n\ndef bonus(value):\n    return value + 1\n",
            ),
            Self::JavaScript => (
                "subject.mjs",
                Language::JavaScript,
                "export function eligible(value) { return value >= 10; }\nexport function bonus(value) { return value + 1; }\n",
            ),
            Self::TypeScript => (
                "subject.ts",
                Language::TypeScript,
                "export function eligible(value: number): boolean { return value >= 10; }\nexport function bonus(value: number): number { return value + 1; }\n",
            ),
        }
    }

    pub fn candidates(self) -> Result<Vec<Mutation>, PlanError> {
        let (path, language, text) = self.source();
        mutation::candidates(path, language, text).map_err(|_| PlanError::InvalidSelection)
    }

    pub fn tests(self) -> TestSpec {
        let (image, digest, program, args): (_, _, _, &[&str]) = match self {
            Self::Python => (
                FIXTURE_IMAGE,
                FIXTURE_IMAGE_ID,
                "/usr/local/bin/python3",
                &["-I", "-B", "-u", "/workspace/check.py"],
            ),
            Self::JavaScript => (
                NODE_IMAGE,
                NODE_IMAGE_ID,
                "/usr/local/bin/node",
                &["--no-warnings", "/workspace/check.mjs", "subject.mjs"],
            ),
            Self::TypeScript => (
                NODE_IMAGE,
                NODE_IMAGE_ID,
                "/usr/local/bin/node",
                &[
                    "--no-warnings",
                    "--experimental-strip-types",
                    "/workspace/check.mjs",
                    "subject.ts",
                ],
            ),
        };
        TestSpec {
            image: ImageIdentity {
                reference: image.into(),
                id: digest.into(),
            },
            executable: program.into(),
            arguments: args.iter().map(|arg| (*arg).into()).collect(),
            limits: ResourceLimits {
                cpu_millis: 500,
                memory_mib: 64,
                pids: 16,
                tmp_mib: 16,
                timeout_ms: 5_000,
                output_bytes: 16 * 1024,
            },
            network: NetworkPolicy::Disabled,
        }
    }

    fn files(self, text: &str) -> [(&str, &[u8]); 2] {
        let (path, _, _) = self.source();
        let runner = match self {
            Self::Python => ("check.py", PYTHON_CHECK.as_bytes()),
            Self::JavaScript | Self::TypeScript => ("check.mjs", NODE_CHECK.as_bytes()),
        };
        [(path, text.as_bytes()), runner]
    }
}

// The fixture runner emits a single allowlisted evidence token. Its source is never mutated.
const PYTHON_CHECK: &str = r#"import runpy
try:
    subject = runpy.run_path("/workspace/subject.py")
    assert subject["eligible"](10) is True
    assert subject["eligible"](9) is False
except SyntaxError:
    print("HAVOC:invalid")
    raise SystemExit(12)
except AssertionError:
    print("HAVOC:assertion")
    raise SystemExit(11)
except Exception:
    print("HAVOC:runner-error")
    raise SystemExit(13)
print("HAVOC:passed")
"#;

const NODE_CHECK: &str = r#"import assert from "node:assert/strict";
try {
    const subject = await import("./" + process.argv[2]);
    assert.equal(subject.eligible(10), true);
    assert.equal(subject.eligible(9), false);
} catch (error) {
    if (error instanceof SyntaxError || error?.code === "ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX") {
        console.log("HAVOC:invalid");
        process.exit(12);
    }
    if (error?.code === "ERR_ASSERTION") {
        console.log("HAVOC:assertion");
        process.exit(11);
    }
    console.log("HAVOC:runner-error");
    process.exit(13);
}
console.log("HAVOC:passed");
"#;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSpec {
    pub image: ImageIdentity,
    pub executable: String,
    pub arguments: Vec<String>,
    pub limits: ResourceLimits,
    pub network: NetworkPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDiff {
    pub mutation: Mutation,
    pub changed_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedMutant {
    pub diff: SourceDiff,
    pub snapshot: SnapshotIdentity,
    #[serde(skip)]
    pub(crate) record: ResourceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub(crate) id: ResourceId,
    pub(crate) fixture: Fixture,
    pub(crate) scope: ProjectScope,
    pub(crate) baseline: SnapshotIdentity,
    pub(crate) tests: TestSpec,
    pub(crate) mutants: Vec<PlannedMutant>,
    pub(crate) max_mutants: usize,
    pub(crate) max_total_ms: u32,
    #[serde(skip)]
    pub(crate) baseline_record: ResourceId,
    #[serde(skip)]
    pub(crate) prepared: Instant,
}

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("The fixture mutation selection is invalid or stale.")]
    InvalidSelection,
    #[error("The snapshot does not match the immutable plan.")]
    SnapshotMismatch,
    #[error("Prepared resources still require recovery.")]
    Cleanup,
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error(transparent)]
    Edit(#[from] EditError),
}

impl Plan {
    pub fn id(&self) -> ResourceId {
        self.id
    }

    pub fn mutant_count(&self) -> usize {
        self.mutants.len()
    }

    pub fn confirmation_text(&self) -> String {
        use std::fmt::Write;
        let limits = self.tests.limits;
        let mut text = format!(
            "Authorize one {:?} fixture batch?\nPlan {} / fixture scope {}\nBaseline {} (SHA-256 {})\nImage {}\nCommand {} {:?}\nNetwork disabled. {} millicores, {} MiB memory, {} processes, {} MiB temporary storage.\n{} ms and {} bytes per stream per test. Up to {} mutants, {} ms for the batch.\n",
            self.fixture,
            self.id,
            self.scope.id,
            self.baseline.id,
            self.baseline.digest,
            self.tests.image.reference,
            self.tests.executable,
            self.tests.arguments,
            limits.cpu_millis,
            limits.memory_mib,
            limits.pids,
            limits.tmp_mib,
            limits.timeout_ms,
            limits.output_bytes,
            self.max_mutants,
            self.max_total_ms,
        );
        for mutant in &self.mutants {
            let _ = writeln!(
                text,
                "Edit {}\nSnapshot {} (SHA-256 {})",
                mutant.diff.mutation.id, mutant.snapshot.id, mutant.snapshot.digest
            );
        }
        text
    }

    pub fn prepare(
        registry: &Registry,
        fixture: Fixture,
        selected: &[String],
    ) -> Result<Self, PlanError> {
        Self::prepare_with_id(registry, fixture, selected, ResourceId::new())
    }

    pub(crate) fn prepare_with_id(
        registry: &Registry,
        fixture: Fixture,
        selected: &[String],
        id: ResourceId,
    ) -> Result<Self, PlanError> {
        let changes = changes(fixture, selected)?;
        let records = registry.reserve_batch(changes.len() + 1)?;
        let result = Self::prepare_reserved(registry, fixture, &records, changes, id);
        if result.is_err()
            && clean_prepared(registry, records.iter().map(|record| record.id)).is_err()
        {
            return Err(PlanError::Cleanup);
        }
        result
    }

    fn prepare_reserved(
        registry: &Registry,
        fixture: Fixture,
        records: &[Record],
        changes: Vec<(Mutation, String)>,
        id: ResourceId,
    ) -> Result<Self, PlanError> {
        let scope = ProjectScope {
            id: ResourceId::new(),
            kind: ScopeKind::Fixture,
        };
        let baseline_record = &records[0];
        let (_, _, text) = fixture.source();
        let files = fixture.files(text);
        let snapshot = registry.snapshots().create_owned_payload(
            baseline_record.snapshot,
            baseline_record.owner,
            scope,
            &files,
        )?;
        if snapshot.identity != snapshot::expected_payload(baseline_record.snapshot, scope, &files)?
        {
            return Err(PlanError::SnapshotMismatch);
        }
        registry.prepared(baseline_record.id)?;
        let mutants = records[1..]
            .iter()
            .zip(changes)
            .map(|(record, (mutation, changed))| {
                Ok(PlannedMutant {
                    diff: SourceDiff {
                        mutation,
                        changed_hash: source::hash(changed.as_bytes()),
                    },
                    snapshot: snapshot::expected_payload(
                        record.snapshot,
                        scope,
                        &fixture.files(&changed),
                    )?,
                    record: record.id,
                })
            })
            .collect::<Result<_, PlanError>>()?;

        Ok(Self {
            id,
            fixture,
            scope,
            baseline: snapshot.identity,
            tests: fixture.tests(),
            mutants,
            max_mutants: MAX_MUTANTS,
            max_total_ms: MAX_EXPERIMENT_MS,
            baseline_record: baseline_record.id,
            prepared: Instant::now(),
        })
    }

    pub fn verify_baseline(&self, registry: &Registry) -> Result<(), PlanError> {
        self.verify_payload(registry, self.baseline_record, &self.baseline)
            .map(|_| ())
    }

    pub(crate) fn verify_payload(
        &self,
        registry: &Registry,
        record: ResourceId,
        expected: &SnapshotIdentity,
    ) -> Result<std::path::PathBuf, PlanError> {
        let record = registry.get(record)?;
        let (actual, path) = registry
            .snapshots()
            .owned_payload(record.snapshot, record.owner)?;
        if actual.identity != *expected || actual.scope != self.scope {
            return Err(PlanError::SnapshotMismatch);
        }
        Ok(path)
    }

    pub fn materialize_mutant(&self, registry: &Registry, index: usize) -> Result<(), PlanError> {
        let mutant = self.mutants.get(index).ok_or(PlanError::InvalidSelection)?;
        let record = registry.get(mutant.record)?;
        let (_, _, baseline) = self.fixture.source();
        let changed = mutant.diff.mutation.apply(baseline)?;
        let files = self.fixture.files(&changed);
        if mutant.diff.changed_hash != source::hash(changed.as_bytes())
            || mutant.snapshot != snapshot::expected_payload(record.snapshot, self.scope, &files)?
        {
            return Err(PlanError::SnapshotMismatch);
        }
        let actual = registry.snapshots().create_owned_payload(
            record.snapshot,
            record.owner,
            self.scope,
            &files,
        )?;
        if actual.identity != mutant.snapshot {
            return Err(PlanError::SnapshotMismatch);
        }
        registry.prepared(record.id)?;
        Ok(())
    }

    pub fn discard(&self, registry: &Registry) -> Result<(), PlanError> {
        clean_prepared(
            registry,
            std::iter::once(self.baseline_record)
                .chain(self.mutants.iter().map(|mutant| mutant.record)),
        )
    }
}

fn changes(fixture: Fixture, selected: &[String]) -> Result<Vec<(Mutation, String)>, PlanError> {
    let candidates = fixture.candidates()?;
    if selected.len() > MAX_MUTANTS {
        return Err(PlanError::InvalidSelection);
    }
    let (_, _, baseline) = fixture.source();
    let mut changes: Vec<(Mutation, String)> = Vec::new();
    for candidate in candidates {
        if !selected.is_empty() && !selected.contains(&candidate.id) {
            continue;
        }
        if changes
            .iter()
            .any(|(prior, _)| mutation::overlaps(&prior.range, &candidate.range))
        {
            return Err(PlanError::InvalidSelection);
        }
        let copy = candidate.apply(baseline)?;
        changes.push((candidate, copy));
    }
    if changes.is_empty()
        || changes.len() > MAX_MUTANTS
        || (!selected.is_empty() && changes.len() != selected.len())
    {
        return Err(PlanError::InvalidSelection);
    }
    Ok(changes)
}

fn clean_prepared(
    registry: &Registry,
    ids: impl IntoIterator<Item = ResourceId>,
) -> Result<(), PlanError> {
    let mut failed = false;
    for id in ids {
        failed |= registry.cleanup_prepared(id).is_err();
    }
    if failed {
        Err(PlanError::Cleanup)
    } else {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn snapshots_keep_baseline_unchanged_and_mutants_independent() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let plan = Plan::prepare(&registry, Fixture::Python, &[]).unwrap();
        let baseline = plan
            .verify_payload(&registry, plan.baseline_record, &plan.baseline)
            .unwrap();
        let original = std::fs::read(baseline.join("subject.py")).unwrap();
        for (index, mutant) in plan.mutants.iter().enumerate() {
            plan.materialize_mutant(&registry, index).unwrap();
            let path = plan
                .verify_payload(&registry, mutant.record, &mutant.snapshot)
                .unwrap();
            let changed = std::fs::read(path.join("subject.py")).unwrap();
            assert_eq!(source::hash(&changed), mutant.diff.changed_hash);
            assert_eq!(
                std::fs::read(baseline.join("subject.py")).unwrap(),
                original
            );
        }
        assert_ne!(plan.mutants[0].snapshot, plan.mutants[1].snapshot);
        assert_eq!(original, Fixture::Python.source().2.as_bytes());
        plan.discard(&registry).unwrap();
        assert!(registry.pending().unwrap().is_empty());
    }

    #[test]
    fn stale_selection_does_not_reserve_resources_and_intent_recovers_on_restart() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        assert!(Plan::prepare(&registry, Fixture::TypeScript, &["stale".to_owned()]).is_err());
        assert!(registry.pending().unwrap().is_empty());
        let plan = Plan::prepare(&registry, Fixture::TypeScript, &[]).unwrap();
        let baseline = plan
            .verify_payload(&registry, plan.baseline_record, &plan.baseline)
            .unwrap();
        std::fs::write(baseline.join("subject.ts"), b"modified").unwrap();
        assert!(plan.verify_baseline(&registry).is_err());
        drop(registry);
        let registry = Registry::open(temp.path()).unwrap();
        for record in registry.pending().unwrap() {
            registry.cleanup_prepared(record.id).unwrap();
        }
        assert!(registry.pending().unwrap().is_empty());
    }
}
