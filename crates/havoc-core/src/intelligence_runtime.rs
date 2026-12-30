use super::{Category, Evidence, Rule, Signal};
use crate::{
    experiment::{
        Completeness, Selection,
        observations::{Detail, StageEvidence},
    },
    runtime::{Fault, Fixture, Schedule},
    runtime_results::{
        Activation, Availability, Recovery, Stage, Timeline, Verdict, timeline_metrics, valid,
    },
};

fn application_signals(
    detail: &Detail,
    app: &crate::runtime::Application,
    fault: Fault,
) -> Vec<Signal> {
    let mut refs = Vec::new();
    if detail.entry.project_id.as_ref() != Some(&app.config.project_id) {
        return unverified(refs);
    }
    let schedule = fault.schedule();
    let mut stages = Vec::new();
    for index in [0, 1] {
        let Some(row) = detail.observations.iter().find(|r| r.stage == index) else {
            return unverified(refs);
        };
        refs.push(Evidence::Stage(index));
        let StageEvidence::RuntimeFault {
            observation,
            approved_fault,
            restoration,
            completeness,
        } = &row.evidence
        else {
            return unverified(refs);
        };
        let Some(http) = &observation.http else {
            return unverified(refs);
        };
        if index == 0
            && observation.verdict == Verdict::Failed
            && http.reason == crate::runtime_results::http::Reason::BaselineFailure
        {
            return vec![Signal::new(
                Rule::FailedBaseline,
                Category::BaselineFailure,
                Completeness::Partial,
                refs,
                "Application baseline failed",
                "A healthy workload was not established.",
                "Check the expected status and synthetic response before interpreting faults.",
            )];
        }
        if *completeness != Completeness::Complete
            || observation.cleanup_verified != Some(true)
            || observation.timeline.is_some()
            || (index == 0
                && (approved_fault.is_some()
                    || observation.verdict != Verdict::Resilient
                    || *restoration != Recovery::Unverified))
            || (index == 1
                && (observation.recovery() != *restoration
                    || !approved_fault.as_ref().is_some_and(|a| {
                        a.fault == fault
                            && a.requests == schedule.requests
                            && a.delay_ms == schedule.delay_ms
                            && a.restore_service == schedule.restore_service
                    })))
        {
            return unverified(refs);
        }
        let Some((v, m)) = http.evaluate(app, (index == 1).then_some(schedule)) else {
            return unverified(refs);
        };
        if observation.verdict != v || observation.metrics != Some(m) {
            return unverified(refs);
        }
        stages.push((v, m, http));
    }
    let (verdict, m, http) = stages[1];
    let (rule, category, title) = match verdict {
        Verdict::Resilient => (
            Rule::RuntimeResilient,
            Category::ObservedResilience,
            "Application met the approved HTTP expectations",
        ),
        Verdict::Degraded => (
            Rule::RuntimeDegraded,
            Category::ResilienceWeakness,
            "Application requests failed before an observed return to expected behaviour",
        ),
        _ => (
            Rule::RuntimeFailed,
            Category::ObservedApplicationFailure,
            "Expected application response absent at the end of the recovery window",
        ),
    };
    let delay = http
        .rows
        .iter()
        .filter(|r| r.activation_ms.is_some())
        .map(|r| r.duration_ms)
        .max()
        .unwrap_or_default();
    let mut signals = vec![Signal::new(
        rule,
        category,
        Completeness::Complete,
        refs.clone(),
        title,
        format!(
            "{} activated at {:?}. Baseline {}/{} successful. Campaign {}/{} successful. Longest affected request {} ms.",
            fault_name(fault),
            schedule.requests,
            stages[0].1.successful,
            stages[0].1.attempted,
            m.successful,
            m.attempted,
            delay
        ),
        "Compare the recorded status, timing and assertion outcomes. They do not identify a particular retry or fallback implementation.",
    )];
    if verdict == Verdict::Degraded {
        signals.push(Signal::new(
            Rule::ObservedRecovery,
            Category::RecoveryBehaviour,
            Completeness::Complete,
            refs,
            "Application response recovered within the workload",
            "A subsequent request met the expectation after fault removal.",
            "The observation is limited to the approved workload.",
        ));
    }
    signals
}

