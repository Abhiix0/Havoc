#![cfg(windows)]

use std::{
    fs,
    process::{Command, Stdio},
};

#[test]
fn baseline_uses_owned_code_and_an_empty_disposable_workspace() {
    let imported = tempfile::tempdir().unwrap();
    let disposable = tempfile::tempdir().unwrap();
    let decoy = imported.path().join("havoc-fixture.exe");
    let manifest = imported.path().join("package.json");
    fs::write(&decoy, b"untrusted executable decoy").unwrap();
    fs::write(&manifest, b"untrusted manifest decoy").unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_havoc-fixture"))
        .args(["--baseline-probe", "success"])
        .current_dir(imported.path())
        .env_clear()
        .env("TEMP", disposable.path())
        .env("TMP", disposable.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    let snapshot: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(snapshot["outcome"], "passed");
    assert_eq!(snapshot["run"]["result"]["cleanup"], "verified");
    assert!(
        snapshot["run"]["output"][0]["text"]
            .as_str()
            .unwrap()
            .contains("empty workspace")
    );
    assert_eq!(fs::read(decoy).unwrap(), b"untrusted executable decoy");
    assert_eq!(fs::read(manifest).unwrap(), b"untrusted manifest decoy");
    assert_eq!(fs::read_dir(imported.path()).unwrap().count(), 2);
    assert_eq!(fs::read_dir(disposable.path()).unwrap().count(), 0);
}

#[test]
fn actual_baselines_distinguish_failure_and_timeout() {
    let disposable = tempfile::tempdir().unwrap();
    for (scenario, outcome) in [("failure", "failed"), ("timeout", "timedOut")] {
        let result = Command::new(env!("CARGO_BIN_EXE_havoc-fixture"))
            .args(["--baseline-probe", scenario])
            .env_clear()
            .env("TEMP", disposable.path())
            .env("TMP", disposable.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(result.status.success());
        let snapshot: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(snapshot["outcome"], outcome);
        assert_eq!(snapshot["run"]["result"]["cleanup"], "verified");
    }
}
