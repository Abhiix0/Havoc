use super::PreparationError;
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
    project: Option<std::sync::Weak<havoc_core::project::ProjectRoot>>,
    pub(super) preparing: Option<ResourceId>,
    pub(super) approvals: RuntimeAuthorizations,
    pub(super) progress: Option<watch::Receiver<RuntimeProgress>>,
    report: Option<Report>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    preparing: Option<ResourceId>,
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

use crate::project::ProjectState;
use havoc_core::runtime::{Configuration, Profile, RuntimeError};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Diagnostic {
    Defensive,
    Fragile,
}
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PrepareRequest {
    Diagnostic {
        fixture: Diagnostic,
        fault: Fault,
    },
    Imported {
        application: Configuration,
        fault: Fault,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    ConfigurationRequired,
    Unsupported,
    DependenciesRequired,
    RecoveryBlocked,
    IsolationUnavailable,
    Ready,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compatibility {
    project_id: String,
    entries: Vec<(String, Profile)>,
    state: Readiness,
    reason: String,
}

fn runner(s: &super::dependencies::Selection) -> havoc_core::compatibility::Runner<'_> {
    s.ready
        .runner(havoc_core::unittest::Discovery::ProjectRoot, &s.folder)
}

#[tauri::command]
pub async fn runtime_compatibility(
    project_id: String,
    application: Option<Configuration>,
    window: WebviewWindow,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
) -> Result<Compatibility, String> {
    if window.label() != "main" {
        return Err(STALE.into());
    }
    let root = project.selected_local().map_err(|_| STALE)?;
    if root.project_id().as_ref() != Some(&project_id) {
        return Err(STALE.into());
    }
    let (recovery, engine) = state.prerequisites().await;
    let selected = state.wheels(&root).await;
    let registry = state.inner.lock().await.registry.clone();
    let source = root.clone();
    let checked = async_runtime::spawn_blocking(move || {
        let report = source.inspect();
        let entries = report
            .entries
            .iter()
            .filter(|e| e.kind == havoc_core::project::EntryKind::File)
            .filter_map(|e| Profile::from_entry(&e.path).map(|profile| (e.path.clone(), profile)))
            .take(256)
            .collect::<Vec<_>>();
        use Readiness::*;
        let (state, reason) = match (registry, application) {
            _ if recovery => (
                RecoveryBlocked,
                "Resolve owned resources in Recovery.".into(),
            ),
            (None, _) => (IsolationUnavailable, "Storage unavailable.".into()),
            _ if !engine => (
                IsolationUnavailable,
                "Check Docker and pinned images in Recovery.".into(),
            ),
            _ if !report.complete || entries.is_empty() => (
                Unsupported,
                "No supported application file or incomplete inspection. JSX and TSX cannot run."
                    .into(),
            ),
            (Some(r), Some(c)) => match havoc_core::runtime::check_application(
                &r,
                &source,
                &c,
                selected.as_ref().map(|(s, _)| runner(s)),
            ) {
                Ok(()) => (
                    Ready,
                    "Ready to prepare. Startup and HTTP behaviour require authorized execution."
                        .into(),
                ),
                Err(RuntimeError::Dependencies) => (
                    DependenciesRequired,
                    "Verify matching offline dependencies in Analysis > Test Candidates.".into(),
                ),
                Err(RuntimeError::Configuration) => (
                    ConfigurationRequired,
                    "Check the port, relative paths, expected status and limits.".into(),
                ),
                Err(e) => (Unsupported, e.to_string()),
            },
            _ => (
                ConfigurationRequired,
                "Select an HTTP entry point and configure a synthetic workload.".into(),
            ),
        };
        Compatibility {
            project_id,
            entries,
            state,
            reason,
        }
    })
    .await
    .map_err(|_| STALE)?;
    if !Arc::ptr_eq(&project.selected_local().map_err(|_| STALE)?, &root) {
        return Err(STALE.into());
    }
    Ok(checked)
}

impl RuntimeLab {
    fn verify_project(&self, project: &ProjectState) -> Result<(), String> {
        if let Some(selected) = &self.project {
            let current = project.selected_local().map_err(|_| STALE)?;
            if !selected
                .upgrade()
                .is_some_and(|p| Arc::ptr_eq(&p, &current))
            {
                return Err(STALE.into());
            }
        }
        Ok(())
    }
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
            preparing: self.preparing,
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
    window: WebviewWindow,
    project: State<'_, ProjectState>,
    host: State<'_, LabState>,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    if window.label() != "main" {
        return Err(STALE.into());
    }
    prepare_job(request, &project, &host, &state, super::Origin::Desktop)
        .await
        .map_err(|e| e.native)?
        .finish()
        .await
}

