use super::PreparationError;
use std::sync::{Arc, atomic::Ordering};

use havoc_core::{
    experiment::coordinator::Coordinator,
    isolation::Docker,
    mutation::Mutation,
    mutation_plan::{Fixture, MAX_MUTANTS, Plan},
    mutation_results::Report,
    mutation_run::{MutationAuthorizations, Progress},
    project::ProjectRoot,
    safety::{AuthorizationState, ResourceId},
    snapshot::Preparation,
    unittest::Discovery,
};
use serde::{Deserialize, Serialize};
use tauri::{State, WebviewWindow, async_runtime};
use tokio::sync::watch;

use super::{Active, ActiveKind, BUSY, IsolationState, PlanRequest, STALE, confirm_plan};

#[derive(Default)]
pub(super) struct MutationLab {
    pub(super) prepared: Option<Plan>,
    project: Option<Arc<ProjectRoot>>,
    results: Option<Report>,
    pub(super) approvals: MutationAuthorizations,
    pub(super) progress: Option<watch::Receiver<Progress>>,
    pub(super) preparing: Option<ResourceId>,
}

impl MutationLab {
    fn check_scope(&self, project: &crate::project::ProjectState) -> Result<(), String> {
        if let Some(scope) = &self.project
            && !project
                .selected_local()
                .is_ok_and(|current| Arc::ptr_eq(&current, scope))
        {
            return Err(
                "The selected project changed. Discard this plan and prepare a new one.".into(),
            );
        }
        Ok(())
    }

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
            preparing: self.preparing,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    preparing: Option<ResourceId>,
}

