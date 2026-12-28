use super::*;
use crate::{
    dependency_lock::CapturedInputs,
    project::ProjectRoot,
    safety::{ProjectScope, ScopeKind},
};
use std::collections::BTreeMap;

// Generated from the harmless wheel_inspector_test fixture. Its package raises
// immediately if imported, so successful provisioning demonstrates inert extraction.
const WHEEL: &str = concat!(
    "504b0304140000000800b9a2915d60eff7da2a00000028000000130000006578616d706c652f5f5f696e69745f5f2e70",
    "792b4acc2c4e55082acd2bc9cc4d752d2aca2fd250cf2d2d2e51c84b2d4b2d5248ad484d2e2d4955d70400504b030414",
    "0000000800b9a2915d3bf05f0341000000490000001e0000006578616d706c652d312e302e646973742d696e666f2f4d",
    "45544144415441f34d2d494c492c49d40d4b2d2acecccfb35230d233e4f24bcc4db55248ad48cc2dc849e5824b19ea19",
    "7005a516966616a516eb065496648004ed6c8df50c0db800504b0304140000000800b9a2915d7b83bfc13d0000003b00",
    "00001b0000006578616d706c652d312e302e646973742d696e666f2f574845454c0bcf484dcdd10d4b2d2acecccfb352",
    "30d433e00acacf2fd1f52cd60d282d4acdc94cb25228292a4de50a494cb75228a834d6cdcbcf4bd54dccabe40200504b",
    "0304140000000800b9a2915d6a993bedca0000000f0100001c0000006578616d706c652d312e302e646973742d696e66",
    "6f2f5245434f524475cc3b9282300000d0deb324289f8029b6c0981945193e42fc34190cb01b15c86e44c5d35bec58fa",
    "0ef0aa47d1a84b35e65cb6f2cab9a106a07f0a0bb95fbc1cf2c4530c755dd02e04d94fff4296b7f49e8ad25be2f54e96",
    "31ee612f1f097026a3ea7f82a631314aa9af50b675370e69e6cffdcc7fa70aebe88eb2909c572cce6ad73d3f67f6b059",
    "1d96f9091d1d915f4cae907f70c437f0ec0fe97641e9fa3d0684edf073cae0495b0543bf4d925ad4ae25d170dfdbb738",
    "c2a620b32632831020fc614c2989d239002f504b01021400140000000800b9a2915d60eff7da2a000000280000001300",
    "000000000000000000008001000000006578616d706c652f5f5f696e69745f5f2e7079504b01021400140000000800b9",
    "a2915d3bf05f0341000000490000001e000000000000000000000080015b0000006578616d706c652d312e302e646973",
    "742d696e666f2f4d45544144415441504b01021400140000000800b9a2915d7b83bfc13d0000003b0000001b00000000",
    "000000000000008001d80000006578616d706c652d312e302e646973742d696e666f2f574845454c504b010214001400",
    "00000800b9a2915d6a993bedca0000000f0100001c000000000000000000000080014e0100006578616d706c652d312e",
    "302e646973742d696e666f2f5245434f5244504b0506000000000400040020010000520200000000",
);

