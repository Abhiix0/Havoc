//! Closed runtime policy for owned fixtures and explicitly selected HTTP applications.

#[path = "runtime_application.rs"]
mod application;
pub use application::{Application, Assertion, Configuration, Method, Profile, check_application};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::safety::{
    ApprovalStore, AuthorizationState, FIXTURE_IMAGE, FIXTURE_IMAGE_ID, ImageIdentity,
    MAX_PLAN_AGE, NetworkPolicy, Rejection, ResourceId, ResourceLimits, SnapshotIdentity,
    valid_digest,
};

pub const REQUESTS: u8 = 5;
pub const TOTAL_MS: u32 = 38_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fixture {
    Defensive,
    Fragile,
    Imported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fault {
    Latency,
    UnavailableResponse,
    InterruptedConnection,
    MalformedBody,
    DependencyUnavailable,
    TerminateService,
    Intermittent,
}

impl Fault {
    pub const ALL: [Self; 7] = [
        Self::Latency,
        Self::UnavailableResponse,
        Self::InterruptedConnection,
        Self::MalformedBody,
        Self::DependencyUnavailable,
        Self::TerminateService,
        Self::Intermittent,
    ];

    pub fn schedule(self) -> Schedule {
        Schedule {
            fault: self,
            requests: if self == Self::Intermittent {
                &[2, 4]
            } else {
                &[2]
            },
            delay_ms: if self == Self::Latency { 200 } else { 0 },
            restore_service: matches!(self, Self::DependencyUnavailable | Self::TerminateService),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Latency => "latency",
            Self::UnavailableResponse => "unavailableResponse",
            Self::InterruptedConnection => "interruptedConnection",
            Self::MalformedBody => "malformedBody",
            Self::DependencyUnavailable => "dependencyUnavailable",
            Self::TerminateService => "terminateService",
            Self::Intermittent => "intermittent",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub fault: Fault,
    pub requests: &'static [u8],
    pub delay_ms: u16,
    pub restore_service: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePlan {
    id: ResourceId,
    fixture: Fixture,
    #[serde(skip_serializing_if = "Option::is_none")]
    application: Option<Application>,
    baseline: SnapshotIdentity,
    fault_snapshot: SnapshotIdentity,
    image: ImageIdentity,
    topology: &'static str,
    network: NetworkPolicy,
    schedule: Schedule,
    observation_requests: u8,
    limits: ResourceLimits,
    total_ms: u32,
    #[serde(skip)]
    prepared: Instant,
}

impl RuntimePlan {
    pub(crate) fn selection(&self) -> crate::experiment::Selection {
        crate::experiment::Selection::RuntimeFault {
            fixture: self.fixture,
            application: self.application.clone().map(Box::new),
            fault: self.schedule.fault,
        }
    }

    pub fn application(&self) -> Option<&Application> {
        self.application.as_ref()
    }
    pub fn id(&self) -> ResourceId {
        self.id
    }

    pub fn new(
        fixture: Fixture,
        fault: Fault,
        baseline: SnapshotIdentity,
        fault_snapshot: SnapshotIdentity,
    ) -> Self {
        Self {
            id: ResourceId::new(),
            application: None,
            fixture,
            baseline,
            fault_snapshot,
            image: ImageIdentity {
                reference: FIXTURE_IMAGE.into(),
                id: FIXTURE_IMAGE_ID.into(),
            },
            topology: "single container; loopback; fixed dependency route",
            schedule: fault.schedule(),
            observation_requests: REQUESTS,
            network: NetworkPolicy::Disabled,
            limits: limits(),
            total_ms: TOTAL_MS,
            prepared: Instant::now(),
        }
    }

    fn validate(&self, now: Instant) -> Result<(), Rejection> {
        if now.saturating_duration_since(self.prepared) >= MAX_PLAN_AGE {
            return Err(Rejection::StalePlan);
        }
        if let Some(app) = &self.application {
            if self.fixture != Fixture::Imported
                || !app.valid()
                || self.image != app.config.profile.image()
            {
                return Err(Rejection::PlanChanged);
            }
        } else if self.fixture == Fixture::Imported
            || self.image.reference != FIXTURE_IMAGE
            || self.image.id != FIXTURE_IMAGE_ID
        {
            return Err(Rejection::UntrustedImage);
        }
        if self.baseline.id == self.fault_snapshot.id
            || !valid_digest(&self.baseline.digest)
            || !valid_digest(&self.fault_snapshot.digest)
        {
            return Err(Rejection::InvalidSnapshot);
        }
        if self.network != NetworkPolicy::Disabled
            || self.topology != "single container; loopback; fixed dependency route"
        {
            return Err(Rejection::UnsupportedIsolation);
        }
        if self.schedule != self.schedule.fault.schedule()
            || self.limits != limits()
            || self.total_ms != TOTAL_MS
            || self.observation_requests
                != self
                    .application
                    .as_ref()
                    .map_or(REQUESTS, |a| a.config.count)
        {
            return Err(Rejection::InvalidLimits);
        }
        Ok(())
    }
}

const fn limits() -> ResourceLimits {
    ResourceLimits {
        cpu_millis: 500,
        memory_mib: 64,
        pids: 16,
        tmp_mib: 16,
        timeout_ms: 15_000,
        output_bytes: 16 * 1024,
    }
}

#[derive(Default)]
pub struct RuntimeAuthorizations(ApprovalStore<RuntimePlan>);

pub struct AuthorizedRuntime {
    plan: RuntimePlan,
    expiry: Instant,
}

impl RuntimeAuthorizations {
    /// Record only the affirmative result of the trusted native confirmation.
    pub fn record_native_approval(&self, plan: &RuntimePlan) -> Result<(), Rejection> {
        let now = Instant::now();
        plan.validate(now)?;
        self.0.approve(plan.id, plan, now)
    }

    pub fn state(&self, id: ResourceId) -> Result<AuthorizationState, Rejection> {
        self.0.state(id)
    }

    pub fn consume(&self, plan: &RuntimePlan) -> Result<AuthorizedRuntime, Rejection> {
        let now = Instant::now();
        plan.validate(now)?;
        let expiry = self.0.consume(plan.id, plan, now)?;
        Ok(AuthorizedRuntime {
            plan: plan.clone(),
            expiry,
        })
    }
}

impl AuthorizedRuntime {
    pub fn plan(&self) -> &RuntimePlan {
        &self.plan
    }

    pub fn revalidate(&self) -> Result<(), Rejection> {
        let now = Instant::now();
        self.plan.validate(now)?;
        if now >= self.expiry {
            return Err(Rejection::ApprovalExpired);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> RuntimePlan {
        let snapshot = || SnapshotIdentity {
            id: ResourceId::new(),
            digest: "a".repeat(64),
        };
        RuntimePlan::new(Fixture::Defensive, Fault::Latency, snapshot(), snapshot())
    }

    #[test]
    fn rejects_unapproved_changed_and_stale_plans() {
        let auth = RuntimeAuthorizations::default();
        let plan = plan();
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::ApprovalRequired));
        auth.record_native_approval(&plan).unwrap();
        let mut changed = plan.clone();
        changed.fixture = Fixture::Fragile;
        assert_eq!(auth.consume(&changed).err(), Some(Rejection::PlanChanged));
        changed.schedule.delay_ms = 500;
        assert_eq!(auth.consume(&changed).err(), Some(Rejection::InvalidLimits));
        assert_eq!(
            plan.validate(plan.prepared + MAX_PLAN_AGE),
            Err(Rejection::StalePlan)
        );
        assert!(serde_json::from_str::<Fault>(r#""externalTarget""#).is_err());
    }

    #[test]
    fn approval_can_only_be_consumed_once_concurrently() {
        let auth = RuntimeAuthorizations::default();
        let plan = plan();
        auth.record_native_approval(&plan).unwrap();
        let consumed = std::thread::scope(|scope| {
            let a = scope.spawn(|| auth.consume(&plan).is_ok());
            let b = scope.spawn(|| auth.consume(&plan).is_ok());
            usize::from(a.join().unwrap()) + usize::from(b.join().unwrap())
        });
        assert_eq!(consumed, 1);
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::Replayed));
    }

    proptest::proptest! {
        #[test]
        fn schedules_are_repeatable_unique_and_leave_recovery_requests(index in 0usize..7) {
            let fault = Fault::ALL[index];
            let schedule = fault.schedule();
            proptest::prop_assert_eq!(schedule, fault.schedule());
            let expected: &[u8] = if fault == Fault::Intermittent { &[2, 4] } else { &[2] };
            proptest::prop_assert_eq!(schedule.requests, expected);
            proptest::prop_assert_eq!(schedule.delay_ms, if fault == Fault::Latency { 200 } else { 0 });
            proptest::prop_assert!(schedule.requests.windows(2).all(|pair| pair[0] < pair[1]));
            proptest::prop_assert!(schedule.requests.iter().all(|&index| (2..REQUESTS).contains(&index)));
        }
    }
}

#[path = "runtime_execution.rs"]
pub(crate) mod execution;
pub(crate) use application::prepare as prepare_application;
pub use execution::{PreparedRuntime, RuntimeError, RuntimeEvidence, RuntimeProgress, execute};

#[cfg(all(test, windows))]
#[path = "runtime_docker.rs"]
mod docker_tests;

#[cfg(all(test, windows))]
#[path = "runtime_campaign_tests.rs"]
mod campaign_tests;
