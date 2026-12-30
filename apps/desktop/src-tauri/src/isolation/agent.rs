use super::{IsolationState, Origin, Peer};
use crate::project::ProjectState;
use havoc_agent_protocol::*;
use std::{
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use uuid::Uuid;
#[cfg(windows)]
#[path = "../../../../../crates/havoc-mcp/src/transport.rs"]
mod transport;

#[derive(Default)]
pub struct Broker(Mutex<Control>);
#[derive(Default)]
struct Control {
    listener: Option<Uuid>,
    failed: bool,
    connection: Option<Connection>,
}
struct Connection {
    id: Uuid,
    code: String,
    peer: Arc<Peer>,
    paired: Option<Instant>,
}
impl Control {
    fn revoke(&mut self) {
        if let Some(c) = self.connection.take() {
            c.peer.revoke();
        }
    }
}
pub fn shutdown(app: &AppHandle) {
    if let Ok(mut b) = app.state::<Broker>().0.lock() {
        b.listener = None;
        b.revoke();
    }
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    state: &'static str,
    id: Option<String>,
    code: Option<String>,
    operation: Option<super::ResourceId>,
    family: Option<&'static str>,
    review: bool,
    executable: Option<String>,
    project: Option<String>,
}
fn main_only(window: &WebviewWindow) -> Result<(), ()> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(())
    }
}
#[tauri::command]
pub async fn mcp_connection_status(
    window: WebviewWindow,
    broker: State<'_, Broker>,
    state: State<'_, IsolationState>,
) -> Result<Status, ()> {
    main_only(&window)?;
    let lab = state.inner.lock().await;
    let b = broker.0.lock().map_err(|_| ())?;
    let c = b.connection.as_ref();
    let executable = std::env::current_exe().ok().and_then(|p| {
        let dir = p.parent()?;
        let release = dir.parent()?.join("release/havoc-mcp.exe");
        let path = if release.is_file() {
            release
        } else {
            dir.join("havoc-mcp.exe")
        };
        path.is_file().then(|| path.display().to_string())
    });
    let operation = c
        .filter(|c| c.paired.is_some())
        .and_then(|c| lab.owned_operation(&c.peer));
    let family = operation.map(|_| {
        if lab.runtime.prepared.is_some()
            || lab.runtime.preparing.is_some()
            || lab
                .active
                .as_ref()
                .is_some_and(|a| matches!(a.kind, super::ActiveKind::Runtime))
        {
            "runtime"
        } else {
            "mutation"
        }
    });
    let review = operation.is_some()
        && lab.active.is_none()
        && c.is_some_and(|c| c.peer.review.lock().is_ok_and(|r| *r == operation));
    Ok(Status {
        operation,
        family,
        review,
        state: match c {
            Some(c) if c.paired.is_some() => "paired",
            Some(_) => "pending",
            None if b.failed => "failed",
            None if b.listener.is_some() => "listening",
            None => "disabled",
        },
        id: c.map(|c| c.id.to_string()),
        code: c.filter(|c| c.paired.is_none()).map(|c| c.code.clone()),
        project: c.and_then(|c| {
            c.peer
                .binding
                .root
                .canonical_path()
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        }),
        executable,
    })
}
#[tauri::command]
pub fn mcp_set_enabled(
    window: WebviewWindow,
    app: AppHandle,
    broker: State<Broker>,
    enabled: bool,
) -> Result<(), ()> {
    main_only(&window)?;
    let mut b = broker.0.lock().map_err(|_| ())?;
    if !enabled {
        b.listener = None;
        b.failed = false;
        b.revoke();
        return Ok(());
    }
    if b.listener.is_some() {
        return Ok(());
    }
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(());
    }
    #[cfg(windows)]
    {
        let id = Uuid::new_v4();
        b.listener = Some(id);
        b.failed = false;
        tauri::async_runtime::spawn(async move {
            if listen(&app, id).await.is_err()
                && let Ok(mut b) = app.state::<Broker>().0.lock()
                && b.listener == Some(id)
            {
                b.revoke();
                b.listener = None;
                b.failed = true;
            }
        });
    }
    Ok(())
}
#[tauri::command]
pub fn mcp_pair(
    window: WebviewWindow,
    broker: State<Broker>,
    project: State<ProjectState>,
    id: String,
) -> Result<(), ()> {
    main_only(&window)?;
    let mut b = broker.0.lock().map_err(|_| ())?;
    let c = b
        .connection
        .as_mut()
        .filter(|c| c.id.to_string() == id && c.paired.is_none())
        .ok_or(())?;
    if !Origin::Agent(c.peer.clone()).valid(&project) {
        return Err(());
    }
    let now = Instant::now();
    c.paired = Some(now);
    *c.peer.expires.lock().map_err(|_| ())? = now + Duration::from_secs(900);
    Ok(())
}
fn renew(expiry: &mut Instant, paired: Instant, now: Instant) -> bool {
    let absolute = paired + Duration::from_secs(3600);
    if now >= *expiry || now >= absolute {
        return false;
    }
    *expiry = (now + Duration::from_secs(900)).min(absolute);
    true
}
#[test]
fn idle_and_absolute_deadlines_cannot_be_revived() {
    let start = Instant::now();
    let mut expiry = start + Duration::from_secs(900);
    let idle = expiry;
    assert!(!renew(&mut expiry, start, idle));
    for seconds in [890, 1780, 2670, 3560] {
        assert!(renew(
            &mut expiry,
            start,
            start + Duration::from_secs(seconds)
        ))
    }
    assert_eq!(expiry, start + Duration::from_secs(3600));
    let absolute = expiry;
    assert!(!renew(&mut expiry, start, absolute));
}
fn remove(
    window: WebviewWindow,
    broker: State<Broker>,
    id: String,
    paired: bool,
) -> Result<(), ()> {
    main_only(&window)?;
    let mut b = broker.0.lock().map_err(|_| ())?;
    if !b
        .connection
        .as_ref()
        .is_some_and(|c| c.id.to_string() == id && c.paired.is_some() == paired)
    {
        return Err(());
    }
    b.revoke();
    Ok(())
}
#[tauri::command]
pub fn mcp_reject(window: WebviewWindow, broker: State<Broker>, id: String) -> Result<(), ()> {
    remove(window, broker, id, false)
}
#[tauri::command]
pub fn mcp_revoke(window: WebviewWindow, broker: State<Broker>, id: String) -> Result<(), ()> {
    remove(window, broker, id, true)
}

