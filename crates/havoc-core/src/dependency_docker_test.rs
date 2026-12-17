use super::*;
use crate::{
    dependency_lock::bundle::{ExpectedFile, verify_into_staging},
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
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires Docker Desktop and the pinned Python image"]
async fn offline_dependency_installation_streams_and_verifies_the_payload() {
    let temporary = tempfile::tempdir().unwrap();
    let registry = Registry::open(temporary.path()).unwrap();
    let docker = Docker::open(&registry).unwrap();
    let expected = [
        (
            "example-1.0.dist-info/METADATA",
            73,
            "a7db0ec394cc0a42953d37faea4cc1df248a648523e5be1c525d7fa79019e1c8",
        ),
        (
            "example-1.0.dist-info/RECORD",
            271,
            "09ac927b34d14a7c0bb71062c14b0182225999db49a7368234673a9410ac669c",
        ),
        (
            "example-1.0.dist-info/WHEEL",
            59,
            "242557f73f15fa3b36695e6a9904761377e20acf98bb7bcf3bdd5c08198ed493",
        ),
        (
            "example/__init__.py",
            40,
            "fddc9443ba55e68a099c770263cacc5549c4c1171dec8f4b5e274ff6efae8b14",
        ),
    ]
    .into_iter()
    .map(|(path, size, sha256)| {
        (
            path.to_owned(),
            ExpectedFile {
                size,
                sha256: decode_hex(sha256).try_into().unwrap(),
            },
        )
    })
    .collect::<BTreeMap<_, _>>();
    let wheel = decode_hex(WHEEL);
    let identity = [7; 32];
    let input_digest = "07".repeat(32);
    let script = concat!(
        include_str!("wheel_inspector.py"),
        "\n",
        include_str!("wheel_provisioner.py")
    );
    let control = serde_json::to_vec(&serde_json::json!({
        "python": "3.12.16",
        "input": input_digest,
        "roots": ["example==1.0"],
        "wheels": [{"name":"example", "version":"1.0", "sha256":crate::source::hash(&wheel)}],
    }))
    .unwrap();
    let record = registry.reserve().unwrap();
    let outcome = async {
        let stage = registry.reserve_dependency_staging(record.id, &input_digest)?;
        let snapshot = registry.snapshots().create_owned_payload(
            record.snapshot,
            record.owner,
            ProjectScope {
                id: ResourceId::new(),
                kind: ScopeKind::Fixture,
            },
            &[
                ("provision.py", script.as_bytes()),
                ("plan.json", &control),
                ("example-1.0-py3-none-any.whl", &wheel),
            ],
        )?;
        registry.prepared(record.id)?;
        let image = ImageIdentity {
            reference: FIXTURE_IMAGE.into(),
            id: FIXTURE_IMAGE_ID.into(),
        };
        let args = ["-I", "-B", "-u", "/workspace/provision.py"].map(str::to_owned);
        let mut output = DependencyOutput {
            staging: Some(
                tempfile::NamedTempFile::new_in(&stage).map_err(|_| IsolationError::Control)?,
            ),
            received: None,
        };
        let (_cancel, mut requests) = watch::channel(false);
        let result = docker
            .run_container(
                &registry,
                Target {
                    id: record.id,
                    spec: ContainerSpec {
                        image: &image,
                        executable: "/usr/local/bin/python3",
                        arguments: &args,
                        limits: ResourceLimits {
                            cpu_millis: 500,
                            memory_mib: 256,
                            pids: 16,
                            tmp_mib: 32,
                            timeout_ms: 20_000,
                            output_bytes: 16 * 1024,
                        },
                    },
                    deadline: None,
                    dependency_output: Some(&mut output),
                },
                &mut requests,
                || {
                    let (current, path) = registry
                        .snapshots()
                        .owned_payload(record.snapshot, record.owner)?;
                    if current.identity != snapshot.identity {
                        return Err(IsolationError::Ownership);
                    }
                    Ok(path)
                },
                || Ok(()),
            )
            .await?;
        if result.outcome == Outcome::Passed {
            let file = output.received.take().ok_or(IsolationError::Control)?;
            let reader = file.reopen().map_err(|_| IsolationError::Control)?;
            let verified =
                verify_into_staging(reader, &identity, &expected, &stage).map_err(|error| {
                    eprintln!("Bundle verification failed: {error}");
                    IsolationError::Control
                })?;
            registry.publish_dependency_payload(record.id, verified)?;
        }
        Ok::<_, IsolationError>(result)
    }
    .await;
    // Convert the controlled test result through the same cleanup path as
    // other workloads, including validation failures and ambiguous creation.
    let result = docker.finish(&registry, record.id, outcome).await;
    if !result.cleanup_verified {
        let path = temporary.keep();
        panic!(
            "Provisioning recovery retained at {}: {result:?}",
            path.display()
        );
    }
    assert_eq!(result.outcome, Outcome::Passed, "{result:?}");
    assert!(registry.pending().unwrap().is_empty());
    let published = registry
        .db()
        .unwrap()
        .query_row(
            "SELECT payload_digest IS NOT NULL FROM dependency_payloads WHERE resource_id=?1",
            [record.id.to_string()],
            |row| row.get::<_, bool>(0),
        )
        .unwrap();
    assert!(published);
}
