//! Restricted Docker Desktop provider for the compiled-in isolation fixture.

#[cfg(windows)]
#[path = "offline_python.rs"]
pub mod offline_python;
#[cfg(windows)]
mod trusted_windows;

#[cfg(all(test, windows))]
#[path = "dependency_docker_test.rs"]
mod dependency_docker_test;

use crate::{
    execution::{
        self, ExecutionLimits, ExecutionSpec, ProcessCleanup, Run, RunId, RunSnapshot,
        TerminationReason,
    },
    mutation_plan::{NODE_IMAGE, NODE_IMAGE_ID, TestSpec},
    registry::{DependencyIdentity, Record, Registry, RegistryError},
    safety::{
        AuthorizedPlan, ExecutionPlan, FIXTURE_IMAGE, FIXTURE_IMAGE_ID, ImageIdentity, Rejection,
        ResourceId, ResourceLimits, valid_digest,
    },
    snapshot::SnapshotError,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use thiserror::Error;
use tokio::sync::watch;

const HOST: &str = "npipe:////./pipe/dockerDesktopLinuxEngine";
const APP: &str = "com.abhiix0.havoc";
const LABEL_RUN: &str = "com.abhiix0.havoc.run";
const LABEL_OWNER: &str = "com.abhiix0.havoc.owner";
const LABEL_SNAPSHOT: &str = "com.abhiix0.havoc.snapshot";
const CONTROL: Duration = Duration::from_secs(12);
const MIB: u64 = 1024 * 1024;
#[cfg(windows)]
pub(crate) const PROVISIONER_SCRIPT: &str = concat!(
    include_str!("wheel_inspector.py"),
    "\n",
    include_str!("wheel_provisioner.py")
);

#[derive(Debug, Error)]
pub enum IsolationError {
    #[error(transparent)]
    Inputs(#[from] crate::dependency_lock::LockError),
    #[error("Install or repair Docker Desktop at its standard Windows location.")]
    DockerMissing,
    #[error("Start Docker Desktop with the Linux engine selected.")]
    DockerUnavailable,
    #[error(
        "The Linux engine must support built-in seccomp and cgroup v2 CPU, memory and PID limits."
    )]
    UnsupportedEngine,
    #[error("The pinned official fixture image is unavailable or its identity does not match.")]
    ImageMismatch,
    #[error("Docker did not establish every required fixture control.")]
    Configuration,
    #[error("The Docker control operation did not complete with verified output.")]
    Control,
    #[error("Runtime ownership could not be verified. The container was left untouched.")]
    Ownership,
    #[error(
        "The daemon has not confirmed the result of container creation. Recovery is still pending."
    )]
    AmbiguousCreate,
    #[error("Fixture cleanup is pending. Retry recovery with Docker running.")]
    Cleanup,
    #[error(transparent)]
    Policy(#[from] Rejection),
    #[error(transparent)]
    Storage(#[from] RegistryError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineStatus {
    pub version: String,
    pub image: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Passed,
    Failed,
    TimedOut,
    Cancelled,
    Rejected,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureResult {
    pub outcome: Outcome,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub cleanup_verified: bool,
    pub error: Option<String>,
}

impl FixtureResult {
    fn outcome(outcome: Outcome) -> Self {
        Self {
            outcome,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
            cleanup_verified: false,
            error: None,
        }
    }
}

struct ContainerSpec<'a> {
    image: &'a ImageIdentity,
    executable: &'a str,
    arguments: &'a [String],
    limits: ResourceLimits,
}

impl<'a> From<&'a ExecutionPlan> for ContainerSpec<'a> {
    fn from(plan: &'a ExecutionPlan) -> Self {
        Self {
            image: &plan.image,
            executable: &plan.executable,
            arguments: &plan.arguments,
            limits: plan.limits,
        }
    }
}

impl<'a> From<&'a TestSpec> for ContainerSpec<'a> {
    fn from(spec: &'a TestSpec) -> Self {
        Self {
            image: &spec.image,
            executable: &spec.executable,
            arguments: &spec.arguments,
            limits: spec.limits,
        }
    }
}

struct Target<'a> {
    progress: Option<&'a watch::Sender<crate::runtime::RuntimeProgress>>,
    id: ResourceId,
    spec: ContainerSpec<'a>,
    deadline: Option<Instant>,
    dependencies: Option<&'a DependencyIdentity>,
    #[cfg(windows)]
    dependency_output: Option<&'a mut DependencyOutput>,
}

#[cfg(windows)]
struct DependencyOutput {
    staging: Option<tempfile::NamedTempFile>,
    received: Option<tempfile::NamedTempFile>,
    permit: crate::dependency_provisioning::Permit,
    snapshot: crate::safety::SnapshotIdentity,
    input_digest: String,
}

#[cfg(windows)]
#[allow(dead_code)] // Pending desktop preparation and native approval wiring.
pub(crate) struct ProvisioningWork {
    pub(crate) node: bool,
    pub(crate) resource: ResourceId,
    pub(crate) snapshot: crate::safety::SnapshotIdentity,
    pub(crate) input_digest: [u8; 32],
    pub(crate) inventory:
        std::collections::BTreeMap<String, crate::dependency_lock::bundle::ExpectedFile>,
    pub(crate) permit: crate::dependency_provisioning::Permit,
}

#[cfg(windows)]
impl DependencyOutput {
    fn verify(
        &self,
        registry: &Registry,
        id: ResourceId,
        payload: &Path,
    ) -> Result<(), IsolationError> {
        self.permit.verify(id, &self.snapshot, &self.input_digest)?;
        registry.verify_dependency_reservation(id, &self.input_digest)?;
        let record = registry.get(id)?;
        let (snapshot, path) = registry
            .snapshots()
            .owned_payload(record.snapshot, record.owner)?;
        if snapshot.identity != self.snapshot || path != payload {
            return Err(IsolationError::Ownership);
        }
        Ok(())
    }
}