pub(super) async fn prepare_job(
    request: PrepareRequest,
    project: &ProjectState,
    host: &LabState,
    state: &IsolationState,
    origin: super::Origin,
) -> Result<super::Admission<View>, PreparationError> {
    use havoc_agent_protocol::Failure as F;
    let mut lab = state.inner.lock().await;
    if !origin.valid(project)
        || (matches!(origin, super::Origin::Agent(_))
            && !matches!(request, PrepareRequest::Imported { .. }))
    {
        return Err(PreparationError::new(F::ProjectChanged, STALE));
    }
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.prepared.is_some()
        || lab.mutations.prepared.is_some()
        || lab.runtime.prepared.is_some()
        || state.exiting.load(Ordering::Acquire)
        || host
            .has_active()
            .map_err(|_| PreparationError::new(F::Busy, BUSY))?
    {
        return Err(PreparationError::new(F::Busy, BUSY));
    }
    if lab.recovery_pending {
        return Err(PreparationError::new(
            F::RecoveryRequired,
            "Resolve pending recovery first.",
        ));
    }
    let registry = lab.registry.clone().ok_or_else(|| {
        PreparationError::new(F::IsolationUnavailable, "Check Docker in Recovery.")
    })?;
    let root = if let PrepareRequest::Imported { application, .. } = &request {
        let root = project
            .selected_local()
            .map_err(|_| PreparationError::new(F::ProjectChanged, STALE))?;
        if !application.valid() || root.project_id().as_ref() != Some(&application.project_id) {
            return Err(PreparationError::new(F::ProjectChanged, STALE));
        }
        Some(root)
    } else {
        None
    };
    let selected = root.as_ref().and_then(|r| lab.dependencies.selected(r));
    let id = ResourceId::new();
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    lab.origin = origin;
    lab.active = Some(Active {
        kind: ActiveKind::Runtime,
        plan: id,
        cancel,
        done,
    });
    lab.runtime.preparing = Some(id);
    lab.runtime.report = None;
    drop(lab);
    let inner = state.inner.clone();
    let project = project.clone();
    let task = async_runtime::spawn(async move {
        let storage = registry.clone();
        let scope = root.clone();
        let control = havoc_core::snapshot::Preparation::new(requests.clone());
        let prepared = async {
            let docker = Docker::open(&storage)
                .map_err(|e| PreparationError::new(F::IsolationUnavailable, e))?;
            let image = match &request {
                PrepareRequest::Imported { application, .. }
                    if application.profile != Profile::Python =>
                {
                    havoc_core::mutation_plan::Fixture::JavaScript
                }
                _ => havoc_core::mutation_plan::Fixture::Python,
            };
            docker
                .mutation_runtime(image)
                .await
                .map_err(|e| PreparationError::new(F::IsolationUnavailable, e))?;
            async_runtime::spawn_blocking(move || match request {
                PrepareRequest::Diagnostic { fixture, fault } => Coordinator::prepare_runtime(
                    &storage,
                    match fixture {
                        Diagnostic::Defensive => Fixture::Defensive,
                        Diagnostic::Fragile => Fixture::Fragile,
                    },
                    fault,
                ),
                PrepareRequest::Imported { application, fault } => {
                    Coordinator::prepare_application_tracked(
                        &storage,
                        scope.as_ref().ok_or(RuntimeError::Configuration)?,
                        application,
                        fault,
                        selected.as_ref().map(runner),
                        Some(&control),
                        id,
                    )
                }
            })
            .await
            .map_err(|_| PreparationError::new(F::InternalError, "Runtime preparation interrupted"))
        }
        .await;
        let mut lab = inner.lock().await;
        lab.active = None;
        lab.runtime.preparing = None;
        finished.send_replace(true);
        if let Ok(Ok(plan)) = &prepared
            && (!lab.origin.valid(&project)
                || *requests.borrow()
                || root.as_ref().is_some_and(|r| {
                    !project
                        .selected_local()
                        .is_ok_and(|current| Arc::ptr_eq(r, &current))
                }))
        {
            lab.recovery_pending =
                Coordinator::discard_prepared(&registry, plan.plan().id(), || {
                    plan.discard(&registry)
                })
                .is_err();
            return Err(lab.failed_preparation(
                id,
                PreparationError::new(
                    F::PreparationCancelled,
                    "Preparation cancelled or project changed.",
                ),
            ));
        }
        match prepared {
            Ok(Ok(plan)) => {
                lab.runtime.project = root.as_ref().map(Arc::downgrade);
                lab.runtime.prepared = Some(plan);
                lab.runtime.report = None;
            }
            Ok(Err(error)) => {
                lab.recovery_pending = lab
                    .registry
                    .as_ref()
                    .is_none_or(|r| r.pending().map_or(true, |p| !p.is_empty()));
                let code = match &error {
                    RuntimeError::Configuration => F::InvalidInput,
                    RuntimeError::Ineligible(_) => F::UnsupportedProfile,
                    RuntimeError::Dependencies => F::DependenciesRequired,
                    RuntimeError::Snapshot(e) => PreparationError::snapshot(e),
                    RuntimeError::Cleanup => F::RecoveryRequired,
                    RuntimeError::Integrity => F::ProjectChanged,
                    _ => F::InternalError,
                };
                return Err(lab.failed_preparation(id, PreparationError::new(code, error)));
            }
            Err(error) => {
                lab.recovery_pending = registry.pending().map_or(true, |rows| !rows.is_empty());
                return Err(lab.failed_preparation(id, error));
            }
        }
        lab.runtime
            .view(lab.recovery_pending)
            .map_err(|e| PreparationError::new(F::InternalError, e))
    });
    Ok(super::Admission { id, task })
}

