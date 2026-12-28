//! Immutable plans for compiled-in, dependency-free mutation fixtures.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    mutation::{self, EditError, Mutation},
    project::ProjectRoot,
    registry::{Record, Registry, RegistryError},
    safety::{
        FIXTURE_IMAGE, FIXTURE_IMAGE_ID, ImageIdentity, NetworkPolicy, ProjectScope, ResourceId,
        ResourceLimits, ScopeKind, SnapshotIdentity,
    },
    snapshot::{self, Preparation, SnapshotError, check_preparation},
    source::{Language, hash},
    unittest,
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
    pub binding: String,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unittest: Option<unittest::Discovery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) wheels: Option<crate::compatibility::WheelBinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) node: Option<crate::node_test::NodeTests>,
    pub(crate) scope: ProjectScope,
    pub(crate) baseline: SnapshotIdentity,
    pub(crate) tests: TestSpec,
    pub(crate) mutants: Vec<PlannedMutant>,
    pub(crate) max_mutants: usize,
    pub(crate) max_total_ms: u32,
    #[serde(skip)]
    pub(crate) project_id: Option<String>,
    #[serde(skip)]
    pub(crate) baseline_record: ResourceId,
    #[serde(skip)]
    pub(crate) prepared: Instant,
}

#[derive(Debug, Error)]
pub enum PlanError {
    #[error(
        "Select a dependency-free Python project and an existing supported unittest discovery directory."
    )]
    UnsupportedProject,
    #[error("{0}")]
    Ineligible(#[from] ImportRestriction),
    #[error(
        "A selected mutation is stale or outside the requested scope. Rediscover and select it again."
    )]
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

pub use crate::compatibility::ImportRestriction;

impl Plan {
    pub(crate) fn adapter(&self) -> Option<unittest::Adapter> {
        if self.node.is_some() {
            Some(unittest::Adapter::NodeTestV1)
        } else {
            self.unittest.map(|_| unittest::Adapter::Unittest)
        }
    }
    pub fn imported(&self) -> bool {
        self.unittest.is_some() || self.node.is_some()
    }

    pub fn id(&self) -> ResourceId {
        self.id
    }

    pub fn mutant_count(&self) -> usize {
        self.mutants.len()
    }

    pub fn confirmation_text(&self) -> String {
        use std::fmt::Write;
        let limits = self.tests.limits;
        let workload = self.unittest.map_or_else(
            || {
                if let Some(node) = &self.node {
                    return node.review();
                }
                format!(
                    "{:?} fixture / {:?} arguments",
                    self.fixture, self.tests.arguments
                )
            },
            |discovery| {
                format!(
                    "trusted local Python unittest / {} / test_*.py / runner SHA-256 {}",
                    discovery.path(),
                    hash(include_bytes!("unittest_runner.py"))
                )
            },
        );
        let mut text = format!(
            "Authorize one {workload} batch?\nPlan {} / project scope {}\nBaseline {} (SHA-256 {})\nImage {}\nExecutable {}\nNetwork disabled. {} millicores, {} MiB memory, {} processes, {} MiB temporary storage.\n{} ms and {} bytes per stream per test. Up to {} mutants, {} ms for the batch.\n",
            self.id,
            self.scope.id,
            self.baseline.id,
            self.baseline.digest,
            self.tests.image.reference,
            self.tests.executable,
            limits.cpu_millis,
            limits.memory_mib,
            limits.pids,
            limits.tmp_mib,
            limits.timeout_ms,
            limits.output_bytes,
            self.max_mutants,
            self.max_total_ms,
        );
        if let Some(binding) = &self.wheels {
            let _ = writeln!(
                text,
                "{} / runtime {} / project {}\nmanifest {} / lock {}\nInput {} / read-only payload {}",
                binding.adapter,
                binding.version,
                binding.project,
                binding.manifest,
                binding.lock,
                binding.identity.input_digest,
                binding.identity.payload_digest
            );
        }
        for mutant in &self.mutants {
            let _ = writeln!(
                text,
                "Edit {} at {}:{}\nSnapshot {} (SHA-256 {})",
                mutant.binding,
                mutant.diff.mutation.path,
                mutant.diff.mutation.location.line,
                mutant.snapshot.id,
                mutant.snapshot.digest
            );
        }
        text
    }