fn decode_hex(hex: &str) -> Vec<u8> {
    let (pairs, remainder) = hex.as_bytes().as_chunks::<2>();
    assert!(remainder.is_empty());
    pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires Docker Desktop and the pinned Python image"]
async fn offline_dependency_installation_streams_and_verifies_the_payload() {
    let temporary = tempfile::tempdir().unwrap();
    let registry = Registry::open(temporary.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let (project, folder) = inputs(&decode_hex(WHEEL));
    let (_cancel, requests) = watch::channel(false);
    let offline_python::Preparation::ApprovalRequired(prepared) = offline_python::prepare(
        &docker,
        &registry,
        &ProjectRoot::open(project.path()).unwrap(),
        &ProjectRoot::open(folder.path()).unwrap(),
        &requests,
    )
    .await
    .unwrap() else {
        panic!("unexpected cache hit")
    };
    let input_digest = prepared.review().input_digest.clone();
    let record = registry.get(prepared.review().resource).unwrap();
    let authorized = prepared.authorize().unwrap();
    let result = {
        let work = authorized.work().unwrap();
        let unrelated_plan = crate::dependency_provisioning::Plan::new(
            work.resource,
            work.snapshot.clone(),
            "08".repeat(32),
        )
        .unwrap();
        let unrelated_approval = crate::dependency_provisioning::Authorizations::default();
        unrelated_approval
            .record_native_approval(&unrelated_plan)
            .unwrap();
        let rejected = docker
            .provision_dependencies(
                &registry,
                ProvisioningWork {
                    node: false,
                    resource: work.resource,
                    snapshot: work.snapshot.clone(),
                    input_digest: work.input_digest,
                    inventory: BTreeMap::new(),
                    permit: unrelated_approval.consume(&unrelated_plan).unwrap(),
                },
                requests.clone(),
            )
            .await;
        assert_eq!(rejected.outcome, Outcome::Rejected);
        let pending = registry.get(record.id).unwrap();
        assert_eq!(pending.stage, crate::registry::Stage::Prepared);
        assert!(!pending.runtime_intent);
        // Discard the approval used for the mismatched-permit regression.
        drop(work);
        registry.cleanup_prepared(record.id).unwrap();
        assert!(registry.pending().unwrap().is_empty());
        let offline_python::Preparation::ApprovalRequired(fresh) = offline_python::prepare(
            &docker,
            &registry,
            &ProjectRoot::open(project.path()).unwrap(),
            &ProjectRoot::open(folder.path()).unwrap(),
            &requests,
        )
        .await
        .unwrap() else {
            panic!("discarded approval produced a cache hit")
        };
        assert_ne!(fresh.review().resource, record.id);
        assert_eq!(fresh.review().input_digest, input_digest);
        let approved = fresh.authorize().unwrap();
        let waiting = registry.get(approved.review().resource).unwrap();
        assert!(!waiting.runtime_intent);
        assert_eq!(waiting.stage, crate::registry::Stage::Prepared);
        assert!(registry.reserve().is_err());
        approved.start(&docker, &registry, requests).await
    };
    if !result.cleanup_verified {
        let path = temporary.keep();
        panic!(
            "Provisioning recovery retained at {}: {result:?}",
            path.display()
        );
    }
    assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
    assert!(registry.pending().unwrap().is_empty());
    drop(registry);
    let registry = Registry::open(temporary.path()).unwrap();
    std::fs::write(project.path().join("source.py"), b"x=1").unwrap();
    let (_cancel, requests) = watch::channel(false);
    let offline_python::Preparation::Ready(ready) = offline_python::prepare(
        &docker,
        &registry,
        &ProjectRoot::open(project.path()).unwrap(),
        &ProjectRoot::open(folder.path()).unwrap(),
        &requests,
    )
    .await
    .unwrap() else {
        panic!("published input lost across restart")
    };
    assert_eq!(ready.review().input_digest, input_digest);
    let dependency = DependencyIdentity {
        input_digest,
        payload_digest: ready.payload_digest().to_owned(),
    };
    println!(
        "verified input {} payload {}",
        dependency.input_digest, dependency.payload_digest
    );
    {
        use crate::experiment::coordinator::Coordinator;
        use crate::unittest::Discovery;
        let root = ProjectRoot::open(project.path()).unwrap();
        let artifacts = ProjectRoot::open(folder.path()).unwrap();
        std::fs::write(
            project.path().join("source.py"),
            b"def add(value):\n    return value + 1\n",
        )
        .unwrap();
        std::fs::write(project.path().join("test_source.py"), b"import unittest\n").unwrap();
        let selected = [crate::mutation::discover(&root).candidates.remove(0).id];
        let prepare = || {
            Coordinator::prepare_imported_mutation(
                &registry,
                &root,
                ready.runner(Discovery::ProjectRoot, &artifacts),
                &selected,
            )
        };
        let plan = prepare().unwrap();
        assert!(plan.confirmation_text().contains(ready.payload_digest()));
        assert!(
            crate::mutation_run::MutationAuthorizations::default()
                .record_native_approval(&plan)
                .is_ok()
        );
        Coordinator::discard_prepared(&registry, plan.id(), || plan.discard(&registry)).unwrap();
        std::fs::write(project.path().join("requirements.txt"), b"example==1.1").unwrap();
        assert!(prepare().is_err());
        assert!(registry.pending().unwrap().is_empty());
    }
    let read_script = b"
from pathlib import Path
import hashlib
payload = Path('/dependencies/example/__init__.py')
print(hashlib.sha256(payload.read_bytes()).hexdigest())
try:
    payload.write_bytes(b'changed')
except OSError as error:
    if error.errno not in (13, 30):
        raise
else:
    raise RuntimeError('dependency bind allowed writes')
print(Path('/workspace/variant').read_text())
";
    let mut observed = Vec::new();
    for variant in ["baseline", "mutant"] {
        let consumer = registry.reserve().unwrap();
        let operation = async {
            let snapshot = registry.snapshots().create_owned_payload(
                consumer.snapshot,
                consumer.owner,
                ProjectScope {
                    id: ResourceId::new(),
                    kind: ScopeKind::Fixture,
                },
                &[("verify.py", read_script), ("variant", variant.as_bytes())],
            )?;
            registry.prepared(consumer.id)?;
            let image = ImageIdentity {
                reference: FIXTURE_IMAGE.into(),
                id: FIXTURE_IMAGE_ID.into(),
            };
            let args = ["-I", "-B", "-u", "/workspace/verify.py"].map(str::to_owned);
            let (_cancel, mut requests) = watch::channel(false);
            docker
                .run_container(
                    &registry,
                    Target {
                        progress: None,
                        id: consumer.id,
                        spec: ContainerSpec {
                            image: &image,
                            executable: "/usr/local/bin/python3",
                            arguments: &args,
                            limits: ResourceLimits {
                                cpu_millis: 500,
                                memory_mib: 64,
                                pids: 16,
                                tmp_mib: 16,
                                timeout_ms: 12_000,
                                output_bytes: 4096,
                            },
                        },
                        deadline: None,
                        dependencies: Some(&dependency),
                        dependency_output: None,
                    },
                    &mut requests,
                    || {
                        let (current, path) = registry
                            .snapshots()
                            .owned_payload(consumer.snapshot, consumer.owner)?;
                        if current.identity != snapshot.identity {
                            return Err(IsolationError::Ownership);
                        }
                        Ok(path)
                    },
                    || Ok(()),
                )
                .await
        }
        .await;
        let result = docker.finish(&registry, consumer.id, operation).await;
        if !result.cleanup_verified {
            let path = temporary.keep();
            panic!(
                "Dependency consumer recovery retained at {}: {result:?}",
                path.display()
            );
        }
        assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
        let output = result.stdout.lines().collect::<Vec<_>>();
        assert_eq!(output.len(), 2);
        assert_eq!(output[1], variant);
        observed.push(output[0].to_owned());
    }
    assert_eq!(observed[0], observed[1]);
    let published = registry.verified_dependency_payload(&dependency).unwrap();
    let lease = registry.reserve().unwrap();
    assert!(ready.remove(&docker, &registry).await.is_err());
    registry.cleanup_prepared(lease.id).unwrap();
    let original = std::fs::read(published.join("example/__init__.py")).unwrap();
    std::fs::write(published.join("example/__init__.py"), b"tampered").unwrap();
    assert_eq!(
        registry.verified_dependency_payload(&dependency),
        Err(RegistryError::Corrupt)
    );
    assert!(ready.remove(&docker, &registry).await.is_err());
    std::fs::write(published.join("example/__init__.py"), original).unwrap();
    ready.remove(&docker, &registry).await.unwrap();
    assert!(!published.exists());
    assert!(registry.verified_dependency_payload(&dependency).is_err());
    assert!(registry.pending().unwrap().is_empty());
}

fn inputs(wheel: &[u8]) -> (tempfile::TempDir, tempfile::TempDir) {
    let project = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let manifest = b"example==1.0";
    let filename = "example-1.0-py3-none-any.whl";
    let lock = serde_json::json!({"schema":1,"manifest_sha256":crate::source::hash(manifest),
        "wheels":[{"name":"example","version":"1.0","filename":filename,"sha256":crate::source::hash(wheel)}]});
    std::fs::write(project.path().join("requirements.txt"), manifest).unwrap();
    std::fs::write(
        folder.path().join("havoc-wheels.lock.json"),
        lock.to_string(),
    )
    .unwrap();
    std::fs::write(folder.path().join(filename), wheel).unwrap();
    (project, folder)
}

#[test]
fn offline_archive_integrity() {
    let wheel = decode_hex(WHEEL);
    let capture = |bytes: &[u8]| {
        let (project, folder) = inputs(bytes);
        CapturedInputs::capture(
            &ProjectRoot::open(project.path()).unwrap(),
            &ProjectRoot::open(folder.path()).unwrap(),
        )
        .unwrap()
    };
    let captured = capture(&wheel);
    let files = captured.inventory(|| false).unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(
        files["example/__init__.py"].sha256.to_vec(),
        decode_hex("fddc9443ba55e68a099c770263cacc5549c4c1171dec8f4b5e274ff6efae8b14")
    );
    assert!(captured.inventory(|| true).is_err());
    let central = wheel.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for offset in [0, 30, 50, central + 41, wheel.len() - 1] {
        let mut bad = wheel.clone();
        bad[offset] ^= 0x40;
        assert!(
            capture(&bad).inventory(|| false).is_err(),
            "offset {offset}"
        );
    }
}

#[tokio::test]
#[ignore = "requires pinned Node image and Docker Desktop"]
async fn verified_npm_nested_mount_and_real_node_mutations() {
    use crate::{
        experiment::coordinator::Coordinator,
        mutation_results::Verdict,
        mutation_run::{MutationAuthorizations, Progress},
    };
    let temporary = tempfile::tempdir().unwrap();
    let registry = Registry::open(temporary.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let (source, folder) = crate::dependency_lock::npm::tests::fixture();
    let subject =
        "export function eligible(n){return n >= 10;}\nexport function bonus(n){return n + 1;}\n";
    let tests = r#"import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {appendFileSync} from 'node:fs';
import helper from 'helper';
import {eligible} from './subject.mjs';
const require=createRequire(import.meta.url);
test('boundary',()=>{
    assert.equal(require('helper'),10);
    assert.equal(helper,10);
    assert.throws(()=>appendFileSync(require.resolve('helper'),'changed'),{code:/^(EACCES|EROFS)$/});
    assert.equal(eligible(helper),true);
});
"#;
    std::fs::write(source.path().join("subject.mjs"), subject).unwrap();
    std::fs::write(source.path().join("subject.test.mjs"), tests).unwrap();
    let before = inventory::inventory(source.path());
    let project = ProjectRoot::open(source.path()).unwrap();
    let artifacts = ProjectRoot::open(folder.path()).unwrap();
    let (_cancel, requests) = watch::channel(false);
    let offline_python::Preparation::ApprovalRequired(plan) =
        offline_python::prepare_npm(&docker, &registry, &project, &artifacts, &requests)
            .await
            .unwrap()
    else {
        panic!()
    };
    let result = plan
        .authorize()
        .unwrap()
        .start(&docker, &registry, requests.clone())
        .await;
    if !result.cleanup_verified {
        panic!(
            "npm recovery retained at {:?}: {result:?}",
            temporary.keep()
        )
    }
    assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
    drop(registry);
    let mut previous = None;
    for attempt in 1..=2 {
        let registry = Registry::open(temporary.path()).unwrap();
        let offline_python::Preparation::Ready(ready) =
            offline_python::prepare_npm(&docker, &registry, &project, &artifacts, &requests)
                .await
                .unwrap()
        else {
            panic!()
        };
        assert!(
            registry
                .verify_dependency_image(
                    &DependencyIdentity {
                        input_digest: ready.review().input_digest.clone(),
                        payload_digest: ready.payload_digest().into()
                    },
                    &ImageIdentity {
                        reference: FIXTURE_IMAGE.into(),
                        id: FIXTURE_IMAGE_ID.into()
                    }
                )
                .is_err()
        );
        let identity = (
            ready.review().input_digest.clone(),
            ready.payload_digest().to_owned(),
        );
        if let Some(last) = previous.replace(identity.clone()) {
            assert_eq!(last, identity);
        }
        println!("restart pass {attempt}");
        let ids = crate::mutation::discover(&project)
            .candidates
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>();
        let plan = Coordinator::prepare_imported_mutation(
            &registry,
            &project,
            ready.runner(crate::unittest::Discovery::ProjectRoot, &artifacts),
            &ids,
        )
        .unwrap();
        let auth = MutationAuthorizations::default();
        auth.record_native_approval(&plan).unwrap();
        let coordinator = Coordinator::default();
        let approved = coordinator.admit_mutation(&auth, &plan).unwrap();
        let (progress, _) = watch::channel(Progress::default());
        let report = approved
            .execute(&docker, &registry, requests.clone(), progress)
            .await
            .unwrap();
        if !report.cleanup_verified || !registry.pending().unwrap().is_empty() {
            panic!(
                "consumer recovery retained at {:?}: {report:?}",
                temporary.keep()
            )
        }
        println!(
            "experiment {} input {} payload {}",
            report.id,
            ready.review().input_digest,
            ready.payload_digest()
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
        assert_eq!(
            std::fs::read_to_string(source.path().join("subject.mjs")).unwrap(),
            subject
        );
        assert!(!source.path().join("node_modules").exists());
        assert!(
            registry
                .investigation_report(report.id)
                .unwrap()
                .unwrap()
                .findings
                .iter()
                .any(|f| f.rule == crate::intelligence::Rule::DetectedMutation)
        );
        assert_eq!(inventory::inventory(source.path()), before);
    }
}

#[path = "../tests/support/inventory.rs"]
mod inventory;
