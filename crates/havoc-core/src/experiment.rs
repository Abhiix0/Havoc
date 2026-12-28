//! Common experiment identity and evidence model for the isolated engines.

#[path = "experiment_lifecycle.rs"]
pub mod lifecycle;

#[path = "experiment_coordinator.rs"]
pub mod coordinator;

#[path = "experiment_history.rs"]
pub mod history;

#[path = "experiment_evidence.rs"]
pub mod observations;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{mutation_plan, mutation_results, runtime, runtime_results, safety::ResourceId};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "family", rename_all = "camelCase")]
pub enum Selection {
    SourceMutation {
        fixture: mutation_plan::Fixture,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unittest: Option<crate::unittest::Discovery>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wheels: Option<Box<crate::compatibility::WheelBinding>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<crate::node_test::NodeTests>,
    },
    RuntimeFault {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        application: Option<Box<runtime::Application>>,
        fixture: runtime::Fixture,
        fault: runtime::Fault,
    },
}

#[derive(Clone, Copy)]
pub enum PlanRef<'a> {
    SourceMutation(&'a mutation_plan::Plan),
    RuntimeFault(&'a runtime::RuntimePlan),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanIdentity {
    schema_version: u32,
    id: ResourceId,
    selection: Selection,
    fingerprint: String,
}

impl PlanIdentity {
    pub fn id(&self) -> ResourceId {
        self.id
    }

    pub fn selection(&self) -> Selection {
        self.selection.clone()
    }

    pub fn validate(&self) -> bool {
        self.schema_version == SCHEMA_VERSION
            && self
                .fingerprint
                .strip_prefix("sha256:")
                .is_some_and(crate::safety::valid_digest)
    }
}

impl PlanRef<'_> {
    /// Fingerprints describe the approved specification. Approvals themselves
    /// remain in memory and compare the original immutable family plan.
    pub fn identity(self) -> Result<PlanIdentity, serde_json::Error> {
        let (id, selection, bytes) = match self {
            Self::SourceMutation(plan) => (
                plan.id(),
                Selection::SourceMutation {
                    fixture: plan.fixture,
                    unittest: plan.unittest,
                    node: plan.node.clone(),
                    wheels: plan.wheels.clone().map(Box::new),
                },
                serde_json::to_vec(plan)?,
            ),
            Self::RuntimeFault(plan) => (plan.id(), plan.selection(), serde_json::to_vec(plan)?),
        };
        let mut hash = Sha256::new();
        hash.update(SCHEMA_VERSION.to_be_bytes());
        hash.update([match selection {
            Selection::SourceMutation { .. } => 0,
            Selection::RuntimeFault { .. } => 1,
        }]);
        hash.update(bytes);
        Ok(PlanIdentity {
            schema_version: SCHEMA_VERSION,
            id,
            selection,
            fingerprint: format!("sha256:{:x}", hash.finalize()),
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "family", content = "report", rename_all = "camelCase")]
pub enum Evidence {
    SourceMutation(mutation_results::Report),
    RuntimeFault(Box<runtime_results::Report>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Completeness {
    Complete,
    Partial,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cleanup {
    Pending,
    Verified,
    RecoveryRequired,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::{FIXTURE_IMAGE_ID, SnapshotIdentity};

    #[test]
    fn runtime_identity_is_stable_and_versioned() {
        let snapshot = || SnapshotIdentity {
            id: ResourceId::new(),
            digest: FIXTURE_IMAGE_ID.into(),
        };
        let plan = runtime::RuntimePlan::new(
            runtime::Fixture::Defensive,
            runtime::Fault::Intermittent,
            snapshot(),
            snapshot(),
        );
        let identity = PlanRef::RuntimeFault(&plan).identity().unwrap();
        assert_eq!(
            identity,
            PlanRef::RuntimeFault(&plan.clone()).identity().unwrap()
        );
        assert_eq!(identity.id(), plan.id());
        assert!(identity.validate());
        let mut json = serde_json::to_value(&identity).unwrap();
        assert_eq!(
            serde_json::from_value::<PlanIdentity>(json.clone()).unwrap(),
            identity
        );
        json["schemaVersion"] = 2.into();
        assert!(
            !serde_json::from_value::<PlanIdentity>(json)
                .unwrap()
                .validate()
        );
    }
}
