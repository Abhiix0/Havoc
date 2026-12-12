use std::{path::PathBuf, time::Duration};

use serde::Serialize;
use thiserror::Error;
use tokio::sync::watch;

use super::*;
use crate::{
    isolation::{Docker, FixtureResult, IsolationError, Outcome},
    mutation_plan::TestSpec,
    registry::{Record, Registry, RegistryError},
    safety::{ProjectScope, ScopeKind},
    snapshot::{SnapshotError, expected_payload},
};

const PAYLOAD: &[(&str, &[u8])] = &[("runtime.py", include_bytes!("runtime_fixture.py"))];

#[derive(Debug, Error)]
pub enum RuntimeError {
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
    plan: RuntimePlan,
    scope: ProjectScope,
    records: [ResourceId; 2],
}

impl PreparedRuntime {
    pub fn prepare(
        registry: &Registry,
        fixture: Fixture,
        fault: Fault,
    ) -> Result<Self, RuntimeError> {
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
                plan: RuntimePlan::new(fixture, fault, baseline, changed),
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

    pub fn discard(&self, registry: &Registry) -> Result<(), RuntimeError> {
        discard(registry, self.records)
    }

    pub(crate) fn target(&self, fault: bool) -> (ResourceId, TestSpec) {
        let fixture = match self.plan.fixture {
            Fixture::Defensive => "defensive",
            Fixture::Fragile => "fragile",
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

fn discard(registry: &Registry, records: [ResourceId; 2]) -> Result<(), RuntimeError> {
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
    Baseline,
    Fault,
    Cleanup,
}

pub struct RuntimeEvidence {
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
    mut cancellation: watch::Receiver<bool>,
    progress: watch::Sender<RuntimeProgress>,
) -> Result<RuntimeEvidence, IsolationError> {
    if &prepared.plan != permit.plan() {
        return Err(Rejection::PlanChanged.into());
    }
    let deadline = (Instant::now() + Duration::from_millis(u64::from(prepared.plan.total_ms)))
        .min(permit.deadline());
    progress.send_replace(RuntimeProgress::Baseline);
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
    let passed = baseline.outcome == Outcome::Passed
        && baseline.exit_code == Some(0)
        && baseline.cleanup_verified
        && baseline.error.is_none()
        && !baseline.truncated
        && baseline.stderr.is_empty();
    let fault = if passed
        && !*cancellation.borrow()
        && cancellation.has_changed().is_ok()
        && Instant::now() < deadline
        && permit.revalidate().is_ok()
    {
        progress.send_replace(RuntimeProgress::Fault);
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
    progress.send_replace(RuntimeProgress::Cleanup);
    let cleanup_verified = prepared.discard(registry).is_ok();
    Ok(RuntimeEvidence {
        id: prepared.plan.id,
        fixture: prepared.plan.fixture,
        schedule: prepared.plan.schedule,
        baseline: Some(baseline),
        fault,
        cleanup_verified,
    })
}