#[cfg(windows)]
async fn listen(app: &AppHandle, id: Uuid) -> Result<(), ()> {
    let broker = app.state::<Broker>();
    let project = app.state::<ProjectState>();
    let state = app.state::<IsolationState>();
    let enabled = || broker.0.lock().is_ok_and(|b| b.listener == Some(id));
    while enabled() {
        let mut pipe = transport::listen().map_err(|_| ())?;
        tokio::select! {
        result=pipe.connect()=>result.map_err(|_|())?,
        _=async{while enabled(){tokio::time::sleep(Duration::from_millis(100)).await}}=>return Ok(())
        }
        transport::verify(&pipe, true).map_err(|_| ())?;
        if let Ok(binding) = project.binding() {
            let peer = Arc::new(Peer {
                binding,
                revoked: AtomicBool::new(false),
                admitted: Default::default(),
                cancellation: Default::default(),
                failure: Default::default(),
                review: Default::default(),
                expires: Mutex::new(Instant::now() + Duration::from_secs(120)),
            });
            let origin = Origin::Agent(peer.clone());
            {
                let mut b = broker.0.lock().map_err(|_| ())?;
                if b.listener != Some(id) {
                    return Ok(());
                }
                b.connection = Some(Connection {
                    id: Uuid::new_v4(),
                    code: format!("{:06}", Uuid::new_v4().as_u128() % 1000000),
                    peer: peer.clone(),
                    paired: None,
                });
            }
            tokio::select! {
            _=serve(app,&mut pipe,&peer)=>{},
            _=async{while origin.valid(&project){tokio::time::sleep(Duration::from_millis(100)).await;}}=>{}
            }
            peer.revoke();
            if let Ok(mut b) = broker.0.lock()
                && b.listener == Some(id)
            {
                b.revoke();
            }
            let mut lab = state.inner.lock().await;
            if let Some(plan) = lab.owned_operation(&peer) {
                let _ = lab.cancel_owned(&peer, plan, true).await;
            }
        }
        let _ = pipe.disconnect();
        drop(pipe);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}
#[cfg(windows)]
async fn serve(
    app: &AppHandle,
    pipe: &mut tokio::net::windows::named_pipe::NamedPipeServer,
    peer: &Arc<Peer>,
) -> Option<()> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        time::timeout,
    };
    let origin = Origin::Agent(peer.clone());
    let project = app.state::<ProjectState>();
    for request_id in 1..=u32::MAX {
        let first = pipe.read_u8().await.ok()?;
        let request = timeout(Duration::from_secs(3), async {
            let mut header = [first, 0, 0, 0];
            pipe.read_exact(&mut header[1..]).await.ok()?;
            let mut data = vec![0; length(header, REQUEST).ok()?];
            pipe.read_exact(&mut data).await.ok()?;
            Some(Request::parse(&data, request_id))
        })
        .await
        .ok()??;
        if !origin.valid(&project) {
            return None;
        }
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                let bytes = serde_json::to_vec(&Response {
                    protocol_version: VERSION,
                    request_id,
                    result: Err(error),
                })
                .ok()?;
                timeout(Duration::from_secs(3), async {
                    pipe.write_u32_le(bytes.len() as u32).await?;
                    pipe.write_all(&bytes).await
                })
                .await
                .ok()?
                .ok()?;
                return None;
            }
        };
        let pending = {
            let broker = app.state::<Broker>();
            let b = broker.0.lock().ok()?;
            let c = b
                .connection
                .as_ref()
                .filter(|c| Arc::ptr_eq(&c.peer, peer))?;
            if let Some(start) = c.paired {
                if !renew(&mut *peer.expires.lock().ok()?, start, Instant::now()) {
                    return None;
                }
                None
            } else {
                Some(c.code.clone())
            }
        };
        let result = match (pending, request.operation) {
            (Some(code), Operation::Status {}) => Ok(Reply::PairingRequired { code }),
            (Some(_), _) => Err(Failure::PairingRequired),
            (None, op) => {
                tokio::select! { _=pipe.read_u8()=>return None, r=dispatch(app,peer,op)=>r }.map(
                    |data| Reply::Data {
                        data: Box::new(data),
                    },
                )
            }
        };
        let mut data = serde_json::to_vec(&Response {
            protocol_version: VERSION,
            request_id,
            result,
        })
        .ok()?;
        if data.len() > RESPONSE {
            data = serde_json::to_vec(&Response {
                protocol_version: VERSION,
                request_id,
                result: Err(Failure::ResponseTooLarge),
            })
            .ok()?;
        }
        if !origin.valid(&project) {
            return None;
        }
        timeout(Duration::from_secs(3), async {
            pipe.write_u32_le(data.len() as u32).await?;
            pipe.write_all(&data).await
        })
        .await
        .ok()?
        .ok()?;
    }
    None
}

