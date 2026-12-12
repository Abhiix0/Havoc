#![cfg(windows)]

use havoc_core::{
    isolation::{Docker, Outcome},
    mutation_plan::{Fixture, Plan},
    mutation_run::{self, BatchStop, MutationAuthorizations, Step},
    registry::Registry,
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned local fixture images"]
async fn runs_owned_python_javascript_and_typescript_mutation_fixtures() {
    let dir = tempfile::tempdir().unwrap();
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
        assert!(registry.pending().unwrap().is_empty());
    }
}

#[tokio::test]
#[ignore = "requires Docker Desktop installed on Windows"]
async fn cancellation_skips_pending_mutants_and_cleans_all_reserved_snapshots() {
    let dir = tempfile::tempdir().unwrap();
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
}
