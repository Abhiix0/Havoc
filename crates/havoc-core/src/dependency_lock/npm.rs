//! Conservative npm v3 subset. No registry lookup or executable resolution.
use super::{
    LockError::{self, *},
    MAX_BUNDLE, MAX_LOCK, MAX_WHEEL,
    bundle::{ExpectedFile, validate_inventory},
    read_small,
};
use crate::{project::ProjectRoot, snapshot::open_file, source::hash};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

// serde_json::Value alone would silently keep the last duplicate member.
// Check object keys at every depth, including escaped spellings.
fn document(bytes: &[u8]) -> Result<Value, LockError> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Unique {
        Object(#[serde(deserialize_with = "object")] ()),
        Array(#[serde(deserialize_with = "array")] ()),
        Text(#[serde(deserialize_with = "text")] ()),
        Boolean(#[serde(deserialize_with = "boolean")] ()),
        Number(#[serde(deserialize_with = "number")] ()),
        Null,
    }
    fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        String::deserialize(d).map(drop)
    }
    fn boolean<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        bool::deserialize(d).map(drop)
    }
    fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        serde_json::Number::deserialize(d).map(drop)
    }
    fn array<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        Vec::<Unique>::deserialize(d).map(drop)
    }
    fn object<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
        struct Keys;
        impl<'de> serde::de::Visitor<'de> for Keys {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("unique JSON keys")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut m: M) -> Result<(), M::Error> {
                let mut set = BTreeSet::new();
                while let Some(key) = m.next_key::<String>()? {
                    if !set.insert(key) {
                        return Err(serde::de::Error::custom("duplicate JSON key"));
                    }
                    m.next_value::<Unique>()?;
                }
                Ok(())
            }
        }
        d.deserialize_map(Keys)
    }
    serde_json::from_slice::<Unique>(bytes).map_err(|_| NpmGraph)?;
    serde_json::from_slice(bytes).map_err(|_| NpmGraph)
}

const MAP: &str = "havoc-npm.lock.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    schema: u8,
    manifest_sha256: String,
    lock_sha256: String,
    tarballs: Vec<Tarball>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tarball {
    path: String,
    filename: String,
    sha256: String,
}

pub struct Inputs {
    pub manifest_sha256: String,
    pub lock_sha256: String,
    pub mapping_sha256: String,
    pub artifacts: BTreeMap<String, String>,
    pub roots: Vec<String>,
    pub(crate) files: BTreeMap<String, Vec<u8>>,
}

fn name(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b))
        && !s.ends_with('.')
        && s != "node_modules"
}
fn release(s: &str) -> bool {
    s.split('.').count() == 3
        && s.split('.')
            .all(|v| v.parse::<u32>().is_ok_and(|n| n.to_string() == v))
}

fn dependencies(package: &Value, root: bool) -> Result<BTreeMap<String, String>, LockError> {
    if !package.is_object()
        || [
            "workspaces",
            "optionalDependencies",
            "peerDependencies",
            "peerDependenciesMeta",
            "bundledDependencies",
            "bundleDependencies",
            "link",
            "hasInstallScript",
            "inBundle",
            "os",
            "cpu",
            "libc",
            "gypfile",
            "bin",
            "imports",
            "optional",
            "peer",
            "devOptional",
            "overrides",
        ]
        .iter()
        .any(|key| package.get(key).is_some())
    {
        return Err(NpmGraph);
    }
    if !root
        && package.get("scripts").is_some_and(|v| {
            v.as_object().is_none_or(|m| {
                m.keys().any(|key| {
                    matches!(
                        key.as_str(),
                        "preinstall"
                            | "install"
                            | "postinstall"
                            | "prepare"
                            | "prepublish"
                            | "pretest"
                    )
                })
            })
        })
    {
        return Err(NpmGraph);
    }
    let mut deps = BTreeMap::new();
    for key in ["dependencies", "devDependencies"] {
        if key == "devDependencies" && !root {
            continue;
        }
        if let Some(values) = package.get(key) {
            for (key, value) in values.as_object().ok_or(NpmGraph)? {
                let pin = value.as_str().ok_or(NpmGraph)?;
                if !name(key)
                    || !release(pin)
                    || deps.insert(key.clone(), pin.to_owned()).is_some()
                    || deps.len() > 64
                {
                    return Err(NpmGraph);
                }
            }
        }
    }
    Ok(deps)
}

