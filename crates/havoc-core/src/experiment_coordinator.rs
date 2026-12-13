use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use thiserror::Error;
use tokio::sync::watch;

use crate::{
    isolation::{Docker, IsolationError},
    mutation_plan, mutation_results, mutation_run,
    registry::Registry,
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
    ) -> mutation_results::Report {
        let result = mutation_run::execute(docker, registry, self.permit, cancel, progress).await;
        mutation_results::Report::from_evidence(result)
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
        runtime::execute(docker, registry, plan, self.permit, cancel, progress)
            .await
            .map(runtime_results::Report::classify)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_is_exclusive_until_released() {
        let coordinator = Coordinator::default();
        let active = coordinator.reserve().unwrap();
        assert!(matches!(coordinator.reserve(), Err(AdmissionError::Busy)));
        drop(active);
        assert!(coordinator.reserve().is_ok());
    }

    #[test]
    fn approved_families_conflict_and_consumed_approval_cannot_be_replayed() {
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
