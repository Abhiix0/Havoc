use super::{IsolationState, Origin, Peer};
use crate::project::ProjectState;
use havoc_agent_protocol::*;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
            c.peer.revoked.store(true, Ordering::Release);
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
            peer.revoked.store(true, Ordering::Release);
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
            Request::parse(&data, request_id).ok()
        })
        .await
        .ok()??;
        if !origin.valid(&project) {
            return None;
        }
        let pending = {
            let broker = app.state::<Broker>();
            let b = broker.0.lock().ok()?;
            let c = b
                .connection
                .as_ref()
                .filter(|c| Arc::ptr_eq(&c.peer, peer))?;
            if let Some(start) = c.paired {
                *peer.expires.lock().ok()? = (Instant::now() + Duration::from_secs(900))
                    .min(start + Duration::from_secs(3600));
                None
            } else {
                Some(c.code.clone())
            }
        };
        let result = match (pending, request.operation) {
            (Some(code), Operation::Status {}) => Ok(Reply::PairingRequired { code }),
            (Some(_), _) => Err(Failure::PairingRequired),
            (None, op) => {
                let kind = match &op {
                    Operation::Status {} => "status",
                    Operation::Project(_) => "project",
                    Operation::Discover(_) => "discover",
                    Operation::PrepareMutation(_) | Operation::PrepareRuntime(_) => "preparation",
                    Operation::Review(_) => "review",
                    Operation::Cancel(_) => "cancel",
                    Operation::History(_) => "history",
                    Operation::Experiment(_) => "experiment",
                    Operation::Report(_) => "report",
                    Operation::Evidence(_) => "evidence",
                };
                tokio::select! { _=pipe.read_u8()=>return None, r=dispatch(app,peer,op)=>r }
                    .and_then(|mut body| {
                        let kind = match kind {
                            "experiment" if body.get("createdAt").is_some() => "recorded",
                            "evidence" if body.get("stage").is_some() => "stage",
                            "evidence" => "transition",
                            k => k,
                        };
                        body["type"] = json!(kind);
                        serde_json::from_value(body)
                            .map(|data| Reply::Data { data })
                            .map_err(|_| InternalError)
                    })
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
use serde_json::{Value, json};
fn summary(e: &Entry) -> Value {
    json!({"experimentId":e.plan.id(),"createdAt":e.created_at,"completedAt":e.completed_at,"lifecycle":e.lifecycle,"conclusion":e.conclusion,"interrupted":e.interrupted,"unresolvedResources":e.unresolved_resources})
}
fn clean(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.chars().any(char::is_control)
        && !s.contains([':', char::from(92)])
        && s.split('/').all(|v| !v.is_empty() && !v.starts_with('.'))
}
fn projection(row: ResolvedEvidence) -> Value {
    match row {
        ResolvedEvidence::Transition(t) => {
            let v = json!(t);
            json!({"sequence":v["sequence"],"observedAt":v["observedAt"],"lifecycle":v["lifecycle"]})
        }
        ResolvedEvidence::Stage(s) => {
            let v = json!(s);
            let e = &v["evidence"];
            let observation = &e["observation"];
            let mutation = &e["diff"]["mutation"];
            let identity=mutation["path"].as_str().filter(|p|clean(p)).map(|path|json!({"path":path,"id":mutation["id"],"operator":mutation["operator"],"location":mutation["location"]}));
            json!({"approvedFault":e["approvedFault"]["fault"],"mutation":identity,"stage":v["stage"],"evidenceId":v["evidenceId"],"recordedAt":v["recordedAt"],"verdict":e["verdict"],"durationMs":e["durationMs"],"completeness":e["completeness"],"cleanupVerified":e.get("cleanupVerified").unwrap_or(&observation["cleanupVerified"]),"runtimeVerdict":observation["verdict"],"metrics":observation["metrics"],"http":observation["http"],"restoration":e["restoration"],"timeline":observation["timeline"]})
        }
    }
}
async fn dispatch(app: &AppHandle, peer: &Arc<Peer>, op: Operation) -> Result<Value, Failure> {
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
            return current(&lab, peer, key);
        }
        if let Some((key, error)) = *peer.failure.lock().map_err(|_| InternalError)?
            && json!(key) == v.experiment_id
        {
            return Err(error);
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
                return Ok(json!({"experimentId":key,"cancelRequested":true}));
            }
            let key = lab.owned_operation(peer).ok_or(StalePlan)?;
            match op {
                Operation::Review(r) if lab.active.is_none() && json!(key) == r.plan_id => {
                    *peer.review.lock().map_err(|_| InternalError)? = Some(key);
                    current(&lab, peer, key)
                }
                Operation::Cancel(v) if json!(key) == v.experiment_id => {
                    lab.cancel_owned(peer, key, false)
                        .await
                        .map_err(|_| RecoveryRequired)?;
                    *peer.cancellation.lock().map_err(|_| InternalError)? = Some(key);
                    *peer.review.lock().map_err(|_| InternalError)? = None;
                    Ok(json!({"experimentId":key,"cancelRequested":true}))
                }
                _ => Err(StalePlan),
            }
        }
        Operation::PrepareMutation(_) | Operation::PrepareRuntime(_) => {
            if recovery {
                return Err(RecoveryRequired);
            }
            let host = app.state::<crate::lab::LabState>();
            let reserved = Instant::now();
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
            let inner = state.inner.clone();
            let owner = peer.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(120).saturating_sub(reserved.elapsed()))
                    .await;
                let mut lab = inner.lock().await;
                if lab.active.is_none() && lab.owned_operation(&owner) == Some(key) {
                    let _ = lab.cancel_owned(&owner, key, true).await;
                }
            });
            Ok(
                json!({"planId":key,"family":family,"state":"preparing","authorization":"required","reviewRequested":false}),
            )
        }

        Operation::Status {} => Ok(
            json!({"paired":true,"projectId":id,"recoveryRequired":recovery,"engineChecked":engine,"operation":state.inner.lock().await.owned_operation(peer)}),
        ),
        Operation::Project(_) => {
            let dependencies = state.wheels(&root).await.is_some();
            tauri::async_runtime::spawn_blocking(move||{
 let r=root.inspect();
 let entries:Vec<_>=r.entries.iter().filter(|e|matches!(e.kind,havoc_core::project::EntryKind::File)&&clean(&e.path)).filter_map(|e|havoc_core::runtime::Profile::from_entry(&e.path).map(|profile|json!({"path":e.path,"profile":profile}))).take(65).collect();
 json!({"projectId":id,"untrustedName":clean(&r.name).then_some(r.name),"entries":&entries[..entries.len().min(64)],"incomplete":!r.complete||entries.len()>64,"verifiedSelection":dependencies,"recoveryRequired":recovery,"engineChecked":engine})
 }).await.map_err(|_|InternalError)
        }
        Operation::Discover(d) => {
            let scope = serde_json::from_value(json!(d.scope)).map_err(|_| InvalidInput)?;
            let preference = serde_json::from_value(json!(d.runner)).map_err(|_| InvalidInput)?;
            let r = crate::project::discover_selected(&project, &state, id, scope, preference)
                .await
                .map_err(|_| InvalidInput)?
                .ok_or(SessionRevoked)?;
            let candidates:Vec<_>=r.discovery.candidates.iter().filter(|c|clean(&c.path)).take(64).map(|c|json!({"id":c.id,"language":c.language,"operator":c.operator,"path":c.path,"range":c.range,"location":c.location,"selectable":r.selectable_ids.contains(&c.id)})).collect();
            let profiles:Vec<_>=r.profiles.iter().map(|p|json!({"runner":p.runner,"state":p.state,"reason":p.reason,"extensions":p.extensions})).collect();
            Ok(
                json!({"profiles":profiles,"candidates":candidates,"incomplete":r.discovery.source.incomplete||r.discovery.source.rejected||r.discovery.truncated||candidates.len()!=r.discovery.candidates.len()}),
            )
        }
        op => {
            let registry = state
                .inner
                .lock()
                .await
                .registry
                .clone()
                .ok_or(IsolationUnavailable)?;
            tauri::async_runtime::spawn_blocking(move||{
 let (raw,reference,report)=match op{
 Operation::History(h)=>{
 let filter: havoc_core::experiment::history::HistoryFilter=serde_json::from_value(json!({"family":h.family})).map_err(|_|InvalidInput)?;
 let rows=registry.filtered_experiment_history(h.offset,filter.for_project(id.clone())).map_err(|_|InternalError)?;
 if rows.iter().any(|e|e.project_id.as_ref()!=Some(&id)){return Err(InternalError)}
 let limit=usize::from(h.limit);
 return Ok(json!({"rows":rows.iter().take(limit).map(summary).collect::<Vec<_>>(),"hasMore":rows.len()>limit}))
 }
 Operation::Experiment(v)=>(v.experiment_id,None,false),
 Operation::Report(v)=>(v.experiment_id,None,true),
 Operation::Evidence(v)=>(v.experiment_id,Some(v.reference),false),
 _=>return Err(InvalidInput)
 };
 let key=serde_json::from_value(json!(raw)).map_err(|_|InvalidInput)?;
 if !report&&reference.is_none(){
 let e=registry.experiment_detail(key).map_err(|_|NotFound)?.filter(|e|e.project_id.as_ref()==Some(&id)).ok_or(NotFound)?;
 return Ok(summary(&e))
 }
 let detail=registry.project_evidence(key,&id).map_err(|_|NotFound)?.ok_or(NotFound)?;
 if let Some(reference)=reference{
 let e:FindingEvidence=serde_json::from_value(json!(reference)).map_err(|_|InvalidInput)?;
 return e.resolve(&detail).map(projection).ok_or(NotFound)
 }
 let r=InvestigationReport::derive(&detail);
 let findings:Vec<_>=r.findings.iter().map(|f|json!({"id":f.id,"rule":f.rule,"category":f.category,"severity":f.severity,"confidence":f.confidence,"completeness":f.completeness,"interpretation":f.interpretation,"evidence":f.evidence,"limitation":f.limitation,"guidance":f.guidance,"location":f.location.as_ref().filter(|l|clean(&l.path))})).collect();
 Ok(json!({"experimentId":r.experiment_id,"ruleSetVersion":r.rule_set_version,"conclusion":r.recorded_conclusion,"outcome":r.execution_outcome,"completeness":r.completeness,"cleanup":r.cleanup,"unresolvedResources":r.unresolved_resources,"mutationScore":r.mutation_score,"findings":findings,"omitted":r.omitted,"limitations":r.limitations}))
 }).await.map_err(|_|InternalError)?
        }
    }
}

fn current(lab: &super::Lab, peer: &Arc<Peer>, key: super::ResourceId) -> Result<Value, Failure> {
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
    Ok(
        json!({"planId":key,"family":if runtime{"runtime"}else{"mutation"},"state":phase,"authorization":auth,"reviewRequested":review&&lab.active.is_none(),"lifecycle":recorded,
 "runtimeProgress":lab.runtime.progress.as_ref().map(|p|*p.borrow()),
 "mutationProgress":lab.mutations.progress.as_ref().map(|p|*p.borrow())}),
    )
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
