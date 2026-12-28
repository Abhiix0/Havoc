//! Imported runner compatibility. A supported configuration is not an execution permit.

use serde::Serialize;
use thiserror::Error;

use crate::{mutation_plan::TestSpec, project::ProjectReport, source::Language, unittest};

/// The approved runner and dependency policy travel together. Detected manifests,
/// package managers, and lockfiles alone cannot construct an executable plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImportedConfiguration {
    DependencyFreePythonUnittest { discovery: unittest::Discovery },
}

impl ImportedConfiguration {
    pub fn validate(
        report: &ProjectReport,
        discovery: unittest::Discovery,
    ) -> Result<Self, ImportRestriction> {
        imported_eligibility(report)?;
        Ok(Self::DependencyFreePythonUnittest { discovery })
    }

    pub fn supports_language(self, language: Language) -> bool {
        match self {
            Self::DependencyFreePythonUnittest { .. } => language == Language::Python,
        }
    }

    pub(crate) fn specification(self) -> TestSpec {
        match self {
            Self::DependencyFreePythonUnittest { discovery } => discovery.specification(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Error)]
#[serde(rename_all = "camelCase")]
pub enum ImportRestriction {
    #[error(
        "The selected project, requirements, lock or verified wheel payload changed. Prepare dependencies again."
    )]
    StaleDependencies,
    #[error("Project inspection is incomplete. HAVOC cannot validate all execution prerequisites.")]
    IncompleteInspection,
    #[error("Verify a supported offline dependency set for this project.")]
    DeclaredDependencies,
    #[error("This configuration does not match the supported unittest or node:test profile.")]
    UnsupportedRunner,
    #[error("The tests/ discovery directory is missing from the execution snapshot.")]
    MissingTestDirectory,
}

pub fn imported_eligibility(
    report: &crate::project::ProjectReport,
) -> Result<(), ImportRestriction> {
    eligible(report, false)
}

pub(crate) fn eligible(report: &ProjectReport, wheels: bool) -> Result<(), ImportRestriction> {
    use crate::project::EntryKind;
    if !report.complete {
        return Err(ImportRestriction::IncompleteInspection);
    }
    if report
        .intelligence
        .frameworks
        .iter()
        .any(|framework| framework.name == "pytest")
        || report
            .intelligence
            .candidates
            .iter()
            .any(|candidate| candidate.name == "pytest")
    {
        return Err(ImportRestriction::UnsupportedRunner);
    }
    if report.intelligence.manifests.iter().any(|manifest| {
        if wheels {
            manifest.path != "requirements.txt"
        } else {
            !manifest.dependencies.is_empty()
        }
    }) {
        return Err(ImportRestriction::DeclaredDependencies);
    }
    if !report.entries.iter().any(|entry| {
        entry.kind == EntryKind::File
            && entry
                .path
                .rsplit('/')
                .next()
                .is_some_and(|name| name.starts_with("test_") && name.ends_with(".py"))
    }) {
        return Err(ImportRestriction::UnsupportedRunner);
    }
    Ok(())
}

