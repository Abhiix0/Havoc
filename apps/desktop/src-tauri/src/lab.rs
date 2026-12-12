use havoc_core::{
    baseline::{Baseline, BaselineSnapshot, Scenario, start_fixture},
    execution::{ExecutionError, RunId},
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Manager, RunEvent, State, async_runtime};

#[derive(Clone, Default)]
pub struct LabState(Arc<Mutex<Session>>);

#[derive(Default)]
struct Session {
    next_id: u32,
    current: Option<(RunId, Arc<Baseline>)>,
    shutting_down: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LabError {
    Busy,
    UnknownRun,
    Finished,
    ShuttingDown,
    Unavailable,
    Fixture(ExecutionError),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRequest {
    scenario: Scenario,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    id: u32,
}

#[derive(Serialize)]
pub struct FixtureOption {
    id: Scenario,
    label: &'static str,
}

impl LabState {
    fn lock(&self) -> Result<MutexGuard<'_, Session>, LabError> {
        self.0.lock().map_err(|_| LabError::Unavailable)
    }

    fn start(&self, scenario: Scenario) -> Result<Arc<Baseline>, LabError> {
        let mut session = self.lock()?;
        if session.shutting_down {
            return Err(LabError::ShuttingDown);
        }
        if session
            .current
            .as_ref()
            .is_some_and(|(_, run)| !run.is_finished())
        {
            return Err(LabError::Busy);
        }
        let id = RunId(
            session
                .next_id
                .checked_add(1)
                .ok_or(LabError::Unavailable)?,
        );
        let run = Arc::new(start_fixture(id, scenario).map_err(LabError::Fixture)?);
        session.next_id = id.0;
        session.current = Some((id, Arc::clone(&run)));
        Ok(run)
    }

    pub(crate) fn has_active(&self) -> Result<bool, LabError> {
        Ok(self
            .lock()?
            .current
            .as_ref()
            .is_some_and(|(_, run)| !run.is_finished()))
    }

    fn run(&self, id: RunId) -> Result<Arc<Baseline>, LabError> {
        self.lock()?
            .current
            .as_ref()
            .filter(|(current, _)| *current == id)
            .map(|(_, run)| Arc::clone(run))
            .ok_or(LabError::UnknownRun)
    }

    fn cancel(&self, id: RunId) -> Result<Arc<Baseline>, LabError> {
        let run = self.run(id)?;
        if run.is_finished() {
            return Err(LabError::Finished);
        }
        run.cancel();
        Ok(run)
    }

    fn shutdown(&self) -> Result<(bool, Option<Arc<Baseline>>), LabError> {
        let mut session = self.lock()?;
        let running = session
            .current
            .as_ref()
            .filter(|(_, run)| !run.is_finished());
        let pending = running.is_some();
        let waiter = if session.shutting_down {
            None
        } else {
            running.map(|(_, run)| Arc::clone(run))
        };
        session.shutting_down = true;
        if let Some(run) = &waiter {
            run.cancel();
        }
        Ok((pending, waiter))
    }
}

#[tauri::command]
pub fn list_lab_fixtures() -> [FixtureOption; 7] {
    Scenario::ALL.map(|id| FixtureOption {
        id,
        label: id.label(),
    })
}

#[tauri::command]
pub async fn start_lab_fixture(
    request: StartRequest,
    state: State<'_, LabState>,
    app: AppHandle,
) -> Result<BaselineSnapshot, LabError> {
    let state = state.inner().clone();
    let run = async_runtime::spawn_blocking(move || {
        app.state::<crate::isolation::IsolationState>()
            .start_host(|| state.start(request.scenario))
    })
    .await
    .map_err(|_| LabError::Unavailable)??;
    Ok(run.snapshot())
}

#[tauri::command]
pub async fn get_lab_run(
    request: RunRequest,
    state: State<'_, LabState>,
) -> Result<BaselineSnapshot, LabError> {
    Ok(state.run(RunId(request.id))?.snapshot())
}

#[tauri::command]
pub async fn cancel_lab_run(
    request: RunRequest,
    state: State<'_, LabState>,
) -> Result<BaselineSnapshot, LabError> {
    Ok(state.cancel(RunId(request.id))?.snapshot())
}

pub fn on_event(app: &AppHandle, event: RunEvent) {
    let RunEvent::ExitRequested { api, code, .. } = event else {
        return;
    };
    let Ok((pending, waiter)) = app.state::<LabState>().shutdown() else {
        return;
    };
    if pending {
        api.prevent_exit();
    }
    if let Some(run) = waiter {
        let app = app.clone();
        async_runtime::spawn(async move {
            let _ = run.wait().await;
            app.exit(code.unwrap_or(0));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havoc_core::baseline::BaselineOutcome;

    #[test]
    fn only_accepts_fixture_requests_without_execution_inputs() {
        assert!(serde_json::from_str::<StartRequest>(r#"{"scenario":"success"}"#).is_ok());
        assert!(serde_json::from_str::<StartRequest>(r#"{"scenario":"project"}"#).is_err());
        assert!(
            serde_json::from_str::<StartRequest>(
                r#"{"scenario":"success","args":["from-project"]}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<StartRequest>(
                r#"{"scenario":"success","workingDirectory":"project"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<StartRequest>(
                r#"{"scenario":"success","executable":"project.exe"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<StartRequest>(r#"{"scenario":"success","environment":{}}"#)
                .is_err()
        );
    }

    #[tokio::test]
    async fn restricts_concurrent_starts_and_scopes_cancellation_to_the_active_id() {
        let state = LabState::default();
        let first = state.start(Scenario::Delayed).unwrap();
        let id = first.snapshot().run.id;
        assert_eq!(state.start(Scenario::Success).err(), Some(LabError::Busy));
        assert_eq!(state.cancel(RunId(999)).err(), Some(LabError::UnknownRun));
        assert_eq!(state.run(RunId(999)).err(), Some(LabError::UnknownRun));
        let cancelled = state.cancel(id).unwrap().wait().await;
        assert_eq!(cancelled.outcome, Some(BaselineOutcome::Cancelled));
        assert_eq!(state.cancel(id).err(), Some(LabError::Finished));
        let second = state.start(Scenario::Success).unwrap();
        assert_ne!(second.snapshot().run.id, id);
        assert_eq!(state.run(id).err(), Some(LabError::UnknownRun));
        second.cancel();
        let _ = second.wait().await;
    }

    #[tokio::test]
    async fn shutdown_blocks_new_runs_and_requests_cleanup_once() {
        let state = LabState::default();
        let _run = state.start(Scenario::Delayed).unwrap();
        let (pending, waiter) = state.shutdown().unwrap();
        assert!(pending && waiter.is_some());
        assert!(state.shutdown().unwrap().1.is_none());
        assert_eq!(
            state.start(Scenario::Success).err(),
            Some(LabError::ShuttingDown)
        );
        assert_eq!(
            waiter.unwrap().wait().await.outcome,
            Some(BaselineOutcome::Cancelled)
        );
        assert!(!state.shutdown().unwrap().0);
    }
}
