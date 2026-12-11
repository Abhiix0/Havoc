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

fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for (name, contents) in files {
        let path = directory.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    directory
}

fn inspect_fixture(files: &[(&str, &str)]) -> ProjectReport {
    let fixture = fixture(files);
    ProjectRoot::open(fixture.path()).unwrap().inspect()
}

#[test]
fn detects_python_from_structured_metadata_requirements_and_lock_presence() {
    let report = inspect_fixture(&[
        (
            "pyproject.toml",
            "[project]\nname = 'example'\nversion = '1.2.3'\ndependencies = ['fastapi>=1']\n[project.optional-dependencies]\ntests = ['pytest>=8']",
        ),
        (
            "requirements.txt",
            "flask>=2\n--index-url https://example.invalid/\n",
        ),
        (
            "setup.cfg",
            "[metadata]\nname = legacy\n[options]\ninstall_requires =\n    example-lib>=1\n",
        ),
        ("setup.py", "this file is never interpreted"),
        ("uv.lock", "only presence matters"),
    ]);
    let info = report.intelligence;
    assert_eq!(info.ecosystems[0].name, "Python");
    assert_eq!(info.package_managers[0].name, "uv");
    let project = info
        .manifests
        .iter()
        .find(|item| item.path == "pyproject.toml")
        .unwrap();
    assert_eq!(project.name.as_deref(), Some("example"));
    assert_eq!(project.version.as_deref(), Some("1.2.3"));
    assert_eq!(project.dependencies, ["fastapi", "pytest"]);
    assert!(
        info.manifests
            .iter()
            .any(|item| item.dependencies == ["example-lib"])
    );
    assert!(
        info.frameworks
            .iter()
            .any(|item| item.name == "Flask" && item.evidence[0].path == "requirements.txt")
    );
    assert!(report.complete);
}

#[test]
fn detects_javascript_metadata_and_git_marker_without_reading_scripts() {
    let report = inspect_fixture(&[
        (
            "package.json",
            r#"{"name":"@example/app","version":"0.2.0","dependencies":{"express":"file:outside"},"scripts":{"test":"private-input-marker"}}"#,
        ),
        ("package-lock.json", "only presence matters"),
        (".git", "gitdir: outside"),
        ("index.js", "throw new Error('must never execute')"),
    ]);
    let text = serde_json::to_string(&report).unwrap();
    let info = report.intelligence;
    assert_eq!(info.languages[0].name, "JavaScript");
    assert_eq!(info.package_managers[0].name, "npm");
    assert_eq!(info.git.unwrap().path, ".git");
    assert!(info.manifests.iter().any(
        |item| item.name.as_deref() == Some("@example/app") && item.dependencies == ["express"]
    ));
    assert!(!text.contains("private-input-marker"));
    assert!(!text.contains("file:outside"));
    assert!(!text.contains("gitdir:"));
}

#[test]
fn detects_typescript_and_mixed_nested_ecosystems() {
    let fixture = [
        ("api/pyproject.toml", "[project]\nname = 'api'"),
        ("ui/tsconfig.json", "{// JSONC marker\n}"),
        ("ui/pnpm-lock.yaml", ""),
    ];
    let report = inspect_fixture(&fixture);
    let info = report.intelligence;
    assert_eq!(info.ecosystems.len(), 2);
    assert!(
        info.languages
            .iter()
            .any(|item| item.name == "TypeScript" && item.evidence[0].path == "ui/tsconfig.json")
    );
    assert_eq!(info.package_managers[0].name, "pnpm");
    let ts_only = inspect_fixture(&fixture[1..]);
    assert_eq!(ts_only.intelligence.ecosystems.len(), 1);
}

#[test]
fn reports_malformed_and_unsupported_projects() {
    let malformed = inspect_fixture(&[("package.json", "{broken"), ("pyproject.toml", "[broken")]);
    assert_eq!(
        malformed
            .warnings
            .iter()
            .filter(|warning| warning.code == WarningCode::MalformedManifest)
            .count(),
        2
    );
    assert!(!malformed.complete);
    let unsupported = inspect_fixture(&[("README.md", "# Other")]);
    assert!(unsupported.intelligence.ecosystems.is_empty());
    assert!(unsupported.complete);
}

#[test]
fn never_reads_oversized_or_hard_linked_manifests_or_sensitive_non_manifests() {
    let directory = fixture(&[
        (".env", "private-test-marker"),
        ("id_rsa", "private-test-marker"),
        ("setup.py", "marker only"),
    ]);
    let root = directory.path();
    let package = fs::File::create(root.join("package.json")).unwrap();
    package.set_len(300_000).unwrap();
    fs::hard_link(root.join(".env"), root.join("requirements.txt")).unwrap();
    let report = ProjectRoot::open(root).unwrap().inspect();
    assert!(report.warnings.iter().any(
        |warning| warning.path == "package.json" && warning.code == WarningCode::ManifestLimit
    ));
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.path == "requirements.txt"
                && warning.code == WarningCode::LinkSkipped)
    );
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("private-test-marker")
    );
}
