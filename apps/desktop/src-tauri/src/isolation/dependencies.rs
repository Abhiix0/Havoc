use super::*;
use crate::{lab::LabState, project::ProjectState};
use havoc_core::isolation::offline_python::{self, Authorized, Preparation, Prepared, Review};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub(super) struct StateData {
    prepared: Option<Box<Prepared>>,
    authorized: Option<Authorized>,
    last: Option<View>,
    ready: Option<Selection>,
}
#[derive(Clone)]
pub(crate) struct Selection {
    project: Arc<ProjectRoot>,
    pub(crate) folder: Arc<ProjectRoot>,
    pub(crate) ready: Arc<offline_python::Ready>,
}
impl StateData {
    pub(super) fn selected(&self, project: &Arc<ProjectRoot>) -> Option<Selection> {
        self.ready
            .as_ref()
            .filter(|s| Arc::ptr_eq(project, &s.project))
            .cloned()
    }
}
impl IsolationState {
    pub(crate) async fn prerequisites(&self) -> (bool, bool) {
        let lab = self.inner.lock().await;
        (lab.recovery_pending, lab.engine.is_some())
    }
    pub(crate) async fn wheels(
        &self,
        root: &Arc<ProjectRoot>,
    ) -> Option<(Selection, Arc<Registry>)> {
        let lab = self.inner.lock().await;
        Some((lab.dependencies.selected(root)?, lab.registry.clone()?))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PrepareRequest {
    project_id: String,
    profile: Profile,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Profile {
    Python,
    Npm,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProjectRequest {
    project_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    project_id: String,
    id: ResourceId,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    project_id: String,
    id: ResourceId,
    stage: &'static str,
    review: Option<Review>,
    remaining_ms: Option<u64>,
    message: Option<String>,
}

impl StateData {
    pub(super) fn pending(&self) -> bool {
        self.pending_id().is_some()
    }
    pub(super) fn pending_id(&self) -> Option<ResourceId> {
        self.prepared
            .as_ref()
            .map(|p| p.review().resource)
            .or_else(|| self.authorized.as_ref().map(|p| p.review().resource))
    }
    fn view(&self, project: &str) -> Option<View> {
        let mut view = self
            .last
            .as_ref()
            .filter(|v| v.project_id == project)?
            .clone();
        let remaining = self
            .prepared
            .as_ref()
            .map(|p| p.remaining())
            .or_else(|| self.authorized.as_ref().map(|p| p.remaining()));
        view.remaining_ms = remaining.map(|time| time.as_millis() as u64);
        if view.remaining_ms == Some(0) {
            view.stage = "expired"
        }
        Some(view)
    }
}

fn selected(
    window: &WebviewWindow,
    project: &ProjectState,
    id: &str,
) -> Result<Arc<ProjectRoot>, String> {
    if window.label() != "main" {
        return Err(STALE.into());
    }
    project
        .selected_local()
        .map_err(|_| STALE)
        .and_then(|root| {
            if root.project_id().as_deref() == Some(id) {
                Ok(root)
            } else {
                Err(STALE)
            }
        })
        .map_err(str::to_owned)
}
fn storage(lab: &Lab) -> Result<Arc<Registry>, String> {
    lab.registry
        .clone()
        .ok_or_else(|| "Local storage unavailable.".into())
}
fn discard(lab: &mut Lab, id: ResourceId) -> Result<(), String> {
    if lab.dependencies.pending_id() != Some(id) {
        return Err(STALE.into());
    }
    let result = storage(lab)?.cleanup_prepared(id);
    lab.dependencies = StateData::default();
    if let Err(error) = result {
        lab.recovery_pending = true;
        return Err(error.to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn dependency_status(
    window: WebviewWindow,
    request: ProjectRequest,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
) -> Result<Option<View>, String> {
    let lab = state.inner.lock().await;
    let root = selected(&window, &project, &request.project_id)?;
    if lab.dependencies.ready.is_some() && lab.dependencies.selected(&root).is_none() {
        return Ok(None);
    }
    Ok(lab.dependencies.view(&request.project_id))
}

#[tauri::command]
pub async fn prepare_dependencies(
    window: WebviewWindow,
    request: PrepareRequest,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
    host: State<'_, LabState>,
) -> Result<(), String> {
    let mut lab = state.inner.lock().await;
    let root = selected(&window, &project, &request.project_id)?;
    if state.exiting.load(Ordering::Acquire)
        || lab.active.is_some()
        || lab.dependencies.pending()
        || lab.prepared.is_some()
        || lab.mutations.prepared.is_some()
        || lab.runtime.prepared.is_some()
        || lab.recovery_pending
        || host.has_active().map_err(|_| BUSY)?
    {
        return Err(BUSY.into());
    }
    let registry = storage(&lab)?;
    let id = ResourceId::new();
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    lab.active = Some(Active {
        kind: ActiveKind::Dependencies,
        plan: id,
        cancel,
        done,
    });
    let previous_ready = lab.dependencies.ready.take();
    let previous = lab.dependencies.last.replace(View {
        project_id: request.project_id.clone(),
        id,
        stage: "preparing",
        review: None,
        message: None,
        remaining_ms: None,
    });
    let inner = state.inner.clone();
    async_runtime::spawn(async move {
        let result = async {
            let folder = async_runtime::spawn_blocking(move || {
                window
                    .dialog()
                    .file()
                    .set_parent(&window)
                    .set_title("Select offline dependency folder")
                    .blocking_pick_folder()
            })
            .await
            .map_err(|_| "Folder picker failed.")?;
            let Some(folder) = folder else {
                return Ok::<_, String>(None);
            };
            let folder = ProjectRoot::open(
                &folder
                    .into_path()
                    .map_err(|_| "Select a local directory.")?,
            )
            .map_err(|_| "Could not open the artifact directory.")?;
            let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
            match request.profile {
                Profile::Python => {
                    offline_python::prepare(&docker, &registry, &root, &folder, &requests).await
                }
                Profile::Npm => {
                    offline_python::prepare_npm(&docker, &registry, &root, &folder, &requests).await
                }
            }
            .map(|plan| Some((plan, folder)))
            .map_err(|e| e.to_string())
        }
        .await;
        let mut lab = inner.lock().await;
        let mut view = lab
            .dependencies
            .last
            .take()
            .expect("active dependency preparation");
        let mut restore = *requests.borrow();
        match result {
            Ok(None) => restore = true,
            Ok(Some((Preparation::Ready(ready), folder))) => {
                view.stage = "verified";
                view.id = ready.review().resource;
                view.review = Some(ready.review().clone());
                view.message = Some(format!(
                    "Verified payload {}. Rediscover mutations to check runner eligibility.",
                    ready.payload_digest()
                ));
                lab.dependencies.ready = Some(Selection {
                    ready: Arc::from(ready),
                    folder: Arc::new(folder),
                    project: root,
                });
            }
            Ok(Some((Preparation::ApprovalRequired(plan), _))) => {
                view.stage = "review";
                view.id = plan.review().resource;
                view.review = Some(plan.review().clone());
                if restore {
                    lab.recovery_pending = registry.cleanup_prepared(view.id).is_err();
                } else {
                    lab.dependencies.prepared = Some(plan)
                }
            }
            Err(error) => {
                lab.recovery_pending = !registry.pending().is_ok_and(|records| records.is_empty());
                view.stage = "failed";
                view.message = Some(error);
            }
        }
        if lab.recovery_pending {
            restore = false;
            view.stage = "recovery";
            view.message = Some("Retry isolation recovery before continuing.".into())
        }
        if restore {
            lab.dependencies.ready = previous_ready;
        }
        lab.dependencies.last = if restore { previous } else { Some(view) };
        lab.active = None;
        finished.send_replace(true);
    });
    Ok(())
}

#[tauri::command]
pub async fn authorize_dependencies(
    window: WebviewWindow,
    request: Request,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
) -> Result<(), String> {
    let message = {
        let lab = state.inner.lock().await;
        selected(&window, &project, &request.project_id)?;
        if lab.active.is_some() || lab.recovery_pending || state.exiting.load(Ordering::Acquire) {
            return Err(BUSY.into());
        }
        let plan = lab
            .dependencies
            .prepared
            .as_ref()
            .filter(|p| p.review().resource == request.id && !p.remaining().is_zero())
            .ok_or(STALE)?;
        let r = plan.review();
        format!(
            "Authorize offline {} provisioning?\nProject {}\nManifest {}\nLock {}\n{} artifacts, {} expanded bytes\nRuntime {} {}\n{}\nInput {}\nNo network. Trust publishers separately. Hashes establish identity only. Provision must be selected separately.",
            r.ecosystem,
            r.project,
            r.manifest_sha256,
            r.lock_sha256,
            r.artifacts.len(),
            r.expanded_bytes,
            r.version,
            r.platform,
            r.image,
            r.input_digest
        )
    };
    let accepted = confirm_plan(window, "Authorize dependencies", message).await?;
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire)
        || lab
            .dependencies
            .prepared
            .as_ref()
            .is_none_or(|p| p.review().resource != request.id)
    {
        return Err(STALE.into());
    }
    if !accepted {
        return discard(&mut lab, request.id);
    }
    let prepared = lab.dependencies.prepared.take().ok_or(STALE)?;
    match prepared.authorize() {
        Ok(authorized) => {
            lab.dependencies.authorized = Some(authorized);
            lab.dependencies.last.as_mut().ok_or(STALE)?.stage = "authorized";
            Ok(())
        }
        Err(error) => {
            lab.dependencies.last = None;
            lab.recovery_pending = storage(&lab)?.cleanup_prepared(request.id).is_err();
            Err(error.to_string())
        }
    }
}

#[tauri::command]
pub async fn start_dependencies(
    window: WebviewWindow,
    request: Request,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
    host: State<'_, LabState>,
) -> Result<(), String> {
    let mut lab = state.inner.lock().await;
    selected(&window, &project, &request.project_id)?;
    if state.exiting.load(Ordering::Acquire)
        || lab.active.is_some()
        || lab.recovery_pending
        || host.has_active().map_err(|_| BUSY)?
    {
        return Err(BUSY.into());
    }
    if lab.dependencies.pending_id() != Some(request.id) {
        return Err(STALE.into());
    }
    let registry = storage(&lab)?;
    let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
    let plan = lab.dependencies.authorized.take().ok_or(STALE)?;
    lab.dependencies.last.as_mut().ok_or(STALE)?.stage = "provisioning";
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    lab.active = Some(Active {
        kind: ActiveKind::Dependencies,
        plan: request.id,
        cancel,
        done,
    });
    let inner = state.inner.clone();
    async_runtime::spawn(async move {
        let result = plan.start(&docker, &registry, requests).await;
        let mut lab = inner.lock().await;
        lab.recovery_pending = !result.cleanup_verified;
        if let Some(view) = lab.dependencies.last.as_mut() {
            view.stage = if !result.cleanup_verified {
                "recovery"
            } else if result.outcome == havoc_core::isolation::Outcome::Passed {
                "published"
            } else {
                "failed"
            };
            view.message=result.error.or_else(||Some(format!("{:?}. Cleanup verified: {}. Select the folder again to reverify cached inputs.",result.outcome,result.cleanup_verified)));
        }
        lab.active = None;
        finished.send_replace(true);
    });
    Ok(())
}

#[tauri::command]
pub async fn discard_dependencies(
    window: WebviewWindow,
    request: Request,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
) -> Result<(), String> {
    let mut lab = state.inner.lock().await;
    selected(&window, &project, &request.project_id)?;
    discard(&mut lab, request.id)
}

#[tauri::command]
pub async fn cancel_dependencies(
    window: WebviewWindow,
    request: Request,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
) -> Result<(), String> {
    let lab = state.inner.lock().await;
    selected(&window, &project, &request.project_id)?;
    let active = lab
        .active
        .as_ref()
        .filter(|a| a.kind == ActiveKind::Dependencies && a.plan == request.id)
        .ok_or(STALE)?;
    active.cancel.send_replace(true);
    Ok(())
}

#[tauri::command]
pub async fn remove_dependency_payload(
    window: WebviewWindow,
    request: Request,
    project: State<'_, ProjectState>,
    state: State<'_, IsolationState>,
    host: State<'_, LabState>,
) -> Result<(), String> {
    let mut lab = state.inner.lock().await;
    selected(&window, &project, &request.project_id)?;
    if state.exiting.load(Ordering::Acquire)
        || lab.active.is_some()
        || lab.dependencies.pending()
        || lab.prepared.is_some()
        || lab.mutations.prepared.is_some()
        || lab.runtime.prepared.is_some()
        || lab.recovery_pending
        || host.has_active().map_err(|_| BUSY)?
    {
        return Err(BUSY.into());
    }
    let ready = lab
        .dependencies
        .selected(&selected(&window, &project, &request.project_id)?)
        .map(|s| s.ready)
        .filter(|r| r.review().resource == request.id && r.review().project == request.project_id)
        .ok_or(STALE)?;
    let registry = storage(&lab)?;
    let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
    let result = ready.remove(&docker, &registry).await;
    lab.dependencies = StateData::default();
    lab.recovery_pending = !registry.pending().is_ok_and(|records| records.is_empty());
    result.map_err(|e| e.to_string())
}
