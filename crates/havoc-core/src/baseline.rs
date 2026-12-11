//! Deterministic development fixtures. Imported projects never enter this module.

use crate::execution::{
    self, ExecutionError, ExecutionLimits, ExecutionResult, Run, RunId, RunSnapshot,
    TerminationReason,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    process::{Command, ExitCode, Stdio},
    thread,
    time::Duration,
};

const FIXTURE_FLAG: &str = "--havoc-controlled-fixture";
const CHILD_FLAG: &str = "--havoc-controlled-child";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scenario {
    Success,
    Failure,
    Delayed,
    Mixed,
    HighVolume,
    Descendants,
    Timeout,
}

impl Scenario {
    pub const ALL: [Self; 7] = [
        Self::Success,
        Self::Failure,
        Self::Delayed,
        Self::Mixed,
        Self::HighVolume,
        Self::Descendants,
        Self::Timeout,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Delayed => "delayed",
            Self::Mixed => "mixed",
            Self::HighVolume => "highVolume",
            Self::Descendants => "descendants",
            Self::Timeout => "timeout",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "Successful exit",
            Self::Failure => "Nonzero exit",
            Self::Delayed => "Delayed completion",
            Self::Mixed => "Mixed stdout and stderr",
            Self::HighVolume => "High-volume output",
            Self::Descendants => "Child-process cleanup",
            Self::Timeout => "Execution timeout",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BaselineOutcome {
    Passed,
    Failed,
    TimedOut,
    Cancelled,
    ExecutionError,
}

impl From<ExecutionResult> for BaselineOutcome {
    fn from(result: ExecutionResult) -> Self {
        if result.error.is_some() {
            return Self::ExecutionError;
        }
        match (result.reason, result.exit_code) {
            (TerminationReason::Exited, Some(0)) => Self::Passed,
            (TerminationReason::Exited, Some(_)) => Self::Failed,
            (TerminationReason::TimedOut, _) => Self::TimedOut,
            (TerminationReason::Cancelled, _) => Self::Cancelled,
            _ => Self::ExecutionError,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BaselineSnapshot {
    pub scenario: Scenario,
    pub run: RunSnapshot,
    pub outcome: Option<BaselineOutcome>,
}

pub struct Baseline {
    scenario: Scenario,
    run: Run,
}

impl Baseline {
    pub fn snapshot(&self) -> BaselineSnapshot {
        self.with_outcome(self.run.snapshot())
    }

    pub fn is_finished(&self) -> bool {
        self.run.is_finished()
    }

    pub fn cancel(&self) {
        self.run.cancel();
    }

    pub async fn wait(&self) -> BaselineSnapshot {
        self.with_outcome(self.run.wait().await)
    }

    fn with_outcome(&self, run: RunSnapshot) -> BaselineSnapshot {
        BaselineSnapshot {
            scenario: self.scenario,
            outcome: run.result.map(Into::into),
            run,
        }
    }
}

pub fn start_fixture(id: RunId, scenario: Scenario) -> Result<Baseline, ExecutionError> {
    let executable = std::env::current_exe().map_err(|_| ExecutionError::InvalidExecutable)?;
    let temp = crate::project::ProjectRoot::open(&std::env::temp_dir())
        .map_err(|_| ExecutionError::WorkspaceUnavailable)?;
    let workspace = tempfile::Builder::new()
        .prefix("havoc-baseline-")
        .tempdir_in(temp.canonical_path())
        .map_err(|_| ExecutionError::WorkspaceUnavailable)?;
    let spec = execution::ExecutionSpec {
        executable,
        args: vec![FIXTURE_FLAG.into(), scenario.key().into()],
        working_directory: workspace.path().to_owned(),
        environment: Vec::new(),
    };
    let mut limits = ExecutionLimits::default();
    if scenario == Scenario::Timeout {
        limits.timeout = Duration::from_millis(450);
    }
    let run = execution::start_with_workspace(id, spec, limits, Some(workspace))?;
    Ok(Baseline { scenario, run })
}

/// Called before desktop startup. Only the internal fixed fixture arguments enter this path.
pub fn dispatch_fixture() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    match args.next()?.to_str()? {
        CHILD_FLAG => {
            if args.next().is_some() {
                return Some(ExitCode::from(2));
            }
            thread::sleep(Duration::from_secs(12));
            Some(ExitCode::SUCCESS)
        }
        FIXTURE_FLAG => {
            let scenario = args.next().and_then(|key| {
                Scenario::ALL
                    .into_iter()
                    .find(|scenario| key == scenario.key())
            });
            if args.next().is_some() {
                return Some(ExitCode::from(2));
            }
            Some(ExitCode::from(
                scenario
                    .and_then(|scenario| run_fixture(scenario).ok())
                    .unwrap_or(2),
            ))
        }
        _ => None,
    }
}

fn run_fixture(scenario: Scenario) -> io::Result<u8> {
    match scenario {
        Scenario::Success => {
            if std::fs::read_dir(".")?.next().is_some() {
                writeln!(io::stderr(), "Fixture workspace was not empty.")?;
                return Ok(2);
            }
            writeln!(io::stdout(), "Fixture completed in an empty workspace.")?;
        }
        Scenario::Failure => {
            writeln!(io::stderr(), "Fixture deliberately exited with code 7.")?;
            return Ok(7);
        }
        Scenario::Delayed | Scenario::Timeout => {
            writeln!(io::stdout(), "Fixture waiting.")?;
            thread::sleep(if scenario == Scenario::Timeout {
                Duration::from_secs(8)
            } else {
                Duration::from_millis(2200)
            });
            writeln!(io::stdout(), "Fixture delay completed.")?;
        }
        Scenario::Mixed => {
            writeln!(io::stdout(), "Fixture standard output.")?;
            thread::sleep(Duration::from_millis(500));
            writeln!(io::stderr(), "Fixture standard error output.")?;
        }
        Scenario::HighVolume => {
            let stderr = thread::spawn(|| fill(io::stderr().lock(), b'E'));
            let stdout = fill(io::stdout().lock(), b'O');
            stderr
                .join()
                .map_err(|_| io::Error::other("Fixture writer stopped"))??;
            stdout?;
        }
        Scenario::Descendants => {
            let mut child = Command::new(std::env::current_exe()?)
                .arg(CHILD_FLAG)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            writeln!(io::stdout(), "Owned child PID: {}", child.id())?;
            thread::sleep(Duration::from_secs(3));
            // An active child is left in the job to exercise cleanup after the root exits.
            let _ = child.try_wait()?;
            writeln!(io::stdout(), "Fixture parent completed.")?;
        }
    }
    Ok(0)
}

fn fill(mut stream: impl Write, byte: u8) -> io::Result<()> {
    for _ in 0..256 {
        stream.write_all(&[byte; 4096])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::ProcessCleanup;

    #[test]
    fn classifies_process_outcomes_and_cleanup_errors() {
        let outcomes = [
            (
                TerminationReason::Exited,
                Some(0),
                None,
                BaselineOutcome::Passed,
            ),
            (
                TerminationReason::Exited,
                Some(7),
                None,
                BaselineOutcome::Failed,
            ),
            (
                TerminationReason::TimedOut,
                None,
                None,
                BaselineOutcome::TimedOut,
            ),
            (
                TerminationReason::Cancelled,
                None,
                None,
                BaselineOutcome::Cancelled,
            ),
            (
                TerminationReason::Exited,
                Some(0),
                Some(ExecutionError::CleanupUnverified),
                BaselineOutcome::ExecutionError,
            ),
        ];
        for (reason, exit_code, error, expected) in outcomes {
            assert_eq!(
                BaselineOutcome::from(ExecutionResult {
                    reason,
                    exit_code,
                    error,
                    cleanup: ProcessCleanup::Verified
                }),
                expected
            );
        }
    }

    #[test]
    fn fixture_keys_match_the_serialized_allowlist() {
        for scenario in Scenario::ALL {
            assert_eq!(serde_json::to_value(scenario).unwrap(), scenario.key());
            assert_eq!(
                serde_json::from_value::<Scenario>(scenario.key().into()).unwrap(),
                scenario
            );
        }
        assert!(serde_json::from_value::<Scenario>("project".into()).is_err());
    }
}
