use std::{
    io::{self, Read, Seek, Write},
    time::{Duration, Instant},
};

use tempfile::NamedTempFile;

use super::ExecutionError;

// This bounds the receiving file even when the producer disregards its own quota.
const MAX_DEPENDENCY_BUNDLE_BYTES: u64 = 64 * 1024 * 1024;

pub(super) struct DependencyTransfer {
    staging: NamedTempFile,
    byte_limit: u64,
    timeout: Duration,
}

impl DependencyTransfer {
    pub(super) fn new(
        mut staging: NamedTempFile,
        byte_limit: u64,
        timeout: Duration,
        execution_timeout: Duration,
    ) -> Result<Self, ExecutionError> {
        if !(1..=MAX_DEPENDENCY_BUNDLE_BYTES).contains(&byte_limit)
            || !(Duration::from_millis(10)..=execution_timeout).contains(&timeout)
        {
            return Err(ExecutionError::InvalidLimits);
        }
        if !matches!(staging.as_file().metadata(), Ok(info) if info.len() == 0) {
            return Err(ExecutionError::DependencyTransferFailed);
        }
        staging
            .rewind()
            .map_err(|_| ExecutionError::DependencyTransferFailed)?;
        Ok(Self {
            staging,
            byte_limit,
            timeout,
        })
    }

    pub(super) fn timeout(&self) -> Duration {
        self.timeout
    }

    pub(super) fn receive(
        mut self,
        mut reader: impl Read,
        deadline: Instant,
    ) -> Result<NamedTempFile, ExecutionError> {
        let mut remaining = self.byte_limit;
        let mut buffer = [0; 8192];
        loop {
            if Instant::now() >= deadline {
                return Err(ExecutionError::DependencyTransferTimedOut);
            }
            let count = match reader.read(&mut buffer) {
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => 0,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(ExecutionError::DependencyTransferFailed),
            };
            if count == 0 {
                break;
            }
            if count as u64 > remaining {
                return Err(ExecutionError::DependencyTransferLimit);
            }
            self.staging
                .write_all(&buffer[..count])
                .map_err(|_| ExecutionError::DependencyTransferFailed)?;
            remaining -= count as u64;
        }
        self.staging
            .as_file()
            .sync_all()
            .map_err(|_| ExecutionError::DependencyTransferFailed)?;
        if Instant::now() >= deadline {
            return Err(ExecutionError::DependencyTransferTimedOut);
        }
        Ok(self.staging)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receive(
        staging: NamedTempFile,
        limit: u64,
        bytes: &[u8],
    ) -> Result<NamedTempFile, ExecutionError> {
        let timeout = Duration::from_secs(2);
        let transfer = DependencyTransfer::new(staging, limit, timeout, timeout)?;
        let deadline = Instant::now() + transfer.timeout();
        transfer.receive(bytes, deadline)
    }

    #[test]
    fn preserves_binary_bytes_across_multiple_chunks_at_the_exact_limit() {
        let bytes: Vec<_> = (0..=255u8).cycle().take(24_519).collect();
        let staged = receive(NamedTempFile::new().unwrap(), bytes.len() as u64, &bytes).unwrap();
        assert_eq!(std::fs::read(staged.path()).unwrap(), bytes);
    }

    #[test]
    fn discards_staging_if_the_producer_exceeds_the_limit_after_a_full_chunk() {
        let staging = NamedTempFile::new().unwrap();
        let path = staging.path().to_owned();
        let error = receive(staging, 8192, &[1; 8193]).unwrap_err();
        assert_eq!(error, ExecutionError::DependencyTransferLimit);
        assert!(!path.exists());
    }

    #[test]
    fn discards_staging_at_the_transfer_deadline() {
        let staging = NamedTempFile::new().unwrap();
        let path = staging.path().to_owned();
        let timeout = Duration::from_secs(2);
        let transfer = DependencyTransfer::new(staging, 1, timeout, timeout).unwrap();
        let error = transfer.receive(&[1u8][..], Instant::now()).unwrap_err();
        assert_eq!(error, ExecutionError::DependencyTransferTimedOut);
        assert!(!path.exists());
    }
}

#[cfg(all(test, windows))]
mod supervised_tests {
    use super::super::*;
    use std::io::Write;

