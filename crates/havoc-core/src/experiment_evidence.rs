//! Structured observations recorded at stage boundaries before the next workload starts.
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    experiment::{Completeness, history::Entry, lifecycle::Lifecycle},
    mutation_plan::SourceDiff,
    mutation_results,
    registry::{Registry, RegistryError},
    runtime::{Fault, Schedule},
    runtime_results,
    safety::ResourceId,
};

pub(crate) const MIGRATE: &str = "
BEGIN IMMEDIATE;
CREATE TABLE experiment_observations (
    experiment_id TEXT NOT NULL,
    stage INTEGER NOT NULL CHECK(stage BETWEEN 0 AND 6),
    recorded_at INTEGER NOT NULL,
    evidence TEXT NOT NULL CHECK(length(CAST(evidence AS BLOB)) <= 16384),
    PRIMARY KEY(experiment_id, stage)
) STRICT;
PRAGMA user_version=5;
COMMIT;";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "family",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum StageEvidence {
    SourceMutation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unittest: Option<crate::unittest::Evidence>,
        diff: Option<SourceDiff>,
        verdict: mutation_results::Verdict,
        assertion: Option<String>,
        duration_ms: Option<u64>,
        exit_code: Option<i32>,
        cleanup_verified: Option<bool>,
        completeness: Completeness,
    },
    RuntimeFault {
        approved_fault: Option<ApprovedFault>,
        observation: runtime_results::Stage,
        restoration: runtime_results::Recovery,
        completeness: Completeness,
    },
}

impl StageEvidence {
    pub(crate) fn mutation(
        diff: Option<SourceDiff>,
        observation: mutation_results::Observation,
    ) -> Self {
        use mutation_results::Verdict::*;
        let completeness = match observation.verdict {
            Passed | TestFailed | Killed | Survived => Completeness::Complete,
            NotRun => Completeness::Missing,
            _ => Completeness::Partial,
        };
        Self::SourceMutation {
            unittest: None,
            diff,
            verdict: observation.verdict,
            assertion: observation.evidence.map(str::to_owned),
            duration_ms: observation.duration_ms,
            exit_code: observation.exit_code,
            cleanup_verified: observation.cleanup_verified,
            completeness,
        }
    }

    pub(crate) fn mutation_stage(
        diff: Option<SourceDiff>,
        imported: Option<crate::unittest::Adapter>,
        wheels: Option<&crate::compatibility::WheelBinding>,
        step: &crate::mutation_run::Step,
        baseline: Option<&crate::mutation_run::Step>,
    ) -> Self {
        let mut evidence = Self::mutation(
            diff,
            mutation_results::classify_workload(step, baseline, imported, wheels),
        );
        if let Some(adapter) = imported
            && let crate::mutation_run::Step::Executed { result, .. } = step
            && let Self::SourceMutation { unittest, .. } = &mut evidence
        {
            *unittest = crate::unittest::bound(adapter, result, wheels);
        }
        evidence
    }

