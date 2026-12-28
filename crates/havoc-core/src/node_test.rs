use crate::{
    compatibility::ImportRestriction,
    mutation_plan::{Fixture, TestSpec},
    project::{EntryKind, ProjectReport, ProjectRoot},
    source::Language,
};
use serde::{Deserialize, Serialize};
use std::io::Read;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeTests {
    files: Vec<String>,
}

fn test_path(path: &str) -> bool {
    let name = path.strip_prefix("tests/").unwrap_or(path);
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    path.len() <= 120
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && (stem.ends_with(".test") || stem.ends_with(".spec"))
        && matches!(ext, "js" | "mjs" | "cjs" | "ts" | "mts" | "cts")
}
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() <= 160
        && id.split_once("::").is_some_and(|(path, name)| {
            test_path(path)
                && (1..=90).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_. ()-".contains(&b))
        })
}
pub(crate) fn erasable(source: &str) -> bool {
    let Ok((_, tree)) = crate::source::parse(Language::TypeScript, source.as_bytes()) else {
        return false;
    };
    let mut cursor = tree.walk();
    loop {
        if matches!(
            cursor.node().kind(),
            "enum_declaration"
                | "internal_module"
                | "import_alias"
                | "import_require_clause"
                | "accessibility_modifier"
                | "decorator"
                | "abstract_class_declaration"
                | "readonly"
                | "export_assignment"
        ) {
            return false;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
        }
    }
}

