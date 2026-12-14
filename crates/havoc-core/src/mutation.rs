//! Deterministic single-edit mutations over parsed source.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tree_sitter::{Node, Tree};

use crate::{
    project::ProjectRoot,
    source::{self, Language, Location, SourceFile, SourceReport},
};

pub const MAX_CANDIDATES: usize = 64;
const PER_FILE: usize = 12;
const MAX_DRAFTS: usize = 64;
const MAX_NODES: usize = 16_384;
const MAX_EXPRESSION_BYTES: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operator {
    Comparison,
    Arithmetic,
    Boolean,
    NegateCondition,
    BooleanReturn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mutation {
    pub id: String,
    pub operator: Operator,
    pub language: Language,
    pub path: String,
    pub source_hash: String,
    pub range: Range<usize>,
    pub location: Location,
    pub original: String,
    pub replacement: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub source: SourceReport,
    pub candidates: Vec<Mutation>,
    pub truncated: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EditError {
    #[error("The original source hash changed.")]
    ChangedSource,
    #[error("The mutation range or expected text is invalid.")]
    InvalidEdit,
    #[error("The mutation does not parse within the source budget.")]
    InvalidSyntax,
}

impl Mutation {
    pub fn apply(&self, text: &str) -> Result<String, EditError> {
        if source::hash(text.as_bytes()) != self.source_hash {
            return Err(EditError::ChangedSource);
        }
        self.apply_to_verified(text)
    }

    fn apply_to_verified(&self, text: &str) -> Result<String, EditError> {
        if self.range.is_empty()
            || text.get(self.range.clone()) != Some(self.original.as_str())
            || self.original == self.replacement
            || self.replacement.len() > MAX_EXPRESSION_BYTES + 16
        {
            return Err(EditError::InvalidEdit);
        }
        let mut changed = text.to_owned();
        changed.replace_range(self.range.clone(), &self.replacement);
        source::parse(self.language, changed.as_bytes()).map_err(|_| EditError::InvalidSyntax)?;
        Ok(changed)
    }
}

pub fn discover(root: &ProjectRoot) -> Discovery {
    let mut candidates = Vec::new();
    let mut truncated = false;
    let source = source::scan(root, |file, text, tree| {
        if test_or_declaration(&file.path) {
            return;
        }
        if candidates.len() == MAX_CANDIDATES {
            truncated = true;
            return;
        }
        let (mut found, limited) = collect(
            file,
            text,
            tree,
            PER_FILE.min(MAX_CANDIDATES - candidates.len()),
        );
        candidates.append(&mut found);
        truncated |= limited;
    });
    Discovery {
        source,
        candidates,
        truncated,
    }
}

pub fn candidates(
    path: &str,
    language: Language,
    text: &str,
) -> Result<Vec<Mutation>, source::ParseError> {
    let (_, tree) = source::parse(language, text.as_bytes())?;
    let file = SourceFile {
        path: path.to_owned(),
        language,
        sha256: source::hash(text.as_bytes()),
        bytes: text.len(),
    };
    if test_or_declaration(path) {
        return Ok(Vec::new());
    }
    Ok(collect(&file, text, &tree, PER_FILE).0)
}

fn collect(file: &SourceFile, text: &str, tree: &Tree, max: usize) -> (Vec<Mutation>, bool) {
    let mut cursor = tree.walk();
    let mut drafts = Vec::new();
    let mut visited = 0;
    let truncated = 'walk: loop {
        if visited == MAX_NODES || drafts.len() >= MAX_DRAFTS {
            break true;
        }
        visited += 1;
        let node = cursor.node();
        if !excluded_node(node.kind())
            && !matches!(cursor.field_name(), Some("type" | "return_type"))
        {
            candidate_at(file, text, node, &mut drafts);
            if cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk false;
            }
        }
    };
    drafts.sort_by_key(|edit| (edit.range.len(), edit.range.start, edit.operator));
    let mut accepted = Vec::<Mutation>::new();
    let mut limit = truncated;
    for draft in drafts {
        if accepted
            .iter()
            .any(|prior| overlaps(&prior.range, &draft.range))
        {
            continue;
        }
        if accepted.len() == max {
            limit = true;
            break;
        }
        if draft.apply_to_verified(text).is_ok() {
            accepted.push(draft);
        }
    }
    accepted.sort_by_key(|edit| (edit.range.start, edit.range.end, edit.operator));
    (accepted, limit)
}