pub struct Docker {
    executable: PathBuf,
    _binary: std::fs::File,
    config: tempfile::TempDir,
}

impl Docker {
    pub fn open(registry: &Registry) -> Result<Self, IsolationError> {
        #[cfg(windows)]
        {
            let (executable, binary) = trusted_windows::docker_executable()?;
            let config = tempfile::Builder::new()
                .prefix("cli-")
                .tempdir_in(registry.config_dir())
                .map_err(|_| IsolationError::Control)?;
            Ok(Self {
                executable,
                _binary: binary,
                config,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = registry;
            Err(IsolationError::DockerMissing)
        }
    }

    pub async fn diagnostic_images(&self) -> Result<[bool; 2], IsolationError> {
        self.engine().await?;
        let mut verified = [false; 2];
        for (slot, (reference, id)) in verified.iter_mut().zip([
            (FIXTURE_IMAGE, FIXTURE_IMAGE_ID),
            (NODE_IMAGE, NODE_IMAGE_ID),
        ]) {
            *slot = self
                .image(&ImageIdentity {
                    reference: reference.into(),
                    id: id.into(),
                })
                .await
                .is_ok();
        }
        Ok(verified)
    }

    pub async fn status(&self) -> Result<EngineStatus, IsolationError> {
        let version = self.engine().await?;
        self.image(&ImageIdentity {
            reference: FIXTURE_IMAGE.into(),
            id: FIXTURE_IMAGE_ID.into(),
        })
        .await?;
        Ok(EngineStatus {
            version,
            image: FIXTURE_IMAGE,
        })
    }

    pub async fn mutation_runtime(
        &self,
        fixture: crate::mutation_plan::Fixture,
    ) -> Result<(), IsolationError> {
        self.engine().await?;
        self.image(&fixture.tests().image).await?;
        Ok(())
    }

    async fn engine(&self) -> Result<String, IsolationError> {
        let info = self
            .json(&["info", "--format", "{{json .}}"])
            .await
            .map_err(|_| IsolationError::DockerUnavailable)?;
        let seccomp = info["SecurityOptions"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|value| value.as_str() == Some("name=seccomp,profile=builtin"))
        });
        if info["OSType"] != "linux"
            || !matches!(info["Architecture"].as_str(), Some("x86_64" | "amd64"))
            || info["CgroupVersion"] != "2"
            || !seccomp
            || ["MemoryLimit", "SwapLimit", "PidsLimit", "CpuCfsQuota"]
                .iter()
                .any(|key| info[key] != true)
        {
            return Err(IsolationError::UnsupportedEngine);
        }
        info["ServerVersion"]
            .as_str()
            .filter(|text| text.len() <= 50)
            .map(str::to_owned)
            .ok_or(IsolationError::UnsupportedEngine)
    }

