use std::sync::{Arc, atomic::Ordering};

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    mutation::Mutation,
    mutation_plan::{Fixture, MAX_MUTANTS, Plan},
    mutation_results::Report,
    mutation_run::{MutationAuthorizations, Progress},
    safety::{AuthorizationState, ResourceId},
};
use serde::{Deserialize, Serialize};
use tauri::{State, WebviewWindow, async_runtime};
use tokio::sync::watch;

use super::{Active, ActiveKind, BUSY, IsolationState, PlanRequest, STALE, confirm_plan};

#[derive(Default)]
pub(super) struct MutationLab {
    pub(super) prepared: Option<Plan>,
    results: Option<Report>,
    approvals: MutationAuthorizations,
    progress: Option<watch::Receiver<Progress>>,
}

impl MutationLab {
    fn current(&self, id: ResourceId) -> Result<&Plan, String> {
        self.prepared
            .as_ref()
            .filter(|plan| plan.id() == id)
            .ok_or_else(|| STALE.into())
    }

    fn view(&self, recovery_pending: bool) -> Result<MutationView, String> {
        let authorization = self
            .prepared
            .as_ref()
            .map(|plan| self.approvals.state(plan.id()))
            .transpose()
            .map_err(|error| error.to_string())?
            .unwrap_or(AuthorizationState::Required);
        Ok(MutationView {
            plan: self.prepared.clone(),
            authorization,
            progress: self.progress.as_ref().map(|receiver| *receiver.borrow()),
            result: self.results.clone(),
            recovery_pending,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationView {
    plan: Option<Plan>,
    authorization: AuthorizationState,
    progress: Option<Progress>,
    result: Option<Report>,
    recovery_pending: bool,
}

#[derive(Serialize)]
pub struct FixtureOption {
    fixture: Fixture,
    candidates: Vec<Mutation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    fixture: Fixture,
    selected: Vec<String>,
}

impl PrepareRequest {
    fn validate(&self) -> Result<(), String> {
        if self.selected.len() > MAX_MUTANTS
            || self.selected.iter().any(|id| {
                id.len() != 64
                    || !id
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        {
            return Err("Select mutations from the supported fixture.".into());
        }
        Ok(())
    }
}

#[tauri::command]
pub fn list_mutation_fixtures() -> Result<Vec<FixtureOption>, String> {
    Fixture::ALL
        .into_iter()
        .map(|fixture| {
            Ok(FixtureOption {
                fixture,
                candidates: fixture.candidates().map_err(|error| error.to_string())?,
            })
        })
        .collect()
}

#[tauri::command]
pub async fn mutation_status(state: State<'_, IsolationState>) -> Result<MutationView, String> {
    let lab = state.inner.lock().await;
    lab.mutations.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn prepare_mutation(
    request: PrepareRequest,
    state: State<'_, IsolationState>,
) -> Result<MutationView, String> {
    request.validate()?;
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire)
        || lab.active.is_some()
        || lab.prepared.is_some()
        || lab.runtime.prepared.is_some()
    {
        return Err(BUSY.into());
    }
    if lab.recovery_pending {
        return Err("Recover isolation resources before preparing a new plan.".into());
    }
    let registry = lab
        .registry
        .clone()
        .ok_or("Check Docker and recover resources in the Safety Lab first.")?;
    let provider = Docker::open(&registry).map_err(|error| error.to_string())?;
    provider
        .mutation_runtime(request.fixture)
        .await
        .map_err(|error| error.to_string())?;
    let previous = lab.mutations.prepared.take();
    let result = async_runtime::spawn_blocking(move || {
        if let Some(previous) = previous {
            Coordinator::discard_prepared(&registry, previous.id(), || {
                previous.discard(&registry)
            })?;
        }
        Coordinator::prepare_mutation(&registry, request.fixture, &request.selected)
    })
    .await;
    match result {
        Ok(Ok(plan)) => {
            lab.mutations.prepared = Some(plan);
            lab.mutations.results = None;
        }
        Ok(Err(error)) => {
            lab.recovery_pending = lab
                .registry
                .as_ref()
                .is_none_or(|registry| registry.pending().map_or(true, |p| !p.is_empty()));
            return Err(error.to_string());
        }
        Err(_) => {
            lab.recovery_pending = true;
            return Err("Mutation preparation was interrupted.".into());
        }
    }
    lab.mutations.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn discard_mutation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<MutationView, String> {
    let mut lab = state.inner.lock().await;
    if lab.active.is_some() || state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(request.id)?.clone();
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    lab.mutations.prepared = None;
    let result = async_runtime::spawn_blocking(move || {
        Coordinator::discard_prepared(&registry, plan.id(), || plan.discard(&registry))
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        lab.recovery_pending = true;
        return Err("Prepared mutation resources require recovery.".into());
    }
    lab.mutations.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn authorize_mutation(
    request: PlanRequest,
    window: WebviewWindow,
    state: State<'_, IsolationState>,
) -> Result<MutationView, String> {
    let mut lab = state.inner.try_lock().map_err(|_| BUSY)?;
    if lab.active.is_some() || lab.recovery_pending || state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(request.id)?;
    let preview = plan.confirmation_text();
    let accepted = confirm_plan(window, "Authorize HAVOC mutation experiment", preview).await?;
    if state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    if accepted {
        lab.mutations
            .approvals
            .record_native_approval(plan)
            .map_err(|error| error.to_string())?;
        lab.registry
            .as_ref()
            .ok_or("Local isolation storage is unavailable.")?
            .record_experiment_approval(plan.id())
            .map_err(|error| error.to_string())?;
    } else {
        let registry = lab
            .registry
            .clone()
            .ok_or("Local isolation storage is unavailable.")?;
        let plan = lab.mutations.prepared.take().ok_or(STALE)?;
        if let Err(error) =
            Coordinator::reject_prepared(&registry, plan.id(), || plan.discard(&registry))
        {
            lab.recovery_pending = true;
            return Err(error.to_string());
        }
    }
    lab.mutations.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn start_mutation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
    host: State<'_, crate::lab::LabState>,
) -> Result<MutationView, String> {
    let mut lab = state.inner.lock().await;
    if lab.active.is_some() || lab.recovery_pending || state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    if host.has_active().map_err(|_| BUSY)? {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(request.id)?;
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let provider = Docker::open(&registry).map_err(|error| error.to_string())?;
    let run = lab
        .experiments
        .admit_mutation(&lab.mutations.approvals, plan)
        .map_err(|error| error.to_string())?;
    let (cancel, requests) = watch::channel(false);
    let (complete, done) = watch::channel(false);
    let (progress, reading) = watch::channel(Progress {
        total: plan.mutant_count(),
        ..Progress::default()
    });
    lab.active = Some(Active {
        plan: request.id,
        kind: ActiveKind::Mutation,
        cancel,
        done,
    });
    lab.mutations.progress = Some(reading);
    let inner = Arc::clone(&state.inner);
    async_runtime::spawn(async move {
        let report = run.execute(&provider, &registry, requests, progress).await;
        let mut lab = inner.lock().await;
        lab.recovery_pending = !matches!(&report, Ok(report) if report.cleanup_verified);
        lab.mutations.results = report.ok();
        lab.mutations.prepared = None;
        lab.mutations.progress = None;
        lab.active = None;
        complete.send_replace(true);
    });
    lab.mutations.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn cancel_mutation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<MutationView, String> {
    let lab = state.inner.lock().await;
    let active = lab
        .active
        .as_ref()
        .filter(|active| active.kind == ActiveKind::Mutation && active.plan == request.id)
        .ok_or(STALE)?;
    active.cancel.send_replace(true);
    lab.mutations.view(lab.recovery_pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_selection_and_arbitrary_fields() {
        assert!(
            serde_json::from_str::<PrepareRequest>(
                r#"{"fixture":"python","selected":[],"path":"C:/project"}"#
            )
            .is_err()
        );
        let invalid: PrepareRequest =
            serde_json::from_str(r#"{"fixture":"python","selected":["not-an-id"]}"#).unwrap();
        assert!(invalid.validate().is_err());
        let fixture: PrepareRequest =
            serde_json::from_str(r#"{"fixture":"typeScript","selected":[]}"#).unwrap();
        assert!(fixture.validate().is_ok());
        assert!(MutationLab::default().current(ResourceId::new()).is_err());
    }
}
