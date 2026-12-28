use std::sync::{Arc, atomic::Ordering};

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    runtime::{
        Fault, Fixture, PreparedRuntime, RuntimeAuthorizations, RuntimePlan, RuntimeProgress,
    },
    runtime_results::Report,
    safety::{AuthorizationState, ResourceId},
};
use serde::{Deserialize, Serialize};
use tauri::{State, WebviewWindow, async_runtime};
use tokio::sync::watch;

use super::{Active, ActiveKind, BUSY, IsolationState, PlanRequest, STALE, confirm_plan};
use crate::lab::LabState;

#[derive(Default)]
pub(super) struct RuntimeLab {
    pub(super) prepared: Option<PreparedRuntime>,
    active: Option<RuntimePlan>,
    approvals: RuntimeAuthorizations,
    progress: Option<watch::Receiver<RuntimeProgress>>,
    report: Option<Report>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    plan: Option<RuntimePlan>,
    authorization: AuthorizationState,
    progress: Option<RuntimeProgress>,
    result: Option<Report>,
    recovery_pending: bool,
}

#[derive(Serialize)]
pub struct Options {
    fixtures: [Fixture; 2],
    faults: [Fault; 7],
    schedules: [havoc_core::runtime::Schedule; 7],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    fixture: Fixture,
    fault: Fault,
}

impl RuntimeLab {
    fn current(&self, id: ResourceId) -> Result<&PreparedRuntime, String> {
        self.prepared
            .as_ref()
            .filter(|plan| plan.plan().id() == id)
            .ok_or_else(|| STALE.into())
    }

    fn view(&self, recovery_pending: bool) -> Result<View, String> {
        let plan = self
            .prepared
            .as_ref()
            .map(|p| p.plan().clone())
            .or_else(|| self.active.clone());
        let authorization = plan
            .as_ref()
            .map(|p| self.approvals.state(p.id()))
            .transpose()
            .map_err(|error| error.to_string())?
            .unwrap_or(AuthorizationState::Required);
        Ok(View {
            plan,
            authorization,
            progress: self.progress.as_ref().map(|p| *p.borrow()),
            result: self.report.clone(),
            recovery_pending,
        })
    }
}

#[tauri::command]
pub fn list_runtime_fixtures() -> Options {
    Options {
        fixtures: [Fixture::Defensive, Fixture::Fragile],
        faults: Fault::ALL,
        schedules: Fault::ALL.map(Fault::schedule),
    }
}

