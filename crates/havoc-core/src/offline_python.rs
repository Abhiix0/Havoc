//! Fixed offline installer input preparation and single-use native authorization.
use super::*;
use crate::{
    dependency_lock::{CapturedInputs, LockError, bundle::ExpectedFile},
    dependency_provisioning::{Authorizations, Plan},
    project::ProjectRoot,
    safety::{ProjectScope, ScopeKind},
    source::hash,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Serialize)]
pub struct Review {
    pub resource: ResourceId,
    pub project: String,
    pub manifest_sha256: String,
    pub lock_sha256: String,
    pub version: String,
    pub ecosystem: &'static str,
    pub mapping: Option<String>,
    pub image: &'static str,
    pub image_id: &'static str,
    pub platform: &'static str,
    pub roots: Vec<String>,
    pub artifacts: BTreeMap<String, String>,
    pub expanded_bytes: u64,
    pub input_digest: String,
}

pub struct Prepared {
    review: Review,
    plan: Plan,
    snapshot: crate::safety::SnapshotIdentity,
    input: [u8; 32],
    inventory: BTreeMap<String, ExpectedFile>,
    approvals: Authorizations,
}
pub struct Authorized(Prepared, std::time::Instant);

impl Prepared {
    pub fn remaining(&self) -> Duration {
        self.plan.remaining()
    }
    pub fn review(&self) -> &Review {
        &self.review
    }
    pub fn authorize(self) -> Result<Authorized, IsolationError> {
        self.approvals.record_native_approval(&self.plan)?;
        Ok(Authorized(
            self,
            std::time::Instant::now() + crate::safety::APPROVAL_TTL,
        ))
    }
}
impl Authorized {
    pub fn remaining(&self) -> Duration {
        self.0
            .remaining()
            .min(self.1.saturating_duration_since(Instant::now()))
    }
    pub fn review(&self) -> &Review {
        self.0.review()
    }
    pub(super) fn work(self) -> Result<ProvisioningWork, IsolationError> {
        let p = self.0;
        Ok(ProvisioningWork {
            node: p.review.ecosystem == "npm",
            resource: p.review.resource,
            snapshot: p.snapshot,
            input_digest: p.input,
            inventory: p.inventory,
            permit: p.approvals.consume(&p.plan)?,
        })
    }
    pub async fn start(
        self,
        docker: &Docker,
        registry: &Registry,
        cancel: watch::Receiver<bool>,
    ) -> FixtureResult {
        let id = self.review().resource;
        match self.work() {
            Ok(work) => docker.provision_dependencies(registry, work, cancel).await,
            Err(error) => docker.finish(registry, id, Err(error)).await,
        }
    }
}

pub enum Preparation {
    ApprovalRequired(Box<Prepared>),
    Ready(Box<Ready>),
}

pub struct Ready {
    review: Review,
    identity: DependencyIdentity,
}
impl Ready {
    pub fn eligibility(
        &self,
        registry: &Registry,
        project: &ProjectRoot,
        folder: &ProjectRoot,
        report: &crate::project::ProjectReport,
    ) -> Result<(), crate::compatibility::ImportRestriction> {
        if self.review.ecosystem == "npm" {
            crate::node_test::NodeTests::inspect(project, report, true)?;
        }
        let config = self.runner(crate::unittest::Discovery::ProjectRoot, folder);
        let (binding, folder) = config
            .wheels
            .ok_or(crate::compatibility::ImportRestriction::StaleDependencies)?;
        binding.verify(registry, project, project, report, folder)
    }
    pub async fn remove(&self, docker: &Docker, registry: &Registry) -> Result<(), IsolationError> {
        registry.retire_payload(self.review.resource, &self.identity)?;
        docker.recover(registry, self.review.resource).await
    }

    pub fn runner<'a>(
        &self,
        discovery: crate::unittest::Discovery,
        folder: &'a ProjectRoot,
    ) -> crate::compatibility::Runner<'a> {
        crate::compatibility::Runner {
            node: self.review.ecosystem == "npm",
            discovery,
            wheels: Some((
                crate::compatibility::WheelBinding {
                    project: self.review.project.clone(),
                    manifest: self.review.manifest_sha256.clone(),
                    lock: self.review.lock_sha256.clone(),
                    version: self.review.version.clone(),
                    mapping: self.review.mapping.clone(),
                    adapter: if self.review.ecosystem == "npm" {
                        "node-test-v1"
                    } else {
                        "python-unittest-v1"
                    }
                    .into(),
                    identity: self.identity.clone(),
                },
                folder,
            )),
        }
    }
    pub fn review(&self) -> &Review {
        &self.review
    }
    pub fn payload_digest(&self) -> &str {
        &self.identity.payload_digest
    }
}

