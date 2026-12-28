use std::{path::PathBuf, time::Duration};

use serde::Serialize;
use thiserror::Error;
use tokio::sync::watch;

use super::*;
use crate::{
    experiment::{
        coordinator::ExecutionLifecycle,
        lifecycle::{Event, Outcome as RunOutcome},
    },
    isolation::{Docker, FixtureResult, IsolationError},
    mutation_plan::TestSpec,
    registry::{Record, Registry, RegistryError},
    safety::{ProjectScope, ScopeKind},
    snapshot::{SnapshotError, expected_payload},
};

const PAYLOAD: &[(&str, &[u8])] = &[(
    "runtime.py",
    concat!(
        include_str!("runtime_proxy.py"),
        "\n",
        include_str!("runtime_fixture.py")
    )
    .as_bytes(),
)];

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("Invalid application, project or HTTP configuration.")]
    Configuration,
    #[error("{0}")]
    Ineligible(&'static str),
    #[error("Reverify matching offline dependencies in Test Candidates.")]
    Dependencies,
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error(transparent)]
    Policy(#[from] Rejection),
    #[error("The verified runtime fixture snapshot does not match the plan.")]
    Integrity,
    #[error("Runtime fixture resources require recovery.")]
    Cleanup,
}

pub struct PreparedRuntime {
    pub(crate) progress: Option<watch::Sender<RuntimeProgress>>,
    pub(super) plan: RuntimePlan,
    pub(super) scope: ProjectScope,
    pub(super) records: [ResourceId; 2],
}

impl PreparedRuntime {
    pub fn prepare(
        registry: &Registry,
        fixture: Fixture,
        fault: Fault,
    ) -> Result<Self, RuntimeError> {
        Self::prepare_with_id(registry, fixture, fault, ResourceId::new())
    }

    pub(crate) fn prepare_with_id(
        registry: &Registry,
        fixture: Fixture,
        fault: Fault,
        id: ResourceId,
    ) -> Result<Self, RuntimeError> {
        if fixture == Fixture::Imported {
            return Err(RuntimeError::Configuration);
        }
        let records: [Record; 2] = registry
            .reserve_batch(2)?
            .try_into()
            .map_err(|_| RuntimeError::Integrity)?;
        let scope = ProjectScope {
            id: ResourceId::new(),
            kind: ScopeKind::Fixture,
        };
        let create = |record: &Record| -> Result<SnapshotIdentity, RuntimeError> {
            let snapshot = registry.snapshots().create_owned_payload(
                record.snapshot,
                record.owner,
                scope,
                PAYLOAD,
            )?;
            if snapshot.identity != expected_payload(record.snapshot, scope, PAYLOAD)? {
                return Err(RuntimeError::Integrity);
            }
            registry.prepared(record.id)?;
            Ok(snapshot.identity)
        };
        let keys = [records[0].id, records[1].id];
        let result = (|| {
            let baseline = create(&records[0])?;
            let changed = create(&records[1])?;
            Ok(Self {
                progress: None,
                plan: RuntimePlan {
                    id,
                    ..RuntimePlan::new(fixture, fault, baseline, changed)
                },
                scope,
                records: keys,
            })
        })();
        if result.is_err() && discard(registry, keys).is_err() {
            return Err(RuntimeError::Cleanup);
        }
        result
    }

    pub fn plan(&self) -> &RuntimePlan {
        &self.plan
    }

    pub(crate) fn resource_ids(&self) -> [ResourceId; 2] {
        self.records
    }

    pub fn discard(&self, registry: &Registry) -> Result<(), RuntimeError> {
        discard(registry, self.records)
    }