#[tauri::command]
pub async fn runtime_status(state: State<'_, IsolationState>) -> Result<View, String> {
    let lab = state.inner.lock().await;
    lab.runtime.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn prepare_runtime(
    request: PrepareRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.prepared.is_some()
        || lab.mutations.prepared.is_some()
        || state.exiting.load(Ordering::Acquire)
    {
        return Err(BUSY.into());
    }
    if lab.recovery_pending {
        return Err("Recover isolation resources in Safety Lab first.".into());
    }
    let registry = lab
        .registry
        .clone()
        .ok_or("Check Docker in Safety Lab before preparing a fixture.")?;
    Docker::open(&registry)
        .map_err(|e| e.to_string())?
        .status()
        .await
        .map_err(|e| e.to_string())?;
    let previous = lab.runtime.prepared.take();
    let prepared = async_runtime::spawn_blocking(move || {
        if let Some(previous) = previous {
            Coordinator::discard_prepared(&registry, previous.plan().id(), || {
                previous.discard(&registry)
            })?;
        }
        Coordinator::prepare_runtime(&registry, request.fixture, request.fault)
    })
    .await;
    match prepared {
        Ok(Ok(plan)) => {
            lab.runtime.prepared = Some(plan);
            lab.runtime.report = None;
        }
        Ok(Err(error)) => {
            lab.recovery_pending = lab
                .registry
                .as_ref()
                .is_none_or(|r| r.pending().map_or(true, |p| !p.is_empty()));
            return Err(error.to_string());
        }
        Err(_) => {
            lab.recovery_pending = true;
            return Err("Runtime preparation was interrupted.".into());
        }
    }
    lab.runtime.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn discard_runtime(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if lab.dependencies.pending() || lab.active.is_some() || state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    lab.runtime.current(request.id)?;
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let plan = lab.runtime.prepared.take().ok_or(STALE)?;
    if !matches!(
        async_runtime::spawn_blocking(move || {
            Coordinator::discard_prepared(&registry, plan.plan().id(), || plan.discard(&registry))
        })
        .await,
        Ok(Ok(()))
    ) {
        lab.recovery_pending = true;
        return Err("Runtime resources require recovery.".into());
    }
    lab.runtime.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn authorize_runtime(
    request: PlanRequest,
    window: WebviewWindow,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let mut lab = state.inner.try_lock().map_err(|_| BUSY)?;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.recovery_pending
        || state.exiting.load(Ordering::Acquire)
    {
        return Err(BUSY.into());
    }
    let plan = lab.runtime.current(request.id)?.plan();
    let message = plan
        .confirmation_text()
        .map_err(|_| "Could not prepare native authorization.")?;
    let accepted = confirm_plan(window, "Authorize HAVOC runtime experiment", message).await?;
    if state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    if accepted {
        lab.runtime
            .approvals
            .record_native_approval(plan)
            .map_err(|e| e.to_string())?;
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
        let plan = lab.runtime.prepared.take().ok_or(STALE)?;
        if let Err(error) =
            Coordinator::reject_prepared(&registry, plan.plan().id(), || plan.discard(&registry))
        {
            lab.recovery_pending = true;
            return Err(error.to_string());
        }
    }
    lab.runtime.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn start_runtime(
    request: PlanRequest,
    state: State<'_, IsolationState>,
    host: State<'_, LabState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.recovery_pending
        || state.exiting.load(Ordering::Acquire)
        || host.has_active().map_err(|_| BUSY)?
    {
        return Err(BUSY.into());
    }
    let prepared = lab.runtime.current(request.id)?;
    let plan = prepared.plan();
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
    let run = lab
        .experiments
        .admit_runtime(&lab.runtime.approvals, prepared)
        .map_err(|e| e.to_string())?;
    lab.runtime.active = Some(plan.clone());
    let prepared = lab.runtime.prepared.take().ok_or(STALE)?;
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    let (progress, reading) = watch::channel(RuntimeProgress::Baseline);
    lab.runtime.progress = Some(reading);
    lab.active = Some(Active {
        kind: ActiveKind::Runtime,
        plan: request.id,
        cancel,
        done,
    });
    let inner = Arc::clone(&state.inner);
    async_runtime::spawn(async move {
        let report = run
            .execute(&docker, &registry, prepared, requests, progress)
            .await
            .ok();
        let mut lab = inner.lock().await;
        lab.recovery_pending = report
            .as_ref()
            .is_none_or(|result| !result.cleanup_verified);
        lab.runtime.report = report;
        lab.runtime.active = None;
        lab.runtime.progress = None;
        lab.active = None;
        finished.send_replace(true);
    });
    lab.runtime.view(lab.recovery_pending)
}

#[tauri::command]
pub async fn cancel_runtime(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let lab = state.inner.lock().await;
    let active = lab
        .active
        .as_ref()
        .filter(|run| run.kind == ActiveKind::Runtime && run.plan == request.id)
        .ok_or(STALE)?;
    active.cancel.send_replace(true);
    lab.runtime.view(lab.recovery_pending)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_external_targets_and_unknown_plans() {
        assert!(
            serde_json::from_str::<PrepareRequest>(
                r#"{"fixture":"defensive","fault":"latency","url":"http://example.invalid"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<PrepareRequest>(r#"{"fixture":"imported","fault":"latency"}"#)
                .is_err()
        );
        assert!(RuntimeLab::default().current(ResourceId::new()).is_err());
    }
}
