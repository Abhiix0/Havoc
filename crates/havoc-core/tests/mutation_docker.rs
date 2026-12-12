#![cfg(windows)]

mod support;

use havoc_core::{
    isolation::{Docker, Outcome},
    mutation_plan::{Fixture, Plan},
    mutation_results::{Report, Verdict},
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
    for fixture in Fixture::ALL {
        let plan = Plan::prepare(&registry, fixture, &[]).unwrap();
        let approval = MutationAuthorizations::default();
        approval.record_native_approval(&plan).unwrap();
        let (_cancel, requests) = watch::channel(false);
        let (progress, reading) = watch::channel(Default::default());
        let batch = mutation_run::execute(
            &docker,
            &registry,
            approval.consume(&plan).unwrap(),
            requests,
            progress,
        )
        .await;
        assert!(batch.cleanup_verified);
        assert_eq!(batch.stop, None, "{fixture:?}");
        assert!(matches!(batch.baseline, Step::Executed { ref result, .. }
            if result.outcome == Outcome::Passed && result.stdout.trim() == "HAVOC:passed"));
        assert!(matches!(batch.mutants.as_slice(), [
            Step::Executed { result: first, .. },
            Step::Executed { result: second, .. },
        ] if first.exit_code == Some(11) && first.stdout.trim() == "HAVOC:assertion"
            && second.exit_code == Some(0) && second.stdout.trim() == "HAVOC:passed"));
        assert_eq!(reading.borrow().finished, 2);
        let report = Report::from_evidence(batch);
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
