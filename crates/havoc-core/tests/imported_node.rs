#![cfg(windows)]
mod support;
use havoc_core::{
    compatibility::Runner,
    experiment::coordinator::Coordinator,
    isolation::Docker,
    mutation,
    mutation_results::Verdict,
    mutation_run::{MutationAuthorizations, Progress},
    project::ProjectRoot,
    registry::Registry,
};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires pinned local Node image"]
async fn imported_node_js_and_ts() {
    for (ext, annotation) in [("mjs", ""), ("ts", ": number")] {
        let source = tempfile::tempdir().unwrap();
        let subject = format!(
            "export function eligible(value{annotation}) {{ return value >= 10; }}\nexport function bonus(value{annotation}) {{ return value + 1; }}\n"
        );
        let tests = format!(
            "import test from 'node:test';\nimport assert from 'node:assert/strict';\nimport {{eligible}} from './subject.{ext}';\ntest('boundary',()=>assert.equal(eligible(10),true));\n"
        );
        let path = source.path().join(format!("subject.{ext}"));
        let test = source.path().join(format!("subject.test.{ext}"));
        std::fs::write(&path, &subject).unwrap();
        std::fs::write(&test, &tests).unwrap();
        let before = inventory::inventory(source.path());
        let project = ProjectRoot::open(source.path()).unwrap();
        let ids = mutation::discover(&project)
            .candidates
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        let backup = support::TestStore::new();
        let registry = Registry::open(backup.path()).unwrap();
        let plan =
            Coordinator::prepare_imported_mutation(&registry, &project, Runner::node_test(), &ids)
                .unwrap();
        let auth = MutationAuthorizations::default();
        auth.record_native_approval(&plan).unwrap();
        let coordinator = Coordinator::default();
        let run = coordinator.admit_mutation(&auth, &plan).unwrap();
        let docker = Docker::open(&registry).unwrap();
        let (_cancel, requests) = watch::channel(false);
        let (progress, _) = watch::channel(Progress::default());
        let report = run
            .execute(&docker, &registry, requests, progress)
            .await
            .unwrap();
        assert!(report.cleanup_verified && registry.pending().unwrap().is_empty());
        assert_eq!(inventory::inventory(source.path()), before);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), subject);
        assert_eq!(std::fs::read_to_string(&test).unwrap(), tests);
        drop(registry);
        let registry = Registry::open(backup.path()).unwrap();
        let detail = registry.experiment_evidence(report.id).unwrap().unwrap();
        println!(
            "{ext} {}",
            serde_json::to_value(&detail).unwrap()["observations"]
        );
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
        assert!(
            registry
                .investigation_report(report.id)
                .unwrap()
                .unwrap()
                .findings
                .iter()
                .any(|f| f.rule == havoc_core::intelligence::Rule::DetectedMutation)
        );
    }
}

#[path = "support/inventory.rs"]
mod inventory;
