pub mod agent;
pub mod dependencies;
pub mod mutations;
pub mod runtime_lab;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use havoc_core::{
    experiment::coordinator::{Coordinator, RecoveryBlocker},
    experiment::history::Entry,
    experiment::observations::Detail,
    intelligence::{
        Evidence as FindingEvidence, Finding, ResolvedEvidence,
        report::Report as InvestigationReport,
    },
    isolation::{Docker, EngineStatus, FixtureResult},
    project::ProjectRoot,
    registry::{Registry, ensure_child},
    safety::{AuthorizationState, Authorizations, ExecutionPlan, FixtureScenario, ResourceId},
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindow, async_runtime};
use tokio::sync::{Mutex, watch};

impl IsolationState {
    pub(crate) async fn change_project<T>(
        &self,
        apply: impl FnOnce() -> Result<T, crate::project::ProjectError>,
    ) -> Result<T, crate::project::ProjectError> {
        let lab = self.inner.lock().await;
        if lab.dependencies.pending()
            || lab.active.is_some()
            || lab.prepared.is_some()
            || lab.runtime.prepared.is_some()
            || lab.mutations.prepared.is_some()
            || lab.recovery_pending
            || self.exiting.load(Ordering::Acquire)
        {
            return Err(crate::project::ProjectError::Busy);
        }
        apply()
    }

    pub(crate) fn start_host<T>(
        &self,
        start: impl FnOnce() -> Result<T, crate::lab::LabError>,
    ) -> Result<T, crate::lab::LabError> {
        let isolation = self.inner.blocking_lock();
        if isolation.dependencies.pending()
            || isolation.prepared.is_some()
            || isolation.runtime.prepared.is_some()
            || isolation.mutations.prepared.is_some()
            || isolation.recovery_pending
            || isolation.active.is_some()
            || self.exiting.load(Ordering::Acquire)
        {
            return Err(crate::lab::LabError::Busy);
        }
        start()
    }
}

const BUSY: &str = "Another isolation operation is in progress.";
const STALE: &str = "This isolation plan is no longer current.";

#[derive(Default)]
pub struct IsolationState {
    review: Mutex<()>,
    inner: Arc<Mutex<Lab>>,
    exiting: AtomicBool,
    exit_ready: AtomicBool,
}

#[derive(Default)]
struct Lab {
    origin: Origin,
    dependencies: dependencies::StateData,
    registry: Option<Arc<Registry>>,
    engine: Option<EngineStatus>,
    issue: Option<String>,
    prepared: Option<Prepared>,
    active: Option<Active>,
    result: Option<FixtureResult>,
    approvals: Authorizations,
    recovery_pending: bool,
    mutations: mutations::MutationLab,
    runtime: runtime_lab::RuntimeLab,
    experiments: Coordinator,
    recovery_blockers: Vec<RecoveryBlocker>,
}

