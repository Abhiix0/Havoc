use serde::{Deserialize, Serialize};
pub const REQUEST: usize = 32768;
pub const RESPONSE: usize = 262144;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub protocol_version: u8,
    pub request_id: u32,
    pub operation: Operation,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
pub enum Operation {
    PrepareMutation(Mutation),
    PrepareRuntime(Runtime),
    Review(Review),
    Cancel(Id),
    Status {},
    Project(Empty),
    Discover(Discover),
    History(History),
    Experiment(Id),
    Report(Id),
    Evidence(Evidence),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Response {
    pub protocol_version: u8,
    pub request_id: u32,
    pub result: Result<Reply, Failure>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "state", rename_all = "camelCase")]
pub enum Reply {
    Data { data: Box<Data> },
    PairingRequired { code: String },
}
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Failure {
    ProjectChanged,
    AuthorizationRequired,
    PreparationCancelled,
    DeadlineExceeded,
    NotFound,
    InternalError,
    IsolationUnavailable,
    RecoveryRequired,
    StalePlan,
    DependenciesRequired,
    UnsupportedProfile,
    DesktopUnavailable,
    PairingRequired,
    SessionRevoked,
    ProtocolMismatch,
    OutcomeUnknown,
    Busy,
    InvalidInput,
    ResponseTooLarge,
}
pub fn length(header: [u8; 4], max: usize) -> Result<usize, Failure> {
    let n = u32::from_le_bytes(header) as usize;
    if n == 0 || n > max {
        return Err(Failure::InvalidInput);
    }
    Ok(n)
}
impl Request {
    pub fn parse(bytes: &[u8], expected: u32) -> Result<Self, Failure> {
        if bytes.len() > REQUEST || expected == 0 {
            return Err(Failure::InvalidInput);
        }
        let r: Self = serde_json::from_slice(bytes).map_err(|_| Failure::InvalidInput)?;
        if r.protocol_version != VERSION || r.request_id != expected {
            return Err(Failure::ProtocolMismatch);
        }
        if !r.operation.valid() {
            return Err(Failure::InvalidInput);
        }
        Ok(r)
    }
}
#[test]
fn strict_sequence_and_bounds() {
    let valid = br#"{"protocolVersion":2,"requestId":1,"operation":{"kind":"status"}}"#;
    assert!(Request::parse(valid, 1).is_ok());
    assert!(Request::parse(valid, 2).is_err());
    assert!(Request::parse(&valid[1..], 1).is_err());
    assert!(
        Request::parse(
            br#"{"protocolVersion":2,"requestId":1,"operation":{"kind":"status","start":true}}"#,
            1
        )
        .is_err()
    );
    for n in [0u32, 32769, u32::MAX] {
        assert!(length(n.to_le_bytes(), REQUEST).is_err())
    }
    assert_eq!(length(32768u32.to_le_bytes(), REQUEST).unwrap(), REQUEST);
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Empty {}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Id {
    pub experiment_id: String,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Evidence {
    pub experiment_id: String,
    pub reference: Reference,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Reference {
    pub kind: Kind,
    pub index: u8,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Kind {
    Stage,
    Transition,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct History {
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(max = 10000)))]
    pub offset: u32,
    #[serde(default = "limit")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 20)))]
    pub limit: u8,
    pub family: Option<Family>,
}
fn limit() -> u8 {
    20
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Family {
    SourceMutation,
    RuntimeFault,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Discover {
    pub scope: Scope,
    pub runner: Option<Preference>,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Preference {
    Unittest,
    NodeTest,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[serde(tag = "kind")]
pub enum Scope {
    Project {},
    Directory { path: String },
    File { path: String },
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Review {
    pub plan_id: String,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Mutation {
    pub scope: Scope,
    pub runner: Runner,
    #[cfg_attr(feature = "schemars", schemars(length(min = 1, max = 6)))]
    pub selected_ids: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[serde(tag = "kind")]
pub enum Runner {
    Unittest { discovery: Discovery },
    NodeTest {},
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Discovery {
    ProjectRoot,
    TestsDirectory,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Profile {
    Python,
    JavaScript,
    TypeScript,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Method {
    #[serde(rename = "GET")]
    Get,
    #[serde(rename = "POST")]
    Post,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Assertion {
    StatusOnly,
    Value42,
    Ok,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub enum Fault {
    Latency,
    UnavailableResponse,
    InterruptedConnection,
    MalformedBody,
    DependencyUnavailable,
    TerminateService,
    Intermittent,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Runtime {
    pub entry: String,
    pub profile: Profile,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1024, max = 65535)))]
    pub port: u16,
    pub variable: String,
    pub readiness_path: String,
    #[cfg_attr(feature = "schemars", schemars(range(min = 200, max = 299)))]
    pub readiness_status: u16,
    #[cfg_attr(feature = "schemars", schemars(range(min = 300, max = 3000)))]
    pub readiness_ms: u16,
    #[cfg_attr(feature = "schemars", schemars(range(min = 25, max = 200)))]
    pub poll_ms: u16,
    pub path: String,
    pub method: Method,
    #[cfg_attr(feature = "schemars", schemars(range(min = 200, max = 299)))]
    pub expected_status: u16,
    pub assertion: Assertion,
    #[cfg_attr(feature = "schemars", schemars(range(min = 100, max = 800)))]
    pub request_ms: u16,
    #[cfg_attr(feature = "schemars", schemars(range(min = 5, max = 7)))]
    pub count: u8,
    pub fault: Fault,
}

impl Operation {
    pub fn valid(&self) -> bool {
        fn relative(p: &str) -> bool {
            p.len() <= 256
                && !p.contains([':', char::from(92)])
                && !p.chars().any(char::is_control)
                && p.split('/').all(|s| !s.is_empty() && !s.starts_with('.'))
        }
        fn scope(s: &Scope) -> bool {
            match s {
                Scope::Project {} => true,
                Scope::File { path } | Scope::Directory { path } => relative(path),
            }
        }
        fn route(p: &str) -> bool {
            p.starts_with('/')
                && p.len() <= 96
                && !p.contains("//")
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        }
        fn key(s: &str) -> bool {
            s.len() == 36
                && s.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        }
        match self {
            Self::Status {} | Self::Project(_) => true,
            Self::Review(r) => key(&r.plan_id),
            Self::Cancel(v) | Self::Experiment(v) | Self::Report(v) => key(&v.experiment_id),
            Self::Evidence(e) => key(&e.experiment_id),
            Self::History(h) => h.offset <= 10000 && (1..=20).contains(&h.limit),
            Self::Discover(d) => scope(&d.scope),
            Self::PrepareMutation(m) => {
                scope(&m.scope)
                    && (1..=6).contains(&m.selected_ids.len())
                    && m.selected_ids.iter().enumerate().all(|(i, k)| {
                        !m.selected_ids[..i].contains(k)
                            && k.len() == 64
                            && k.bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
            }
            Self::PrepareRuntime(r) => {
                relative(&r.entry)
                    && r.entry.len() <= 128
                    && r.port >= 1024
                    && !matches!(r.port, 18081 | 18082)
                    && matches!(
                        r.variable.as_str(),
                        "PAYMENT_SERVICE_URL" | "DEPENDENCY_URL" | "INVENTORY_SERVICE_URL"
                    )
                    && route(&r.path)
                    && route(&r.readiness_path)
                    && (200..300).contains(&r.expected_status)
                    && (200..300).contains(&r.readiness_status)
                    && (300..=3000).contains(&r.readiness_ms)
                    && (25..=200).contains(&r.poll_ms)
                    && (100..=800).contains(&r.request_ms)
                    && (5..=7).contains(&r.count)
            }
        }
    }
}

#[test]
fn mutation_permissions_and_selection() {
    let id = "a".repeat(64);
    let prepare = |ids| {
        Operation::PrepareMutation(Mutation {
            scope: Scope::Project {},
            runner: Runner::NodeTest {},
            selected_ids: ids,
        })
    };
    assert!(prepare(vec![id.clone()]).valid());
    assert!(!prepare(vec![id.clone(), id.clone()]).valid());
    assert!(!prepare(vec![id.to_uppercase()]).valid());
    assert!(!prepare(vec![]).valid());
    assert!(
        !Operation::Discover(Discover {
            scope: Scope::File {
                path: "../secret".into()
            },
            runner: None
        })
        .valid()
    );
}

mod responses;
pub use responses::*;

impl Failure {
    pub fn action(self) -> &'static str {
        use Failure::*;
        match self {
            InvalidInput => "Check the tool arguments against the schema.",
            UnsupportedProfile => "Choose a supported runner or HTTP entry in Ghost.",
            DependenciesRequired => "Verify matching offline dependencies in Ghost.",
            IsolationUnavailable => "Check Docker in Ghost Recovery.",
            RecoveryRequired => "Resolve pending recovery in Ghost before preparing.",
            Busy => "Wait for the current operation to finish.",
            StalePlan | ProjectChanged => {
                "Rediscover the selected project and prepare a fresh plan."
            }
            SessionRevoked | PairingRequired => {
                "Ask the owner to pair the current project in Ghost."
            }
            AuthorizationRequired => {
                "Request review. The owner must authorize and press Start in Ghost."
            }
            PreparationCancelled => "Preparation was cancelled. Inspect cleanup in Ghost.",
            DeadlineExceeded => {
                "The deadline elapsed. Inspect recorded progress and recovery in Ghost."
            }
            OutcomeUnknown => {
                "The outcome is unknown. Inspect Ghost before retrying. Do not automatically resubmit."
            }
            ProtocolMismatch => "Use matching desktop and MCP builds.",
            DesktopUnavailable => "Open Ghost, select a project and enable MCP Integration.",
            InternalError => "Inspect the operation and recovery status in Ghost.",
            NotFound => "Check the identifier and the paired project.",
            ResponseTooLarge => "Reduce the requested scope or inspect the full record in Ghost.",
        }
    }
}