pub fn signals(detail: &Detail) -> Vec<Signal> {
    if let Selection::RuntimeFault {
        fixture: Fixture::Imported,
        fault,
        application: Some(app),
    } = detail.entry.plan.selection()
    {
        return application_signals(detail, &app, fault);
    }
    let Selection::RuntimeFault {
        fixture,
        fault,
        application: None,
    } = detail.entry.plan.selection()
    else {
        return Vec::new();
    };
    let baseline = detail.observations.iter().find(|row| row.stage == 0);
    let injected = detail.observations.iter().find(|row| row.stage == 1);
    let base = baseline.and_then(|row| match &row.evidence {
        StageEvidence::RuntimeFault {
            approved_fault: None,
            observation,
            completeness: Completeness::Complete,
            ..
        } if observation.verdict == Verdict::Resilient => checked(observation, fixture, None)
            .filter(|timeline| {
                timeline
                    .application
                    .iter()
                    .all(|state| *state == Availability::Available)
            }),
        _ => None,
    });
    let Some(base) = base else {
        let failed = baseline.is_some_and(|row| {
            matches!(
                &row.evidence,
                StageEvidence::RuntimeFault {
                    observation: Stage {
                        verdict: Verdict::Failed | Verdict::Degraded,
                        ..
                    },
                    ..
                }
            )
        });
        return vec![Signal::new(
            if failed {
                Rule::FailedBaseline
            } else {
                Rule::MissingBaseline
            },
            if failed {
                Category::BaselineFailure
            } else {
                Category::InsufficientEvidence
            },
            Completeness::Partial,
            baseline.into_iter().map(|_| Evidence::Stage(0)).collect(),
            "Comparable runtime baseline unavailable",
            "The recorded baseline did not establish expected behaviour for the full workload.",
            "A passing comparable baseline is required to interpret an injected fault.",
        )];
    };
    let references = if injected.is_some() {
        vec![Evidence::Stage(0), Evidence::Stage(1)]
    } else {
        vec![Evidence::Stage(0)]
    };
    let Some(StageEvidence::RuntimeFault {
        approved_fault: Some(approved),
        observation,
        restoration,
        ..
    }) = injected.map(|row| &row.evidence)
    else {
        return unverified(references);
    };
    let schedule = fault.schedule();
    if approved.fault != fault
        || approved.requests != schedule.requests
        || approved.delay_ms != schedule.delay_ms
        || approved.restore_service != schedule.restore_service
    {
        return unverified(references);
    }
    let Some(timeline) = checked(observation, fixture, Some(schedule)) else {
        return unverified(references);
    };
    if !timeline
        .faults
        .iter()
        .filter(|event| event.state == Activation::Activated)
        .map(|event| event.request)
        .eq(schedule.requests.iter().copied())
    {
        return unverified(references);
    }
    let expected = if timeline.application.contains(&Availability::Failed) {
        Verdict::Failed
    } else if timeline.application.contains(&Availability::Degraded) {
        Verdict::Degraded
    } else {
        Verdict::Resilient
    };
    if observation.verdict != expected {
        return unverified(references);
    }
    let (rule, category, title, interpretation) = match expected {
        Verdict::Resilient => (
            Rule::RuntimeResilient,
            Category::ObservedResilience,
            "Observed resilience under the recorded fault",
            "The fixture met its expected behaviour for the complete observed workload.",
        ),
        Verdict::Degraded => (
            Rule::RuntimeDegraded,
            Category::ResilienceWeakness,
            "Fixture behaviour degraded under the recorded fault",
            "The fixture remained operational with reduced behaviour during the observed workload.",
        ),
        _ => (
            Rule::RuntimeFailed,
            Category::ObservedApplicationFailure,
            "Fixture violated an expectation under the recorded fault",
            "At least one logical request failed the fixture expectation while exercising this fault.",
        ),
    };
    let before = timeline_metrics(base);
    let after = timeline_metrics(timeline);
    let timeouts = timeline
        .requests
        .iter()
        .filter(|row| row.kind == crate::runtime_results::RequestKind::Timeout)
        .count();
    let mut findings = vec![Signal::new(
        rule,
        category,
        Completeness::Complete,
        references.clone(),
        title,
        format!(
            "{} activated at requests {:?}. Baseline: {}/{} successful attempts. Fault period: {}/{} successful attempts across {} logical requests, with {} observed timeouts.",
            fault_name(fault),
            schedule.requests,
            before.successful,
            before.attempted,
            after.successful,
            after.attempted,
            timeline.application.len(),
            timeouts
        ),
        interpretation,
    )];
    if after.retries > 0 {
        findings.push(Signal::new(Rule::RuntimeRetry, Category::ObservedResilience, Completeness::Complete,
            references.clone(), "Retry attempts observed", format!("{} request attempts were recorded as retries.", after.retries),
            "The timeline directly records retry attempts. It does not establish a general retry policy."));
    }
    if observation.recovery() == *restoration {
        let recovery = match restoration {
            Recovery::HavocRestoration => Some((
                Rule::HavocRestoration,
                "Behaviour returned after HAVOC restored the dependency",
                "The timeline records HAVOC restoring the owned dependency before an available request.",
                "Restoration was driven by HAVOC.",
            )),
            Recovery::ObservedAfterFault => Some((
                Rule::ObservedRecovery,
                "Expected behaviour returned after the fault",
                "Availability followed an earlier interruption in the recorded timeline.",
                "The timeline does not establish what caused recovery.",
            )),
            _ => None,
        };
        if let Some((rule, title, observed, interpretation)) = recovery {
            findings.push(Signal::new(
                rule,
                Category::RecoveryBehaviour,
                Completeness::Complete,
                references,
                title,
                observed,
                interpretation,
            ));
        }
    }
    findings
}

