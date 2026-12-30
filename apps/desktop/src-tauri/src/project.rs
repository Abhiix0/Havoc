use havoc_core::project::{DiscoveryError, ProjectReport, ProjectRoot};
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{State, WebviewWindow, async_runtime};
use tauri_plugin_dialog::DialogExt;

#[derive(Clone, Default)]
pub struct ProjectState(Arc<Mutex<Session>>);

#[derive(Default)]
struct Session {
    selection: Option<Arc<ProjectRoot>>,
    generation: u64,
    busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectError {
    Busy,
    NoProject,
    NonLocalRoot,
    MissingRoot,
    NotDirectory,
    LinkedRoot,
    InaccessibleRoot,
    InspectionFailed,
    DifferentProject,
    MissingFile,
    ExcludedFile,
    UnsupportedFormat,
    BinaryText,
    OversizedFile,
    UnsafePath,
    ReadFailed,
}

impl From<DiscoveryError> for ProjectError {
    fn from(error: DiscoveryError) -> Self {
        match error {
            DiscoveryError::NonLocalRoot => Self::NonLocalRoot,
            DiscoveryError::MissingRoot => Self::MissingRoot,
            DiscoveryError::NotDirectory => Self::NotDirectory,
            DiscoveryError::LinkedRoot => Self::LinkedRoot,
            DiscoveryError::InaccessibleRoot => Self::InaccessibleRoot,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub root: Arc<ProjectRoot>,
    pub id: String,
    generation: u64,
}
impl Binding {
    pub fn current(&self, state: &ProjectState) -> bool {
        self.with_current(state, || ()).is_some()
    }
    pub(crate) fn with_current<T>(
        &self,
        state: &ProjectState,
        action: impl FnOnce() -> T,
    ) -> Option<T> {
        let s = state.lock().ok()?;
        (s.generation == self.generation
            && s.selection.as_ref().is_some_and(|r| {
                Arc::ptr_eq(r, &self.root) && r.project_id().as_ref() == Some(&self.id)
            }))
        .then(action)
    }
}

impl ProjectState {
    #[cfg(test)]
    pub(crate) fn with_root(root: ProjectRoot) -> Self {
        let state = Self::default();
        state
            .begin()
            .unwrap()
            .set_selection(Some(Arc::new(root)))
            .unwrap();
        state
    }
    pub(crate) fn binding(&self) -> Result<Binding, ProjectError> {
        let s = self.lock()?;
        if s.busy {
            return Err(ProjectError::Busy);
        }
        let root = s.selection.clone().ok_or(ProjectError::NoProject)?;
        Ok(Binding {
            id: root.project_id().ok_or(ProjectError::DifferentProject)?,
            root,
            generation: s.generation,
        })
    }

    pub(crate) fn selected_local(&self) -> Result<Arc<ProjectRoot>, ProjectError> {
        let session = self.lock()?;
        if session.busy {
            return Err(ProjectError::Busy);
        }
        session.selection.clone().ok_or(ProjectError::NoProject)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Session>, ProjectError> {
        self.0.lock().map_err(|_| ProjectError::InspectionFailed)
    }

    fn begin(&self) -> Result<Operation, ProjectError> {
        let mut session = self.lock()?;
        if session.busy {
            return Err(ProjectError::Busy);
        }
        session.busy = true;
        Ok(Operation {
            state: self.clone(),
            generation: session.generation,
        })
    }

    fn close(&self) -> Result<(), ProjectError> {
        let mut session = self.lock()?;
        session.generation = session
            .generation
            .checked_add(1)
            .ok_or(ProjectError::InspectionFailed)?;
        session.selection = None;
        Ok(())
    }
}

struct Operation {
    state: ProjectState,
    generation: u64,
}

impl Operation {
    fn is_current(&self) -> Result<bool, ProjectError> {
        Ok(self.state.lock()?.generation == self.generation)
    }

    fn set_selection(&self, selection: Option<Arc<ProjectRoot>>) -> Result<bool, ProjectError> {
        let mut session = self.state.lock()?;
        if session.generation != self.generation {
            return Ok(false);
        }
        session.generation = session
            .generation
            .checked_add(1)
            .ok_or(ProjectError::InspectionFailed)?;
        session.selection = selection;
        Ok(true)
    }

    fn selected(&self) -> Result<Arc<ProjectRoot>, ProjectError> {
        let session = self.state.lock()?;
        if session.generation != self.generation {
            return Err(ProjectError::NoProject);
        }
        session.selection.clone().ok_or(ProjectError::NoProject)
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if let Ok(mut session) = self.state.lock() {
            session.busy = false;
        }
    }
}

#[tauri::command]
pub async fn open_project(
    window: WebviewWindow,
    expected: Option<String>,
    isolation: State<'_, crate::isolation::IsolationState>,
    host: State<'_, crate::lab::LabState>,
    state: State<'_, ProjectState>,
) -> Result<Option<ProjectReport>, ProjectError> {
    if expected
        .as_deref()
        .is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(ProjectError::InspectionFailed);
    }
    isolation.change_project(|| Ok(())).await?;
    let operation = state.begin()?;
    let inspected = async_runtime::spawn_blocking(move || {
        let selection = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Open Project")
            .blocking_pick_folder();
        let Some(selection) = selection else {
            return Ok(None);
        };

        let path = selection
            .into_path()
            .map_err(|_| ProjectError::NonLocalRoot)?;
        let project = Arc::new(ProjectRoot::open(&path)?);
        let report = project.inspect();
        if expected.is_some() && expected != report.project_id {
            return Err(ProjectError::DifferentProject);
        }
        Ok::<_, ProjectError>(Some((project, report)))
    })
    .await
    .map_err(|_| ProjectError::InspectionFailed)??;
    let Some((project, report)) = inspected else {
        return Ok(None);
    };
    isolation
        .change_project(|| {
            if host.has_active().map_err(|_| ProjectError::Busy)? {
                return Err(ProjectError::Busy);
            }
            Ok(operation.set_selection(Some(project))?.then_some(report))
        })
        .await
}

#[tauri::command]
pub async fn refresh_project(
    state: State<'_, ProjectState>,
) -> Result<Option<ProjectReport>, ProjectError> {
    let operation = state.begin()?;
    let selected = operation.selected()?;
    async_runtime::spawn_blocking(move || {
        let report = selected.inspect();
        Ok(operation.is_current()?.then_some(report))
    })
    .await
    .map_err(|_| ProjectError::InspectionFailed)?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationDiscovery {
    pub(crate) profiles: Vec<havoc_core::compatibility::Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) runner: Option<&'static str>,
    #[serde(flatten)]
    pub(crate) discovery: havoc_core::mutation::Discovery,
    pub(crate) restriction: Option<havoc_core::mutation_plan::ImportRestriction>,
    pub(crate) selectable_ids: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preference {
    Unittest,
    NodeTest,
}

#[tauri::command]
pub async fn discover_project_mutations(
    preference: Option<Preference>,
    isolation: State<'_, crate::isolation::IsolationState>,
    project_id: String,
    scope: havoc_core::source::Scope,
    state: State<'_, ProjectState>,
) -> Result<Option<MutationDiscovery>, ProjectError> {
    discover_selected(&state, &isolation, project_id, scope, preference).await
}

pub(crate) async fn discover_selected(
    state: &ProjectState,
    isolation: &crate::isolation::IsolationState,
    project_id: String,
    scope: havoc_core::source::Scope,
    preference: Option<Preference>,
) -> Result<Option<MutationDiscovery>, ProjectError> {
    let operation = state.begin()?;
    let root = operation.selected()?;
    let (recovery, engine) = isolation.prerequisites().await;
    let wheels = isolation.wheels(&root).await;
    async_runtime::spawn_blocking(move || {
        if root.project_id().as_deref() != Some(project_id.as_str()) {
            return Err(ProjectError::DifferentProject);
        }
        let discovery =
            havoc_core::mutation::discover_scoped(&root, scope).map_err(ProjectError::from)?;
        let report = root.inspect();
        let mut python = havoc_core::compatibility::imported_eligibility(&report).err();
        let mut js = havoc_core::node_test::NodeTests::discover(&root, &report).err();
        let node = if let Some((selection, registry)) = wheels {
            let npm = selection.ready.review().ecosystem == "npm";
            let result = selection
                .ready
                .eligibility(&registry, &root, &selection.folder, &report)
                .err();
            if npm {
                js = result;
            } else {
                python = result;
            }
            npm
        } else {
            preference.map_or_else(
                || {
                    js.is_none()
                        || (python.is_some()
                            && js == Some(
                                havoc_core::compatibility::ImportRestriction::DeclaredDependencies,
                            ))
                },
                |p| matches!(p, Preference::NodeTest),
            )
        };
        let restriction = if node { js } else { python };
        let profiles = havoc_core::compatibility::profiles(&report, python, js, recovery, engine);
        let selectable_ids = discovery
            .candidates
            .iter()
            .filter(|candidate| {
                engine
                    && !recovery
                    && restriction.is_none()
                    && if node {
                        havoc_core::node_test::NodeTests::supports(
                            &candidate.path,
                            candidate.language,
                        )
                    } else {
                        candidate.language == havoc_core::source::Language::Python
                    }
            })
            .map(|candidate| candidate.id.clone())
            .collect();
        Ok(operation.is_current()?.then_some(MutationDiscovery {
            profiles,
            runner: node.then_some("nodeTest"),
            discovery,
            restriction,
            selectable_ids,
        }))
    })
    .await
    .map_err(|_| ProjectError::InspectionFailed)?
}

#[tauri::command]
pub async fn close_project(
    state: State<'_, ProjectState>,
    host: State<'_, crate::lab::LabState>,
    isolation: State<'_, crate::isolation::IsolationState>,
) -> Result<(), ProjectError> {
    isolation
        .change_project(|| {
            if host.has_active().map_err(|_| ProjectError::Busy)? {
                return Err(ProjectError::Busy);
            }
            state.close()
        })
        .await
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SourceRequest {
    project_id: String,
    path: String,
}

impl SourceRequest {
    fn read(self, root: &ProjectRoot) -> Result<havoc_core::source::Preview, ProjectError> {
        if self.project_id.len() != 64
            || root.project_id().as_deref() != Some(self.project_id.as_str())
        {
            return Err(ProjectError::DifferentProject);
        }
        havoc_core::source::preview(root, &self.path).map_err(ProjectError::from)
    }
}

impl From<havoc_core::source::PreviewError> for ProjectError {
    fn from(error: havoc_core::source::PreviewError) -> Self {
        use havoc_core::source::PreviewError;
        match error {
            PreviewError::MissingFile => ProjectError::MissingFile,
            PreviewError::ExcludedFile => ProjectError::ExcludedFile,
            PreviewError::UnsupportedFormat => ProjectError::UnsupportedFormat,
            PreviewError::BinaryText => ProjectError::BinaryText,
            PreviewError::OversizedFile => ProjectError::OversizedFile,
            PreviewError::UnsafePath => ProjectError::UnsafePath,
            PreviewError::ReadFailed => ProjectError::ReadFailed,
        }
    }
}

#[tauri::command]
pub async fn read_source(
    request: SourceRequest,
    state: State<'_, ProjectState>,
) -> Result<havoc_core::source::Preview, ProjectError> {
    let selected = state.selected_local()?;
    let session = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let result = request.read(&selected);
        let current = session.selected_local().map_err(|error| match error {
            ProjectError::NoProject => ProjectError::DifferentProject,
            other => other,
        })?;
        if !Arc::ptr_eq(&current, &selected) {
            return Err(ProjectError::DifferentProject);
        }
        result
    })
    .await
    .map_err(|_| ProjectError::InspectionFailed)?
}

#[cfg(test)]
#[test]
fn source_cannot_supply_a_root_or_stale_identity() {
    assert!(
        serde_json::from_str::<SourceRequest>(r#"{"projectId":"a","path":"test.py","root":"C:"}"#)
            .is_err()
    );
    let root = ProjectRoot::open(&std::env::current_dir().unwrap()).unwrap();
    let request = SourceRequest {
        project_id: "a".repeat(64),
        path: "test.py".into(),
    };
    assert!(matches!(
        request.read(&root),
        Err(ProjectError::DifferentProject)
    ));
}

#[cfg(test)]
#[test]
fn source_errors_keep_distinct_ipc_codes() {
    let root = ProjectRoot::open(&std::env::current_dir().unwrap()).unwrap();
    for (path, expected) in [
        ("../Cargo.toml", "unsafePath"),
        (".env", "excludedFile"),
        ("missing-preview-test.md", "missingFile"),
    ] {
        let request = SourceRequest {
            project_id: root.project_id().unwrap(),
            path: path.into(),
        };
        assert_eq!(
            serde_json::to_value(request.read(&root).unwrap_err()).unwrap(),
            expected
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_requires_a_native_selection_and_reservation_releases() {
        let state = ProjectState::default();
        let operation = state.begin().unwrap();
        assert_eq!(operation.selected().unwrap_err(), ProjectError::NoProject);
        assert_eq!(state.begin().err(), Some(ProjectError::Busy));
        drop(operation);
        assert!(state.begin().is_ok());
    }

    #[test]
    fn reopening_invalidates_generation_even_for_identical_capability() {
        let state = ProjectState::default();
        let root = Arc::new(ProjectRoot::open(&std::env::current_dir().unwrap()).unwrap());
        for expected in 1..=2 {
            let operation = state.begin().unwrap();
            assert!(operation.set_selection(Some(root.clone())).unwrap());
            assert!(!operation.is_current().unwrap());
            assert_eq!(state.lock().unwrap().generation, expected);
        }
        let binding = state.binding().unwrap();
        drop(state.begin().unwrap());
        assert!(binding.current(&state));
        assert_eq!(state.lock().unwrap().generation, 2);
        assert!(Arc::ptr_eq(&state.selected_local().unwrap(), &root));
        state.begin().unwrap().set_selection(Some(root)).unwrap();
        assert!(!binding.current(&state));
    }

    #[test]
    fn closing_invalidates_a_pending_native_operation() {
        let state = ProjectState::default();
        let operation = state.begin().unwrap();
        state.close().unwrap();
        assert!(!operation.is_current().unwrap());
        assert!(!operation.set_selection(None).unwrap());
        assert_eq!(operation.selected().unwrap_err(), ProjectError::NoProject);
        drop(operation);
        assert!(state.begin().unwrap().is_current().unwrap());
    }
}
