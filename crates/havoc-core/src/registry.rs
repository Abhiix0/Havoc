//! SQLite stores intent and ownership metadata; an OS file lock serializes recovery.

#[allow(dead_code)] // Provisioning attaches to this store before enabling public IPC.
#[path = "dependency_storage.rs"]
mod dependency_storage;
#[allow(unused_imports)]
pub(crate) use dependency_storage::DependencyIdentity;

use crate::{
    project::{ProjectRoot, linked_or_offline},
    safety::{ResourceId, valid_digest},
    snapshot::SnapshotStore,
};
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};
use thiserror::Error;

const DATABASE: &str = "resources.sqlite3";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Intent,
    Prepared,
    Creating,
    Created,
    Running,
    Cleaning,
    RecoveryRequired,
    Cleaned,
}

impl Stage {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::Prepared => "prepared",
            Self::Creating => "creating",
            Self::Created => "created",
            Self::Running => "running",
            Self::Cleaning => "cleaning",
            Self::RecoveryRequired => "recoveryRequired",
            Self::Cleaned => "cleaned",
        }
    }
    fn parse(value: &str) -> Result<Self, RegistryError> {
        [
            Self::Intent,
            Self::Prepared,
            Self::Creating,
            Self::Created,
            Self::Running,
            Self::Cleaning,
            Self::RecoveryRequired,
            Self::Cleaned,
        ]
        .into_iter()
        .find(|stage| stage.name() == value)
        .ok_or(RegistryError::Corrupt)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: ResourceId,
    pub owner: ResourceId,
    pub snapshot: ResourceId,
    pub stage: Stage,
    pub created_at: i64,
    pub runtime_intent: bool,
    pub container_id: Option<String>,
    pub(crate) image: Option<String>,
}

impl Record {
    pub fn container_name(&self) -> String {
        format!("havoc-{}", self.id)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error(
        "Provisioning requires 128 MiB of free quota. Select an idle verified wheel folder and remove its payload to free storage."
    )]
    DependencyQuota,
    #[error("Another HAVOC instance owns the isolation store.")]
    Locked,
    #[error("A fixture or unresolved recovery record already exists.")]
    Pending,
    #[error("The isolation resource registry is unavailable.")]
    Unavailable,
    #[error("An isolation resource record is invalid.")]
    Corrupt,
    #[error("This lifecycle transition is unavailable.")]
    Transition,
    #[error("Resource cleanup could not be verified.")]
    Cleanup,
}

impl From<rusqlite::Error> for RegistryError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}

pub struct Registry {
    db: Mutex<Connection>,
    snapshots: SnapshotStore,
    config_dir: PathBuf,
    _lock: std::fs::File,
    _root: ProjectRoot,
}