/// An artifact capability is required again to compare the immutable baseline
/// with the lock and all selected wheel bytes during experiment preparation.
pub struct Runner<'a> {
    pub(crate) node: bool,
    pub(crate) discovery: unittest::Discovery,
    pub(crate) wheels: Option<(WheelBinding, &'a crate::project::ProjectRoot)>,
}
impl Runner<'_> {
    pub fn node_test() -> Self {
        Self {
            node: true,
            discovery: unittest::Discovery::ProjectRoot,
            wheels: None,
        }
    }
}
impl From<unittest::Discovery> for Runner<'_> {
    fn from(discovery: unittest::Discovery) -> Self {
        Self {
            discovery,
            node: false,
            wheels: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WheelBinding {
    pub(crate) project: String,
    pub(crate) manifest: String,
    pub(crate) lock: String,
    #[serde(alias = "python")]
    pub(crate) version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mapping: Option<String>,
    pub(crate) adapter: String,
    pub(crate) identity: crate::registry::DependencyIdentity,
}

impl WheelBinding {
    pub(crate) fn valid(&self) -> bool {
        (self.adapter == "python-unittest-v1" && self.mapping.is_none()
            || self.adapter == "node-test-v1"
                && self
                    .mapping
                    .as_deref()
                    .is_some_and(crate::safety::valid_digest))
            && [
                &self.project,
                &self.lock,
                &self.manifest,
                &self.identity.payload_digest,
                &self.identity.input_digest,
            ]
            .iter()
            .all(|s| crate::safety::valid_digest(s))
    }
    pub(crate) fn verify(
        &self,
        registry: &crate::registry::Registry,
        project: &crate::project::ProjectRoot,
        baseline: &crate::project::ProjectRoot,
        report: &ProjectReport,
        folder: &crate::project::ProjectRoot,
    ) -> Result<(), ImportRestriction> {
        if self.mapping.is_none() {
            eligible(report, true)?;
        }
        self.verify_inputs(registry, project, baseline, folder)
    }
    pub(crate) fn verify_inputs(
        &self,
        registry: &crate::registry::Registry,
        project: &crate::project::ProjectRoot,
        baseline: &crate::project::ProjectRoot,
        folder: &crate::project::ProjectRoot,
    ) -> Result<(), ImportRestriction> {
        if self.mapping.is_some() {
            let inputs = crate::dependency_lock::npm::Inputs::capture(baseline, folder, || false)
                .map_err(|_| ImportRestriction::StaleDependencies)?;
            if project.project_id().as_ref() != Some(&self.project)
                || self.mapping.as_ref() != Some(&inputs.mapping_sha256)
                || inputs.manifest_sha256 != self.manifest
                || inputs.lock_sha256 != self.lock
                || registry
                    .verified_dependency_payload(&self.identity)
                    .is_err()
            {
                return Err(ImportRestriction::StaleDependencies);
            }
            return Ok(());
        }

        let captured = crate::dependency_lock::CapturedInputs::capture(baseline, folder)
            .map_err(|_| ImportRestriction::StaleDependencies)?;
        if project.project_id().as_ref() != Some(&self.project)
            || captured.lock.manifest_sha256() != self.manifest
            || captured.lock.lock_sha256() != self.lock
            || registry
                .verified_dependency_payload(&self.identity)
                .is_err()
        {
            return Err(ImportRestriction::StaleDependencies);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    InspectOnly,
    MissingPrerequisite,
    NeedsArtifacts,
    ReadyToPrepare,
    Unsupported,
    RecoveryBlocked,
}

#[derive(Serialize)]
pub struct Profile {
    pub runner: &'static str,
    pub state: Readiness,
    pub reason: &'static str,
    pub action: &'static str,
    pub extensions: &'static str,
    pub evidence: Vec<String>,
}

pub fn profiles(
    report: &ProjectReport,
    python: Option<ImportRestriction>,
    node: Option<ImportRestriction>,
    recovery: bool,
    engine: bool,
) -> Vec<Profile> {
    use ImportRestriction::*;
    use Readiness::*;
    let paths = || {
        report
            .entries
            .iter()
            .filter(|e| e.kind == crate::project::EntryKind::File)
            .map(|e| e.path.as_str())
    };
    let has = |path| paths().any(|p| p == path);
    let mut rows = Vec::new();
    for (runner, restriction, extensions) in [
        ("unittest", python, "py"),
        ("node:test", node, "js mjs cjs ts mts cts"),
    ] {
        let js = runner == "node:test";
        let (state, reason, action) = match restriction {
            Some(IncompleteInspection) => (
                MissingPrerequisite,
                "Inspection incomplete. Resolve warnings and refresh.",
                "refresh",
            ),
            Some(StaleDependencies) => (
                NeedsArtifacts,
                "Inputs or payload changed. Verify the local folder again.",
                "dependencies",
            ),
            Some(DeclaredDependencies) if js && !has("package-lock.json") => (
                MissingPrerequisite,
                "Provide a matching root package-lock.json v3.",
                "refresh",
            ),
            Some(DeclaredDependencies) if !js && !has("requirements.txt") => (
                Unsupported,
                "Offline Python requires a single root requirements.txt with exact pins.",
                "refresh",
            ),
            Some(DeclaredDependencies) => (
                NeedsArtifacts,
                if js {
                    "Verify locked npm tarballs in Test Candidates."
                } else {
                    "Verify pinned wheels in Test Candidates."
                },
                "dependencies",
            ),
            Some(_) if js && paths().any(|p| p.ends_with("/package.json")) => {
                (Unsupported, "Nested packages are inspect-only.", "refresh")
            }
            Some(_) if js && paths().any(|p| p.ends_with(".tsx") || p.ends_with(".jsx")) => (
                Unsupported,
                "JSX and TSX tests cannot run in the Node profile.",
                "refresh",
            ),
            Some(_) if js => (
                Unsupported,
                "Use root or tests/ .test or .spec files importing node:test, without workspace, transform or runner configuration.",
                "refresh",
            ),
            Some(_) => (
                Unsupported,
                "Use test_*.py with unittest and no pytest configuration.",
                "refresh",
            ),
            None if recovery => (
                RecoveryBlocked,
                "Resolve pending resource recovery and rediscover.",
                "recovery",
            ),
            None if !engine => (
                MissingPrerequisite,
                "Check Docker and pinned images in Safety Lab, then rediscover.",
                "engine",
            ),
            None => (
                ReadyToPrepare,
                "Select compatible mutations. Preparation checks the pinned image and snapshot.",
                "select",
            ),
        };
        let evidence = paths()
            .filter(|p| {
                p.len() <= 240
                    && if js {
                        p.contains(".test.")
                            || p.contains(".spec.")
                            || p.ends_with("package.json")
                            || p.contains(".config.")
                            || p.ends_with("package-lock.json")
                    } else {
                        p.ends_with("requirements.txt") || p.ends_with(".py") && p.contains("test_")
                    }
            })
            .take(6)
            .map(str::to_owned)
            .collect();
        rows.push(Profile {
            runner,
            state,
            reason,
            action,
            extensions,
            evidence,
        });
    }
    for runner in ["pytest", "jest", "vitest"] {
        if report
            .intelligence
            .frameworks
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(runner))
            || report
                .intelligence
                .candidates
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(runner))
            || paths().any(|p| p.starts_with(runner))
        {
            rows.push(Profile {
                runner,
                state: InspectOnly,
                reason: "Adapter disabled pending approved offline pack verification.",
                action: "inspect",
                extensions: "",
                evidence: paths()
                    .filter(|p| {
                        p.len() <= 240
                            && (p.contains(runner)
                                || matches!(
                                    *p,
                                    "requirements.txt" | "package.json" | "pyproject.toml"
                                ))
                    })
                    .take(6)
                    .map(str::to_owned)
                    .collect(),
            });
        }
    }
    rows
}

#[test]
fn readiness_preserves_blockers_and_evidence() {
    use ImportRestriction::*;
    use Readiness::*;
    let d = tempfile::tempdir().unwrap();
    let root = crate::project::ProjectRoot::open(d.path()).unwrap();
    for file in [
        "test_subject.py",
        "subject.test.ts",
        "jest.config.js",
        "vitest.config.ts",
        "pytest.ini",
    ] {
        std::fs::write(d.path().join(file), "").unwrap();
    }
    let report = root.inspect();
    let rows = profiles(&report, None, Some(DeclaredDependencies), false, true);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].state, ReadyToPrepare);
    assert_eq!(rows[0].evidence, ["test_subject.py"]);
    assert_eq!(rows[1].state, MissingPrerequisite);
    assert!(rows[2..].iter().all(|p| p.state == InspectOnly));
    for file in ["package-lock.json", "requirements.txt"] {
        std::fs::write(d.path().join(file), "").unwrap();
    }
    let report = root.inspect();
    for (restriction, recovery, engine, state) in [
        (Some(DeclaredDependencies), false, true, NeedsArtifacts),
        (Some(StaleDependencies), false, true, NeedsArtifacts),
        (None, true, true, RecoveryBlocked),
        (None, false, false, MissingPrerequisite),
        (Some(UnsupportedRunner), false, true, Unsupported),
    ] {
        assert!(
            profiles(&report, restriction, restriction, recovery, engine)[..2]
                .iter()
                .all(|p| p.state == state)
        );
    }
}

