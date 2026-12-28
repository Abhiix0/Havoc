//! Classify only observations the fixed fixture protocol can substantiate.

use serde::{Deserialize, Serialize};

use crate::{
    isolation::{FixtureResult, Outcome},
    mutation_plan::{Fixture, SourceDiff},
    mutation_run::{BatchEvidence, BatchStop, Step},
    safety::ResourceId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Passed,
    TestFailed,
    Killed,
    Survived,
    Invalid,
    TimedOut,
    Cancelled,
    Inconclusive,
    NotRun,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub verdict: Verdict,
    pub reason: &'static str,
    pub evidence: Option<&'static str>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub cleanup_verified: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MutantResult {
    pub diff: SourceDiff,
    pub observation: Observation,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub killed: usize,
    pub survived: usize,
    pub invalid: usize,
    pub timed_out: usize,
    pub cancelled: usize,
    pub inconclusive: usize,
    pub not_run: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub percent: Option<f64>,
    pub denominator: usize,
    pub counts: Counts,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub id: ResourceId,
    pub fixture: Fixture,
    pub baseline: Observation,
    pub mutants: Vec<MutantResult>,
    pub score: Score,
    pub stop: Option<BatchStop>,
    pub cleanup_verified: bool,
}

impl Report {
    pub fn from_evidence(batch: BatchEvidence) -> Self {
        let imported = batch.plan.adapter();
        let baseline =
            classify_workload(&batch.baseline, None, imported, batch.plan.wheels.as_ref());
        let mutants = batch
            .plan
            .mutants
            .into_iter()
            .zip(batch.mutants)
            .map(|(mutant, step)| MutantResult {
                diff: mutant.diff,
                observation: classify_workload(
                    &step,
                    Some(&batch.baseline),
                    imported,
                    batch.plan.wheels.as_ref(),
                ),
            })
            .collect::<Vec<_>>();
        let score = score(mutants.iter().map(|mutant| mutant.observation.verdict));
        Self {
            id: batch.plan.id,
            fixture: batch.plan.fixture,
            baseline,
            mutants,
            score,
            stop: batch.stop,
            cleanup_verified: batch.cleanup_verified,
        }
    }
}

pub(crate) fn classify_workload(
    step: &Step,
    baseline: Option<&Step>,
    imported: Option<crate::unittest::Adapter>,
    wheels: Option<&crate::compatibility::WheelBinding>,
) -> Observation {
    let mut observation = classify(step, baseline.is_none());
    let Some(adapter) = imported else {
        return observation;
    };
    let Step::Executed { result, .. } = step else {
        return observation;
    };
    if !result.cleanup_verified
        || result.error.is_some()
        || matches!(observation.verdict, Verdict::TimedOut | Verdict::Cancelled)
    {
        return observation;
    }
    observation.evidence = None;
    observation.verdict = match (baseline, crate::unittest::bound(adapter, result, wheels)) {
        (None, Some(tests)) if tests.baseline_passed() => Verdict::Passed,
        (None, Some(tests))
            if tests.status == crate::unittest::Status::Complete
                && tests.executed.iter().any(|(_, outcome)| {
                    *outcome == Some(crate::unittest::TestOutcome::AssertionFailure)
                }) =>
        {
            Verdict::TestFailed
        }
        (Some(Step::Executed { result, .. }), Some(tests)) => {
            crate::unittest::bound(adapter, result, wheels)
                .map_or(Verdict::Inconclusive, |baseline| baseline.compare(&tests))
        }
        _ => Verdict::Inconclusive,
    };
    observation.reason = match observation.verdict {
        Verdict::Passed => "The runner observed passing test cases.",
        Verdict::TestFailed => "The baseline has a test assertion failure.",
        Verdict::Killed => "Comparable test execution observed a new assertion failure.",
        Verdict::Survived => "Comparable test execution preserved the baseline outcomes.",
        _ => "The test run did not establish comparable passing or assertion evidence.",
    };
    observation
}

pub fn score(verdicts: impl IntoIterator<Item = Verdict>) -> Score {
    let mut counts = Counts::default();
    for verdict in verdicts {
        match verdict {
            Verdict::Killed => counts.killed += 1,
            Verdict::Survived => counts.survived += 1,
            Verdict::Invalid => counts.invalid += 1,
            Verdict::TimedOut => counts.timed_out += 1,
            Verdict::Cancelled => counts.cancelled += 1,
            Verdict::Inconclusive => counts.inconclusive += 1,
            Verdict::NotRun => counts.not_run += 1,
            Verdict::Passed | Verdict::TestFailed => {}
        }
    }
    let denominator = counts.killed + counts.survived;
    let percent = (denominator != 0).then(|| counts.killed as f64 * 100.0 / denominator as f64);
    Score {
        percent,
        denominator,
        counts,
    }
}

pub(crate) fn tests_passed(result: &FixtureResult) -> bool {
    matches!(interpret(result, true), (Verdict::Passed, _, _))
}

pub(crate) fn classify(step: &Step, baseline: bool) -> Observation {
    let mut observation = Observation {
        verdict: Verdict::NotRun,
        reason: "No test execution was started.",
        evidence: None,
        duration_ms: None,
        exit_code: None,
        cleanup_verified: None,
    };
    match step {
        Step::NotRun => {}
        Step::Invalid => {
            observation.verdict = Verdict::Invalid;
            observation.reason = "The edit failed syntax validation before starting tests.";
        }
        Step::Rejected => {
            observation.verdict = Verdict::Inconclusive;
            observation.reason = "The planned snapshot could not be prepared or verified.";
        }
        Step::Executed {
            result,
            duration_ms,
        } => {
            (
                observation.verdict,
                observation.reason,
                observation.evidence,
            ) = interpret(result, baseline);
            observation.duration_ms = Some(*duration_ms);
            observation.exit_code = result.exit_code;
            observation.cleanup_verified = Some(result.cleanup_verified);
        }
    }
    observation
}

