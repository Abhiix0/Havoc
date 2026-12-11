use havoc_core::execution::{ExecutionError, ExecutionLimits, ExecutionSpec, RunId, execute};
use std::path::Path;

fn fixture(root: &Path, scenario: &str) -> ExecutionSpec {
    ExecutionSpec {
        executable: env!("CARGO_BIN_EXE_havoc-fixture").into(),
        args: vec![scenario.into()],
        working_directory: root.to_owned(),
        environment: Vec::new(),
    }
}

#[tokio::test]
async fn captures_stdout_and_stderr_and_preserves_exit_status() {
    let root = tempfile::tempdir().unwrap();
    let report = execute(
        RunId(1),
        fixture(root.path(), "success"),
        ExecutionLimits::default(),
    )
    .await
    .unwrap();
    assert_eq!(report.exit_code, Some(0));
    assert!(report.output[0].text.contains("Fixture completed."));
    assert!(report.output[1].text.contains("Fixture diagnostic."));
}

#[tokio::test]
async fn nonzero_exit_is_a_process_result() {
    let root = tempfile::tempdir().unwrap();
    let report = execute(
        RunId(2),
        fixture(root.path(), "failure"),
        ExecutionLimits::default(),
    )
    .await
    .unwrap();
    assert_eq!(report.exit_code, Some(7));
    assert!(report.output[1].text.contains("exited with code 7"));
}

#[tokio::test]
async fn reports_a_missing_executable() {
    let root = tempfile::tempdir().unwrap();
    let mut spec = fixture(root.path(), "success");
    spec.executable = root.path().join("missing.exe");
    assert_eq!(
        execute(RunId(3), spec, ExecutionLimits::default())
            .await
            .unwrap_err(),
        ExecutionError::SpawnFailed
    );
}

#[tokio::test]
async fn rejects_invalid_working_directory() {
    let root = tempfile::tempdir().unwrap();
    let spec = fixture(&root.path().join("missing"), "success");
    assert_eq!(
        execute(RunId(4), spec, ExecutionLimits::default())
            .await
            .unwrap_err(),
        ExecutionError::InvalidWorkingDirectory
    );
}
