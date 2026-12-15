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
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub file: SourceFile,
    pub content: String,
}

/// Resolve only exact entries accepted by the bounded, handle-relative source scanner.
/// The caller's string is never joined to a filesystem path.
pub fn preview(root: &ProjectRoot, path: &str) -> Option<Preview> {
    if path.len() > 4096
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        || Language::from_path(path).is_none()
    {
        return None;
    }
    let mut result = None;
    scan(root, |file, content, _| {
        if file.path == path {
            result = Some(Preview {
                file: file.clone(),
                content: content.to_owned(),
            });
        }
    });
    result
}

#[cfg(all(windows, test))]
#[test]
fn previews_only_supported_relative_scanned_sources() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ok.py"), "x = 1").unwrap();
    std::fs::write(dir.path().join("large.py"), vec![b'x'; MAX_FILE_BYTES + 1]).unwrap();
    let root = ProjectRoot::open(dir.path()).unwrap();
    assert_eq!(preview(&root, "ok.py").unwrap().content, "x = 1");
    for bad in [
        "../ok.py",
        "./ok.py",
        "large.py",
        "\\ok.py",
        "C:/ok.py",
        "ok.py:stream",
        "ok.txt",
        "/ok.py",
        "a//ok.py",
    ] {
        assert!(preview(&root, bad).is_none());
    }
}

pub fn inspect(root: &ProjectRoot) -> SourceReport {
    scan(root, |_, _, _| {})
}

pub(crate) fn scan(
    root: &ProjectRoot,
    mut accept: impl FnMut(&SourceFile, &str, &Tree),
) -> SourceReport {
    let mut scan = Scan {
        report: SourceReport::default(),
        entries: MAX_ENTRIES,
        files: MAX_FILES,
        bytes: MAX_SOURCE_BYTES,
    };
    scan.walk(root.directory(), "", 0, &mut accept);
    scan.report
}

struct Scan {
    report: SourceReport,
    entries: usize,
    files: usize,
    bytes: usize,
}

impl Scan {
    fn warn(&mut self, path: &str, issue: SourceIssue) {
        self.report.incomplete = true;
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
                self.warn(prefix, SourceIssue::Limit);
                // Processing a partial unordered directory would yield nondeterministic results.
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
                    self.warn(&path, SourceIssue::Limit);
                } else if let Ok(child) = open_child(dir, &name) {
                    self.walk(&child, &path, depth + 1, accept);
                } else {
                    self.warn(&path, SourceIssue::Unreadable);
                }
            } else if meta.is_file()
                && let Some(language) = Language::from_path(&path)
            {
                if self.files == 0 || self.bytes == 0 {
                    self.warn(&path, SourceIssue::Limit);
                    return;
                }
                self.files -= 1;
                let cap = self.bytes.min(MAX_FILE_BYTES);
                if meta.len() > cap as u64 {
                    self.warn(&path, SourceIssue::Limit);
                    continue;
                }
                let Ok(file) = open_file(dir, &name) else {
                    self.warn(&path, SourceIssue::UnsafeEntry);
                    continue;
                };
                // Charge attempted reads too. Read one extra byte only to detect growth.
                let mut bytes = Vec::new();
                let read = file.take(cap as u64 + 1).read_to_end(&mut bytes);
                self.bytes = self.bytes.saturating_sub(bytes.len());
                if read.is_err() {
                    self.warn(&path, SourceIssue::Unreadable);
                } else if bytes.len() > cap {
                    self.warn(&path, SourceIssue::Limit);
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
                        }
                        Err(error) => self.warn(&path, SourceIssue::Parse(error)),
                    }
                }
            }
        }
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
