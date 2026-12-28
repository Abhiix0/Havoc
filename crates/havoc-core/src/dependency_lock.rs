//! Offline artifact identity preflight. Successful validation grants no authority
//! to extract a wheel, prepare a dependency payload, or execute code.

use std::{collections::BTreeMap, io::Read};

use serde::Deserialize;
use thiserror::Error;

use crate::{project::ProjectRoot, safety::valid_digest, snapshot::open_file, source::hash};

// The verifier is connected by the provisioning lifecycle, after input approval.
#[cfg(windows)]
mod archive;
#[allow(dead_code)]
pub(crate) mod bundle;
pub mod npm;

const MAX_LOCK: usize = 64 * 1024;
const MAX_WHEELS: usize = 64;
const MAX_WHEEL: usize = 8 * 1024 * 1024;
const MAX_BUNDLE: usize = 32 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq, Error)]
pub enum LockError {
    #[error(
        "Use one package.json, a matching npm v3 lock with exact numeric releases, and a complete local havoc-npm.lock.json mapping."
    )]
    NpmGraph,
    #[error(
        "Unsafe or unsupported npm archive. Only inert portable regular JS and data files are accepted."
    )]
    NpmArchive,
    #[error("The local npm package bytes differ from their SHA-512 integrity or mapped SHA-256.")]
    NpmIntegrity,
    #[error(
        "Unsupported or corrupt wheel. Use regular stored or deflated files with matching ZIP headers and complete metadata."
    )]
    Archive,
    #[error("Dependency preparation cancelled.")]
    Cancelled,
    #[error("Provide one root requirements.txt with unique exact numeric pins matching the lock.")]
    InvalidManifest,
    #[error("Provide a directory containing only havoc-wheels.lock.json and its named wheels.")]
    InvalidDirectory,
    #[error("The offline wheel lock is malformed, oversized, or uses an unsupported format.")]
    InvalidLock,
    #[error("The dependency manifest differs from the locked manifest.")]
    ManifestMismatch,
    #[error("The offline lock has more than one artifact for the same package.")]
    AmbiguousArtifact,
    #[error(
        "The wheel filename must identify the locked package and version with the py3-none-any tag."
    )]
    UnsupportedWheel,
    #[error("Cannot safely open locked wheel {0}. Check that it is present as a regular file.")]
    UnavailableArtifact(String),
    #[error("The wheel or bundle exceeds the offline artifact size limit.")]
    SizeLimit,
    #[error("The bytes of locked wheel {0} differ from its SHA-256 identity.")]
    ArtifactMismatch(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LockDocument {
    schema: u32,
    manifest_sha256: String,
    wheels: Vec<WheelIdentity>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WheelIdentity {
    name: String,
    pub(crate) version: String,
    pub(crate) filename: String,
    pub(crate) sha256: String,
}

/// Validated lock metadata. Wheel archive contents and dependency closure are
/// deliberately outside this preflight contract.
#[derive(Debug)]
pub struct OfflineWheelLock {
    manifest_sha256: String,
    lock_sha256: String,
    pub(crate) wheels: BTreeMap<String, WheelIdentity>,
}

const LOCK_NAME: &str = "havoc-wheels.lock.json";

/// Identity preflight only. Archive inspection and approval are separate.
#[derive(Debug)]
pub struct CapturedInputs {
    pub(crate) lock: OfflineWheelLock,
    pub(crate) roots: BTreeMap<String, String>,
    pub(crate) artifacts: BTreeMap<String, Vec<u8>>,
}

fn read_small(root: &ProjectRoot, name: &str) -> Result<Vec<u8>, crate::snapshot::SnapshotError> {
    let mut bytes = Vec::new();
    open_file(root.directory(), name)?
        .take(MAX_LOCK as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl CapturedInputs {
    pub fn capture(project: &ProjectRoot, folder: &ProjectRoot) -> Result<Self, LockError> {
        use LockError::{InvalidDirectory, InvalidManifest};
        let mut found = false;
        for entry in project.directory().entries().map_err(|_| InvalidManifest)? {
            let name = entry
                .map_err(|_| InvalidManifest)?
                .file_name()
                .into_string()
                .map_err(|_| InvalidManifest)?;
            if name == "requirements.txt" {
                found = true;
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if lower.contains("requirements")
                || lower.contains("constraints")
                || matches!(
                    lower.as_str(),
                    "setup.py"
                        | "setup.cfg"
                        | "pyproject.toml"
                        | "pipfile"
                        | "pipfile.lock"
                        | "poetry.lock"
                        | "uv.lock"
                        | "pdm.lock"
                        | "pylock.toml"
                        | "environment.yml"
                        | "environment.yaml"
                        | "tox.ini"
                )
            {
                return Err(InvalidManifest);
            }
        }
        if !found {
            return Err(InvalidManifest);
        }
        let manifest = read_small(project, "requirements.txt").map_err(|_| InvalidManifest)?;
        let bytes = read_small(folder, LOCK_NAME).map_err(|_| InvalidDirectory)?;
        let lock = OfflineWheelLock::parse(&bytes, &manifest)?;
        let roots = lock.roots(&manifest)?;
        let mut expected = lock
            .wheels
            .values()
            .map(|w| w.filename.as_str())
            .chain([LOCK_NAME])
            .collect::<std::collections::BTreeSet<_>>();
        for entry in folder.directory().entries().map_err(|_| InvalidDirectory)? {
            let name = entry
                .map_err(|_| InvalidDirectory)?
                .file_name()
                .into_string()
                .map_err(|_| InvalidDirectory)?;
            if !expected.remove(name.as_str()) {
                return Err(InvalidDirectory);
            }
        }
        if !expected.is_empty() {
            return Err(InvalidDirectory);
        }
        let artifacts = lock.capture(folder)?;
        Ok(Self {
            lock,
            roots,
            artifacts,
        })
    }
}

impl OfflineWheelLock {
    fn roots(&self, manifest: &[u8]) -> Result<BTreeMap<String, String>, LockError> {
        use LockError::InvalidManifest;
        let mut roots = BTreeMap::new();
        for line in std::str::from_utf8(manifest)
            .map_err(|_| InvalidManifest)?
            .lines()
        {
            let line = line.trim_ascii();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, version) = line.split_once("==").ok_or(InvalidManifest)?;
            let name = name.to_ascii_lowercase().replace(['_', '.'], "-");
            if self
                .wheels
                .get(&name)
                .is_none_or(|wheel| wheel.version != version)
                || roots.insert(name, version.to_owned()).is_some()
            {
                return Err(InvalidManifest);
            }
        }
        if roots.is_empty() {
            return Err(InvalidManifest);
        }
        Ok(roots)
    }
    /// The caller supplies the exact bytes of the selected manifest snapshot.
    pub fn parse(bytes: &[u8], manifest: &[u8]) -> Result<Self, LockError> {
        if bytes.len() > MAX_LOCK || manifest.len() > MAX_LOCK {
            return Err(LockError::InvalidLock);
        }
        let document: LockDocument =
            serde_json::from_slice(bytes).map_err(|_| LockError::InvalidLock)?;
        if document.schema != 1
            || document.wheels.is_empty()
            || document.wheels.len() > MAX_WHEELS
            || !valid_digest(&document.manifest_sha256)
        {
            return Err(LockError::InvalidLock);
        }
        if hash(manifest) != document.manifest_sha256 {
            return Err(LockError::ManifestMismatch);
        }
        let mut wheels = BTreeMap::new();
        for wheel in document.wheels {
            let name_valid = !wheel.name.is_empty()
                && wheel.name.len() <= 64
                && wheel.name.split('-').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                });
            let version_valid = !wheel.version.is_empty()
                && wheel.version.len() <= 24
                && wheel
                    .version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if !name_valid || !version_valid || !valid_digest(&wheel.sha256) {
                return Err(LockError::InvalidLock);
            }
            let filename = format!(
                "{}-{}-py3-none-any.whl",
                wheel.name.replace('-', "_"),
                wheel.version
            );
            if wheel.filename != filename {
                return Err(LockError::UnsupportedWheel);
            }
            if wheels.insert(wheel.name.clone(), wheel).is_some() {
                return Err(LockError::AmbiguousArtifact);
            }
        }
        Ok(Self {
            manifest_sha256: document.manifest_sha256,
            lock_sha256: hash(bytes),
            wheels,
        })
    }

    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }

    pub fn lock_sha256(&self) -> &str {
        &self.lock_sha256
    }

    /// Verify exact bytes through the existing no-follow, no-hard-link reader.
    /// Returning the captured bytes avoids verifying one file and reopening it
    /// later to obtain different bytes.
    pub fn capture(&self, directory: &ProjectRoot) -> Result<BTreeMap<String, Vec<u8>>, LockError> {
        let mut bundle = BTreeMap::new();
        let mut total = 0;
        for wheel in self.wheels.values() {
            let unavailable = |_| LockError::UnavailableArtifact(wheel.filename.clone());
            let file = open_file(directory.directory(), &wheel.filename).map_err(unavailable)?;
            let cap = MAX_WHEEL.min(MAX_BUNDLE - total);
            let mut bytes = Vec::new();
            file.take(cap as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| LockError::UnavailableArtifact(wheel.filename.clone()))?;
            if bytes.len() > cap {
                return Err(LockError::SizeLimit);
            }
            if hash(&bytes) != wheel.sha256 {
                return Err(LockError::ArtifactMismatch(wheel.filename.clone()));
            }
            total += bytes.len();
            bundle.insert(wheel.filename.clone(), bytes);
        }
        Ok(bundle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const MANIFEST: &[u8] = b"example==1.0";
    const FIXTURE: &[u8] = b"artifact identity test bytes";
    const WHEEL: &str = "example-1.0-py3-none-any.whl";

    #[test]
    fn requires_unique_locked_pins() {
        let lock =
            OfflineWheelLock::parse(&serde_json::to_vec(&lock(WHEEL)).unwrap(), MANIFEST).unwrap();
        assert_eq!(
            lock.roots(b"# comment\r\n\nExample==1.0").unwrap()["example"],
            "1.0"
        );
        for bad in [
            "",
            "example==1.1",
            "example>=1",
            "example==1.0\nExample==1.0",
            "-r other.txt",
            "example[extra]==1.0",
            "example @ https://invalid",
        ] {
            assert_eq!(lock.roots(bad.as_bytes()), Err(LockError::InvalidManifest));
        }
    }

    #[cfg(windows)]
    #[test]
    fn selected_directories_must_be_unambiguous() {
        let project = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let p = ProjectRoot::open(project.path()).unwrap();
        let f = ProjectRoot::open(folder.path()).unwrap();
        std::fs::write(project.path().join("requirements.txt"), MANIFEST).unwrap();
        std::fs::write(
            folder.path().join(LOCK_NAME),
            serde_json::to_vec(&lock(WHEEL)).unwrap(),
        )
        .unwrap();
        std::fs::write(folder.path().join(WHEEL), FIXTURE).unwrap();
        assert_eq!(
            CapturedInputs::capture(&p, &f).unwrap().artifacts[WHEEL],
            FIXTURE
        );
        std::fs::write(folder.path().join("extra.whl"), FIXTURE).unwrap();
        assert_eq!(
            CapturedInputs::capture(&p, &f).unwrap_err(),
            LockError::InvalidDirectory
        );
        std::fs::write(project.path().join("setup.py"), "").unwrap();
        assert_eq!(
            CapturedInputs::capture(&p, &f).unwrap_err(),
            LockError::InvalidManifest
        );
    }

    fn lock(filename: &str) -> Value {
        json!({
            "schema": 1, "manifest_sha256": hash(MANIFEST),
            "wheels": [{"name": "example", "version": "1.0", "filename": filename, "sha256": hash(FIXTURE)}]
        })
    }

    #[test]
    fn rejects_manifest_changes_ambiguous_artifacts_and_unsupported_tags() {
        let parse = |value: Value, manifest: &[u8]| {
            OfflineWheelLock::parse(&serde_json::to_vec(&value).unwrap(), manifest)
        };
        assert_eq!(
            parse(lock(WHEEL), b"changed").unwrap_err(),
            LockError::ManifestMismatch
        );
        for name in [
            "../example.whl",
            "example-1.0-cp313-cp313-win_amd64.whl",
            "example-1.0.tar.gz",
            "https://example.invalid/wheel",
        ] {
            assert_eq!(
                parse(lock(name), MANIFEST).unwrap_err(),
                LockError::UnsupportedWheel
            );
        }
        let mut duplicate = lock(WHEEL);
        let entry = duplicate["wheels"][0].clone();
        duplicate["wheels"].as_array_mut().unwrap().push(entry);
        assert_eq!(
            parse(duplicate, MANIFEST).unwrap_err(),
            LockError::AmbiguousArtifact
        );
        assert!(parse(lock(WHEEL), MANIFEST).is_ok());
    }

    #[test]
    fn binds_identity_to_exact_lock_bytes() {
        let compact = serde_json::to_vec(&lock(WHEEL)).unwrap();
        let formatted = serde_json::to_vec_pretty(&lock(WHEEL)).unwrap();
        let first = OfflineWheelLock::parse(&compact, MANIFEST).unwrap();
        let second = OfflineWheelLock::parse(&formatted, MANIFEST).unwrap();
        assert_eq!(first.lock_sha256(), hash(&compact));
        assert_eq!(second.lock_sha256(), hash(&formatted));
        assert_ne!(first.lock_sha256(), second.lock_sha256());
        assert_eq!(first.manifest_sha256(), second.manifest_sha256());
    }

    #[cfg(windows)]
    #[test]
    fn captures_exact_bytes_and_rejects_missing_tampered_and_oversized_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = ProjectRoot::open(folder.path()).unwrap();
        let lock =
            OfflineWheelLock::parse(&serde_json::to_vec(&lock(WHEEL)).unwrap(), MANIFEST).unwrap();
        let path = folder.path().join(WHEEL);
        assert_eq!(
            lock.capture(&root).unwrap_err(),
            LockError::UnavailableArtifact(WHEEL.into())
        );
        std::fs::write(&path, FIXTURE).unwrap();
        assert_eq!(lock.capture(&root).unwrap()[WHEEL], FIXTURE);
        std::fs::write(&path, b"tampered").unwrap();
        assert_eq!(
            lock.capture(&root).unwrap_err(),
            LockError::ArtifactMismatch(WHEEL.into())
        );
        std::fs::File::create(path)
            .unwrap()
            .set_len(MAX_WHEEL as u64 + 1)
            .unwrap();
        assert_eq!(lock.capture(&root).unwrap_err(), LockError::SizeLimit);
    }
}
