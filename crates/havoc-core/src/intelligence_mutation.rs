use super::{Category, Evidence, Rule, Signal, SourceLocation};
use crate::{
    experiment::{
        Completeness, Selection,
        observations::{Detail, StageEvidence},
    },
    mutation::{Mutation, Operator},
    mutation_results::Verdict,
};

pub fn signals(detail: &Detail) -> Vec<Signal> {
    let Selection::SourceMutation {
        unittest,
        wheels,
        node,
        ..
    } = detail.entry.plan.selection()
    else {
        return Vec::new();
    };
    let imported = unittest.is_some() || node.is_some();
    let baseline = detail
        .observations
        .iter()
        .find(|row| row.stage == 0)
        .map(|row| &row.evidence);
    let mut findings = Vec::new();
    let passed = baseline.is_some_and(|evidence| {
        valid_baseline(evidence, imported)
            && match evidence {
                StageEvidence::SourceMutation { unittest, .. } => {
                    unittest.as_ref().and_then(|u| u.wheels.as_ref()) == wheels.as_ref()
                        && (!imported
                            || unittest.as_ref().is_some_and(|u| {
                                u.adapter
                                    == if node.is_some() {
                                        crate::unittest::Adapter::NodeTestV1
                                    } else {
                                        crate::unittest::Adapter::Unittest
                                    }
                            }))
                        && wheels.as_ref().is_none_or(|w| imported && w.valid())
                }
                _ => false,
            }
    });
    if let Some(StageEvidence::SourceMutation {
        verdict: Verdict::TestFailed,
        ..
    }) = baseline
    {
        findings.push(Signal::new(
            Rule::FailedBaseline,
            Category::BaselineFailure,
            Completeness::Partial,
            vec![Evidence::Stage(0)],
            "Baseline test failed",
            "The baseline stage recorded a failing test.",
            "A passing baseline is required to compare the mutation.",
        ));
    } else if !passed {
        findings.push(Signal::new(
            Rule::MissingBaseline,
            Category::InsufficientEvidence,
            Completeness::Partial,
            baseline.into_iter().map(|_| Evidence::Stage(0)).collect(),
            "Passing baseline unavailable",
            "Comparable passing baseline evidence was unavailable.",
            "Mutation effects cannot be isolated without a passing baseline.",
        ));
    }
    for row in detail.observations.iter().filter(|row| row.stage != 0) {
        let StageEvidence::SourceMutation {
            verdict,
            unittest,
            diff,
            completeness,
            assertion,
            exit_code,
            cleanup_verified,
            ..
        } = &row.evidence
        else {
            continue;
        };
        let mut references = vec![Evidence::Stage(row.stage)];
        if baseline.is_some() {
            references.push(Evidence::Stage(0));
        }
        let baseline_tests = match baseline {
            Some(StageEvidence::SourceMutation { unittest, .. }) => unittest.as_ref(),
            _ => None,
        };
        let evidence_verdict = if imported {
            baseline_tests
                .zip(unittest.as_ref())
                .map(|(before, after)| before.compare(after))
        } else {
            match (assertion.as_deref(), exit_code) {
                (Some("HAVOC:passed"), Some(0)) => Some(Verdict::Survived),
                (Some("HAVOC:assertion"), Some(11)) => Some(Verdict::Killed),
                _ => None,
            }
        };
        let comparable = passed
            && (!imported || *exit_code == Some(0))
            && *completeness == Completeness::Complete
            && *cleanup_verified == Some(true)
            && evidence_verdict == Some(*verdict)
            && diff.is_some();
        let edited = diff.as_ref().map(|diff| &diff.mutation);
        let mut signal = match (verdict, comparable, edited) {
            (Verdict::Survived, true, Some(edit)) => Signal::new(
                surviving_rule(edit),
                Category::TestDetectionWeakness,
                Completeness::Complete,
                references,
                "Tests did not distinguish the edit",
                format!("Replaced {:?} with {:?}.", edit.original, edit.replacement),
                "The comparable executed tests passed for both versions. The edit may be equivalent under the tested inputs.",
            ),
            (Verdict::Killed, true, Some(edit)) => Signal::new(
                Rule::DetectedMutation,
                Category::TestDetectionObservation,
                Completeness::Complete,
                references,
                "Tests detected the introduced edit",
                format!(
                    "Replacing {:?} with {:?} produced a new assertion failure.",
                    edit.original, edit.replacement
                ),
                "The recorded assertions distinguished this specific mutant.",
            ),
            (Verdict::Invalid, _, _) => Signal::new(
                Rule::InvalidMutation,
                Category::InsufficientEvidence,
                Completeness::Partial,
                references,
                "Mutation could not be evaluated",
                "The mutation stage recorded an invalid edit or workload.",
                "The stage does not establish test detection.",
            ),
            (Verdict::NotRun, _, _) => Signal::new(
                Rule::MutationNotRun,
                Category::InsufficientEvidence,
                Completeness::Missing,
                references,
                "Mutation did not run",
                "The recorded mutation stage was not run.",
                "There is no mutant test outcome for comparison.",
            ),
            (Verdict::TimedOut | Verdict::Cancelled, _, _) => {
                let (rule, title) = if *verdict == Verdict::TimedOut {
                    (Rule::TimedOut, "Mutation timed out")
                } else {
                    (Rule::Cancelled, "Mutation cancelled")
                };
                Signal::new(
                    rule,
                    Category::InsufficientEvidence,
                    Completeness::Partial,
                    references,
                    title,
                    "The mutation run stopped before completing its tests.",
                    "This stage is excluded from test detection results.",
                )
            }
            _ => {
                let changed = baseline_tests
                    .zip(unittest.as_ref())
                    .is_some_and(|(before, after)| before.discovered != after.discovered);
                let (rule, observed) = if changed {
                    (
                        Rule::TestDiscoveryChanged,
                        "Baseline and mutation discovered different test identities.",
                    )
                } else {
                    (
                        Rule::MutationInconclusive,
                        "Comparable assertion or passing evidence was incomplete or inconsistent.",
                    )
                };
                Signal::new(
                    rule,
                    Category::InsufficientEvidence,
                    Completeness::Partial,
                    references,
                    "Mutation comparison inconclusive",
                    observed,
                    "The evidence does not establish whether the tests detected the edit.",
                )
            }
        };
        signal.location = edited.map(|edit| SourceLocation {
            path: edit.path.clone(),
            location: edit.location,
        });
        if imported {
            signal.limitation = if node.is_some() {
                "Trusted project code can affect node:test observations."
            } else {
                "Trusted project Python shares the unittest runner’s interpreter and can interfere with instrumentation."
            };
        }
        findings.push(signal);
    }
    findings
}