    const MARKER: &str = "HAVOC_TEST_DEPENDENCY_TRANSFER";
    const BYTES: &[u8] = b"\x00\xff\xfe\r\nartifact";

    #[test]
    fn transfer_child() {
        let Ok(scenario) = std::env::var(MARKER) else {
            return;
        };
        std::io::stdout().write_all(BYTES).unwrap();
        std::io::stdout().flush().unwrap();
        std::io::stderr().write_all(&[b'e'; 128]).unwrap();
        if scenario == "waiting" {
            std::thread::sleep(Duration::from_secs(15));
        }
        std::process::exit(if scenario == "failure" { 7 } else { 0 });
    }

    fn launch(
        path: &std::path::Path,
        scenario: &str,
        limit: u64,
        timeout: Duration,
    ) -> (Run, PathBuf) {
        let staging = tempfile::NamedTempFile::new_in(path).unwrap();
        let staged_path = staging.path().to_owned();
        let run = start_dependency_transfer(
            RunId(0),
            ExecutionSpec {
                executable: std::env::current_exe().unwrap(),
                args: [
                    "--exact",
                    "execution::dependency_transfer::supervised_tests::transfer_child",
                    "--nocapture",
                ]
                .map(OsString::from)
                .to_vec(),
                working_directory: path.to_owned(),
                environment: vec![(MARKER.into(), scenario.into())],
            },
            ExecutionLimits {
                timeout: Duration::from_secs(10),
                output_bytes_per_stream: 16,
            },
            staging,
            limit,
            timeout,
        )
        .unwrap();
        (run, staged_path)
    }

    #[tokio::test]
    async fn supervisor_keeps_stdout_binary_and_bounds_stderr_independently() {
        let root = tempfile::tempdir().unwrap();
        let (run, _) = launch(root.path(), "success", 4096, Duration::from_secs(5));
        let result = run.wait().await;
        assert_eq!(result.result.unwrap().exit_code, Some(0));
        assert!(result.output[0].text.is_empty());
        assert_eq!(result.output[1].text, "e".repeat(16));
        assert!(result.output[1].truncated);
        let staged = take_dependency_bundle(&run).unwrap();
        assert!(std::fs::read(staged.path()).unwrap().ends_with(BYTES));
        assert!(take_dependency_bundle(&run).is_none());
    }

    #[tokio::test]
    async fn supervisor_discards_partial_output_after_nonzero_exit_or_limit_failure() {
        let root = tempfile::tempdir().unwrap();
        for (scenario, limit, exit, error) in [
            ("failure", 4096, Some(7), None),
            (
                "waiting",
                1,
                None,
                Some(ExecutionError::DependencyTransferLimit),
            ),
        ] {
            let (run, staged) = launch(root.path(), scenario, limit, Duration::from_secs(5));
            let result = run.wait().await.result.unwrap();
            assert_eq!(result.exit_code, exit);
            assert_eq!(result.error, error);
            assert_eq!(result.cleanup, ProcessCleanup::Verified);
            assert!(take_dependency_bundle(&run).is_none());
            assert!(!staged.exists());
        }
    }

    #[tokio::test]
    async fn supervisor_cancels_or_times_out_an_active_transfer_and_removes_staging() {
        let root = tempfile::tempdir().unwrap();
        for (timeout, expected) in [
            (Duration::from_secs(5), TerminationReason::Cancelled),
            (Duration::from_secs(1), TerminationReason::TimedOut),
        ] {
            let (run, staged) = launch(root.path(), "waiting", 4096, timeout);
            if expected == TerminationReason::Cancelled {
                tokio::time::timeout(Duration::from_secs(3), async {
                    while run.snapshot().output[1].text.is_empty() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                run.cancel();
            }
            let result = run.wait().await.result.unwrap();
            assert_eq!(result.reason, expected);
            assert_eq!(result.cleanup, ProcessCleanup::Verified);
            assert!(take_dependency_bundle(&run).is_none());
            assert!(!staged.exists());
        }
    }
}
