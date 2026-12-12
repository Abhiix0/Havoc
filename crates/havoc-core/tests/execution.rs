#![cfg(windows)]

use havoc_core::execution::{
    ExecutionError, ExecutionLimits, ExecutionSpec, ProcessCleanup, Run, RunId, RunSnapshot,
    RunState, TerminationReason, start,
};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

fn fixture(root: &Path, scenario: &str) -> ExecutionSpec {
    ExecutionSpec {
        executable: env!("CARGO_BIN_EXE_havoc-fixture").into(),
        args: vec![scenario.into()],
        working_directory: root.to_owned(),
        environment: Vec::new(),
    }
}

async fn report(spec: ExecutionSpec, limits: ExecutionLimits) -> RunSnapshot {
    start(RunId(1), spec, limits).unwrap().wait().await
}

#[tokio::test]
async fn captures_stdout_and_stderr_and_preserves_exit_status() {
    let root = tempfile::tempdir().unwrap();
    let report = report(fixture(root.path(), "success"), ExecutionLimits::default()).await;
    assert_eq!(report.result.unwrap().exit_code, Some(0));
    assert_eq!(report.result.unwrap().cleanup, ProcessCleanup::Verified);
    assert!(report.output[0].text.contains("Fixture completed."));
    assert!(report.output[1].text.contains("Fixture diagnostic."));
}

#[tokio::test]
async fn nonzero_exit_is_a_process_result() {
    let root = tempfile::tempdir().unwrap();
    let report = report(fixture(root.path(), "failure"), ExecutionLimits::default()).await;
    assert_eq!(report.result.unwrap().exit_code, Some(7));
    assert_eq!(report.result.unwrap().reason, TerminationReason::Exited);
}

#[tokio::test]
async fn reports_a_missing_executable() {
    let root = tempfile::tempdir().unwrap();
    let mut spec = fixture(root.path(), "success");
    spec.executable = root.path().join("missing.exe");
    assert_eq!(
        report(spec, ExecutionLimits::default())
            .await
            .result
            .unwrap()
            .error,
        Some(ExecutionError::SpawnFailed)
    );
}

#[tokio::test]
async fn rejects_invalid_working_directory() {
    let root = tempfile::tempdir().unwrap();
    let spec = fixture(&root.path().join("missing"), "success");
    assert_eq!(
        report(spec, ExecutionLimits::default())
            .await
            .result
            .unwrap()
            .error,
        Some(ExecutionError::InvalidWorkingDirectory)
    );
}

#[tokio::test]
async fn drains_both_high_volume_streams_with_bounded_capture() {
    let root = tempfile::tempdir().unwrap();
    let limits = ExecutionLimits {
        output_bytes_per_stream: 1024,
        ..ExecutionLimits::default()
    };
    let report = report(fixture(root.path(), "volume"), limits).await;
    assert_eq!(report.result.unwrap().exit_code, Some(0));
    assert_eq!(report.output[0].text, "o".repeat(1024));
    assert_eq!(report.output[1].text, "e".repeat(1024));
    assert!(report.output.iter().all(|stream| stream.truncated));
}

#[tokio::test]
async fn decodes_malformed_utf8_without_losing_the_tail() {
    let root = tempfile::tempdir().unwrap();
    let report = report(
        fixture(root.path(), "invalid-utf8"),
        ExecutionLimits::default(),
    )
    .await;
    assert_eq!(report.output[0].text, "valid\u{fffd}tail");
    assert!(!report.output[0].truncated);
}

#[tokio::test]
async fn preserves_argv_without_a_shell_and_uses_an_explicit_environment() {
    let root = tempfile::tempdir().unwrap();
    let mut spec = fixture(root.path(), "args");
    let arguments = [
        "",
        "a & b | c",
        "slash\\",
        "quoted \"inner\"\\",
        "Unicode 試験",
    ];
    spec.args.extend(arguments.iter().map(Into::into));
    spec.environment
        .push(("HAVOC_TEST_MARKER".into(), "explicit".into()));
    let output = &report(spec, ExecutionLimits::default()).await.output[0].text;
    for argument in arguments {
        assert!(output.contains(&format!("{argument:?}")));
    }
    assert!(output.contains("Test marker set: true"));
    assert!(output.contains("Inherited PATH set: false"));
}

