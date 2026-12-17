//! Supervision for trusted, explicitly configured internal processes.

#[cfg(windows)]
mod windows;

#[cfg(any(windows, test))]
mod dependency_transfer;
#[cfg(any(windows, test))]
use dependency_transfer::DependencyTransfer;

use serde::Serialize;
use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use thiserror::Error;
use tokio::sync::watch;

pub const MAX_OUTPUT_BYTES_PER_STREAM: usize = 64 * 1024;
#[cfg(windows)]
const POLL_INTERVAL: Duration = Duration::from_millis(15);
#[cfg(windows)]
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct RunId(pub u32);

#[derive(Debug)]
pub struct ExecutionSpec {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub working_directory: PathBuf,
    pub environment: Vec<(OsString, OsString)>,
}

#[derive(Clone, Copy, Debug)]
pub struct ExecutionLimits {
    pub timeout: Duration,
    pub output_bytes_per_stream: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            output_bytes_per_stream: 16 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    Running,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminationReason {
    Exited,
    TimedOut,
    Cancelled,
    ExecutionError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProcessCleanup {
    NotStarted,
    Verified,
    Unverified,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessOutput {
    pub stream: OutputStream,
    pub text: String,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionResult {
    pub reason: TerminationReason,
    pub exit_code: Option<i32>,
    pub error: Option<ExecutionError>,
    pub cleanup: ProcessCleanup,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSnapshot {
    pub id: RunId,
    pub state: RunState,
    pub elapsed_ms: u64,
    pub output: [ProcessOutput; 2],
    pub result: Option<ExecutionResult>,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionError {
    #[error("An absolute executable path is required.")]
    InvalidExecutable,
    #[error("The working directory must be an existing absolute directory.")]
    InvalidWorkingDirectory,
    #[error("The argument encoding or command-line size is invalid.")]
    InvalidArguments,
    #[error("The supplied environment is invalid.")]
    InvalidEnvironment,
    #[error("The requested execution limits are out of range.")]
    InvalidLimits,
    #[error("Execution requires an active asynchronous runtime.")]
    RuntimeUnavailable,
    #[error("A disposable fixture workspace could not be created.")]
    WorkspaceUnavailable,
    #[error("The disposable fixture workspace could not be removed.")]
    WorkspaceCleanupFailed,
    #[error("Required process-tree supervision is unavailable.")]
    SupervisionUnavailable,
    #[error("The supervised process could not be started.")]
    SpawnFailed,
    #[error("The process status could not be read.")]
    WaitFailed,
    #[error("A process output stream could not be captured.")]
    OutputFailed,
    #[error("The dependency bundle exceeded its receiving byte limit.")]
    DependencyTransferLimit,
    #[error("The dependency bundle could not be staged.")]
    DependencyTransferFailed,
    #[error("The dependency bundle transfer exceeded its deadline.")]
    DependencyTransferTimedOut,
    #[error("Termination of the process tree could not be verified.")]
    CleanupUnverified,
}

impl ExecutionResult {
    fn error(error: ExecutionError) -> Self {
        Self {
            reason: TerminationReason::ExecutionError,
            exit_code: None,
            error: Some(error),
            cleanup: ProcessCleanup::NotStarted,
        }
    }

    #[cfg(windows)]
    fn terminated(reason: TerminationReason, exit_code: Option<i32>) -> Self {
        Self {
            reason,
            exit_code,
            error: None,
            cleanup: ProcessCleanup::NotStarted,
        }
    }
}

#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    truncated: bool,
}

impl Buffer {
    #[cfg(windows)]
    fn append(&mut self, bytes: &[u8], limit: usize) {
        let accepted = bytes.len().min(limit - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..accepted]);
        self.truncated |= accepted < bytes.len();
    }

    fn output(&self, stream: OutputStream) -> ProcessOutput {
        ProcessOutput {
            stream,
            text: String::from_utf8_lossy(&self.bytes).into_owned(),
            truncated: self.truncated,
        }
    }
}

#[derive(Default)]
struct Capture {
    streams: [Buffer; 2],
    terminal: Option<(ExecutionResult, u64)>,
    #[cfg(windows)]
    dependency_bundle: Option<tempfile::NamedTempFile>,
}

fn lock(capture: &Mutex<Capture>) -> MutexGuard<'_, Capture> {
    capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Completion {
    begin: Instant,
    capture: Arc<Mutex<Capture>>,
    done: watch::Sender<bool>,
}

impl Completion {
    fn publish(&self, result: ExecutionResult) {
        lock(&self.capture)
            .terminal
            .get_or_insert((result, millis(self.begin.elapsed())));
        self.done.send_replace(true);
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        let mut result = ExecutionResult::error(ExecutionError::SupervisionUnavailable);
        result.cleanup = ProcessCleanup::Unverified;
        self.publish(result);
    }
}

pub struct Run {
    id: RunId,
    begin: Instant,
    capture: Arc<Mutex<Capture>>,
    cancel: watch::Sender<bool>,
    done: watch::Receiver<bool>,
}

impl Run {
    pub fn snapshot(&self) -> RunSnapshot {
        let capture = lock(&self.capture);
        let (state, result, elapsed_ms) = match capture.terminal {
            Some((result, elapsed_ms)) => (RunState::Finished, Some(result), elapsed_ms),
            None => (RunState::Running, None, millis(self.begin.elapsed())),
        };
        RunSnapshot {
            id: self.id,
            state,
            result,
            elapsed_ms,
            output: [
                capture.streams[0].output(OutputStream::Stdout),
                capture.streams[1].output(OutputStream::Stderr),
            ],
        }
    }

    pub fn is_finished(&self) -> bool {
        *self.done.borrow()
    }

    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }

    pub async fn wait(&self) -> RunSnapshot {
        let mut done = self.done.clone();
        let _ = done.wait_for(|complete| *complete).await;
        self.snapshot()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn start(
    id: RunId,
    spec: ExecutionSpec,
    limits: ExecutionLimits,
) -> Result<Run, ExecutionError> {
    start_with_workspace(id, spec, limits, None)
}

pub(crate) fn start_with_workspace(
    id: RunId,
    spec: ExecutionSpec,
    limits: ExecutionLimits,
    workspace: Option<tempfile::TempDir>,
) -> Result<Run, ExecutionError> {
    start_inner(
        id,
        spec,
        limits,
        workspace,
        #[cfg(windows)]
        None,
    )
}

#[cfg(windows)]
#[allow(dead_code)] // Internal provisioning caller will supply registered staging storage.
pub(crate) fn start_dependency_transfer(
    id: RunId,
    spec: ExecutionSpec,
    limits: ExecutionLimits,
    staging: tempfile::NamedTempFile,
    byte_limit: u64,
    transfer_timeout: Duration,
) -> Result<Run, ExecutionError> {
    let transfer = DependencyTransfer::new(staging, byte_limit, transfer_timeout, limits.timeout)?;
    start_inner(id, spec, limits, None, Some(transfer))
}

#[cfg(windows)]
#[allow(dead_code)] // Consumed by provisioning bundle verification.
pub(crate) fn take_dependency_bundle(run: &Run) -> Option<tempfile::NamedTempFile> {
    let mut capture = lock(&run.capture);
    capture.terminal?;
    capture.dependency_bundle.take()
}

fn start_inner(
    id: RunId,
    spec: ExecutionSpec,
    limits: ExecutionLimits,
    workspace: Option<tempfile::TempDir>,
    #[cfg(windows)] transfer: Option<DependencyTransfer>,
) -> Result<Run, ExecutionError> {
    if !spec.executable.is_absolute() {
        return Err(ExecutionError::InvalidExecutable);
    }
    if !(Duration::from_millis(10)..=Duration::from_secs(300)).contains(&limits.timeout)
        || !(1..=MAX_OUTPUT_BYTES_PER_STREAM).contains(&limits.output_bytes_per_stream)
    {
        return Err(ExecutionError::InvalidLimits);
    }

    let runtime =
        tokio::runtime::Handle::try_current().map_err(|_| ExecutionError::RuntimeUnavailable)?;
    let begin = Instant::now();
    let capture = Arc::new(Mutex::new(Capture::default()));
    let (cancel, requests) = watch::channel(false);
    let (complete, done) = watch::channel(false);
    let completion = Completion {
        begin,
        capture: Arc::clone(&capture),
        done: complete,
    };
    runtime.spawn(async move {
        let mut result = supervise(
            spec,
            limits,
            begin,
            requests,
            Arc::clone(&completion.capture),
            #[cfg(windows)]
            transfer,
        )
        .await;
        if let Some(workspace) = workspace
            && workspace.close().is_err()
            && result.error.is_none()
        {
            result.error = Some(ExecutionError::WorkspaceCleanupFailed);
        }
        completion.publish(result);
    });
    Ok(Run {
        id,
        begin,
        capture,
        cancel,
        done,
    })
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

#[cfg(windows)]
async fn supervise(
    spec: ExecutionSpec,
    limits: ExecutionLimits,
    begin: Instant,
    mut cancel: watch::Receiver<bool>,
    capture: Arc<Mutex<Capture>>,
    transfer: Option<DependencyTransfer>,
) -> ExecutionResult {
    if *cancel.borrow() {
        return ExecutionResult::terminated(TerminationReason::Cancelled, None);
    }
    let deadline = begin + limits.timeout;
    let queued_cancel = cancel.clone();
    let launch = tokio::task::spawn_blocking(move || {
        if *queued_cancel.borrow() {
            return Err(ExecutionResult::terminated(
                TerminationReason::Cancelled,
                None,
            ));
        }
        if Instant::now() >= deadline {
            return Err(ExecutionResult::terminated(
                TerminationReason::TimedOut,
                None,
            ));
        }
        windows::Process::spawn(&spec).map_err(ExecutionResult::error)
    });
    let (process, stdout, stderr) = match launch.await {
        Ok(Ok(process)) => process,
        Ok(Err(result)) => return result,
        Err(_) => return ExecutionResult::error(ExecutionError::SupervisionUnavailable),
    };
    let stderr_capture = Arc::clone(&capture);
    let stderr_reader = tokio::task::spawn_blocking(move || {
        drain(stderr, 1, limits.output_bytes_per_stream, &stderr_capture)
    });
    let transfer_deadline = transfer.as_ref().map(|transfer| begin + transfer.timeout());
    let stdout_capture = Arc::clone(&capture);
    let mut stdout_reader =
        tokio::task::spawn_blocking(move || match (transfer, transfer_deadline) {
            (Some(transfer), Some(deadline)) => transfer.receive(stdout, deadline).map(Some),
            _ => drain(stdout, 0, limits.output_bytes_per_stream, &stdout_capture)
                .map(|()| None)
                .map_err(|_| ExecutionError::OutputFailed),
        });
    let mut stdout_result = None;

    let mut result = loop {
        if let Some(transfer_deadline) = transfer_deadline
            && stdout_result.is_none()
        {
            if stdout_reader.is_finished() {
                let output = (&mut stdout_reader)
                    .await
                    .unwrap_or(Err(ExecutionError::OutputFailed));
                let error = output.as_ref().err().copied();
                stdout_result = Some(output);
                if error == Some(ExecutionError::DependencyTransferTimedOut) {
                    break ExecutionResult::terminated(TerminationReason::TimedOut, None);
                }
                if let Some(error) = error {
                    break ExecutionResult::error(error);
                }
            } else if Instant::now() >= transfer_deadline {
                break ExecutionResult::terminated(TerminationReason::TimedOut, None);
            }
        }
        // Once an exit is observable it takes priority over a concurrent cancel or deadline.
        match process.exit_code() {
            Ok(Some(0)) if transfer_deadline.is_some() && stdout_result.is_none() => {}
            Ok(Some(code)) => {
                break ExecutionResult::terminated(TerminationReason::Exited, Some(code));
            }
            Err(error) => break ExecutionResult::error(error),
            Ok(None) => {}
        }
        if *cancel.borrow() {
            break ExecutionResult::terminated(TerminationReason::Cancelled, None);
        }
        if Instant::now() >= deadline {
            break ExecutionResult::terminated(TerminationReason::TimedOut, None);
        }
        tokio::select! {
            _ = cancel.changed() => {}
            _ = tokio::time::sleep_until((Instant::now() + POLL_INTERVAL).min(deadline).into()) => {}
        }
    };

    let cleanup_deadline = tokio::time::Instant::now() + CLEANUP_TIMEOUT;
    result.cleanup = if verify_empty_job(&process, cleanup_deadline).await {
        ProcessCleanup::Verified
    } else {
        result.error = Some(ExecutionError::CleanupUnverified);
        ProcessCleanup::Unverified
    };
    // KILL_ON_JOB_CLOSE is also the fallback when the accounting query fails.
    drop(process);
    if !matches!(
        tokio::time::timeout_at(cleanup_deadline, stderr_reader).await,
        Ok(Ok(Ok(())))
    ) && result.error.is_none()
    {
        result.error = Some(ExecutionError::OutputFailed);
    }
    let stdout_result = match stdout_result {
        Some(output) => output,
        None => match tokio::time::timeout_at(cleanup_deadline, stdout_reader).await {
            Ok(Ok(output)) => output,
            _ => Err(ExecutionError::OutputFailed),
        },
    };
    match stdout_result {
        Ok(Some(bundle))
            if result.exit_code == Some(0)
                && result.error.is_none()
                && result.cleanup == ProcessCleanup::Verified =>
        {
            lock(&capture).dependency_bundle = Some(bundle);
        }
        Err(error) if result.error.is_none() => result.error = Some(error),
        _ => {}
    }
    result
}

#[cfg(windows)]
async fn verify_empty_job(process: &windows::Process, deadline: tokio::time::Instant) -> bool {
    match process.active_processes() {
        Ok(0) => return true,
        Ok(_) => {
            if process.terminate().is_err() {
                return false;
            }
        }
        Err(_) => return false,
    }
    loop {
        match process.active_processes() {
            Ok(0) => return true,
            Ok(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(POLL_INTERVAL).await
            }
            _ => return false,
        }
    }
}

#[cfg(windows)]
fn drain(
    mut reader: impl std::io::Read,
    index: usize,
    limit: usize,
    capture: &Mutex<Capture>,
) -> std::io::Result<()> {
    let mut chunk = [0; 4096];
    loop {
        let count = match reader.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let mut data = lock(capture);
        if data.terminal.is_some() {
            return Ok(());
        }
        data.streams[index].append(&chunk[..count], limit);
    }
}

#[cfg(not(windows))]
async fn supervise(
    _spec: ExecutionSpec,
    _limits: ExecutionLimits,
    _begin: Instant,
    _cancel: watch::Receiver<bool>,
    _capture: Arc<Mutex<Capture>>,
) -> ExecutionResult {
    ExecutionResult::error(ExecutionError::SupervisionUnavailable)
}
