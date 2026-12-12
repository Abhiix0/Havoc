#![cfg(windows)]

mod support;

use std::{path::Path, time::Duration};

use havoc_core::{
    isolation::{Docker, FixtureResult, Outcome},
    registry::{Record, Registry, Stage},
    safety::{Authorizations, AuthorizedPlan, ExecutionPlan, FixtureScenario},
};
use tokio::sync::watch;

fn fixture(registry: &Registry, scenario: FixtureScenario) -> (Record, AuthorizedPlan) {
    let record = registry.reserve().unwrap();
    let snapshot = registry
        .snapshots()
        .create_fixture(record.snapshot, record.owner)
        .unwrap();
    registry.prepared(record.id).unwrap();
    let plan = ExecutionPlan::fixture(snapshot.scope, snapshot.identity, scenario);
    let auth = Authorizations::default();
    auth.record_native_approval(&plan).unwrap();
    (record, auth.consume(&plan).unwrap())
}

fn assert_clean(registry: &Registry, result: &FixtureResult, expected: Outcome) {
    assert_eq!(result.outcome, expected, "{result:?}");
    assert!(result.cleanup_verified, "{result:?}");
    assert!(registry.pending().unwrap().is_empty());
}

async fn wait_for_running(registry: &Registry, record: &Record) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while registry.get(record.id).unwrap().stage != Stage::Running {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    })
    .await
    .expect("fixture did not reach runtime");
}

#[tokio::test]
#[ignore = "requires the Windows Docker Desktop Linux engine and the pinned fixture image"]
async fn runs_a_real_restricted_fixture_and_verifies_cleanup() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    assert!(!docker.status().await.unwrap().version.is_empty());
    let source = Path::new("src/isolation_probe.py");
    let before = std::fs::read(source).unwrap();
    let (record, plan) = fixture(&registry, FixtureScenario::Verify);
    let (_, payload) = registry
        .snapshots()
        .fixture_payload(record.snapshot, record.owner)
        .unwrap();
    std::fs::write(
        payload.parent().unwrap().join("havoc-host-only-canary"),
        b"host-only test fixture",
    )
    .unwrap();
    let (_cancel, requests) = watch::channel(false);
    let result = docker.execute(&registry, record.id, plan, requests).await;
    assert_clean(&registry, &result, Outcome::Passed);
    assert!(result.stdout.contains("Verified non-root"));
    assert_eq!(std::fs::read(source).unwrap(), before);
    assert!(!payload.exists());
}

#[tokio::test]
#[ignore = "requires the Windows Docker Desktop Linux engine and the pinned fixture image"]
async fn timeout_and_cancel_remove_real_containers() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let (record, plan) = fixture(&registry, FixtureScenario::Timeout);
    let (_cancel, requests) = watch::channel(false);
    let result = docker.execute(&registry, record.id, plan, requests).await;
    assert_clean(&registry, &result, Outcome::TimedOut);

    let (record, plan) = fixture(&registry, FixtureScenario::Wait);
    let (cancel, requests) = watch::channel(false);
    let (result, ()) = tokio::join!(
        docker.execute(&registry, record.id, plan, requests),
        async {
            wait_for_running(&registry, &record).await;
            cancel.send_replace(true);
        }
    );
    assert_clean(&registry, &result, Outcome::Cancelled);
}

#[tokio::test]
#[ignore = "requires the Windows Docker Desktop Linux engine and the pinned fixture image"]
async fn reopens_registry_and_recovers_interrupted_runtime_idempotently() {
    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let (record, plan) = fixture(&registry, FixtureScenario::Wait);
    let (_cancel, requests) = watch::channel(false);
    {
        let run = docker.execute(&registry, record.id, plan, requests);
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => panic!("fixture exited before interruption: {result:?}"),
            () = wait_for_running(&registry, &record) => {}
        }
    }
    assert_eq!(registry.get(record.id).unwrap().stage, Stage::Running);
    drop(docker);
    drop(registry);
    let reopened = Registry::open(temp.path()).unwrap();
    let docker = Docker::open(&reopened).unwrap();
    assert_eq!(reopened.pending().unwrap().len(), 1);
    docker.recover(&reopened, record.id).await.unwrap();
    docker.recover(&reopened, record.id).await.unwrap();
    assert!(reopened.pending().unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires the Windows Docker Desktop Linux engine and the pinned fixture image"]
async fn a_same_name_container_without_ownership_labels_blocks_cleanup() {
    use havoc_core::safety::FIXTURE_IMAGE;
    use std::process::Command;

    let temp = support::TestStore::new();
    let registry = Registry::open(temp.path()).unwrap();
    let provider = Docker::open(&registry).unwrap();
    let (record, _) = fixture(&registry, FixtureScenario::Verify);
    registry.creating(record.id).unwrap();
    let program_files = std::env::var_os("ProgramFiles").unwrap();
    let docker = Path::new(&program_files).join("Docker/Docker/resources/bin/docker.exe");
    let command = |args: &[&str]| {
        Command::new(&docker)
            .args(["--host", "npipe:////./pipe/dockerDesktopLinuxEngine"])
            .args(args)
            .output()
            .unwrap()
    };
    let created = command(&[
        "container",
        "create",
        "--pull",
        "never",
        "--network",
        "none",
        "--name",
        &record.container_name(),
        FIXTURE_IMAGE,
    ]);
    assert!(created.status.success());
    let id = String::from_utf8(created.stdout).unwrap();
    let id = id.trim();
    let cleanup = provider.recover(&registry, record.id).await;
    let after = registry.get(record.id).unwrap();
    let observed = command(&["container", "inspect", id]);
    let removed = command(&["container", "rm", id]);
    assert!(removed.status.success());
    assert!(cleanup.is_err());
    assert_eq!(after.stage, Stage::RecoveryRequired);
    assert!(observed.status.success());
    assert!(provider.recover(&registry, record.id).await.is_err());
    assert!(registry.reserve().is_err());

    // Resolve the synthetic lost-create intent with the exact owned identity.
    // The container is never started.
    let labels = [
        "com.abhiix0.havoc".to_owned(),
        format!("com.abhiix0.havoc.run={}", record.id),
        format!("com.abhiix0.havoc.owner={}", record.owner),
        format!("com.abhiix0.havoc.snapshot={}", record.snapshot),
    ];
    let name = record.container_name();
    let mut args = vec![
        "container",
        "create",
        "--pull",
        "never",
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges=true",
        "--user",
        "65534:65534",
        "--name",
        &name,
    ];
    for label in &labels {
        args.extend(["--label", label]);
    }
    args.push(FIXTURE_IMAGE);
    assert!(command(&args).status.success());
    provider.recover(&registry, record.id).await.unwrap();
    assert!(registry.pending().unwrap().is_empty());
}
