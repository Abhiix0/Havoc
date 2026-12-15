//! Read-only discovery from an already selected local directory.

mod candidates;
mod intelligence;
#[cfg(windows)]
mod local;

pub use candidates::{Candidate, CandidateKind, CommandSuggestion, Confidence};
pub use intelligence::{Basis, Evidence, Indicator, Intelligence, Manifest};

use cap_fs_ext::DirExt;
use cap_std::fs::{Dir, Metadata};
use serde::Serialize;
use std::{io, path::Path};
use thiserror::Error;

const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 4096;
const MAX_WARNINGS: usize = 64;

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error("Select an existing directory on a local Windows drive.")]
    NonLocalRoot,
    #[error("The selected directory no longer exists.")]
    MissingRoot,
    #[error("The selected path is not a directory.")]
    NotDirectory,
    #[error("The selected path contains a link or an unavailable filesystem entry.")]
    LinkedRoot,
    #[error("HAVOC could not access the selected directory.")]
    InaccessibleRoot,
}

impl From<io::Error> for DiscoveryError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::MissingRoot,
            io::ErrorKind::NotADirectory => Self::NotDirectory,
            _ => Self::InaccessibleRoot,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ProjectEntry {
    pub path: String,
    pub kind: EntryKind,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WarningCode {
    Inaccessible,
    LinkSkipped,
    UnsupportedName,
    DepthLimit,
    EntryLimit,
    ManifestLimit,
    MalformedManifest,
    CandidateLimit,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DiscoveryWarning {
    pub path: String,
    pub code: WarningCode,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReport {
    pub project_id: Option<String>,
    pub root: String,
    pub name: String,
    pub entries: Vec<ProjectEntry>,
    pub warnings: Vec<DiscoveryWarning>,
    pub complete: bool,
    pub intelligence: Intelligence,
}

#[derive(Debug)]
pub struct ProjectRoot {
    directory: Dir,
    root: String,
    name: String,
}

impl ProjectRoot {
    pub fn open(path: &Path) -> Result<Self, DiscoveryError> {
        #[cfg(windows)]
        {
            let (directory, canonical) = local::open(path)?;
            let root = canonical.to_str().ok_or(DiscoveryError::InaccessibleRoot)?;
            let name = canonical
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(root);
            // Fail early when the handle cannot be used to list the root.
            directory.entries()?;
            Ok(Self {
                directory,
                root: root.to_owned(),
                name: name.to_owned(),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err(DiscoveryError::NonLocalRoot)
        }
    }

    pub(crate) fn directory(&self) -> &Dir {
        &self.directory
    }

    pub fn canonical_path(&self) -> &Path {
        Path::new(&self.root)
    }

    /// Local directory identity for history only. Never a filesystem capability.
    pub fn project_id(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        let created = self
            .directory
            .dir_metadata()
            .ok()?
            .created()
            .ok()?
            .into_std()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let mut hash = Sha256::new();
        hash.update(self.root.as_bytes());
        hash.update(created.as_nanos().to_le_bytes());
        Some(format!("{:x}", hash.finalize()))
    }

    pub fn inspect(&self) -> ProjectReport {
        self.inspect_with_limits(MAX_DEPTH, MAX_ENTRIES)
    }

    fn inspect_with_limits(&self, depth: usize, remaining: usize) -> ProjectReport {
        let mut scan = Scan {
            report: ProjectReport {
                project_id: self.project_id(),
                root: self.root.clone(),
                name: self.name.clone(),
                entries: Vec::new(),
                warnings: Vec::new(),
                complete: true,
                intelligence: Intelligence::default(),
            },
            remaining,
            manifest_bytes: intelligence::TOTAL_MANIFEST_BYTES,
        };
        scan.walk(&self.directory, ".", depth);
        scan.finish_candidates();
        scan.report
    }
}

struct Scan {
    report: ProjectReport,
    remaining: usize,
    manifest_bytes: usize,
}

impl Scan {
    fn warn(&mut self, path: &str, code: WarningCode) {
        self.report.complete = false;
        if self.report.warnings.len() < MAX_WARNINGS {
            self.report.warnings.push(DiscoveryWarning {
                path: path.to_owned(),
                code,
            });
        }
    }

    fn walk(&mut self, directory: &Dir, parent: &str, depth: usize) {
        let Ok(entries) = directory.entries() else {
            self.warn(parent, WarningCode::Inaccessible);
            return;
        };
        let mut names = Vec::new();
        for entry in entries {
            if self.remaining == 0 {
                self.warn(parent, WarningCode::EntryLimit);
                break;
            }
            self.remaining -= 1;
            let Ok(entry) = entry else {
                self.warn(parent, WarningCode::Inaccessible);
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                self.warn(parent, WarningCode::UnsupportedName);
                continue;
            };
            names.push(name);
        }
        names.sort_unstable();
        for name in names {
            let path = if parent == "." {
                name.clone()
            } else {
                format!("{parent}/{name}")
            };
            if parent == "."
                && name.eq_ignore_ascii_case(".git")
                && let Ok(metadata) = directory.symlink_metadata(&name)
                && !linked_or_offline(&metadata)
                && (metadata.is_dir() || metadata.is_file())
            {
                self.report.intelligence.git = Some(Evidence::new(&path, "Git marker is present"));
            }
            if excluded(&name) {
                continue;
            }
            let Ok(metadata) = directory.symlink_metadata(&name) else {
                self.warn(&path, WarningCode::Inaccessible);
                continue;
            };
            if linked_or_offline(&metadata) {
                self.warn(&path, WarningCode::LinkSkipped);
            } else if metadata.is_dir() {
                self.report.entries.push(ProjectEntry {
                    path: path.clone(),
                    kind: EntryKind::Directory,
                });
                if depth <= 1 {
                    self.warn(&path, WarningCode::DepthLimit);
                } else if self.remaining == 0 {
                    self.warn(&path, WarningCode::EntryLimit);
                } else {
                    match open_child(directory, &name) {
                        Ok(child) => self.walk(&child, &path, depth - 1),
                        Err(_) => self.warn(&path, WarningCode::Inaccessible),
                    }
                }
            } else if metadata.is_file() {
                self.inspect_file(directory, &name, &path);
                self.report.entries.push(ProjectEntry {
                    path,
                    kind: EntryKind::File,
                });
            }
        }
    }
}

fn excluded(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git" | "node_modules" | "target" | ".venv" | "__pycache__" | "dist" | "build"
    )
}

pub(crate) fn open_child(directory: &Dir, name: &str) -> Result<Dir, DiscoveryError> {
    let child = directory.open_dir_nofollow(name)?;
    if linked_or_offline(&child.dir_metadata()?) {
        return Err(DiscoveryError::LinkedRoot);
    }
    Ok(child)
}

pub(crate) fn linked_or_offline(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    if local::has_reparse_or_remote_attributes(metadata) {
        return true;
    }
    metadata.is_symlink()
}

#[cfg(all(test, windows))]
mod tests;