fn checked(stage: &Stage, fixture: Fixture, schedule: Option<Schedule>) -> Option<&Timeline> {
    let timeline = stage.timeline.as_ref()?;
    (stage.cleanup_verified == Some(true)
        && valid(timeline, fixture, schedule)
        && stage.metrics == Some(timeline_metrics(timeline)))
    .then_some(timeline)
}

fn unverified(references: Vec<Evidence>) -> Vec<Signal> {
    vec![Signal::new(
        Rule::FaultUnverified,
        Category::InsufficientEvidence,
        Completeness::Partial,
        references,
        "Fault attribution unavailable",
        "The approved activation or an equivalent complete request timeline could not be verified.",
        "The available observations cannot support a resilience or failure conclusion for the fault.",
    )]
}

pub fn fault_name(fault: Fault) -> &'static str {
    match fault {
        Fault::Latency => "Fixed latency",
        Fault::UnavailableResponse => "HTTP 503",
        Fault::InterruptedConnection => "Connection interruption",
        Fault::MalformedBody => "Malformed response",
        Fault::DependencyUnavailable => "Temporary dependency unavailability",
        Fault::TerminateService => "Owned-service termination",
        Fault::Intermittent => "Intermittent HTTP failure",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_results::{RequestKind, RequestObservation};

    #[cfg(windows)]
    #[test]
    fn malformed_body_failure_requires_the_recorded_request_and_activation() {
        use crate::{
            experiment::{PlanRef, coordinator::Coordinator},
            registry::Registry,
            runtime_results::FaultObservation,
        };
        let store = tempfile::tempdir().unwrap();
        let registry = Registry::open(store.path()).unwrap();
        let fault = Fault::MalformedBody;
        let prepared = Coordinator::prepare_runtime(&registry, Fixture::Fragile, fault).unwrap();
        let identity = PlanRef::RuntimeFault(prepared.plan()).identity().unwrap();
        registry
            .begin_experiment(&identity, &prepared.resource_ids())
            .unwrap();
        for stage in [0, 1] {
            let mut timeline = Timeline {
                requests: (1..=crate::runtime::REQUESTS)
                    .map(|index| RequestObservation {
                        index,
                        attempt: 1,
                        status: Some(200),
                        kind: RequestKind::Ok,
                        duration_ms: 1,
                    })
                    .collect(),
                application: vec![Availability::Available; usize::from(crate::runtime::REQUESTS)],
                faults: Vec::new(),
                restorations: Vec::new(),
            };
            if stage == 1 {
                timeline.requests[1].kind = RequestKind::Invalid;
                timeline.application[1] = Availability::Failed;
                timeline.faults = (1..=crate::runtime::REQUESTS)
                    .map(|request| FaultObservation {
                        request,
                        state: if request == 2 {
                            Activation::Activated
                        } else {
                            Activation::Skipped
                        },
                        lifecycle: None,
                    })
                    .collect();
            }
            let observation = Stage {
                http: None,
                metrics: Some(timeline_metrics(&timeline)),
                timeline: Some(timeline),
                verdict: if stage == 1 {
                    Verdict::Failed
                } else {
                    Verdict::Resilient
                },
                cleanup_verified: Some(true),
            };
            registry
                .record_stage(
                    identity.id(),
                    stage,
                    &StageEvidence::runtime((stage == 1).then(|| fault.schedule()), observation),
                )
                .unwrap();
        }
        let mut detail = registry
            .experiment_evidence(identity.id())
            .unwrap()
            .unwrap();
        assert!(
            signals(&detail)
                .iter()
                .any(|s| s.rule == Rule::RuntimeFailed)
        );
        // Damage only the in-memory copy. The original registry evidence remains immutable.
        let StageEvidence::RuntimeFault { observation, .. } = &mut detail.observations[1].evidence
        else {
            panic!()
        };
        observation.timeline.as_mut().unwrap().faults.clear();
        assert!(
            signals(&detail)
                .iter()
                .all(|s| s.rule != Rule::RuntimeFailed)
        );
        assert!(
            signals(&detail)
                .iter()
                .any(|s| s.rule == Rule::FaultUnverified)
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_scheduled_but_unapplied_fault_cannot_support_a_behaviour_finding() {
        use crate::{
            experiment::{PlanRef, coordinator::Coordinator},
            registry::Registry,
        };
        let store = tempfile::tempdir().unwrap();
        let registry = Registry::open(store.path()).unwrap();
        let prepared =
            Coordinator::prepare_runtime(&registry, Fixture::Defensive, Fault::Latency).unwrap();
        let identity = PlanRef::RuntimeFault(prepared.plan()).identity().unwrap();
        registry
            .begin_experiment(&identity, &prepared.resource_ids())
            .unwrap();
        let stage = || {
            let timeline = Timeline {
                requests: (1..=crate::runtime::REQUESTS)
                    .map(|index| RequestObservation {
                        index,
                        attempt: 1,
                        status: Some(200),
                        kind: RequestKind::Ok,
                        duration_ms: 1,
                    })
                    .collect(),
                application: vec![Availability::Available; usize::from(crate::runtime::REQUESTS)],
                faults: Vec::new(),
                restorations: Vec::new(),
            };
            Stage {
                http: None,
                metrics: Some(timeline_metrics(&timeline)),
                timeline: Some(timeline),
                verdict: Verdict::Resilient,
                cleanup_verified: Some(true),
            }
        };
        registry
            .record_stage(identity.id(), 0, &StageEvidence::runtime(None, stage()))
            .unwrap();
        registry
            .record_stage(
                identity.id(),
                1,
                &StageEvidence::runtime(Some(Fault::Latency.schedule()), stage()),
            )
            .unwrap();
        let report = registry
            .investigation_report(identity.id())
            .unwrap()
            .unwrap();
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].rule, Rule::FaultUnverified);
        assert!(report.findings[0].location.is_none());
    }

    #[test]
    fn rejects_mismatched_metrics_and_partial_timelines_even_with_resilient_verdict() {
        let timeline = Timeline {
            requests: (1..=crate::runtime::REQUESTS)
                .map(|index| RequestObservation {
                    index,
                    attempt: 1,
                    status: Some(200),
                    kind: RequestKind::Ok,
                    duration_ms: 1,
                })
                .collect(),
            application: vec![Availability::Available; usize::from(crate::runtime::REQUESTS)],
            faults: Vec::new(),
            restorations: Vec::new(),
        };
        let mut stage = Stage {
            http: None,
            metrics: Some(timeline_metrics(&timeline)),
            timeline: Some(timeline),
            verdict: Verdict::Resilient,
            cleanup_verified: Some(true),
        };
        assert!(checked(&stage, Fixture::Defensive, None).is_some());
        stage.metrics.as_mut().unwrap().retries = 1;
        assert!(checked(&stage, Fixture::Defensive, None).is_none());
        stage.timeline.as_mut().unwrap().requests.pop();
        stage.metrics = stage.timeline.as_ref().map(timeline_metrics);
        assert!(checked(&stage, Fixture::Defensive, None).is_none());
    }
}