async fn wait_for_text(run: &Run, text: &str) -> String {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let snapshot = run.snapshot();
            if snapshot.output[0].text.contains(text) {
                return snapshot.output[0].text.clone();
            }
            assert!(snapshot.result.is_none(), "{:?}", snapshot.result);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

async fn descendant(run: &Run) -> OwnedHandle {
    let pid = wait_for_text(run, "child pid: ")
        .await
        .lines()
        .find_map(|line| {
            line.strip_prefix("child pid: ")
                .and_then(|pid| pid.parse::<u32>().ok())
        })
        .unwrap();
    // SAFETY: OpenProcess returns a new synchronization handle for the fixture's reported PID.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!handle.is_null());
    // SAFETY: ownership transfers from the successful OpenProcess call.
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

fn assert_terminated(child: &OwnedHandle) {
    // SAFETY: the synchronization handle targets the specific process opened before termination.
    assert_eq!(
        unsafe { WaitForSingleObject(child.as_raw_handle(), 2500) },
        WAIT_OBJECT_0
    );
}

#[tokio::test]
async fn cancels_incrementally_visible_output_and_terminates_descendants() {
    let root = tempfile::tempdir().unwrap();
    let run = start(
        RunId(2),
        fixture(root.path(), "descendant"),
        ExecutionLimits::default(),
    )
    .unwrap();
    let child = descendant(&run).await;
    assert_eq!(run.snapshot().state, RunState::Running);
    run.cancel();
    let result = run.wait().await.result.unwrap();
    assert_eq!(result.reason, TerminationReason::Cancelled);
    assert_eq!(result.cleanup, ProcessCleanup::Verified);
    assert_terminated(&child);
}

#[tokio::test]
async fn timeout_terminates_descendants() {
    let root = tempfile::tempdir().unwrap();
    let limits = ExecutionLimits {
        timeout: Duration::from_secs(2),
        ..ExecutionLimits::default()
    };
    let run = start(RunId(3), fixture(root.path(), "descendant"), limits).unwrap();
    let child = descendant(&run).await;
    let result = run.wait().await.result.unwrap();
    assert_eq!(result.reason, TerminationReason::TimedOut);
    assert_eq!(result.cleanup, ProcessCleanup::Verified);
    assert_terminated(&child);
}

#[tokio::test]
async fn dropping_a_running_supervisor_terminates_owned_descendants() {
    let root = tempfile::tempdir().unwrap();
    let run = start(
        RunId(4),
        fixture(root.path(), "descendant"),
        ExecutionLimits::default(),
    )
    .unwrap();
    let child = descendant(&run).await;
    drop(run);
    // The current-thread runtime must keep running while the Windows handle is waited on.
    tokio::task::spawn_blocking(move || assert_terminated(&child))
        .await
        .unwrap();
}

#[tokio::test]
async fn repeated_execution_and_racing_cancellation_publish_one_terminal_result() {
    let root = tempfile::tempdir().unwrap();
    for id in 1..=8 {
        let run = start(
            RunId(id),
            fixture(root.path(), "success"),
            ExecutionLimits::default(),
        )
        .unwrap();
        tokio::task::yield_now().await;
        run.cancel();
        let snapshot = run.wait().await;
        let result = snapshot.result.unwrap();
        assert!(matches!(
            result.reason,
            TerminationReason::Exited | TerminationReason::Cancelled
        ));
        assert_ne!(result.cleanup, ProcessCleanup::Unverified);
        run.cancel();
        assert_eq!(run.wait().await.result, Some(result));
        assert_eq!(run.snapshot().elapsed_ms, snapshot.elapsed_ms);
    }
}

#[test]
fn disposing_the_runtime_closes_the_job_and_does_not_claim_verified_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let (run, child) = runtime.block_on(async {
        let run = start(
            RunId(5),
            fixture(directory.path(), "descendant"),
            ExecutionLimits::default(),
        )
        .unwrap();
        let child = descendant(&run).await;
        (run, child)
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
    assert_terminated(&child);
    let snapshot = run.snapshot();
    assert_eq!(snapshot.state, RunState::Finished);
    assert_eq!(snapshot.result.unwrap().cleanup, ProcessCleanup::Unverified);
}

#[test]
fn a_run_that_expires_in_the_blocking_queue_does_not_start() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (release, wait) = std::sync::mpsc::channel();
        let (ready, blocked) = tokio::sync::oneshot::channel();
        let occupant = tokio::task::spawn_blocking(move || {
            ready.send(()).unwrap();
            wait.recv().unwrap();
        });
        blocked.await.unwrap();
        let limits = ExecutionLimits {
            timeout: Duration::from_millis(30),
            ..ExecutionLimits::default()
        };
        let run = start(RunId(6), fixture(directory.path(), "success"), limits).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        release.send(()).unwrap();
        occupant.await.unwrap();
        let snapshot = run.wait().await;
        let result = snapshot.result.unwrap();
        assert_eq!(result.reason, TerminationReason::TimedOut);
        assert_eq!(result.cleanup, ProcessCleanup::NotStarted);
        assert!(snapshot.output.iter().all(|output| output.text.is_empty()));
    });
}
