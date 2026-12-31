#![cfg(windows)]

mod support;

use havoc_core::{
    experiment::coordinator::{AdmissionError, Coordinator},
    isolation::Docker,
    registry::{Registry, Stage},
    runtime::{self, Fault, Fixture, PreparedRuntime, RuntimeAuthorizations, RuntimeProgress},
    runtime_results::{Recovery, Report, RequestKind, Verdict},
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn real_runtime_faults_activate_and_clean_up() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    docker.status().await.unwrap();
    let original = std::path::Path::new("src/runtime_fixture.py");
    let before = std::fs::read(original).unwrap();
    let coordinator = Coordinator::default();
    for fault in Fault::ALL {
        let prepared = Coordinator::prepare_runtime(&registry, Fixture::Defensive, fault).unwrap();
        let authorizations = RuntimeAuthorizations::default();
        assert!(matches!(
            coordinator.admit_runtime(&authorizations, &prepared),
            Err(AdmissionError::Rejected(_))
        ));
        authorizations
            .record_native_approval(prepared.plan())
            .unwrap();
        let run = coordinator
            .admit_runtime(&authorizations, &prepared)
            .unwrap();
        assert!(matches!(
            coordinator.admit_runtime(&authorizations, &prepared),
            Err(AdmissionError::Busy)
        ));
        let (_cancel, receiver) = watch::channel(false);
        let (progress, _) = watch::channel(RuntimeProgress::Baseline);
        let report = run
            .execute(&docker, &registry, prepared, receiver, progress)
            .await
            .unwrap();
        if !report.cleanup_verified {
            panic!("{fault:?}: cleanup could not be verified; durable recovery records retained");
        }
        let timeline = report.fault.timeline.as_ref().unwrap_or_else(|| {
            panic!(
                "{fault:?} produced no fault timeline. Baseline {:?}, fault {:?}",
                report.baseline, report.fault
            )
        });
        let payload = serde_json::to_value(timeline).unwrap();
        let applied: Vec<_> = payload["faults"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["state"] == "activated")
            .map(|event| event["request"].as_u64().unwrap() as u8)
            .collect();
        assert_eq!(applied, fault.schedule().requests, "{fault:?}");
        assert_eq!(report.baseline.verdict, Verdict::Resilient);
        let metrics = report.baseline.metrics.unwrap();
        assert_eq!((metrics.successful, metrics.attempted), (5, 5));
        assert!(
            matches!(report.fault.verdict, Verdict::Resilient | Verdict::Degraded),
            "{report:?}"
        );
        let fault_metrics = report.fault.metrics.unwrap();
        assert!(fault_metrics.retries >= 1);
        println!(
            "{fault:?}: baseline {metrics:?}, fault {fault_metrics:?}, {:?}, {:?}",
            report.fault.verdict, report.recovery
        );
        let observed = &report.fault.timeline.as_ref().unwrap().requests;
        assert!(
            match fault {
                Fault::Latency => observed
                    .iter()
                    .any(|request| request.kind == RequestKind::Timeout),
                Fault::InterruptedConnection => observed
                    .iter()
                    .any(|request| request.kind == RequestKind::Interrupted),
                Fault::MalformedBody => observed
                    .iter()
                    .any(|request| request.kind == RequestKind::Invalid
                        && request.status == Some(200)),
                _ => observed
                    .iter()
                    .any(|request| request.kind == RequestKind::Status
                        && request.status == Some(503)),
            },
            "{report:?}"
        );
        if fault.schedule().restore_service {
            assert_eq!(report.recovery, Recovery::HavocRestoration);
        }
        let entry = registry.experiment_detail(report.id).unwrap().unwrap();
        assert!(entry.conclusion.is_some());
        assert_eq!(entry.unresolved_resources, 0);
        let detail =
            serde_json::to_value(registry.experiment_evidence(report.id).unwrap().unwrap())
                .unwrap();
        assert_eq!(detail["observations"].as_array().unwrap().len(), 2);
        assert_eq!(
            detail["observations"][1]["evidence"]["approvedFault"]["fault"],
            fault.key()
        );
        let investigation = registry.investigation_report(report.id).unwrap().unwrap();
        let expected = match report.fault.verdict {
            Verdict::Resilient => havoc_core::intelligence::Rule::RuntimeResilient,
            Verdict::Degraded => havoc_core::intelligence::Rule::RuntimeDegraded,
            _ => panic!("Unexpected defensive scenario verdict"),
        };
        assert!(
            investigation
                .findings
                .iter()
                .any(|item| item.rule == expected)
        );
        assert!(
            investigation
                .findings
                .iter()
                .any(|item| item.rule == havoc_core::intelligence::Rule::RuntimeRetry)
        );
        if fault.schedule().restore_service {
            assert!(
                investigation
                    .findings
                    .iter()
                    .any(|item| item.rule == havoc_core::intelligence::Rule::HavocRestoration)
            );
        }
        for finding in investigation.findings {
            println!("{}: {}", finding.title, finding.observed);
        }
        assert!(registry.pending().unwrap().is_empty());
    }
    assert_eq!(std::fs::read(original).unwrap(), before);
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn fragile_application_fails_then_recovers_after_havoc_restoration() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let plan =
        Coordinator::prepare_runtime(&registry, Fixture::Fragile, Fault::TerminateService).unwrap();
    let approvals = RuntimeAuthorizations::default();
    approvals.record_native_approval(plan.plan()).unwrap();
    let coordinator = Coordinator::default();
    let run = coordinator.admit_runtime(&approvals, &plan).unwrap();
    assert!(approvals.consume(plan.plan()).is_err());
    let (_cancel, receiver) = watch::channel(false);
    let (progress, _) = watch::channel(RuntimeProgress::Baseline);
    let report = run
        .execute(&docker, &registry, plan, receiver, progress)
        .await
        .unwrap();
    eprintln!(
        "Termination experiment {report:?}, pending records: {}",
        registry.pending().unwrap().len()
    );
    assert_eq!(report.fault.verdict, Verdict::Failed, "{report:?}");
    assert_eq!(report.recovery, Recovery::HavocRestoration);
    let metrics = report.fault.metrics.unwrap();
    assert_eq!(
        (metrics.successful, metrics.attempted, metrics.retries),
        (4, 5, 0)
    );
    assert!(report.cleanup_verified && registry.pending().unwrap().is_empty());
    let investigation = registry.investigation_report(report.id).unwrap().unwrap();
    assert!(
        investigation
            .findings
            .iter()
            .any(|item| item.rule == havoc_core::intelligence::Rule::RuntimeFailed)
    );
    assert!(
        investigation
            .findings
            .iter()
            .any(|item| item.rule == havoc_core::intelligence::Rule::HavocRestoration)
    );
    assert!(
        !investigation
            .findings
            .iter()
            .any(|item| item.rule == havoc_core::intelligence::Rule::RuntimeRetry)
    );
    for finding in investigation.findings {
        println!("{}: {}", finding.title, finding.observed);
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn fragile_malformed_response_finding_reports_only_the_observed_failure() {
    use havoc_core::intelligence::Rule;
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let plan =
        Coordinator::prepare_runtime(&registry, Fixture::Fragile, Fault::MalformedBody).unwrap();
    let approvals = RuntimeAuthorizations::default();
    approvals.record_native_approval(plan.plan()).unwrap();
    let run = Coordinator::default()
        .admit_runtime(&approvals, &plan)
        .unwrap();
    let (_cancel, receiver) = watch::channel(false);
    let (progress, _) = watch::channel(RuntimeProgress::Baseline);
    let result = run
        .execute(&docker, &registry, plan, receiver, progress)
        .await
        .unwrap();
    eprintln!(
        "Malformed response experiment {result:?}, pending records: {}",
        registry.pending().unwrap().len()
    );
    let record = registry.investigation_report(result.id).unwrap().unwrap();
    let failure = record
        .findings
        .iter()
        .find(|item| item.rule == Rule::RuntimeFailed)
        .expect("missing RuntimeFailed finding for the recorded malformed response campaign");
    assert!(
        failure
            .observed
            .contains("Malformed response activated at requests [2]")
    );
    assert!(failure.location.is_none());
    assert!(failure.guidance.investigate.contains("response validation"));
    assert!(
        !record
            .findings
            .iter()
            .any(|item| item.rule == Rule::HavocRestoration)
    );
    assert!(registry.pending().unwrap().is_empty());
    println!("{}: {}", failure.title, failure.observed);
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn cancellation_and_interruption_reconcile_owned_resources() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let approval = RuntimeAuthorizations::default();
    let coordinator = Coordinator::default();
    for interrupt in [false, true] {
        let plan =
            Coordinator::prepare_runtime(&registry, Fixture::Defensive, Fault::Latency).unwrap();
        approval.record_native_approval(plan.plan()).unwrap();
        let id = plan.plan().id();
        let admitted = coordinator.admit_runtime(&approval, &plan).unwrap();
        let (cancel, receiver) = watch::channel(false);
        let (progress, _) = watch::channel(RuntimeProgress::Baseline);
        {
            let run = admitted.execute(&docker, &registry, plan, receiver, progress);
            tokio::pin!(run);
            tokio::select! {
                _ = &mut run => panic!("experiment finished before the lifecycle check"),
                () = async {
                    tokio::time::timeout(std::time::Duration::from_secs(15), async {
                        while !registry.pending().unwrap().iter().any(|record| record.stage == Stage::Running) {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                    }).await.unwrap();
                } => {}
            }
            if !interrupt {
                cancel.send_replace(true);
                let report = run.await.unwrap();
                assert_eq!(report.baseline.verdict, Verdict::Cancelled);
                assert_eq!(report.fault.verdict, Verdict::NotRun);
                assert!(report.cleanup_verified);
            }
        }
        if interrupt {
            let pending = registry.pending().unwrap();
            assert!(pending.iter().any(|row| row.container_id.is_some()));
            drop(docker);
            drop(registry);
            let registry = Registry::open(temp.path()).unwrap();
            let entry = registry.experiment_detail(id).unwrap().unwrap();
            assert!(entry.interrupted && entry.conclusion.is_none());
            assert!(entry.unresolved_resources > 0);
            assert!(coordinator.reconcile(&registry).await.unwrap().is_empty());
            assert!(coordinator.reconcile(&registry).await.unwrap().is_empty());
            let entry = registry.experiment_detail(id).unwrap().unwrap();
            assert!(entry.interrupted && entry.conclusion.is_none());
            assert_eq!(entry.unresolved_resources, 0);
            let history =
                serde_json::to_value(registry.experiment_evidence(id).unwrap().unwrap()).unwrap();
            let transitions = history["transitions"].as_array().unwrap();
            assert_eq!(
                transitions.last().unwrap()["lifecycle"]["outcome"],
                "interrupted"
            );
            assert_eq!(
                transitions.last().unwrap()["lifecycle"]["cleanup"],
                "verified"
            );
            assert!(registry.pending().unwrap().is_empty());
            return;
        }
        assert!(registry.pending().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn cancellation_before_or_between_stages_never_starts_unapproved_work() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let approvals = RuntimeAuthorizations::default();
    for before_start in [true, false] {
        let plan = PreparedRuntime::prepare(&registry, Fixture::Defensive, Fault::Latency).unwrap();
        approvals.record_native_approval(plan.plan()).unwrap();
        let permit = approvals.consume(plan.plan()).unwrap();
        let (cancel, requests) = watch::channel(before_start);
        let (progress, mut reading) = watch::channel(RuntimeProgress::Baseline);
        let (result, ()) = tokio::join!(
            runtime::execute(&docker, &registry, plan, permit, requests, progress),
            async {
                if !before_start {
                    let reached = reading
                        .wait_for(|stage| *stage == RuntimeProgress::Fault)
                        .await;
                    assert!(reached.is_ok(), "baseline did not reach the fault stage");
                    cancel.send_replace(true);
                }
            }
        );
        let report = Report::classify(result.unwrap());
        if before_start {
            assert_eq!(report.baseline.verdict, Verdict::Cancelled);
            assert_eq!(report.fault.verdict, Verdict::NotRun);
        } else {
            assert_eq!(report.baseline.verdict, Verdict::Resilient);
            assert_eq!(report.fault.verdict, Verdict::Cancelled);
        }
        assert!(report.cleanup_verified && registry.pending().unwrap().is_empty());
    }
}

#[test]
fn failed_cleanup_retains_test_registry_and_blocks_reuse() {
    // The outer directory only contains this simulated intent. No create was sent.
    let outer = tempfile::tempdir().unwrap();
    let store = support::TestStore::from_temp(tempfile::tempdir_in(outer.path()).unwrap());
    let path = store.path().to_owned();
    let registry = Registry::open(&path).unwrap();
    let record = registry.reserve().unwrap();
    registry.prepared(record.id).unwrap();
    registry.creating(record.id).unwrap();
    assert!(registry.cleanup_prepared(record.id).is_err());
    drop(registry);
    drop(store);

    let reopened = Registry::open(&path).unwrap();
    assert_eq!(
        reopened.get(record.id).unwrap().stage,
        Stage::RecoveryRequired
    );
    assert!(reopened.reserve().is_err());
}
