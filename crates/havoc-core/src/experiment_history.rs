//! Bounded experiment history stored separately from authoritative ownership rows.
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    experiment::PlanIdentity,
    registry::{Registry, RegistryError, Stage},
    safety::ResourceId,
};

const MAX_DOCUMENT_BYTES: usize = 16 * 1024;
const MAX_PAGE: u32 = 50;

pub(crate) const MIGRATE: &str = "
BEGIN IMMEDIATE;
CREATE TABLE experiments (
    id TEXT PRIMARY KEY,
    plan TEXT NOT NULL CHECK(length(CAST(plan AS BLOB)) <= 16384),
    created_at INTEGER NOT NULL,
    completed_at INTEGER,
    conclusion TEXT CHECK(length(CAST(conclusion AS BLOB)) <= 16384),
    interrupted INTEGER NOT NULL DEFAULT 0 CHECK(interrupted IN (0, 1))
) STRICT;
CREATE INDEX experiment_history_order ON experiments(created_at DESC, id DESC);
CREATE TABLE experiment_resources (
    experiment_id TEXT NOT NULL,
    resource_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (experiment_id, resource_id)
) STRICT;
PRAGMA user_version=3;
COMMIT;";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub plan: PlanIdentity,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    pub conclusion: Option<Conclusion>,
    pub interrupted: bool,
    pub unresolved_resources: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "family",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Conclusion {
    SourceMutation {
        baseline: crate::mutation_results::Verdict,
        mutants: Vec<crate::mutation_results::Verdict>,
    },
    RuntimeFault {
        baseline: crate::runtime_results::Verdict,
        fault: crate::runtime_results::Verdict,
        recovery: crate::runtime_results::Recovery,
        baseline_metrics: Option<crate::runtime_results::Metrics>,
        fault_metrics: Option<crate::runtime_results::Metrics>,
    },
}