fn valid_baseline(evidence: &StageEvidence, imported: bool) -> bool {
    let StageEvidence::SourceMutation {
        unittest,
        diff: None,
        verdict: Verdict::Passed,
        assertion,
        exit_code: Some(0),
        cleanup_verified: Some(true),
        completeness: Completeness::Complete,
        ..
    } = evidence
    else {
        return false;
    };
    if imported {
        unittest
            .as_ref()
            .is_some_and(crate::unittest::Evidence::baseline_passed)
    } else {
        assertion.as_deref() == Some("HAVOC:passed")
    }
}

fn surviving_rule(edit: &Mutation) -> Rule {
    match edit.operator {
        Operator::Comparison => match (edit.original.as_str(), edit.replacement.as_str()) {
            ("<" | "<=" | ">" | ">=", "<" | "<=" | ">" | ">=") => Rule::SurvivingBoundary,
            ("==" | "!=" | "===" | "!==", _) => Rule::SurvivingEquality,
            _ => Rule::SurvivingComparison,
        },
        Operator::Arithmetic => Rule::SurvivingArithmetic,
        Operator::Boolean => Rule::SurvivingBoolean,
        Operator::NegateCondition => Rule::SurvivingCondition,
        Operator::BooleanReturn => Rule::SurvivingReturn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{Language, Location};

    #[test]
    fn guidance_rule_tracks_the_actual_approved_operator() {
        for (operator, original, replacement, expected) in [
            (Operator::Comparison, ">=", ">", Rule::SurvivingBoundary),
            (Operator::Comparison, "==", "!=", Rule::SurvivingEquality),
            (Operator::Arithmetic, "+", "-", Rule::SurvivingArithmetic),
            (Operator::Boolean, "and", "or", Rule::SurvivingBoolean),
            (
                Operator::NegateCondition,
                "ready",
                "(not (ready))",
                Rule::SurvivingCondition,
            ),
            (
                Operator::BooleanReturn,
                "True",
                "False",
                Rule::SurvivingReturn,
            ),
        ] {
            let edit = Mutation {
                operator,
                id: "id".into(),
                path: "subject.py".into(),
                language: Language::Python,
                source_hash: String::new(),
                range: 0..original.len(),
                location: Location { line: 1, column: 1 },
                original: original.into(),
                replacement: replacement.into(),
            };
            assert_eq!(surviving_rule(&edit), expected);
        }
    }
}