use super::{Entry, FindingEvidence, InvestigationReport, ResolvedEvidence};
use Failure::*;
use serde_json::json;
fn convert<T: serde::de::DeserializeOwned>(value: impl serde::Serialize) -> Result<T, Failure> {
    serde_json::from_value(serde_json::to_value(value).map_err(|_| InternalError)?)
        .map_err(|_| InternalError)
}
fn summary(e: &Entry) -> Result<Record, Failure> {
    Ok(Record {
        experiment_id: e.plan.id().to_string(),
        family: match e.plan.selection() {
            havoc_core::experiment::Selection::SourceMutation { .. } => "mutation",
            havoc_core::experiment::Selection::RuntimeFault { .. } => "runtime",
        }
        .into(),
        created_at: e.created_at,
        completed_at: e.completed_at,
        lifecycle: convert(&e.lifecycle)?,
        conclusion: convert(&e.conclusion)?,
        interrupted: e.interrupted,
        unresolved_resources: e.unresolved_resources,
    })
}
use havoc_agent_protocol::safe_relative as clean;
fn projection(row: ResolvedEvidence) -> Result<Data, Failure> {
    use havoc_core::experiment::observations::StageEvidence;
    match row {
        ResolvedEvidence::Transition(t) => Ok(Data::Transition(convert(t)?)),
        ResolvedEvidence::Stage(s) => {
            let mut stage = Stage {
                stage: s.stage,
                recorded_at: s.recorded_at,
                evidence_id: s.evidence_id,
                completeness: String::new(),
                verdict: None,
                duration_ms: None,
                cleanup_verified: None,
                mutation: None,
                approved_fault: None,
                runtime_verdict: None,
                metrics: None,
                http: None,
                restoration: None,
                timeline: None,
            };
            match s.evidence {
                StageEvidence::SourceMutation {
                    diff,
                    verdict,
                    duration_ms,
                    cleanup_verified,
                    completeness,
                    ..
                } => {
                    stage.completeness = convert(completeness)?;
                    stage.verdict = Some(convert(verdict)?);
                    stage.duration_ms = duration_ms;
                    stage.cleanup_verified = cleanup_verified;
                    if let Some(m) = diff.map(|d| d.mutation).filter(|m| clean(&m.path)) {
                        stage.mutation = Some(MutationIdentity {
                            id: m.id,
                            path: m.path,
                            location: convert(m.location)?,
                            operator: convert(m.operator)?,
                        });
                    }
                }
                StageEvidence::RuntimeFault {
                    approved_fault,
                    observation,
                    restoration,
                    completeness,
                } => {
                    stage.completeness = convert(completeness)?;
                    stage.approved_fault = convert(approved_fault.map(|a| a.fault))?;
                    stage.runtime_verdict = Some(convert(observation.verdict)?);
                    stage.cleanup_verified = observation.cleanup_verified;
                    stage.metrics = convert(observation.metrics)?;
                    stage.http = convert(observation.http)?;
                    stage.timeline = convert(observation.timeline)?;
                    stage.restoration = Some(convert(restoration)?);
                }
            }
            Ok(Data::Stage(Box::new(stage)))
        }
    }
}
fn cancellation(lab: &super::Lab, key: super::ResourceId) -> Result<Data, Failure> {
    let lifecycle = lab
        .registry
        .as_ref()
        .and_then(|r| r.latest_lifecycle(key).ok());
    let lifecycle: Option<Lifecycle> = convert(lifecycle)?;
    let terminal = lifecycle.as_ref().is_some_and(|l| l.state == "terminal");
    Ok(Data::Cancel(Cancellation {
        experiment_id: key.to_string(),
        cancel_requested: !terminal,
        lifecycle,
    }))
}
async fn dispatch(app: &AppHandle, peer: &Arc<Peer>, op: Operation) -> Result<Data, Failure> {
    let state = app.state::<IsolationState>();
    let project = app.state::<ProjectState>();
    let id = peer.binding.id.clone();
    let root = peer.binding.root.clone();
    let (recovery, engine) = state.prerequisites().await;
    let origin = Origin::Agent(peer.clone());
    if !origin.valid(&project) {
        return Err(SessionRevoked);
    }
    if let Operation::Experiment(v) = &op {
        let lab = state.inner.lock().await;
        if let Some(key) = lab
            .owned_operation(peer)
            .filter(|k| json!(k) == v.experiment_id)
        {
            return current(&lab, peer, key).map(Data::Experiment);
        }
        let last = *peer.admitted.lock().map_err(|_| InternalError)?;
        if let Some(plan) = last.filter(|p| p.id.to_string() == v.experiment_id) {
            let registry = lab.registry.as_ref().ok_or(IsolationUnavailable)?;
            let failure = peer
                .failure
                .lock()
                .map_err(|_| InternalError)?
                .filter(|(id, _)| *id == plan.id)
                .map(|(_, error)| error);
            // Failed preparation and discarded plans may have a lifecycle without a history entry.
            if failure.is_some()
                || plan.expired
                || registry
                    .experiment_detail(plan.id)
                    .map_err(|_| InternalError)?
                    .is_none()
            {
                let lifecycle: Option<Lifecycle> =
                    convert(registry.latest_lifecycle(plan.id).ok())?;
                let state = if plan.expired {
                    "expired"
                } else {
                    lifecycle.as_ref().map_or("unknown", |l| l.state.as_str())
                };
                return Ok(Data::Experiment(Live {
                    plan_id: v.experiment_id.clone(),
                    family: plan.family.into(),
                    state: state.into(),
                    authorization: "unavailable".into(),
                    review_requested: false,
                    plan_valid_ms: None,
                    lifecycle,
                    failure,
                    mutation_progress: None,
                    runtime_progress: None,
                }));
            }
        }
    }
    match op {
        Operation::Review(_) | Operation::Cancel(_) => {
            let mut lab = state.inner.lock().await;
            if !origin.valid(&project) {
                return Err(SessionRevoked);
            }
            if let Operation::Cancel(v) = &op
                && let Some(key) = *peer.cancellation.lock().map_err(|_| InternalError)?
                && json!(key) == v.experiment_id
            {
                return cancellation(&lab, key);
            }
            let key = lab.owned_operation(peer).ok_or(StalePlan)?;
            match op {
                Operation::Review(r)
                    if lab.active.is_none() && peer.reviewable(key) && json!(key) == r.plan_id =>
                {
                    *peer.review.lock().map_err(|_| InternalError)? = Some(key);
                    current(&lab, peer, key).map(Data::Review)
                }
                Operation::Cancel(v) if json!(key) == v.experiment_id => {
                    lab.cancel_owned(peer, key, false)
                        .await
                        .map_err(|_| RecoveryRequired)?;
                    *peer.cancellation.lock().map_err(|_| InternalError)? = Some(key);
                    *peer.review.lock().map_err(|_| InternalError)? = None;
                    cancellation(&lab, key)
                }
                _ => Err(StalePlan),
            }
        }
        Operation::PrepareMutation(_) | Operation::PrepareRuntime(_) => {
            if recovery {
                return Err(RecoveryRequired);
            }
            let host = app.state::<crate::lab::LabState>();

            let (key, family) = match op {
                Operation::PrepareMutation(m) => {
                    let ids = m.selected_ids;
                    let discovery = match m.runner {
                        havoc_agent_protocol::Runner::NodeTest {} => None,
                        havoc_agent_protocol::Runner::Unittest { discovery } => Some(
                            serde_json::from_value(json!(discovery)).map_err(|_| InvalidInput)?,
                        ),
                    };
                    let admission = super::mutations::prepare_imported_job(
                        origin,
                        &host,
                        &state,
                        project.inner().clone(),
                        root,
                        super::mutations::ImportedSelection {
                            discovery,
                            source_scope: serde_json::from_value(json!(m.scope))
                                .map_err(|_| InvalidInput)?,
                            selected: ids,
                        },
                    )
                    .await
                    .map_err(|e| e.code)?;
                    (admission.id, "mutation")
                }
                Operation::PrepareRuntime(r) => {
                    let mut config = json!(r);
                    let fault = config
                        .as_object_mut()
                        .ok_or(InvalidInput)?
                        .remove("fault")
                        .ok_or(InvalidInput)?;
                    config["projectId"] = json!(id);
                    let request =
                        serde_json::from_value(json!({"application":config,"fault":fault}))
                            .map_err(|_| InvalidInput)?;
                    let admission =
                        super::runtime_lab::prepare_job(request, &project, &host, &state, origin)
                            .await
                            .map_err(|e| e.code)?;
                    (admission.id, "runtime")
                }
                _ => unreachable!(),
            };
            let deadline = peer.deadline(key).ok_or(InternalError)?;
            let inner = state.inner.clone();
            let owner = peer.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep_until(deadline.into()).await;
                let mut lab = inner.lock().await;
                if lab.owned_operation(&owner) == Some(key)
                    && (lab.active.is_none()
                        || lab.mutations.preparing == Some(key)
                        || lab.runtime.preparing == Some(key))
                {
                    if let Ok(mut last) = owner.admitted.lock()
                        && let Some(plan) = last.as_mut().filter(|p| p.id == key)
                    {
                        plan.expired = true;
                    }
                    let _ = lab.cancel_owned(&owner, key, true).await;
                }
            });
            Ok(Data::Preparation(Live {
                plan_id: key.to_string(),
                family: family.into(),
                state: "preparing".into(),
                authorization: "required".into(),
                review_requested: false,
                failure: None,
                plan_valid_ms: Some(remaining(deadline)),
                lifecycle: None,
                mutation_progress: None,
                runtime_progress: None,
            }))
        }
        Operation::Status {} => Ok(Data::Status(havoc_agent_protocol::Connection {
            paired: true,
            project_id: id,
            recovery_required: recovery,
            engine_checked: engine,
            operation: state
                .inner
                .lock()
                .await
                .owned_operation(peer)
                .map(|k| k.to_string()),
        })),
        Operation::Project(_) => {
            let dependencies = state.wheels(&root).await.is_some();
            tauri::async_runtime::spawn_blocking(move || {
                let r = root.inspect();
                let mut entries = Vec::new();
                let mut incomplete = !r.complete;
                for e in r
                    .entries
                    .iter()
                    .filter(|e| matches!(e.kind, havoc_core::project::EntryKind::File))
                {
                    if let Some(profile) = havoc_core::runtime::Profile::from_entry(&e.path) {
                        if entries.len() == 64 || !clean(&e.path) {
                            incomplete = true;
                            continue;
                        }
                        entries.push(File {
                            path: e.path.clone(),
                            profile: convert(profile)?,
                        })
                    }
                }
                Ok(Data::Project(ProjectData {
                    project_id: id,
                    untrusted_name: clean(&r.name).then_some(r.name),
                    entries,
                    incomplete,
                    verified_selection: dependencies,
                    recovery_required: recovery,
                    engine_checked: engine,
                }))
            })
            .await
            .map_err(|_| InternalError)?
        }
        Operation::Discover(d) => {
            let scope = serde_json::from_value(json!(d.scope)).map_err(|_| InvalidInput)?;
            let preference = serde_json::from_value(json!(d.runner)).map_err(|_| InvalidInput)?;
            let r = crate::project::discover_selected(&project, &state, id, scope, preference)
                .await
                .map_err(|_| InvalidInput)?
                .ok_or(SessionRevoked)?;
            let candidates = r
                .discovery
                .candidates
                .iter()
                .filter(|c| clean(&c.path))
                .take(64)
                .map(|c| {
                    Ok(Candidate {
                        id: c.id.clone(),
                        language: convert(c.language)?,
                        operator: convert(c.operator)?,
                        path: c.path.clone(),
                        range: convert(&c.range)?,
                        location: convert(c.location)?,
                        selectable: r.selectable_ids.contains(&c.id),
                    })
                })
                .collect::<Result<Vec<_>, Failure>>()?;
            let profiles = r
                .profiles
                .iter()
                .map(|p| {
                    Ok(Support {
                        runner: p.runner.into(),
                        state: convert(p.state)?,
                        reason: p.reason.into(),
                        extensions: p.extensions.into(),
                    })
                })
                .collect::<Result<Vec<_>, Failure>>()?;
            Ok(Data::Discover(DiscoveryData {
                profiles,
                incomplete: r.discovery.source.incomplete
                    || r.discovery.source.rejected
                    || r.discovery.truncated
                    || candidates.len() != r.discovery.candidates.len(),
                candidates,
            }))
        }
        op => {
            let registry = state
                .inner
                .lock()
                .await
                .registry
                .clone()
                .ok_or(IsolationUnavailable)?;
            tauri::async_runtime::spawn_blocking(move || {
                let (raw, reference, report) = match op {
                    Operation::History(h) => {
                        let filter: havoc_core::experiment::history::HistoryFilter =
                            serde_json::from_value(json!({"family":h.family}))
                                .map_err(|_| InvalidInput)?;
                        let rows = registry
                            .filtered_experiment_history(h.offset, filter.for_project(id.clone()))
                            .map_err(|_| InternalError)?;
                        if rows.iter().any(|e| e.project_id.as_ref() != Some(&id)) {
                            return Err(InternalError);
                        }
                        let limit = usize::from(h.limit);
                        return Ok(Data::History(Page {
                            rows: rows
                                .iter()
                                .take(limit)
                                .map(summary)
                                .collect::<Result<_, _>>()?,
                            has_more: rows.len() > limit,
                        }));
                    }
                    Operation::Experiment(v) => (v.experiment_id, None, false),
                    Operation::Report(v) => (v.experiment_id, None, true),
                    Operation::Evidence(v) => (v.experiment_id, Some(v.reference), false),
                    _ => return Err(InvalidInput),
                };
                let key = serde_json::from_value(json!(raw)).map_err(|_| InvalidInput)?;
                if !report && reference.is_none() {
                    let e = registry
                        .experiment_detail(key)
                        .map_err(|_| NotFound)?
                        .filter(|e| e.project_id.as_ref() == Some(&id))
                        .ok_or(NotFound)?;
                    return summary(&e).map(Data::Recorded);
                }
                let detail = registry
                    .project_evidence(key, &id)
                    .map_err(|_| NotFound)?
                    .ok_or(NotFound)?;
                if let Some(reference) = reference {
                    let e: FindingEvidence =
                        serde_json::from_value(json!(reference)).map_err(|_| InvalidInput)?;
                    return projection(e.resolve(&detail).ok_or(NotFound)?);
                }
                let r = InvestigationReport::derive(&detail);
                let findings = r
                    .findings
                    .into_iter()
                    .map(|f| {
                        Ok(Finding {
                            id: f.id,
                            rule: convert(f.rule)?,
                            category: convert(f.category)?,
                            severity: convert(f.severity)?,
                            confidence: convert(f.confidence)?,
                            completeness: convert(f.completeness)?,
                            interpretation: f.interpretation.into(),
                            evidence: convert(f.evidence)?,
                            limitation: f.limitation.into(),
                            guidance: convert(f.guidance)?,
                            location: convert(f.location.filter(|l| clean(&l.path)))?,
                        })
                    })
                    .collect::<Result<Vec<_>, Failure>>()?;
                Ok(Data::Report(Investigation {
                    experiment_id: r.experiment_id.to_string(),
                    rule_set_version: r.rule_set_version,
                    conclusion: convert(r.recorded_conclusion)?,
                    outcome: convert(r.execution_outcome)?,
                    completeness: convert(r.completeness)?,
                    cleanup: convert(r.cleanup)?,
                    unresolved_resources: r.unresolved_resources,
                    mutation_score: convert(r.mutation_score)?,
                    findings,
                    omitted: r.omitted,
                    limitations: r.limitations.into_iter().map(String::from).collect(),
                }))
            })
            .await
            .map_err(|_| InternalError)?
        }
    }
}

