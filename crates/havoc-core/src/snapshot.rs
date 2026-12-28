//! Capability-relative snapshots. Incomplete copies never become executable.

use crate::{
    project::{ProjectRoot, linked_or_offline, open_child},
    safety::{ProjectScope, ResourceId, ScopeKind, SnapshotIdentity},
};
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use thiserror::Error;

const MAX_ENTRIES: usize = 1024;
const MAX_DEPTH: usize = 8;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 32 * 1024 * 1024;
const MAX_METADATA: u64 = 2 * 1024 * 1024;
const OWNER_FILE: &str = "owner.json";
const MANIFEST_FILE: &str = "manifest.json";
const PAYLOAD: &str = "files";
pub(crate) const FIXTURE_BYTES: &[u8] = include_bytes!("isolation_probe.py");

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SnapshotError {
    #[error("Snapshot preparation was cancelled.")]
    Cancelled,
    #[error("Snapshot preparation exceeded its deadline.")]
    Deadline,
    #[error("The snapshot store or a file could not be accessed.")]
    Unavailable,
    #[error("The snapshot store must be separate from the original project.")]
    Overlap,
    #[error("A filename is unsafe or conflicts with another entry.")]
    UnsafeName,
    #[error("A linked, offline, or special entry cannot be copied.")]
    UnsafeEntry,
    #[error("The project exceeds a snapshot size, depth, or entry limit.")]
    Limit,
    #[error("The source changed while the snapshot was being copied.")]
    SourceChanged,
    #[error("The snapshot identity is already in use.")]
    Collision,
    #[error("Snapshot ownership could not be verified.")]
    Ownership,
    #[error("The snapshot is incomplete or its integrity changed.")]
    Integrity,
    #[error("Snapshot cleanup could not be verified.")]
    Cleanup,
}

pub struct Preparation {
    cancel: tokio::sync::watch::Receiver<bool>,
    deadline: Instant,
    #[cfg(test)]
    pub(crate) check_hook: Option<Box<dyn Fn() + Send>>,
}

impl Preparation {
    pub fn new(cancel: tokio::sync::watch::Receiver<bool>) -> Self {
        Self {
            cancel,
            deadline: Instant::now() + Duration::from_secs(30),
            #[cfg(test)]
            check_hook: None,
        }
    }

