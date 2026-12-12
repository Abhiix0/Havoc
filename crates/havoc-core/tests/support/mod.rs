use std::path::Path;

use havoc_core::registry::Registry;

/// Drop disposable files only after the durable registry proves there is no pending work.
pub struct TestStore(Option<tempfile::TempDir>);

impl TestStore {
    pub fn new() -> Self {
        Self::from_temp(tempfile::tempdir().unwrap())
    }

    pub fn from_temp(temp: tempfile::TempDir) -> Self {
        Self(Some(temp))
    }

    pub fn path(&self) -> &Path {
        self.0.as_ref().unwrap().path()
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        let Some(temp) = self.0.take() else {
            return;
        };
        let clean = Registry::open(temp.path())
            .and_then(|registry| registry.pending())
            .is_ok_and(|rows| rows.is_empty());
        if !clean {
            eprintln!(
                "Unresolved Docker test registry retained at {}",
                temp.keep().display()
            );
        }
    }
}