#[derive(Serialize)]
pub struct FixtureOption {
    fixture: Fixture,
    candidates: Vec<Mutation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    runner: Option<NodeRunner>,
    fixture: Fixture,
    selected: Vec<String>,
    unittest: Option<Discovery>,
    project_id: Option<String>,
    source_scope: Option<havoc_core::source::Scope>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum NodeRunner {
    NodeTest,
}
impl PrepareRequest {
    fn validate(&self) -> Result<(), String> {
        let imported = self.unittest.is_some() || self.runner.is_some();
        if imported != self.project_id.is_some()
            || imported != self.source_scope.is_some()
            || self.runner.is_some()
                && (self.unittest.is_some()
                    || self.fixture != Fixture::JavaScript
                    || self.selected.is_empty())
            || self.unittest.is_some()
                && (self.fixture != Fixture::Python || self.selected.is_empty())
            || self.selected.len() > MAX_MUTANTS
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
    host: State<'_, crate::lab::LabState>,
    request: PrepareRequest,
    state: State<'_, IsolationState>,
    project: State<'_, crate::project::ProjectState>,
) -> Result<MutationView, String> {
    request.validate()?;
    let scope = request
        .project_id
        .as_ref()
        .map(|_| {
            project
                .selected_local()
                .map_err(|_| "Select a local Python project.")
        })
        .transpose()?;
    if let (Some(scope), Some(source_scope)) = (&scope, request.source_scope) {
        if scope.project_id().as_deref() != request.project_id.as_deref()
            || scope.project_id().is_none()
        {
            return Err(
                "The selected project changed. Rediscover mutations in the active project.".into(),
            );
        }
        return prepare_imported_job(
            super::Origin::Desktop,
            &host,
            &state,
            project.inner().clone(),
            Arc::clone(scope),
            ImportedSelection {
                discovery: request.unittest,
                source_scope,
                selected: request.selected,
            },
        )
        .await
        .map_err(|e| e.native)?
        .finish()
        .await;
    }
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire)
        || host.has_active().map_err(|_| BUSY)?
        || lab.dependencies.pending()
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
    if matches!(lab.origin, super::Origin::Agent(_)) && lab.mutations.prepared.is_some() {
        return Err(BUSY.into());
    }
    lab.origin = super::Origin::Desktop;
    let previous = lab.mutations.prepared.take();
    lab.mutations.project = None;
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
            lab.mutations.project = scope;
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

pub(super) struct ImportedSelection {
    pub(super) discovery: Option<Discovery>,
    pub(super) source_scope: havoc_core::source::Scope,
    pub(super) selected: Vec<String>,
}
pub(super) async fn prepare_imported_job(
    origin: super::Origin,
    host: &crate::lab::LabState,
    state: &IsolationState,
    project: crate::project::ProjectState,
    scope: Arc<ProjectRoot>,
    ImportedSelection {
        discovery,
        source_scope,
        selected,
    }: ImportedSelection,
) -> Result<super::Admission<MutationView>, PreparationError> {
    use havoc_agent_protocol::Failure as F;
    let mut lab = state.inner.lock().await;
    if lab.recovery_pending {
        return Err(PreparationError::new(
            F::RecoveryRequired,
            "Recover isolation resources before preparing a new plan.",
        ));
    }
    if state.exiting.load(Ordering::Acquire)
        || host
            .has_active()
            .map_err(|_| PreparationError::new(F::Busy, BUSY))?
        || lab.dependencies.pending()
        || lab.active.is_some()
        || lab.prepared.is_some()
        || lab.runtime.prepared.is_some()
        || lab.mutations.prepared.is_some()
    {
        return Err(PreparationError::new(F::Busy, BUSY));
    }
    if !origin.valid(&project)
        || !project
            .selected_local()
            .is_ok_and(|r| Arc::ptr_eq(&r, &scope))
    {
        return Err(PreparationError::new(F::ProjectChanged, STALE));
    }
    let registry = lab.registry.clone().ok_or_else(|| {
        PreparationError::new(
            F::IsolationUnavailable,
            "Check Docker and recover resources in the Safety Lab first.",
        )
    })?;
    let wheels = lab.dependencies.selected(&scope);
    if wheels
        .as_ref()
        .is_some_and(|w| (w.ready.review().ecosystem == "npm") != discovery.is_none())
    {
        return Err(PreparationError::new(
            F::UnsupportedProfile,
            "Runner changed. Rediscover the active project.",
        ));
    }
    let ticket = origin.reserve(&project, &lab, "mutation", registry.clone())?;
    let id = ticket.id();
    let (cancel, requests) = watch::channel(false);
    let (complete, done) = watch::channel(false);
    lab.origin = origin;
    lab.active = Some(Active {
        plan: id,
        kind: ActiveKind::MutationPreparation,
        cancel,
        done,
    });
    lab.mutations.preparing = Some(id);
    lab.mutations.results = None;
    let inner = Arc::clone(&state.inner);
    drop(lab);
    let task = async_runtime::spawn(async move {
        let result = async {
            Docker::open(&registry)
                .map_err(|e| PreparationError::new(F::IsolationUnavailable, e))?
                .mutation_runtime(if discovery.is_some() {
                    Fixture::Python
                } else {
                    Fixture::JavaScript
                })
                .await
                .map_err(|e| PreparationError::new(F::IsolationUnavailable, e))?;
            let source = Arc::clone(&scope);
            let control = Preparation::new(requests.clone());
            async_runtime::spawn_blocking(move || {
                ticket
                    .mutation(
                        &source,
                        match discovery {
                            Some(d) => wheels
                                .as_ref()
                                .map_or_else(|| d.into(), |w| w.ready.runner(d, &w.folder)),
                            None => wheels
                                .as_ref()
                                .map_or_else(havoc_core::compatibility::Runner::node_test, |w| {
                                    w.ready.runner(Discovery::ProjectRoot, &w.folder)
                                }),
                        },
                        &selected,
                        source_scope,
                        &control,
                    )
                    .map_err(PreparationError::mutation)
            })
            .await
            .map_err(|_| {
                PreparationError::new(F::InternalError, "Mutation preparation was interrupted.")
            })?
        }
        .await;
        let mut lab = inner.lock().await;
        lab.active = None;
        lab.mutations.preparing = None;
        let result = match result {
            Ok(plan)
                if !lab.origin.valid(&project)
                    || *requests.borrow()
                    || !project
                        .selected_local()
                        .is_ok_and(|current| Arc::ptr_eq(&current, &scope)) =>
            {
                Coordinator::discard_prepared(&registry, id, || plan.discard(&registry))
                    .map_err(|e| PreparationError::new(F::RecoveryRequired, e))
                    .and(Err(PreparationError::new(
                        F::PreparationCancelled,
                        "Mutation preparation was cancelled or the project changed.",
                    )))
            }
            Ok(plan) => {
                lab.mutations.project = Some(scope);
                lab.mutations.prepared = Some(plan);
                Ok(())
            }
            Err(error) => Err(error),
        };
        if result.is_err() {
            lab.recovery_pending = registry
                .pending()
                .map_or(true, |records| !records.is_empty());
        }
        complete.send_replace(true);
        result
            .map_err(|e| lab.failed_preparation(id, e))
            .and_then(|()| {
                lab.mutations
                    .view(lab.recovery_pending)
                    .map_err(|e| PreparationError::new(F::InternalError, e))
            })
    });
    Ok(super::Admission { id, task })
}

#[tauri::command]
pub async fn discard_mutation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<MutationView, String> {
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    discard(&mut lab, request.id).await?;
    lab.mutations.view(lab.recovery_pending)
}

pub(super) async fn discard(lab: &mut super::Lab, id: ResourceId) -> Result<(), String> {
    if lab.dependencies.pending() || lab.active.is_some() {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(id)?.clone();
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    lab.mutations.prepared = None;
    lab.mutations.project = None;
    let result = async_runtime::spawn_blocking(move || {
        Coordinator::discard_prepared(&registry, plan.id(), || plan.discard(&registry))
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        lab.recovery_pending = true;
        return Err("Prepared mutation resources require recovery.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn authorize_mutation(
    request: PlanRequest,
    window: WebviewWindow,
    state: State<'_, IsolationState>,
    project: State<'_, crate::project::ProjectState>,
) -> Result<MutationView, String> {
    let _review = state.review.try_lock().map_err(|_| BUSY)?;
    let preview = {
        let lab = state.inner.try_lock().map_err(|_| BUSY)?;
        if lab.dependencies.pending()
            || lab.active.is_some()
            || lab.recovery_pending
            || state.exiting.load(Ordering::Acquire)
        {
            return Err(BUSY.into());
        }
        let plan = lab.mutations.current(request.id)?;
        lab.mutations.check_scope(&project)?;
        let mut preview = plan.confirmation_text();
        if let Some(scope) = &lab.mutations.project {
            preview = format!(
                "Selected project: {}\n{preview}",
                scope.canonical_path().display()
            );
        }
        let label = lab.origin.review_label(&project, request.id)?;
        format!("{label}{preview}")
    };
    let accepted = confirm_plan(window, "Authorize HAVOC mutation experiment", preview).await?;
    let mut lab = state.inner.try_lock().map_err(|_| BUSY)?;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.recovery_pending
        || state.exiting.load(Ordering::Acquire)
    {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(request.id)?;
    lab.mutations.check_scope(&project)?;
    lab.origin.review_label(&project, request.id)?;
    if accepted {
        lab.mutations.check_scope(&project)?;
        lab.origin.admit(&project, request.id, || {
            lab.mutations
                .approvals
                .record_native_approval(plan)
                .map_err(|error| error.to_string())?;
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
        let plan = lab.mutations.prepared.take().ok_or(STALE)?;
        lab.mutations.project = None;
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
    project: State<'_, crate::project::ProjectState>,
) -> Result<MutationView, String> {
    let mut lab = state.inner.lock().await;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.recovery_pending
        || state.exiting.load(Ordering::Acquire)
    {
        return Err(BUSY.into());
    }
    if host.has_active().map_err(|_| BUSY)? {
        return Err(BUSY.into());
    }
    let plan = lab.mutations.current(request.id)?;
    lab.mutations.check_scope(&project)?;
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let provider = Docker::open(&registry).map_err(|error| error.to_string())?;
    let _review = state.review.try_lock().map_err(|_| BUSY)?;
    lab.origin.review_label(&project, request.id)?;
    let run = lab.origin.admit(&project, request.id, || {
        lab.experiments
            .admit_mutation(&lab.mutations.approvals, plan)
            .map_err(|error| error.to_string())
    })?;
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
        lab.mutations.project = None;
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
        .filter(|active| {
            matches!(
                active.kind,
                ActiveKind::Mutation | ActiveKind::MutationPreparation
            ) && active.plan == request.id
        })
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
