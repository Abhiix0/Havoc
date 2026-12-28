#![cfg(windows)]
#[path = "support/inventory.rs"]
mod inventory;
mod support;

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::{
        Docker, Outcome,
        offline_python::{self, Preparation},
    },
    project::ProjectRoot,
    registry::Registry,
    runtime::{
        Assertion, Configuration, Fault, Method, Profile, RuntimeAuthorizations, RuntimeProgress,
    },
    runtime_results::{Recovery, Verdict},
    unittest::Discovery,
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires Docker Desktop and both pinned local runtimes"]
async fn five_imported_http_profiles() {
    let generator = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/compatibility/create_runtime.py");
    let output = std::process::Command::new("python.exe")
        .args(["-I", "-B"])
        .arg(generator)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    let base = std::path::PathBuf::from(std::str::from_utf8(&output.stdout).unwrap().trim());
    assert!(base.is_dir());
    println!("Retained source inventories at {}", base.display());
    let dirs = ["stdlib", "python", "wheels", "js", "ts", "npm", "tarballs"];
    let inventory = || dirs.map(|dir| inventory::inventory(&base.join(dir)));
    let original = inventory();
    println!("Before {original:?}");
    for (name, entry, artifacts) in [
        ("stdlib", "server.py", None),
        ("python", "server.py", Some("wheels")),
        ("js", "server.mjs", None),
        ("ts", "server.ts", None),
        ("npm", "server.mjs", Some("tarballs")),
    ] {
        let store = support::TestStore::new();
        let registry = Registry::open(store.path()).unwrap();
        let docker = Docker::open(&registry).unwrap();
        let project = ProjectRoot::open(&base.join(name)).unwrap();
        let folder = artifacts.map(|dir| ProjectRoot::open(&base.join(dir)).unwrap());
        let (_keep, cancel) = watch::channel(false);
        let ready = if let Some(dir) = &folder {
            let prepare = || async {
                if name == "python" {
                    offline_python::prepare(&docker, &registry, &project, dir, &cancel).await
                } else {
                    offline_python::prepare_npm(&docker, &registry, &project, dir, &cancel).await
                }
            };
            let Preparation::ApprovalRequired(p) = prepare().await.unwrap() else {
                panic!("unexpected cache")
            };
            let result = p
                .authorize()
                .unwrap()
                .start(&docker, &registry, cancel.clone())
                .await;
            assert!(
                result.outcome == Outcome::Passed && result.cleanup_verified,
                "{result:?}"
            );
            let Preparation::Ready(ready) = prepare().await.unwrap() else {
                panic!("missing payload")
            };
            Some(ready)
        } else {
            None
        };
        let config = Configuration {
            project_id: project.project_id().unwrap(),
            entry: entry.into(),
            profile: Profile::from_entry(entry).unwrap(),
            port: 8080,
            variable: "DEPENDENCY_URL".into(),
            readiness_path: "/ready".into(),
            readiness_status: 200,
            readiness_ms: 3000,
            poll_ms: 50,
            path: "/fragile".into(),
            method: Method::GET,
            expected_status: 200,
            assertion: Assertion::Value42,
            request_ms: 650,
            count: 5,
        };
        let runner = ready
            .as_ref()
            .zip(folder.as_ref())
            .map(|(payload, dir)| payload.runner(Discovery::ProjectRoot, dir));
        let plan = Coordinator::prepare_application(
            &registry,
            &project,
            config,
            Fault::UnavailableResponse,
            runner,
            None,
        )
        .unwrap();
        println!("{name} {}", plan.plan().confirmation_text().unwrap());
        if let Some(payload) = &ready {
            assert!(payload.remove(&docker, &registry).await.is_err());
        }
        let auth = RuntimeAuthorizations::default();
        let coordinator = Coordinator::default();
        assert!(coordinator.admit_runtime(&auth, &plan).is_err());
        auth.record_native_approval(plan.plan()).unwrap();
        let run = coordinator.admit_runtime(&auth, &plan).unwrap();
        let (tx, _) = watch::channel(RuntimeProgress::PreparingResources);
        let result = run
            .execute(&docker, &registry, plan, cancel, tx)
            .await
            .unwrap();
        println!("{name} {result:?}");
        assert_eq!(result.baseline.verdict, Verdict::Resilient);
        assert_eq!(result.fault.verdict, Verdict::Degraded);
        assert_eq!(result.recovery, Recovery::ObservedAfterFault);
        assert!(result.cleanup_verified && registry.pending().unwrap().is_empty());
        drop(docker);
        drop(registry);
        let reopened = Registry::open(store.path()).unwrap();
        let detail = reopened.experiment_evidence(result.id).unwrap().unwrap();
        let json = serde_json::to_value(&detail).unwrap();
        assert_eq!(
            json["observations"][1]["evidence"]["observation"]["http"]["rows"][1]["status"],
            502
        );
        assert_eq!(json["projectId"], project.project_id().unwrap());
        assert!(
            !reopened
                .investigation_report(result.id)
                .unwrap()
                .unwrap()
                .findings
                .is_empty()
        );
        assert_eq!(inventory(), original);
    }
    println!("After {:?}", inventory());
}
