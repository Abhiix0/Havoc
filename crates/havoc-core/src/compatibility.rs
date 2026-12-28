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
    #[error(
        "This project declares dependencies. Imported execution requires a dependency-free project."
    )]
    DeclaredDependencies,
    #[error(
        "Only Python unittest is supported for imported execution. Pytest and JavaScript runners cannot run."
    )]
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
        eligible(report, true)?;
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