pub fn application(
    root: &crate::project::ProjectRoot,
    report: &ProjectReport,
    entry: &str,
    verified: bool,
) -> Result<crate::runtime::Profile, &'static str> {
    use crate::runtime::Profile;
    if !report.complete {
        return Err("Resolve incomplete project inspection first.");
    }
    let profile = Profile::from_entry(entry)
        .ok_or("Select a relative Python, JavaScript or erasable TypeScript file.")?;
    if !report
        .entries
        .iter()
        .any(|e| e.kind == crate::project::EntryKind::File && e.path == entry)
    {
        return Err("Entry point is absent or excluded.");
    }
    let python = profile == Profile::Python;
    let mut types = 0;
    for e in &report.entries {
        let p = e.path.as_str();
        if e.kind != crate::project::EntryKind::File {
            continue;
        }
        if p == entry
            || (!python
                && Language::from_path(p) == Some(Language::TypeScript)
                && !p.contains(".d."))
        {
            types += 1;
            if types > 64 {
                return Err("Too many TypeScript files.");
            }
            let preview = crate::source::preview(root, p)
                .map_err(|_| "Entry or module cannot be inspected.")?;
            if !python
                && Language::from_path(p) == Some(Language::TypeScript)
                && !crate::node_test::erasable(&preview.content)
            {
                return Err("TypeScript transforms are unavailable.");
            }
        }
        if !python
            && (p.ends_with("/package.json")
                || p.contains(".config.")
                || matches!(
                    p,
                    "tsconfig.json" | "jsconfig.json" | "yarn.lock" | "pnpm-lock.yaml"
                ))
        {
            return Err("Workspaces and transform configurations are unsupported.");
        }
        if !python && p == "package.json" {
            let text = crate::source::preview(root, p)
                .map_err(|_| "Cannot inspect package.json.")?
                .content;
            let json: serde_json::Value =
                serde_json::from_str(&text).map_err(|_| "Invalid package.json.")?;
            let package = json.as_object().ok_or("Invalid package.json.")?;
            if package.contains_key("workspaces")
                || ["dependencies", "devDependencies"]
                    .iter()
                    .any(|k| json[*k].get("next").is_some())
            {
                return Err("Workspaces and Next.js are unsupported.");
            }
            if !verified
                && [
                    "dependencies",
                    "devDependencies",
                    "peerDependencies",
                    "optionalDependencies",
                    "bundleDependencies",
                    "bundledDependencies",
                ]
                .iter()
                .any(|k| {
                    package
                        .get(*k)
                        .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
                })
            {
                return Err("Verify offline npm tarballs in Test Candidates.");
            }
        }
    }
    for manifest in &report.intelligence.manifests {
        if !python && verified && manifest.path == "package-lock.json" {
            continue;
        }
        if manifest.path
            != if python {
                "requirements.txt"
            } else {
                "package.json"
            }
        {
            return Err("Use a single supported root manifest.");
        }
        if !verified && !manifest.dependencies.is_empty() {
            return Err("Verify offline dependencies in Test Candidates.");
        }
    }
    if python && !verified && report.entries.iter().any(|e| e.path == "requirements.txt") {
        return Err("Verify offline wheels in Test Candidates.");
    }
    Ok(profile)
}