    pub(crate) fn target(&self, fault: bool) -> (ResourceId, TestSpec) {
        if let Some(app) = self.plan.application() {
            let mut schedule = self.plan.schedule;
            if !fault {
                schedule.requests = &[];
                schedule.delay_ms = 0;
                schedule.restore_service = false;
            }
            let data = serde_json::to_string(&(&app.config, schedule, app.dependencies.is_some()))
                .expect("fixed HTTP schema");
            let (exe, args) = if app.config.profile == Profile::Python {
                (
                    "/usr/local/bin/python3",
                    vec![
                        "-I",
                        "-B",
                        "-u",
                        "-c",
                        concat!(
                            include_str!("runtime_proxy.py"),
                            "\n",
                            include_str!("runtime_http.py")
                        ),
                        &data,
                    ],
                )
            } else {
                (
                    "/usr/local/bin/node",
                    vec![
                        "--no-warnings",
                        "--v8-pool-size=1",
                        "--eval",
                        include_str!("runtime_http.cjs"),
                        &data,
                    ],
                )
            };
            return (
                self.records[usize::from(fault)],
                TestSpec {
                    image: self.plan.image.clone(),
                    executable: exe.into(),
                    arguments: args.into_iter().map(str::to_owned).collect(),
                    network: self.plan.network,
                    limits: self.plan.limits,
                },
            );
        }
        let fixture = match self.plan.fixture {
            Fixture::Defensive => "defensive",
            Fixture::Fragile => "fragile",
            Fixture::Imported => unreachable!(),
        };
        let schedule = self.plan.schedule;
        let args = if fault {
            (
                schedule.fault.key(),
                schedule
                    .requests
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
                schedule.delay_ms.to_string(),
            )
        } else {
            ("baseline", "-".into(), "0".into())
        };
        let arguments = [
            "-I",
            "-B",
            "-u",
            "/workspace/runtime.py",
            fixture,
            args.0,
            &args.1,
            &args.2,
        ]
        .map(str::to_owned)
        .to_vec();
        (
            self.records[usize::from(fault)],
            TestSpec {
                image: self.plan.image.clone(),
                executable: "/usr/local/bin/python3".into(),
                arguments,
                limits: self.plan.limits,
                network: self.plan.network,
            },
        )
    }

    pub(crate) fn verify(&self, registry: &Registry, fault: bool) -> Result<PathBuf, RuntimeError> {
        let expected = if fault {
            &self.plan.fault_snapshot
        } else {
            &self.plan.baseline
        };
        let record = registry.get(self.records[usize::from(fault)])?;
        let (actual, path) = registry
            .snapshots()
            .owned_payload(record.snapshot, record.owner)?;
        if let Some(app) = self.plan.application() {
            if &actual.identity != expected
                || actual.scope.kind != ScopeKind::Imported
                || !actual
                    .inventory
                    .files
                    .iter()
                    .any(|f| f.path == app.config.entry)
            {
                return Err(RuntimeError::Integrity);
            }
            return Ok(path);
        }
        if &actual.identity != expected
            || actual.scope != self.scope
            || expected_payload(record.snapshot, self.scope, PAYLOAD)? != *expected
        {
            return Err(RuntimeError::Integrity);
        }
        Ok(path)
    }
}

