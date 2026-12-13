#![cfg(windows)]

mod support;

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    mutation_plan::{Fixture, Plan},
    mutation_results::Verdict,
    mutation_run::{self, BatchStop, MutationAuthorizations, Step},
    registry::{Registry, Stage},
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned local fixture images"]
async fn runs_owned_python_javascript_and_typescript_mutation_fixtures() {
    let dir = support::TestStore::new();
    let registry = Registry::open(dir.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let coordinator = Coordinator::default();
    for fixture in Fixture::ALL {
        let plan = Coordinator::prepare_mutation(&registry, fixture, &[]).unwrap();
        let approval = MutationAuthorizations::default();
        approval.record_native_approval(&plan).unwrap();
        let (_cancel, requests) = watch::channel(false);
        let (progress, reading) = watch::channel(Default::default());
        let run = coordinator.admit_mutation(&approval, &plan).unwrap();
        let report = run
            .execute(&docker, &registry, requests, progress)
            .await
            .unwrap();
        assert_eq!(report.stop, None, "{fixture:?}");
        assert_eq!(reading.borrow().finished, 2);
        assert_eq!(report.baseline.verdict, Verdict::Passed);
        assert_eq!(
            report
                .mutants
                .iter()
                .map(|mutant| mutant.observation.verdict)
                .collect::<Vec<_>>(),
            [Verdict::Killed, Verdict::Survived]
        );
        assert_eq!(report.score.percent, Some(50.0));
        assert_eq!(report.score.denominator, 2);
        assert!(report.cleanup_verified);
        let entry = registry.experiment_detail(report.id).unwrap().unwrap();
        assert!(entry.conclusion.is_some());
        assert_eq!(entry.unresolved_resources, 0);
        let detail =
            serde_json::to_value(registry.experiment_evidence(report.id).unwrap().unwrap())
                .unwrap();
        assert_eq!(detail["observations"].as_array().unwrap().len(), 3);
        assert_eq!(detail["observations"][1]["evidence"]["verdict"], "killed");
        assert_eq!(detail["transitions"][6]["lifecycle"]["cleanup"], "verified");
        assert!(registry.pending().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop installed on Windows"]
async fn cancellation_skips_pending_mutants_and_cleans_all_reserved_snapshots() {
    let dir = support::TestStore::new();
    let registry = Registry::open(dir.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let plan = Plan::prepare(&registry, Fixture::Python, &[]).unwrap();
    let approval = MutationAuthorizations::default();
    approval.record_native_approval(&plan).unwrap();
    let (_cancel, requests) = watch::channel(true);
    let (progress, _) = watch::channel(Default::default());
    let batch = mutation_run::execute(
        &docker,
        &registry,
        approval.consume(&plan).unwrap(),
        requests,
        progress,
    )
    .await;
    assert_eq!(batch.stop, Some(BatchStop::Cancelled));
    assert!(matches!(batch.baseline, Step::NotRun));
    assert!(
        batch
            .mutants
            .iter()
            .all(|step| matches!(step, Step::NotRun))
    );
    assert!(batch.cleanup_verified && registry.pending().unwrap().is_empty());

    let plan = Plan::prepare(&registry, Fixture::Python, &[]).unwrap();
    approval.record_native_approval(&plan).unwrap();
    let (cancel, requests) = watch::channel(false);
    let (progress, _) = watch::channel(Default::default());
    let (batch, ()) = tokio::join!(
        mutation_run::execute(
            &docker,
            &registry,
            approval.consume(&plan).unwrap(),
            requests,
            progress
        ),
        async {
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                while !registry
                    .pending()
                    .unwrap()
                    .iter()
                    .any(|record| record.container_id.is_some())
                {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("real container never reached registration");
            cancel.send_replace(true);
        }
    );
    assert_eq!(batch.stop, Some(BatchStop::Cancelled));
    assert!(
        batch
            .mutants
            .iter()
            .all(|step| matches!(step, Step::NotRun))
    );
    assert!(batch.cleanup_verified && registry.pending().unwrap().is_empty());
}

#[test]
fn repeated_imported_discovery_reads_only_the_authorized_sources() {
    use havoc_core::{mutation, project::ProjectRoot};
    let dir = support::TestStore::new();
    let source = dir.path().join("main.ts");
    let original = "function threshold(café: number) { return café >= 9; }";
    std::fs::write(&source, original).unwrap();
    std::fs::write(dir.path().join("main.test.ts"), original).unwrap();
    let root = ProjectRoot::open(dir.path()).unwrap();
    let first = mutation::discover(&root);
    let second = mutation::discover(&root);
    assert_eq!(first.candidates, second.candidates);
    assert_eq!(first.candidates.len(), 1);
    assert_eq!(first.candidates[0].path, "main.ts");
    assert_eq!(first.candidates[0].location.column, 48);
    assert_eq!(std::fs::read_to_string(source).unwrap(), original);
}

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned fixture images"]
async fn recovers_a_real_interrupted_mutation_batch_from_durable_records() {
    let dir = support::TestStore::new();
    let registry = Registry::open(dir.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let plan = Plan::prepare(&registry, Fixture::TypeScript, &[]).unwrap();
    let approval = MutationAuthorizations::default();
    approval.record_native_approval(&plan).unwrap();
    let (_cancel, requests) = watch::channel(false);
    let (progress, _) = watch::channel(Default::default());
    let interrupted;
    {
        let run = mutation_run::execute(
            &docker,
            &registry,
            approval.consume(&plan).unwrap(),
            requests,
            progress,
        );
        tokio::pin!(run);
        interrupted = tokio::select! {
            _ = &mut run => panic!("batch completed before interruption"),
            record = async {
                tokio::time::timeout(std::time::Duration::from_secs(20), async {
                    loop {
                        if let Some(record) = registry.pending().unwrap().into_iter()
                            .find(|record| record.stage == Stage::Running) {
                            break record;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                }).await.expect("no container reached running state")
            } => record,
        };
    }
    assert!(interrupted.container_id.is_some() && interrupted.runtime_intent);
    drop(docker);
    drop(registry);
    let reopened = Registry::open(dir.path()).unwrap();
    let docker = Docker::open(&reopened).unwrap();
    for record in reopened.pending().unwrap() {
        docker.recover(&reopened, record.id).await.unwrap();
    }
    assert!(reopened.pending().unwrap().is_empty());
    assert_eq!(reopened.get(interrupted.id).unwrap().stage, Stage::Cleaned);
}