    pub(crate) fn check(&self) -> Result<(), SnapshotError> {
        #[cfg(test)]
        if let Some(hook) = &self.check_hook {
            hook();
        }
        if *self.cancel.borrow() || self.cancel.has_changed().is_err() {
            Err(SnapshotError::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(SnapshotError::Deadline)
        } else {
            Ok(())
        }
    }
}

pub(crate) fn check_preparation(control: Option<&Preparation>) -> Result<(), SnapshotError> {
    control.map_or(Ok(()), Preparation::check)
}

impl From<io::Error> for SnapshotError {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exclusion {
    pub path: String,
    pub reason: ExclusionReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExclusionReason {
    Generated,
    Sensitive,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub files: Vec<FileRecord>,
    pub directories: Vec<String>,
    pub exclusions: Vec<Exclusion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub identity: SnapshotIdentity,
    pub owner: ResourceId,
    pub scope: ProjectScope,
    pub inventory: Inventory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OwnerMarker {
    owner: ResourceId,
    id: ResourceId,
    scope: ProjectScope,
}

pub struct SnapshotStore(ProjectRoot);

impl SnapshotStore {
    pub fn open(path: &Path) -> Result<Self, SnapshotError> {
        Ok(Self(
            ProjectRoot::open(path).map_err(|_| SnapshotError::Unavailable)?,
        ))
    }

    pub fn copy_project(
        &self,
        id: ResourceId,
        owner: ResourceId,
        project: &ProjectRoot,
    ) -> Result<Snapshot, SnapshotError> {
        self.copy_and_verify(id, owner, project, None, false, || {})
    }

    pub(crate) fn copy_project_tracked(
        &self,
        id: ResourceId,
        owner: ResourceId,
        project: &ProjectRoot,
        control: Option<&Preparation>,
    ) -> Result<Snapshot, SnapshotError> {
        self.copy_and_verify(id, owner, project, control, false, || {})
    }

    pub(crate) fn copy_and_verify(
        &self,
        id: ResourceId,
        owner: ResourceId,
        project: &ProjectRoot,
        control: Option<&Preparation>,
        node_mount: bool,
        before_recheck: impl FnOnce(),
    ) -> Result<Snapshot, SnapshotError> {
        let source = normalized(project.canonical_path());
        let destination = normalized(self.0.canonical_path());
        if source.starts_with(&destination) || destination.starts_with(&source) {
            return Err(SnapshotError::Overlap);
        }
        let scope = ProjectScope {
            id: ResourceId::new(),
            kind: ScopeKind::Imported,
        };
        self.create_tracked(id, owner, scope, control, |payload| {
            let mut captured = scan_tracked(project.directory(), Some(payload), true, control)?;
            before_recheck();
            let actual = scan_tracked(project.directory(), None, true, control).map_err(
                |error| match error {
                    SnapshotError::Cancelled | SnapshotError::Deadline => error,
                    _ => SnapshotError::SourceChanged,
                },
            )?;
            if captured != actual {
                return Err(SnapshotError::SourceChanged);
            }
            if node_mount {
                payload.create_dir("node_modules")?;
                captured.directories = scan_tracked(payload, None, false, control)?.directories;
            }
            Ok(captured)
        })
    }

    pub fn create_fixture(
        &self,
        id: ResourceId,
        owner: ResourceId,
    ) -> Result<Snapshot, SnapshotError> {
        let scope = ProjectScope {
            id: ResourceId::new(),
            kind: ScopeKind::Fixture,
        };
        self.create(id, owner, scope, |payload| {
            let mut file =
                payload.open_with("probe.py", OpenOptions::new().write(true).create_new(true))?;
            file.write_all(FIXTURE_BYTES)?;
            file.sync_all()?;
            drop(file);
            scan(payload, None, false)
        })
    }

    pub(crate) fn create_owned_payload(
        &self,
        id: ResourceId,
        owner: ResourceId,
        scope: ProjectScope,
        files: &[(&str, &[u8])],
    ) -> Result<Snapshot, SnapshotError> {
        let installer = matches!(files, [("provision.py", _), ("plan.json", _), wheels @ ..]
            if (1..=64).contains(&wheels.len()) && wheels.iter().all(|(name,_)|name.ends_with(".whl")));
        let inventory = payload_inventory(files, if installer { 66 } else { 4 })?;
        self.create(id, owner, scope, |payload| {
            for &(name, bytes) in files {
                let mut file =
                    payload.open_with(name, OpenOptions::new().write(true).create_new(true))?;
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            Ok(inventory)
        })
    }

    pub(crate) fn owned_payload(
        &self,
        id: ResourceId,
        owner: ResourceId,
    ) -> Result<(Snapshot, PathBuf), SnapshotError> {
        let snapshot = self.verify(id, owner)?;
        Ok((
            snapshot,
            self.0.canonical_path().join(id.to_string()).join(PAYLOAD),
        ))
    }

    /// Copy a verified baseline and replace exactly one regular file in the new payload.
    pub(crate) fn derive_mutant(
        &self,
        baseline: &Snapshot,
        id: ResourceId,
        owner: ResourceId,
        edit: &crate::mutation::Mutation,
        control: Option<&Preparation>,
    ) -> Result<(Snapshot, String), crate::mutation_plan::PlanError> {
        if self.verify_tracked(baseline.identity.id, baseline.owner, control)? != *baseline {
            return Err(SnapshotError::Integrity.into());
        }
        let directory = child(self.0.directory(), &baseline.identity.id.to_string())?;
        let source = child(&directory, PAYLOAD)?;
        let (filename, parents) = split_snapshot_path(&edit.path)?;
        let mut parent = source.try_clone().map_err(SnapshotError::from)?;
        for component in parents {
            parent = child(&parent, component)?;
        }
        let mut original = String::new();
        open_file(&parent, filename)?
            .take(crate::source::MAX_FILE_BYTES as u64 + 1)
            .read_to_string(&mut original)
            .map_err(SnapshotError::from)?;
        if original.len() > crate::source::MAX_FILE_BYTES {
            return Err(SnapshotError::Limit.into());
        }
        let changed = edit.apply(&original)?;
        let changed_hash = crate::source::hash(changed.as_bytes());
        let mut expected = baseline.inventory.clone();
        let expected_file = expected
            .files
            .iter_mut()
            .find(|file| file.path == edit.path && file.sha256 == edit.source_hash)
            .ok_or(SnapshotError::Integrity)?;
        expected_file.bytes = changed.len() as u64;
        expected_file.sha256.clone_from(&changed_hash);
        let expected_identity = identity(id, baseline.scope, &expected)?;
        let mutant = self.create_tracked(id, owner, baseline.scope, control, |payload| {
            let mut state = Scan {
                control,
                replacement: Some((
                    edit.path.clone(),
                    edit.source_hash.clone(),
                    changed.into_bytes(),
                )),
                ..Scan::default()
            };
            state.walk(&source, Some(payload), "", 0, false)?;
            if state.inventory.files != expected.files
                || state.inventory.directories != expected.directories
            {
                return Err(SnapshotError::Integrity);
            }
            Ok(expected)
        })?;
        if mutant.identity != expected_identity
            || self.verify_tracked(baseline.identity.id, baseline.owner, control)? != *baseline
        {
            return Err(SnapshotError::Integrity.into());
        }
        Ok((mutant, changed_hash))
    }

    fn create(
        &self,
        id: ResourceId,
        owner: ResourceId,
        scope: ProjectScope,
        write: impl FnOnce(&Dir) -> Result<Inventory, SnapshotError>,
    ) -> Result<Snapshot, SnapshotError> {
        self.create_tracked(id, owner, scope, None, write)
    }

    fn create_tracked(
        &self,
        id: ResourceId,
        owner: ResourceId,
        scope: ProjectScope,
        control: Option<&Preparation>,
        write: impl FnOnce(&Dir) -> Result<Inventory, SnapshotError>,
    ) -> Result<Snapshot, SnapshotError> {
        check_preparation(control)?;
        let name = id.to_string();
        let root = self.0.directory();
        root.create_dir(&name).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                SnapshotError::Collision
            } else {
                error.into()
            }
        })?;
        let result = (|| {
            let directory = child(root, &name)?;
            write_metadata(&directory, OWNER_FILE, &OwnerMarker { owner, id, scope })?;
            directory.create_dir(PAYLOAD)?;
            let payload = child(&directory, PAYLOAD)?;
            let inventory = write(&payload)?;
            let stored = scan_tracked(&payload, None, false, control)?;
            if inventory.files != stored.files || inventory.directories != stored.directories {
                return Err(SnapshotError::Integrity);
            }
            let snapshot = Snapshot {
                identity: identity(id, scope, &inventory)?,
                owner,
                scope,
                inventory,
            };
            check_preparation(control)?;
            write_metadata(&directory, MANIFEST_FILE, &snapshot)?;
            Ok(snapshot)
        })();
        if result.is_err() && self.cleanup(id, owner).is_err() {
            return Err(SnapshotError::Cleanup);
        }
        result
    }