impl Registry {
    pub fn open(path: &Path) -> Result<Self, RegistryError> {
        let root = ProjectRoot::open(path).map_err(|_| RegistryError::Unavailable)?;
        let dir = root.directory();
        let lock = dir
            .open_with(
                "isolation.lock",
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .follow(FollowSymlinks::No),
            )
            .map_err(|_| RegistryError::Unavailable)?;
        let meta = lock.metadata().map_err(|_| RegistryError::Unavailable)?;
        if !meta.is_file() || linked_or_offline(&meta) || meta.nlink() != 1 {
            return Err(RegistryError::Corrupt);
        }
        let lock = lock.into_std();
        lock.try_lock().map_err(|_| RegistryError::Locked)?;
        for file in [
            DATABASE,
            "resources.sqlite3-journal",
            "resources.sqlite3-wal",
            "resources.sqlite3-shm",
        ] {
            check_database_entry(dir, file)?;
        }

        let base = root.canonical_path();
        let snapshots = SnapshotStore::open(&ensure_child(&root, "snapshots")?)
            .map_err(|_| RegistryError::Unavailable)?;
        let config_dir = ensure_child(&root, "container-client")?;
        let db = Connection::open_with_flags(
            base.join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;",
        )?;
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
              CREATE TABLE records (
                id TEXT PRIMARY KEY, owner TEXT NOT NULL UNIQUE, snapshot TEXT NOT NULL UNIQUE,
                stage TEXT NOT NULL, created_at INTEGER NOT NULL,
                runtime_intent INTEGER NOT NULL DEFAULT 0 CHECK(runtime_intent IN(0,1)),
                container_id TEXT,
                image TEXT
              ) STRICT;
              PRAGMA user_version=2; COMMIT;",
            )?;
        } else if version == 1 {
            db.execute_batch("BEGIN IMMEDIATE; ALTER TABLE records ADD COLUMN image TEXT; PRAGMA user_version=2; COMMIT;")?;
        } else if !matches!(version, 2..=9) {
            return Err(RegistryError::Corrupt);
        }
        if version < 3 {
            db.execute_batch(crate::experiment::history::MIGRATE)?;
        }
        if version < 4 {
            db.execute_batch(crate::experiment::history::MIGRATE_LIFECYCLE)?;
        }
        if version < 5 {
            db.execute_batch(crate::experiment::observations::MIGRATE)?;
        }
        if version < 6 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                ALTER TABLE experiments ADD COLUMN project_id TEXT;
                PRAGMA user_version=6; COMMIT;",
            )?;
        }
        if version < 7 {
            db.execute_batch(dependency_storage::MIGRATION)?;
        }
        if version < 8 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                ALTER TABLE dependency_payloads ADD COLUMN python_binding BLOB;
                PRAGMA user_version=8; COMMIT;",
            )?;
        }
        if version < 9 {
            db.execute_batch("BEGIN IMMEDIATE; ALTER TABLE dependency_payloads RENAME COLUMN python_binding TO input_binding; PRAGMA user_version=9; COMMIT;")?;
        }
        let registry = Self {
            db: Mutex::new(db),
            snapshots,
            config_dir,
            _lock: lock,
            _root: root,
        };
        registry.mark_interrupted_experiments()?;
        registry.interrupt_lifecycles()?;
        Ok(registry)
    }

    pub(crate) fn db(&self) -> Result<MutexGuard<'_, Connection>, RegistryError> {
        self.db.lock().map_err(|_| RegistryError::Unavailable)
    }

    pub fn snapshots(&self) -> &SnapshotStore {
        &self.snapshots
    }
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn reserve(&self) -> Result<Record, RegistryError> {
        self.reserve_batch(1)?
            .pop()
            .ok_or(RegistryError::Unavailable)
    }

    pub(crate) fn reserve_batch(&self, count: usize) -> Result<Vec<Record>, RegistryError> {
        if !(1..=7).contains(&count) {
            return Err(RegistryError::Unavailable);
        }
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE stage <> 'cleaned')",
            [],
            |row| row.get(0),
        )?;
        if pending {
            return Err(RegistryError::Pending);
        }
        let mut records = Vec::with_capacity(count);
        for _ in 0..count {
            let record = Record {
                id: ResourceId::new(),
                owner: ResourceId::new(),
                snapshot: ResourceId::new(),
                stage: Stage::Intent,
                created_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
                    .ok_or(RegistryError::Unavailable)?,
                runtime_intent: false,
                container_id: None,
                image: None,
            };
            tx.execute(
            "INSERT INTO records(id,owner,snapshot,stage,created_at) VALUES(?1,?2,?3,'intent',?4)",
            params![
                record.id.to_string(),
                record.owner.to_string(),
                record.snapshot.to_string(),
                record.created_at
            ],
        )?;
            records.push(record);
        }
        tx.execute(
            "DELETE FROM records WHERE stage='cleaned'
             AND NOT EXISTS (SELECT 1 FROM experiment_resources WHERE resource_id=records.id)
             AND NOT EXISTS (SELECT 1 FROM dependency_payloads WHERE resource_id=records.id)
             AND id NOT IN (SELECT id FROM records WHERE stage='cleaned' ORDER BY created_at DESC,id DESC LIMIT 64)",
            [],
        )?;
        tx.commit()?;
        Ok(records)
    }

    pub fn get(&self, id: ResourceId) -> Result<Record, RegistryError> {
        let db = self.db()?;
        db.query_row("SELECT id,owner,snapshot,stage,created_at,runtime_intent,container_id,image FROM records WHERE id=?1",
            [id.to_string()], raw_record)?.checked()
    }

    pub fn pending(&self) -> Result<Vec<Record>, RegistryError> {
        let db = self.db()?;
        let mut query = db.prepare("SELECT id,owner,snapshot,stage,created_at,runtime_intent,container_id,image FROM records WHERE stage<>'cleaned' ORDER BY created_at,id LIMIT 129")?;
        let records = query
            .query_map([], raw_record)?
            .map(|row| row?.checked())
            .collect::<Result<Vec<_>, _>>()?;
        if records.len() > 128 {
            return Err(RegistryError::Corrupt);
        }
        Ok(records)
    }

    pub fn prepared(&self, id: ResourceId) -> Result<(), RegistryError> {
        self.advance(id, Stage::Intent, Stage::Prepared)
    }

    pub fn creating(&self, id: ResourceId) -> Result<(), RegistryError> {
        self.creating_image(id, crate::safety::FIXTURE_IMAGE_ID)
    }

    pub(crate) fn creating_image(&self, id: ResourceId, image: &str) -> Result<(), RegistryError> {
        if !matches!(
            image,
            crate::safety::FIXTURE_IMAGE_ID | crate::mutation_plan::NODE_IMAGE_ID
        ) {
            return Err(RegistryError::Corrupt);
        }
        require_one(self.db()?.execute("UPDATE records SET stage='creating', runtime_intent=1, image=?2 WHERE id=?1 AND stage='prepared'", params![id.to_string(), image])?)
    }

    pub fn registered(&self, id: ResourceId, container: &str) -> Result<(), RegistryError> {
        if !valid_digest(container) {
            return Err(RegistryError::Corrupt);
        }
        require_one(self.db()?.execute(
            "UPDATE records SET stage='created', container_id=?2 WHERE id=?1 AND stage='creating'",
            params![id.to_string(), container],
        )?)
    }

    pub fn running(&self, id: ResourceId) -> Result<(), RegistryError> {
        self.advance(id, Stage::Created, Stage::Running)
    }

    fn advance(&self, id: ResourceId, from: Stage, to: Stage) -> Result<(), RegistryError> {
        require_one(self.db()?.execute(
            "UPDATE records SET stage=?3 WHERE id=?1 AND stage=?2",
            params![id.to_string(), from.name(), to.name()],
        )?)
    }

    pub fn begin_cleanup(&self, id: ResourceId) -> Result<Record, RegistryError> {
        let record = self.get(id)?;
        if record.stage != Stage::Cleaned {
            self.advance(id, record.stage, Stage::Cleaning)?;
        }
        Ok(record)
    }

    // Only call after the provider has inspected and matched the container to the durable record.
    pub(crate) fn identify_for_cleanup(
        &self,
        id: ResourceId,
        container: &str,
    ) -> Result<(), RegistryError> {
        if !valid_digest(container) {
            return Err(RegistryError::Corrupt);
        }
        require_one(self.db()?.execute(
            "UPDATE records SET container_id=?2 WHERE id=?1 AND stage='cleaning'
             AND runtime_intent=1 AND (container_id IS NULL OR container_id=?2)",
            params![id.to_string(), container],
        )?)
    }

    // The isolation provider calls this after checking runtime ownership and absence.
    pub(crate) fn conclude_cleanup(
        &self,
        id: ResourceId,
        runtime_absent: bool,
    ) -> Result<(), RegistryError> {
        let record = self.get(id)?;
        if record.stage == Stage::Cleaned {
            return Ok(());
        }
        if record.stage != Stage::Cleaning {
            return Err(RegistryError::Transition);
        }
        if (record.runtime_intent && (!runtime_absent || record.container_id.is_none()))
            || self
                .snapshots
                .cleanup(record.snapshot, record.owner)
                .is_err()
            || self.cleanup_dependency_staging(&record).is_err()
        {
            self.advance(id, Stage::Cleaning, Stage::RecoveryRequired)?;
            return Err(RegistryError::Cleanup);
        }
        self.advance(id, Stage::Cleaning, Stage::Cleaned)
    }

    pub fn cleanup_prepared(&self, id: ResourceId) -> Result<(), RegistryError> {
        self.begin_cleanup(id)?;
        self.conclude_cleanup(id, false)
    }
}