impl NodeTests {
    pub fn discover(root: &ProjectRoot, report: &ProjectReport) -> Result<Self, ImportRestriction> {
        Self::inspect(root, report, false)
    }
    pub(crate) fn inspect(
        root: &ProjectRoot,
        report: &ProjectReport,
        npm: bool,
    ) -> Result<Self, ImportRestriction> {
        use ImportRestriction::*;
        if !report.complete {
            return Err(IncompleteInspection);
        }
        let mut files = Vec::new();
        let mut inspected = 0;
        for entry in &report.entries {
            if entry.kind != EntryKind::File {
                continue;
            }
            let path = &entry.path;
            let leaf = path.rsplit('/').next().unwrap_or_default();
            if Language::from_path(path) == Some(Language::TypeScript) && !leaf.contains(".d.") {
                inspected += 1;
                if inspected > 64 {
                    return Err(IncompleteInspection);
                }
                let preview =
                    crate::source::preview(root, path).map_err(|_| IncompleteInspection)?;
                if !erasable(&preview.content) {
                    return Err(UnsupportedRunner);
                }
            }
            if leaf == "package.json" {
                if path != "package.json" {
                    return Err(UnsupportedRunner);
                }
                let mut bytes = Vec::new();
                crate::snapshot::open_file(root.directory(), path)
                    .map_err(|_| IncompleteInspection)?
                    .take(65537)
                    .read_to_end(&mut bytes)
                    .map_err(|_| IncompleteInspection)?;
                if bytes.len() > 65536 {
                    return Err(IncompleteInspection);
                }
                let json: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|_| UnsupportedRunner)?;
                let package = json.as_object().ok_or(UnsupportedRunner)?;
                if package.contains_key("workspaces")
                    || package.contains_key("imports")
                    || package.contains_key("jest")
                {
                    return Err(UnsupportedRunner);
                }
                for key in [
                    "dependencies",
                    "devDependencies",
                    "peerDependencies",
                    "optionalDependencies",
                    "bundledDependencies",
                    "bundleDependencies",
                ] {
                    if !npm
                        && package
                            .get(key)
                            .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
                    {
                        return Err(DeclaredDependencies);
                    }
                }
            }
            if leaf.contains(".config.") || matches!(leaf, "tsconfig.json" | "jsconfig.json") {
                return Err(UnsupportedRunner);
            }
            if leaf.contains(".test.") || leaf.contains(".spec.") {
                if !test_path(path) || files.len() >= 16 {
                    return Err(UnsupportedRunner);
                }
                let directory;
                let parent = if path.starts_with("tests/") {
                    directory = crate::project::open_child(root.directory(), "tests")
                        .map_err(|_| IncompleteInspection)?;
                    &directory
                } else {
                    root.directory()
                };
                let mut data = Vec::new();
                crate::snapshot::open_file(parent, leaf)
                    .map_err(|_| IncompleteInspection)?
                    .take(65537)
                    .read_to_end(&mut data)
                    .map_err(|_| IncompleteInspection)?;
                let source = std::str::from_utf8(&data).map_err(|_| UnsupportedRunner)?;
                if data.len() > 65536 || !source.contains("node:test") {
                    return Err(UnsupportedRunner);
                }
                files.push(path.clone());
            }
        }
        if files.is_empty() {
            return Err(UnsupportedRunner);
        }
        files.sort();
        Ok(Self { files })
    }

    pub fn supports(path: &str, language: Language) -> bool {
        matches!(language, Language::JavaScript | Language::TypeScript)
            && !path.to_ascii_lowercase().ends_with(".jsx")
            && !crate::mutation::test_or_declaration(path)
    }
    pub(crate) fn specification(&self) -> Result<TestSpec, ImportRestriction> {
        if !(1..=16).contains(&self.files.len())
            || !self.files.iter().all(|f| test_path(f))
            || !self.files.windows(2).all(|p| p[0] < p[1])
        {
            return Err(ImportRestriction::UnsupportedRunner);
        }
        let mut spec = Fixture::JavaScript.tests();
        spec.arguments = vec![
            "--no-warnings".into(),
            "--eval".into(),
            include_str!("node_test_runner.cjs").into(),
            serde_json::to_string(&self.files).map_err(|_| ImportRestriction::UnsupportedRunner)?,
        ];
        Ok(spec)
    }
    pub(crate) fn review(&self) -> String {
        format!(
            "trusted node:test / {} / runner SHA-256 {}",
            self.files.join(", "),
            crate::source::hash(include_bytes!("node_test_runner.cjs"))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mutation_results::Verdict,
        unittest::{Adapter, parse_adapter},
    };
    #[test]
    fn rejects_transforms_and_runner_sources() {
        assert!(erasable("export function add(n:number){return n+1}"));
        for syntax in [
            "enum Value {A,B}",
            "class C {constructor(public n:number){}}",
            "namespace X {export const a=1}",
        ] {
            assert!(!erasable(syntax), "{syntax}");
        }
        for name in [
            "x.test.js",
            "tests/x.ts",
            "x.spec.cjs",
            "setup.ts",
            "vitest.config.ts",
            "x.d.ts",
            "App.jsx",
            "view.tsx",
        ] {
            assert!(
                !NodeTests::supports(name, Language::from_path(name).unwrap()),
                "{name}"
            );
        }
    }
    #[test]
    fn changed_sets_errors_and_zero_tests_are_not_kills() {
        let parse = |names: &[&str], outcome: &str| {
            let frame = serde_json::json!({"status":"complete","discovered":names,"executed":names.iter().map(|name|(name,outcome)).collect::<Vec<_>>()});
            parse_adapter(
                &format!("HAVOC_NODE_TEST_V1:{frame}\n"),
                Adapter::NodeTestV1,
                "HAVOC_NODE_TEST_V1:",
            )
        };
        let id = "a.test.js::boundary";
        let before = parse(&[id], "passed").unwrap();
        assert!(!parse(&[], "passed").unwrap().baseline_passed());
        assert!(parse(&[id, id], "passed").is_none());
        assert_eq!(
            before.compare(&parse(&[id], "error").unwrap()),
            Verdict::Inconclusive
        );
        assert_eq!(
            before.compare(&parse(&["a.test.js::different"], "assertionFailure").unwrap()),
            Verdict::Inconclusive
        );
    }
}