pub async fn prepare(
    docker: &Docker,
    registry: &Registry,
    project: &ProjectRoot,
    folder: &ProjectRoot,
    cancel: &watch::Receiver<bool>,
) -> Result<Preparation, IsolationError> {
    if !registry.pending()?.is_empty() {
        return Err(IsolationError::Cleanup);
    }
    if *cancel.borrow() {
        return Err(LockError::Cancelled.into());
    }
    let project = (
        project.project_id().ok_or(IsolationError::Ownership)?,
        project,
    );
    let captured = CapturedInputs::capture(project.1, folder)?;
    let inventory = captured.inventory(|| *cancel.borrow())?;
    docker.engine().await?;
    let image = docker
        .image(&ImageIdentity {
            reference: FIXTURE_IMAGE.into(),
            id: FIXTURE_IMAGE_ID.into(),
        })
        .await?;
    let versions = image["Config"]["Env"]
        .as_array()
        .ok_or(IsolationError::ImageMismatch)?
        .iter()
        .filter_map(|value| value.as_str()?.strip_prefix("PYTHON_VERSION="))
        .collect::<Vec<_>>();
    let [python] = versions.as_slice() else {
        return Err(IsolationError::ImageMismatch);
    };
    let roots = captured
        .roots
        .iter()
        .map(|(name, version)| format!("{name}=={version}"))
        .collect::<Vec<_>>();
    let mut artifacts = BTreeMap::new();
    let wheels = captured
        .lock
        .wheels
        .iter()
        .map(|(name, w)| {
            artifacts.insert(w.filename.clone(), w.sha256.clone());
            serde_json::json!({"name":name,"version":w.version,"sha256":w.sha256})
        })
        .collect::<Vec<_>>();
    let members = inventory
        .iter()
        .map(|(path, file)| (path, file.size, file.sha256))
        .collect::<Vec<_>>();
    let platform = "linux/amd64";
    let manifest_sha256 = captured.lock.manifest_sha256().to_owned();
    let lock_sha256 = captured.lock.lock_sha256().to_owned();
    let canonical = serde_json::to_vec(&(
        "havoc/python/wheels/v1",
        FIXTURE_IMAGE,
        FIXTURE_IMAGE_ID,
        platform,
        python,
        &project.0,
        "requirements.txt",
        &manifest_sha256,
        &lock_sha256,
        &artifacts,
        hash(PROVISIONER_SCRIPT.as_bytes()),
        members,
    ))
    .map_err(|_| IsolationError::Configuration)?;
    let input = Sha256::digest(&canonical);
    let input_digest = format!("{input:x}");
    let control = serde_json::to_vec(
        &serde_json::json!({"python":python,"input":input_digest,"roots":roots,"wheels":wheels}),
    )
    .map_err(|_| IsolationError::Configuration)?;
    let mut files = vec![
        ("provision.py", PROVISIONER_SCRIPT.as_bytes()),
        ("plan.json", control.as_slice()),
    ];
    files.extend(
        captured
            .artifacts
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice())),
    );
    if *cancel.borrow() {
        return Err(LockError::Cancelled.into());
    }
    let expanded_bytes = inventory.values().map(|file| file.size).sum();
    let review = |resource| Review {
        resource,
        project: project.0,
        manifest_sha256,
        lock_sha256,
        version: python.to_string(),
        ecosystem: "python",
        mapping: None,
        image: FIXTURE_IMAGE,
        image_id: FIXTURE_IMAGE_ID,
        platform,
        roots,
        artifacts,
        expanded_bytes,
        input_digest: input_digest.clone(),
    };

    stage(
        docker, registry, cancel, &files, &canonical, inventory, review,
    )
    .await
}

