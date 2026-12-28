use super::*;
use crate::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    project::ProjectRoot,
    registry::Registry,
    runtime_results::{Recovery, Report, Verdict},
};
use tokio::sync::watch;

async fn run(fault: Fault, path: &str, node: bool) -> Report {
    let temp = super::docker_tests::support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let source = tempfile::tempdir().unwrap();
    let (entry, script) = if node {
        (
            "server.mjs",
            include_str!("../../../fixtures/compatibility/server.mjs"),
        )
    } else {
        (
            "server.py",
            include_str!("../../../fixtures/compatibility/server.py"),
        )
    };
    let script = match path {
        "/deadline" => script.replace(
            "if self.path == \"/sticky\"",
            "if not healthy: import time; time.sleep(0.45)\n        if self.path == \"/sticky\"",
        ),
        "/wait" => format!("import time; time.sleep(1)\n{script}"),
        "/slow" | "/restore" => script.replace(
            "client = http",
            "import time; time.sleep(0.25)\n        client = http",
        ),
        _ => script.to_owned(),
    };
    std::fs::write(source.path().join(entry), &script).unwrap();
    let root = ProjectRoot::open(source.path()).unwrap();
    let mut config = super::docker_tests::configuration(&root, entry);
    config.path = path.into();
    if path == "/deadline" {
        config.request_ms = 300;
    }
    if node {
        config.method = Method::POST
    }
    let plan =
        Coordinator::prepare_application(&registry, &root, config, fault, None, None).unwrap();
    let approvals = RuntimeAuthorizations::default();
    approvals.record_native_approval(plan.plan()).unwrap();
    let coordinator = Coordinator::default();
    let run = coordinator.admit_runtime(&approvals, &plan).unwrap();
    let (_keep, cancel) = watch::channel(false);
    let (tx, mut phases) = watch::channel(RuntimeProgress::PreparingResources);
    let report = {
        let operation = run.execute(&docker, &registry, plan, cancel, tx);
        tokio::pin!(operation);
        let stop = match path {
            "/cancel" => Some(RuntimeProgress::ApplyingFault),
            "/restore" => Some(RuntimeProgress::ObservingRecovery),
            "/slow" => Some(RuntimeProgress::Baseline),
            "/wait" => Some(RuntimeProgress::WaitingForReadiness),
            _ => None,
        };
        if let Some(stop) = stop {
            tokio::select! {
                result=&mut operation=>panic!("ended before cancellation {result:?}"),
                phase=phases.wait_for(|s|*s==stop)=>{phase.unwrap();_keep.send_replace(true);}
            }
        }
        operation.await.unwrap()
    };
    println!("node={node} {path} {report:?}");
    assert!(report.cleanup_verified && registry.pending().unwrap().is_empty());
    drop(docker);
    drop(registry);
    let registry = Registry::open(temp.path()).unwrap();
    let detail = registry.experiment_detail(report.id).unwrap().unwrap();
    assert_eq!(detail.project_id, root.project_id());
    let findings = registry
        .investigation_report(report.id)
        .unwrap()
        .unwrap()
        .findings;
    println!(
        "findings {:?}",
        findings.iter().map(|f| f.rule).collect::<Vec<_>>()
    );
    if matches!(
        report.fault.verdict,
        Verdict::Resilient | Verdict::Degraded | Verdict::Failed
    ) {
        use crate::intelligence::Rule;
        assert!(findings.iter().any(|f| f.rule
            == match report.fault.verdict {
                Verdict::Resilient => Rule::RuntimeResilient,
                Verdict::Degraded => Rule::RuntimeDegraded,
                _ => Rule::RuntimeFailed,
            }));
    }
    assert_eq!(
        std::fs::read_to_string(source.path().join(entry)).unwrap(),
        script
    );
    report
}
#[tokio::test]
#[ignore = "real isolated HTTP campaigns"]
async fn imported_http_fault_matrix() {
    for fault in Fault::ALL {
        for node in [false, true] {
            let result = run(fault, if node { "/resilient" } else { "/fragile" }, node).await;
            assert_eq!(result.baseline.verdict, Verdict::Resilient);
            assert_eq!(
                result.fault.verdict,
                if node {
                    Verdict::Resilient
                } else {
                    Verdict::Degraded
                }
            );
            assert_eq!(
                result.recovery,
                if node {
                    Recovery::NoLossObserved
                } else {
                    Recovery::ObservedAfterFault
                }
            );
        }
    }
}

#[tokio::test]
#[ignore = "real baseline gating and recovery"]
async fn imported_http_adverse() {
    for path in ["/fail", "/missing"] {
        let r = run(Fault::UnavailableResponse, path, false).await;
        assert_ne!(r.baseline.verdict, Verdict::Resilient);
        assert_eq!(r.fault.verdict, Verdict::NotRun);
    }
    let r = run(Fault::UnavailableResponse, "/sticky", false).await;
    assert_eq!(r.fault.verdict, Verdict::Failed);
    assert_eq!(r.recovery, Recovery::Unverified);
    let r = run(Fault::UnavailableResponse, "/exit", false).await;
    assert_eq!(r.fault.verdict, Verdict::Inconclusive);
    assert_eq!(
        r.fault.http.unwrap().reason,
        crate::runtime_results::http::Reason::ApplicationExit
    );
}

#[tokio::test]
#[ignore = "cancel real application at the fault proxy"]
async fn imported_http_cancel() {
    let r = run(Fault::Latency, "/cancel", false).await;
    assert_eq!(r.baseline.verdict, Verdict::Resilient);
    assert_eq!(r.fault.verdict, Verdict::Cancelled);
    assert_eq!(r.recovery, Recovery::Unverified);
}

#[tokio::test]
#[ignore = "real cancellation at imported campaign boundaries"]
async fn imported_http_cancel_phases() {
    for path in ["/wait", "/slow", "/restore"] {
        let report = run(Fault::Latency, path, false).await;
        if path == "/restore" {
            assert_eq!(report.fault.verdict, Verdict::Cancelled);
        } else {
            assert_eq!(report.baseline.verdict, Verdict::Cancelled);
            assert_eq!(report.fault.verdict, Verdict::NotRun);
        }
        assert_eq!(report.recovery, Recovery::Unverified);
    }
}

#[tokio::test]
#[ignore = "real workload timeout with a healthy baseline"]
async fn imported_http_request_deadline() {
    let report = run(Fault::UnavailableResponse, "/deadline", false).await;
    assert_eq!(report.baseline.verdict, Verdict::Resilient);
    let row = &report.fault.http.as_ref().unwrap().rows[1];
    assert_eq!(row.kind, crate::runtime_results::RequestKind::Timeout);
    assert!(row.activation_ms.is_some() && row.removed_ms.is_some());
    assert_eq!(report.recovery, Recovery::ObservedAfterFault);
}
