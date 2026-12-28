//! Explicit, single-use admission for the fixed offline provisioning workload.

use std::time::Instant;

use crate::safety::{
    ApprovalStore, MAX_PLAN_AGE, Rejection, ResourceId, SnapshotIdentity, valid_digest,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    resource: ResourceId,
    snapshot: SnapshotIdentity,
    input_digest: String,
    prepared: Instant,
}

impl Plan {
    pub(crate) fn remaining(&self) -> std::time::Duration {
        MAX_PLAN_AGE.saturating_sub(self.prepared.elapsed())
    }
    pub(crate) fn new(
        resource: ResourceId,
        snapshot: SnapshotIdentity,
        input_digest: String,
    ) -> Result<Self, Rejection> {
        if !valid_digest(&snapshot.digest) || !valid_digest(&input_digest) {
            return Err(Rejection::PlanChanged);
        }
        Ok(Self {
            resource,
            snapshot,
            input_digest,
            prepared: Instant::now(),
        })
    }

    fn validate(&self, now: Instant) -> Result<(), Rejection> {
        if now.saturating_duration_since(self.prepared) >= MAX_PLAN_AGE {
            return Err(Rejection::StalePlan);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Authorizations(ApprovalStore<Plan>);

impl Authorizations {
    pub(crate) fn record_native_approval(&self, plan: &Plan) -> Result<(), Rejection> {
        let now = Instant::now();
        plan.validate(now)?;
        self.0.approve(plan.resource, plan, now)
    }

    pub(crate) fn consume(&self, plan: &Plan) -> Result<Permit, Rejection> {
        self.consume_at(plan, Instant::now())
    }

    fn consume_at(&self, plan: &Plan, now: Instant) -> Result<Permit, Rejection> {
        plan.validate(now)?;
        let until = self.0.consume(plan.resource, plan, now)?;
        Ok(Permit {
            plan: plan.clone(),
            until,
        })
    }
}

pub(crate) struct Permit {
    plan: Plan,
    until: Instant,
}

impl Permit {
    pub(crate) fn binds(
        &self,
        resource: ResourceId,
        snapshot: &SnapshotIdentity,
        input_digest: &str,
    ) -> bool {
        self.plan.resource == resource
            && &self.plan.snapshot == snapshot
            && self.plan.input_digest == input_digest
    }

    pub(crate) fn verify(
        &self,
        resource: ResourceId,
        snapshot: &SnapshotIdentity,
        input_digest: &str,
    ) -> Result<(), Rejection> {
        let now = Instant::now();
        self.plan.validate(now)?;
        if now >= self.until {
            return Err(Rejection::ApprovalExpired);
        }
        if !self.binds(resource, snapshot, input_digest) {
            return Err(Rejection::PlanChanged);
        }
        Ok(())
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.until.min(self.plan.prepared + MAX_PLAN_AGE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::APPROVAL_TTL;

    fn plan() -> Plan {
        Plan::new(
            ResourceId::new(),
            SnapshotIdentity {
                id: ResourceId::new(),
                digest: "1".repeat(64),
            },
            "2".repeat(64),
        )
        .unwrap()
    }

    #[test]
    fn requires_exact_single_use_approval() {
        let auth = Authorizations::default();
        let plan = plan();
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::ApprovalRequired));
        auth.record_native_approval(&plan).unwrap();
        let mut changed = plan.clone();
        changed.input_digest = "3".repeat(64);
        assert_eq!(auth.consume(&changed).err(), Some(Rejection::PlanChanged));
        let permit = auth.consume(&plan).unwrap();
        assert!(
            permit
                .verify(plan.resource, &plan.snapshot, &plan.input_digest)
                .is_ok()
        );
        assert_eq!(
            permit.verify(plan.resource, &plan.snapshot, &changed.input_digest),
            Err(Rejection::PlanChanged)
        );
        assert_eq!(auth.consume(&plan).err(), Some(Rejection::Replayed));
    }

    #[test]
    fn expired_approval_cannot_start_provisioning() {
        let auth = Authorizations::default();
        let plan = plan();
        let now = Instant::now();
        auth.0.approve(plan.resource, &plan, now).unwrap();
        assert_eq!(
            auth.consume_at(&plan, now + APPROVAL_TTL).err(),
            Some(Rejection::ApprovalExpired)
        );
    }
}