    async fn image(&self, expected: &ImageIdentity) -> Result<Value, IsolationError> {
        let info = self
            .json(&[
                "image",
                "inspect",
                "--format",
                "{{json .}}",
                &expected.reference,
            ])
            .await
            .map_err(|_| IsolationError::ImageMismatch)?;
        let trusted = info["RepoDigests"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item.as_str().is_some_and(|entry| {
                    entry == expected.reference
                        || expected.reference.strip_prefix("docker.io/") == Some(entry)
                        || expected.reference.strip_prefix("docker.io/library/") == Some(entry)
                })
            })
        });
        if !trusted
            || info["Id"] != expected.id
            || info["Os"] != "linux"
            || info["Architecture"] != "amd64"
            || !empty(&info["Config"]["Volumes"])
        {
            return Err(IsolationError::ImageMismatch);
        }
        Ok(info)
    }

    fn launch(
        &self,
        args: impl IntoIterator<Item = OsString>,
        timeout: Duration,
        output: usize,
    ) -> Result<Run, IsolationError> {
        execution::start(
            RunId(0),
            self.command(args),
            ExecutionLimits {
                timeout,
                output_bytes_per_stream: output,
            },
        )
        .map_err(|_| IsolationError::Control)
    }

    fn command(&self, args: impl IntoIterator<Item = OsString>) -> ExecutionSpec {
        let mut arguments: Vec<OsString> = vec![
            "--host".into(),
            HOST.into(),
            "--config".into(),
            self.config.path().into(),
        ];
        arguments.extend(args);
        ExecutionSpec {
            executable: self.executable.clone(),
            args: arguments,
            working_directory: self.config.path().to_owned(),
            environment: Vec::new(),
        }
    }

    async fn checked(&self, args: &[&str]) -> Result<String, IsolationError> {
        let run = self.launch(
            args.iter().map(OsString::from),
            CONTROL,
            execution::MAX_OUTPUT_BYTES_PER_STREAM,
        )?;
        let frame = run.wait().await;
        if !frame.result.is_some_and(|result| {
            result.reason == TerminationReason::Exited
                && result.exit_code == Some(0)
                && result.error.is_none()
                && result.cleanup == ProcessCleanup::Verified
        }) || frame.output.iter().any(|output| output.truncated)
        {
            return Err(IsolationError::Control);
        }
        Ok(frame.output[0].text.clone())
    }

    async fn json(&self, args: &[&str]) -> Result<Value, IsolationError> {
        serde_json::from_str(&self.checked(args).await?).map_err(|_| IsolationError::Control)
    }

    pub async fn execute(
        &self,
        registry: &Registry,
        record: ResourceId,
        authorization: AuthorizedPlan,
        mut cancel: watch::Receiver<bool>,
    ) -> FixtureResult {
        let operation = self
            .execute_approved(registry, record, authorization, &mut cancel)
            .await;
        self.finish(registry, record, operation).await
    }

    async fn finish(
        &self,
        registry: &Registry,
        record: ResourceId,
        operation: Result<FixtureResult, IsolationError>,
    ) -> FixtureResult {
        let mut result = match operation {
            Ok(result) => result,
            Err(error) => {
                let mut rejected = FixtureResult::outcome(Outcome::Rejected);
                rejected.error = Some(error.to_string());
                rejected
            }
        };
        match self.recover(registry, record).await {
            Ok(()) => result.cleanup_verified = true,
            Err(cleanup) => {
                let message = format!("{} {cleanup}", IsolationError::Cleanup);
                result.error = Some(match result.error {
                    Some(error) => format!("{error} {message}"),
                    None => message,
                });
            }
        }
        result
    }

    /// Execute one fully prepared offline installation, verify the binary output
    /// against the plan's trusted inventory, then reconcile container and staging.
    #[cfg(windows)]
    #[allow(dead_code)] // Pending desktop preparation and native approval wiring.
    pub(crate) async fn provision_dependencies(
        &self,
        registry: &Registry,
        work: ProvisioningWork,
        mut cancel: watch::Receiver<bool>,
    ) -> FixtureResult {
        let id = work.resource;
        let digest = format!(
            "{:x}",
            sha2::digest::Output::<sha2::Sha256>::from(work.input_digest)
        );
        if !work.permit.binds(id, &work.snapshot, &digest)
            || !registry.get(id).is_ok_and(|record| {
                record.stage == crate::registry::Stage::Prepared
                    && record.snapshot == work.snapshot.id
            })
            || registry.verify_dependency_reservation(id, &digest).is_err()
        {
            let mut rejected = FixtureResult::outcome(Outcome::Rejected);
            rejected.error = Some(IsolationError::Ownership.to_string());
            return rejected;
        }
        let result = async {
            work.permit.verify(id, &work.snapshot, &digest)?;
            let stage = registry.dependency_staging_path(id, &digest)?;
            let record = registry.get(id)?;
            let staging =
                tempfile::NamedTempFile::new_in(&stage).map_err(|_| IsolationError::Control)?;
            let deadline = work.permit.deadline();
            let mut output = DependencyOutput {
                staging: Some(staging),
                received: None,
                permit: work.permit,
                snapshot: work.snapshot.clone(),
                input_digest: digest,
            };
            let (image, executable, args, script, source) = if work.node {
                (
                    ImageIdentity {
                        reference: NODE_IMAGE.into(),
                        id: NODE_IMAGE_ID.into(),
                    },
                    "/usr/local/bin/node",
                    vec!["--no-warnings".into(), "/workspace/provision.cjs".into()],
                    "provision.cjs",
                    include_str!("npm_provisioner.cjs"),
                )
            } else {
                (
                    ImageIdentity {
                        reference: FIXTURE_IMAGE.into(),
                        id: FIXTURE_IMAGE_ID.into(),
                    },
                    "/usr/local/bin/python3",
                    ["-I", "-B", "-u", "/workspace/provision.py"]
                        .map(str::to_owned)
                        .to_vec(),
                    "provision.py",
                    PROVISIONER_SCRIPT,
                )
            };
            let result = self
                .run_container(
                    registry,
                    Target {
                        id,
                        spec: ContainerSpec {
                            image: &image,
                            executable,
                            arguments: &args,
                            limits: ResourceLimits {
                                cpu_millis: 500,
                                memory_mib: 256,
                                pids: 16,
                                tmp_mib: 48,
                                timeout_ms: 20_000,
                                output_bytes: 16 * 1024,
                            },
                        },
                        deadline: Some(deadline),
                        progress: None,
                        dependencies: None,
                        dependency_output: Some(&mut output),
                    },
                    &mut cancel,
                    || {
                        let (snapshot, path) = registry
                            .snapshots()
                            .owned_payload(record.snapshot, record.owner)?;
                        if snapshot.identity != work.snapshot
                            || !snapshot.inventory.files.iter().any(|file| {
                                file.path == script
                                    && file.sha256 == crate::source::hash(source.as_bytes())
                            })
                        {
                            return Err(IsolationError::Ownership);
                        }
                        Ok(path)
                    },
                    || Ok(()),
                )
                .await?;
            if result.outcome != Outcome::Passed {
                return Ok(result);
            }
            let file = output.received.ok_or(IsolationError::Control)?;
            let reader = file.reopen().map_err(|_| IsolationError::Control)?;
            let verified = crate::dependency_lock::bundle::verify_into_staging(
                reader,
                &work.input_digest,
                &work.inventory,
                &stage,
            )
            .map_err(|_| IsolationError::Control)?;
            if let Some(reason) = stopped(&cancel, Some(deadline)) {
                return Ok(FixtureResult::outcome(reason));
            }
            registry.publish_dependency_payload(id, verified)?;
            Ok(result)
        }
        .await;
        self.finish(registry, id, result).await
    }

    async fn execute_approved(
        &self,
        registry: &Registry,
        id: ResourceId,
        authorization: AuthorizedPlan,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<FixtureResult, IsolationError> {
        let plan = authorization.plan();
        let verify = || {
            let record = registry.get(id)?;
            let (snapshot, path) = registry
                .snapshots()
                .fixture_payload(record.snapshot, record.owner)?;
            if snapshot.identity != plan.snapshot || snapshot.scope != plan.scope {
                return Err(IsolationError::Ownership);
            }
            Ok(path)
        };
        self.run_container(
            registry,
            Target {
                id,
                spec: plan.into(),
                deadline: None,
                progress: None,
                dependencies: None,
                #[cfg(windows)]
                dependency_output: None,
            },
            cancel,
            verify,
            || authorization.revalidate().map_err(IsolationError::from),
        )
        .await
    }

    pub(crate) async fn execute_mutation_step(
        &self,
        registry: &Registry,
        authorization: &crate::mutation_run::AuthorizedMutation,
        step: Option<usize>,
        cancel: &mut watch::Receiver<bool>,
    ) -> FixtureResult {
        let plan = authorization.plan();
        let (id, snapshot) = match step {
            None => (plan.baseline_record, &plan.baseline),
            Some(index) => match plan.mutants.get(index) {
                Some(mutant) => (mutant.record, &mutant.snapshot),
                None => return FixtureResult::outcome(Outcome::Rejected),
            },
        };
        let verify = || {
            plan.verify_payload(registry, id, snapshot)
                .map_err(|_| IsolationError::Ownership)
        };
        let operation = self
            .run_container(
                registry,
                Target {
                    id,
                    spec: (&plan.tests).into(),
                    deadline: Some(authorization.deadline()),
                    progress: None,
                    dependencies: plan.wheels.as_ref().map(|binding| &binding.identity),
                    #[cfg(windows)]
                    dependency_output: None,
                },
                cancel,
                verify,
                || authorization.revalidate().map_err(IsolationError::from),
            )
            .await;
        self.finish(registry, id, operation).await
    }

    pub(crate) async fn execute_runtime_stage(
        &self,
        registry: &Registry,
        prepared: &crate::runtime::PreparedRuntime,
        permit: &crate::runtime::AuthorizedRuntime,
        fault: bool,
        deadline: Instant,
        cancel: &mut watch::Receiver<bool>,
    ) -> FixtureResult {
        if prepared.plan() != permit.plan() {
            return FixtureResult::outcome(Outcome::Rejected);
        }
        let (id, tests) = prepared.target(fault);
        let operation = self
            .run_container(
                registry,
                Target {
                    id,
                    spec: (&tests).into(),
                    deadline: Some(deadline),
                    progress: prepared.progress.as_ref(),
                    dependencies: prepared
                        .plan()
                        .application()
                        .and_then(|a| a.dependencies.as_ref())
                        .map(|d| &d.identity),
                    #[cfg(windows)]
                    dependency_output: None,
                },
                cancel,
                || {
                    prepared
                        .verify(registry, fault)
                        .map_err(|_| IsolationError::Ownership)
                },
                || permit.revalidate().map_err(IsolationError::from),
            )
            .await;
        self.finish(registry, id, operation).await
    }

    async fn run_container(
        &self,
        registry: &Registry,
        target: Target<'_>,
        cancel: &mut watch::Receiver<bool>,
        verify: impl Fn() -> Result<PathBuf, IsolationError>,
        authorize: impl Fn() -> Result<(), IsolationError>,
    ) -> Result<FixtureResult, IsolationError> {
        authorize()?;
        if let Some(identity) = target.dependencies {
            registry.verify_dependency_image(identity, target.spec.image)?;
        }
        if let Some(reason) = stopped(cancel, target.deadline) {
            return Ok(FixtureResult::outcome(reason));
        }
        self.engine().await?;
        let image = self.image(target.spec.image).await?;
        let payload = verify()?;
        #[cfg(windows)]
        if let Some(output) = target.dependency_output.as_deref() {
            output.verify(registry, target.id, &payload)?;
        }
        let dependencies = target
            .dependencies
            .map(|identity| registry.verified_dependency_payload(identity))
            .transpose()?;
        let arguments = create_arguments(
            &registry.get(target.id)?,
            &target.spec,
            &payload,
            dependencies.as_deref(),
        )?;
        authorize()?;
        if let Some(reason) = stopped(cancel, target.deadline) {
            return Ok(FixtureResult::outcome(reason));
        }
        registry.creating_image(target.id, &target.spec.image.id)?;
        let refs = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        let container_id = self.checked(&refs).await?.trim().to_owned();
        let intent = registry.get(target.id)?;
        let config = self.inspect_owned(&intent, &container_id).await?;
        registry.registered(target.id, &container_id)?;
        let record = registry.get(target.id)?;
        if let Some(reason) = stopped(cancel, target.deadline) {
            return Ok(FixtureResult::outcome(reason));
        }
        verify_config(
            &config,
            &target.spec,
            &payload,
            &image,
            dependencies.as_deref(),
        )?;
        if let Some(identity) = target.dependencies {
            registry.verify_dependency_image(identity, target.spec.image)?;
        }
        if verify()? != payload
            || target
                .dependencies
                .map(|identity| registry.verified_dependency_payload(identity))
                .transpose()?
                != dependencies
        {
            return Err(IsolationError::Ownership);
        }
        authorize()?;
        if let Some(reason) = stopped(cancel, target.deadline) {
            return Ok(FixtureResult::outcome(reason));
        }
        #[cfg(windows)]
        if let Some(output) = target.dependency_output.as_deref() {
            output.verify(registry, target.id, &payload)?;
        }
        let mut timeout = Duration::from_millis(target.spec.limits.timeout_ms.into());
        if let Some(deadline) = target.deadline {
            timeout = timeout.min(deadline.saturating_duration_since(Instant::now()));
            if timeout.is_zero() {
                return Ok(FixtureResult::outcome(Outcome::TimedOut));
            }
        }
        registry.running(target.id)?;
        let attach = ["container", "start", "--attach", &container_id]
            .into_iter()
            .map(OsString::from);
        let output_limit = target.spec.limits.output_bytes as usize;
        #[cfg(windows)]
        let mut dependency_output = target.dependency_output;
        #[cfg(windows)]
        let run = if let Some(output) = dependency_output.as_deref_mut() {
            let python = target.spec.executable == "/usr/local/bin/python3"
                && target.spec.arguments == ["-I", "-B", "-u", "/workspace/provision.py"]
                && target.spec.image.reference == FIXTURE_IMAGE
                && target.spec.image.id == FIXTURE_IMAGE_ID;
            let node = target.spec.executable == "/usr/local/bin/node"
                && target.spec.arguments == ["--no-warnings", "/workspace/provision.cjs"]
                && target.spec.image.reference == NODE_IMAGE
                && target.spec.image.id == NODE_IMAGE_ID;
            if !(python || node) {
                return Err(IsolationError::Configuration);
            }
            let timeout = timeout.min(
                output
                    .permit
                    .deadline()
                    .saturating_duration_since(Instant::now()),
            );
            if timeout < Duration::from_millis(10) {
                return Ok(FixtureResult::outcome(Outcome::TimedOut));
            }
            execution::start_dependency_transfer(
                RunId(0),
                self.command(attach),
                ExecutionLimits {
                    timeout,
                    output_bytes_per_stream: output_limit,
                },
                output.staging.take().ok_or(IsolationError::Configuration)?,
                64 * MIB,
                timeout,
            )
            .map_err(|_| IsolationError::Control)?
        } else {
            self.launch(attach, timeout, output_limit)?
        };
        #[cfg(not(windows))]
        let run = self.launch(attach, timeout, output_limit)?;
        let frame = loop {
            tokio::select! {
                frame=run.wait()=>break frame,
                _=async{let _=cancel.wait_for(|ready|*ready).await;}=>{run.cancel();break run.wait().await}
                _=tokio::time::sleep(Duration::from_millis(75)), if target.progress.is_some()=>{
                    if let Some(progress)=target.progress && let Some(stage)=run.snapshot().output[1].text.lines().last().and_then(runtime_progress){
                        progress.send_if_modified(|last|{let changed=*last!=stage; *last=stage; changed});
                    }
                }
            }
        };
        let mut result = self.classify(&record, &container_id, frame).await?;
        if target.progress.is_some()
            && result
                .stderr
                .lines()
                .all(|line| runtime_progress(line).is_some())
        {
            result.stderr.clear();
        }
        #[cfg(windows)]
        if let Some(output) = dependency_output
            && result.outcome == Outcome::Passed
        {
            output.received =
                Some(execution::take_dependency_bundle(&run).ok_or(IsolationError::Control)?);
        }
        Ok(result)
    }

    async fn classify(
        &self,
        record: &Record,
        id: &str,
        frame: RunSnapshot,
    ) -> Result<FixtureResult, IsolationError> {
        let terminal = frame
            .result
            .filter(|result| result.error.is_none() && result.cleanup == ProcessCleanup::Verified)
            .ok_or(IsolationError::Control)?;
        let (outcome, exit_code) = match terminal.reason {
            TerminationReason::Cancelled => (Outcome::Cancelled, None),
            TerminationReason::TimedOut => (Outcome::TimedOut, None),
            TerminationReason::Exited => {
                let final_state = self.inspect_owned(record, id).await?;
                if final_state["State"]["Status"] != "exited" || final_state["State"]["Error"] != ""
                {
                    return Err(IsolationError::Control);
                }
                let code = final_state["State"]["ExitCode"]
                    .as_i64()
                    .and_then(|code| i32::try_from(code).ok())
                    .ok_or(IsolationError::Control)?;
                (
                    if code == 0 {
                        Outcome::Passed
                    } else {
                        Outcome::Failed
                    },
                    Some(code),
                )
            }
            TerminationReason::ExecutionError => return Err(IsolationError::Control),
        };
        let [stdout, stderr] = frame.output;
        Ok(FixtureResult {
            outcome,
            exit_code,
            stdout: stdout.text,
            stderr: stderr.text,
            truncated: stdout.truncated || stderr.truncated,
            cleanup_verified: false,
            error: None,
        })
    }

    async fn inspect_owned(&self, record: &Record, id: &str) -> Result<Value, IsolationError> {
        if !valid_digest(id)
            || record
                .container_id
                .as_deref()
                .is_some_and(|known| known != id)
        {
            return Err(IsolationError::Ownership);
        }
        let found = self
            .json(&["container", "inspect", "--format", "{{json .}}", id])
            .await?;
        if found["Id"] != id
            || found["Name"] != format!("/{}", record.container_name())
            || found["Image"] != record.image.as_deref().unwrap_or(FIXTURE_IMAGE_ID)
            || found["Config"]["Labels"][APP] != ""
            || found["Config"]["Labels"][LABEL_RUN] != record.id.to_string()
            || found["Config"]["Labels"][LABEL_OWNER] != record.owner.to_string()
            || found["Config"]["Labels"][LABEL_SNAPSHOT] != record.snapshot.to_string()
        {
            return Err(IsolationError::Ownership);
        }
        Ok(found)
    }

    async fn locate(&self, record: &Record) -> Result<Option<String>, IsolationError> {
        let filters = match &record.container_id {
            Some(id) => vec![format!("id={id}")],
            None => vec![
                format!("name=^/{}$", record.container_name()),
                format!("label={LABEL_RUN}={}", record.id),
            ],
        };
        let mut matches = std::collections::BTreeSet::new();
        for filter in filters {
            let listing = self
                .checked(&[
                    "container",
                    "ls",
                    "--all",
                    "--no-trunc",
                    "--filter",
                    &filter,
                    "--format",
                    "{{.ID}}",
                ])
                .await?;
            for line in listing.lines().filter(|line| !line.is_empty()) {
                if !valid_digest(line)
                    || record.container_id.as_deref().is_some_and(|id| id != line)
                {
                    return Err(IsolationError::Ownership);
                }
                matches.insert(line.to_owned());
            }
        }
        if matches.len() > 1 {
            return Err(IsolationError::Ownership);
        }
        Ok(matches.pop_first())
    }

    async fn remove_owned(
        &self,
        registry: &Registry,
        record: &Record,
    ) -> Result<(), IsolationError> {
        let Some(id) = self.locate(record).await? else {
            // A lost CLI response does not fence a submitted daemon operation.
            return if record.container_id.is_some() {
                Ok(())
            } else {
                Err(IsolationError::AmbiguousCreate)
            };
        };

        self.inspect_owned(record, &id).await?;
        // Persist the identified object before removal so a crash or lost rm reply remains
        // distinguishable from an unseen late create on the next recovery attempt.
        registry.identify_for_cleanup(record.id, &id)?;
        let identified = registry.get(record.id)?;
        let removal = self.checked(&["container", "rm", "--force", &id]).await;
        match self.locate(&identified).await? {
            None => Ok(()),
            Some(_) => {
                removal?;
                Err(IsolationError::Cleanup)
            }
        }
    }

    pub async fn recover(&self, registry: &Registry, id: ResourceId) -> Result<(), IsolationError> {
        let record = registry.begin_cleanup(id)?;
        if record.stage == crate::registry::Stage::Cleaned {
            return Ok(());
        }
        if !record.runtime_intent {
            return Ok(registry.conclude_cleanup(id, false)?);
        }
        let runtime = self.remove_owned(registry, &record).await;
        let stored = registry.conclude_cleanup(id, runtime.is_ok());
        runtime?;
        Ok(stored?)
    }
}

