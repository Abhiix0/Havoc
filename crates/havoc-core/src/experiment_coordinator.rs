use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use serde::Serialize;
use thiserror::Error;
use tokio::sync::watch;

use super::{
    PlanRef,
    history::Conclusion,
    lifecycle::{Event, Outcome, State},
};
use crate::{
    isolation::{Docker, IsolationError},
    mutation_plan, mutation_results, mutation_run,
    registry::{Registry, RegistryError, Stage},
    runtime, runtime_results,
    safety::{Rejection, ResourceId},
};

#[derive(Default)]
pub struct Coordinator {
    active: Arc<AtomicBool>,
}

#[derive(Debug, Error)]
pub enum AdmissionError {
    #[error("Another experiment is already active.")]
    Busy,
    #[error(transparent)]
    Rejected(#[from] Rejection),
    #[error(transparent)]
    Registry(#[from] RegistryError),
}

struct Reservation(Arc<AtomicBool>);

impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct MutationRun {
    permit: mutation_run::AuthorizedMutation,
    _reservation: Reservation,
}

pub struct RuntimeRun {
    permit: runtime::AuthorizedRuntime,
    _reservation: Reservation,
}

fn prepare_intent(registry: &Registry) -> Result<ResourceId, RegistryError> {
    let id = ResourceId::new();
    registry.advance_experiment(id, Event::Prepare, Instant::now())?;
    Ok(id)
}

fn complete_preparation(
    registry: &Registry,
    id: ResourceId,
    prepared: bool,
) -> Result<(), RegistryError> {
    if prepared {
        registry.advance_experiment(id, Event::Prepared, Instant::now())
    } else {
        registry.stop_experiment(id, Outcome::Failed)?;
        registry.record_experiment_cleanup(id, registry.pending()?.is_empty())
    }
}

pub(crate) struct ExecutionLifecycle<'a> {
    pub registry: &'a Registry,
    pub id: ResourceId,
}

impl ExecutionLifecycle<'_> {
    pub fn transition(&self, event: Event, deadline: Instant) -> Result<(), RegistryError> {
        self.registry.advance_experiment(self.id, event, deadline)
    }