pub async fn prepare_npm(
    docker: &Docker,
    registry: &Registry,
    project: &ProjectRoot,
    folder: &ProjectRoot,
    cancel: &watch::Receiver<bool>,
) -> Result<Preparation, IsolationError> {
    if !registry.pending()?.is_empty() {
        return Err(IsolationError::Cleanup);
    }
    let project = project
        .project_id()
        .ok_or(IsolationError::Ownership)
        .map(|id| (id, project))?;
    let captured =
        crate::dependency_lock::npm::Inputs::capture(project.1, folder, || *cancel.borrow())?;
    let inventory = captured.inventory();
    docker.engine().await?;
    let image = docker
        .image(&ImageIdentity {
            reference: NODE_IMAGE.into(),
            id: NODE_IMAGE_ID.into(),
        })
        .await?;
    let versions = image["Config"]["Env"]
        .as_array()
        .ok_or(IsolationError::ImageMismatch)?
        .iter()
        .filter_map(|v| v.as_str()?.strip_prefix("NODE_VERSION="))
        .collect::<Vec<_>>();
    let [version] = versions.as_slice() else {
        return Err(IsolationError::ImageMismatch);
    };
    let members = inventory
        .iter()
        .map(|(path, file)| (path, file.size, file.sha256))
        .collect::<Vec<_>>();
    let script = include_bytes!("npm_provisioner.cjs");
    let platform = "linux/amd64";
    let canonical = serde_json::to_vec(&(
        "havoc/node/npm/v1",
        NODE_IMAGE,
        NODE_IMAGE_ID,
        platform,
        version,
        &project.0,
        &captured.manifest_sha256,
        &captured.lock_sha256,
        &captured.mapping_sha256,
        &captured.artifacts,
        hash(script),
        hash(include_bytes!("dependency_lock/npm.rs")),
        members,
    ))
    .map_err(|_| IsolationError::Configuration)?;
    let input_digest = hash(&canonical);
    let control = serde_json::to_vec(&serde_json::json!({"version":version,"input":input_digest}))
        .map_err(|_| IsolationError::Configuration)?;
    let mut data = b"HAVDEP01".to_vec();
    data.extend(Sha256::digest(&canonical));
    for (path, bytes) in &captured.files {
        if data.len() + 10 + path.len() + bytes.len() > 8 * 1024 * 1024 {
            return Err(LockError::SizeLimit.into());
        }
        data.extend((path.len() as u16).to_le_bytes());
        data.extend_from_slice(path.as_bytes());
        data.extend((bytes.len() as u64).to_le_bytes());
        data.extend_from_slice(bytes);
    }
    let files = [
        ("provision.cjs", script.as_slice()),
        ("plan.json", control.as_slice()),
        ("payload.bin", data.as_slice()),
    ];
    let expanded_bytes = inventory.values().map(|f| f.size).sum();
    let review = |resource| Review {
        resource,
        project: project.0,
        manifest_sha256: captured.manifest_sha256,
        lock_sha256: captured.lock_sha256,
        mapping: Some(captured.mapping_sha256),
        version: version.to_string(),
        ecosystem: "npm",
        image: NODE_IMAGE,
        image_id: NODE_IMAGE_ID,
        platform,
        roots: captured.roots,
        artifacts: captured.artifacts,
        expanded_bytes,
        input_digest,
    };
    stage(
        docker, registry, cancel, &files, &canonical, inventory, review,
    )
    .await
}

async fn stage(
    docker: &Docker,
    registry: &Registry,
    cancel: &watch::Receiver<bool>,
    files: &[(&str, &[u8])],
    canonical: &[u8],
    inventory: BTreeMap<String, ExpectedFile>,
    review: impl FnOnce(ResourceId) -> Review,
) -> Result<Preparation, IsolationError> {
    let input = Sha256::digest(canonical);
    let input_digest = format!("{input:x}");
    if *cancel.borrow() {
        return Err(LockError::Cancelled.into());
    }
    if let Some((id, identity)) = registry.ready_payload(canonical)? {
        return Ok(Preparation::Ready(Box::new(Ready {
            review: review(id),
            identity,
        })));
    }
    let record = registry.reserve()?;
    let result = (|| {
        registry.reserve_dependency_staging(record.id, &input_digest)?;
        registry.bind_inputs(record.id, canonical)?;
        let snapshot = registry
            .snapshots()
            .create_owned_payload(
                record.snapshot,
                record.owner,
                ProjectScope {
                    id: ResourceId::new(),
                    kind: ScopeKind::Fixture,
                },
                files,
            )?
            .identity;
        if *cancel.borrow() {
            return Err(LockError::Cancelled.into());
        }
        registry.prepared(record.id)?;
        let plan = Plan::new(record.id, snapshot.clone(), input_digest.clone())?;
        Ok(Preparation::ApprovalRequired(Box::new(Prepared {
            review: review(record.id),
            plan,
            snapshot,
            input: input.into(),
            inventory,
            approvals: Authorizations::default(),
        })))
    })();
    if result.is_err() {
        docker.recover(registry, record.id).await?
    }
    result
}
