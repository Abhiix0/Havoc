use serde::Serialize;
use std::{ffi::OsString, path::PathBuf, process::Stdio, time::Instant};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt};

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
    pub output_bytes_per_stream: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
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
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessOutput {
    pub stream: OutputStream,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionResult {
    pub id: RunId,
    pub state: RunState,
    pub reason: TerminationReason,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub output: [ProcessOutput; 2],
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionError {
    #[error("The executable must have an absolute path.")]
    InvalidExecutable,
    #[error("The working directory must be an existing absolute directory.")]
    InvalidWorkingDirectory,
    #[error("The process could not be started.")]
    SpawnFailed,
    #[error("The process status could not be read.")]
    WaitFailed,
    #[error("A process output stream could not be read.")]
    OutputFailed,
}

pub async fn execute(
    id: RunId,
    spec: ExecutionSpec,
    limits: ExecutionLimits,
) -> Result<ExecutionResult, ExecutionError> {
    if !spec.executable.is_absolute() {
        return Err(ExecutionError::InvalidExecutable);
    }
    if !spec.working_directory.is_absolute()
        || !tokio::fs::metadata(&spec.working_directory)
            .await
            .is_ok_and(|metadata| metadata.is_dir())
    {
        return Err(ExecutionError::InvalidWorkingDirectory);
    }
    let start = Instant::now();
    let mut child = tokio::process::Command::new(spec.executable)
        .args(spec.args)
        .current_dir(spec.working_directory)
        .env_clear()
        .envs(spec.environment)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ExecutionError::SpawnFailed)?;
    let stdout = child.stdout.take().ok_or(ExecutionError::OutputFailed)?;
    let stderr = child.stderr.take().ok_or(ExecutionError::OutputFailed)?;
    let limit = limits.output_bytes_per_stream.min(64 * 1024);
    let (status, stdout, stderr) = tokio::try_join!(
        async { child.wait().await.map_err(|_| ExecutionError::WaitFailed) },
        capture(stdout, OutputStream::Stdout, limit),
        capture(stderr, OutputStream::Stderr, limit),
    )?;
    Ok(ExecutionResult {
        id,
        state: RunState::Finished,
        reason: TerminationReason::Exited,
        exit_code: status.code(),
        elapsed_ms: elapsed_ms(start),
        output: [stdout, stderr],
    })
}

fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
}

async fn capture(
    mut reader: impl AsyncRead + Unpin,
    stream: OutputStream,
    limit: usize,
) -> Result<ProcessOutput, ExecutionError> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut truncated = false;
    loop {
        let count = reader
            .read(&mut chunk)
            .await
            .map_err(|_| ExecutionError::OutputFailed)?;
        if count == 0 {
            break;
        }
        let accept = count.min(limit - bytes.len());
        bytes.extend_from_slice(&chunk[..accept]);
        truncated |= accept < count;
    }
    Ok(ProcessOutput {
        stream,
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}