    pub fn verify(&self, id: ResourceId, owner: ResourceId) -> Result<Snapshot, SnapshotError> {
        self.verify_tracked(id, owner, None)
    }

    fn verify_tracked(
        &self,
        id: ResourceId,
        owner: ResourceId,
        control: Option<&Preparation>,
    ) -> Result<Snapshot, SnapshotError> {
        let directory = child(self.0.directory(), &id.to_string())?;
        let marker = owner_marker(&directory, id, owner)?;
        let manifest: Snapshot =
            read_metadata(&directory, MANIFEST_FILE).map_err(|_| SnapshotError::Integrity)?;
        let payload = child(&directory, PAYLOAD)?;
        let current = scan_tracked(&payload, None, false, control)?;
        if marker.scope != manifest.scope
            || manifest.owner != owner
            || current.files != manifest.inventory.files
            || current.directories != manifest.inventory.directories
            || identity(id, manifest.scope, &manifest.inventory)? != manifest.identity
        {
            return Err(SnapshotError::Integrity);
        }
        Ok(manifest)
    }

    pub fn fixture_payload(
        &self,
        id: ResourceId,
        owner: ResourceId,
    ) -> Result<(Snapshot, PathBuf), SnapshotError> {
        let snapshot = self.verify(id, owner)?;
        if snapshot.scope.kind != ScopeKind::Fixture
            || !snapshot.inventory.directories.is_empty()
            || snapshot.inventory.files
                != [FileRecord {
                    path: "probe.py".to_owned(),
                    sha256: format!("{:x}", Sha256::digest(FIXTURE_BYTES)),
                    bytes: FIXTURE_BYTES.len() as u64,
                }]
        {
            return Err(SnapshotError::Integrity);
        }
        Ok((
            snapshot,
            self.0.canonical_path().join(id.to_string()).join(PAYLOAD),
        ))
    }

