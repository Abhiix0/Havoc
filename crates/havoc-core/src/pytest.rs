//! The adapter stays outside production selection until an approved pytest
//! wheel closure passes real Docker and desktop acceptance.
pub(crate) fn valid_id(id: &str) -> bool {
    fn segment(s: &str) -> bool {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    }
    let Some((path, case)) = id.split_once("::") else {
        return false;
    };
    let Some(stem) = path.strip_suffix(".py") else {
        return false;
    };
    let case = if let Some((name, param)) = case.split_once('[') {
        if !param.strip_suffix(']').is_some_and(segment) {
            return false;
        }
        name
    } else {
        case
    };
    id.len() <= 160 && stem.split('/').all(segment) && case.split("::").all(segment)
}

#[cfg(test)]
mod tests {
    use crate::{
        mutation_results::Verdict,
        unittest::{Adapter, parse_adapter},
    };
    #[test]
    fn only_comparable_call_assertions_kill() {
        let parse = |id: &str, outcome: &str| {
            let frame = serde_json::json!({"status":"complete","discovered":[id],"executed":[[id,outcome]]});
            parse_adapter(
                &format!("HAVOC_PYTEST_V1:{frame}\n"),
                Adapter::PytestV1,
                "HAVOC_PYTEST_V1:",
            )
        };
        let id = "tests/test_boundary.py::test_limit[10]";
        let before = parse(id, "passed").unwrap();
        for (outcome, expected) in [
            ("passed", Verdict::Survived),
            ("error", Verdict::Inconclusive),
            ("assertionFailure", Verdict::Killed),
            ("skipped", Verdict::Inconclusive),
        ] {
            assert_eq!(before.compare(&parse(id, outcome).unwrap()), expected);
        }
        assert_eq!(
            before.compare(
                &parse("tests/test_boundary.py::test_limit[11]", "assertionFailure").unwrap()
            ),
            Verdict::Inconclusive
        );
        assert!(parse("../test_x.py::test_escape", "passed").is_none());
        assert!(parse(id, "unknown").is_none());
    }
}
