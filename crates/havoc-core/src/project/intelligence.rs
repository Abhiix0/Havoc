use super::{Candidate, Scan, WarningCode, linked_or_offline};
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use serde::Serialize;
use serde_json::Value as Json;
use std::io::Read;
use toml::Value as Toml;

const MAX_MANIFESTS: usize = 64;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub(super) const TOTAL_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPENDENCIES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub path: String,
    pub detail: String,
}

impl Evidence {
    pub(super) fn new(path: &str, detail: &str) -> Self {
        Self {
            path: path.to_owned(),
            detail: detail.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Basis {
    Observed,
    Inferred,
}

#[derive(Debug, Serialize)]
pub struct Indicator {
    pub name: &'static str,
    pub basis: Basis,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Serialize)]
pub struct Manifest {
    pub path: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub dependencies: Vec<String>,
    #[serde(skip)]
    pub(super) test_script: bool,
    #[serde(skip)]
    pub(super) declared_manager: Option<&'static str>,
    #[serde(skip)]
    pub(super) unsupported_manager: bool,
    #[serde(skip)]
    pub(super) configured: Vec<(&'static str, &'static str)>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Intelligence {
    pub ecosystems: Vec<Indicator>,
    pub languages: Vec<Indicator>,
    pub package_managers: Vec<Indicator>,
    pub frameworks: Vec<Indicator>,
    pub manifests: Vec<Manifest>,
    pub git: Option<Evidence>,
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Package,
    Pyproject,
    Requirements,
    SetupCfg,
    Marker {
        ecosystem: &'static str,
        manager: Option<&'static str>,
    },
}

fn manifest_kind(name: &str) -> Option<Kind> {
    Some(match name {
        "package.json" => Kind::Package,
        "pyproject.toml" => Kind::Pyproject,
        "requirements.txt" => Kind::Requirements,
        "setup.cfg" => Kind::SetupCfg,
        marker => {
            let (ecosystem, manager) = match marker {
                "setup.py" => ("Python", None),
                "uv.lock" => ("Python", Some("uv")),
                "poetry.lock" => ("Python", Some("Poetry")),
                "pipfile.lock" => ("Python", Some("Pipenv")),
                "pdm.lock" => ("Python", Some("PDM")),
                "pylock.toml" => ("Python", None),
                "tsconfig.json" => ("JavaScript / TypeScript", None),
                "package-lock.json" | "npm-shrinkwrap.json" => {
                    ("JavaScript / TypeScript", Some("npm"))
                }
                "pnpm-lock.yaml" => ("JavaScript / TypeScript", Some("pnpm")),
                "yarn.lock" => ("JavaScript / TypeScript", Some("yarn")),
                _ => return None,
            };
            Kind::Marker { ecosystem, manager }
        }
    })
}

impl Scan {
    pub(super) fn inspect_file(&mut self, directory: &Dir, name: &str, path: &str) {
        let name_lower = name.to_ascii_lowercase();
        let language = name_lower
            .rsplit_once('.')
            .and_then(|(_, extension)| match extension {
                "py" => Some("Python"),
                "js" | "jsx" | "cjs" | "mjs" => Some("JavaScript"),
                "ts" | "tsx" | "mts" | "cts" => Some("TypeScript"),
                _ => None,
            });
        if let Some(language) = language {
            let evidence = Evidence::new(path, "File extension");
            record(
                &mut self.report.intelligence.languages,
                language,
                Basis::Inferred,
                &evidence,
            );
            let ecosystem = if language == "Python" {
                "Python"
            } else {
                "JavaScript / TypeScript"
            };
            record(
                &mut self.report.intelligence.ecosystems,
                ecosystem,
                Basis::Inferred,
                &evidence,
            );
        }

        let Some(kind) = manifest_kind(&name_lower) else {
            return;
        };
        if self.report.intelligence.manifests.len() == MAX_MANIFESTS {
            self.warn(path, WarningCode::ManifestLimit);
            return;
        }

        let ecosystem = match kind {
            Kind::Package => "JavaScript / TypeScript",
            Kind::Marker { ecosystem, .. } => ecosystem,
            _ => "Python",
        };
        let evidence = Evidence::new(path, "Recognized filename");
        record(
            &mut self.report.intelligence.ecosystems,
            ecosystem,
            Basis::Inferred,
            &evidence,
        );
        if ecosystem == "Python" {
            record(
                &mut self.report.intelligence.languages,
                "Python",
                Basis::Inferred,
                &evidence,
            );
        }
        if name_lower == "tsconfig.json" {
            record(
                &mut self.report.intelligence.languages,
                "TypeScript",
                Basis::Inferred,
                &evidence,
            );
        }

        let mut manifest = Manifest {
            path: path.to_owned(),
            name: None,
            version: None,
            dependencies: Vec::new(),
            test_script: false,
            declared_manager: None,
            unsupported_manager: false,
            configured: Vec::new(),
        };
        let mut manager = None;
        match kind {
            Kind::Marker { manager: hint, .. } => manager = hint,
            _ => {
                let parsed = self.read_manifest(directory, name).and_then(|text| {
                    parse(kind, &text, &mut manifest).ok_or(WarningCode::MalformedManifest)
                });
                match parsed {
                    Ok(hint) => manager = hint,
                    Err(code) => self.warn(path, code),
                }
            }
        }
        if let Some(manager) = manager {
            let evidence = Evidence::new(
                path,
                if matches!(kind, Kind::Marker { .. }) {
                    "Lockfile is present"
                } else {
                    "Package manager declaration or configuration"
                },
            );
            record(
                &mut self.report.intelligence.package_managers,
                manager,
                Basis::Observed,
                &evidence,
            );
        }

        manifest.dependencies.sort_unstable();
        manifest.dependencies.dedup();
        if manifest.dependencies.len() > MAX_DEPENDENCIES {
            manifest.dependencies.truncate(MAX_DEPENDENCIES);
            self.warn(path, WarningCode::ManifestLimit);
        }
        for dependency in &manifest.dependencies {
            if let Some(framework) = framework(dependency, ecosystem) {
                let evidence = Evidence::new(path, &format!("Declares dependency {dependency}"));
                record(
                    &mut self.report.intelligence.frameworks,
                    framework,
                    Basis::Inferred,
                    &evidence,
                );
            }
        }
        self.report.intelligence.manifests.push(manifest);
    }

    fn read_manifest(&mut self, directory: &Dir, name: &str) -> Result<String, WarningCode> {
        if self.manifest_bytes == 0 {
            return Err(WarningCode::ManifestLimit);
        }
        let file = directory
            .open_with(
                name,
                OpenOptions::new().read(true).follow(FollowSymlinks::No),
            )
            .map_err(|_| WarningCode::Inaccessible)?;
        let metadata = file.metadata().map_err(|_| WarningCode::Inaccessible)?;
        if !metadata.is_file() || linked_or_offline(&metadata) || metadata.nlink() != 1 {
            return Err(WarningCode::LinkSkipped);
        }
        let limit = self.manifest_bytes.min(MAX_MANIFEST_BYTES);
        if metadata.len() > limit as u64 {
            return Err(WarningCode::ManifestLimit);
        }
        let mut bytes = Vec::new();
        let result = file.take(limit as u64 + 1).read_to_end(&mut bytes);
        self.manifest_bytes = self.manifest_bytes.saturating_sub(bytes.len());
        result.map_err(|_| WarningCode::Inaccessible)?;
        if bytes.len() > limit {
            return Err(WarningCode::ManifestLimit);
        }
        String::from_utf8(bytes).map_err(|_| WarningCode::MalformedManifest)
    }
}

fn record(indicators: &mut Vec<Indicator>, name: &'static str, basis: Basis, evidence: &Evidence) {
    if let Some(indicator) = indicators.iter_mut().find(|item| item.name == name) {
        if indicator.evidence.len() < 8 && !indicator.evidence.contains(evidence) {
            indicator.evidence.push(evidence.clone());
        }
    } else {
        indicators.push(Indicator {
            name,
            basis,
            evidence: vec![evidence.clone()],
        });
    }
}

pub(super) fn framework(dependency: &str, ecosystem: &str) -> Option<&'static str> {
    Some(
        match (ecosystem, dependency.to_ascii_lowercase().as_str()) {
            ("Python", "pytest") => "pytest",
            ("Python", "fastapi") => "FastAPI",
            ("Python", "flask") => "Flask",
            ("JavaScript / TypeScript", "vitest") => "Vitest",
            ("JavaScript / TypeScript", "jest") => "Jest",
            ("JavaScript / TypeScript", "express") => "Express",
            _ => return None,
        },
    )
}

fn identifier(value: &str) -> Option<String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"@/._-".contains(&byte))
    {
        return None;
    }
    Some(value.to_owned())
}

