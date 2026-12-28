use super::*;
use crate::{project::open_child, snapshot::open_file};
use rusqlite::OptionalExtension;
use std::io::{self, Read, Write};

pub(super) const MIGRATION: &str = "
BEGIN IMMEDIATE;
CREATE TABLE dependency_payloads (
    resource_id TEXT PRIMARY KEY,
    input_digest TEXT NOT NULL UNIQUE,
    payload_digest TEXT,
    reserved_bytes INTEGER NOT NULL CHECK(reserved_bytes > 0)
) STRICT;
PRAGMA user_version=7;
COMMIT;";

const ROOT: &str = "dependency-payloads";
const OWNER: &str = "owner";
const STAGING: &str = "staging";
const PAYLOAD: &str = "payload";
const WORK_BYTES: i64 = 128 * 1024 * 1024;
const READY_BYTES: i64 = 32 * 1024 * 1024;
const TOTAL_BYTES: i64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DependencyIdentity {
    pub(crate) input_digest: String,
    pub(crate) payload_digest: String,
}

impl Registry {
    #[cfg(windows)]
    pub(crate) fn bind_inputs(
        &self,
        id: ResourceId,
        canonical: &[u8],
    ) -> Result<(), RegistryError> {
        let rows=self.db()?.execute(
            "UPDATE dependency_payloads SET input_binding=?1 WHERE resource_id=?2 AND input_digest=?3
             AND input_binding IS NULL AND payload_digest IS NULL
             AND EXISTS(SELECT 1 FROM records WHERE id=?2 AND stage='intent')",
            params![canonical,id.to_string(),crate::source::hash(canonical)])?;
        if rows != 1 {
            return Err(RegistryError::Transition);
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn ready_payload(
        &self,
        canonical: &[u8],
    ) -> Result<Option<(ResourceId, DependencyIdentity)>, RegistryError> {
        let input_digest = crate::source::hash(canonical);
        let row:Option<(String,String)>=self.db()?.query_row(
            "SELECT d.resource_id,d.payload_digest FROM dependency_payloads d JOIN records r ON d.resource_id=r.id
             WHERE d.input_digest=?1 AND d.input_binding=?2 AND r.stage='cleaned' AND d.payload_digest IS NOT NULL",
            params![input_digest,canonical],|row| Ok((row.get(0)?,row.get(1)?))).optional()?;
        let Some((resource, payload_digest)) = row else {
            return Ok(None);
        };
        let identity = DependencyIdentity {
            input_digest,
            payload_digest,
        };
        self.verified_dependency_payload(&identity)?;
        Ok(Some((
            resource.parse().map_err(|_| RegistryError::Corrupt)?,
            identity,
        )))
    }

    /// Withdraw the ready identity before removal. An interrupted removal uses
    /// the existing recovery gate and retains both the marker and the quota.
    #[cfg(windows)]
    pub(crate) fn retire_payload(
        &self,
        id: ResourceId,
        identity: &DependencyIdentity,
    ) -> Result<(), RegistryError> {
        self.verified_dependency_payload(identity)?;
        let record = self.get(id)?;
        let directory = self
            .dependency_directory(&record)?
            .ok_or(RegistryError::Corrupt)?;
        for entry in directory.entries().map_err(|_| RegistryError::Corrupt)? {
            let name = entry.map_err(|_| RegistryError::Corrupt)?.file_name();
            if name != OWNER && name != PAYLOAD {
                return Err(RegistryError::Corrupt);
            }
        }
        let mut db = self.db()?;
        let tx = db.transaction()?;
        require_one(tx.execute(
            "UPDATE records SET stage='cleaning' WHERE id=?1 AND stage='cleaned'
             AND NOT EXISTS (SELECT 1 FROM records WHERE stage<>'cleaned')",
            [id.to_string()],
        )?)?;
        require_one(tx.execute(
            "UPDATE dependency_payloads SET payload_digest=NULL WHERE resource_id=?1
             AND input_digest=?2 AND payload_digest=?3 AND input_binding IS NOT NULL",
            params![
                id.to_string(),
                identity.input_digest,
                identity.payload_digest
            ],
        )?)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn verify_dependency_reservation(
        &self,
        id: ResourceId,
        input_digest: &str,
    ) -> Result<(), RegistryError> {
        let matched: bool = self.db()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM dependency_payloads
                           WHERE resource_id=?1 AND input_digest=?2 AND payload_digest IS NULL)",
            params![id.to_string(), input_digest],
            |row| row.get(0),
        )?;
        if !matched {
            return Err(RegistryError::Transition);
        }
        Ok(())
    }

    pub(crate) fn dependency_staging_path(
        &self,
        id: ResourceId,
        input_digest: &str,
    ) -> Result<PathBuf, RegistryError> {
        self.verify_dependency_reservation(id, input_digest)?;
        let record = self.get(id)?;
        let owned = self
            .dependency_directory(&record)?
            .ok_or(RegistryError::Corrupt)?;
        open_child(&owned, STAGING).map_err(|_| RegistryError::Corrupt)?;
        Ok(self
            ._root
            .canonical_path()
            .join(ROOT)
            .join(id.to_string())
            .join(STAGING))
    }

    pub(crate) fn verify_dependency_image(
        &self,
        identity: &DependencyIdentity,
        image: &crate::safety::ImageIdentity,
    ) -> Result<(), RegistryError> {
        let binding:Vec<u8>=self.db()?.query_row("SELECT input_binding FROM dependency_payloads WHERE input_digest=?1 AND payload_digest=?2 AND input_binding IS NOT NULL",params![identity.input_digest,identity.payload_digest],|row|row.get(0))?;
        if crate::source::hash(&binding) != identity.input_digest {
            return Err(RegistryError::Corrupt);
        }
        let data: serde_json::Value =
            serde_json::from_slice(&binding).map_err(|_| RegistryError::Corrupt)?;
        let profile = if image.id == crate::safety::FIXTURE_IMAGE_ID
            && image.reference == crate::safety::FIXTURE_IMAGE
        {
            "havoc/python/wheels/v1"
        } else if image.id == crate::mutation_plan::NODE_IMAGE_ID
            && image.reference == crate::mutation_plan::NODE_IMAGE
        {
            "havoc/node/npm/v1"
        } else {
            return Err(RegistryError::Transition);
        };
        if data[0] != profile || data[1] != image.reference || data[2] != image.id {
            return Err(RegistryError::Transition);
        }
        Ok(())
    }

    pub(crate) fn verified_dependency_payload(
        &self,
        identity: &DependencyIdentity,
    ) -> Result<PathBuf, RegistryError> {
        let resource: String = self
            .db()?
            .query_row(
                "SELECT d.resource_id FROM dependency_payloads d
             JOIN records r ON r.id=d.resource_id
             WHERE d.input_digest=?1 AND d.payload_digest=?2 AND r.stage='cleaned'",
                params![identity.input_digest, identity.payload_digest],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(RegistryError::Transition)?;
        let id = resource.parse().map_err(|_| RegistryError::Corrupt)?;
        let record = self.get(id)?;
        let directory = self
            .dependency_directory(&record)?
            .ok_or(RegistryError::Corrupt)?;
        let payload = open_child(&directory, PAYLOAD).map_err(|_| RegistryError::Corrupt)?;
        let digest =
            crate::dependency_lock::bundle::published_digest(&payload, &identity.input_digest)
                .map_err(|_| RegistryError::Corrupt)?;
        if digest != identity.payload_digest {
            return Err(RegistryError::Corrupt);
        }
        Ok(self
            ._root
            .canonical_path()
            .join(ROOT)
            .join(resource)
            .join(PAYLOAD))
    }

    /// Reserve the peak allocation before creating entries. The existing resource
    /// intent blocks other work until staging and any container are reconciled.
    pub(crate) fn reserve_dependency_staging(
        &self,
        id: ResourceId,
        input_digest: &str,
    ) -> Result<PathBuf, RegistryError> {
        if !valid_digest(input_digest) {
            return Err(RegistryError::Corrupt);
        }
        let record = self.get(id)?;
        {
            let mut db = self.db()?;
            let tx = db.transaction()?;
            let (other_intents, reserved): (bool, i64) = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE stage<>'cleaned' AND id<>?1),
                        (SELECT COALESCE(SUM(reserved_bytes),0) FROM dependency_payloads)",
                [id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if !(0..=TOTAL_BYTES - WORK_BYTES).contains(&reserved) {
                return Err(RegistryError::DependencyQuota);
            }
            if other_intents {
                return Err(RegistryError::Pending);
            }
            require_one(tx.execute(
                "INSERT INTO dependency_payloads(resource_id,input_digest,reserved_bytes)
                 SELECT id,?2,?3 FROM records WHERE id=?1 AND stage='intent'
                   AND NOT EXISTS(SELECT 1 FROM dependency_payloads WHERE input_digest=?2)",
                params![id.to_string(), input_digest, WORK_BYTES],
            )?)?;
            tx.commit()?;
        }
        let root_path = ensure_child(&self._root, ROOT)?;
        let root = open_child(self._root.directory(), ROOT).map_err(|_| RegistryError::Corrupt)?;
        let name = id.to_string();
        root.create_dir(&name)
            .map_err(|_| RegistryError::Unavailable)?;
        let owned = open_child(&root, &name).map_err(|_| RegistryError::Corrupt)?;
        let mut marker = owned
            .open_with(
                OWNER,
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .follow(FollowSymlinks::No),
            )
            .map_err(|_| RegistryError::Unavailable)?;
        marker
            .write_all(record.owner.to_string().as_bytes())
            .map_err(|_| RegistryError::Unavailable)?;
        marker.sync_all().map_err(|_| RegistryError::Unavailable)?;
        owned
            .create_dir(STAGING)
            .map_err(|_| RegistryError::Unavailable)?;
        Ok(root_path.join(name).join(STAGING))
    }

    // Publication renames within the allocation. If the DB commit does not
    // persist, normal recovery discards the entire unpublished directory.
    pub(crate) fn publish_dependency_payload(
        &self,
        id: ResourceId,
        verified: crate::dependency_lock::bundle::VerifiedBundle,
    ) -> Result<(), RegistryError> {
        let record = self.get(id)?;
        if record.stage != Stage::Running {
            return Err(RegistryError::Transition);
        }
        let (directory, input_digest, payload_digest) = verified.into_parts();
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM dependency_payloads
                           WHERE resource_id=?1 AND input_digest=?2 AND payload_digest IS NULL)",
            params![id.to_string(), input_digest],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(RegistryError::Transition);
        }
        let owned = self
            .dependency_directory(&record)?
            .ok_or(RegistryError::Corrupt)?;
        let staging = open_child(&owned, STAGING).map_err(|_| RegistryError::Corrupt)?;
        let expected = self
            ._root
            .canonical_path()
            .join(ROOT)
            .join(id.to_string())
            .join(STAGING);
        if directory.path().parent() != Some(expected.as_path()) {
            return Err(RegistryError::Corrupt);
        }
        let name = directory
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(RegistryError::Corrupt)?;
        let candidate = open_child(&staging, name).map_err(|_| RegistryError::Corrupt)?;
        if crate::dependency_lock::bundle::published_digest(&candidate, &input_digest)
            .map_err(|_| RegistryError::Corrupt)?
            != payload_digest
        {
            return Err(RegistryError::Corrupt);
        }
        drop(candidate);
        match owned.symlink_metadata(PAYLOAD) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(RegistryError::Corrupt),
        }
        staging
            .rename(name, &owned, PAYLOAD)
            .map_err(|_| RegistryError::Unavailable)?;
        require_one(tx.execute(
            "UPDATE dependency_payloads SET payload_digest=?2 WHERE resource_id=?1",
            params![id.to_string(), payload_digest],
        )?)?;
        tx.commit()?;
        Ok(())
    }

    fn dependency_directory(&self, record: &Record) -> Result<Option<Dir>, RegistryError> {
        let Some(root) = child_if_present(self._root.directory(), ROOT)? else {
            return Ok(None);
        };
        let Some(owned) = child_if_present(&root, &record.id.to_string())? else {
            return Ok(None);
        };
        let mut marker = String::new();
        open_file(&owned, OWNER)
            .map_err(|_| RegistryError::Corrupt)?
            .take(37)
            .read_to_string(&mut marker)
            .map_err(|_| RegistryError::Corrupt)?;
        if marker != record.owner.to_string() {
            return Err(RegistryError::Corrupt);
        }
        Ok(Some(owned))
    }

    pub(super) fn cleanup_dependency_staging(&self, record: &Record) -> Result<(), RegistryError> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let Some(published) = tx
            .query_row(
                "SELECT payload_digest IS NOT NULL FROM dependency_payloads WHERE resource_id=?1",
                [record.id.to_string()],
                |row| row.get::<_, bool>(0),
            )
            .optional()?
        else {
            return Ok(());
        };
        // A crash between mkdir and marker creation can leave an empty
        // directory. Only remove it non-recursively without an owner marker.
        if !published
            && let Some(root) = child_if_present(self._root.directory(), ROOT)?
            && let Some(owned) = child_if_present(&root, &record.id.to_string())?
            && matches!(owned.symlink_metadata(OWNER), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            drop(owned);
            root.remove_dir(record.id.to_string())
                .map_err(|_| RegistryError::Cleanup)?;
        }
        if let Some(directory) = self.dependency_directory(record)? {
            if published {
                open_child(&directory, PAYLOAD).map_err(|_| RegistryError::Corrupt)?;
                remove_child(&directory, STAGING)?;
                require_one(tx.execute(
                    "UPDATE dependency_payloads SET reserved_bytes=?2 WHERE resource_id=?1",
                    params![record.id.to_string(), READY_BYTES],
                )?)?;
            } else {
                directory
                    .remove_open_dir_all()
                    .map_err(|_| RegistryError::Cleanup)?;
                if self.dependency_directory(record)?.is_some() {
                    return Err(RegistryError::Cleanup);
                }
            }
        } else if published {
            return Err(RegistryError::Corrupt);
        }
        if !published {
            require_one(tx.execute(
                "DELETE FROM dependency_payloads WHERE resource_id=?1",
                [record.id.to_string()],
            )?)?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn remove_child(parent: &Dir, name: &str) -> Result<(), RegistryError> {
    if let Some(child) = child_if_present(parent, name)? {
        child
            .remove_open_dir_all()
            .map_err(|_| RegistryError::Cleanup)?;
    }
    if child_if_present(parent, name)?.is_some() {
        return Err(RegistryError::Cleanup);
    }
    Ok(())
}

fn child_if_present(parent: &Dir, name: &str) -> Result<Option<Dir>, RegistryError> {
    match parent.symlink_metadata(name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(_) => open_child(parent, name)
            .map(Some)
            .map_err(|_| RegistryError::Corrupt),
        Err(_) => Err(RegistryError::Unavailable),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::dependency_lock::bundle::{ExpectedFile, verify_into_staging};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    const DIGEST: &str = "0101010101010101010101010101010101010101010101010101010101010101";

    #[test]
    fn legacy_payloads_cannot_acquire_a_binding_by_migration() {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry::open(root.path()).unwrap();
        let db = registry.db().unwrap();
        db.execute_batch(
            "ALTER TABLE dependency_payloads DROP COLUMN input_binding; PRAGMA user_version=7;",
        )
        .unwrap();
        let canonical = b"legacy";
        db.execute("INSERT INTO dependency_payloads(resource_id,input_digest,payload_digest,reserved_bytes) VALUES ('legacy',?1,?2,1)",params![crate::source::hash(canonical),"a".repeat(64)]).unwrap();
        drop(db);
        drop(registry);
        let registry = Registry::open(root.path()).unwrap();
        assert!(registry.ready_payload(canonical).unwrap().is_none());
        assert!(registry.db().unwrap().query_row("SELECT input_binding IS NULL FROM dependency_payloads WHERE resource_id='legacy'",[],|r|r.get::<_,bool>(0)).unwrap());
    }

    #[test]
    fn restart_reclaims_reserved_staging_and_rolls_back_uncommitted_rename() {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry::open(root.path()).unwrap();
        let record = registry.reserve().unwrap();
        let stage = registry
            .reserve_dependency_staging(record.id, DIGEST)
            .unwrap();
        std::fs::write(stage.join("partial"), b"unfinished").unwrap();
        let payload = stage.parent().unwrap().join(PAYLOAD);
        std::fs::create_dir(&payload).unwrap();
        assert!(matches!(registry.reserve(), Err(RegistryError::Pending)));
        drop(registry);
        let registry = Registry::open(root.path()).unwrap();
        registry.cleanup_prepared(record.id).unwrap();
        assert!(!stage.exists());
        assert!(!payload.exists());
        assert!(registry.pending().unwrap().is_empty());
        let replacement = registry.reserve().unwrap();
        registry
            .reserve_dependency_staging(replacement.id, DIGEST)
            .unwrap();
        registry.cleanup_prepared(replacement.id).unwrap();
    }

    #[test]
    fn publication_retains_only_verified_payload_after_owned_runtime_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let registry = Registry::open(root.path()).unwrap();
        let record = registry.reserve().unwrap();
        let stage = registry
            .reserve_dependency_staging(record.id, DIGEST)
            .unwrap();
        let mut wire = b"HAVDEP01".to_vec();
        wire.extend([1; 32]);
        wire.extend(4u16.to_le_bytes());
        wire.extend(b"file");
        wire.extend(4u64.to_le_bytes());
        wire.extend(b"data");
        let expected = BTreeMap::from([(
            "file".into(),
            ExpectedFile {
                size: 4,
                sha256: Sha256::digest(b"data").into(),
            },
        )]);
        let verified = verify_into_staging(&wire[..], &[1; 32], &expected, &stage).unwrap();
        registry.prepared(record.id).unwrap();
        registry.creating(record.id).unwrap();
        registry.registered(record.id, DIGEST).unwrap();
        registry.running(record.id).unwrap();
        registry
            .publish_dependency_payload(record.id, verified)
            .unwrap();
        assert_eq!(registry.pending().unwrap().len(), 1);
        registry.begin_cleanup(record.id).unwrap();
        registry.conclude_cleanup(record.id, true).unwrap();
        assert_eq!(
            std::fs::read(stage.parent().unwrap().join(PAYLOAD).join("file")).unwrap(),
            b"data"
        );
        assert!(!stage.exists());
        assert!(registry.pending().unwrap().is_empty());
    }
}
