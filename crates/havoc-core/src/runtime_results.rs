#[path = "runtime_http.rs"]
pub mod http;
pub(crate) use http::observed;
use serde::{Deserialize, Serialize};

use crate::{
    isolation::{FixtureResult, Outcome},
    runtime::{Fault, Fixture, REQUESTS, RuntimeEvidence, Schedule},
    safety::ResourceId,
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RequestKind {
    Ok,
    Status,
    Timeout,
    Interrupted,
    Invalid,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestObservation {
    pub index: u8,
    pub attempt: u8,
    pub status: Option<u16>,
    pub kind: RequestKind,
    pub duration_ms: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Activation {
    Scheduled,
    Activated,
    Skipped,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Lifecycle {
    Stopped,
    Terminated,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FaultObservation {
    pub request: u8,
    pub state: Activation,
    pub lifecycle: Option<Lifecycle>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Availability {
    Available,
    Degraded,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Restoration {
    pub after_request: u8,
    pub duration_ms: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub requests: Vec<RequestObservation>,
    pub faults: Vec<FaultObservation>,
    pub application: Vec<Availability>,
    pub restorations: Vec<Restoration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Resilient,
    Degraded,
    Failed,
    Inconclusive,
    TimedOut,
    Cancelled,
    NotRun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Recovery {
    HavocRestoration,
    ObservedAfterFault,
    NoLossObserved,
    Unverified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub attempted: usize,
    pub successful: usize,
    pub failures: usize,
    pub retries: usize,
    pub total_request_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<http::Http>,
    pub verdict: Verdict,
    pub timeline: Option<Timeline>,
    pub metrics: Option<Metrics>,
    pub cleanup_verified: Option<bool>,
}

impl Stage {
    pub(crate) fn recovery(&self) -> Recovery {
        if self.http.is_some() {
            return match self.verdict {
                Verdict::Resilient => Recovery::NoLossObserved,
                Verdict::Degraded => Recovery::ObservedAfterFault,
                _ => Recovery::Unverified,
            };
        }
        if matches!(
            self.verdict,
            Verdict::Resilient | Verdict::Degraded | Verdict::Failed
        ) {
            self.timeline
                .as_ref()
                .map_or(Recovery::Unverified, recovery)
        } else {
            Recovery::Unverified
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub id: ResourceId,
    pub fixture: Fixture,
    pub schedule: Schedule,
    pub baseline: Stage,
    pub fault: Stage,
    pub recovery: Recovery,
    pub cleanup_verified: bool,
}

impl Report {
    pub fn classify(evidence: RuntimeEvidence) -> Self {
        let baseline = observed(
            evidence.baseline.as_ref(),
            evidence.fixture,
            None,
            evidence.application.as_ref(),
        );
        let mut fault = observed(
            evidence.fault.as_ref(),
            evidence.fixture,
            Some(evidence.schedule),
            evidence.application.as_ref(),
        );
        if baseline.verdict != Verdict::Resilient
            && (fault.timeline.is_some() || fault.http.is_some())
        {
            fault.verdict = Verdict::Inconclusive;
        }
        let recovery = fault.recovery();
        Self {
            id: evidence.id,
            fixture: evidence.fixture,
            schedule: evidence.schedule,
            baseline,
            fault,
            recovery,
            cleanup_verified: evidence.cleanup_verified,
        }
    }
}

#[cfg(test)]
pub(crate) fn baseline_passed(result: &FixtureResult, fixture: Fixture) -> bool {
    stage(Some(result), fixture, None).verdict == Verdict::Resilient
}

pub(crate) fn stage(
    result: Option<&FixtureResult>,
    fixture: Fixture,
    schedule: Option<Schedule>,
) -> Stage {
    let Some(result) = result else {
        return Stage {
            http: None,
            verdict: Verdict::NotRun,
            timeline: None,
            metrics: None,
            cleanup_verified: None,
        };
    };
    let cleanup_verified = Some(result.cleanup_verified);
    let unavailable = |verdict| Stage {
        http: None,
        verdict,
        timeline: None,
        metrics: None,
        cleanup_verified,
    };
    if !result.cleanup_verified || result.error.is_some() {
        return unavailable(Verdict::Inconclusive);
    }
    match result.outcome {
        Outcome::TimedOut => return unavailable(Verdict::TimedOut),
        Outcome::Cancelled => return unavailable(Verdict::Cancelled),
        Outcome::Passed | Outcome::Failed => {}
        Outcome::Rejected => return unavailable(Verdict::Inconclusive),
    }
    if result.stdout.len() > 16 * 1024 || result.truncated || !result.stderr.is_empty() {
        return unavailable(Verdict::Inconclusive);
    }
    if schedule.is_some() && (result.outcome != Outcome::Passed || result.exit_code != Some(0)) {
        return unavailable(Verdict::Inconclusive);
    }
    let Ok(timeline) = serde_json::from_str::<Timeline>(&result.stdout) else {
        return unavailable(Verdict::Inconclusive);
    };
    if !valid(&timeline, fixture, schedule) {
        return unavailable(Verdict::Inconclusive);
    }
    let activated = schedule.is_none_or(|plan| {
        timeline
            .faults
            .iter()
            .filter(|event| event.state == Activation::Activated)
            .map(|event| event.request)
            .eq(plan.requests.iter().copied())
    });
    let verdict = if !activated {
        Verdict::Inconclusive
    } else if timeline.application.contains(&Availability::Failed) {
        Verdict::Failed
    } else if timeline.application.contains(&Availability::Degraded) {
        Verdict::Degraded
    } else if result.outcome == Outcome::Passed && result.exit_code == Some(0) {
        Verdict::Resilient
    } else {
        Verdict::Inconclusive
    };
    let metrics = timeline_metrics(&timeline);
    Stage {
        http: None,
        verdict,
        timeline: Some(timeline),
        metrics: Some(metrics),
        cleanup_verified,
    }
}

pub(crate) fn timeline_metrics(timeline: &Timeline) -> Metrics {
    let successful = timeline
        .requests
        .iter()
        .filter(|request| request.kind == RequestKind::Ok)
        .count();
    Metrics {
        attempted: timeline.requests.len(),
        successful,
        failures: timeline.requests.len() - successful,
        retries: timeline
            .requests
            .iter()
            .filter(|request| request.attempt == 2)
            .count(),
        total_request_ms: timeline
            .requests
            .iter()
            .map(|request| u64::from(request.duration_ms))
            .sum(),
    }
}

pub(crate) fn valid(timeline: &Timeline, fixture: Fixture, schedule: Option<Schedule>) -> bool {
    if timeline.application.len() != usize::from(REQUESTS)
        || timeline.requests.len() > 10
        || timeline.faults.len() > 10
        || timeline.faults.len() > timeline.requests.len()
        || timeline.restorations.len() > 1
    {
        return false;
    }
    let mut observations = timeline.requests.iter().peekable();
    for (offset, actual) in timeline.application.iter().enumerate() {
        let index = offset as u8 + 1;
        let Some(first) = observations
            .next()
            .filter(|row| row.index == index && row.attempt == 1)
        else {
            return false;
        };
        let mut last = first;
        if observations.peek().is_some_and(|row| row.index == index) {
            if first.kind == RequestKind::Ok || fixture != Fixture::Defensive {
                return false;
            }
            let Some(retry) = observations.next().filter(|row| row.attempt == 2) else {
                return false;
            };
            last = retry;
        }
        let expected = if last.kind == RequestKind::Ok {
            Availability::Available
        } else if fixture == Fixture::Defensive {
            Availability::Degraded
        } else {
            Availability::Failed
        };
        if *actual != expected {
            return false;
        }
    }
    observations.next().is_none()
        && timeline.requests.iter().all(|row| {
            row.duration_ms <= 1_000
                && match row.kind {
                    RequestKind::Ok => row.status == Some(200),
                    RequestKind::Status => row.status == Some(503),
                    RequestKind::Invalid => row.status == Some(200),
                    RequestKind::Timeout | RequestKind::Interrupted => row.status.is_none(),
                }
        })
        && timeline.faults.iter().enumerate().all(|(index, event)| {
            let scheduled = schedule.is_some_and(|plan| plan.requests.contains(&event.request));
            usize::from(event.request) == index + 1
                && (scheduled || event.state == Activation::Skipped)
                && event.lifecycle
                    == if event.state == Activation::Activated {
                        schedule.and_then(|plan| match plan.fault {
                            Fault::TerminateService => Some(Lifecycle::Terminated),
                            Fault::DependencyUnavailable => Some(Lifecycle::Stopped),
                            _ => None,
                        })
                    } else {
                        None
                    }
        })
        && timeline.restorations.iter().all(|item| {
            (1..REQUESTS).contains(&item.after_request)
                && item.duration_ms <= 3_300
                && timeline.faults.iter().any(|row| row.lifecycle.is_some())
        })
}

fn recovery(timeline: &Timeline) -> Recovery {
    if let Some(restoration) = timeline.restorations.first() {
        let next = usize::from(restoration.after_request);
        return if timeline.application.get(next) == Some(&Availability::Available) {
            Recovery::HavocRestoration
        } else {
            Recovery::Unverified
        };
    }
    let mut loss = false;
    for state in &timeline.application {
        if *state == Availability::Available && loss {
            return Recovery::ObservedAfterFault;
        }
        loss |= *state != Availability::Available;
    }
    if loss {
        Recovery::Unverified
    } else {
        Recovery::NoLossObserved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_evidence_does_not_establish_behaviour_or_metrics() {
        let empty = FixtureResult {
            outcome: Outcome::Passed,
            exit_code: Some(0),
            stdout: "{\"credential\":\"discard\"}".into(),
            stderr: String::new(),
            truncated: false,
            cleanup_verified: true,
            error: None,
        };
        let report = stage(
            Some(&empty),
            Fixture::Defensive,
            Some(Fault::Latency.schedule()),
        );
        assert_eq!(report.verdict, Verdict::Inconclusive);
        assert!(report.metrics.is_none());
        assert!(!serde_json::to_string(&report).unwrap().contains("discard"));
    }

    #[test]
    fn missing_activation_keeps_complete_observations_inconclusive() {
        let timeline = Timeline {
            requests: (1..=REQUESTS)
                .map(|index| RequestObservation {
                    index,
                    attempt: 1,
                    status: Some(200),
                    kind: RequestKind::Ok,
                    duration_ms: 4,
                })
                .collect(),
            faults: (1..=REQUESTS)
                .map(|request| FaultObservation {
                    request,
                    state: Activation::Skipped,
                    lifecycle: None,
                })
                .collect(),
            application: vec![Availability::Available; usize::from(REQUESTS)],
            restorations: vec![],
        };
        let result = FixtureResult {
            outcome: Outcome::Passed,
            exit_code: Some(0),
            stdout: serde_json::to_string(&timeline).unwrap(),
            stderr: String::new(),
            truncated: false,
            cleanup_verified: true,
            error: None,
        };
        let report = stage(
            Some(&result),
            Fixture::Defensive,
            Some(Fault::Latency.schedule()),
        );
        assert_eq!(report.verdict, Verdict::Inconclusive);
        let metrics = report.metrics.unwrap();
        assert_eq!(metrics.successful, 5);
        assert_eq!(metrics.attempted, 5);
        assert_eq!(metrics.retries, 0);
        assert_eq!(metrics.total_request_ms, 20);
        assert!(baseline_passed(&result, Fixture::Defensive));
    }

    #[test]
    fn recovery_attribution_distinguishes_managed_restoration() {
        let mut timeline = Timeline {
            requests: vec![],
            faults: vec![],
            restorations: vec![],
            application: vec![
                Availability::Available,
                Availability::Failed,
                Availability::Available,
            ],
        };
        assert_eq!(recovery(&timeline), Recovery::ObservedAfterFault);
        timeline.restorations.push(Restoration {
            after_request: 2,
            duration_ms: 5,
        });
        assert_eq!(recovery(&timeline), Recovery::HavocRestoration);
    }
}