fn remaining(deadline: Instant) -> u64 {
    deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u64
}

fn current(lab: &super::Lab, peer: &Arc<Peer>, key: super::ResourceId) -> Result<Live, Failure> {
    let runtime = lab.runtime.prepared.is_some()
        || lab.runtime.preparing == Some(key)
        || lab
            .active
            .as_ref()
            .is_some_and(|a| matches!(a.kind, super::ActiveKind::Runtime));
    let preparing = lab.runtime.preparing == Some(key) || lab.mutations.preparing == Some(key);
    let auth = if runtime {
        json!(
            lab.runtime
                .approvals
                .state(key)
                .map_err(|_| InternalError)?
        )
    } else {
        json!(
            lab.mutations
                .approvals
                .state(key)
                .map_err(|_| InternalError)?
        )
    };
    let review = *peer.review.lock().map_err(|_| InternalError)? == Some(key);
    let lifecycle = lab
        .registry
        .as_ref()
        .and_then(|r| r.latest_lifecycle(key).ok());
    let cancelling = lab.active.as_ref().is_some_and(|a| *a.cancel.borrow());
    let recorded = json!(lifecycle);
    let phase = match recorded["state"].as_str() {
        Some(s @ ("terminal" | "cleaningUp")) => s,
        _ if cancelling => "cancelling",
        _ if preparing => "preparing",
        Some(s) if lab.active.is_some() => s,
        _ if lab.active.is_some() => "unknown",
        _ if auth == "approved" => "awaitingStart",
        _ if auth == "expired" => "expired",
        _ if review => "awaitingAuthorization",
        _ => "awaitingReview",
    };
    Ok(Live {
        plan_id: key.to_string(),
        family: if runtime { "runtime" } else { "mutation" }.into(),
        state: phase.into(),
        failure: None,
        review_requested: review && lab.active.is_none() && auth == "required",
        authorization: convert(auth)?,
        plan_valid_ms: peer
            .deadline(key)
            .filter(|_| preparing || lab.active.is_none())
            .map(remaining),
        lifecycle: convert(recorded)?,
        runtime_progress: convert(lab.runtime.progress.as_ref().map(|p| *p.borrow()))?,
        mutation_progress: convert(lab.mutations.progress.as_ref().map(|p| *p.borrow()))?,
    })
}