fn runtime_progress(line: &str) -> Option<crate::runtime::RuntimeProgress> {
    use crate::runtime::RuntimeProgress::*;
    Some(match line {
        "HX:dependency" => StartingDependency,
        "HX:application" => StartingApplication,
        "HX:readiness" => WaitingForReadiness,
        "HX:baseline" => Baseline,
        "HX:applying" => ApplyingFault,
        "HX:fault" => Fault,
        "HX:recovery" => ObservingRecovery,
        _ => return None,
    })
}
fn stopped(cancel: &watch::Receiver<bool>, deadline: Option<Instant>) -> Option<Outcome> {
    if *cancel.borrow() || cancel.has_changed().is_err() {
        Some(Outcome::Cancelled)
    } else if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        Some(Outcome::TimedOut)
    } else {
        None
    }
}

fn dependency_mount(image: &ImageIdentity) -> &'static str {
    if image.id == NODE_IMAGE_ID {
        "/workspace/node_modules"
    } else {
        "/dependencies"
    }
}

fn create_arguments(
    record: &Record,
    plan: &ContainerSpec<'_>,
    payload: &Path,
    dependencies: Option<&Path>,
) -> Result<Vec<String>, IsolationError> {
    let path = payload
        .to_str()
        .filter(|path| !path.contains([',', '"', '\r', '\n']))
        .ok_or(IsolationError::Configuration)?;
    let limits = plan.limits;
    let tmp = format!(
        "/tmp:rw,noexec,nosuid,nodev,size={},mode=1777",
        u64::from(limits.tmp_mib) * MIB
    );
    let mount =
        format!("type=bind,source={path},target=/workspace,readonly,bind-recursive=disabled");
    let cpu = format!(
        "{}.{:03}",
        limits.cpu_millis / 1000,
        limits.cpu_millis % 1000
    );
    let memory = format!("{}m", limits.memory_mib);
    let name = record.container_name();
    let pids = limits.pids.to_string();
    let run = format!("{LABEL_RUN}={}", record.id);
    let owner = format!("{LABEL_OWNER}={}", record.owner);
    let snapshot = format!("{LABEL_SNAPSHOT}={}", record.snapshot);
    let mut args: Vec<_> = [
        "container",
        "create",
        "--name",
        &name,
        "--pull",
        "never",
        "--platform",
        "linux/amd64",
        "--network",
        "none",
        "--user",
        "65534:65534",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges=true",
        "--ipc",
        "private",
        "--cgroupns",
        "private",
        "--cpus",
        &cpu,
        "--memory",
        &memory,
        "--memory-swap",
        &memory,
        "--pids-limit",
        &pids,
        "--tmpfs",
        &tmp,
        "--shm-size",
        "4m",
        "--workdir",
        "/workspace",
        "--mount",
        &mount,
        "--no-healthcheck",
        "--restart",
        "no",
        "--log-driver",
        "none",
        "--label",
        &run,
        "--label",
        &owner,
        "--label",
        &snapshot,
        "--label",
        APP,
        "--entrypoint",
        plan.executable,
        &plan.image.reference,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    if let Some(dependencies) = dependencies {
        let path = dependencies
            .to_str()
            .filter(|path| !path.contains([',', '"', '\r', '\n']))
            .ok_or(IsolationError::Configuration)?;
        let mount = format!(
            "type=bind,source={path},target={},readonly,bind-recursive=disabled",
            dependency_mount(plan.image)
        );
        let position = args.len() - 1;
        args.splice(position..position, ["--mount".to_owned(), mount]);
    }
    args.extend(plan.arguments.iter().cloned());
    Ok(args)
}

fn empty(value: &Value) -> bool {
    value.is_null()
        || value.as_array().is_some_and(Vec::is_empty)
        || value.as_object().is_some_and(serde_json::Map::is_empty)
}

fn verify_config(
    config: &Value,
    plan: &ContainerSpec<'_>,
    payload: &Path,
    image: &Value,
    dependencies: Option<&Path>,
) -> Result<(), IsolationError> {
    let host = &config["HostConfig"];
    let runtime = &config["Config"];
    let limits = plan.limits;
    let bytes = u64::from(limits.memory_mib) * MIB;
    let bindings = [
        Some(("/workspace", payload)),
        dependencies.map(|path| (dependency_mount(plan.image), path)),
    ];
    let expected_count = bindings.iter().flatten().count();
    let mounts = config["Mounts"]
        .as_array()
        .filter(|items| items.len() == expected_count)
        .ok_or(IsolationError::Configuration)?;
    let specs = host["Mounts"]
        .as_array()
        .filter(|items| items.len() == expected_count)
        .ok_or(IsolationError::Configuration)?;
    for (target, path) in bindings.into_iter().flatten() {
        let mounted = mounts
            .iter()
            .find(|mount| mount["Destination"] == target)
            .ok_or(IsolationError::Configuration)?;
        let spec = specs
            .iter()
            .find(|spec| spec["Target"] == target)
            .ok_or(IsolationError::Configuration)?;
        if mounted["Type"] != "bind"
            || mounted["RW"] != false
            || !source_matches(mounted["Source"].as_str(), path)
            || spec["ReadOnly"] != true
            || spec["BindOptions"]["NonRecursive"] != true
        {
            return Err(IsolationError::Configuration);
        }
    }
    let tmp = format!(
        "rw,noexec,nosuid,nodev,size={},mode=1777",
        u64::from(limits.tmp_mib) * MIB
    );
    let sec = serde_json::json!(["no-new-privileges=true"]);
    if host["Privileged"] != false
        || host["PublishAllPorts"] != false
        || host["AutoRemove"] != false
        || host["ReadonlyRootfs"] != true
        || host["NetworkMode"] != "none"
        || config["NetworkSettings"]["Networks"]
            .as_object()
            .is_some_and(|nets| nets.keys().any(|key| key != "none"))
        || !empty(&config["NetworkSettings"]["Ports"])
        || host["IpcMode"] != "private"
        || host["CgroupnsMode"] != "private"
        || host["PidMode"] != ""
        || host["SecurityOpt"] != sec
        || host["CapDrop"] != serde_json::json!(["ALL"])
        || host["Memory"] != bytes
        || host["MemorySwap"] != bytes
        || host["NanoCpus"] != u64::from(limits.cpu_millis) * 1_000_000
        || host["PidsLimit"] != limits.pids
        || host["ShmSize"] != 4 * MIB
        || host["Tmpfs"] != serde_json::json!({"/tmp": tmp})
        || host["LogConfig"]["Type"] != "none"
        || host["RestartPolicy"]["Name"] != "no"
        || [
            "Binds",
            "Devices",
            "DeviceRequests",
            "DeviceCgroupRules",
            "CapAdd",
            "PortBindings",
            "ExtraHosts",
            "VolumesFrom",
        ]
        .iter()
        .any(|key| !empty(&host[key]))
        || runtime["User"] != "65534:65534"
        || runtime["WorkingDir"] != "/workspace"
        || runtime["OpenStdin"] != false
        || runtime["Tty"] != false
        || runtime["Env"] != image["Config"]["Env"]
        || runtime["Healthcheck"]["Test"] != serde_json::json!(["NONE"])
        || runtime["Entrypoint"] != serde_json::json!([plan.executable])
        || runtime["Cmd"] != serde_json::json!(plan.arguments)
        || config["State"]["Status"] != "created"
        || config["State"]["Running"] != false
    {
        return Err(IsolationError::Configuration);
    }
    Ok(())
}

fn source_matches(actual: Option<&str>, expected: &Path) -> bool {
    let Some(actual) = actual else { return false };
    let actual = actual.replace('\\', "/").to_lowercase();
    let expected = expected.to_string_lossy().replace('\\', "/").to_lowercase();
    if actual == expected {
        return true;
    }
    let Some((drive, path)) = expected.split_once(":/") else {
        return false;
    };
    ["/run/desktop/mnt/host/", "/host_mnt/"]
        .into_iter()
        .any(|prefix| actual == format!("{prefix}{drive}/{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires the local Docker Desktop Linux engine and pinned Python image"]
    async fn delayed_create_stays_recoverable_across_registry_restart() {
        use crate::safety::FixtureScenario;

        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let record = registry.reserve().unwrap();
        let snapshot = registry
            .snapshots()
            .create_fixture(record.snapshot, record.owner)
            .unwrap();
        registry.prepared(record.id).unwrap();
        let plan =
            ExecutionPlan::fixture(snapshot.scope, snapshot.identity, FixtureScenario::Verify);
        let (_, payload) = registry
            .snapshots()
            .fixture_payload(record.snapshot, record.owner)
            .unwrap();
        let args = create_arguments(&record, &ContainerSpec::from(&plan), &payload, None).unwrap();
        registry.creating(record.id).unwrap();
        let docker = Docker::open(&registry).unwrap();

        // The daemon has not published the result of a submitted create yet.
        // No real create is issued unless durable ownership is still present.
        assert!(
            docker.recover(&registry, record.id).await.is_err(),
            "prematurely certified an ambiguous create"
        );
        assert_eq!(
            registry.get(record.id).unwrap().stage,
            crate::registry::Stage::RecoveryRequired
        );
        assert!(registry.reserve().is_err());
        assert!(payload.is_dir());

        // Simulate the late reply by creating the exact approved fixture through real Docker.
        let result = docker
            .checked(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .await;
        if result.is_err() {
            let path = temp.keep();
            panic!(
                "ambiguous Docker create; recovery registry retained at {}",
                path.display()
            );
        }
        let id = result.unwrap().trim().to_owned();
        let state = docker
            .inspect_owned(&registry.get(record.id).unwrap(), &id)
            .await;
        if !state.is_ok_and(|config| config["State"]["Status"] == "created") {
            let path = temp.keep();
            panic!(
                "created-state verification failed; recovery registry retained at {}",
                path.display()
            );
        }
        drop(docker);
        drop(registry);
        let registry = Registry::open(temp.path()).unwrap();
        let docker = Docker::open(&registry).unwrap();
        if let Err(error) = docker.recover(&registry, record.id).await {
            let path = temp.keep();
            panic!("{error}; recovery registry retained at {}", path.display());
        }
        docker.recover(&registry, record.id).await.unwrap();
        assert!(registry.pending().unwrap().is_empty());
        assert!(!payload.exists());
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires the local Docker Desktop Linux engine and pinned Python image"]
    async fn registered_created_containers_are_recovered_at_startup_boundaries() {
        use crate::safety::FixtureScenario;

        for scenario in [
            "cancel_after_registration",
            "failed_start",
            "lost_remove_reply",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let registry = Registry::open(temp.path()).unwrap();
            let docker = Docker::open(&registry).unwrap();
            let record = registry.reserve().unwrap();
            let snapshot = registry
                .snapshots()
                .create_fixture(record.snapshot, record.owner)
                .unwrap();
            registry.prepared(record.id).unwrap();
            let plan =
                ExecutionPlan::fixture(snapshot.scope, snapshot.identity, FixtureScenario::Verify);
            let (_, payload) = registry
                .snapshots()
                .fixture_payload(record.snapshot, record.owner)
                .unwrap();
            let mut spec = ContainerSpec::from(&plan);
            if scenario == "failed_start" {
                spec.executable = "/havoc-fixture-missing-entrypoint";
            }
            let args = create_arguments(&record, &spec, &payload, None).unwrap();
            let operation = async {
                registry.creating(record.id)?;
                let id = docker
                    .checked(&args.iter().map(String::as_str).collect::<Vec<_>>())
                    .await?
                    .trim()
                    .to_owned();
                let current = registry.get(record.id)?;
                let config = docker.inspect_owned(&current, &id).await?;
                if config["State"]["Status"] != "created" {
                    return Err(IsolationError::Control);
                }
                registry.registered(record.id, &id)?;
                match scenario {
                    "cancel_after_registration" => {
                        let (_cancel, requests) = watch::channel(true);
                        if stopped(&requests, None) != Some(Outcome::Cancelled) {
                            return Err(IsolationError::Control);
                        }
                    }
                    "failed_start" => {
                        if docker.checked(&["container", "start", &id]).await.is_ok() {
                            return Err(IsolationError::Control);
                        }
                    }
                    _ => {
                        // A successful daemon-side remove whose response was lost by the caller.
                        docker.checked(&["container", "rm", "--force", &id]).await?;
                    }
                }
                Ok::<_, IsolationError>(())
            }
            .await;
            if let Err(error) = docker.recover(&registry, record.id).await {
                let path = temp.keep();
                panic!(
                    "{scenario}: {error}; retained recovery registry at {}",
                    path.display()
                );
            }
            assert!(operation.is_ok(), "{scenario}: {operation:?}");
            docker.recover(&registry, record.id).await.unwrap();
            assert!(registry.pending().unwrap().is_empty());
        }
    }

    #[test]
    fn an_expired_experiment_deadline_never_admits_another_container() {
        let (cancel, requests) = watch::channel(false);
        assert_eq!(
            stopped(&requests, Some(Instant::now())),
            Some(Outcome::TimedOut)
        );
        cancel.send_replace(true);
        assert_eq!(
            stopped(&requests, Some(Instant::now())),
            Some(Outcome::Cancelled)
        );
    }

    #[test]
    fn mount_verification_does_not_accept_parent_or_adjacent_locations() {
        let expected = Path::new(r"C:\fixture\files");
        assert!(source_matches(
            Some("/run/desktop/mnt/host/c/fixture/files"),
            expected
        ));
        assert!(!source_matches(
            Some("/run/desktop/mnt/host/c/fixture"),
            expected
        ));
        assert!(!source_matches(
            Some("/run/desktop/mnt/host/c/fixture/files-other"),
            expected
        ));
    }

    #[test]
    fn incomplete_container_inspect_is_rejected() {
        use crate::safety::{FixtureScenario, ProjectScope, ScopeKind, SnapshotIdentity};
        let plan = ExecutionPlan::fixture(
            ProjectScope {
                id: ResourceId::new(),
                kind: ScopeKind::Fixture,
            },
            SnapshotIdentity {
                id: ResourceId::new(),
                digest: "a".repeat(64),
            },
            FixtureScenario::Verify,
        );
        assert!(matches!(
            verify_config(
                &serde_json::json!({"HostConfig":{}}),
                &ContainerSpec::from(&plan),
                Path::new("/missing"),
                &Value::Null,
                None,
            ),
            Err(IsolationError::Configuration)
        ));
    }
}