pub fn ensure_child(root: &ProjectRoot, name: &str) -> Result<PathBuf, RegistryError> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        || name.ends_with('.')
    {
        return Err(RegistryError::Corrupt);
    }
    let dir = root.directory();
    match dir.create_dir(name) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(RegistryError::Unavailable),
    }
    crate::project::open_child(dir, name).map_err(|_| RegistryError::Corrupt)?;
    Ok(root.canonical_path().join(name))
}

fn check_database_entry(directory: &Dir, name: &str) -> Result<(), RegistryError> {
    match directory.symlink_metadata(name) {
        Ok(meta) if meta.is_file() && !linked_or_offline(&meta) => {
            let file = directory
                .open_with(
                    name,
                    OpenOptions::new().read(true).follow(FollowSymlinks::No),
                )
                .map_err(|_| RegistryError::Corrupt)?;
            let meta = file.metadata().map_err(|_| RegistryError::Corrupt)?;
            if !meta.is_file() || linked_or_offline(&meta) || meta.nlink() != 1 {
                return Err(RegistryError::Corrupt);
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(RegistryError::Corrupt),
    }
}

fn require_one(rows: usize) -> Result<(), RegistryError> {
    if rows == 1 {
        Ok(())
    } else {
        Err(RegistryError::Transition)
    }
}

struct RawRecord(
    String,
    String,
    String,
    String,
    i64,
    bool,
    Option<String>,
    Option<String>,
);

fn raw_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRecord> {
    Ok(RawRecord(
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

impl RawRecord {
    fn checked(self) -> Result<Record, RegistryError> {
        let Self(id, owner, snapshot, stage, created_at, runtime_intent, container_id, image) =
            self;
        let stage = Stage::parse(&stage)?;
        if created_at < 0
            || image.as_deref().is_some_and(|id| {
                !runtime_intent
                    || !matches!(
                        id,
                        crate::safety::FIXTURE_IMAGE_ID | crate::mutation_plan::NODE_IMAGE_ID
                    )
            })
        {
            return Err(RegistryError::Corrupt);
        }
        if container_id
            .as_ref()
            .is_some_and(|id| !runtime_intent || !valid_digest(id))
            || matches!(stage, Stage::Created | Stage::Running) && container_id.is_none()
            || stage == Stage::Creating && !runtime_intent
        {
            return Err(RegistryError::Corrupt);
        }
        let parse = |value: String| -> Result<ResourceId, RegistryError> {
            let parsed: ResourceId = value.parse().map_err(|_| RegistryError::Corrupt)?;
            if parsed.to_string() != value {
                return Err(RegistryError::Corrupt);
            }
            Ok(parsed)
        };
        Ok(Record {
            id: parse(id)?,
            owner: parse(owner)?,
            snapshot: parse(snapshot)?,
            stage,
            created_at,
            runtime_intent,
            container_id,
            image,
        })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn pending_intent_survives_restart_and_snapshot_cleanup_is_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let record = {
            let registry = Registry::open(temp.path()).unwrap();
            let record = registry.reserve().unwrap();
            registry
                .snapshots()
                .create_fixture(record.snapshot, record.owner)
                .unwrap();
            assert_eq!(registry.reserve(), Err(RegistryError::Pending));
            assert_eq!(
                Registry::open(temp.path()).err(),
                Some(RegistryError::Locked)
            );
            record
        };
        let registry = Registry::open(temp.path()).unwrap();
        assert_eq!(registry.pending().unwrap(), std::slice::from_ref(&record));
        registry.cleanup_prepared(record.id).unwrap();
        registry.cleanup_prepared(record.id).unwrap();
        assert!(registry.pending().unwrap().is_empty());
        assert_eq!(registry.get(record.id).unwrap().stage, Stage::Cleaned);
    }

    #[test]
    fn creating_intent_needs_runtime_evidence_even_without_registered_container() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let record = registry.reserve().unwrap();
        assert_eq!(registry.creating(record.id), Err(RegistryError::Transition));
        registry.prepared(record.id).unwrap();
        registry.creating(record.id).unwrap();
        assert_eq!(
            registry.cleanup_prepared(record.id),
            Err(RegistryError::Cleanup)
        );
        drop(registry);
        let registry = Registry::open(temp.path()).unwrap();
        let recovered = registry.pending().unwrap().pop().unwrap();
        assert_eq!(recovered.stage, Stage::RecoveryRequired);
        assert!(recovered.runtime_intent);
        assert!(recovered.container_id.is_none());
        registry.begin_cleanup(record.id).unwrap();
        assert_eq!(
            registry.conclude_cleanup(record.id, true),
            Err(RegistryError::Cleanup)
        );
        registry.begin_cleanup(record.id).unwrap();
        registry
            .identify_for_cleanup(record.id, &"a".repeat(64))
            .unwrap();
        assert_eq!(
            registry.identify_for_cleanup(record.id, &"b".repeat(64)),
            Err(RegistryError::Transition)
        );
        registry.conclude_cleanup(record.id, true).unwrap();
    }

    #[test]
    fn malformed_persisted_identity_and_unmarked_snapshot_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let record = registry.reserve().unwrap();
        let unmarked = temp
            .path()
            .join("snapshots")
            .join(record.snapshot.to_string());
        std::fs::create_dir(&unmarked).unwrap();
        assert_eq!(
            registry.cleanup_prepared(record.id),
            Err(RegistryError::Cleanup)
        );
        assert!(unmarked.is_dir());
        registry
            .db()
            .unwrap()
            .execute(
                "UPDATE records SET owner='..' WHERE id=?1",
                [record.id.to_string()],
            )
            .unwrap();
        assert_eq!(registry.pending(), Err(RegistryError::Corrupt));
        assert!(unmarked.is_dir());
    }
}
