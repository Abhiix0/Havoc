//! Bounded observations for trusted project code sharing the runner's interpreter.
use serde::{Deserialize, Serialize};

use crate::{
    isolation::{FixtureResult, Outcome},
    mutation_plan::{Fixture, TestSpec},
    mutation_results::Verdict,
};

const MAX_TESTS: usize = 64;
const MAX_EVIDENCE: usize = 16 * 1024;
const PREFIX: &str = "HAVOC_UNITTEST_V1:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Discovery {
    ProjectRoot,
    TestsDirectory,
}

impl Discovery {
    pub fn path(self) -> &'static str {
        match self {
            Self::ProjectRoot => ".",
            Self::TestsDirectory => "tests",
        }
    }

    pub(crate) fn with_wheels(self) -> TestSpec {
        let mut tests = self.specification();
        tests.arguments.insert(5, "verified-wheels-v1".into());
        tests
    }

    pub fn specification(self) -> TestSpec {
        let mut tests = Fixture::Python.tests();
        tests.arguments = [
            "-I",
            "-B",
            "-u",
            "-c",
            include_str!("unittest_runner.py"),
            self.path(),
        ]
        .map(str::to_owned)
        .into();
        tests
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Complete,
    Incomplete,
    DiscoveryError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TestOutcome {
    Passed,
    AssertionFailure,
    Error,
    ImportError,
    Skipped,
    ExpectedFailure,
    UnexpectedSuccess,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Adapter {
    #[default]
    Unittest,
    PytestV1,
    NodeTestV1,
}

impl Adapter {
    fn legacy(&self) -> bool {
        *self == Self::Unittest
    }
    fn valid(self, id: &str) -> bool {
        match self {
            Self::Unittest => valid_id(id),
            Self::NodeTestV1 => crate::node_test::valid_id(id),
            Self::PytestV1 => crate::pytest::valid_id(id),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Adapter::legacy")]
    pub adapter: Adapter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheels: Option<Box<crate::compatibility::WheelBinding>>,
    pub status: Status,
    pub discovered: Vec<String>,
    pub executed: Vec<(String, Option<TestOutcome>)>,
}

pub(crate) fn bound(
    adapter: Adapter,
    result: &FixtureResult,
    wheels: Option<&crate::compatibility::WheelBinding>,
) -> Option<Evidence> {
    let mut evidence = if adapter == Adapter::NodeTestV1 {
        if !successful(result) {
            return None;
        }
        parse_adapter(&result.stdout, adapter, "HAVOC_NODE_TEST_V1:")?
    } else if adapter == Adapter::Unittest {
        parse(result)?
    } else {
        return None;
    };
    evidence.wheels = wheels.cloned().map(Box::new);
    Some(evidence)
}

fn successful(result: &FixtureResult) -> bool {
    !(!result.cleanup_verified
        || result.error.is_some()
        || result.outcome != Outcome::Passed
        || result.exit_code != Some(0)
        || result.truncated
        || !result.stderr.is_empty())
}
pub fn parse(result: &FixtureResult) -> Option<Evidence> {
    if !successful(result) {
        return None;
    }
    parse_frame(&result.stdout)
}

fn parse_frame(output: &str) -> Option<Evidence> {
    parse_adapter(output, Adapter::Unittest, PREFIX)
}

pub(crate) fn parse_adapter(output: &str, adapter: Adapter, prefix: &str) -> Option<Evidence> {
    if output.len() > MAX_EVIDENCE {
        return None;
    }
    let frame = output.strip_suffix('\n')?.strip_prefix(prefix)?;
    if frame.contains(['\r', '\n']) {
        return None;
    }
    let mut evidence: Evidence = serde_json::from_str(frame).ok()?;
    if evidence.adapter != Adapter::Unittest {
        return None;
    }
    evidence.adapter = adapter;
    if evidence.wheels.is_some()
        || !evidence.consistent()
        || (evidence.status == Status::Complete && !evidence.complete())
    {
        return None;
    }
    Some(evidence)
}

fn valid_id(id: &str) -> bool {
    id.len() <= 160
        && id.contains('.')
        && id.split('.').all(|part| {
            let mut bytes = part.bytes();
            bytes
                .next()
                .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
                && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
        })
}

impl Evidence {
    fn consistent(&self) -> bool {
        self.discovered.len() <= MAX_TESTS
            && self.executed.len() <= self.discovered.len()
            && self.discovered.iter().all(|id| self.adapter.valid(id))
            && self.discovered.windows(2).all(|pair| pair[0] < pair[1])
            && self.executed.windows(2).all(|pair| pair[0].0 < pair[1].0)
            && self
                .executed
                .iter()
                .all(|(id, _)| self.discovered.binary_search(id).is_ok())
    }

    fn complete(&self) -> bool {
        self.status == Status::Complete
            && self.consistent()
            && self.discovered.len() == self.executed.len()
            && self.executed.iter().all(|(_, outcome)| outcome.is_some())
    }

    pub fn baseline_passed(&self) -> bool {
        self.complete()
            && self
                .executed
                .iter()
                .any(|(_, outcome)| *outcome == Some(TestOutcome::Passed))
            && self.executed.iter().all(|(_, outcome)| {
                matches!(
                    outcome,
                    Some(TestOutcome::Passed | TestOutcome::Skipped | TestOutcome::ExpectedFailure)
                )
            })
    }

    pub fn compare(&self, mutant: &Self) -> Verdict {
        if self.adapter != mutant.adapter
            || self.wheels != mutant.wheels
            || !self.baseline_passed()
            || !mutant.complete()
            || self.discovered != mutant.discovered
        {
            return Verdict::Inconclusive;
        }
        let mut killed = false;
        for ((id, before), (current, after)) in self.executed.iter().zip(&mutant.executed) {
            if id != current {
                return Verdict::Inconclusive;
            }
            match (before, after) {
                (Some(TestOutcome::Passed), Some(TestOutcome::AssertionFailure)) => killed = true,
                _ if before == after => {}
                _ => return Verdict::Inconclusive,
            }
        }
        if killed {
            Verdict::Killed
        } else {
            Verdict::Survived
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(outcome: &str) -> String {
        format!(
            "{PREFIX}{{\"status\":\"complete\",\"discovered\":[\"test_api.Test.test_case\"],\"executed\":[[\"test_api.Test.test_case\",\"{outcome}\"]]}}\n"
        )
    }

    #[test]
    fn wheel_evidence_requires_identical_runtime_and_payload() {
        let mut baseline = parse_frame(&frame("passed")).unwrap();
        let mut mutant = parse_frame(&frame("assertionFailure")).unwrap();
        let binding = crate::compatibility::WheelBinding {
            project: "1".repeat(64),
            manifest: "2".repeat(64),
            lock: "3".repeat(64),
            version: "3.12.16".into(),
            mapping: None,
            adapter: "python-unittest-v1".into(),
            identity: crate::registry::DependencyIdentity {
                input_digest: "4".repeat(64),
                payload_digest: "5".repeat(64),
            },
        };
        baseline.wheels = Some(Box::new(binding.clone()));
        assert_eq!(baseline.compare(&mutant), Verdict::Inconclusive);
        mutant.wheels = Some(Box::new(binding));
        assert_eq!(baseline.compare(&mutant), Verdict::Killed);
        mutant.wheels.as_mut().unwrap().identity.payload_digest = "6".repeat(64);
        assert_eq!(baseline.compare(&mutant), Verdict::Inconclusive);
        let forged = format!("{PREFIX}{}\n", serde_json::to_string(&baseline).unwrap());
        assert!(parse_frame(&forged).is_none());
    }

    #[test]
    fn accepts_only_comparable_completed_test_observations() {
        let baseline = parse_frame(&frame("passed")).unwrap();
        assert!(baseline.baseline_passed());
        for (outcome, verdict) in [
            ("passed", Verdict::Survived),
            ("assertionFailure", Verdict::Killed),
            ("importError", Verdict::Inconclusive),
            ("error", Verdict::Inconclusive),
            ("unexpectedSuccess", Verdict::Inconclusive),
            ("skipped", Verdict::Inconclusive),
        ] {
            let test = parse_frame(&frame(outcome)).unwrap();
            assert_eq!(baseline.compare(&test), verdict);
            assert_eq!(test.baseline_passed(), outcome == "passed");
        }
        let changed = parse_frame(&frame("passed").replace("test_case", "test_changed")).unwrap();
        assert_eq!(baseline.compare(&changed), Verdict::Inconclusive);
    }

    #[test]
    fn denies_zero_tests_and_rejects_malformed_or_misleading_output() {
        let empty =
            format!("{PREFIX}{{\"status\":\"complete\",\"discovered\":[],\"executed\":[]}}\n");
        assert!(!parse_frame(&empty).unwrap().baseline_passed());
        assert!(parse_frame(&format!("application says pass\n{}", frame("passed"))).is_none());
        assert!(parse_frame(&format!("{}{}", frame("passed"), frame("passed"))).is_none());
        assert!(parse_frame(&frame("passed").replace("\"passed\"", "null")).is_none());
        assert!(
            parse_frame(&frame("passed").replace("\"discovered\"", "\"unexpected\"")).is_none()
        );
        assert!(
            parse_frame(&frame("passed").replace(
                "[[\"test_api.Test.test_case\",\"passed\"]]",
                "[[\"test_api.Test.unknown\",\"passed\"]]",
            ))
            .is_none()
        );
    }
}
