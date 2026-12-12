#![cfg(windows)]

use havoc_core::{
    isolation::{Docker, Outcome},
    registry::Registry,
    safety::{Authorizations, ExecutionPlan, FixtureScenario},
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires the local Windows Docker Desktop Linux engine and the pinned fixture image"]
async fn runs_a_real_restricted_fixture_and_verifies_cleanup() {
    let temp = tempfile::tempdir().unwrap();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    assert!(!docker.status().await.unwrap().version.is_empty());
    let record = registry.reserve().unwrap();
    let snapshot = registry
        .snapshots()
        .create_fixture(record.snapshot, record.owner)
        .unwrap();
    registry.prepared(record.id).unwrap();
    let plan = ExecutionPlan::fixture(snapshot.scope, snapshot.identity, FixtureScenario::Verify);
    let auth = Authorizations::default();
    auth.record_native_approval(&plan).unwrap();
    let (_cancel, requests) = watch::channel(false);
    let result = docker
        .execute(&registry, record.id, auth.consume(&plan).unwrap(), requests)
        .await;
    assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
    assert!(result.stdout.contains("Verified non-root"));
    assert!(result.cleanup_verified, "{result:?}");
    assert!(registry.pending().unwrap().is_empty());
}
