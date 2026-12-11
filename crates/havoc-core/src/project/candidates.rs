use super::{EntryKind, Evidence, ProjectReport, Scan, WarningCode, intelligence::framework};
use serde::Serialize;
use std::collections::BTreeMap;

const MAX_CANDIDATES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CandidateKind {
    Test,
    Runtime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Uncertain,
    Inferred,
    Declared,
}

#[derive(Debug, Serialize)]
pub struct CommandSuggestion {
    pub executable: &'static str,
    pub args: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub kind: CandidateKind,
    pub name: &'static str,
    pub command: Option<CommandSuggestion>,
    pub working_directory: String,
    pub evidence: Vec<Evidence>,
    pub confidence: Confidence,
}

#[derive(Default)]
struct Candidates {
    items: BTreeMap<(String, &'static str), Candidate>,
    truncated: bool,
}

impl Candidates {
    fn add(
        &mut self,
        name: &'static str,
        directory: &str,
        evidence: Evidence,
        confidence: Confidence,
        manager: Option<&'static str>,
    ) {
        let key = (directory.to_owned(), name);
        if let Some(candidate) = self.items.get_mut(&key) {
            candidate.confidence = candidate.confidence.max(confidence);
            if candidate.evidence.len() < 8 && !candidate.evidence.contains(&evidence) {
                candidate.evidence.push(evidence);
            }
            return;
        }
        if self.items.len() == MAX_CANDIDATES {
            self.truncated = true;
            return;
        }

        let (kind, command) = match name {
            "pytest" => test_command("python", &["-m", "pytest"]),
            "unittest" => (CandidateKind::Test, None),
            "Vitest" => test_command("vitest", &["run"]),
            "Jest" => test_command("jest", &[]),
            "Package test script" => (
                CandidateKind::Test,
                manager.map(|executable| CommandSuggestion {
                    executable,
                    args: vec!["run", "test"],
                }),
            ),
            _ => (CandidateKind::Runtime, None),
        };
        self.items.insert(
            key,
            Candidate {
                kind,
                name,
                command,
                working_directory: directory.to_owned(),
                evidence: vec![evidence],
                confidence,
            },
        );
    }
}

fn test_command(
    executable: &'static str,
    args: &[&'static str],
) -> (CandidateKind, Option<CommandSuggestion>) {
    (
        CandidateKind::Test,
        Some(CommandSuggestion {
            executable,
            args: args.to_vec(),
        }),
    )
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(parent, _)| parent)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn lock_manager(path: &str) -> Option<&'static str> {
    match basename(path).to_ascii_lowercase().as_str() {
        "package-lock.json" | "npm-shrinkwrap.json" => Some("npm"),
        "pnpm-lock.yaml" => Some("pnpm"),
        "yarn.lock" => Some("yarn"),
        _ => None,
    }
}

fn package_script_manager(
    report: &ProjectReport,
    directory: &str,
    declared: Option<&'static str>,
) -> (Option<&'static str>, Confidence) {
    let mut managers = report
        .intelligence
        .manifests
        .iter()
        .filter(|manifest| parent(&manifest.path) == directory)
        .filter_map(|manifest| lock_manager(&manifest.path));
    let manager = declared.or_else(|| managers.next());
    match manager {
        Some(manager) if managers.any(|other| other != manager) => (None, Confidence::Uncertain),
        Some(manager) => (Some(manager), Confidence::Declared),
        None => (Some("npm"), Confidence::Inferred),
    }
}

impl Scan {
    pub(super) fn finish_candidates(&mut self) {
        let mut result = Candidates::default();
        for manifest in &self.report.intelligence.manifests {
            let directory = parent(&manifest.path);
            let ecosystem = match basename(&manifest.path).to_ascii_lowercase().as_str() {
                "package.json" => "JavaScript / TypeScript",
                "requirements.txt" | "pyproject.toml" | "setup.cfg" => "Python",
                _ => continue,
            };
            for dependency in &manifest.dependencies {
                if let Some(name) = framework(dependency, ecosystem) {
                    result.add(
                        name,
                        directory,
                        Evidence::new(&manifest.path, &format!("Declares dependency {dependency}")),
                        Confidence::Inferred,
                        None,
                    );
                }
            }
            for &(name, detail) in &manifest.configured {
                result.add(
                    name,
                    directory,
                    Evidence::new(&manifest.path, detail),
                    Confidence::Declared,
                    None,
                );
            }
            if manifest.test_script {
                let (manager, confidence) = if manifest.unsupported_manager {
                    (None, Confidence::Uncertain)
                } else {
                    package_script_manager(&self.report, directory, manifest.declared_manager)
                };
                let detail = match confidence {
                    Confidence::Declared => {
                        "Declares scripts.test with a package-manager indicator"
                    }
                    Confidence::Inferred => "Declares scripts.test. npm is suggested by convention",
                    Confidence::Uncertain if manifest.unsupported_manager => {
                        "Declares scripts.test with an unsupported package-manager declaration"
                    }
                    Confidence::Uncertain => {
                        "Declares scripts.test. Package-manager indicators conflict"
                    }
                };
                result.add(
                    "Package test script",
                    directory,
                    Evidence::new(&manifest.path, detail),
                    confidence,
                    manager,
                );
                for lock in self.report.intelligence.manifests.iter().filter(|item| {
                    parent(&item.path) == directory && lock_manager(&item.path).is_some()
                }) {
                    result.add(
                        "Package test script",
                        directory,
                        Evidence::new(&lock.path, "Package manager lockfile is present"),
                        confidence,
                        manager,
                    );
                }
            }
        }

        for entry in &self.report.entries {
            if entry.kind != EntryKind::File {
                continue;
            }
            let name = basename(&entry.path).to_ascii_lowercase();
            let (framework, confidence, detail) = match name.as_str() {
                "pytest.ini" | "conftest.py" => (
                    "pytest",
                    Confidence::Inferred,
                    "pytest configuration filename is present",
                ),
                name if config_file(name, "vitest") => (
                    "Vitest",
                    Confidence::Inferred,
                    "Vitest configuration filename is present",
                ),
                name if config_file(name, "jest") => (
                    "Jest",
                    Confidence::Inferred,
                    "Jest configuration filename is present",
                ),
                name if name.starts_with("test") && name.ends_with(".py") => (
                    "unittest",
                    Confidence::Uncertain,
                    "Filename matches unittest discovery conventions",
                ),
                _ => continue,
            };
            let directory = if framework == "unittest" {
                nearest_python_root(&self.report, &entry.path)
            } else {
                parent(&entry.path)
            };
            result.add(
                framework,
                directory,
                Evidence::new(&entry.path, detail),
                confidence,
                None,
            );
        }

        if result.truncated {
            self.warn(".", WarningCode::CandidateLimit);
        }
        self.report.intelligence.candidates = result.items.into_values().collect();
    }
}

fn config_file(name: &str, framework: &str) -> bool {
    name.strip_prefix(framework)
        .and_then(|suffix| suffix.strip_prefix(".config."))
        .is_some_and(|extension| {
            matches!(
                extension,
                "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "json"
            )
        })
}

fn nearest_python_root<'a>(report: &'a ProjectReport, path: &str) -> &'a str {
    report
        .intelligence
        .manifests
        .iter()
        .filter(|manifest| {
            matches!(
                basename(&manifest.path).to_ascii_lowercase().as_str(),
                "pyproject.toml" | "requirements.txt" | "setup.py" | "setup.cfg"
            )
        })
        .map(|manifest| parent(&manifest.path))
        .filter(|directory| {
            *directory == "."
                || path
                    .strip_prefix(directory)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|directory| directory.len())
        .unwrap_or(".")
}
