//! Imported HTTP evidence. Only the supervisor's bounded structured channel is decoded.
use super::*;
use crate::runtime::Application;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Complete,
    StartupExit,
    ReadinessTimeout,
    Isolation,
    ApplicationExit,
    Infrastructure,
    MissingDependency,
    BaselineFailure,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub index: u8,
    pub kind: RequestKind,
    pub status: Option<u16>,
    pub started_ms: u32,
    pub duration_ms: u32,
    pub alive: bool,
    pub dependency: bool,
    pub activation_ms: Option<u32>,
    pub removed_ms: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Http {
    pub reason: Reason,
    pub ready_ms: Option<u32>,
    pub rows: Vec<Observation>,
}

impl Http {
    pub(crate) fn evaluate(
        &self,
        app: &Application,
        schedule: Option<Schedule>,
    ) -> Option<(Verdict, Metrics)> {
        let c = &app.config;
        if !app.valid()
            || self.reason != Reason::Complete
            || self.rows.len() != usize::from(c.count)
            || self.ready_ms? > 15000
        {
            return None;
        }
        let mut previous = self.ready_ms?;
        let mut success = 0;
        let mut total = 0u64;
        for (i, r) in self.rows.iter().enumerate() {
            let scheduled = schedule.is_some_and(|s| s.requests.contains(&r.index));
            if usize::from(r.index) != i + 1 || !r.alive || !r.dependency || r.duration_ms > 15000 {
                return None;
            }
            if r.started_ms < previous || r.started_ms.checked_add(r.duration_ms)? > 15000 {
                return None;
            }
            previous = r.started_ms + r.duration_ms;
            match (r.activation_ms, r.removed_ms, scheduled) {
                (Some(a), Some(b), true)
                    if a >= r.started_ms
                        && a <= b
                        && b <= 15000
                        && b - a >= u32::from(schedule?.delay_ms).saturating_sub(2) =>
                {
                    previous = previous.max(b)
                }
                (None, None, false) => (),
                _ => return None,
            }
            match r.kind {
                RequestKind::Ok if r.status == Some(c.expected_status) => success += 1,
                RequestKind::Invalid if r.status.is_some_and(|s| (100..600).contains(&s)) => (),
                RequestKind::Status
                    if r.status
                        .is_some_and(|s| s != c.expected_status && (100..600).contains(&s)) =>
                {
                    ()
                }
                RequestKind::Interrupted | RequestKind::Timeout if r.status.is_none() => (),
                _ => return None,
            }
            total += u64::from(r.duration_ms);
        }
        if total > 15000 || self.rows.first()?.kind != RequestKind::Ok {
            return None;
        }
        let attempted = self.rows.len();
        let verdict = if success == attempted {
            Verdict::Resilient
        } else if schedule.is_none() {
            return None;
        } else if self.rows.last()?.kind == RequestKind::Ok {
            Verdict::Degraded
        } else {
            Verdict::Failed
        };
        Some((
            verdict,
            Metrics {
                attempted,
                successful: success,
                failures: attempted - success,
                retries: 0,
                total_request_ms: total,
            },
        ))
    }
}

pub(crate) fn observed(
    result: Option<&FixtureResult>,
    fixture: Fixture,
    schedule: Option<Schedule>,
    app: Option<&Application>,
) -> Stage {
    let Some(app) = app else {
        return stage(result, fixture, schedule);
    };
    let Some(r) = result else {
        return stage(None, fixture, schedule);
    };
    let mut s = Stage {
        http: None,
        timeline: None,
        metrics: None,
        cleanup_verified: Some(r.cleanup_verified),
        verdict: match r.outcome {
            Outcome::TimedOut => Verdict::TimedOut,
            Outcome::Cancelled => Verdict::Cancelled,
            _ => Verdict::Inconclusive,
        },
    };
    if !r.cleanup_verified
        || r.error.is_some()
        || r.outcome != Outcome::Passed
        || r.exit_code != Some(0)
        || r.truncated
        || !r.stderr.is_empty()
        || r.stdout.len() > 8192
    {
        return s;
    }
    let Ok(http) = serde_json::from_str::<Http>(&r.stdout) else {
        return s;
    };
    if http.rows.len() > usize::from(app.config.count) {
        return s;
    }
    if let Some((verdict, metrics)) = http.evaluate(app, schedule) {
        s.verdict = verdict;
        s.metrics = Some(metrics);
    } else if schedule.is_none()
        && http.reason == Reason::BaselineFailure
        && http.rows.last().is_some_and(|r| r.kind != RequestKind::Ok)
    {
        s.verdict = Verdict::Failed;
    }
    s.http = Some(http);
    s
}
