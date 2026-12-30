//! Bounded experiment history stored separately from authoritative ownership rows.
use std::time::Instant;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    experiment::{
        Cleanup, PlanIdentity,
        lifecycle::{Event, Lifecycle, Outcome, State},
    },
    registry::{Registry, RegistryError, Stage},
    safety::ResourceId,
};

const MAX_DOCUMENT_BYTES: usize = 16 * 1024;
const MAX_PAGE: u32 = 50;
const MAX_OFFSET: u32 = 10_000;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryFilter {
    project_id: Option<String>,
    identifier: Option<String>,
    family: Option<Family>,
    workload: Option<Workload>,
    cleanup: Option<CleanupFilter>,
}
impl HistoryFilter {
    pub fn for_project(mut self, project: String) -> Self {
        self.project_id = Some(project);
        self
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Family {
    SourceMutation,
    RuntimeFault,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Workload {
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    Rejected,
    Interrupted,
    Unrecorded,
    Draft,
    Preparing,
    AwaitingAuthorization,
    Authorized,
    RunningBaseline,
    RunningExperiment,
    Cancelling,
    CleaningUp,
    Terminal,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum CleanupFilter {
    Pending,
    Verified,
    RecoveryRequired,
    Unresolved,
    Unrecorded,
}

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

pub(crate) const MIGRATE_LIFECYCLE: &str = "
BEGIN IMMEDIATE;
CREATE TABLE experiment_lifecycle (
    experiment_id TEXT NOT NULL,
    sequence INTEGER NOT NULL,
    observed_at INTEGER NOT NULL,
    lifecycle TEXT NOT NULL CHECK(length(CAST(lifecycle AS BLOB)) <= 512),
    PRIMARY KEY(experiment_id, sequence)
) STRICT;
PRAGMA user_version=4;
COMMIT;";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub project_id: Option<String>,
    pub lifecycle: Option<Lifecycle>,
    pub plan: PlanIdentity,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    pub conclusion: Option<Conclusion>,
    pub interrupted: bool,
    pub unresolved_resources: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub fn record_experiment_approval(&self, id: ResourceId) -> Result<(), RegistryError> {
        self.advance_experiment(id, Event::Authorize, Instant::now())
    }

    pub(crate) fn advance_experiment(
        &self,
        id: ResourceId,
        event: Event,
        deadline: Instant,
    ) -> Result<(), RegistryError> {
        let mut db = self.db()?;
        let transaction = db.transaction()?;
        let id = id.to_string();
        let previous: Option<(i64, String)> = transaction
            .query_row(
                "SELECT sequence, lifecycle FROM experiment_lifecycle WHERE experiment_id=?1
             ORDER BY sequence DESC LIMIT 1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (sequence, mut lifecycle) = match previous {
            Some((sequence, encoded)) if (0..16).contains(&sequence) => {
                (sequence + 1, decode::<Lifecycle>(&encoded)?)
            }
            Some(_) => return Err(RegistryError::Corrupt),
            None => (0, Lifecycle::default()),
        };
        lifecycle
            .transition(event, Instant::now(), deadline)
            .map_err(|_| RegistryError::Transition)?;
        transaction.execute(
            "INSERT INTO experiment_lifecycle VALUES(?1, ?2, unixepoch(), ?3)",
            params![id, sequence, encode(&lifecycle)?],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn experiment_state(&self, id: ResourceId) -> Result<State, RegistryError> {
        self.latest_lifecycle(id).map(|lifecycle| lifecycle.state())
    }

    pub fn latest_lifecycle(&self, id: ResourceId) -> Result<Lifecycle, RegistryError> {
        let encoded: String = self.db()?.query_row(
            "SELECT lifecycle FROM experiment_lifecycle WHERE experiment_id=?1 ORDER BY sequence DESC LIMIT 1",
            [id.to_string()], |row| row.get(0),
        )?;
        decode::<Lifecycle>(&encoded)
    }

    pub(crate) fn reconcile_lifecycle(&self, resource: ResourceId) -> Result<(), RegistryError> {
        let Some(id) = self.experiment_for_resource(resource)? else {
            return Ok(());
        };
        let Some(entry) = self.experiment_detail(id)? else {
            return Ok(());
        };
        if entry.unresolved_resources == 0 {
            let lifecycle = {
                let db = self.db()?;
                let present: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM experiment_lifecycle WHERE experiment_id=?1)",
                    [id.to_string()],
                    |row| row.get(0),
                )?;
                present
            };
            if lifecycle && self.latest_lifecycle(id)?.cleanup() == Cleanup::RecoveryRequired {
                self.advance_experiment(id, Event::Reconciled, Instant::now())?;
            }
        }
        Ok(())
    }

    pub(crate) fn stop_experiment(
        &self,
        id: ResourceId,
        outcome: Outcome,
    ) -> Result<(), RegistryError> {
        let now = Instant::now();
        if outcome == Outcome::Cancelled {
            self.advance_experiment(id, Event::Cancel, now)?;
        }
        self.advance_experiment(id, Event::Stop(outcome), now)
    }

    pub(crate) fn record_experiment_cleanup(
        &self,
        id: ResourceId,
        verified: bool,
    ) -> Result<(), RegistryError> {
        let result = if verified {
            Cleanup::Verified
        } else {
            Cleanup::RecoveryRequired
        };
        self.advance_experiment(id, Event::Cleaned(result), Instant::now())
    }

    pub(crate) fn interrupt_lifecycles(&self) -> Result<(), RegistryError> {
        let outstanding = {
            let db = self.db()?;
            let mut query = db.prepare(
                "SELECT experiment_id, lifecycle FROM experiment_lifecycle AS last
                 WHERE sequence=(SELECT max(sequence) FROM experiment_lifecycle WHERE experiment_id=last.experiment_id)
                 AND json_extract(lifecycle, '$.state') != 'terminal'",
            )?;
            let rows = query.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (id, state) in outstanding {
            let id = id.parse().map_err(|_| RegistryError::Corrupt)?;
            if decode::<Lifecycle>(&state)?.state() != State::CleaningUp {
                self.stop_experiment(id, Outcome::Interrupted)?;
            }
            self.record_experiment_cleanup(id, false)?;
        }
        Ok(())
    }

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
        self.begin_scoped_experiment(plan, resources, None)
    }

    pub(crate) fn begin_scoped_experiment(
        &self,
        plan: &PlanIdentity,
        resources: &[ResourceId],
        project_id: Option<&str>,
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
            "INSERT INTO experiments(id, plan, created_at, project_id) VALUES (?1, ?2, unixepoch(), ?3)",
            params![id, encode(plan)?, project_id],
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
        if offset > MAX_OFFSET {
            return Err(RegistryError::Transition);
        }
        let db = self.db()?;
        let mut query = db.prepare(&format!(
            "{SELECT} ORDER BY e.created_at DESC, e.id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = query.query_map([count.min(MAX_PAGE), offset], read_row)?;
        rows.map(|row| hydrate(row?)).collect()
    }

    pub fn filtered_experiment_history(
        &self,
        offset: u32,
        filter: HistoryFilter,
    ) -> Result<Vec<Entry>, RegistryError> {
        if offset > MAX_OFFSET
            || filter
                .project_id
                .as_deref()
                .is_some_and(|id| !crate::safety::valid_digest(id))
            || filter.identifier.as_deref().is_some_and(|id| {
                id.len() > 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            })
        {
            return Err(RegistryError::Transition);
        }
        fn key(value: Option<impl Serialize>) -> Result<Option<String>, RegistryError> {
            value
                .map(|v| match serde_json::to_value(v) {
                    Ok(serde_json::Value::String(s)) => Ok(s),
                    _ => Err(RegistryError::Corrupt),
                })
                .transpose()
        }
        let db = self.db()?;
        let mut query = db.prepare(&format!(
            "WITH history(id, plan, created_at, completed_at, conclusion, interrupted, unresolved, project_id, lifecycle) AS ({SELECT})
             SELECT * FROM history
             WHERE (?1 IS NULL OR project_id = ?1)
               AND (?2 IS NULL OR instr(id, lower(?2)) > 0)
               AND (?3 IS NULL OR json_extract(plan, '$.selection.family') = ?3)
               AND (?4 IS NULL OR CASE WHEN interrupted THEN 'interrupted'
                   ELSE coalesce(json_extract(lifecycle, '$.outcome'), json_extract(lifecycle, '$.state'), 'unrecorded') END = ?4)
               AND (?5 IS NULL OR CASE WHEN unresolved > 0 THEN 'unresolved'
                   ELSE coalesce(json_extract(lifecycle, '$.cleanup'), 'unrecorded') END = ?5)
             ORDER BY created_at DESC, id DESC LIMIT 21 OFFSET ?6"
        ))?;
        let rows = query.query_map(
            params![
                filter.project_id,
                filter.identifier,
                key(filter.family)?,
                key(filter.workload)?,
                key(filter.cleanup)?,
                offset
            ],
            read_row,
        )?;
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
                "DELETE FROM experiment_observations WHERE experiment_id=?1",
                [&id],
            )?;
            transaction.execute(
                "DELETE FROM experiment_lifecycle WHERE experiment_id=?1",
                [&id],
            )?;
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
     WHERE link.experiment_id=e.id AND (resource.stage IS NULL OR resource.stage != 'cleaned')), e.project_id,
    (SELECT lifecycle FROM experiment_lifecycle AS l WHERE l.experiment_id=e.id ORDER BY sequence DESC LIMIT 1)
    FROM experiments AS e";

type RawEntry = (
    String,
    String,
    i64,
    Option<i64>,
    Option<String>,
    bool,
    u32,
    Option<String>,
    Option<String>,
);

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawEntry> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

fn hydrate(raw: RawEntry) -> Result<Entry, RegistryError> {
    let (
        id,
        plan,
        created_at,
        completed_at,
        conclusion,
        interrupted,
        unresolved_resources,
        project_id,
        lifecycle,
    ) = raw;
    if project_id
        .as_ref()
        .is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(RegistryError::Corrupt);
    }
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
        lifecycle: lifecycle.as_deref().map(decode).transpose()?,
        project_id,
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

#[cfg(all(test, windows))]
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
                "DROP TABLE experiment_observations; DROP TABLE experiment_lifecycle; DROP TABLE experiment_resources;
                 DROP TABLE experiments; DROP TABLE dependency_payloads; PRAGMA user_version=2;",
            )
            .unwrap();
        drop(registry);

        let registry = Registry::open(directory.path()).unwrap();
        assert_eq!(registry.get(reserved.id).unwrap(), reserved);
        assert!(registry.experiment_history(0, 50).unwrap().is_empty());
    }

    #[test]
    fn filters_persisted_history_before_pagination() {
        let directory = tempfile::tempdir().unwrap();
        let registry = Registry::open(directory.path()).unwrap();
        let project = "a".repeat(64);
        let another_project = "c".repeat(64);
        let mut older = None;
        for index in 0..26 {
            let snapshot = || SnapshotIdentity {
                id: ResourceId::new(),
                digest: "b".repeat(64),
            };
            let plan = runtime::RuntimePlan::new(
                runtime::Fixture::Defensive,
                runtime::Fault::Latency,
                snapshot(),
                snapshot(),
            );
            let identity = PlanRef::RuntimeFault(&plan).identity().unwrap();
            let id = identity.id();
            if index == 0 {
                older = Some(id);
            }
            registry.db().unwrap().execute(
                "INSERT INTO experiments (id, plan, created_at, project_id) VALUES (?1, ?2, ?3, ?4)",
                params![id.to_string(), encode(&identity).unwrap(), index, match index {
                    0 => Some(&project),
                    1..=24 => Some(&another_project),
                    _ => None,
                }],
            ).unwrap();
        }
        drop(registry);
        let registry = Registry::open(directory.path()).unwrap();
        let first = registry
            .filtered_experiment_history(0, HistoryFilter::default())
            .unwrap();
        assert_eq!(first.len(), 21);
        assert!(
            first
                .iter()
                .all(|entry| entry.project_id.as_deref() != Some(project.as_str()))
        );
        assert!(first[0].project_id.is_none());
        for denied in [first[0].plan.id(), first[1].plan.id(), ResourceId::new()] {
            assert!(
                registry
                    .project_evidence(denied, &project)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            registry
                .project_evidence(older.unwrap(), &project)
                .unwrap()
                .is_some()
        );
        let scoped = registry
            .filtered_experiment_history(0, HistoryFilter::default().for_project(project.clone()))
            .unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(Some(scoped[0].plan.id()), older);
        let tail = registry
            .filtered_experiment_history(20, HistoryFilter::default())
            .unwrap();
        assert_eq!(tail.len(), 6);
        assert_eq!(first[20].plan.id(), tail[0].plan.id());
        let found = registry
            .filtered_experiment_history(
                0,
                HistoryFilter {
                    project_id: Some(project),
                    family: Some(Family::RuntimeFault),
                    workload: Some(Workload::Interrupted),
                    cleanup: Some(CleanupFilter::Unrecorded),
                    ..HistoryFilter::default()
                },
            )
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(Some(found[0].plan.id()), older);
        let another_page = registry
            .filtered_experiment_history(
                20,
                HistoryFilter {
                    project_id: Some(another_project.clone()),
                    ..HistoryFilter::default()
                },
            )
            .unwrap();
        assert_eq!(another_page.len(), 4);
        assert!(
            another_page
                .iter()
                .all(|entry| entry.project_id.as_deref() == Some(another_project.as_str()))
        );
        assert_eq!(another_page[0].created_at, 4);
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