struct Prepared {
    record: ResourceId,
    plan: ExecutionPlan,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveKind {
    Dependencies,
    Isolation,
    Mutation,
    MutationPreparation,
    Runtime,
}

struct Active {
    kind: ActiveKind,
    plan: ResourceId,
    cancel: watch::Sender<bool>,
    done: watch::Receiver<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    engine: Option<EngineStatus>,
    issue: Option<String>,
    plan: Option<ExecutionPlan>,
    authorization: AuthorizationState,
    running: Option<ResourceId>,
    result: Option<FixtureResult>,
    recovery_pending: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest {
    id: ResourceId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureRequest {
    scenario: FixtureScenario,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryView {
    blocked: bool,
    blockers: Vec<RecoveryBlocker>,
    issue: Option<String>,
}

#[tauri::command]
pub async fn experiment_recovery(state: State<'_, IsolationState>) -> Result<RecoveryView, String> {
    let lab = state.inner.lock().await;
    Ok(RecoveryView {
        blocked: lab.recovery_pending,
        blockers: lab.recovery_blockers.clone(),
        issue: lab.recovery_pending.then(|| lab.issue.clone()).flatten(),
    })
}

#[tauri::command]
pub async fn experiment_history(
    offset: u32,
    filter: Option<havoc_core::experiment::history::HistoryFilter>,
    state: State<'_, IsolationState>,
) -> Result<Vec<Entry>, String> {
    if offset > 10_000 {
        return Err("Experiment history offset is outside the supported range.".into());
    }
    let registry = state
        .inner
        .lock()
        .await
        .registry
        .clone()
        .ok_or("Experiment history is unavailable.")?;
    async_runtime::spawn_blocking(move || {
        registry.filtered_experiment_history(offset, filter.unwrap_or_default())
    })
    .await
    .map_err(|_| "Could not read experiment history.")?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn experiment_detail(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<Detail, String> {
    read_experiment_detail(request.id, &state).await
}

async fn read_experiment_detail(id: ResourceId, state: &IsolationState) -> Result<Detail, String> {
    let registry = state
        .inner
        .lock()
        .await
        .registry
        .clone()
        .ok_or("Experiment history is unavailable.")?;
    async_runtime::spawn_blocking(move || registry.experiment_evidence(id))
        .await
        .map_err(|_| "Could not read the experiment record.")?
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This experiment is no longer available.".into())
}

#[tauri::command]
pub async fn investigation_report(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<InvestigationReport, String> {
    Ok(InvestigationReport::derive(
        &read_experiment_detail(request.id, &state).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingRequest {
    id: ResourceId,
    finding_id: String,
}

#[tauri::command]
pub async fn investigation_finding(
    request: FindingRequest,
    state: State<'_, IsolationState>,
) -> Result<Finding, String> {
    if request.finding_id.len() != 64
        || !request
            .finding_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Invalid finding identity.".into());
    }
    InvestigationReport::derive(&read_experiment_detail(request.id, &state).await?)
        .findings
        .into_iter()
        .find(|finding| finding.id == request.finding_id)
        .ok_or_else(|| "Finding unavailable for this experiment.".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRequest {
    id: ResourceId,
    reference: FindingEvidence,
}

#[tauri::command]
pub async fn investigation_evidence(
    request: EvidenceRequest,
    state: State<'_, IsolationState>,
) -> Result<ResolvedEvidence, String> {
    request
        .reference
        .resolve(&read_experiment_detail(request.id, &state).await?)
        .ok_or_else(|| "Evidence unavailable for this experiment.".into())
}

impl Lab {
    fn current(&self, id: ResourceId) -> Result<&Prepared, String> {
        self.prepared
            .as_ref()
            .filter(|p| p.plan.id == id)
            .ok_or_else(|| STALE.into())
    }

    fn view(&self) -> Result<View, String> {
        let plan = self.prepared.as_ref().map(|p| &p.plan);
        let authorization = plan
            .map(|p| self.approvals.state(p.id))
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or(AuthorizationState::Required);
        Ok(View {
            engine: self.engine.clone(),
            issue: self.issue.clone(),
            plan: plan.cloned(),
            authorization,
            running: self
                .active
                .as_ref()
                .filter(|run| run.kind == ActiveKind::Isolation)
                .map(|r| r.plan),
            result: self.result.clone(),
            recovery_pending: self.recovery_pending,
        })
    }

    async fn reconcile(&mut self, app: &AppHandle) -> Result<(), String> {
        if self.dependencies.pending()
            || self.active.is_some()
            || self.mutations.prepared.is_some()
            || self.runtime.prepared.is_some()
        {
            return Err(BUSY.into());
        }
        self.recovery_pending = true;
        let registry = match &self.registry {
            Some(registry) => Arc::clone(registry),
            None => {
                let base = app
                    .path()
                    .app_local_data_dir()
                    .map_err(|_| "Local isolation storage is unavailable.")?;
                let registry = async_runtime::spawn_blocking(move || {
                    let parent = base
                        .parent()
                        .ok_or("Local isolation storage is unavailable.")?;
                    let name = base
                        .file_name()
                        .and_then(|name| name.to_str())
                        .ok_or("Invalid isolation storage location.")?;
                    let root = ProjectRoot::open(parent)
                        .map_err(|_| "Local isolation storage is unavailable.")?;
                    let path = ensure_child(&root, name).map_err(|e| e.to_string())?;
                    let path = ensure_child(
                        &ProjectRoot::open(&path)
                            .map_err(|_| "Local isolation storage is unavailable.")?,
                        "isolation-v1",
                    )
                    .map_err(|e| e.to_string())?;
                    Registry::open(&path)
                        .map(Arc::new)
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|_| "Could not initialize isolation storage.")??;
                self.registry = Some(Arc::clone(&registry));
                registry
            }
        };
        self.prepared = None;
        self.engine = None;
        self.recovery_blockers = self
            .experiments
            .reconcile(&registry)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(blocker) = self.recovery_blockers.first() {
            return Err(blocker.reason.clone());
        }
        self.recovery_pending = false;
        let provider = Docker::open(&registry).map_err(|e| e.to_string())?;
        self.engine = Some(provider.status().await.map_err(|e| e.to_string())?);
        Ok(())
    }
}

#[tauri::command]
pub async fn check_environment(
    state: State<'_, IsolationState>,
    request: DiagnosticRequest,
) -> Result<[bool; 2], String> {
    let DiagnosticRequest {} = request;
    let lab = state.inner.try_lock().map_err(|_| BUSY.to_owned())?;
    if lab.active.is_some() || lab.dependencies.pending() {
        return Err(BUSY.into());
    }
    let registry = lab.registry.as_ref().ok_or("Registry unavailable")?;
    let provider = Docker::open(registry).map_err(|e| e.to_string())?;
    drop(lab);
    provider
        .diagnostic_images()
        .await
        .map_err(|e| e.to_string())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticRequest {}

#[tauri::command]
pub async fn isolation_status(state: State<'_, IsolationState>) -> Result<View, String> {
    state.inner.lock().await.view()
}

#[tauri::command]
pub async fn recover_isolation(
    app: AppHandle,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    if state.exiting.load(Ordering::Acquire) {
        return Err(BUSY.into());
    }
    let mut lab = state.inner.lock().await;
    if lab.dependencies.pending()
        || lab.active.is_some()
        || lab.mutations.prepared.is_some()
        || lab.runtime.prepared.is_some()
    {
        return Err(BUSY.into());
    }
    lab.issue = lab.reconcile(&app).await.err();
    lab.view()
}

#[tauri::command]
pub async fn prepare_isolation(
    request: FixtureRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire) || lab.dependencies.pending() || lab.active.is_some() {
        return Err(BUSY.into());
    }
    if lab.mutations.prepared.is_some() || lab.runtime.prepared.is_some() {
        return Err(BUSY.into());
    }
    if lab.engine.is_none() || lab.recovery_pending {
        return Err("Verify isolation prerequisites and cleanup first.".into());
    }
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let previous = lab.prepared.take();
    lab.result = None;
    let prepared = async_runtime::spawn_blocking(move || {
        if let Some(previous) = previous {
            registry
                .cleanup_prepared(previous.record)
                .map_err(|e| e.to_string())?;
        }
        let record = registry.reserve().map_err(|e| e.to_string())?;
        let snapshot = registry
            .snapshots()
            .create_fixture(record.snapshot, record.owner)
            .map_err(|e| e.to_string())?;
        registry.prepared(record.id).map_err(|e| e.to_string())?;
        Ok::<_, String>(Prepared {
            record: record.id,
            plan: ExecutionPlan::fixture(snapshot.scope, snapshot.identity, request.scenario),
        })
    })
    .await
    .map_err(|_| "Snapshot preparation was interrupted.")?;
    match prepared {
        Ok(prepared) => {
            lab.prepared = Some(prepared);
            lab.issue = None;
        }
        Err(error) => {
            lab.issue = Some(error);
            lab.recovery_pending = true;
        }
    }
    lab.view()
}

#[tauri::command]
pub async fn authorize_isolation(
    request: PlanRequest,
    window: WebviewWindow,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire) || lab.dependencies.pending() || lab.active.is_some() {
        return Err(BUSY.into());
    }
    let plan = lab.current(request.id)?.plan.clone();
    plan.validate().map_err(|e| e.to_string())?;
    let message = format!(
        "Approve one run of the HAVOC-owned fixture?\n\nPlan: {}\nProject: {}\nSnapshot: {}\nSnapshot SHA-256: {}\nImage: {}\nExecutable: {}\nArguments: {:?}\nNetwork: Disabled\nCPU: {} millicores, memory: {} MiB, processes: {}, temporary storage: {} MiB\nTimeout: {} ms, output per stream: {} bytes",
        plan.id,
        plan.scope.id,
        plan.snapshot.id,
        plan.snapshot.digest,
        plan.image.reference,
        plan.executable,
        plan.arguments,
        plan.limits.cpu_millis,
        plan.limits.memory_mib,
        plan.limits.pids,
        plan.limits.tmp_mib,
        plan.limits.timeout_ms,
        plan.limits.output_bytes
    );
    let accepted = confirm_plan(window, "Authorize isolated HAVOC fixture", message).await?;
    if accepted && !state.exiting.load(Ordering::Acquire) {
        lab.approvals
            .record_native_approval(&plan)
            .map_err(|e| e.to_string())?;
    }
    lab.view()
}

#[cfg(windows)]
async fn confirm_plan(
    window: WebviewWindow,
    caption: &'static str,
    message: String,
) -> Result<bool, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MessageBoxW,
    };

    const ERROR: &str = "Native authorization is unavailable.";
    let caption: Vec<u16> = caption.encode_utf16().chain([0]).collect();
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let (send, answer) = tokio::sync::oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let answer = owner
                .hwnd()
                .map(|handle| {
                    // SAFETY: the owner stays alive on its UI thread while the modal dialog is open.
                    // The caption and message are held as NUL-terminated UTF-16 buffers for the call.
                    unsafe {
                        MessageBoxW(
                            handle.0,
                            message.as_ptr(),
                            caption.as_ptr(),
                            MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
                        )
                    }
                })
                .map_err(|_| ERROR.to_owned());
            let _ = send.send(answer);
        })
        .map_err(|_| ERROR.to_owned())?;
    match answer.await.map_err(|_| ERROR.to_owned())?? {
        0 => Err(ERROR.into()),
        response => Ok(response == IDOK),
    }
}

#[cfg(not(windows))]
async fn confirm_plan(
    _window: WebviewWindow,
    _caption: &'static str,
    _message: String,
) -> Result<bool, String> {
    Err("Native isolation authorization requires Windows.".into())
}

#[tauri::command]
pub async fn start_isolation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
    host: State<'_, crate::lab::LabState>,
) -> Result<View, String> {
    let mut lab = state.inner.lock().await;
    if state.exiting.load(Ordering::Acquire)
        || lab.dependencies.pending()
        || lab.active.is_some()
        || host.has_active().map_err(|_| BUSY)?
    {
        return Err(BUSY.into());
    }
    let prepared = lab.current(request.id)?;
    let record = prepared.record;
    let permit = lab
        .approvals
        .consume(&prepared.plan)
        .map_err(|e| e.to_string())?;
    let registry = lab
        .registry
        .clone()
        .ok_or("Local isolation storage is unavailable.")?;
    let docker = Docker::open(&registry).map_err(|e| e.to_string())?;
    let (cancel, requests) = watch::channel(false);
    let (finished, done) = watch::channel(false);
    lab.active = Some(Active {
        plan: request.id,
        kind: ActiveKind::Isolation,
        cancel,
        done,
    });
    let inner = Arc::clone(&state.inner);
    async_runtime::spawn(async move {
        let result = docker.execute(&registry, record, permit, requests).await;
        let mut lab = inner.lock().await;
        lab.recovery_pending = !result.cleanup_verified;
        lab.result = Some(result);
        lab.active = None;
        lab.prepared = None;
        finished.send_replace(true);
    });
    lab.view()
}

#[tauri::command]
pub async fn cancel_isolation(
    request: PlanRequest,
    state: State<'_, IsolationState>,
) -> Result<View, String> {
    let lab = state.inner.lock().await;
    let active = lab
        .active
        .as_ref()
        .filter(|run| run.kind == ActiveKind::Isolation && run.plan == request.id)
        .ok_or(STALE)?;
    active.cancel.send_replace(true);
    lab.view()
}

pub fn reconcile_on_startup(app: &tauri::App) {
    let app = app.handle().clone();
    let inner = Arc::clone(&app.state::<IsolationState>().inner);
    async_runtime::spawn(async move {
        let mut lab = inner.lock().await;
        if lab.registry.is_none()
            && !app
                .state::<IsolationState>()
                .exiting
                .load(Ordering::Acquire)
        {
            lab.issue = lab.reconcile(&app).await.err();
        }
    });
}

pub fn intercept_exit(app: &AppHandle, event: &RunEvent) -> bool {
    let RunEvent::ExitRequested { api, code, .. } = event else {
        return false;
    };
    let state = app.state::<IsolationState>();
    if state.exit_ready.load(Ordering::Acquire) {
        return false;
    }
    api.prevent_exit();
    if state.exiting.swap(true, Ordering::AcqRel) {
        return true;
    }
    let app = app.clone();
    let inner = Arc::clone(&state.inner);
    let code = code.unwrap_or(0);
    async_runtime::spawn(async move {
        let done = {
            let mut lab = inner.lock().await;
            if let Some(active) = &lab.active {
                active.cancel.send_replace(true);
                Some(active.done.clone())
            } else {
                let prepared = lab.prepared.take();
                let mutation = lab.mutations.prepared.take();
                let runtime = lab.runtime.prepared.take();
                if let Some(registry) = &lab.registry {
                    if let Some(id) = lab.dependencies.pending_id() {
                        let _ = registry.cleanup_prepared(id);
                    }
                    if let Some(prepared) = prepared {
                        let _ = registry.cleanup_prepared(prepared.record);
                    }
                    if let Some(plan) = mutation {
                        let _ = Coordinator::discard_prepared(registry, plan.id(), || {
                            plan.discard(registry)
                        });
                    }
                    if let Some(plan) = runtime {
                        let _ = Coordinator::discard_prepared(registry, plan.plan().id(), || {
                            plan.discard(registry)
                        });
                    }
                }
                None
            }
        };
        if let Some(mut done) = done {
            let _ = done.wait_for(|completed| *completed).await;
        }
        app.state::<IsolationState>()
            .exit_ready
            .store(true, Ordering::Release);
        app.exit(code);
    });
    true
}

#[cfg(test)]
#[tokio::test]
async fn switch_is_atomic_with_recovery_and_execution() {
    let state = IsolationState::default();
    assert!(state.change_project(|| Ok(())).await.is_ok());
    state.inner.lock().await.recovery_pending = true;
    assert!(state.change_project(|| Ok(())).await.is_err());
    state.inner.lock().await.recovery_pending = false;
    state.exiting.store(true, Ordering::Release);
    assert!(state.change_project(|| Ok(())).await.is_err());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_stale_plans_and_unexpected_execution_fields() {
        let id = ResourceId::new();
        assert!(Lab::default().current(id).is_err());
        assert!(
            serde_json::from_value::<PlanRequest>(serde_json::json!({"id": id, "approved": true}))
                .is_err()
        );
        assert!(
            serde_json::from_str::<FixtureRequest>(
                r#"{"scenario":"verify","command":"arbitrary"}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<FixtureRequest>(r#"{"scenario":"imported"}"#).is_err());
    }
}

#[derive(Default, Clone)]
pub(super) enum Origin {
    #[default]
    Desktop,
    Agent(Arc<Peer>),
}

#[derive(Clone, Copy)]
struct AgentPlan {
    id: ResourceId,
    family: &'static str,
    until: std::time::Instant,
    expired: bool,
}
pub(super) struct Peer {
    pub binding: crate::project::Binding,
    pub revoked: AtomicBool,
    admitted: std::sync::Mutex<Option<AgentPlan>>,
    pub cancellation: std::sync::Mutex<Option<ResourceId>>,
    pub failure: std::sync::Mutex<Option<(ResourceId, havoc_agent_protocol::Failure)>>,
    pub review: std::sync::Mutex<Option<ResourceId>>,
    pub expires: std::sync::Mutex<std::time::Instant>,
}

impl Peer {
    fn deadline(&self, id: ResourceId) -> Option<std::time::Instant> {
        self.admitted
            .lock()
            .ok()?
            .filter(|p| p.id == id)
            .map(|p| p.until)
    }
    fn reviewable(&self, id: ResourceId) -> bool {
        self.deadline(id)
            .is_some_and(|until| until > std::time::Instant::now())
    }

    fn revoke(&self) {
        let _guard = self.expires.lock().unwrap_or_else(|e| e.into_inner());
        self.revoked.store(true, Ordering::Release);
    }
}
impl Origin {
    fn reserve(
        &self,
        project: &crate::project::ProjectState,
        lab: &Lab,
        family: &'static str,
        registry: Arc<Registry>,
    ) -> Result<havoc_core::experiment::coordinator::PreparationTicket, PreparationError> {
        let reserve = || {
            lab.experiments
                .admit_preparation(registry)
                .map_err(PreparationError::admission)
        };
        let Self::Agent(peer) = self else {
            return reserve();
        };
        let stale = || PreparationError::new(Failure::SessionRevoked, STALE);
        let expires = peer.expires.lock().map_err(|_| stale())?;
        peer.binding
            .with_current(project, || {
                if peer.revoked.load(Ordering::Acquire) || *expires <= std::time::Instant::now() {
                    return Err(stale());
                }
                let mut admitted = peer.admitted.lock().map_err(|_| stale())?;
                let ticket = reserve()?;
                *admitted = Some(AgentPlan {
                    id: ticket.id(),
                    family,
                    until: std::time::Instant::now() + std::time::Duration::from_secs(120),
                    expired: false,
                });
                Ok(ticket)
            })
            .ok_or_else(stale)?
    }

    // Hold session and selection locks through the synchronous approval or permit consumption.
    fn admit<T>(
        &self,
        project: &crate::project::ProjectState,
        id: ResourceId,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let Self::Agent(peer) = self else {
            return action();
        };
        let expires = peer.expires.lock().map_err(|_| STALE)?;
        peer.binding
            .with_current(project, || {
                if peer.revoked.load(Ordering::Acquire)
                    || *expires <= std::time::Instant::now()
                    || !peer.reviewable(id)
                    || !peer.review.lock().is_ok_and(|r| *r == Some(id))
                {
                    return Err(STALE.into());
                }
                action()
            })
            .ok_or(STALE)?
    }

    fn valid(&self, project: &crate::project::ProjectState) -> bool {
        match self {
            Self::Desktop => true,
            Self::Agent(peer) => {
                !peer.revoked.load(Ordering::Acquire)
                    && peer
                        .expires
                        .lock()
                        .is_ok_and(|t| *t > std::time::Instant::now())
                    && peer.binding.current(project)
            }
        }
    }
    fn review_label(
        &self,
        project: &crate::project::ProjectState,
        id: ResourceId,
    ) -> Result<&'static str, String> {
        match self {
            Self::Desktop => Ok(""),
            Self::Agent(peer)
                if self.valid(project)
                    && peer.reviewable(id)
                    && peer.review.lock().is_ok_and(|v| *v == Some(id)) =>
            {
                Ok("Requested by paired local coding agent\n")
            }
            _ => Err(STALE.into()),
        }
    }
}

impl Lab {
    fn owned_operation(&self, peer: &Arc<Peer>) -> Option<ResourceId> {
        if !matches!(&self.origin,Origin::Agent(owner) if Arc::ptr_eq(owner,peer)) {
            return None;
        }
        if let Some(active) = &self.active {
            return matches!(
                active.kind,
                ActiveKind::MutationPreparation | ActiveKind::Mutation | ActiveKind::Runtime
            )
            .then_some(active.plan);
        }
        self.mutations
            .prepared
            .as_ref()
            .map(|p| p.id())
            .or_else(|| self.runtime.prepared.as_ref().map(|p| p.plan().id()))
    }

    async fn cancel_owned(
        &mut self,
        peer: &Arc<Peer>,
        id: ResourceId,
        disconnect: bool,
    ) -> Result<(), String> {
        if self.owned_operation(peer) != Some(id) {
            return Err(STALE.into());
        }
        if let Some(active) = &self.active {
            if !disconnect
                || self.mutations.preparing == Some(id)
                || self.runtime.preparing == Some(id)
            {
                active.cancel.send_replace(true);
            }
            return Ok(());
        }
        if self.runtime.prepared.is_some() {
            runtime_lab::discard(self, id).await
        } else {
            mutations::discard(self, id).await
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn session_review_and_cancellation_are_scoped_to_the_initiating_connection() {
    use std::time::{Duration, Instant};
    let project = crate::project::ProjectState::with_root(
        ProjectRoot::open(&std::env::current_dir().unwrap()).unwrap(),
    );
    let make_peer = || {
        Arc::new(Peer {
            binding: project.binding().unwrap(),
            revoked: AtomicBool::new(false),
            admitted: Default::default(),
            cancellation: Default::default(),
            failure: Default::default(),
            review: Default::default(),
            expires: std::sync::Mutex::new(Instant::now() + Duration::from_secs(60)),
        })
    };
    let owner = make_peer();
    let other = make_peer();
    let id = ResourceId::new();
    let (cancel, rx) = watch::channel(false);
    let mut lab = Lab {
        origin: Origin::Agent(owner.clone()),
        active: Some(Active {
            kind: ActiveKind::Runtime,
            plan: id,
            cancel,
            done: watch::channel(false).1,
        }),
        ..Default::default()
    };
    assert!(lab.origin.review_label(&project, id).is_err());
    *owner.admitted.lock().unwrap() = Some(AgentPlan {
        id,
        family: "runtime",
        until: Instant::now() + Duration::from_secs(120),
        expired: false,
    });
    *owner.review.lock().unwrap() = Some(id);
    assert!(lab.origin.review_label(&project, id).is_ok());
    assert!(
        lab.origin
            .review_label(&project, ResourceId::new())
            .is_err()
    );
    assert!(lab.cancel_owned(&other, id, false).await.is_err());
    assert!(
        lab.cancel_owned(&owner, ResourceId::new(), false)
            .await
            .is_err()
    );
    lab.cancel_owned(&owner, id, true).await.unwrap();
    assert!(!*rx.borrow());
    lab.runtime.preparing = Some(id);
    assert!(lab.origin.admit(&project, id, || Ok(())).is_ok());
    *owner.expires.lock().unwrap() = Instant::now();
    assert!(
        lab.origin
            .admit(&project, id, || -> Result<(), String> {
                panic!("expired approval")
            })
            .is_err()
    );
    *owner.expires.lock().unwrap() = Instant::now() + Duration::from_secs(60);
    *owner.admitted.lock().unwrap() = Some(AgentPlan {
        id,
        family: "runtime",
        until: Instant::now(),
        expired: false,
    });
    assert!(lab.origin.admit(&project, id, || Ok(())).is_err());
    *owner.admitted.lock().unwrap() = Some(AgentPlan {
        id,
        family: "runtime",
        until: Instant::now() + Duration::from_secs(120),
        expired: false,
    });
    owner.revoke();
    assert!(
        lab.origin
            .admit(&project, id, || -> Result<(), String> {
                panic!("revoked approval")
            })
            .is_err()
    );
    assert!(lab.origin.review_label(&project, id).is_err());
    lab.cancel_owned(&owner, id, true).await.unwrap();
    assert!(*rx.borrow());
    lab.origin = Origin::Desktop;
    assert!(lab.cancel_owned(&owner, id, false).await.is_err());
}

use havoc_agent_protocol::Failure;
struct PreparationError {
    code: Failure,
    native: String,
}
impl PreparationError {
    fn admission(error: havoc_core::experiment::coordinator::AdmissionError) -> Self {
        use havoc_core::experiment::coordinator::AdmissionError;
        let code = match error {
            AdmissionError::Busy => Failure::Busy,
            AdmissionError::Rejected(_) => Failure::AuthorizationRequired,
            AdmissionError::Registry(_) => Failure::InternalError,
        };
        Self::new(code, error)
    }
    fn new(code: Failure, message: impl ToString) -> Self {
        Self {
            code,
            native: message.to_string(),
        }
    }
    fn snapshot(e: &havoc_core::snapshot::SnapshotError) -> Failure {
        use havoc_core::snapshot::SnapshotError::*;
        match e {
            Cancelled => Failure::PreparationCancelled,
            Deadline => Failure::DeadlineExceeded,
            _ => Failure::InternalError,
        }
    }
    fn mutation(e: havoc_core::mutation_plan::PlanError) -> Self {
        use havoc_core::{compatibility::ImportRestriction::*, mutation_plan::PlanError::*};
        let code = match &e {
            UnsupportedProject => Failure::UnsupportedProfile,
            Ineligible(StaleDependencies | DeclaredDependencies) => Failure::DependenciesRequired,
            Ineligible(_) => Failure::UnsupportedProfile,
            InvalidSelection => Failure::StalePlan,
            SnapshotMismatch => Failure::ProjectChanged,
            Cleanup => Failure::RecoveryRequired,
            Snapshot(e) => Self::snapshot(e),
            Edit(_) => Failure::InvalidInput,
            Registry(_) => Failure::InternalError,
        };
        Self::new(code, e)
    }
}

struct Admission<T> {
    id: ResourceId,
    task: tauri::async_runtime::JoinHandle<Result<T, PreparationError>>,
}
impl<T: Send + 'static> Admission<T> {
    async fn finish(self) -> Result<T, String> {
        self.task
            .await
            .map_err(|_| "Preparation interrupted.")?
            .map_err(|e| e.native)
    }
}
impl Lab {
    fn failed_preparation(&self, id: ResourceId, e: PreparationError) -> PreparationError {
        if let Origin::Agent(peer) = &self.origin
            && let Ok(mut failure) = peer.failure.lock()
        {
            *failure = Some((id, e.code));
        }
        e
    }
}

#[test]
fn diagnostics_deny_caller_paths() {
    assert!(serde_json::from_str::<DiagnosticRequest>("{}").is_ok());
    assert!(serde_json::from_str::<DiagnosticRequest>(r#"{"path":"other"}"#).is_err());
}
