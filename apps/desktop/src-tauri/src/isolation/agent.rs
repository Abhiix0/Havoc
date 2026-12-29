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
pub fn mcp_connection_status(window: WebviewWindow, broker: State<Broker>) -> Result<Status, ()> {
    main_only(&window)?;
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
    Ok(Status {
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
            (None, Operation::Status {}) => Ok(Reply::Paired {
                project_id: peer.binding.id.clone(),
            }),
        };
        let data = serde_json::to_vec(&Response {
            protocol_version: 1,
            request_id,
            result,
        })
        .ok()?;
        if data.len() > RESPONSE || !origin.valid(&project) {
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