    pub fn cleanup(&self, id: ResourceId, owner: ResourceId) -> Result<(), SnapshotError> {
        let name = id.to_string();
        let root = self.0.directory();
        match root.symlink_metadata(&name) {
            Ok(meta) if !meta.is_dir() || linked_or_offline(&meta) => {
                return Err(SnapshotError::Ownership);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(SnapshotError::Cleanup),
        }
        let directory = child(root, &name)?;
        owner_marker(&directory, id, owner)?;
        directory
            .remove_open_dir_all()
            .map_err(|_| SnapshotError::Cleanup)?;
        match root.symlink_metadata(name) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            _ => Err(SnapshotError::Cleanup),
        }
    }
}

fn normalized(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn owner_marker(
    directory: &Dir,
    id: ResourceId,
    owner: ResourceId,
) -> Result<OwnerMarker, SnapshotError> {
    let marker: OwnerMarker =
        read_metadata(directory, OWNER_FILE).map_err(|_| SnapshotError::Ownership)?;
    if marker.id != id || marker.owner != owner {
        return Err(SnapshotError::Ownership);
    }
    Ok(marker)
}

pub(crate) fn expected_payload(
    id: ResourceId,
    scope: ProjectScope,
    files: &[(&str, &[u8])],
) -> Result<SnapshotIdentity, SnapshotError> {
    identity(id, scope, &payload_inventory(files, 4)?)
}

fn payload_inventory(files: &[(&str, &[u8])], limit: usize) -> Result<Inventory, SnapshotError> {
    if !(1..=limit).contains(&files.len())
        || files.iter().map(|(_, data)| data.len() as u64).sum::<u64>() > MAX_TOTAL
    {
        return Err(SnapshotError::Limit);
    }
    let mut inventory = Inventory::default();
    let mut names = std::collections::BTreeSet::new();
    for &(name, bytes) in files {
        let key = portable_key(name)?;
        if excluded(&key).is_some() || !names.insert(key) {
            return Err(SnapshotError::UnsafeName);
        }
        if bytes.len() as u64 > MAX_FILE {
            return Err(SnapshotError::Limit);
        }
        inventory.files.push(FileRecord {
            path: name.to_owned(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
            bytes: bytes.len() as u64,
        });
    }
    inventory.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(inventory)
}

fn identity(
    id: ResourceId,
    scope: ProjectScope,
    inventory: &Inventory,
) -> Result<SnapshotIdentity, SnapshotError> {
    let encoded = serde_json::to_vec(&(scope, inventory)).map_err(|_| SnapshotError::Integrity)?;
    if encoded.len() as u64 > MAX_METADATA / 2 {
        return Err(SnapshotError::Limit);
    }
    Ok(SnapshotIdentity {
        id,
        digest: format!("{:x}", Sha256::digest(encoded)),
    })
}

fn write_metadata(
    directory: &Dir,
    filename: &str,
    value: &impl Serialize,
) -> Result<(), SnapshotError> {
    let mut file =
        directory.open_with(filename, OpenOptions::new().write(true).create_new(true))?;
    serde_json::to_writer(&mut file, value).map_err(|_| SnapshotError::Unavailable)?;
    file.sync_all()?;
    Ok(())
}

fn read_metadata<T: DeserializeOwned>(directory: &Dir, filename: &str) -> Result<T, SnapshotError> {
    let mut bytes = Vec::new();
    open_file(directory, filename)?
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_METADATA {
        return Err(SnapshotError::Limit);
    }
    serde_json::from_slice(&bytes).map_err(|_| SnapshotError::Integrity)
}

fn child(directory: &Dir, filename: &str) -> Result<Dir, SnapshotError> {
    open_child(directory, filename).map_err(|_| SnapshotError::UnsafeEntry)
}

pub(crate) fn open_file(directory: &Dir, filename: &str) -> Result<File, SnapshotError> {
    let meta = directory.symlink_metadata(filename)?;
    if !meta.is_file() || linked_or_offline(&meta) {
        return Err(SnapshotError::UnsafeEntry);
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(windows)]
    {
        use cap_fs_ext::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_NO_RECALL, FILE_SHARE_READ};
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL);
    }
    let file = directory.open_with(filename, &options)?;
    let meta = file.metadata()?;
    if !meta.is_file() || linked_or_offline(&meta) || meta.nlink() != 1 {
        return Err(SnapshotError::UnsafeEntry);
    }
    Ok(file)
}

#[derive(Default)]
struct Scan<'a> {
    control: Option<&'a Preparation>,
    replacement: Option<(String, String, Vec<u8>)>,
    entries: usize,
    bytes: u64,
    inventory: Inventory,
}

pub(crate) fn scan(
    source: &Dir,
    destination: Option<&Dir>,
    exclusions: bool,
) -> Result<Inventory, SnapshotError> {
    scan_tracked(source, destination, exclusions, None)
}

fn scan_tracked(
    source: &Dir,
    destination: Option<&Dir>,
    exclusions: bool,
    control: Option<&Preparation>,
) -> Result<Inventory, SnapshotError> {
    let mut state = Scan {
        control,
        ..Scan::default()
    };
    state.walk(source, destination, "", 0, exclusions)?;
    Ok(state.inventory)
}

impl Scan<'_> {
    fn walk(
        &mut self,
        source: &Dir,
        destination: Option<&Dir>,
        prefix: &str,
        depth: usize,
        exclusions: bool,
    ) -> Result<(), SnapshotError> {
        let mut names = Vec::new();
        for entry in source.entries()? {
            check_preparation(self.control)?;
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err(SnapshotError::Limit);
            }
            names.push(
                entry?
                    .file_name()
                    .into_string()
                    .map_err(|_| SnapshotError::UnsafeName)?,
            );
        }
        names.sort_unstable();
        let mut seen = BTreeSet::new();
        for name in names {
            check_preparation(self.control)?;
            let key = portable_key(&name)?;
            if !seen.insert(key.clone()) {
                return Err(SnapshotError::UnsafeName);
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if exclusions && let Some(reason) = excluded(&key) {
                self.inventory.exclusions.push(Exclusion { path, reason });
                continue;
            }
            let meta = source.symlink_metadata(&name)?;
            if linked_or_offline(&meta) {
                return Err(SnapshotError::UnsafeEntry);
            }
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    return Err(SnapshotError::Limit);
                }
                self.inventory.directories.push(path.clone());
                let target = if let Some(directory) = destination {
                    directory.create_dir(&name)?;
                    Some(child(directory, &name)?)
                } else {
                    None
                };
                self.walk(
                    &child(source, &name)?,
                    target.as_ref(),
                    &path,
                    depth + 1,
                    exclusions,
                )?;
            } else if meta.is_file() {
                let file = open_file(source, &name)?;
                let target = destination
                    .map(|dir| {
                        dir.open_with(&name, OpenOptions::new().write(true).create_new(true))
                    })
                    .transpose()?;
                self.copy(file, target, path)?;
            } else {
                return Err(SnapshotError::UnsafeEntry);
            }
        }
        Ok(())
    }

    fn copy(
        &mut self,
        mut file: File,
        mut target: Option<File>,
        path: String,
    ) -> Result<(), SnapshotError> {
        let replacement = self
            .replacement
            .as_ref()
            .filter(|(name, _, _)| *name == path);
        let initial = file.metadata()?;
        if initial.len() > MAX_FILE || self.bytes + initial.len() > MAX_TOTAL {
            return Err(SnapshotError::Limit);
        }
        let mut sha = Sha256::new();
        let mut length = 0;
        let mut chunk = [0; 8192];
        loop {
            check_preparation(self.control)?;
            let n = file.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            length += n as u64;
            if length > MAX_FILE || self.bytes + length > MAX_TOTAL {
                return Err(SnapshotError::Limit);
            }
            sha.update(&chunk[..n]);
            if replacement.is_none()
                && let Some(output) = &mut target
            {
                output.write_all(&chunk[..n])?;
            }
        }
        let current = file.metadata()?;
        if initial.len() != length
            || current.len() != length
            || initial.modified()? != current.modified()?
        {
            return Err(SnapshotError::SourceChanged);
        }
        if let Some((_, source_hash, replacement)) = replacement {
            if format!("{:x}", sha.finalize()) != *source_hash {
                return Err(SnapshotError::SourceChanged);
            }
            length = replacement.len() as u64;
            if length > MAX_FILE || self.bytes + length > MAX_TOTAL {
                return Err(SnapshotError::Limit);
            }
            target
                .as_mut()
                .ok_or(SnapshotError::Integrity)?
                .write_all(replacement)?;
            sha = Sha256::new();
            sha.update(replacement);
        }
        if let Some(output) = target {
            output.sync_all()?;
        }
        self.bytes += length;
        self.inventory.files.push(FileRecord {
            path,
            sha256: format!("{:x}", sha.finalize()),
            bytes: length,
        });
        Ok(())
    }
}

