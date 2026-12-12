#![cfg(windows)]

use havoc_core::{
    isolation::{Docker, Outcome},
    registry::Registry,
    runtime::{self, Fault, Fixture, PreparedRuntime, RuntimeAuthorizations, RuntimeProgress},
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires Docker Desktop Linux engine and the pinned Python image"]
async fn real_runtime_faults_activate_and_clean_up() {
    let temp = tempfile::tempdir().unwrap();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    docker.status().await.unwrap();
    for fault in Fault::ALL {
        let prepared = PreparedRuntime::prepare(&registry, Fixture::Defensive, fault).unwrap();
        let authorizations = RuntimeAuthorizations::default();
        authorizations
            .record_native_approval(prepared.plan())
            .unwrap();
        let permit = authorizations.consume(prepared.plan()).unwrap();
        let (_cancel, receiver) = watch::channel(false);
        let (progress, _) = watch::channel(RuntimeProgress::Baseline);
        let evidence = runtime::execute(&docker, &registry, prepared, permit, receiver, progress)
            .await
            .unwrap();
        assert!(evidence.cleanup_verified, "{fault:?}");
        let baseline = evidence.baseline.unwrap();
        assert_eq!(baseline.outcome, Outcome::Passed, "{baseline:?}");
        let result = evidence.fault.unwrap();
        assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
        let payload: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
        let applied: Vec<_> = payload["faults"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["state"] == "activated")
            .map(|event| event["request"].as_u64().unwrap() as u8)
            .collect();
        assert_eq!(applied, fault.schedule().requests, "{fault:?}");
        assert!(registry.pending().unwrap().is_empty());
    }
}
