#![cfg(windows)]

mod support;

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    mutation,
    mutation_results::Verdict,
    mutation_run::{BatchStop, MutationAuthorizations, Progress},
    project::ProjectRoot,
    registry::{Registry, Stage},
    unittest::Discovery,
};
use tokio::sync::watch;

const SUBJECT: &str =
    "def eligible(value):\n    return value >= 10\n\ndef bonus(value):\n    return value + 1\n";
const TESTS: &str = "import unittest\nfrom subject import eligible\n\nclass Tests(unittest.TestCase):\n    def test_boundary(self):\n        self.assertTrue(eligible(10))\n";

#[test]
fn unsafe_project_entries_cannot_be_prepared() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
    let project = ProjectRoot::open(source.path()).unwrap();
    let id = mutation::discover(&project).candidates.remove(0).id;
    std::fs::hard_link(
        source.path().join("subject.py"),
        source.path().join("linked.py"),
    )
    .unwrap();
    let store = support::TestStore::new();
    let registry = Registry::open(store.path()).unwrap();
    assert!(
        Coordinator::prepare_imported_mutation(&registry, &project, Discovery::ProjectRoot, &[id])
            .is_err()
    );
    assert!(registry.pending().unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn active_imported_cancellation_and_restart_keep_owned_resources_recoverable() {
    for interrupt in [false, true] {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
        std::fs::write(
            source.path().join("test_subject.py"),
            TESTS.replace(
                "self.assertTrue(eligible(10))",
                "import time\n        time.sleep(20)\n        self.assertTrue(eligible(10))",
            ),
        )
        .unwrap();
        let root = ProjectRoot::open(source.path()).unwrap();
        let selected = mutation::discover(&root).candidates.remove(0).id;
        let store = support::TestStore::new();
        let registry = Registry::open(store.path()).unwrap();
        let plan = Coordinator::prepare_imported_mutation(
            &registry,
            &root,
            Discovery::ProjectRoot,
            &[selected],
        )
        .unwrap();
        let id = plan.id();
        let auth = MutationAuthorizations::default();
        auth.record_native_approval(&plan).unwrap();
        let coordinator = Coordinator::default();
        let run = coordinator.admit_mutation(&auth, &plan).unwrap();
        let docker = Docker::open(&registry).unwrap();
        let (cancel, requests) = watch::channel(false);
        let (progress, _) = watch::channel(Progress::default());
        {
            let pending = run.execute(&docker, &registry, requests, progress);
            tokio::pin!(pending);
            tokio::select! {
                result = &mut pending => panic!("Workload terminated before cancellation: {result:?}"),
                () = async {
                    tokio::time::timeout(std::time::Duration::from_secs(18), async {
                        while !registry.pending().unwrap().iter().any(|row| row.stage == Stage::Running) {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                    }).await.unwrap();
                } => {}
            }
            if !interrupt {
                cancel.send_replace(true);
                let report = pending.await.unwrap();
                assert_eq!(report.baseline.verdict, Verdict::Cancelled);
                assert!(report.cleanup_verified);
            }
        }
        drop(docker);
        drop(registry);
        let registry = Registry::open(store.path()).unwrap();
        let blockers = coordinator.reconcile(&registry).await.unwrap();
        assert!(
            blockers.is_empty(),
            "restart reconciliation left blockers (interrupt={interrupt}): {blockers:?}"
        );
        let entry = registry.experiment_detail(id).unwrap().unwrap();
        assert!(root.project_id().is_some());
        assert_eq!(entry.project_id, root.project_id());
        assert_eq!(entry.interrupted, interrupt);
        assert_eq!(entry.unresolved_resources, 0);
        assert!(registry.pending().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn real_selected_projects_run_comparable_unittest_experiments() {
    for run in 0..3 {
        let source = tempfile::tempdir().unwrap();
        let tests = format!("print('application output is not protocol evidence')\n{TESTS}");
        std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
        std::fs::write(source.path().join("test_subject.py"), &tests).unwrap();
        let project = ProjectRoot::open(source.path()).unwrap();
        let ids = mutation::discover(&project)
            .candidates
            .into_iter()
            .map(|mutation| mutation.id)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        let store = support::TestStore::new();
        let registry = Registry::open(store.path()).unwrap();
        let plan = Coordinator::prepare_imported_mutation_tracked(
            &registry,
            &project,
            Discovery::ProjectRoot,
            &ids,
            if run == 0 {
                havoc_core::source::Scope::Project
            } else {
                havoc_core::source::Scope::File {
                    path: "subject.py".into(),
                }
            },
            havoc_core::safety::ResourceId::new(),
            None,
        )
        .unwrap();
        let authorization = MutationAuthorizations::default();
        let coordinator = Coordinator::default();
        assert!(coordinator.admit_mutation(&authorization, &plan).is_err());
        authorization.record_native_approval(&plan).unwrap();
        let approved = coordinator.admit_mutation(&authorization, &plan).unwrap();
        let docker = Docker::open(&registry).unwrap();
        let (_cancel, requests) = watch::channel(false);
        let (progress, _) = watch::channel(Progress::default());
        let report = approved
            .execute(&docker, &registry, requests, progress)
            .await
            .unwrap();
        assert_eq!(report.baseline.verdict, Verdict::Passed, "{report:?}");
        assert_eq!(
            report.mutants[0].observation.verdict,
            Verdict::Killed,
            "{report:?}"
        );
        assert_eq!(
            report.mutants[1].observation.verdict,
            Verdict::Survived,
            "{report:?}"
        );
        assert!(report.cleanup_verified);
        assert!(registry.pending().unwrap().is_empty());
        assert_eq!(
            std::fs::read_to_string(source.path().join("subject.py")).unwrap(),
            SUBJECT
        );
        assert_eq!(
            std::fs::read_to_string(source.path().join("test_subject.py")).unwrap(),
            tests
        );
        drop(registry);
        let registry = Registry::open(store.path()).unwrap();
        let detail =
            serde_json::to_value(registry.experiment_evidence(report.id).unwrap().unwrap())
                .unwrap();
        assert_eq!(detail["observations"].as_array().unwrap().len(), 3);
        assert_eq!(
            detail["observations"][0]["evidence"]["unittest"]["executed"][0][1],
            "passed"
        );
        let report_again = registry.investigation_report(report.id).unwrap().unwrap();
        assert!(
            report_again
                .findings
                .iter()
                .any(|item| item.rule == havoc_core::intelligence::Rule::DetectedMutation)
        );
        assert!(
            report_again
                .findings
                .iter()
                .any(|item| item.rule == havoc_core::intelligence::Rule::SurvivingArithmetic)
        );
        let record = registry.experiment_evidence(report.id).unwrap().unwrap();
        for finding in &report_again.findings {
            assert!(
                finding
                    .evidence
                    .iter()
                    .all(|reference| reference.resolve(&record).is_some())
            );
            println!("{}: {}", finding.title, finding.observed);
        }
        assert_eq!(
            serde_json::to_value(&report_again).unwrap(),
            serde_json::to_value(havoc_core::intelligence::report::Report::derive(&record))
                .unwrap()
        );
        println!(
            "Imported run {}: {}, baseline passed, one killed, one survived, cleanup verified",
            run + 1,
            report.id
        );
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn imported_unsuccessful_baselines_never_run_mutants() {
    for (label, tests) in [
        ("zero tests", "import unittest\n".to_owned()),
        (
            "missing dependency",
            "import havoc_missing_dependency\n".to_owned(),
        ),
        (
            "assertion failure",
            TESTS.replace("eligible(10)", "eligible(1)"),
        ),
        (
            "read-only workspace",
            TESTS.replace(
                "self.assertTrue(eligible(10))",
                "open('/workspace/out.txt', 'w').close()",
            ),
        ),
    ] {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
        std::fs::write(source.path().join("test_subject.py"), tests).unwrap();
        let project = ProjectRoot::open(source.path()).unwrap();
        let id = mutation::discover(&project).candidates.remove(0).id;
        let store = support::TestStore::new();
        let registry = Registry::open(store.path()).unwrap();
        let plan = Coordinator::prepare_imported_mutation(
            &registry,
            &project,
            Discovery::ProjectRoot,
            &[id],
        )
        .unwrap();
        let auth = MutationAuthorizations::default();
        auth.record_native_approval(&plan).unwrap();
        let run = Coordinator::default().admit_mutation(&auth, &plan).unwrap();
        let (_cancel, requests) = watch::channel(false);
        let (progress, _) = watch::channel(Progress::default());
        let report = run
            .execute(
                &Docker::open(&registry).unwrap(),
                &registry,
                requests,
                progress,
            )
            .await
            .unwrap();
        assert!(
            !matches!(report.baseline.verdict, Verdict::Passed),
            "{label}: {report:?}"
        );
        assert_eq!(
            report.stop,
            Some(BatchStop::BaselineFailed),
            "{label}: {report:?}"
        );
        assert_eq!(report.mutants[0].observation.verdict, Verdict::NotRun);
        use havoc_core::intelligence::{Category, Rule};
        let expected_rule = match label {
            "zero tests" => Rule::NoExecutedTests,
            "missing dependency" => Rule::UnittestDiscoveryError,
            "assertion failure" => Rule::FailedBaseline,
            _ => Rule::MissingBaseline,
        };
        let investigation = registry.investigation_report(report.id).unwrap().unwrap();
        assert!(
            investigation
                .findings
                .iter()
                .any(|item| item.rule == expected_rule),
            "{label}: {investigation:?}"
        );
        assert!(investigation.findings.iter().all(|item| !matches!(
            item.category,
            Category::ObservedApplicationFailure
                | Category::TestDetectionWeakness
                | Category::TestDetectionObservation
        )));
        assert!(report.cleanup_verified);
        assert!(!source.path().join("out.txt").exists());
        assert!(registry.pending().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn changed_unittest_discovery_cannot_be_counted_as_a_killed_mutant() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
    std::fs::write(source.path().join("test_subject.py"),
        format!("{TESTS}\n    if eligible(10):\n        def test_extra(self):\n            self.assertTrue(True)\n")
    ).unwrap();
    let root = ProjectRoot::open(source.path()).unwrap();
    let selected = mutation::discover(&root).candidates.remove(0).id;
    let store = support::TestStore::new();
    let registry = Registry::open(store.path()).unwrap();
    let plan = Coordinator::prepare_imported_mutation(
        &registry,
        &root,
        Discovery::ProjectRoot,
        &[selected],
    )
    .unwrap();
    let auth = MutationAuthorizations::default();
    auth.record_native_approval(&plan).unwrap();
    let run = Coordinator::default().admit_mutation(&auth, &plan).unwrap();
    let (_cancel, requests) = watch::channel(false);
    let (progress, _) = watch::channel(Progress::default());
    let report = run
        .execute(
            &Docker::open(&registry).unwrap(),
            &registry,
            requests,
            progress,
        )
        .await
        .unwrap();
    assert_eq!(report.baseline.verdict, Verdict::Passed);
    assert_eq!(report.mutants[0].observation.verdict, Verdict::Inconclusive);
    let investigation = registry.investigation_report(report.id).unwrap().unwrap();
    assert!(
        investigation
            .findings
            .iter()
            .any(|item| item.rule == havoc_core::intelligence::Rule::TestDiscoveryChanged)
    );
    assert!(
        !investigation
            .findings
            .iter()
            .any(|item| item.rule == havoc_core::intelligence::Rule::DetectedMutation)
    );
    assert!(report.cleanup_verified);
}