fn split_snapshot_path(path: &str) -> Result<(&str, Vec<&str>), SnapshotError> {
    let mut components: Vec<_> = path.split('/').collect();
    for component in &components {
        portable_key(component)?;
    }
    let filename = components.pop().ok_or(SnapshotError::UnsafeName)?;
    Ok((filename, components))
}

pub(crate) fn portable_key(name: &str) -> Result<String, SnapshotError> {
    if name.is_empty()
        || name.len() > 120
        || name.ends_with(['.', ' '])
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._- ".contains(&byte))
    {
        return Err(SnapshotError::UnsafeName);
    }
    let key = name.to_ascii_lowercase();
    let stem = key.split('.').next().unwrap_or_default().trim_end();
    if matches!(stem, "aux" | "nul" | "con" | "prn")
        || (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
    {
        return Err(SnapshotError::UnsafeName);
    }
    Ok(key)
}

pub(crate) fn excluded(key: &str) -> Option<ExclusionReason> {
    if matches!(
        key,
        ".git"
            | ".svn"
            | ".hg"
            | "node_modules"
            | ".venv"
            | "__pycache__"
            | "dist"
            | "target"
            | "build"
            | ".cache"
            | ".next"
            | ".tox"
            | ".pytest_cache"
            | ".mypy_cache"
    ) {
        Some(ExclusionReason::Generated)
    } else if matches!(
        key,
        ".env"
            | ".ssh"
            | ".aws"
            | ".npmrc"
            | ".pypirc"
            | "credentials"
            | "id_rsa"
            | "id_ed25519"
            | ".netrc"
            | ".git-credentials"
            | ".kube"
            | "id_ecdsa"
    ) || key.starts_with(".env.")
        || [".key", ".pem", ".pfx", ".p12", ".jks", ".keystore"]
            .iter()
            .any(|suffix| key.ends_with(suffix))
    {
        Some(ExclusionReason::Sensitive)
    } else {
        None
    }
}

#[cfg(all(test, windows))]
mod tests;