pub(crate) fn overlaps(left: &Range<usize>, right: &Range<usize>) -> bool {
    left.start < right.end && right.start < left.end
}

fn candidate_at(file: &SourceFile, text: &str, node: Node<'_>, edits: &mut Vec<Mutation>) {
    let mut add = |span, operator, replacement| {
        if let Some(edit) = edit(file, text, span, operator, replacement) {
            edits.push(edit);
        }
    };
    let python = file.language == Language::Python;
    if matches!(node.kind(), "true" | "false" | "True" | "False") {
        let replacement = match (python, node.kind()) {
            (true, "true" | "True") => "False",
            (true, _) => "True",
            (false, "true") => "false",
            _ => "true",
        };
        let operator = if node
            .parent()
            .is_some_and(|parent| parent.kind() == "return_statement")
        {
            Operator::BooleanReturn
        } else {
            Operator::Boolean
        };
        add(node, operator, replacement.to_owned());
    }
    if matches!(
        node.kind(),
        "if_statement" | "elif_clause" | "while_statement" | "ternary_expression"
    ) && let Some(condition) = node.child_by_field_name("condition")
        && let Some(original) = short_source(text, condition)
        && !matches!(
            condition.kind(),
            "string" | "template_string" | "concatenated_string"
        )
    {
        let replacement = if python {
            format!("(not ({original}))")
        } else {
            format!("(!({original}))")
        };
        add(condition, Operator::NegateCondition, replacement);
    }
    if !matches!(
        node.kind(),
        "comparison_operator" | "binary_expression" | "binary_operator" | "boolean_operator"
    ) {
        return;
    }
    let mut cursor = node.walk();
    for token in node.children(&mut cursor).filter(|token| !token.is_named()) {
        let (operator, replacement) = match token.kind() {
            "<" => (Operator::Comparison, "<="),
            "<=" => (Operator::Comparison, "<"),
            ">" => (Operator::Comparison, ">="),
            ">=" => (Operator::Comparison, ">"),
            "==" => (Operator::Comparison, "!="),
            "!=" => (Operator::Comparison, "=="),
            "===" if !python => (Operator::Comparison, "!=="),
            "!==" if !python => (Operator::Comparison, "==="),
            "+" => (Operator::Arithmetic, "-"),
            "-" => (Operator::Arithmetic, "+"),
            "*" => (Operator::Arithmetic, "/"),
            "/" => (Operator::Arithmetic, "*"),
            "and" => (Operator::Boolean, "or"),
            "or" => (Operator::Boolean, "and"),
            "&&" => (Operator::Boolean, "||"),
            "||" => (Operator::Boolean, "&&"),
            _ => continue,
        };
        if operator == Operator::Boolean {
            if let (Some(left), Some(right)) = (
                node.child_by_field_name("left"),
                node.child_by_field_name("right"),
            ) && let (Some(left), Some(right)) =
                (short_source(text, left), short_source(text, right))
            {
                add(
                    node,
                    operator,
                    format!("(({left}) {replacement} ({right}))"),
                );
            }
        } else {
            // Comparison and arithmetic pairs have identical precedence within each language.
            add(token, operator, replacement.to_owned());
        }
    }
}

fn short_source<'a>(text: &'a str, node: Node<'_>) -> Option<&'a str> {
    let slice = text.get(source::node_range(node))?;
    (slice.len() <= MAX_EXPRESSION_BYTES && !slice.contains(['\r', '\n'])).then_some(slice)
}

fn edit(
    file: &SourceFile,
    text: &str,
    node: Node<'_>,
    operator: Operator,
    replacement: String,
) -> Option<Mutation> {
    let original = short_source(text, node)?;
    let range = source::node_range(node);
    let key = serde_json::to_vec(&(
        file.language,
        &file.path,
        &file.sha256,
        operator,
        &range,
        &replacement,
    ))
    .ok()?;
    Some(Mutation {
        id: source::hash(&key),
        operator,
        language: file.language,
        path: file.path.clone(),
        source_hash: file.sha256.clone(),
        range,
        location: source::node_location(text, node, false),
        original: original.to_owned(),
        replacement,
    })
}

