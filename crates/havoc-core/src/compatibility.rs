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
    if report
        .intelligence
        .manifests
        .iter()
        .any(|manifest| !manifest.dependencies.is_empty())
    {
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
