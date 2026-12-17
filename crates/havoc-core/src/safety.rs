//! Default-deny policy and in-memory native consent for isolated fixtures.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use thiserror::Error;
use uuid::Uuid;

pub const FIXTURE_IMAGE_ID: &str =
    "sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016";
pub const FIXTURE_IMAGE: &str = "docker.io/library/python@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016";
pub(crate) const MAX_PLAN_AGE: Duration = Duration::from_secs(120);
pub(crate) const APPROVAL_TTL: Duration = Duration::from_secs(45);
const MAX_RECORDS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceId(Uuid);

impl ResourceId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ResourceId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for ResourceId {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(out)
    }
}

impl std::str::FromStr for ResourceId {
    type Err = uuid::Error;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(value).map(Self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScopeKind {
    Fixture,
    Imported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectScope {
    pub id: ResourceId,
    pub kind: ScopeKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotIdentity {
    pub id: ResourceId,
    pub digest: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    LinuxContainer,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkPolicy {
    Disabled,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolationRequirements {
    pub mode: ExecutionMode,
    pub network: NetworkPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceLimits {
    pub cpu_millis: u16,
    pub memory_mib: u16,
    pub pids: u16,
    pub tmp_mib: u16,
    pub timeout_ms: u32,
    pub output_bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FixtureScenario {
    Verify,
    Wait,
    Timeout,
}

impl FixtureScenario {
    fn argument(self) -> &'static str {
        match self {
            Self::Verify => "verify",
            Self::Wait | Self::Timeout => "wait",
        }
    }

    fn limits(self) -> ResourceLimits {
        ResourceLimits {
            cpu_millis: 500,
            memory_mib: 64,
            pids: 16,
            tmp_mib: 16,
            timeout_ms: match self {
                Self::Verify => 8_000,
                Self::Wait => 20_000,
                Self::Timeout => 1_500,
            },
            output_bytes: 16 * 1024,
        }
    }

    fn arguments(self) -> Vec<String> {
        ["-I", "-B", "-u", "/workspace/probe.py", self.argument()]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageIdentity {
    pub reference: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPlan {
    pub id: ResourceId,
    pub scope: ProjectScope,
    pub snapshot: SnapshotIdentity,
    pub scenario: FixtureScenario,
    pub isolation: IsolationRequirements,
    pub limits: ResourceLimits,
    pub image: ImageIdentity,
    pub executable: String,
    pub arguments: Vec<String>,
    #[serde(skip)]
    prepared: Instant,
}

impl ExecutionPlan {
    pub fn fixture(
        scope: ProjectScope,
        snapshot: SnapshotIdentity,
        scenario: FixtureScenario,
    ) -> Self {
        Self {
            id: ResourceId::new(),
            scope,
            snapshot,
            scenario,
            isolation: IsolationRequirements {
                mode: ExecutionMode::LinuxContainer,
                network: NetworkPolicy::Disabled,
            },
            limits: scenario.limits(),
            image: ImageIdentity {
                reference: FIXTURE_IMAGE.to_owned(),
                id: FIXTURE_IMAGE_ID.to_owned(),
            },
            executable: "/usr/local/bin/python3".to_owned(),
            arguments: scenario.arguments(),
            prepared: Instant::now(),
        }
    }

    pub fn validate(&self) -> Result<(), Rejection> {
        self.validate_at(Instant::now())
    }

    fn validate_at(&self, now: Instant) -> Result<(), Rejection> {
        if now.saturating_duration_since(self.prepared) >= MAX_PLAN_AGE {
            return Err(Rejection::StalePlan);
        }
        if self.scope.kind != ScopeKind::Fixture {
            return Err(Rejection::ImportedExecution);
        }
        if self.isolation.mode != ExecutionMode::LinuxContainer
            || self.isolation.network != NetworkPolicy::Disabled
        {
            return Err(Rejection::UnsupportedIsolation);
        }
        if self.image.reference != FIXTURE_IMAGE || self.image.id != FIXTURE_IMAGE_ID {
            return Err(Rejection::UntrustedImage);
        }
        if !valid_digest(&self.snapshot.digest) {
            return Err(Rejection::InvalidSnapshot);
        }
        if self.limits != self.scenario.limits() {
            return Err(Rejection::InvalidLimits);
        }
        if self.executable != "/usr/local/bin/python3"
            || self.arguments != self.scenario.arguments()
        {
            return Err(Rejection::UnsupportedCommand);
        }
        Ok(())
    }
}

pub(crate) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Rejection {
    #[error("Prepare a fresh isolation plan.")]
    StalePlan,
    #[error("Imported project execution is unavailable.")]
    ImportedExecution,
    #[error("The plan requires Linux isolation with networking disabled.")]
    UnsupportedIsolation,
    #[error("The plan refers to an unapproved image.")]
    UntrustedImage,
    #[error("The snapshot identity is invalid.")]
    InvalidSnapshot,
    #[error("The plan's resource limits are outside the fixture policy.")]
    InvalidLimits,
    #[error("The executable or arguments are outside the fixture policy.")]
    UnsupportedCommand,
    #[error("Approve this exact plan in the native confirmation dialog.")]
    ApprovalRequired,
    #[error("The native approval expired.")]
    ApprovalExpired,
    #[error("The approved plan has changed.")]
    PlanChanged,
    #[error("This plan has already been used.")]
    Replayed,
    #[error("The authorization store is unavailable.")]
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthorizationState {
    Required,
    Approved,
    Expired,
    Consumed,
}

struct Approval<P> {
    plan: P,
    until: Instant,
    retain_until: Instant,
    used: bool,
}

#[derive(Default)]
pub struct Authorizations(ApprovalStore<ExecutionPlan>);

pub struct AuthorizedPlan(ExecutionPlan, Instant);

impl AuthorizedPlan {
    pub fn plan(&self) -> &ExecutionPlan {
        &self.0
    }

    pub fn revalidate(&self) -> Result<(), Rejection> {
        let now = Instant::now();
        self.0.validate_at(now)?;
        if now >= self.1 {
            return Err(Rejection::ApprovalExpired);
        }
        Ok(())
    }
}

impl Authorizations {
    /// Call only after the trusted native confirmation surface returns affirmative consent.
    pub fn record_native_approval(&self, plan: &ExecutionPlan) -> Result<(), Rejection> {
        self.approve_at(plan, Instant::now())
    }

    pub fn state(&self, id: ResourceId) -> Result<AuthorizationState, Rejection> {
        self.0.state(id)
    }

    pub fn consume(&self, plan: &ExecutionPlan) -> Result<AuthorizedPlan, Rejection> {
        self.consume_at(plan, Instant::now())
    }

    fn approve_at(&self, plan: &ExecutionPlan, now: Instant) -> Result<(), Rejection> {
        plan.validate_at(now)?;
        self.0.approve(plan.id, plan, now)
    }

    fn consume_at(&self, plan: &ExecutionPlan, now: Instant) -> Result<AuthorizedPlan, Rejection> {
        plan.validate_at(now)?;
        let until = self.0.consume(plan.id, plan, now)?;
        Ok(AuthorizedPlan(plan.clone(), until))
    }
}

pub(crate) struct ApprovalStore<P>(Mutex<BTreeMap<ResourceId, Approval<P>>>);

impl<P> Default for ApprovalStore<P> {
    fn default() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }
}

impl<P: Clone + PartialEq> ApprovalStore<P> {
    pub(crate) fn state(&self, id: ResourceId) -> Result<AuthorizationState, Rejection> {
        let approvals = self.0.lock().map_err(|_| Rejection::Unavailable)?;
        Ok(match approvals.get(&id) {
            Some(record) if record.used => AuthorizationState::Consumed,
            Some(record) if Instant::now() >= record.until => AuthorizationState::Expired,
            Some(_) => AuthorizationState::Approved,
            None => AuthorizationState::Required,
        })
    }

    pub(crate) fn approve(&self, id: ResourceId, plan: &P, now: Instant) -> Result<(), Rejection> {
        let mut approvals = self.0.lock().map_err(|_| Rejection::Unavailable)?;
        if let Some(record) = approvals.get(&id) {
            if record.used {
                return Err(Rejection::Replayed);
            }
            if &record.plan != plan {
                return Err(Rejection::PlanChanged);
            }
        }
        approvals
            .retain(|_, record| now.saturating_duration_since(record.retain_until) < MAX_PLAN_AGE);
        if approvals.len() >= MAX_RECORDS && !approvals.contains_key(&id) {
            return Err(Rejection::Unavailable);
        }
        approvals.insert(
            id,
            Approval {
                plan: plan.clone(),
                until: now + APPROVAL_TTL,
                retain_until: now,
                used: false,
            },
        );
        Ok(())
    }

    pub(crate) fn consume(
        &self,
        id: ResourceId,
        plan: &P,
        now: Instant,
    ) -> Result<Instant, Rejection> {
        let mut approvals = self.0.lock().map_err(|_| Rejection::Unavailable)?;
        let record = approvals.get_mut(&id).ok_or(Rejection::ApprovalRequired)?;
        if &record.plan != plan {
            return Err(Rejection::PlanChanged);
        }
        if record.used {
            return Err(Rejection::Replayed);
        }
        if now >= record.until {
            return Err(Rejection::ApprovalExpired);
        }
        record.used = true;
        Ok(record.until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> ExecutionPlan {
        ExecutionPlan::fixture(
            ProjectScope {
                id: ResourceId::new(),
                kind: ScopeKind::Fixture,
            },
            SnapshotIdentity {
                id: ResourceId::new(),
                digest: "a".repeat(64),
            },
            FixtureScenario::Verify,
        )
    }

    #[test]
    fn denies_without_consent_and_after_expiration() {
        let auth = Authorizations::default();
        let plan = plan();
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::ApprovalRequired));
        auth.record_native_approval(&plan).unwrap();
        assert_eq!(
            auth.consume_at(&plan, Instant::now() + APPROVAL_TTL).err(),
            Some(Rejection::ApprovalExpired)
        );
        assert_eq!(
            auth.consume_at(&plan, Instant::now() + MAX_PLAN_AGE).err(),
            Some(Rejection::StalePlan)
        );
    }

    #[test]
    fn binds_project_and_snapshot_and_rejects_replay() {
        let auth = Authorizations::default();
        let plan = plan();
        auth.record_native_approval(&plan).unwrap();
        let mut changed = plan.clone();
        changed.scope.id = ResourceId::new();
        assert_eq!(auth.consume(&changed).err(), Some(Rejection::PlanChanged));
        changed = plan.clone();
        changed.snapshot.digest = "b".repeat(64);
        assert_eq!(auth.consume(&changed).err(), Some(Rejection::PlanChanged));
        assert!(auth.consume(&plan).unwrap().revalidate().is_ok());
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::Replayed));
        assert_eq!(auth.record_native_approval(&plan), Err(Rejection::Replayed));
    }

    #[test]
    fn denies_host_execution_imported_scopes_changed_commands_and_invalid_limits() {
        let original = plan();
        let mut changed = original.clone();
        changed.isolation.mode = ExecutionMode::Host;
        assert_eq!(changed.validate(), Err(Rejection::UnsupportedIsolation));
        changed = original.clone();
        changed.isolation.network = NetworkPolicy::External;
        assert_eq!(changed.validate(), Err(Rejection::UnsupportedIsolation));
        changed = original.clone();
        changed.scope.kind = ScopeKind::Imported;
        assert_eq!(changed.validate(), Err(Rejection::ImportedExecution));
        changed = original.clone();
        changed.limits.memory_mib = 0;
        assert_eq!(changed.validate(), Err(Rejection::InvalidLimits));
        changed = original.clone();
        changed.arguments.push("unapproved".to_owned());
        assert_eq!(changed.validate(), Err(Rejection::UnsupportedCommand));
        changed = original;
        changed.image.id.clear();
        assert_eq!(changed.validate(), Err(Rejection::UntrustedImage));
    }

    #[test]
    fn only_one_concurrent_consumer_gets_the_authorized_plan() {
        let auth = Authorizations::default();
        let plan = plan();
        auth.record_native_approval(&plan).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let count = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                barrier.wait();
                auth.consume(&plan).is_ok()
            });
            barrier.wait();
            u8::from(auth.consume(&plan).is_ok()) + u8::from(first.join().unwrap())
        });
        assert_eq!(count, 1);
    }
}
