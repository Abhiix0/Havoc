use super::{Category, Evidence, Rule, Signal};
use crate::{
    experiment::{
        Cleanup, Completeness,
        lifecycle::Outcome,
        observations::{Detail, StageEvidence},
    },
    unittest::{Status, TestOutcome},
};

pub fn cleanup_pending(detail: &Detail) -> bool {
    let last = detail.transitions.last();
    detail.entry.unresolved_resources > 0
        && (detail.entry.completed_at.is_some()
            || detail.entry.interrupted
            || last.is_some_and(|row| row.lifecycle.cleanup() == Cleanup::RecoveryRequired))
}

pub fn signals(detail: &Detail) -> Vec<Signal> {
    let last = detail.transitions.last();
    let transition = last
        .into_iter()
        .map(|row| Evidence::Transition(row.sequence))
        .collect::<Vec<_>>();
    let mut results = Vec::new();
    if cleanup_pending(detail) {
        results.push(Signal::new(
            Rule::CleanupPending,
            Category::SafetyAndCleanup,
            Completeness::Partial,
            transition.clone(),
            "Owned resources require reconciliation",
            format!(
                "{} linked resource records still require verified cleanup.",
                detail.entry.unresolved_resources
            ),
            "This operational blocker is independent of the workload result.",
        ));
    }
    if let Some(row) = last {
        let information = match row.lifecycle.outcome() {
            Some(Outcome::TimedOut) => Some((
                Rule::TimedOut,
                Category::InfrastructureFailure,
                "Execution deadline expired",
                "The recorded experiment exceeded its execution budget.",
                "The deadline records when execution stopped. It does not identify why the workload took longer.",
            )),
            Some(Outcome::Cancelled) => Some((
                Rule::Cancelled,
                Category::InsufficientEvidence,
                "Experiment cancelled",
                "The coordinator recorded cancellation.",
                "Only observations already recorded before cancellation remain available.",
            )),
            Some(Outcome::Interrupted) => Some((
                Rule::Interrupted,
                Category::InsufficientEvidence,
                "Experiment interrupted",
                "The coordinator recorded interruption.",
                "Stored observations are preserved. An unfinished workload has no inferred terminal application verdict.",
            )),
            Some(Outcome::Rejected) => Some((
                Rule::Rejected,
                Category::InfrastructureFailure,
                "Execution rejected",
                "The coordinator recorded a rejected workload.",
                "The terminal record does not identify a specific authorization or environment cause.",
            )),
            _ => None,
        };
        if let Some((rule, category, title, observed, limits)) = information {
            results.push(Signal::new(
                rule,
                category,
                Completeness::Partial,
                transition.clone(),
                title,
                observed,
                limits,
            ));
        }
    } else if detail.entry.interrupted {
        results.push(Signal::new(
            Rule::Interrupted,
            Category::InsufficientEvidence,
            Completeness::Missing,
            Vec::new(),
            "Experiment interrupted",
            "The historical summary records an interruption.",
            "No lifecycle transition details are available for this record.",
        ));
    }
    if detail.observations.is_empty() {
        results.push(Signal::new(
            Rule::EvidenceUnavailable,
            Category::InsufficientEvidence,
            Completeness::Missing,
            transition,
            "Detailed observations unavailable",
            "The record has no persisted stage observations.",
            "A historical summary cannot establish a specific cause or support a stage comparison.",
        ));
    }
    for row in &detail.observations {
        let StageEvidence::SourceMutation {
            unittest: Some(tests),
            ..
        } = &row.evidence
        else {
            continue;
        };
        let information = if tests
            .executed
            .iter()
            .any(|(_, result)| *result == Some(TestOutcome::ImportError))
        {
            Some((
                Rule::UnittestImportError,
                Category::InfrastructureFailure,
                "Unittest recorded an import error",
                "At least one test reported an import error.",
                "The recorded outcome does not identify the missing module or the cause of the import error.",
            ))
        } else if tests.status == Status::DiscoveryError {
            Some((
                Rule::UnittestDiscoveryError,
                Category::InfrastructureFailure,
                "Unittest discovery failed",
                "The runner recorded a discovery error.",
                "Discovery errors can have several causes. The record does not establish which one occurred.",
            ))
        } else if tests.status == Status::Complete
            && tests.discovered.is_empty()
            && tests.executed.is_empty()
        {
            Some((
                Rule::NoExecutedTests,
                Category::InsufficientEvidence,
                "No unittest cases discovered",
                "The runner recorded zero discovered and executed tests.",
                "No test assertion evidence is available.",
            ))
        } else {
            None
        };
        if let Some((rule, category, title, observed, limits)) = information {
            results.push(Signal::new(
                rule,
                category,
                Completeness::Partial,
                vec![Evidence::Stage(row.stage)],
                title,
                observed,
                limits,
            ));
        }
    }
    results
}
