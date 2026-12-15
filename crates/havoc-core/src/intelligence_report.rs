use serde::Serialize;

use super::{
    Category, Evidence, Finding, RULE_SET_VERSION, Rule, Signal, mutation, runtime, uncertainty,
};
use crate::{
    experiment::{
        Cleanup, Completeness, Selection,
        history::Conclusion,
        lifecycle::Outcome,
        observations::{Detail, StageEvidence},
    },
    mutation_results::{Score, Verdict, score},
    registry::{Registry, RegistryError},
    safety::ResourceId,
};

const MAX_FINDINGS: usize = 32;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub experiment_id: ResourceId,
    pub rule_set_version: u16,
    pub selection: Selection,
    pub recorded_conclusion: Option<Conclusion>,
    pub execution_outcome: Option<Outcome>,
    pub completeness: Completeness,
    pub cleanup: Option<Cleanup>,
    pub unresolved_resources: u32,
    pub mutation_score: Option<Score>,
    pub findings: Vec<Finding>,
    pub omitted: usize,
    pub limitations: Vec<&'static str>,
}

impl Report {
    pub fn derive(detail: &Detail) -> Self {
        let entry = &detail.entry;
        let selection = entry.plan.selection();
        let consistent = detail
            .observations
            .iter()
            .all(|row| match (&row.evidence, selection) {
                (StageEvidence::SourceMutation { diff, .. }, Selection::SourceMutation { .. }) => {
                    row.stage != 0 || diff.is_none()
                }
                (
                    StageEvidence::RuntimeFault { approved_fault, .. },
                    Selection::RuntimeFault { .. },
                ) => {
                    (row.stage == 0 && approved_fault.is_none())
                        || (row.stage == 1 && approved_fault.is_some())
                }
                _ => false,
            });
        let mut signals = uncertainty::signals(detail);
        let mut mutation_score = None;
        if consistent {
            match selection {
                Selection::SourceMutation { .. } => {
                    let edits = mutation::signals(detail);
                    let expected = match &entry.conclusion {
                        Some(Conclusion::SourceMutation { mutants, .. }) => mutants.len(),
                        _ => usize::from(detail.observations.last().map_or(0, |row| row.stage)),
                    };
                    if expected > 0 {
                        mutation_score = Some(score((1..=expected as u8).map(|stage| {
                            let matching = edits.iter().find(|signal| signal.evidence.contains(&Evidence::Stage(stage)));
                            match matching.map(|signal| signal.rule) {
                                Some(Rule::DetectedMutation) => Verdict::Killed,
                                Some(Rule::SurvivingBoundary | Rule::SurvivingEquality | Rule::SurvivingComparison
                                    | Rule::SurvivingArithmetic | Rule::SurvivingBoolean | Rule::SurvivingCondition
                                    | Rule::SurvivingReturn) => Verdict::Survived,
                                Some(Rule::InvalidMutation) => Verdict::Invalid,
                                Some(Rule::TimedOut) => Verdict::TimedOut,
                                Some(Rule::Cancelled) => Verdict::Cancelled,
                                Some(Rule::MutationNotRun) => Verdict::NotRun,
                                None if matches!(&entry.conclusion, Some(Conclusion::SourceMutation { mutants, .. })
                                    if mutants.get(usize::from(stage - 1)) == Some(&Verdict::NotRun)) => Verdict::NotRun,
                                _ => Verdict::Inconclusive,
                            }
                        })));
                    }
                    signals.extend(edits);
                }
                Selection::RuntimeFault { .. } => signals.extend(runtime::signals(detail)),
            }
        } else {
            signals.push(Signal::new(
                Rule::EvidenceUnavailable,
                Category::InsufficientEvidence,
                Completeness::Partial,
                Vec::new(),
                "Contradictory stage evidence",
                "The recorded stage family or stage index contradicts the plan.",
                "Application and test-detection rules require stages that match the recorded plan.",
            ));
        }
        let mut findings = signals
            .into_iter()
            .filter_map(|signal| Finding::from_signal(detail, signal))
            .collect::<Vec<_>>();
        findings.sort_by(|left, right| {
            (&left.category, &left.evidence, left.rule).cmp(&(
                &right.category,
                &right.evidence,
                right.rule,
            ))
        });
        findings.dedup_by(|left, right| left.id == right.id);
        let omitted = findings.len().saturating_sub(MAX_FINDINGS);
        findings.truncate(MAX_FINDINGS);
        let terminal = detail.transitions.last();
        let expected_stages = match &entry.conclusion {
            Some(Conclusion::SourceMutation { mutants, .. }) => mutants.len() + 1,
            Some(Conclusion::RuntimeFault { .. }) => 2,
            None => usize::MAX,
        };
        let completeness = if detail.observations.is_empty() {
            Completeness::Missing
        } else if consistent
            && expected_stages == detail.observations.len()
            && omitted == 0
            && !findings.iter().any(|finding| {
                matches!(
                    finding.category,
                    Category::InsufficientEvidence
                        | Category::BaselineFailure
                        | Category::InfrastructureFailure
                )
            })
        {
            Completeness::Complete
        } else {
            Completeness::Partial
        };
        Self {
            experiment_id: entry.plan.id(),
            rule_set_version: RULE_SET_VERSION,
            selection,
            recorded_conclusion: entry.conclusion.clone(),
            execution_outcome: terminal
                .and_then(|row| row.lifecycle.outcome())
                .or(entry.interrupted.then_some(Outcome::Interrupted)),
            completeness,
            cleanup: if uncertainty::cleanup_pending(detail) {
                Some(Cleanup::RecoveryRequired)
            } else {
                terminal.map(|row| row.lifecycle.cleanup())
            },
            unresolved_resources: entry.unresolved_resources,
            mutation_score,
            findings,
            omitted,
            limitations: vec![
                "Severity describes significance within the tested scope. Confidence describes evidence sufficiency.",
                "The report applies to the approved configuration and recorded observations.",
            ],
        }
    }
}

impl Registry {
    pub fn investigation_report(&self, id: ResourceId) -> Result<Option<Report>, RegistryError> {
        Ok(self.experiment_evidence(id)?.as_ref().map(Report::derive))
    }
}