    fn authorize_consumed(&self) -> Result<(), RegistryError> {
        match self.registry.experiment_state(self.id)? {
            State::AwaitingAuthorization => self.registry.record_experiment_approval(self.id),
            State::Authorized => Ok(()),
            _ => Err(RegistryError::Transition),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryBlocker {
    pub experiment: Option<ResourceId>,
    pub resource: ResourceId,
    pub last_known_stage: Stage,
    pub reason: String,
    pub action: &'static str,
    pub blocks_new_experiments: bool,
}

impl Coordinator {
    pub fn prepare_imported_mutation<'a>(
        registry: &Registry,
        project: &crate::project::ProjectRoot,
        discovery: impl Into<crate::compatibility::Runner<'a>>,
        selected: &[String],
    ) -> Result<mutation_plan::Plan, mutation_plan::PlanError> {
        Self::prepare_imported_mutation_tracked(
            registry,
            project,
            discovery,
            selected,
            crate::source::Scope::Project,
            ResourceId::new(),
            None,
        )
    }

    pub fn prepare_imported_mutation_tracked<'a>(
        registry: &Registry,
        project: &crate::project::ProjectRoot,
        discovery: impl Into<crate::compatibility::Runner<'a>>,
        selected: &[String],
        source_scope: crate::source::Scope,
        id: ResourceId,
        control: Option<&crate::snapshot::Preparation>,
    ) -> Result<mutation_plan::Plan, mutation_plan::PlanError> {
        registry.advance_experiment(id, Event::Prepare, Instant::now())?;
        let plan = mutation_plan::Plan::prepare_imported(
            registry,
            project,
            discovery,
            selected,
            source_scope,
            id,
            control,
        );
        match &plan {
            Err(mutation_plan::PlanError::Snapshot(
                error @ (crate::snapshot::SnapshotError::Cancelled
                | crate::snapshot::SnapshotError::Deadline),
            )) => {
                let outcome = if *error == crate::snapshot::SnapshotError::Cancelled {
                    Outcome::Cancelled
                } else {
                    Outcome::TimedOut
                };
                registry.stop_experiment(id, outcome)?;
                registry.record_experiment_cleanup(id, registry.pending()?.is_empty())?;
            }
            _ => complete_preparation(registry, id, plan.is_ok())?,
        }
        plan
    }

    pub fn prepare_mutation(
        registry: &Registry,
        fixture: mutation_plan::Fixture,
        selected: &[String],
    ) -> Result<mutation_plan::Plan, mutation_plan::PlanError> {
        let id = prepare_intent(registry)?;
        let plan = mutation_plan::Plan::prepare_with_id(registry, fixture, selected, id);
        complete_preparation(registry, id, plan.is_ok())?;
        plan
    }

    pub fn prepare_application(
        registry: &Registry,
        project: &crate::project::ProjectRoot,
        config: runtime::Configuration,
        fault: runtime::Fault,
        runner: Option<crate::compatibility::Runner<'_>>,
        control: Option<&crate::snapshot::Preparation>,
    ) -> Result<runtime::PreparedRuntime, runtime::RuntimeError> {
        Self::prepare_application_tracked(
            registry,
            project,
            config,
            fault,
            runner,
            control,
            ResourceId::new(),
        )
    }
    pub fn prepare_application_tracked(
        registry: &Registry,
        project: &crate::project::ProjectRoot,
        config: runtime::Configuration,
        fault: runtime::Fault,
        runner: Option<crate::compatibility::Runner<'_>>,
        control: Option<&crate::snapshot::Preparation>,
        id: ResourceId,
    ) -> Result<runtime::PreparedRuntime, runtime::RuntimeError> {
        registry.advance_experiment(id, Event::Prepare, Instant::now())?;
        let plan =
            runtime::prepare_application(registry, id, project, config, fault, runner, control);
        complete_preparation(registry, id, plan.is_ok())?;
        plan
    }
    pub fn prepare_runtime(
        registry: &Registry,
        fixture: runtime::Fixture,
        fault: runtime::Fault,
    ) -> Result<runtime::PreparedRuntime, runtime::RuntimeError> {
        let id = prepare_intent(registry)?;
        let plan = runtime::PreparedRuntime::prepare_with_id(registry, fixture, fault, id);
        complete_preparation(registry, id, plan.is_ok())?;
        plan
    }

    pub fn discard_prepared<E: From<RegistryError>>(
        registry: &Registry,
        id: ResourceId,
        discard: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        Self::close_prepared(registry, id, Outcome::Cancelled, discard)
    }

    pub fn reject_prepared<E: From<RegistryError>>(
        registry: &Registry,
        id: ResourceId,
        discard: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        Self::close_prepared(registry, id, Outcome::Rejected, discard)
    }

    fn close_prepared<E: From<RegistryError>>(
        registry: &Registry,
        id: ResourceId,
        outcome: Outcome,
        discard: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        registry.stop_experiment(id, outcome)?;
        let result = discard();
        registry.record_experiment_cleanup(id, result.is_ok())?;
        result
    }

    /// Call after discarding any prepared plans. History provides a reference
    /// for the UI; only the ownership registry and Docker can authorize cleanup.
    pub async fn reconcile(
        &self,
        registry: &Registry,
    ) -> Result<Vec<RecoveryBlocker>, AdmissionError> {
        let _reservation = self.reserve()?;
        let mut provider = None;
        let mut blocked = Vec::new();
        for record in registry.pending()? {
            let result = if record.runtime_intent {
                match provider.get_or_insert_with(|| Docker::open(registry)) {
                    Ok(docker) => docker
                        .recover(registry, record.id)
                        .await
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                }
            } else {
                registry
                    .cleanup_prepared(record.id)
                    .map_err(|error| error.to_string())
            };
            if let Err(reason) = result {
                blocked.push(RecoveryBlocker {
                experiment: registry.experiment_for_resource(record.id)?,
                resource: record.id,
                last_known_stage: registry.get(record.id)?.stage,
                reason,
                action: "Retry safe recovery. If creation stays unresolved, investigate the resource identity with the Docker engine owner.",
                blocks_new_experiments: true,
            });
            } else {
                registry.reconcile_lifecycle(record.id)?;
            }
        }
        Ok(blocked)
    }
}

impl Coordinator {
    fn reserve(&self) -> Result<Reservation, AdmissionError> {
        self.active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| AdmissionError::Busy)?;
        Ok(Reservation(Arc::clone(&self.active)))
    }