#[test]
fn evidence_locations_are_relative() {
    assert!(clean("src/service.py"));
    for path in [
        "../canary",
        "/root",
        "D:/canary",
        "a\\canary",
        "a/.env",
        "a//b",
        "secret\n",
    ] {
        assert!(!clean(path))
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use havoc_core::experiment::observations::{Observation, StageEvidence};

    fn evidence(data: serde_json::Value) -> serde_json::Value {
        let evidence: StageEvidence = serde_json::from_value(data).unwrap();
        let data = projection(ResolvedEvidence::Stage(Box::new(Observation {
            evidence_id: "stage-1".into(),
            stage: 1,
            recorded_at: 2,
            evidence,
        })))
        .unwrap();
        let response = Response {
            protocol_version: VERSION,
            request_id: 1,
            result: Ok(Reply::Data {
                data: Box::new(data),
            }),
        };
        let bytes = serde_json::to_vec(&response).unwrap();
        let op = Operation::Evidence(Evidence {
            experiment_id: "fixture".into(),
            reference: Reference {
                kind: Kind::Stage,
                index: 1,
            },
        });
        let parsed = Response::parse(&bytes, 1, &op).unwrap();
        assert!(!String::from_utf8(bytes).unwrap().contains("CANARY"));
        json!(parsed.result.unwrap())["data"].take()
    }
    #[test]
    fn source_observation_omits_assertions_and_source() {
        let mut row = json!({"family":"sourceMutation","assertion":"CANARY","durationMs":12,"exitCode":0,"cleanupVerified":true,"completeness":"complete","verdict":"survived",
 "diff":{"changedHash":"CANARY","mutation":{"id":"edit","path":"subject.py","language":"python","operator":"arithmetic","sourceHash":"CANARY","range":{"start":1,"end":2},"location":{"line":6,"column":18},"original":"CANARY","replacement":"CANARY"}}});
        let safe = evidence(row.clone());
        assert_eq!(safe["mutation"]["id"], "edit");
        assert_eq!(safe["mutation"]["location"]["line"], 6);
        assert_eq!(safe["verdict"], "survived");
        row["diff"]["mutation"]["path"] = json!("C:/CANARY");
        assert!(evidence(row)["mutation"].is_null());
    }
    #[test]
    fn partial_runtime_stage_does_not_claim_recovery() {
        let safe = evidence(
            json!({"family":"runtimeFault","approvedFault":{"fault":"malformedBody","requests":[2],"delayMs":0,"restoreService":false},"observation":{"verdict":"inconclusive","timeline":null,"metrics":null,"cleanupVerified":null},"restoration":"unverified","completeness":"partial"}),
        );
        assert_eq!(safe["approvedFault"], "malformedBody");
        assert_eq!(safe["runtimeVerdict"], "inconclusive");
        assert_eq!(safe["restoration"], "unverified");
        assert!(safe["cleanupVerified"].is_null());
    }
}
