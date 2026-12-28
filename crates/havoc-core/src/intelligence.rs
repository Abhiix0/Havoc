//! Deterministic investigation findings derived from persisted observations.
use serde::{Deserialize, Serialize};

use crate::{
    experiment::{Completeness, Selection, observations::Detail},
    safety::ResourceId,
    source::{self, Location},
};

#[path = "intelligence_mutation.rs"]
pub mod mutation;

#[path = "intelligence_runtime.rs"]
pub mod runtime;

#[path = "intelligence_uncertainty.rs"]
pub mod uncertainty;

#[path = "intelligence_guidance.rs"]
mod guidance;

#[path = "intelligence_report.rs"]
pub mod report;

pub const RULE_SET_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    TestDetectionWeakness,
    ObservedApplicationFailure,
    ResilienceWeakness,
    ObservedResilience,
    RecoveryBehaviour,
    TestDetectionObservation,
    BaselineFailure,
    InfrastructureFailure,
    SafetyAndCleanup,
    InsufficientEvidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Information,
    Attention,
    Blocking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Observed,
    Limited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    SurvivingBoundary,
    SurvivingEquality,
    SurvivingComparison,
    SurvivingArithmetic,
    SurvivingBoolean,
    SurvivingCondition,
    SurvivingReturn,
    DetectedMutation,
    InvalidMutation,
    MutationInconclusive,
    MutationNotRun,
    TestDiscoveryChanged,
    MissingBaseline,
    FailedBaseline,
    FaultUnverified,
    RuntimeResilient,
    RuntimeDegraded,
    RuntimeFailed,
    RuntimeRetry,
    HavocRestoration,
    ObservedRecovery,
    TimedOut,
    Cancelled,
    Interrupted,
    Rejected,
    CleanupPending,
    EvidenceUnavailable,
    UnittestImportError,
    UnittestDiscoveryError,
    NoExecutedTests,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "camelCase")]
pub enum Evidence {
    Stage(u8),
    Transition(u8),
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ResolvedEvidence {
    Stage(Box<crate::experiment::observations::Observation>),
    Transition(crate::experiment::observations::Transition),
}

impl Evidence {
    pub fn resolve(self, detail: &Detail) -> Option<ResolvedEvidence> {
        match self {
            Self::Stage(stage) => detail
                .observations
                .iter()
                .find(|row| row.stage == stage)
                .cloned()
                .map(|row| ResolvedEvidence::Stage(Box::new(row))),
            Self::Transition(sequence) => detail
                .transitions
                .iter()
                .find(|row| row.sequence == sequence)
                .cloned()
                .map(ResolvedEvidence::Transition),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceLocation {
    pub path: String,
    pub location: Location,
}

#[derive(Debug)]
pub struct Signal {
    pub rule: Rule,
    pub category: Category,
    pub severity: Severity,
    pub confidence: Confidence,
    pub completeness: Completeness,
    pub title: &'static str,
    pub observed: String,
    pub interpretation: &'static str,
    pub location: Option<SourceLocation>,
    pub evidence: Vec<Evidence>,
    pub limitation: &'static str,
}

impl Signal {
    pub fn new(
        rule: Rule,
        category: Category,
        completeness: Completeness,
        evidence: Vec<Evidence>,
        title: &'static str,
        observed: impl Into<String>,
        interpretation: &'static str,
    ) -> Self {
        let severity = match category {
            Category::BaselineFailure
            | Category::InfrastructureFailure
            | Category::SafetyAndCleanup => Severity::Blocking,
            Category::TestDetectionWeakness
            | Category::ObservedApplicationFailure
            | Category::ResilienceWeakness => Severity::Attention,
            _ => Severity::Information,
        };
        Self {
            rule,
            category,
            severity,
            completeness,
            evidence,
            title,
            observed: observed.into(),
            interpretation,
            location: None,
            confidence: if completeness == Completeness::Complete {
                Confidence::Observed
            } else {
                Confidence::Limited
            },
            limitation: "This observation applies to the recorded experiment conditions.",
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub experiment_id: ResourceId,
    pub selection: Selection,
    pub rule: Rule,
    pub rule_version: u16,
    pub category: Category,
    pub severity: Severity,
    pub confidence: Confidence,
    pub completeness: Completeness,
    pub title: &'static str,
    pub observed: String,
    pub interpretation: &'static str,
    pub location: Option<SourceLocation>,
    pub evidence: Vec<Evidence>,
    pub limitation: &'static str,
    pub guidance: guidance::Guidance,
}

impl Finding {
    pub fn from_signal(detail: &Detail, mut signal: Signal) -> Option<Self> {
        signal.evidence.sort_unstable();
        signal.evidence.dedup();
        if signal.evidence.iter().any(|reference| match reference {
            Evidence::Stage(index) => !detail.observations.iter().any(|row| row.stage == *index),
            Evidence::Transition(index) => {
                !detail.transitions.iter().any(|row| row.sequence == *index)
            }
        }) || (signal.evidence.is_empty()
            && !matches!(
                signal.category,
                Category::InsufficientEvidence | Category::SafetyAndCleanup
            ))
        {
            return None;
        }
        let experiment_id = detail.entry.plan.id();
        let selection = detail.entry.plan.selection();
        let key = serde_json::to_vec(&(
            experiment_id,
            RULE_SET_VERSION,
            signal.rule,
            &signal.evidence,
        ))
        .ok()?;
        Some(Self {
            id: source::hash(&key),
            experiment_id,
            selection: selection.clone(),
            rule: signal.rule,
            rule_version: RULE_SET_VERSION,
            category: signal.category,
            severity: signal.severity,
            confidence: signal.confidence,
            completeness: signal.completeness,
            title: signal.title,
            observed: signal.observed,
            interpretation: signal.interpretation,
            location: signal.location,
            evidence: signal.evidence,
            limitation: signal.limitation,
            guidance: guidance::for_rule(signal.rule, selection),
        })
    }
}
