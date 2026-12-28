//! Bounded, data-only HTTP application launch policy.
use super::*;
use crate::{
    compatibility::WheelBinding, project::ProjectRoot, registry::Registry, snapshot::Preparation,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Profile {
    Python,
    JavaScript,
    TypeScript,
}

impl Profile {
    pub fn from_entry(path: &str) -> Option<Self> {
        if path.len() > 128
            || path.split('/').any(|s| {
                s.is_empty()
                    || !s.as_bytes()[0].is_ascii_alphanumeric()
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
            || path.contains(".d.")
        {
            return None;
        }
        match path.rsplit_once('.')?.1 {
            "py" => Some(Self::Python),
            "js" | "mjs" | "cjs" => Some(Self::JavaScript),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            _ => None,
        }
    }
    pub(crate) fn image(self) -> ImageIdentity {
        use crate::mutation_plan::{NODE_IMAGE, NODE_IMAGE_ID};
        let (reference, id) = if self == Self::Python {
            (FIXTURE_IMAGE, FIXTURE_IMAGE_ID)
        } else {
            (NODE_IMAGE, NODE_IMAGE_ID)
        };
        ImageIdentity {
            reference: reference.into(),
            id: id.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Method {
    GET,
    POST,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Assertion {
    StatusOnly,
    Value42,
    Ok,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Configuration {
    pub project_id: String,
    pub entry: String,
    pub profile: Profile,
    pub port: u16,
    pub variable: String,
    pub readiness_path: String,
    pub readiness_status: u16,
    pub readiness_ms: u16,
    pub poll_ms: u16,
    pub path: String,
    pub method: Method,
    pub expected_status: u16,
    pub assertion: Assertion,
    pub request_ms: u16,
    pub count: u8,
}

fn path_ok(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 96
        && !path.contains("//")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
}
impl Configuration {
    pub fn valid(&self) -> bool {
        valid_digest(&self.project_id)
            && Profile::from_entry(&self.entry) == Some(self.profile)
            && (1024..=65535).contains(&self.port)
            && !matches!(self.port, 18081 | 18082)
            && matches!(
                self.variable.as_str(),
                "PAYMENT_SERVICE_URL" | "DEPENDENCY_URL" | "INVENTORY_SERVICE_URL"
            )
            && path_ok(&self.path)
            && path_ok(&self.readiness_path)
            && (200..300).contains(&self.expected_status)
            && (200..300).contains(&self.readiness_status)
            && (300..=3000).contains(&self.readiness_ms)
            && (25..=200).contains(&self.poll_ms)
            && (100..=800).contains(&self.request_ms)
            && (5..=7).contains(&self.count)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Application {
    pub config: Configuration,
    pub dependencies: Option<WheelBinding>,
    pub protocol: u8,
    pub driver_digest: String,
}
fn driver_digest(profile: Profile) -> String {
    use sha2::{Digest, Sha256};
    let script = if profile == Profile::Python {
        concat!(
            include_str!("runtime_proxy.py"),
            "\n",
            include_str!("runtime_http.py")
        )
    } else {
        include_str!("runtime_http.cjs")
    };
    format!("{:x}", Sha256::digest(script.as_bytes()))
}
impl Application {
    pub(crate) fn valid(&self) -> bool {
        self.protocol == 1
            && self.driver_digest == driver_digest(self.config.profile)
            && self.config.valid()
            && self.dependencies.as_ref().is_none_or(|d| {
                d.valid()
                    && d.project == self.config.project_id
                    && d.mapping.is_some() == (self.config.profile != Profile::Python)
            })
    }
}

pub fn check_application(
    registry: &Registry,
    project: &ProjectRoot,
    config: &Configuration,
    runner: Option<crate::compatibility::Runner<'_>>,
) -> Result<(), RuntimeError> {
    if !config.valid() || project.project_id().as_ref() != Some(&config.project_id) {
        return Err(RuntimeError::Configuration);
    }
    let deps = runner.and_then(|r| r.wheels);
    crate::compatibility::application(project, &project.inspect(), &config.entry, deps.is_some())
        .map_err(|reason| {
        if reason.starts_with("Verify offline") {
            RuntimeError::Dependencies
        } else {
            RuntimeError::Ineligible(reason)
        }
    })?;
    if let Some((binding, folder)) = deps {
        if binding.mapping.is_some() != (config.profile != Profile::Python) {
            return Err(RuntimeError::Dependencies);
        }
        binding
            .verify_inputs(registry, project, project, folder)
            .map_err(|_| RuntimeError::Dependencies)?;
        registry
            .verify_dependency_image(&binding.identity, &config.profile.image())
            .map_err(|_| RuntimeError::Dependencies)?;
    }
    Ok(())
}
pub(crate) fn prepare(
    registry: &Registry,
    id: ResourceId,
    project: &ProjectRoot,
    config: Configuration,
    fault: Fault,
    runner: Option<crate::compatibility::Runner<'_>>,
    control: Option<&Preparation>,
) -> Result<PreparedRuntime, RuntimeError> {
    use super::execution::discard;
    if !config.valid() || project.project_id().as_ref() != Some(&config.project_id) {
        return Err(RuntimeError::Configuration);
    }
    let records = registry.reserve_batch(2)?;
    let keys = [records[0].id, records[1].id];
    let result = (|| {
        let deps = runner.and_then(|r| r.wheels);
        let copy = |index: usize| -> Result<_, RuntimeError> {
            let r = &records[index];
            let snapshot = registry.snapshots().copy_and_verify(
                r.snapshot,
                r.owner,
                project,
                control,
                deps.is_some() && config.profile != Profile::Python,
                || {},
            )?;
            let (_, path) = registry.snapshots().owned_payload(r.snapshot, r.owner)?;
            let root = ProjectRoot::open(&path).map_err(|_| RuntimeError::Integrity)?;
            let report = root.inspect();
            crate::compatibility::application(&root, &report, &config.entry, deps.is_some())
                .map_err(RuntimeError::Ineligible)?;
            if let Some((binding, folder)) = &deps {
                binding
                    .verify_inputs(registry, project, &root, folder)
                    .map_err(|_| RuntimeError::Dependencies)?;
                registry.verify_dependency_image(&binding.identity, &config.profile.image())?;
            }
            registry.prepared(r.id)?;
            Ok(snapshot)
        };
        let a = copy(0)?;
        let b = copy(1)?;
        if a.inventory != b.inventory {
            return Err(RuntimeError::Integrity);
        }
        let mut plan = RuntimePlan::new(Fixture::Imported, fault, a.identity, b.identity);
        plan.id = id;
        plan.image = config.profile.image();
        plan.observation_requests = config.count;
        let digest = driver_digest(config.profile);
        plan.application = Some(Application {
            config,
            dependencies: deps.map(|d| d.0),
            protocol: 1,
            driver_digest: digest,
        });
        plan.validate(Instant::now())?;
        Ok(PreparedRuntime {
            progress: None,
            plan,
            scope: a.scope,
            records: keys,
        })
    })();
    if result.is_err() {
        discard(registry, keys)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_profiles_are_explicit() {
        for (ext, profile) in [
            ("py", Profile::Python),
            ("js", Profile::JavaScript),
            ("cjs", Profile::JavaScript),
            ("mjs", Profile::JavaScript),
            ("ts", Profile::TypeScript),
            ("cts", Profile::TypeScript),
            ("mts", Profile::TypeScript),
        ] {
            assert_eq!(
                Profile::from_entry(&format!("src/server.{ext}")),
                Some(profile)
            );
        }
        for path in [
            "/server.py",
            "../server.py",
            "C:/server.js",
            "server.tsx",
            "server.jsx",
            "server.d.ts",
            "run;sh.py",
        ] {
            assert!(Profile::from_entry(path).is_none());
        }
    }

    #[test]
    fn application_plan_is_scoped_immutable_and_single_use() {
        let temp = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("server.py"), "print(1)").unwrap();
        let project = ProjectRoot::open(source.path()).unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let c = Configuration {
            project_id: project.project_id().unwrap(),
            entry: "server.py".into(),
            profile: Profile::Python,
            port: 8080,
            variable: "DEPENDENCY_URL".into(),
            readiness_path: "/ready".into(),
            readiness_status: 200,
            readiness_ms: 1500,
            poll_ms: 50,
            path: "/".into(),
            method: Method::GET,
            expected_status: 200,
            assertion: Assertion::Ok,
            request_ms: 400,
            count: 5,
        };
        let make = |c| {
            prepare(
                &registry,
                ResourceId::new(),
                &project,
                c,
                Fault::Latency,
                None,
                None,
            )
        };
        for (key, val) in [
            ("entry", "../server.py"),
            ("entry", "absent.py"),
            ("entry", "run.tsx"),
            ("variable", "HTTP_PROXY"),
            ("variable", "NODE_OPTIONS"),
            ("variable", "API_TOKEN"),
            ("path", "//external"),
            ("path", "https://example.org"),
            ("readinessPath", "/../"),
            ("projectId", &"0".repeat(64)),
        ] {
            let mut v = serde_json::to_value(&c).unwrap();
            v[key] = val.into();
            assert!(make(serde_json::from_value(v).unwrap()).is_err());
            assert!(registry.pending().unwrap().is_empty());
        }
        let mut v = serde_json::to_value(&c).unwrap();
        v["command"] = "shell".into();
        assert!(serde_json::from_value::<Configuration>(v).is_err());
        assert!(
            !Configuration {
                port: 18081,
                ..c.clone()
            }
            .valid()
        );
        assert!(
            !Configuration {
                count: 100,
                ..c.clone()
            }
            .valid()
        );
        let p = make(c.clone()).unwrap();
        use crate::runtime_results::{
            RequestKind,
            http::{Http, Observation, Reason},
        };
        let app = p.plan.application().unwrap();
        let schedule = Some(Fault::Latency.schedule());
        let mut http = Http {
            reason: Reason::Complete,
            ready_ms: Some(10),
            rows: (1..=5)
                .map(|index| Observation {
                    index,
                    started_ms: u32::from(index) * 400,
                    duration_ms: 5,
                    kind: RequestKind::Ok,
                    status: Some(200),
                    alive: true,
                    dependency: true,
                    activation_ms: None,
                    removed_ms: None,
                })
                .collect(),
        };
        assert!(http.evaluate(app, schedule).is_none());
        http.rows[1].activation_ms = Some(801);
        http.rows[1].removed_ms = Some(1002);
        assert!(http.evaluate(app, schedule).is_some());
        http.rows[1].status = Some(502);
        assert!(http.evaluate(app, schedule).is_none());
        http.rows[1].status = Some(200);
        http.rows.pop();
        assert!(http.evaluate(app, schedule).is_none());
        let auth = RuntimeAuthorizations::default();
        auth.record_native_approval(p.plan()).unwrap();
        let mut changed = p.plan.clone();
        changed.application.as_mut().unwrap().config.port += 1;
        assert!(auth.consume(&changed).is_err());
        let auth = RuntimeAuthorizations::default();
        auth.record_native_approval(p.plan()).unwrap();
        let mut permit = auth.consume(p.plan()).unwrap();
        assert!(auth.consume(p.plan()).is_err());
        permit.expiry = Instant::now();
        assert!(permit.revalidate().is_err());
        let dir = p.verify(&registry, false).unwrap();
        std::fs::write(dir.join("server.py"), "tampered").unwrap();
        assert!(p.verify(&registry, false).is_err());
        p.discard(&registry).unwrap();
        std::fs::write(source.path().join("requirements.txt"), "example==1.0").unwrap();
        assert!(make(c).is_err());
    }
}