    pub fn admit_mutation(
        &self,
        approvals: &mutation_run::MutationAuthorizations,
        plan: &mutation_plan::Plan,
    ) -> Result<MutationRun, AdmissionError> {
        let reservation = self.reserve()?;
        Ok(MutationRun {
            permit: approvals.consume(plan)?,
            _reservation: reservation,
        })
    }

    pub fn admit_runtime(
        &self,
        approvals: &runtime::RuntimeAuthorizations,
        plan: &runtime::PreparedRuntime,
    ) -> Result<RuntimeRun, AdmissionError> {
        let reservation = self.reserve()?;
        Ok(RuntimeRun {
            permit: approvals.consume(plan.plan())?,
            _reservation: reservation,
        })
    }
}

impl MutationRun {
    pub fn id(&self) -> ResourceId {
        self.permit.plan().id()
    }

    pub async fn execute(
        self,
        docker: &Docker,
        registry: &Registry,
        cancel: watch::Receiver<bool>,
        progress: watch::Sender<mutation_run::Progress>,
    ) -> Result<mutation_results::Report, RegistryError> {
        let plan = self.permit.plan();
        let identity = PlanRef::SourceMutation(plan)
            .identity()
            .map_err(|_| RegistryError::Corrupt)?;
        let resources: Vec<_> = std::iter::once(plan.baseline_record)
            .chain(plan.mutants.iter().map(|mutant| mutant.record))
            .collect();
        registry.begin_scoped_experiment(&identity, &resources, plan.project_id.as_deref())?;
        let lifecycle = ExecutionLifecycle {
            registry,
            id: identity.id(),
        };
        lifecycle.authorize_consumed()?;
        let result = mutation_run::execute_tracked(
            docker,
            registry,
            self.permit,
            cancel,
            progress,
            Some(lifecycle),
        )
        .await;
        if registry.experiment_state(identity.id())? != State::Terminal {
            return Err(RegistryError::Transition);
        }
        let report = mutation_results::Report::from_evidence(result);
        registry.finish_experiment(
            identity.id(),
            &Conclusion::SourceMutation {
                baseline: report.baseline.verdict,
                mutants: report
                    .mutants
                    .iter()
                    .map(|mutant| mutant.observation.verdict)
                    .collect(),
            },
        )?;
        Ok(report)
    }
}

impl RuntimeRun {
    pub fn id(&self) -> ResourceId {
        self.permit.plan().id()
    }