impl RuntimePlan {
    pub fn confirmation_text(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

impl AuthorizedRuntime {
    pub(crate) fn deadline(&self) -> Instant {
        self.expiry.min(self.plan.prepared + MAX_PLAN_AGE)
    }
}

pub(super) fn discard(registry: &Registry, records: [ResourceId; 2]) -> Result<(), RuntimeError> {
    let mut failed = false;
    for record in records {
        failed |= registry.cleanup_prepared(record).is_err();
    }
    if failed {
        Err(RuntimeError::Cleanup)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeProgress {
    PreparingResources,
    StartingDependency,
    StartingApplication,
    WaitingForReadiness,
    ApplyingFault,
    ObservingRecovery,
    Baseline,
    Fault,
    Cleanup,
}

pub struct RuntimeEvidence {
    pub application: Option<Application>,
    pub id: ResourceId,
    pub fixture: Fixture,
    pub schedule: Schedule,
    pub baseline: Option<FixtureResult>,
    pub fault: Option<FixtureResult>,
    pub cleanup_verified: bool,
}

pub async fn execute(
    docker: &Docker,
    registry: &Registry,
    prepared: PreparedRuntime,
    permit: AuthorizedRuntime,
    cancellation: watch::Receiver<bool>,
    progress: watch::Sender<RuntimeProgress>,
) -> Result<RuntimeEvidence, IsolationError> {
    execute_tracked(
        docker,
        registry,
        prepared,
        permit,
        cancellation,
        progress,
        None,
    )
    .await
}

pub(crate) async fn execute_tracked(
    docker: &Docker,
    registry: &Registry,
    prepared: PreparedRuntime,
    permit: AuthorizedRuntime,
    mut cancellation: watch::Receiver<bool>,
    progress: watch::Sender<RuntimeProgress>,
    lifecycle: Option<ExecutionLifecycle<'_>>,
) -> Result<RuntimeEvidence, IsolationError> {
    if &prepared.plan != permit.plan() {
        return Err(Rejection::PlanChanged.into());
    }
    let deadline = (Instant::now() + Duration::from_millis(u64::from(prepared.plan.total_ms)))
        .min(permit.deadline());
    if let Some(run) = &lifecycle {
        let stopped = if *cancellation.borrow() || cancellation.has_changed().is_err() {
            Some(RunOutcome::Cancelled)
        } else if Instant::now() >= deadline {
            Some(RunOutcome::TimedOut)
        } else if permit.revalidate().is_err() {
            Some(RunOutcome::Rejected)
        } else if run.transition(Event::Start, deadline).is_err() {
            Some(RunOutcome::Failed)
        } else {
            None
        };
        if let Some(outcome) = stopped {
            let terminal = registry.stop_experiment(run.id, outcome);
            let cleaned = prepared.discard(registry).is_ok();
            terminal?;
            registry.record_experiment_cleanup(run.id, cleaned)?;
            return Ok(RuntimeEvidence {
                application: prepared.plan.application.clone(),
                id: prepared.plan.id,
                fixture: prepared.plan.fixture,
                schedule: prepared.plan.schedule,
                baseline: None,
                fault: None,
                cleanup_verified: cleaned,
            });
        }
    }
    let mut prepared = prepared;
    if prepared.plan.application.is_some() {
        prepared.progress = Some(progress.clone());
        progress.send_replace(RuntimeProgress::PreparingResources);
    } else {
        progress.send_replace(RuntimeProgress::Baseline);
    }
    let baseline = docker
        .execute_runtime_stage(
            registry,
            &prepared,
            &permit,
            false,
            deadline,
            &mut cancellation,
        )
        .await;
    let first = crate::runtime_results::observed(
        Some(&baseline),
        prepared.plan.fixture,
        None,
        prepared.plan.application(),
    );
    let passed = first.verdict == crate::runtime_results::Verdict::Resilient;
    let mut evidence_stored = Ok(());
    if let Some(run) = &lifecycle {
        evidence_stored = run.registry.record_stage(
            run.id,
            0,
            &crate::experiment::observations::StageEvidence::runtime(None, first),
        );
    }
    let fault = if passed
        && evidence_stored.is_ok()
        && !*cancellation.borrow()
        && cancellation.has_changed().is_ok()
        && Instant::now() < deadline
        && permit.revalidate().is_ok()
        && lifecycle
            .as_ref()
            .is_none_or(|run| run.transition(Event::BaselinePassed, deadline).is_ok())
    {
        progress.send_replace(if prepared.plan.application.is_some() {
            RuntimeProgress::PreparingResources
        } else {
            RuntimeProgress::Fault
        });
        Some(
            docker
                .execute_runtime_stage(
                    registry,
                    &prepared,
                    &permit,
                    true,
                    deadline,
                    &mut cancellation,
                )
                .await,
        )
    } else {
        None
    };
    let mut incomplete = false;
    if let (Some(run), Some(result)) = (&lifecycle, &fault) {
        let schedule = Some(prepared.plan.schedule);
        let stage = crate::runtime_results::observed(
            Some(result),
            prepared.plan.fixture,
            schedule,
            prepared.plan.application(),
        );
        incomplete = prepared.plan.application.is_some()
            && stage.verdict == crate::runtime_results::Verdict::Inconclusive;
        evidence_stored = run.registry.record_stage(
            run.id,
            1,
            &crate::experiment::observations::StageEvidence::runtime(schedule, stage),
        );
    }
    progress.send_replace(RuntimeProgress::Cleanup);
    let terminal = lifecycle.as_ref().map(|run| {
        use crate::isolation::Outcome;
        let latest = fault.as_ref().unwrap_or(&baseline).outcome;
        let outcome = match latest {
            _ if evidence_stored.is_err() => RunOutcome::Failed,
            Outcome::Cancelled => RunOutcome::Cancelled,
            Outcome::TimedOut => RunOutcome::TimedOut,
            Outcome::Rejected => RunOutcome::Rejected,
            _ if incomplete => RunOutcome::Failed,
            _ if fault.is_some() => RunOutcome::Completed,
            _ if *cancellation.borrow() || cancellation.has_changed().is_err() => {
                RunOutcome::Cancelled
            }
            _ if Instant::now() >= deadline => RunOutcome::TimedOut,
            _ => RunOutcome::Failed,
        };
        registry.stop_experiment(run.id, outcome)
    });
    let cleanup_verified = prepared.discard(registry).is_ok();
    if let Some(run) = lifecycle {
        if let Some(terminal) = terminal {
            terminal?;
        }
        registry.record_experiment_cleanup(run.id, cleanup_verified)?;
    }
    evidence_stored?;
    Ok(RuntimeEvidence {
        application: prepared.plan.application.clone(),
        id: prepared.plan.id,
        fixture: prepared.plan.fixture,
        schedule: prepared.plan.schedule,
        baseline: Some(baseline),
        fault,
        cleanup_verified,
    })
}