    pub(crate) fn prepare_imported<'a>(
        registry: &Registry,
        project: &ProjectRoot,
        runner: impl Into<crate::compatibility::Runner<'a>>,
        selected: &[String],
        source_scope: crate::source::Scope,
        id: ResourceId,
        control: Option<&Preparation>,
    ) -> Result<Self, PlanError> {
        if !(1..=MAX_MUTANTS).contains(&selected.len())
            || selected.iter().any(|id| !crate::safety::valid_digest(id))
        {
            return Err(PlanError::InvalidSelection);
        }
        check_preparation(control)?;
        let records = registry.reserve_batch(selected.len() + 1)?;
        let result = (|| {
            let record = &records[0];
            let runner = runner.into();
            let npm = runner.node && runner.wheels.is_some();
            let snapshot = if npm {
                registry.snapshots().copy_and_verify(
                    record.snapshot,
                    record.owner,
                    project,
                    control,
                    true,
                    || {},
                )?
            } else {
                registry.snapshots().copy_project_tracked(
                    record.snapshot,
                    record.owner,
                    project,
                    control,
                )?
            };
            registry.prepared(record.id)?;
            let (_, payload) = registry
                .snapshots()
                .owned_payload(record.snapshot, record.owner)?;
            let root = ProjectRoot::open(&payload).map_err(|_| PlanError::UnsupportedProject)?;
            let report = root.inspect();
            check_preparation(control)?;
            let discovery = runner.discovery;
            let node = runner
                .node
                .then(|| crate::node_test::NodeTests::inspect(&root, &report, npm))
                .transpose()?;
            let (wheels, tests) = if let Some(suite) = &node {
                let binding = if let Some((binding, folder)) = runner.wheels {
                    binding.verify(registry, project, &root, &report, folder)?;
                    Some(binding)
                } else {
                    None
                };
                (binding, suite.specification()?)
            } else if let Some((binding, folder)) = runner.wheels {
                binding.verify(registry, project, &root, &report, folder)?;
                (Some(binding), discovery.with_wheels())
            } else {
                let config =
                    crate::compatibility::ImportedConfiguration::validate(&report, discovery)?;
                (None, config.specification())
            };
            if discovery == unittest::Discovery::TestsDirectory
                && !snapshot
                    .inventory
                    .directories
                    .iter()
                    .any(|path| path == "tests")
            {
                return Err(ImportRestriction::MissingTestDirectory.into());
            }
            // The complete execution snapshot is independent of analysis coverage.
            // Only regenerated candidates inside the requested snapshot scope can be selected.
            let detected = mutation::discover_scoped(&root, source_scope)
                .map_err(|_| PlanError::InvalidSelection)?;
            check_preparation(control)?;
            if detected.source.warnings.iter().any(|warning| {
                matches!(
                    warning.issue,
                    crate::source::SourceIssue::UnsafeEntry
                        | crate::source::SourceIssue::Unreadable
                )
            }) {
                return Err(PlanError::SnapshotMismatch);
            }
            let changes = detected
                .candidates
                .into_iter()
                .filter(|mutation| {
                    selected.contains(&mutation.id)
                        && if node.is_some() {
                            crate::node_test::NodeTests::supports(&mutation.path, mutation.language)
                        } else {
                            mutation.language == Language::Python
                        }
                })
                .collect::<Vec<_>>();
            if changes.len() != selected.len() {
                return Err(PlanError::InvalidSelection);
            }
            let mutants = prepare_mutants(registry, &snapshot, &records[1..], changes, control)?;
            check_preparation(control)?;
            Ok(Self {
                id,
                fixture: if node.is_some() {
                    Fixture::JavaScript
                } else {
                    Fixture::Python
                },
                unittest: node.is_none().then_some(discovery),
                node,
                wheels,
                scope: snapshot.scope,
                baseline: snapshot.identity,
                tests,
                mutants,
                max_mutants: MAX_MUTANTS,
                max_total_ms: MAX_EXPERIMENT_MS,
                project_id: project.project_id(),
                baseline_record: record.id,
                prepared: Instant::now(),
            })
        })();
        if result.is_err()
            && clean_prepared(registry, records.iter().map(|record| record.id)).is_err()
        {
            return Err(PlanError::Cleanup);
        }
        result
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
        changes: Vec<Mutation>,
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
        let mutants = prepare_mutants(registry, &snapshot, &records[1..], changes, None)?;

        Ok(Self {
            id,
            fixture,
            unittest: None,
            node: None,
            wheels: None,
            scope,
            baseline: snapshot.identity,
            tests: fixture.tests(),
            mutants,
            max_mutants: MAX_MUTANTS,
            max_total_ms: MAX_EXPERIMENT_MS,
            project_id: None,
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

    pub fn discard(&self, registry: &Registry) -> Result<(), PlanError> {
        clean_prepared(
            registry,
            std::iter::once(self.baseline_record)
                .chain(self.mutants.iter().map(|mutant| mutant.record)),
        )
    }
}

fn prepare_mutants(
    registry: &Registry,
    snapshot: &snapshot::Snapshot,
    records: &[Record],
    changes: Vec<Mutation>,
    control: Option<&Preparation>,
) -> Result<Vec<PlannedMutant>, PlanError> {
    records
        .iter()
        .zip(changes)
        .map(|(record, mutation)| {
            check_preparation(control)?;
            let binding = mutation_binding(&snapshot.identity, &mutation)?;
            let (snapshot, changed_hash) = registry.snapshots().derive_mutant(
                snapshot,
                record.snapshot,
                record.owner,
                &mutation,
                control,
            )?;
            registry.prepared(record.id)?;
            Ok(PlannedMutant {
                binding,
                diff: SourceDiff {
                    mutation,
                    changed_hash,
                },
                snapshot: snapshot.identity,
                record: record.id,
            })
        })
        .collect()
}

pub(crate) fn mutation_binding(
    baseline: &SnapshotIdentity,
    mutation: &Mutation,
) -> Result<String, PlanError> {
    let bytes =
        serde_json::to_vec(&(baseline, mutation)).map_err(|_| PlanError::InvalidSelection)?;
    Ok(hash(&bytes))
}

fn changes(fixture: Fixture, selected: &[String]) -> Result<Vec<Mutation>, PlanError> {
    let candidates = fixture.candidates()?;
    if selected.len() > MAX_MUTANTS {
        return Err(PlanError::InvalidSelection);
    }
    let mut changes: Vec<Mutation> = Vec::new();
    for candidate in candidates {
        if !selected.is_empty() && !selected.contains(&candidate.id) {
            continue;
        }
        if changes
            .iter()
            .any(|prior| mutation::overlaps(&prior.range, &candidate.range))
        {
            return Err(PlanError::InvalidSelection);
        }
        changes.push(candidate);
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
    fn cancellation_at_mutant_boundaries_does_not_publish_a_plan() {
        for threshold in [2, 3] {
            let folder = tempfile::tempdir().unwrap();
            let storage = tempfile::tempdir().unwrap();
            let registry = Registry::open(storage.path()).unwrap();
            let original = Fixture::Python.source().2;
            std::fs::write(folder.path().join("subject.py"), original).unwrap();
            std::fs::write(folder.path().join("test_subject.py"), "import unittest").unwrap();
            let project = ProjectRoot::open(folder.path()).unwrap();
            let selected = mutation::discover(&project)
                .candidates
                .into_iter()
                .map(|value| value.id)
                .collect::<Vec<_>>();
            let snapshots = storage.path().join("snapshots");
            let (cancel, requests) = tokio::sync::watch::channel(false);
            let mut control = Preparation::new(requests);
            control.check_hook = Some(Box::new(move || {
                let completed = std::fs::read_dir(&snapshots)
                    .unwrap()
                    .flatten()
                    .filter(|entry| entry.path().join("manifest.json").is_file())
                    .count();
                if completed == threshold {
                    cancel.send_replace(true);
                }
            }));
            let id = ResourceId::new();
            let result =
                crate::experiment::coordinator::Coordinator::prepare_imported_mutation_tracked(
                    &registry,
                    &project,
                    unittest::Discovery::ProjectRoot,
                    &selected,
                    crate::source::Scope::Project,
                    id,
                    Some(&control),
                );
            assert!(matches!(
                result,
                Err(PlanError::Snapshot(SnapshotError::Cancelled))
            ));
            assert_eq!(
                registry.experiment_state(id).unwrap(),
                crate::experiment::lifecycle::State::Terminal
            );
            assert!(registry.pending().unwrap().is_empty());
            assert_eq!(
                std::fs::read_to_string(folder.path().join("subject.py")).unwrap(),
                original
            );
        }
    }

    #[test]
    fn prepares_imported_mutants_from_the_native_capability_snapshot() {
        let folder = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let original = "def eligible(value):\n    return value >= 10\n";
        std::fs::write(folder.path().join("subject.py"), original).unwrap();
        std::fs::write(folder.path().join("test_subject.py"),
            "import unittest\nfrom subject import eligible\n\nclass Tests(unittest.TestCase):\n    def test_threshold(self):\n        self.assertTrue(eligible(10))\n"
        ).unwrap();
        let project = ProjectRoot::open(folder.path()).unwrap();
        let candidate = mutation::discover(&project).candidates.remove(0);
        let registry = Registry::open(storage.path()).unwrap();
        let plan = crate::experiment::coordinator::Coordinator::prepare_imported_mutation(
            &registry,
            &project,
            unittest::Discovery::ProjectRoot,
            &[candidate.id],
        )
        .unwrap();
        assert!(plan.imported());
        assert_eq!(plan.scope.kind, ScopeKind::Imported);
        assert_eq!(plan.mutants[0].diff.mutation.path, "subject.py");
        plan.verify_baseline(&registry).unwrap();
        assert_eq!(
            std::fs::read_to_string(folder.path().join("subject.py")).unwrap(),
            original
        );
        plan.discard(&registry).unwrap();
    }

    #[test]
    fn scoped_selection_requires_snapshot_membership_and_complete_execution_inventory() {
        use crate::{experiment::coordinator::Coordinator, source::Scope};

        let folder = tempfile::tempdir().unwrap();
        let storage = tempfile::tempdir().unwrap();
        let path = folder.path();
        std::fs::create_dir(path.join("app")).unwrap();
        std::fs::create_dir(path.join("legacy")).unwrap();
        let text = "x = 1 + 2";
        std::fs::write(path.join("app/subject.py"), text).unwrap();
        std::fs::write(path.join("app/unrelated.py"), "def (").unwrap();
        std::fs::write(path.join("test_subject.py"), "import unittest").unwrap();
        for i in 0..70 {
            std::fs::write(path.join(format!("legacy/{i:03}.py")), "x = 1").unwrap();
        }
        let root = ProjectRoot::open(path).unwrap();
        let registry = Registry::open(storage.path()).unwrap();
        let file = Scope::File {
            path: "app/subject.py".into(),
        };
        let directory = Scope::Directory { path: "app".into() };
        let id = mutation::discover_scoped(&root, file.clone())
            .unwrap()
            .candidates
            .remove(0)
            .id;
        let prepare = |scope, id: &str| {
            Coordinator::prepare_imported_mutation_tracked(
                &registry,
                &root,
                unittest::Discovery::ProjectRoot,
                &[id.to_owned()],
                scope,
                ResourceId::new(),
                None,
            )
        };
        assert!(mutation::discover(&root).source.incomplete);
        for scope in [Scope::Project, directory, file.clone()] {
            let plan = prepare(scope, &id).unwrap();
            let (_, baseline) = registry
                .snapshots()
                .owned_payload(
                    plan.baseline.id,
                    registry.get(plan.baseline_record).unwrap().owner,
                )
                .unwrap();
            assert!(baseline.join("legacy/069.py").is_file());
            assert!(baseline.join("app/unrelated.py").is_file());
            plan.discard(&registry).unwrap();
        }
        assert!(matches!(
            prepare(
                Scope::Directory {
                    path: "legacy".into()
                },
                &id
            ),
            Err(PlanError::InvalidSelection)
        ));
        assert!(matches!(
            prepare(file.clone(), &"f".repeat(64)),
            Err(PlanError::InvalidSelection)
        ));
        std::fs::write(path.join("app/subject.py"), "x = 3 + 4").unwrap();
        assert!(matches!(
            prepare(file.clone(), &id),
            Err(PlanError::InvalidSelection)
        ));
        std::fs::write(path.join("app/subject.py"), text).unwrap();
        std::fs::write(path.join("requirements.txt"), "requests==2.32.0").unwrap();
        assert!(matches!(
            prepare(file.clone(), &id),
            Err(PlanError::Ineligible(
                ImportRestriction::DeclaredDependencies
            ))
        ));
        std::fs::remove_file(path.join("requirements.txt")).unwrap();
        std::fs::write(path.join("pytest.ini"), "[pytest]").unwrap();
        assert!(matches!(
            prepare(file.clone(), &id),
            Err(PlanError::Ineligible(ImportRestriction::UnsupportedRunner))
        ));
        std::fs::remove_file(path.join("pytest.ini")).unwrap();
        std::fs::remove_file(path.join("test_subject.py")).unwrap();
        std::fs::write(
            path.join("package.json"),
            r#"{"scripts":{"test":"node --test"}}"#,
        )
        .unwrap();
        assert!(matches!(
            prepare(file.clone(), &id),
            Err(PlanError::Ineligible(ImportRestriction::UnsupportedRunner))
        ));
        std::fs::write(path.join("large.txt"), vec![b'x'; 8 * 1024 * 1024 + 1]).unwrap();
        assert!(matches!(
            prepare(file, &id),
            Err(PlanError::Snapshot(SnapshotError::Limit))
        ));
        assert!(registry.pending().unwrap().is_empty());
    }

    #[test]
    fn snapshots_keep_baseline_unchanged_and_mutants_independent() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let plan = Plan::prepare(&registry, Fixture::Python, &[]).unwrap();
        let baseline = plan
            .verify_payload(&registry, plan.baseline_record, &plan.baseline)
            .unwrap();
        let original = std::fs::read(baseline.join("subject.py")).unwrap();
        for mutant in &plan.mutants {
            let path = plan
                .verify_payload(&registry, mutant.record, &mutant.snapshot)
                .unwrap();
            let changed = std::fs::read(path.join("subject.py")).unwrap();
            assert_eq!(hash(&changed), mutant.diff.changed_hash);
            assert_eq!(
                mutant.binding,
                mutation_binding(&plan.baseline, &mutant.diff.mutation).unwrap()
            );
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