    pub(crate) fn runtime(schedule: Option<Schedule>, observation: runtime_results::Stage) -> Self {
        let restoration = if schedule.is_some() {
            observation.recovery()
        } else {
            runtime_results::Recovery::Unverified
        };
        let completeness = if (observation.timeline.is_some() || observation.http.is_some())
            && observation.verdict != runtime_results::Verdict::Inconclusive
        {
            Completeness::Complete
        } else if observation.verdict == runtime_results::Verdict::NotRun {
            Completeness::Missing
        } else {
            Completeness::Partial
        };
        Self::RuntimeFault {
            approved_fault: schedule.map(ApprovedFault::from),
            observation,
            restoration,
            completeness,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovedFault {
    pub(crate) fault: Fault,
    pub(crate) requests: Vec<u8>,
    pub(crate) delay_ms: u16,
    pub(crate) restore_service: bool,
}

impl From<Schedule> for ApprovedFault {
    fn from(value: Schedule) -> Self {
        Self {
            fault: value.fault,
            requests: value.requests.to_vec(),
            delay_ms: value.delay_ms,
            restore_service: value.restore_service,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    evidence_id: String,
    pub(crate) stage: u8,
    recorded_at: i64,
    pub(crate) evidence: StageEvidence,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    pub(crate) sequence: u8,
    observed_at: i64,
    pub(crate) lifecycle: Lifecycle,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    #[serde(flatten)]
    pub(crate) entry: Entry,
    pub(crate) observations: Vec<Observation>,
    pub(crate) transitions: Vec<Transition>,
}

impl Registry {
    pub(crate) fn record_stage(
        &self,
        id: ResourceId,
        stage: usize,
        evidence: &StageEvidence,
    ) -> Result<(), RegistryError> {
        let payload = serde_json::to_string(evidence).map_err(|_| RegistryError::Corrupt)?;
        if payload.len() > 16 * 1024 || stage > crate::mutation_plan::MAX_MUTANTS {
            return Err(RegistryError::Corrupt);
        }
        if self.db()?.execute(
            "INSERT INTO experiment_observations
             SELECT id, ?2, unixepoch(), ?3 FROM experiments WHERE id=?1 AND completed_at IS NULL",
            params![
                id.to_string(),
                u8::try_from(stage).map_err(|_| RegistryError::Corrupt)?,
                payload
            ],
        )? != 1
        {
            return Err(RegistryError::Transition);
        }
        Ok(())
    }

    pub fn experiment_evidence(&self, id: ResourceId) -> Result<Option<Detail>, RegistryError> {
        self.scoped_evidence(id, None)
    }

    /// Check project membership before loading any observations or transitions.
    pub fn project_evidence(
        &self,
        id: ResourceId,
        project: &str,
    ) -> Result<Option<Detail>, RegistryError> {
        self.scoped_evidence(id, Some(project))
    }

    fn scoped_evidence(
        &self,
        id: ResourceId,
        project: Option<&str>,
    ) -> Result<Option<Detail>, RegistryError> {
        let Some(entry) = self
            .experiment_detail(id)?
            .filter(|entry| project.is_none() || entry.project_id.as_deref() == project)
        else {
            return Ok(None);
        };
        let db = self.db()?;
        let key = id.to_string();
        let mut query = db.prepare(
            "SELECT stage, recorded_at, evidence FROM experiment_observations
             WHERE experiment_id=?1 ORDER BY stage LIMIT 8",
        )?;
        let observations = query
            .query_map([&key], |row| {
                Ok((row.get::<_, u8>(0)?, row.get(1)?, row.get::<_, String>(2)?))
            })?
            .map(|row| {
                let (stage, recorded_at, raw) = row?;
                Ok(Observation {
                    evidence_id: format!("{id}:{stage}"),
                    stage,
                    recorded_at,
                    evidence: serde_json::from_str(&raw).map_err(|_| RegistryError::Corrupt)?,
                })
            })
            .collect::<Result<Vec<_>, RegistryError>>()?;
        let mut query = db.prepare(
            "SELECT sequence, observed_at, lifecycle FROM experiment_lifecycle
             WHERE experiment_id=?1 ORDER BY sequence LIMIT 18",
        )?;
        let transitions = query
            .query_map([&key], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
            })?
            .map(|row| {
                let (sequence, observed_at, raw) = row?;
                Ok(Transition {
                    sequence,
                    observed_at,
                    lifecycle: serde_json::from_str(&raw).map_err(|_| RegistryError::Corrupt)?,
                })
            })
            .collect::<Result<Vec<_>, RegistryError>>()?;
        if observations.len() > crate::mutation_plan::MAX_MUTANTS + 1 || transitions.len() > 17 {
            return Err(RegistryError::Corrupt);
        }
        Ok(Some(Detail {
            entry,
            observations,
            transitions,
        }))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{
        experiment::{PlanRef, coordinator::Coordinator},
        isolation::{FixtureResult, Outcome},
        mutation_plan::Fixture,
        mutation_run::Step,
    };

    #[test]
    fn preserves_partial_evidence_after_restart_without_persisting_raw_output() {
        let directory = tempfile::tempdir().unwrap();
        let registry = Registry::open(directory.path()).unwrap();
        let plan = Coordinator::prepare_mutation(&registry, Fixture::Python, &[]).unwrap();
        let identity = PlanRef::SourceMutation(&plan).identity().unwrap();
        let resources: Vec<_> = std::iter::once(plan.baseline_record)
            .chain(plan.mutants.iter().map(|mutant| mutant.record))
            .collect();
        registry.begin_experiment(&identity, &resources).unwrap();
        let step = Step::Executed {
            result: FixtureResult {
                outcome: Outcome::Passed,
                exit_code: Some(0),
                stdout: "unguarded-project-output".into(),
                stderr: String::new(),
                truncated: false,
                cleanup_verified: true,
                error: None,
            },
            duration_ms: 1,
        };
        let evidence = StageEvidence::mutation(None, mutation_results::classify(&step, true));
        registry.record_stage(plan.id(), 0, &evidence).unwrap();
        assert!(registry.record_stage(plan.id(), 0, &evidence).is_err());
        let oversized = StageEvidence::SourceMutation {
            unittest: None,
            diff: None,
            verdict: mutation_results::Verdict::Inconclusive,
            assertion: Some("x".repeat(17_000)),
            duration_ms: None,
            exit_code: None,
            cleanup_verified: None,
            completeness: Completeness::Partial,
        };
        assert_eq!(
            registry.record_stage(plan.id(), 1, &oversized),
            Err(RegistryError::Corrupt)
        );
        drop(registry);
        let registry = Registry::open(directory.path()).unwrap();
        let detail =
            serde_json::to_value(registry.experiment_evidence(plan.id()).unwrap().unwrap())
                .unwrap();
        assert_eq!(detail["interrupted"], true);
        assert_eq!(
            detail["observations"][0]["evidence"]["completeness"],
            "partial"
        );
        assert!(!detail.to_string().contains("unguarded-project-output"));
        assert_eq!(
            detail["observations"][0]["evidenceId"],
            format!("{}:0", plan.id())
        );
    }
}