fn resolve(
    packages: &serde_json::Map<String, Value>,
    parent: &str,
    name: &str,
) -> Result<String, LockError> {
    let mut prefix = parent;
    loop {
        let path = if prefix.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{prefix}/node_modules/{name}")
        };
        if packages.contains_key(&path) {
            return Ok(path);
        }
        if prefix.is_empty() {
            return Err(NpmGraph);
        }
        prefix = prefix.rsplit_once("/node_modules/").map_or("", |(p, _)| p);
    }
}

fn octal(bytes: &[u8]) -> Result<usize, LockError> {
    let digits = std::str::from_utf8(bytes)
        .map_err(|_| NpmArchive)?
        .trim_matches([' ', '\0']);
    if !digits.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        return Err(NpmArchive);
    }
    usize::from_str_radix(digits, 8).map_err(|_| NpmArchive)
}

fn unpack(
    archive: &[u8],
    prefix: &str,
    files: &mut BTreeMap<String, Vec<u8>>,
    remaining: &mut usize,
) -> Result<Value, LockError> {
    let mut decoder = flate2::bufread::GzDecoder::new(archive);
    let mut tar = Vec::new();
    decoder
        .by_ref()
        .take(*remaining as u64 + 1)
        .read_to_end(&mut tar)
        .map_err(|_| NpmArchive)?;
    if tar.len() > *remaining {
        return Err(SizeLimit);
    }
    *remaining -= tar.len();
    if !decoder.into_inner().is_empty() || !tar.len().is_multiple_of(512) {
        return Err(NpmArchive);
    }
    let mut pos = 0;
    let mut manifest = None;
    while let Some(header) = tar.get(pos..pos + 512) {
        if header.iter().all(|&b| b == 0) {
            if tar.len() - pos < 1024 || tar[pos..].iter().any(|&b| b != 0) {
                return Err(NpmArchive);
            }
            return manifest.ok_or(NpmArchive);
        }
        let sum = header
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    *b as usize
                }
            })
            .sum::<usize>();
        if sum != octal(&header[148..156])?
            || !matches!(header[156], 0 | b'0')
            || !header[157..257].iter().all(|b| *b == 0)
            || &header[257..262] != b"ustar"
            || header[345..].iter().any(|b| *b != 0)
            || octal(&header[100..108])? & !0o666 != 0
        {
            return Err(NpmArchive);
        }
        let path = std::str::from_utf8(&header[..100])
            .map_err(|_| NpmArchive)?
            .trim_end_matches('\0')
            .strip_prefix("package/")
            .ok_or(NpmArchive)?;
        if !path.is_ascii()
            || path.contains(['\0', '\\'])
            || path.split('/').any(|part| {
                part.is_empty()
                    || part.starts_with('.')
                    || part.eq_ignore_ascii_case("node_modules")
            })
            || !matches!(
                path.rsplit_once('.').map(|(_, ext)| ext),
                Some("js" | "cjs" | "mjs" | "json" | "md" | "txt" | "ts")
            ) && !matches!(path, "LICENSE" | "README" | "CHANGELOG")
        {
            return Err(NpmArchive);
        }
        let size = octal(&header[124..136])?;
        if size > MAX_WHEEL || files.len() >= 2048 {
            return Err(SizeLimit);
        }
        pos += 512;
        let bytes = tar.get(pos..pos + size).ok_or(NpmArchive)?;
        if std::str::from_utf8(bytes).is_err()
            || bytes.contains(&0)
            || bytes.starts_with(b"#!")
            || bytes.starts_with(b"MZ")
            || bytes.starts_with(b"\x7fELF")
        {
            return Err(NpmArchive);
        }
        if path == "package.json" {
            if size > MAX_LOCK {
                return Err(SizeLimit);
            }
            manifest = Some(document(bytes)?);
        }
        if files
            .insert(format!("{prefix}/{path}"), bytes.to_vec())
            .is_some()
        {
            return Err(NpmArchive);
        }
        pos += size.next_multiple_of(512);
    }
    Err(NpmArchive)
}

impl Inputs {
    pub(crate) fn inventory(&self) -> BTreeMap<String, ExpectedFile> {
        self.files
            .iter()
            .map(|(path, bytes)| {
                (
                    path.clone(),
                    ExpectedFile {
                        size: bytes.len() as u64,
                        sha256: Sha256::digest(bytes).into(),
                    },
                )
            })
            .collect()
    }

