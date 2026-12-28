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
                assert_eq!(report.baseline.verdict, Verdict::Cancelled, "{report:?}");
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

// Stored pure Python wheel with one module containing only BOUNDARY = 10.
#[tokio::test]
#[ignore = "requires Docker Desktop and the pinned Python image"]
async fn approved_wheel_unittest_persists_comparable_observations() {
    use havoc_core::isolation::offline_python::{self, Preparation};
    let source = tempfile::tempdir().unwrap();
    let artifacts = tempfile::tempdir().unwrap();
    let manifest = b"example==1.0";
    let wheel = concat!(
        "504b030414000000000000002100c47f94d00e0000000e000000130000006578616d706c652f5f5f696e69745f5f2e",
        "7079424f554e44415259203d2031300a504b0304140000000000000021003bf05f0349000000490000001e00000065",
        "78616d706c652d312e302e646973742d696e666f2f4d455441444154414d657461646174612d56657273696f6e3a20",
        "322e310a4e616d653a206578616d706c650a56657273696f6e3a20312e300a52657175697265732d507974686f6e3a",
        "203e3d332e31300a504b0304140000000000000021007b83bfc13b0000003b0000001b0000006578616d706c652d31",
        "2e302e646973742d696e666f2f574845454c576865656c2d56657273696f6e3a20312e300a526f6f742d49732d5075",
        "72656c69623a20747275650a5461673a207079332d6e6f6e652d616e790a504b0304140000000000000021001453a3",
        "4b0f0100000f0100001c0000006578616d706c652d312e302e646973742d696e666f2f5245434f52446578616d706c",
        "652f5f5f696e69745f5f2e70792c7368613235363d4e674349726e707267736b2d564638495f6955564f4539546943",
        "332d716d5558564f675065564d48742d4d2c31340a6578616d706c652d312e302e646973742d696e666f2f4d455441",
        "444154412c7368613235363d7039734f7735544d436b4b5650546636366b7a423379534b5a49556a35623463556c31",
        "5f7035415a3463672c37330a6578616d706c652d312e302e646973742d696e666f2f574845454c2c7368613235363d",
        "4a435658397a38562d6a7332615635716d5152324533666943732d59753376504f39316343426d4f314a4d2c35390a",
        "6578616d706c652d312e302e646973742d696e666f2f5245434f52442c2c504b0102140014000000000000002100c4",
        "7f94d00e0000000e0000001300000000000000000000008001000000006578616d706c652f5f5f696e69745f5f2e70",
        "79504b01021400140000000000000021003bf05f0349000000490000001e000000000000000000000080013f000000",
        "6578616d706c652d312e302e646973742d696e666f2f4d45544144415441504b01021400140000000000000021007b",
        "83bfc13b0000003b0000001b00000000000000000000008001c40000006578616d706c652d312e302e646973742d69",
        "6e666f2f574845454c504b01021400140000000000000021001453a34b0f0100000f0100001c000000000000000000",
        "00008001380100006578616d706c652d312e302e646973742d696e666f2f5245434f5244504b050600000000040004",
        "0020010000810200000000",
    );
    let wheel = wheel
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| u8::from_str_radix(std::str::from_utf8(bytes).unwrap(), 16).unwrap())
        .collect::<Vec<_>>();
    use sha2::{Digest, Sha256};
    let filename = "example-1.0-py3-none-any.whl";
    let lock = serde_json::json!({"schema":1,"manifest_sha256":format!("{:x}",Sha256::digest(manifest)),
        "wheels":[{"name":"example","version":"1.0","filename":filename,"sha256":format!("{:x}",Sha256::digest(&wheel))}]});
    std::fs::write(artifacts.path().join(filename), wheel).unwrap();
    std::fs::write(
        artifacts.path().join("havoc-wheels.lock.json"),
        lock.to_string(),
    )
    .unwrap();
    let tests = r#"import unittest
from subject import eligible
import example
from pathlib import Path
class TestBoundary(unittest.TestCase):
    def test_helper(self):
        self.assertEqual(Path(example.__file__).parent.parent, Path('/dependencies'))
        for path in (example.__file__, '/workspace/subject.py'):
            with self.assertRaises(OSError):
                with open(path, 'ab') as stream:
                    stream.write(b'x')
        self.assertTrue(eligible(example.BOUNDARY))
"#;
    std::fs::write(source.path().join("requirements.txt"), manifest).unwrap();
    std::fs::write(source.path().join("subject.py"), SUBJECT).unwrap();
    std::fs::write(source.path().join("test_subject.py"), tests).unwrap();
    let before = inventory::inventory(source.path());
    let project = ProjectRoot::open(source.path()).unwrap();
    let folder = ProjectRoot::open(artifacts.path()).unwrap();
    let store = support::TestStore::new();
    let registry = Registry::open(store.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let (_cancel, requests) = watch::channel(false);
    let Preparation::ApprovalRequired(prepared) =
        offline_python::prepare(&docker, &registry, &project, &folder, &requests)
            .await
            .unwrap()
    else {
        panic!("unexpected cache hit")
    };
    let result = prepared
        .authorize()
        .unwrap()
        .start(&docker, &registry, requests.clone())
        .await;
    assert_eq!(
        result.outcome,
        havoc_core::isolation::Outcome::Passed,
        "{result:?}"
    );
    assert!(result.cleanup_verified);
    drop(registry);
    let mut previous = None;
    for attempt in 1..=2 {
        let registry = Registry::open(store.path()).unwrap();
        let Preparation::Ready(ready) =
            offline_python::prepare(&docker, &registry, &project, &folder, &requests)
                .await
                .unwrap()
        else {
            panic!("expected verified payload")
        };
        let identity = (
            ready.review().input_digest.clone(),
            ready.payload_digest().to_owned(),
        );
        if let Some(last) = previous.replace(identity.clone()) {
            assert_eq!(last, identity);
        }
        println!("restart pass {attempt}");
        let selected = mutation::discover(&project)
            .candidates
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>();
        let plan = Coordinator::prepare_imported_mutation(
            &registry,
            &project,
            ready.runner(Discovery::ProjectRoot, &folder),
            &selected,
        )
        .unwrap();
        let auth = MutationAuthorizations::default();
        let coordinator = Coordinator::default();
        assert!(coordinator.admit_mutation(&auth, &plan).is_err());
        auth.record_native_approval(&plan).unwrap();
        let approved = coordinator.admit_mutation(&auth, &plan).unwrap();
        let (progress, _) = watch::channel(Progress::default());
        let report = approved
            .execute(&docker, &registry, requests.clone(), progress)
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
        assert_eq!(report.score.percent, Some(50.0));
        assert!(report.cleanup_verified && registry.pending().unwrap().is_empty());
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
        let detail = registry.experiment_evidence(report.id).unwrap().unwrap();
        let rows = serde_json::to_value(&detail).unwrap();
        println!(
            "experiment {} input {} payload {}",
            report.id,
            ready.review().input_digest,
            ready.payload_digest()
        );
        for index in 0..3 {
            let row = &rows["observations"][index];
            println!("stage {index} {}", row["evidenceId"]);
            assert_eq!(
                row["evidence"]["unittest"]["wheels"]["identity"]["payloadDigest"],
                ready.payload_digest()
            );
        }
        let findings = registry
            .investigation_report(report.id)
            .unwrap()
            .unwrap()
            .findings;
        assert!(
            findings
                .iter()
                .any(|f| f.rule == havoc_core::intelligence::Rule::DetectedMutation)
        );
        assert_eq!(inventory::inventory(source.path()), before);
    }
}

#[path = "support/inventory.rs"]
mod inventory;