fn interpret(
    result: &FixtureResult,
    baseline: bool,
) -> (Verdict, &'static str, Option<&'static str>) {
    if !result.cleanup_verified {
        return (
            Verdict::Inconclusive,
            "Isolation cleanup could not be verified.",
            None,
        );
    }
    if result.error.is_some() {
        return (
            Verdict::Inconclusive,
            "The isolation provider could not verify the test execution.",
            None,
        );
    }
    match result.outcome {
        Outcome::TimedOut => {
            return (
                Verdict::TimedOut,
                "The approved execution deadline expired.",
                None,
            );
        }
        Outcome::Cancelled => return (Verdict::Cancelled, "Execution was cancelled.", None),
        _ => {}
    }
    if result.truncated || !result.stderr.is_empty() {
        return (
            Verdict::Inconclusive,
            "Unexpected or incomplete runner output.",
            None,
        );
    }

    // Publish only the exact fixed protocol tokens. Raw output may contain sensitive material.
    match (
        result.outcome,
        result.exit_code,
        result.stdout.trim_end_matches(['\r', '\n']),
    ) {
        (Outcome::Passed, Some(0), "HAVOC:passed") => (
            if baseline {
                Verdict::Passed
            } else {
                Verdict::Survived
            },
            "The fixture's configured assertions completed successfully.",
            Some("HAVOC:passed"),
        ),
        (Outcome::Failed, Some(11), "HAVOC:assertion") => (
            if baseline {
                Verdict::TestFailed
            } else {
                Verdict::Killed
            },
            "The fixture reported a verified assertion failure.",
            Some("HAVOC:assertion"),
        ),
        (Outcome::Failed, Some(12), "HAVOC:invalid") => (
            Verdict::Invalid,
            "The fixture reported a syntax or type-stripping error.",
            Some("HAVOC:invalid"),
        ),
        _ => (
            Verdict::Inconclusive,
            "No conclusive fixture test signal was verified.",
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(outcome: Outcome, code: i32, stdout: &str) -> FixtureResult {
        FixtureResult {
            outcome,
            exit_code: Some(code),
            stdout: stdout.into(),
            stderr: String::new(),
            truncated: false,
            cleanup_verified: true,
            error: None,
        }
    }

    #[test]
    fn verifies_exit_status_and_evidence_together_and_distinguishes_baseline_failure() {
        let pass = run(Outcome::Passed, 0, "HAVOC:passed\r\n");
        assert!(tests_passed(&pass));
        assert_eq!(interpret(&pass, false).0, Verdict::Survived);
        let failure = run(Outcome::Failed, 11, "HAVOC:assertion\n");
        assert!(!tests_passed(&failure));
        assert_eq!(interpret(&failure, true).0, Verdict::TestFailed);
        assert_eq!(interpret(&failure, false).0, Verdict::Killed);
        assert_eq!(
            interpret(&run(Outcome::Failed, 12, "HAVOC:invalid"), false).0,
            Verdict::Invalid
        );
        assert_eq!(
            interpret(&run(Outcome::Failed, 12, "HAVOC:assertion"), false).0,
            Verdict::Inconclusive
        );
    }

    #[test]
    fn never_discloses_runner_output_and_requires_cleanup_proof() {
        let mut result = run(Outcome::Failed, 11, "HAVOC:assertion\nsensitive-value");
        result.stderr = "sensitive-value".into();
        let observation = classify(
            &Step::Executed {
                result,
                duration_ms: 2,
            },
            false,
        );
        assert_eq!(observation.verdict, Verdict::Inconclusive);
        assert!(
            !serde_json::to_string(&observation)
                .unwrap()
                .contains("sensitive-value")
        );
        let mut result = run(Outcome::Passed, 0, "HAVOC:passed");
        result.cleanup_verified = false;
        assert_eq!(interpret(&result, false).0, Verdict::Inconclusive);
        let imported = classify_workload(
            &Step::Executed {
                result,
                duration_ms: 2,
            },
            None,
            Some(crate::unittest::Adapter::Unittest),
            None,
        );
        assert_eq!(imported.verdict, Verdict::Inconclusive);
        assert_eq!(imported.reason, "Isolation cleanup could not be verified.");
        assert_eq!(classify(&Step::NotRun, false).verdict, Verdict::NotRun);
        assert_eq!(
            interpret(&run(Outcome::TimedOut, 99, ""), false).0,
            Verdict::TimedOut
        );
        assert_eq!(
            interpret(&run(Outcome::Cancelled, 99, ""), false).0,
            Verdict::Cancelled
        );
    }

    #[test]
    fn score_excludes_nonconclusive_outcomes_and_handles_zero_denominator() {
        let outcomes = [
            Verdict::Killed,
            Verdict::Survived,
            Verdict::Invalid,
            Verdict::TimedOut,
            Verdict::Cancelled,
            Verdict::Inconclusive,
            Verdict::NotRun,
        ];
        let result = score(outcomes);
        assert_eq!(result.percent, Some(50.0));
        assert_eq!(result.denominator, 2);
        assert_eq!(
            result.counts,
            Counts {
                killed: 1,
                survived: 1,
                invalid: 1,
                timed_out: 1,
                cancelled: 1,
                inconclusive: 1,
                not_run: 1
            }
        );
        assert_eq!(score(outcomes[2..].iter().copied()).percent, None);
    }
}