    pub fn capture(
        project: &ProjectRoot,
        folder: &ProjectRoot,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, LockError> {
        let read = |root: &ProjectRoot, name: &str| {
            let bytes = read_small(root, name).map_err(|_| NpmGraph)?;
            if bytes.len() > MAX_LOCK {
                return Err(SizeLimit);
            }
            Ok(bytes)
        };
        for entry in project.directory().entries().map_err(|_| NpmGraph)? {
            let file = entry
                .map_err(|_| NpmGraph)?
                .file_name()
                .into_string()
                .map_err(|_| NpmGraph)?;
            if matches!(
                file.to_ascii_lowercase().as_str(),
                "npm-shrinkwrap.json"
                    | "pnpm-lock.yaml"
                    | "yarn.lock"
                    | "bun.lock"
                    | "bun.lockb"
                    | ".npmrc"
            ) {
                return Err(NpmGraph);
            }
        }
        let raw = read(project, "package.json")?;
        let lock = read(project, "package-lock.json")?;
        let mapping = read(folder, MAP)?;
        let manifest: Value = document(&raw)?;
        let doc: Value = document(&lock)?;
        let map: Mapping = serde_json::from_slice(&mapping).map_err(|_| NpmGraph)?;
        let packages = doc["packages"].as_object().ok_or(NpmGraph)?;
        let root = packages.get("").ok_or(NpmGraph)?;
        let deps = dependencies(&manifest, true)?;
        if map.schema != 1
            || map.manifest_sha256 != hash(&raw)
            || map.lock_sha256 != hash(&lock)
            || doc["lockfileVersion"] != 3
            || !(1..=64).contains(&map.tarballs.len())
            || packages.len() != map.tarballs.len() + 1
            || deps.is_empty()
            || dependencies(root, true)? != deps
            || ["name", "version", "dependencies", "devDependencies"]
                .iter()
                .any(|key| manifest.get(key) != root.get(key))
        {
            return Err(NpmGraph);
        }
        let roots = deps
            .iter()
            .map(|(key, pin)| format!("{key}=={pin}"))
            .collect();
        let mut queue = vec![(String::new(), deps)];
        let mut needed = BTreeSet::new();
        while let Some((parent, edges)) = queue.pop() {
            for (dep, version) in edges {
                let path = resolve(packages, &parent, &dep)?;
                let pkg = &packages[&path];
                if pkg["version"] != version
                    || pkg.get("name").is_some_and(|v| v != &dep)
                    || pkg["resolved"]
                        != format!("https://registry.npmjs.org/{dep}/-/{dep}-{version}.tgz")
                {
                    return Err(NpmGraph);
                }
                if needed.insert(path.clone()) {
                    queue.push((path, dependencies(pkg, false)?))
                }
            }
        }
        if needed.len() != map.tarballs.len() {
            return Err(NpmGraph);
        }
        let mut files = BTreeMap::new();
        let mut artifacts = BTreeMap::new();
        let mut compressed = MAX_BUNDLE;
        let mut remaining = MAX_BUNDLE;
        for entry in map.tarballs {
            if cancelled() {
                return Err(Cancelled);
            }
            if !needed.remove(&entry.path) || !entry.filename.strip_suffix(".tgz").is_some_and(name)
            {
                return Err(NpmGraph);
            }
            let mut bytes = Vec::new();
            open_file(folder.directory(), &entry.filename)
                .map_err(|_| NpmArchive)?
                .take(compressed.min(MAX_WHEEL) as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| NpmArchive)?;
            if bytes.len() > MAX_WHEEL || bytes.len() > compressed {
                return Err(SizeLimit);
            }
            compressed -= bytes.len();
            let pkg = &packages[&entry.path];
            let sri = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes)));
            if hash(&bytes) != entry.sha256 || pkg["integrity"] != sri {
                return Err(NpmIntegrity);
            }
            if artifacts.insert(entry.filename, entry.sha256).is_some() {
                return Err(NpmGraph);
            }
            let prefix = entry.path.strip_prefix("node_modules/").ok_or(NpmGraph)?;
            let data = unpack(&bytes, prefix, &mut files, &mut remaining)?;
            if data["name"] != prefix.rsplit('/').next().ok_or(NpmGraph)?
                || data["version"] != pkg["version"]
                || dependencies(&data, false)? != dependencies(pkg, false)?
            {
                return Err(NpmGraph);
            }
        }
        for entry in folder.directory().entries().map_err(|_| NpmArchive)? {
            let file = entry
                .map_err(|_| NpmArchive)?
                .file_name()
                .into_string()
                .map_err(|_| NpmArchive)?;
            if file != MAP && !artifacts.contains_key(&file) {
                return Err(NpmGraph);
            }
        }
        let inputs = Self {
            manifest_sha256: map.manifest_sha256,
            lock_sha256: map.lock_sha256,
            mapping_sha256: hash(&mapping),
            files,
            artifacts,
            roots,
        };
        validate_inventory(&inputs.inventory()).map_err(|_| NpmArchive)?;
        Ok(inputs)
    }
}

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use serde_json::json;
    use std::io::Write;

    fn tar(entries: &[(&str, &str, u8)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (name, data, kind) in entries {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..107].copy_from_slice(b"0000644");
            h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
            h[156] = *kind;
            h[257..262].copy_from_slice(b"ustar");
            h[148..156].fill(32);
            let sum = h.iter().map(|b| *b as usize).sum::<usize>();
            h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
            bytes.extend_from_slice(&h);
            bytes.extend_from_slice(data.as_bytes());
            bytes.resize(bytes.len().next_multiple_of(512), 0);
        }
        bytes.resize(bytes.len() + 1024, 0);
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(&bytes).unwrap();
        gzip.finish().unwrap()
    }

    pub(crate) fn fixture() -> (tempfile::TempDir, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let manifest = json!({"name":"app","version":"1.0.0","dependencies":{"helper":"1.0.0"}});
        let mut lock = json!({"lockfileVersion":3,"packages":{"":manifest}});
        let mut tarballs = Vec::new();
        for (path, name, body, deps) in [
            (
                "node_modules/helper",
                "helper",
                "module.exports=require('child');",
                json!({"child":"1.0.0"}),
            ),
            (
                "node_modules/helper/node_modules/child",
                "child",
                "module.exports=10;",
                json!({}),
            ),
        ] {
            let data = json!({"name":name,"version":"1.0.0","dependencies":deps}).to_string();
            let bytes = tar(&[
                ("package/package.json", &data, b'0'),
                ("package/index.js", body, b'0'),
            ]);
            let filename = format!("{name}.tgz");
            lock["packages"][path] = json!({"version":"1.0.0","dependencies":deps,"resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),"integrity":format!("sha512-{}",STANDARD.encode(Sha512::digest(&bytes)))});
            tarballs.push(json!({"path":path,"filename":filename,"sha256":hash(&bytes)}));
            std::fs::write(folder.path().join(filename), bytes).unwrap();
        }
        let mapping = json!({"schema":1,"manifest_sha256":hash(manifest.to_string().as_bytes()),"lock_sha256":hash(lock.to_string().as_bytes()),"tarballs":tarballs});
        std::fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
        std::fs::write(root.path().join("package-lock.json"), lock.to_string()).unwrap();
        std::fs::write(folder.path().join(MAP), mapping.to_string()).unwrap();
        (root, folder)
    }

    #[test]
    fn verifies_nested_graph_and_rejects_changed_inputs() {
        let (project, folder) = fixture();
        let capture = || {
            Inputs::capture(
                &ProjectRoot::open(project.path()).unwrap(),
                &ProjectRoot::open(folder.path()).unwrap(),
                || false,
            )
        };
        let inputs = capture().unwrap();
        assert_eq!(
            inputs.files["helper/node_modules/child/index.js"],
            b"module.exports=10;"
        );
        std::fs::write(folder.path().join("helper.tgz"), "wrong").unwrap();
        assert!(matches!(capture(), Err(NpmIntegrity)));
        std::fs::write(project.path().join("package-lock.json"), "{}").unwrap();
        assert!(matches!(capture(), Err(NpmGraph)));
    }
    #[test]
    fn rejects_scripts_links_ambiguous_json_and_unsafe_entries() {
        for invalid in [
            json!({"scripts":{"install":"exit 1"}}),
            json!({"peerDependencies":{}}),
            json!({"optionalDependencies":{}}),
            json!({"link":true}),
            json!({"dependencies":{"x":"file:../x"}}),
        ] {
            assert_eq!(dependencies(&invalid, false), Err(NpmGraph));
        }
        assert!(document(br#"{"dependencies":{"x":1,"\u0078":2}}"#).is_err());
        for (path, kind) in [
            ("package/../bad.js", b'0'),
            ("package/.env", b'0'),
            ("package/x.node", b'0'),
            ("package/link.js", b'1'),
            ("package/x.js", b'2'),
            ("package/package.json", b'0'),
        ] {
            let bytes = tar(&[("package/package.json", "{}", b'0'), (path, "{}", kind)]);
            let mut remaining = MAX_BUNDLE;
            assert!(unpack(&bytes, "p", &mut BTreeMap::new(), &mut remaining).is_err());
        }
    }
}
