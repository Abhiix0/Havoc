use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, ffi::OsString, path::Path};

/// The compatibility fixtures are flat. Fail on unexpected directories or links.
pub fn inventory(root: &Path) -> BTreeMap<OsString, String> {
    std::fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            (
                entry.file_name(),
                format!("{:x}", Sha256::digest(std::fs::read(entry.path()).unwrap())),
            )
        })
        .collect()
}