#[tauri::command]
pub async fn discard_runtime(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    discard(&mut lab, request.id).await?;
    lab.runtime.view(lab.recovery_pending)
}

pub(super) async fn discard(lab: &mut super::Lab, id: ResourceId) -> Result<(), String> {
    if lab.dependencies.pending() || lab.active.is_some() {
        return Err(BUSY.into());
    }
    lab.runtime.current(id)?;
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
    Ok(())
}

#[tauri::command]
pub async fn authorize_runtime(
    project: State<'_, ProjectState>,
    request: PlanRequest,
    window: WebviewWindow,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let _review = state.review.try_lock().map_err(|_| BUSY)?;
    let message = {
        let lab = state.inner.try_lock().map_err(|_| BUSY)?;
        if lab.dependencies.pending()
            || lab.active.is_some()
            || lab.recovery_pending
            || state.exiting.load(Ordering::Acquire)
        {
            return Err(BUSY.into());
        }
        lab.runtime.verify_project(&project)?;
        let plan = lab.runtime.current(request.id)?.plan();
        let message = plan
            .confirmation_text()
            .map_err(|_| "Could not prepare native authorization.")?;
        let label = lab.origin.review_label(&project, request.id)?;
        format!("{label}{message}")
    };
    let accepted = confirm_plan(window, "Authorize HAVOC runtime experiment", message).await?;
    let mut lab = state.inner.try_lock().map_err(|_| BUSY)?;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.recovery_pending
        || state.exiting.load(Ordering::Acquire)
    {
        return Err(BUSY.into());
    }
    lab.runtime.verify_project(&project)?;
    let plan = lab.runtime.current(request.id)?.plan();
    lab.origin.review_label(&project, request.id)?;
    if accepted {
        lab.origin.admit(&project, request.id, || {
            lab.runtime
                .approvals
                .record_native_approval(plan)
                .map_err(|e| e.to_string())?;
            lab.registry
                .as_ref()
                .ok_or("Local isolation storage is unavailable.")?
                .record_experiment_approval(plan.id())
                .map_err(|error| error.to_string())?;
            Ok(())
        })?;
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
    project: State<'_, ProjectState>,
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
    lab.runtime.verify_project(&project)?;
    let prepared = lab.runtime.current(request.id)?;
    let plan = prepared.plan();
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
    let _review = state.review.try_lock().map_err(|_| BUSY)?;
    lab.origin.review_label(&project, request.id)?;
    let run = lab.origin.admit(&project, request.id, || {
        lab.experiments
            .admit_runtime(&lab.runtime.approvals, prepared)
            .map_err(|e| e.to_string())
    })?;
    lab.runtime.active = Some(plan.clone());
    let prepared = lab.runtime.prepared.take().ok_or(STALE)?;
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    let (progress, reading) = watch::channel(if prepared.plan().application().is_some() {
        RuntimeProgress::PreparingResources
    } else {
        RuntimeProgress::Baseline
    });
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