impl Registry {
    pub(crate) fn experiment_for_resource(
        &self,
        resource: ResourceId,
    ) -> Result<Option<ResourceId>, RegistryError> {
        let id: Option<String> = self
            .db()?
            .query_row(
                "SELECT experiment_id FROM experiment_resources WHERE resource_id=?1",
                [resource.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        id.map(|id| id.parse().map_err(|_| RegistryError::Corrupt))
            .transpose()
    }

    pub(crate) fn begin_experiment(
        &self,
        plan: &PlanIdentity,
        resources: &[ResourceId],
    ) -> Result<(), RegistryError> {
        if !plan.validate()
            || !(2..=1 + crate::mutation_plan::MAX_MUTANTS).contains(&resources.len())
        {
            return Err(RegistryError::Corrupt);
        }
        let mut db = self.db()?;
        let transaction = db.transaction()?;
        let id = plan.id().to_string();
        transaction.execute(
            "INSERT INTO experiments(id, plan, created_at) VALUES (?1, ?2, unixepoch())",
            params![id, encode(plan)?],
        )?;
        for resource in resources {
            if transaction.execute(
                "INSERT INTO experiment_resources(experiment_id, resource_id)
                 SELECT ?1, id FROM records WHERE id = ?2 AND stage IN ('intent', 'prepared')",
                params![id, resource.to_string()],
            )? != 1
            {
                return Err(RegistryError::Transition);
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn finish_experiment(
        &self,
        id: ResourceId,
        conclusion: &Conclusion,
    ) -> Result<(), RegistryError> {
        if self.db()?.execute(
            "UPDATE experiments SET conclusion=?2, completed_at=unixepoch()
             WHERE id=?1 AND completed_at IS NULL",
            params![id.to_string(), encode(conclusion)?],
        )? != 1
        {
            return Err(RegistryError::Transition);
        }
        Ok(())
    }

    /// Invoke during startup while holding the existing exclusive registry lock.
    pub(crate) fn mark_interrupted_experiments(&self) -> Result<(), RegistryError> {
        self.db()?.execute(
            "UPDATE experiments SET interrupted=1, completed_at=unixepoch()
             WHERE completed_at IS NULL",
            [],
        )?;
        Ok(())
    }

    pub fn experiment_history(&self, offset: u32, count: u32) -> Result<Vec<Entry>, RegistryError> {
        let db = self.db()?;
        let mut query = db.prepare(&format!(
            "{SELECT} ORDER BY e.created_at DESC, e.id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = query.query_map([count.min(MAX_PAGE), offset], read_row)?;
        rows.map(|row| hydrate(row?)).collect()
    }

    pub fn experiment_detail(&self, id: ResourceId) -> Result<Option<Entry>, RegistryError> {
        let db = self.db()?;
        db.query_row(
            &format!("{SELECT} WHERE e.id=?1"),
            [id.to_string()],
            read_row,
        )
        .optional()?
        .map(hydrate)
        .transpose()
    }

    pub fn delete_experiment_history(&self, id: ResourceId) -> Result<bool, RegistryError> {
        let mut db = self.db()?;
        let transaction = db.transaction()?;
        let id = id.to_string();
        let removed = transaction.execute(
            "DELETE FROM experiments AS e WHERE e.id=?1 AND e.completed_at IS NOT NULL
             AND NOT EXISTS (
               SELECT 1 FROM experiment_resources AS link
               LEFT JOIN records AS resource ON resource.id=link.resource_id
               WHERE link.experiment_id=e.id AND (resource.stage IS NULL OR resource.stage != ?2)
             )",
            params![id, Stage::Cleaned.name()],
        )? == 1;
        if removed {
            transaction.execute(
                "DELETE FROM experiment_resources WHERE experiment_id=?1",
                [id],
            )?;
        }
        transaction.commit()?;
        Ok(removed)
    }
}

const SELECT: &str =
    "SELECT e.id, e.plan, e.created_at, e.completed_at, e.conclusion, e.interrupted,
    (SELECT count(*) FROM experiment_resources AS link
     LEFT JOIN records AS resource ON resource.id=link.resource_id
     WHERE link.experiment_id=e.id AND (resource.stage IS NULL OR resource.stage != 'cleaned'))
    FROM experiments AS e";

type RawEntry = (String, String, i64, Option<i64>, Option<String>, bool, u32);

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawEntry> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn hydrate(raw: RawEntry) -> Result<Entry, RegistryError> {
    let (id, plan, created_at, completed_at, conclusion, interrupted, unresolved_resources) = raw;
    let plan: PlanIdentity = decode(&plan)?;
    if !plan.validate() || plan.id().to_string() != id {
        return Err(RegistryError::Corrupt);
    }
    let conclusion: Option<Conclusion> = conclusion.as_deref().map(decode).transpose()?;
    let valid_conclusion = match (&conclusion, plan.selection()) {
        (None, _) => true,
        (
            Some(Conclusion::SourceMutation { mutants, .. }),
            super::Selection::SourceMutation { .. },
        ) => (1..=crate::mutation_plan::MAX_MUTANTS).contains(&mutants.len()),
        (Some(Conclusion::RuntimeFault { .. }), super::Selection::RuntimeFault { .. }) => true,
        _ => false,
    };
    if !valid_conclusion || (interrupted && conclusion.is_some()) {
        return Err(RegistryError::Corrupt);
    }
    Ok(Entry {
        plan,
        created_at,
        completed_at,
        conclusion,
        interrupted,
        unresolved_resources,
    })
}

fn encode(value: &impl Serialize) -> Result<String, RegistryError> {
    let encoded = serde_json::to_string(value).map_err(|_| RegistryError::Corrupt)?;
    if encoded.len() > MAX_DOCUMENT_BYTES {
        return Err(RegistryError::Corrupt);
    }
    Ok(encoded)
}

fn decode<T: DeserializeOwned>(value: &str) -> Result<T, RegistryError> {
    if value.len() > MAX_DOCUMENT_BYTES {
        return Err(RegistryError::Corrupt);
    }
    serde_json::from_str(value).map_err(|_| RegistryError::Corrupt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{experiment::PlanRef, runtime, safety::SnapshotIdentity};

    #[test]
    fn migrates_an_existing_registry_without_altering_ownership() {
        let directory = tempfile::tempdir().unwrap();
        let registry = Registry::open(directory.path()).unwrap();
        let reserved = registry.reserve().unwrap();
        registry
            .db()
            .unwrap()
            .execute_batch(
                "DROP TABLE experiment_resources; DROP TABLE experiments; PRAGMA user_version=2;",
            )
            .unwrap();
        drop(registry);

        let registry = Registry::open(directory.path()).unwrap();
        assert_eq!(registry.get(reserved.id).unwrap(), reserved);
        assert!(registry.experiment_history(0, 50).unwrap().is_empty());
    }

    #[test]
    fn rolls_back_invalid_intent_and_retains_interrupted_history_until_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let registry = Registry::open(directory.path()).unwrap();
        let records = registry.reserve_batch(2).unwrap();
        let resources = [records[0].id, records[1].id];
        let snapshot = |index: usize| SnapshotIdentity {
            id: records[index].snapshot,
            digest: "a".repeat(64),
        };
        let plan = runtime::RuntimePlan::new(
            runtime::Fixture::Defensive,
            runtime::Fault::Latency,
            snapshot(0),
            snapshot(1),
        );
        let identity = PlanRef::RuntimeFault(&plan).identity().unwrap();
        let id = identity.id();
        assert!(
            registry
                .begin_experiment(&identity, &[resources[0], ResourceId::new()])
                .is_err()
        );
        assert!(registry.experiment_detail(id).unwrap().is_none());
        registry.begin_experiment(&identity, &resources).unwrap();
        assert!(registry.begin_experiment(&identity, &resources).is_err());
        drop(registry);

        let registry = Registry::open(directory.path()).unwrap();
        let entry = registry.experiment_detail(id).unwrap().unwrap();
        assert!(entry.interrupted);
        assert!(entry.conclusion.is_none());
        assert_eq!(entry.unresolved_resources, 2);
        assert!(!registry.delete_experiment_history(id).unwrap());
        assert_eq!(registry.experiment_history(0, 50).unwrap().len(), 1);
        assert!(registry.experiment_history(1, 50).unwrap().is_empty());
        for resource in resources {
            registry.cleanup_prepared(resource).unwrap();
        }
        assert_eq!(
            registry
                .experiment_detail(id)
                .unwrap()
                .unwrap()
                .unresolved_resources,
            0
        );
        assert!(registry.delete_experiment_history(id).unwrap());
        assert_eq!(registry.get(resources[0]).unwrap().stage, Stage::Cleaned);
    }
}