    pub async fn execute(
        self,
        docker: &Docker,
        registry: &Registry,
        plan: runtime::PreparedRuntime,
        cancel: watch::Receiver<bool>,
        progress: watch::Sender<runtime::RuntimeProgress>,
    ) -> Result<runtime_results::Report, IsolationError> {
        if plan.plan() != self.permit.plan() {
            return Err(Rejection::PlanChanged.into());
        }
        let identity = PlanRef::RuntimeFault(plan.plan())
            .identity()
            .map_err(|_| RegistryError::Corrupt)?;
        if let Some(app) = plan.plan().application() {
            registry.begin_scoped_experiment(
                &identity,
                &plan.resource_ids(),
                Some(&app.config.project_id),
            )?;
        } else {
            registry.begin_experiment(&identity, &plan.resource_ids())?;
        }
        let lifecycle = ExecutionLifecycle {
            registry,
            id: identity.id(),
        };
        lifecycle.authorize_consumed()?;
        let result = runtime::execution::execute_tracked(
            docker,
            registry,
            plan,
            self.permit,
            cancel,
            progress,
            Some(lifecycle),
        )
        .await?;
        let report = runtime_results::Report::classify(result);
        registry.finish_experiment(
            identity.id(),
            &Conclusion::RuntimeFault {
                baseline: report.baseline.verdict,
                fault: report.fault.verdict,
                recovery: report.recovery,
                baseline_metrics: report.baseline.metrics,
                fault_metrics: report.fault.metrics,
            },
        )?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn coordinator_preparation_and_discard_record_authoritative_states() {
        let folder = tempfile::tempdir().unwrap();
        let registry = Registry::open(folder.path()).unwrap();
        let plan =
            Coordinator::prepare_mutation(&registry, mutation_plan::Fixture::Python, &[]).unwrap();
        let id = plan.id();
        assert_eq!(
            registry.experiment_state(id).unwrap(),
            State::AwaitingAuthorization
        );
        assert!(
            registry
                .advance_experiment(id, Event::Start, Instant::now())
                .is_err()
        );
        Coordinator::discard_prepared(&registry, id, || plan.discard(&registry)).unwrap();
        assert_eq!(registry.experiment_state(id).unwrap(), State::Terminal);
        assert!(registry.record_experiment_approval(id).is_err());
        assert!(registry.pending().unwrap().is_empty());

        let plan = Coordinator::prepare_runtime(
            &registry,
            runtime::Fixture::Defensive,
            runtime::Fault::Latency,
        )
        .unwrap();
        let id = plan.plan().id();
        Coordinator::reject_prepared(&registry, id, || plan.discard(&registry)).unwrap();
        assert_eq!(registry.experiment_state(id).unwrap(), State::Terminal);
        assert!(registry.record_experiment_approval(id).is_err());
        assert!(registry.pending().unwrap().is_empty());
    }

    #[test]
    fn reservation_is_exclusive_until_released() {
        let coordinator = Coordinator::default();
        let active = coordinator.reserve().unwrap();
        assert!(matches!(coordinator.reserve(), Err(AdmissionError::Busy)));
        drop(active);
        assert!(coordinator.reserve().is_ok());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn approved_families_conflict_and_consumed_approval_cannot_be_replayed() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let mutations = Registry::open(first.path()).unwrap();
        let runtime = Registry::open(second.path()).unwrap();
        let mutation_plan =
            mutation_plan::Plan::prepare(&mutations, mutation_plan::Fixture::Python, &[]).unwrap();
        let runtime_plan = runtime::PreparedRuntime::prepare(
            &runtime,
            runtime::Fixture::Defensive,
            runtime::Fault::Latency,
        )
        .unwrap();
        let mutation_approvals = mutation_run::MutationAuthorizations::default();
        let runtime_approvals = runtime::RuntimeAuthorizations::default();
        let mut imported = mutation_plan.clone();
        imported.scope.kind = crate::safety::ScopeKind::Imported;
        assert_eq!(
            mutation_approvals.record_native_approval(&imported),
            Err(Rejection::ImportedExecution)
        );
        mutation_approvals
            .record_native_approval(&mutation_plan)
            .unwrap();
        runtime_approvals
            .record_native_approval(runtime_plan.plan())
            .unwrap();
        let coordinator = Coordinator::default();
        let run = coordinator
            .admit_mutation(&mutation_approvals, &mutation_plan)
            .unwrap();
        assert!(matches!(
            coordinator.reconcile(&mutations).await,
            Err(AdmissionError::Busy)
        ));
        assert!(matches!(
            coordinator.admit_runtime(&runtime_approvals, &runtime_plan),
            Err(AdmissionError::Busy)
        ));
        drop(run);
        assert!(matches!(
            coordinator.admit_mutation(&mutation_approvals, &mutation_plan),
            Err(AdmissionError::Rejected(Rejection::Replayed))
        ));
        assert!(
            coordinator
                .admit_runtime(&runtime_approvals, &runtime_plan)
                .is_ok()
        );
        mutation_plan.discard(&mutations).unwrap();
        runtime_plan.discard(&runtime).unwrap();
    }
}