fn excluded_node(kind: &str) -> bool {
    matches!(
        kind,
        "comment"
            | "string"
            | "concatenated_string"
            | "template_string"
            | "regex"
            | "type_annotation"
            | "type_arguments"
            | "type_parameters"
            | "type_alias_declaration"
            | "interface_declaration"
            | "ambient_declaration"
            | "import_statement"
            | "import_from_statement"
            | "lexical_declaration"
            | "variable_declaration"
            | "decorator"
            | "formal_parameters"
            | "parameters"
    )
}

pub(crate) fn test_or_declaration(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let leaf = lower.rsplit('/').next().unwrap_or_default();
    let stem = leaf.rsplit_once('.').map_or(leaf, |(stem, _)| stem);
    lower
        .split('/')
        .any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec" | "specs"))
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with(".test")
        || stem.ends_with(".spec")
        || stem.ends_with(".d")
        || matches!(leaf, "conftest.py" | "setup.py")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn supports_each_family_and_preserves_grouping() {
        for (path, language, text) in [
            (
                "main.py",
                Language::Python,
                "def f(a, b):\n if a:\n  return False\n x = a < b\n y = a + b\n return a and b\n",
            ),
            (
                "main.js",
                Language::JavaScript,
                "function f(a,b) { if(a) return false; a < b; a + b; return a && b; }",
            ),
            (
                "main.ts",
                Language::TypeScript,
                "function f(a:number,b:number) { if(a) return false; a !== b; a * b; return a || b; }",
            ),
        ] {
            let found = candidates(path, language, text).unwrap();
            for operator in [
                Operator::Comparison,
                Operator::Arithmetic,
                Operator::Boolean,
                Operator::NegateCondition,
                Operator::BooleanReturn,
            ] {
                assert!(
                    found.iter().any(|edit| edit.operator == operator),
                    "{path}: {operator:?} in {found:?}"
                );
            }
            assert!(found.iter().all(|edit| edit.apply(text).is_ok()));
            let boolean = found
                .iter()
                .find(|edit| edit.operator == Operator::Boolean)
                .unwrap();
            assert!(
                boolean.replacement.starts_with("((a) ") && boolean.replacement.ends_with(" (b))")
            );
        }
    }

    #[test]
    fn skips_comments_strings_tests_types_and_declarations() {
        let text = "type T = true; const x = 1 + 2; // 3 < 4\n'3 != 4';";
        assert!(
            candidates("main.ts", Language::TypeScript, text)
                .unwrap()
                .is_empty()
        );
        for path in [
            "tests/main.py",
            "test_x.py",
            "x.test.js",
            "x.spec.ts",
            "x.d.ts",
        ] {
            assert!(test_or_declaration(path));
        }
    }

    #[test]
    fn unicode_and_nested_operators_keep_exact_ranges_and_reject_stale_sources() {
        let text = "function calc(café) { return (café * 2) + (café - 1); }";
        let found = candidates("main.js", Language::JavaScript, text).unwrap();
        assert_eq!(
            found
                .iter()
                .map(|edit| edit.original.as_str())
                .collect::<Vec<_>>(),
            ["*", "+", "-"]
        );
        assert_eq!(found[0].location.column, 36);
        assert_eq!(found[0].apply("different"), Err(EditError::ChangedSource));
        let mut invalid = found[0].clone();
        invalid.range = 16..17;
        assert_eq!(invalid.apply(text), Err(EditError::InvalidEdit));
    }

    proptest! {
        #[test]
        fn applies_exactly_one_deterministic_edit(a in -100i16..100, b in -100i16..100) {
            let text = format!("def calc():\n return ({a}) + ({b})\n");
            let found = candidates("calc.py", Language::Python, &text).unwrap();
            prop_assert_eq!(&found, &candidates("calc.py", Language::Python, &text).unwrap());
            let edit = &found[0];
            let changed = edit.apply(&text).unwrap();
            prop_assert_eq!(&changed[..edit.range.start], &text[..edit.range.start]);
            prop_assert_eq!(&changed[edit.range.start + edit.replacement.len()..], &text[edit.range.end..]);
            prop_assert!(text.is_char_boundary(edit.range.start) && text.is_char_boundary(edit.range.end));
        }
    }
}
