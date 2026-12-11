use super::*;
use std::{fs, os::windows::fs::symlink_dir};

#[test]
fn lists_project_deterministically_and_skips_generated_directories() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/b.rs"), "").unwrap();
    fs::write(dir.path().join("a.txt"), "").unwrap();
    fs::create_dir(dir.path().join("NODE_MODULES")).unwrap();
    let report = ProjectRoot::open(dir.path()).unwrap().inspect();
    assert_eq!(
        report.name,
        dir.path().file_name().unwrap().to_str().unwrap()
    );
    assert_eq!(
        fs::canonicalize(&report.root).unwrap(),
        fs::canonicalize(dir.path()).unwrap()
    );
    assert_eq!(
        report
            .entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        ["a.txt", "src", "src/b.rs"]
    );
    assert!(report.complete);
}

#[test]
fn validates_missing_non_directory_empty_and_network_roots() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        ProjectRoot::open(&dir.path().join("missing")),
        Err(DiscoveryError::MissingRoot)
    ));
    assert!(
        ProjectRoot::open(dir.path())
            .unwrap()
            .inspect()
            .entries
            .is_empty()
    );
    fs::write(dir.path().join("file"), "").unwrap();
    assert!(matches!(
        ProjectRoot::open(&dir.path().join("file")),
        Err(DiscoveryError::NotDirectory)
    ));
    assert!(matches!(
        ProjectRoot::open(Path::new(r"\\invalid.example\share")),
        Err(DiscoveryError::NonLocalRoot)
    ));
}

#[test]
fn bounds_oversized_and_deep_trees() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b/c")).unwrap();
    for index in 0..10 {
        fs::write(dir.path().join(format!("generated-{index}")), "").unwrap();
    }
    let root = ProjectRoot::open(dir.path()).unwrap();
    let oversized = root.inspect_with_limits(MAX_DEPTH, 4);
    assert!(oversized.entries.len() <= 4);
    assert!(!oversized.complete);
    assert!(
        oversized
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::EntryLimit)
    );
    let shallow = root.inspect_with_limits(1, MAX_ENTRIES);
    assert!(
        shallow
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::DepthLimit)
    );
    assert!(!shallow.entries.iter().any(|entry| entry.path == "a/b"));
}

#[test]
fn a_locked_child_is_incomplete_without_panicking() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("secret.txt"), "hidden").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(child)
        .unwrap();
    let report = ProjectRoot::open(dir.path()).unwrap().inspect();
    assert!(!report.complete);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == WarningCode::Inaccessible)
    );
    assert!(
        !report
            .entries
            .iter()
            .any(|entry| entry.path == "child/secret.txt")
    );
}

#[test]
fn symlink_cannot_escape_the_selected_tree_when_supported() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("outside.txt"), "").unwrap();
    let link = root.path().join("redirect");
    if let Err(error) = symlink_dir(outside.path(), &link) {
        assert!(matches!(error.raw_os_error(), Some(5 | 1314)), "{error}");
        return;
    }
    let report = ProjectRoot::open(root.path()).unwrap().inspect();
    assert!(report.entries.is_empty());
    assert_eq!(report.warnings[0].code, WarningCode::LinkSkipped);
    assert!(matches!(
        ProjectRoot::open(&link),
        Err(DiscoveryError::LinkedRoot)
    ));
}