fn version(value: &str) -> Option<String> {
    if !value.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    identifier(value)
}

fn requirement(value: &str) -> Option<String> {
    let value = value.trim();
    if !value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
    {
        return None;
    }
    let name = value
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || "._-".contains(ch)))
        .next()?;
    let suffix = value[name.len()..].trim_start();
    if !suffix.is_empty() && !suffix.starts_with(['[', '<', '>', '=', '!', '~', ';', '#', '@']) {
        return None;
    }
    identifier(name)
}

fn package_manager(value: &str) -> Option<&'static str> {
    match value.split('@').next()? {
        "npm" => Some("npm"),
        "pnpm" => Some("pnpm"),
        "yarn" => Some("yarn"),
        _ => None,
    }
}

fn parse(kind: Kind, text: &str, manifest: &mut Manifest) -> Option<Option<&'static str>> {
    Some(match kind {
        Kind::Package => {
            let document = serde_json::from_str::<Json>(text).ok()?;
            let object = document.as_object()?;
            if let Some(scripts) = object.get("scripts")
                && let Some(script) = scripts.as_object()?.get("test")
            {
                manifest.test_script = !script.as_str()?.trim().is_empty();
            }
            if let Some(manager) = object.get("packageManager") {
                manifest.declared_manager = manager.as_str().and_then(package_manager);
                manifest.unsupported_manager = manifest.declared_manager.is_none();
            }
            if object.get("jest").is_some_and(Json::is_object) {
                manifest
                    .configured
                    .push(("Jest", "Declares a jest configuration object"));
            }
            manifest.name = object
                .get("name")
                .and_then(Json::as_str)
                .and_then(identifier);
            manifest.version = object
                .get("version")
                .and_then(Json::as_str)
                .and_then(version);
            for key in [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                if let Some(dependencies) = object.get(key).and_then(Json::as_object) {
                    manifest
                        .dependencies
                        .extend(dependencies.keys().filter_map(|name| identifier(name)));
                }
            }
            manifest.declared_manager
        }
        Kind::Pyproject => {
            let document = toml::from_str::<Toml>(text).ok()?;
            if let Some(tools) = document.get("tool").and_then(Toml::as_table) {
                if tools.get("pytest").is_some_and(Toml::is_table) {
                    manifest
                        .configured
                        .push(("pytest", "Declares a tool.pytest table"));
                }
                if tools
                    .get("fastapi")
                    .and_then(|config| config.get("entrypoint"))
                    .and_then(Toml::as_str)
                    .is_some_and(|entry| !entry.trim().is_empty())
                {
                    manifest
                        .configured
                        .push(("FastAPI", "Declares a FastAPI entry point"));
                }
            }
            let project = document.get("project");
            let poetry = document.get("tool").and_then(|tools| tools.get("poetry"));
            let metadata = project.or(poetry);
            manifest.name = metadata
                .and_then(|project| project.get("name"))
                .and_then(Toml::as_str)
                .and_then(identifier);
            manifest.version = metadata
                .and_then(|project| project.get("version"))
                .and_then(Toml::as_str)
                .and_then(version);
            if let Some(project) = project {
                collect_toml_requirements(project.get("dependencies"), manifest);
                if let Some(optional) = project
                    .get("optional-dependencies")
                    .and_then(Toml::as_table)
                {
                    for group in optional.values() {
                        collect_toml_requirements(Some(group), manifest);
                    }
                }
            }
            if let Some(dependencies) = poetry
                .and_then(|poetry| poetry.get("dependencies"))
                .and_then(Toml::as_table)
            {
                manifest.dependencies.extend(
                    dependencies
                        .keys()
                        .filter(|name| *name != "python")
                        .filter_map(|name| identifier(name)),
                );
            }
            if let Some(groups) = document.get("dependency-groups").and_then(Toml::as_table) {
                for group in groups.values() {
                    collect_toml_requirements(Some(group), manifest);
                }
            }
            poetry.map(|_| "Poetry")
        }
        Kind::Requirements => {
            manifest
                .dependencies
                .extend(text.lines().filter_map(requirement));
            None
        }
        Kind::SetupCfg => {
            parse_setup_cfg(text, manifest);
            if text.lines().any(|line| line.trim() == "[tool:pytest]") {
                manifest
                    .configured
                    .push(("pytest", "Declares a tool:pytest section"));
            }
            None
        }
        Kind::Marker { .. } => None,
    })
}

fn collect_toml_requirements(values: Option<&Toml>, manifest: &mut Manifest) {
    if let Some(values) = values.and_then(Toml::as_array) {
        manifest.dependencies.extend(
            values
                .iter()
                .filter_map(Toml::as_str)
                .filter_map(requirement),
        );
    }
}

fn parse_setup_cfg(text: &str, manifest: &mut Manifest) {
    let (mut section, mut requirements) = ("", false);
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|name| name.strip_suffix(']'))
        {
            section = name;
            requirements = false;
        } else if let Some((key, value)) = line
            .split_once('=')
            .filter(|_| !raw.starts_with(char::is_whitespace) || !requirements)
        {
            let (key, value) = (key.trim(), value.trim());
            requirements = section == "options" && key == "install_requires";
            if section == "metadata" {
                match key {
                    "name" => manifest.name = identifier(value),
                    "version" => manifest.version = version(value),
                    _ => {}
                }
            }
            if requirements {
                manifest.dependencies.extend(requirement(value));
            }
        } else if requirements && raw.starts_with(char::is_whitespace) {
            manifest.dependencies.extend(requirement(line));
        }
    }
}
