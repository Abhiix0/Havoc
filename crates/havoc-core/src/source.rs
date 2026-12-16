//! Capability-scoped parsing of UTF-8 project source.

use std::{
    io::Read,
    ops::{ControlFlow, Range},
    path::Path,
};

use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tree_sitter::{Node, ParseOptions, Parser, Tree};

use crate::{
    project::{ProjectRoot, linked_or_offline, open_child},
    snapshot::{excluded, open_file},
};

const MAX_ENTRIES: usize = 4_096;
const MAX_DEPTH: usize = 10;
const MAX_FILES: usize = 64;
pub(crate) const MAX_FILE_BYTES: usize = 128 * 1024;
const MAX_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_PARSE_CALLBACKS: usize = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    Python,
    JavaScript,
    TypeScript,
    Tsx,
}

impl Language {
    pub fn from_path(path: &str) -> Option<Self> {
        match Path::new(path)
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "py" => Some(Self::Python),
            "js" | "mjs" | "cjs" | "jsx" => Some(Self::JavaScript),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    /// One-based line and Unicode scalar column.
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceFile {
    pub path: String,
    pub language: Language,
    pub sha256: String,
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ParseError {
    #[error("Source is not UTF-8 text.")]
    Encoding,
    #[error("Source parsing exceeded its work limit.")]
    Limit,
    #[error("The source grammar is unavailable.")]
    Grammar,
    #[error("The parser reported invalid syntax.")]
    Syntax { location: Location },
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum SourceIssue {
    Unreadable,
    UnsafeEntry,
    Limit,
    Parse(ParseError),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceWarning {
    pub path: String,
    pub issue: SourceIssue,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReport {
    pub files: Vec<SourceFile>,
    pub warnings: Vec<SourceWarning>,
    pub incomplete: bool,
    pub rejected: bool,
    pub attempted_files: usize,
    pub skipped_files: usize,
    pub bytes_inspected: usize,
    pub exhausted: Vec<Budget>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub file: PreviewFile,
    pub content: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFile {
    path: String,
    language: Option<Language>,
    sha256: String,
    bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewError {
    MissingFile,
    ExcludedFile,
    UnsupportedFormat,
    BinaryText,
    OversizedFile,
    UnsafePath,
    ReadFailed,
}

fn preview_io(error: std::io::Error) -> PreviewError {
    match error.kind() {
        std::io::ErrorKind::NotFound => PreviewError::MissingFile,
        std::io::ErrorKind::NotADirectory => PreviewError::UnsafePath,
        _ => PreviewError::ReadFailed,
    }
}

/// Open one eligible text file through the selected directory capability.
pub fn preview(root: &ProjectRoot, path: &str) -> Result<Preview, PreviewError> {
    use crate::snapshot::{SnapshotError, portable_key};

    if path.len() > 4096 {
        return Err(PreviewError::UnsafePath);
    }
    let parts = path
        .split('/')
        .map(|name| {
            let key = portable_key(name).map_err(|_| PreviewError::UnsafePath)?;
            if excluded(&key).is_some() {
                return Err(PreviewError::ExcludedFile);
            }
            Ok((name, key))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut parts = parts.into_iter().peekable();
    let mut parent = None;
    while let Some((name, key)) = parts.next() {
        let directory = parent.as_ref().unwrap_or_else(|| root.directory());
        let metadata = directory.symlink_metadata(name).map_err(preview_io)?;
        if linked_or_offline(&metadata) {
            return Err(PreviewError::UnsafePath);
        }
        if parts.peek().is_some() {
            parent = Some(open_child(directory, name).map_err(|error| match error {
                crate::project::DiscoveryError::MissingRoot => PreviewError::MissingFile,
                crate::project::DiscoveryError::LinkedRoot
                | crate::project::DiscoveryError::NotDirectory => PreviewError::UnsafePath,
                _ => PreviewError::ReadFailed,
            })?);
            continue;
        }

        let language = Language::from_path(name);
        let text = key.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "xml"
                    | "md"
                    | "txt"
                    | "html"
                    | "css"
                    | "ini"
                    | "cfg"
            )
        }) || matches!(
            key.as_str(),
            "dockerfile"
                | "makefile"
                | "license"
                | "readme"
                | ".editorconfig"
                | ".gitignore"
                | ".gitattributes"
        );
        if !metadata.is_file() {
            return Err(PreviewError::UnsafePath);
        }
        if language.is_none() && !text {
            return Err(PreviewError::UnsupportedFormat);
        }
        if metadata.len() > MAX_FILE_BYTES as u64 {
            return Err(PreviewError::OversizedFile);
        }
        let file = open_file(directory, name).map_err(|error| match error {
            SnapshotError::UnsafeEntry => PreviewError::UnsafePath,
            _ => PreviewError::ReadFailed,
        })?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(preview_io)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(PreviewError::OversizedFile);
        }
        let content = String::from_utf8(bytes).map_err(|_| PreviewError::BinaryText)?;
        if content
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n' | '\x0c'))
        {
            return Err(PreviewError::BinaryText);
        }
        return Ok(Preview {
            file: PreviewFile {
                path: path.to_owned(),
                language,
                sha256: format!("{:x}", Sha256::digest(content.as_bytes())),
                bytes: content.len(),
            },
            content,
        });
    }
    Err(PreviewError::UnsafePath)
}

#[cfg(all(test, windows))]
mod preview_tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_text_without_requiring_syntax_or_discovery_capacity() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| fs::write(folder.path().join(path), text).unwrap();
        for i in 0..70 {
            write(&format!("a{i:02}.py"), "value = 1");
        }
        for (name, text) in [
            ("README.md", "<script>throw Error()</script>"),
            ("package.json", "{}"),
            ("pyproject.toml", "[project]"),
            ("Dockerfile", "FROM scratch"),
            ("valid.tsx", "const x = <div/>;"),
            ("zz.py", "def ("),
        ] {
            write(name, text);
        }
        let root = ProjectRoot::open(folder.path()).unwrap();
        assert!(!inspect(&root).files.iter().any(|file| file.path == "zz.py"));
        for name in [
            "README.md",
            "package.json",
            "pyproject.toml",
            "Dockerfile",
            "valid.tsx",
            "zz.py",
        ] {
            assert_eq!(
                preview(&root, name).unwrap().content.as_bytes(),
                fs::read(folder.path().join(name)).unwrap()
            );
        }
    }

    #[test]
    fn classifies_exclusions_path_errors_and_file_limits() {
        use PreviewError::*;
        let folder = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("border.txt", vec![b'a'; MAX_FILE_BYTES]),
            ("large.py", vec![b'x'; MAX_FILE_BYTES + 1]),
            ("binary.txt", b"x\0y".to_vec()),
            ("invalid.txt", vec![0xff]),
            ("unknown.exe", vec![]),
            (".ENV.local", b"fixture".to_vec()),
        ] {
            fs::write(folder.path().join(name), bytes).unwrap();
        }
        let root = ProjectRoot::open(folder.path()).unwrap();
        assert_eq!(
            preview(&root, "border.txt").unwrap().file.bytes,
            MAX_FILE_BYTES
        );
        for (path, error) in [
            ("missing.md", MissingFile),
            ("node_modules/foo.txt", ExcludedFile),
            (".env.local", ExcludedFile),
            ("unknown.exe", UnsupportedFormat),
            ("binary.txt", BinaryText),
            ("invalid.txt", BinaryText),
            ("large.py", OversizedFile),
            ("../outside.py", UnsafePath),
            ("missing/../outside.py", UnsafePath),
            ("C:/outside.py", UnsafePath),
            ("border.txt:stream", UnsafePath),
            ("border.txt /nested.py", UnsafePath),
            ("/outside.py", UnsafePath),
        ] {
            assert_eq!(preview(&root, path).unwrap_err(), error, "{path}");
        }
    }

    #[test]
    fn rejects_a_directory_junction_and_file_links() {
        let folder = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("secret.txt");
        fs::write(&outside_file, "fixture").unwrap();
        let junction = folder.path().join("junction");
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        let root = ProjectRoot::open(folder.path()).unwrap();
        assert_eq!(
            preview(&root, "junction/secret.txt").unwrap_err(),
            PreviewError::UnsafePath
        );
        assert_eq!(
            crate::mutation::discover_scoped(
                &root,
                Scope::Directory {
                    path: "junction".into()
                }
            )
            .err(),
            Some(PreviewError::UnsafePath)
        );
        fs::hard_link(&outside_file, folder.path().join("hardlink.txt")).unwrap();
        assert_eq!(
            preview(&root, "hardlink.txt").unwrap_err(),
            PreviewError::UnsafePath
        );
        match std::os::windows::fs::symlink_file(outside_file, folder.path().join("link.txt")) {
            Ok(()) => assert_eq!(
                preview(&root, "link.txt").unwrap_err(),
                PreviewError::UnsafePath
            ),
            Err(error) if error.raw_os_error() == Some(1314) => {
                eprintln!(
                    "File symlink creation requires Windows privilege. Junction and hard-link checks passed."
                );
            }
            Err(error) => panic!("{error}"),
        }
    }
}

pub fn inspect(root: &ProjectRoot) -> SourceReport {
    scan(root, &Scope::Project, |_, _, _| {}).expect("project root is already validated")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Scope {
    #[default]
    Project,
    Directory {
        path: String,
    },
    File {
        path: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Budget {
    Entries,
    Attempts,
    Bytes,
    AcceptedFiles,
    Depth,
    ParseWork,
    CandidateWork,
}

const MAX_ATTEMPTS: usize = 96;

pub(crate) fn scan(
    root: &ProjectRoot,
    scope: &Scope,
    mut accept: impl FnMut(&SourceFile, &str, &Tree),
) -> Result<SourceReport, PreviewError> {
    let mut scan = Scan {
        report: SourceReport::default(),
        entries: MAX_ENTRIES,
    };
    let (path, single_file) = match scope {
        Scope::Project => {
            scan.walk(root.directory(), "", 0, &mut accept);
            return Ok(scan.report);
        }
        Scope::Directory { path } => (path, false),
        Scope::File { path } => (path, true),
    };
    if path.len() > 4096 || path.split('/').count() > 64 {
        return Err(PreviewError::UnsafePath);
    }
    let mut components = path.split('/').peekable();
    let mut parent = None;
    while let Some(name) = components.next() {
        let key = crate::snapshot::portable_key(name).map_err(|_| PreviewError::UnsafePath)?;
        if excluded(&key).is_some() {
            return Err(PreviewError::ExcludedFile);
        }
        let dir = parent.as_ref().unwrap_or_else(|| root.directory());
        let metadata = dir.symlink_metadata(name).map_err(preview_io)?;
        if linked_or_offline(&metadata) {
            return Err(PreviewError::UnsafePath);
        }
        if single_file && components.peek().is_none() {
            if !metadata.is_file() {
                return Err(PreviewError::UnsafePath);
            }
            let language = Language::from_path(name).ok_or(PreviewError::UnsupportedFormat)?;
            scan.file(
                dir,
                name,
                path.to_owned(),
                language,
                metadata.len(),
                &mut accept,
            );
            return Ok(scan.report);
        }
        if !metadata.is_dir() {
            return Err(PreviewError::UnsafePath);
        }
        parent = Some(open_child(dir, name).map_err(|_| PreviewError::UnsafePath)?);
    }
    scan.walk(
        &parent.ok_or(PreviewError::UnsafePath)?,
        path,
        0,
        &mut accept,
    );
    Ok(scan.report)
}

struct Scan {
    report: SourceReport,
    entries: usize,
}

impl SourceReport {
    pub(crate) fn exhaust(&mut self, budget: Budget) {
        self.incomplete = true;
        if !self.exhausted.contains(&budget) {
            self.exhausted.push(budget);
        }
    }
}

impl Scan {
    fn warn(&mut self, path: &str, issue: SourceIssue) {
        self.report.incomplete = true;
        self.report.rejected = true;
        if self.report.warnings.len() < MAX_FILES {
            self.report.warnings.push(SourceWarning {
                path: path.to_owned(),
                issue,
            });
        }
    }

    fn walk(
        &mut self,
        dir: &Dir,
        prefix: &str,
        depth: usize,
        accept: &mut impl FnMut(&SourceFile, &str, &Tree),
    ) {
        let Ok(entries) = dir.entries() else {
            self.warn(prefix, SourceIssue::Unreadable);
            return;
        };
        let mut names = Vec::new();
        for entry in entries {
            if self.entries == 0 {
                self.report.exhaust(Budget::Entries);
                // Never process a prefix of the filesystem's unordered enumeration.
                return;
            }
            self.entries -= 1;
            match entry
                .ok()
                .and_then(|entry| entry.file_name().into_string().ok())
            {
                Some(name) if excluded(&name.to_ascii_lowercase()).is_none() => names.push(name),
                Some(_) => {}
                None => self.warn(prefix, SourceIssue::Unreadable),
            }
        }
        names.sort_unstable();
        for name in names {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(meta) = dir.symlink_metadata(&name) else {
                self.warn(&path, SourceIssue::Unreadable);
                continue;
            };
            if linked_or_offline(&meta) {
                self.warn(&path, SourceIssue::UnsafeEntry);
            } else if meta.is_dir() {
                if depth == MAX_DEPTH {
                    self.report.exhaust(Budget::Depth);
                } else if let Ok(child) = open_child(dir, &name) {
                    self.walk(&child, &path, depth + 1, accept);
                } else {
                    self.warn(&path, SourceIssue::Unreadable);
                }
            } else if meta.is_file() {
                if let Some(language) = Language::from_path(&path) {
                    self.file(dir, &name, path, language, meta.len(), accept);
                } else {
                    self.report.skipped_files += 1;
                }
            }
        }
    }

    fn file(
        &mut self,
        dir: &Dir,
        name: &str,
        path: String,
        language: Language,
        size: u64,
        accept: &mut impl FnMut(&SourceFile, &str, &Tree),
    ) {
        let budget = if self.report.attempted_files == MAX_ATTEMPTS {
            Some(Budget::Attempts)
        } else if self.report.files.len() == MAX_FILES {
            Some(Budget::AcceptedFiles)
        } else {
            None
        };
        if let Some(budget) = budget {
            self.report.exhaust(budget);
            self.report.skipped_files += 1;
            return;
        }
        self.report.attempted_files += 1;
        let remaining = MAX_SOURCE_BYTES - self.report.bytes_inspected;
        let cap = remaining.saturating_sub(1).min(MAX_FILE_BYTES);
        let issue = if size > MAX_FILE_BYTES as u64 {
            SourceIssue::Limit
        } else if remaining == 0 || size > cap as u64 {
            self.report.exhaust(Budget::Bytes);
            self.report.skipped_files += 1;
            return;
        } else if let Ok(file) = open_file(dir, name) {
            let mut bytes = Vec::new();
            let read = file.take(cap as u64 + 1).read_to_end(&mut bytes);
            self.report.bytes_inspected += bytes.len();
            if read.is_err() {
                SourceIssue::Unreadable
            } else if bytes.len() > cap {
                if cap < MAX_FILE_BYTES {
                    self.report.exhaust(Budget::Bytes);
                    self.report.skipped_files += 1;
                    return;
                }
                SourceIssue::Limit
            } else {
                match parse(language, &bytes) {
                    Ok((text, tree)) => {
                        let file = SourceFile {
                            path,
                            language,
                            sha256: hash(&bytes),
                            bytes: bytes.len(),
                        };
                        accept(&file, text, &tree);
                        self.report.files.push(file);
                        return;
                    }
                    Err(error) => {
                        if error == ParseError::Limit {
                            self.report.exhaust(Budget::ParseWork);
                        }
                        SourceIssue::Parse(error)
                    }
                }
            }
        } else {
            SourceIssue::UnsafeEntry
        };
        self.report.skipped_files += 1;
        self.warn(&path, issue);
    }
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn parse(language: Language, bytes: &[u8]) -> Result<(&str, Tree), ParseError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ParseError::Limit);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::Encoding)?;
    if bytes.contains(&0) {
        return Err(ParseError::Encoding);
    }
    let grammar = match language {
        Language::Python => tree_sitter_python::LANGUAGE,
        Language::JavaScript => tree_sitter_javascript::LANGUAGE,
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
    };
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.into())
        .map_err(|_| ParseError::Grammar)?;
    let mut checks = 0;
    let mut budget = |_state: &tree_sitter::ParseState| {
        checks += 1;
        if checks >= MAX_PARSE_CALLBACKS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let tree = parser
        .parse_with_options(
            &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
            None,
            Some(ParseOptions::new().progress_callback(&mut budget)),
        )
        .ok_or(ParseError::Limit)?;
    let mut node = tree.root_node();
    if node.has_error() {
        // Descend only until the first error, using a cursor to avoid a large work queue.
        for _ in 0..MAX_PARSE_CALLBACKS {
            if node.is_error() || node.is_missing() {
                break;
            }
            let mut cursor = node.walk();
            let Some(next) = node.children(&mut cursor).find(Node::has_error) else {
                break;
            };
            node = next;
        }
        return Err(ParseError::Syntax {
            location: node_location(text, node, false),
        });
    }
    Ok((text, tree))
}

pub(crate) fn node_location(text: &str, node: Node<'_>, at_end: bool) -> Location {
    let (byte, point) = if at_end {
        (node.end_byte(), node.end_position())
    } else {
        (node.start_byte(), node.start_position())
    };
    let column = text
        .get(byte.saturating_sub(point.column)..byte)
        .map_or(point.column, |line| line.chars().count());
    Location {
        line: point.row + 1,
        column: column + 1,
    }
}

pub(crate) fn node_range(node: Node<'_>) -> Range<usize> {
    node.byte_range()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_next_style_tsx_without_accepting_invalid_jsx() {
        let text = br#"'use client';
import Link from "next/link";
type Props = {items: readonly string[]};
const identity = <T,>(value: T): T => value;
export default function Page({items}: Props) {
    return <><Link href="/">Home</Link>{items.map(item =>
        <span key={item}>{identity(item)}</span>
    )}</>;
}
"#;
        let language = Language::from_path("app/page.tsx").unwrap();
        assert_eq!(language, Language::Tsx);
        assert!(parse(language, text).is_ok());
        assert!(matches!(
            parse(language, b"const node = <div>"),
            Err(ParseError::Syntax { .. })
        ));
    }

    #[test]
    fn parses_nested_expressions_and_ignores_operators_inside_strings_and_comments() {
        for (language, source) in [
            (Language::Python, "# <\nx = ('!=', 1 + (2 * 3))"),
            (
                Language::JavaScript,
                "/* < */ const x = ['!=', 1 + (2 * 3)];",
            ),
            (Language::TypeScript, "const x: string = 'a <= b';"),
            (Language::Tsx, "const x = <p>{1 + 2}</p>;"),
        ] {
            assert!(
                !parse(language, source.as_bytes())
                    .unwrap()
                    .1
                    .root_node()
                    .has_error()
            );
        }
    }

    #[test]
    fn reports_errors_encodings_limits_and_unicode_coordinates() {
        let text = "let café = true;";
        let (_, tree) = parse(Language::JavaScript, text.as_bytes()).unwrap();
        let mut node = tree.root_node().descendant_for_byte_range(12, 14).unwrap();
        while node.kind() != "true" {
            node = node.parent().unwrap();
        }
        assert_eq!(node_range(node), 12..16);
        assert_eq!(
            node_location(text, node, false),
            Location {
                line: 1,
                column: 12
            }
        );
        assert!(matches!(
            parse(Language::Python, b"def broken(:"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse(Language::Python, &[255]),
            Err(ParseError::Encoding)
        ));
        assert!(matches!(
            parse(Language::Python, &[b'x'; MAX_FILE_BYTES + 1]),
            Err(ParseError::Limit)
        ));
        assert_eq!(Language::from_path("README.md"), None);
    }

    #[cfg(windows)]
    #[test]
    fn discovery_is_ordered_and_bounded_and_excludes_generated_and_sensitive_files() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        std::fs::write(path.join("b.ts"), "const x: number = 1;").unwrap();
        std::fs::write(path.join("a.py"), "x = True").unwrap();
        std::fs::write(path.join(".env.py"), "would not parse").unwrap();
        std::fs::write(path.join("huge.js"), vec![b'x'; MAX_FILE_BYTES + 1]).unwrap();
        std::fs::create_dir(path.join("node_modules")).unwrap();
        std::fs::write(path.join("node_modules/skipped.js"), "invalid @").unwrap();
        let project = ProjectRoot::open(path).unwrap();
        let report = inspect(&project);
        assert_eq!(
            report
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            ["a.py", "b.ts"]
        );
        assert!(report.incomplete);
        assert_eq!(report.warnings.len(), 1);
    }
}
