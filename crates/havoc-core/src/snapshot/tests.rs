use super::*;

#[test]
fn cancellation_before_and_during_copy_cleans_owned_payload() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let original = tempfile::tempdir().unwrap();
    let bytes = vec![b'x'; 256 * 1024];
    std::fs::write(original.path().join("module.py"), &bytes).unwrap();
    let project = ProjectRoot::open(original.path()).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let store = SnapshotStore::open(directory.path()).unwrap();
    for threshold in [1, 9] {
        let (cancel, requests) = tokio::sync::watch::channel(false);
        let checks = AtomicUsize::new(0);
        let mut control = Preparation::new(requests);
        control.check_hook = Some(Box::new(move || {
            if checks.fetch_add(1, Ordering::Relaxed) + 1 == threshold {
                cancel.send_replace(true);
            }
        }));
        let id = ResourceId::new();
        assert_eq!(
            store.copy_project_tracked(id, ResourceId::new(), &project, Some(&control)),
            Err(SnapshotError::Cancelled)
        );
        assert!(!directory.path().join(id.to_string()).exists());
        assert_eq!(
            std::fs::read(original.path().join("module.py")).unwrap(),
            bytes
        );
    }
}

#[test]
fn rejects_nonportable_and_escaping_names_and_detects_case_collisions() {
    for name in [
        "..",
        ".",
        "file:stream",
        "a/b",
        "a\\b",
        "aux.txt",
        "name.",
        "name ",
        "C:",
    ] {
        assert_eq!(portable_key(name), Err(SnapshotError::UnsafeName));
    }
    assert_eq!(portable_key("ReadMe.md"), portable_key("README.MD"));
}

#[test]
fn copies_hashes_and_excludes_sensitive_and_generated_entries_without_touching_source() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("main.py"), "print(42)").unwrap();
    std::fs::write(src.path().join(".env"), "example marker").unwrap();
    std::fs::create_dir(src.path().join("target")).unwrap();
    let root = ProjectRoot::open(src.path()).unwrap();
    let store = SnapshotStore::open(dest.path()).unwrap();
    let id = ResourceId::new();
    let owner = ResourceId::new();
    let copy = store.copy_project(id, owner, &root).unwrap();
    assert_eq!(
        copy.inventory.files[0].sha256,
        format!("{:x}", Sha256::digest(b"print(42)"))
    );
    assert_eq!(copy.inventory.exclusions.len(), 2);
    let target = dest.path().join(id.to_string()).join("files/main.py");
    std::fs::write(target, "changed snapshot").unwrap();
    assert_eq!(
        std::fs::read(src.path().join("main.py")).unwrap(),
        b"print(42)"
    );
    assert_eq!(store.verify(id, owner), Err(SnapshotError::Integrity));
    assert_eq!(
        store.cleanup(id, ResourceId::new()),
        Err(SnapshotError::Ownership)
    );
    store.cleanup(id, owner).unwrap();
    store.cleanup(id, owner).unwrap();
    assert_eq!(
        std::fs::read(src.path().join(".env")).unwrap(),
        b"example marker"
    );
}

#[test]
fn shares_sensitive_path_exclusions_across_project_operations() {
    use crate::source::{PreviewError, Scope, preview};
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let files = [
        ".NETRC",
        ".git-credentials",
        "id_ECDSA",
        "store.JKS",
        "file.keystore",
    ];
    for name in files {
        std::fs::write(src.path().join(name), "fixture marker").unwrap();
    }
    std::fs::create_dir(src.path().join(".Kube")).unwrap();
    std::fs::write(src.path().join(".Kube/config.py"), "x = 1 + 2").unwrap();
    std::fs::write(src.path().join("main.py"), "x = 1 + 2").unwrap();
    let root = ProjectRoot::open(src.path()).unwrap();
    assert_eq!(
        root.inspect()
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        ["main.py"]
    );
    for path in files.into_iter().chain([".Kube/config.py"]) {
        assert_eq!(
            preview(&root, path).unwrap_err(),
            PreviewError::ExcludedFile
        );
    }
    assert_eq!(
        crate::mutation::discover_scoped(
            &root,
            Scope::Directory {
                path: ".Kube".into()
            }
        )
        .err(),
        Some(PreviewError::ExcludedFile)
    );
    let store = SnapshotStore::open(dest.path()).unwrap();
    let id = ResourceId::new();
    let owner = ResourceId::new();
    let snapshot = store.copy_project(id, owner, &root).unwrap();
    assert_eq!(snapshot.inventory.exclusions.len(), files.len() + 1);
    assert_eq!(snapshot.inventory.files.len(), 1);
    assert_eq!(snapshot.inventory.files[0].path, "main.py");
    store.cleanup(id, owner).unwrap();
}

#[test]
fn rejects_source_changes_and_removes_the_partial_snapshot() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let file = src.path().join("main.py");
    std::fs::write(&file, "original").unwrap();
    let source = ProjectRoot::open(src.path()).unwrap();
    let store = SnapshotStore::open(dest.path()).unwrap();
    let id = ResourceId::new();
    let owner = ResourceId::new();
    let result = store.copy_and_verify(id, owner, &source, None, false, || {
        std::fs::write(&file, "concurrent").unwrap()
    });
    assert_eq!(result, Err(SnapshotError::SourceChanged));
    assert!(!dest.path().join(id.to_string()).exists());
}

#[test]
fn rejects_sizes_links_and_destination_collisions() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(src.path().join("large")).unwrap();
    file.set_len(MAX_FILE + 1).unwrap();
    drop(file);
    let root = ProjectRoot::open(src.path()).unwrap();
    let store = SnapshotStore::open(dest.path()).unwrap();
    let owner = ResourceId::new();
    assert_eq!(
        store.copy_project(ResourceId::new(), owner, &root),
        Err(SnapshotError::Limit)
    );
    std::fs::remove_file(src.path().join("large")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target");
    std::fs::write(&target, "outside fixture").unwrap();
    std::fs::hard_link(&target, src.path().join("alias")).unwrap();
    assert_eq!(
        store.copy_project(ResourceId::new(), owner, &root),
        Err(SnapshotError::UnsafeEntry)
    );
    let id = ResourceId::new();
    store.create_fixture(id, owner).unwrap();
    assert_eq!(
        store.create_fixture(id, owner),
        Err(SnapshotError::Collision)
    );
    assert!(store.fixture_payload(id, owner).is_ok());
}
