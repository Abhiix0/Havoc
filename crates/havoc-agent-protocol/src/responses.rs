use super::*;
pub const VERSION: u8 = 2;
macro_rules! dto {
 ($name:ident { $($field:ident:$ty:ty),* }) => {
 #[derive(Serialize,Deserialize)]
 #[serde(rename_all="camelCase",deny_unknown_fields)]
 pub struct $name { $(pub $field:$ty),* }
 };
}
dto!(Connection{paired:bool,project_id:String,recovery_required:bool,engine_checked:bool,operation:Option<String>});
dto!(ProjectData{project_id:String,untrusted_name:Option<String>,entries:Vec<File>,incomplete:bool,verified_selection:bool,recovery_required:bool,engine_checked:bool});
dto!(File {
    path: String,
    profile: String
});
dto!(DiscoveryData{profiles:Vec<Support>,candidates:Vec<Candidate>,incomplete:bool});
dto!(Support {
    runner: String,
    state: String,
    reason: String,
    extensions: String
});
dto!(Candidate {
    id: String,
    language: String,
    operator: String,
    path: String,
    range: Span,
    location: Position,
    selectable: bool
});
dto!(Position {
    line: usize,
    column: usize
});
dto!(Span {
    start: usize,
    end: usize
});
dto!(Live{failure:Option<Failure>,plan_id:String,family:String,state:String,authorization:String,review_requested:bool,plan_valid_ms:Option<u64>,lifecycle:Option<Lifecycle>,runtime_progress:Option<String>,mutation_progress:Option<MutationProgress>});
dto!(MutationProgress {
    baseline_finished: bool,
    finished: usize,
    total: usize
});
dto!(Cancellation {
    experiment_id: String,
    lifecycle:Option<Lifecycle>,cancel_requested: bool
});
dto!(Page{rows:Vec<Record>,has_more:bool});
dto!(Record{experiment_id:String,family:String,created_at:i64,completed_at:Option<i64>,lifecycle:Option<Lifecycle>,conclusion:Option<Conclusion>,interrupted:bool,unresolved_resources:u32});
dto!(Lifecycle{state:String,outcome:Option<String>,cleanup:String});
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "family",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Conclusion {
    SourceMutation {
        baseline: String,
        mutants: Vec<String>,
    },
    RuntimeFault {
        baseline: String,
        fault: String,
        recovery: String,
        baseline_metrics: Option<Metrics>,
        fault_metrics: Option<Metrics>,
    },
}
dto!(Metrics {
    attempted: usize,
    successful: usize,
    failures: usize,
    retries: usize,
    total_request_ms: u64
});
dto!(Investigation{experiment_id:String,rule_set_version:u16,conclusion:Option<Conclusion>,outcome:Option<String>,completeness:String,cleanup:Option<String>,unresolved_resources:u32,mutation_score:Option<Score>,findings:Vec<Finding>,omitted:usize,limitations:Vec<String>});
dto!(Score{percent:Option<f64>,denominator:usize,counts:Counts});
dto!(Counts {
    killed: usize,
    survived: usize,
    invalid: usize,
    timed_out: usize,
    cancelled: usize,
    inconclusive: usize,
    not_run: usize
});
dto!(Finding{id:String,rule:String,category:String,severity:String,confidence:String,completeness:String,interpretation:String,evidence:Vec<Reference>,limitation:String,location:Option<SourceLocation>,guidance:Guidance});
dto!(SourceLocation {
    path: String,
    location: Position
});
dto!(Guidance {
    investigate: String,
    why: String,
    verify: String,
    resolved: String
});
dto!(MutationIdentity {
    id: String,
    operator: String,
    path: String,
    location: Position
});
dto!(Transition {
    sequence: u8,
    observed_at: i64,
    lifecycle: Lifecycle
});
dto!(Stage{mutation:Option<MutationIdentity>,approved_fault:Option<String>,stage:u8,evidence_id:String,recorded_at:i64,verdict:Option<String>,duration_ms:Option<u64>,completeness:String,cleanup_verified:Option<bool>,runtime_verdict:Option<String>,metrics:Option<Metrics>,http:Option<Http>,restoration:Option<String>,timeline:Option<Timeline>});
dto!(Http{reason:String,ready_ms:Option<u32>,rows:Vec<HttpRow>});
dto!(HttpRow{index:u8,kind:String,status:Option<u16>,started_ms:u32,duration_ms:u32,alive:bool,dependency:bool,activation_ms:Option<u32>,removed_ms:Option<u32>});
dto!(Timeline{requests:Vec<Attempt>,faults:Vec<Activation>,application:Vec<String>,restorations:Vec<Restoration>});
dto!(Attempt{index:u8,attempt:u8,status:Option<u16>,kind:String,duration_ms:u32});
dto!(Activation{request:u8,state:String,lifecycle:Option<String>});
dto!(Restoration {
    after_request: u8,
    duration_ms: u32
});

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Data {
    Status(Connection),
    Project(ProjectData),
    Discover(DiscoveryData),
    Preparation(Live),
    Review(Live),
    Experiment(Live),
    Recorded(Record),
    Cancel(Cancellation),
    History(Page),
    Report(Investigation),
    Stage(Box<Stage>),
    Transition(Transition),
}
impl Response {
    pub fn parse(bytes: &[u8], id: u32, op: &Operation) -> Result<Self, Failure> {
        if bytes.len() > RESPONSE {
            return Err(Failure::ResponseTooLarge);
        }
        let frame: Self = serde_json::from_slice(bytes).map_err(|_| Failure::ProtocolMismatch)?;
        if id == 0 || frame.request_id != id || frame.protocol_version != VERSION {
            return Err(Failure::ProtocolMismatch);
        }
        use Data as D;
        use Operation as O;
        let valid = match &frame.result {
            Err(_) => true,
            Ok(Reply::PairingRequired { code }) => {
                matches!(op, O::Status {})
                    && code.len() == 6
                    && code.bytes().all(|b| b.is_ascii_digit())
            }
            Ok(Reply::Data { data }) => match (op, data.as_ref()) {
                (O::Status {}, D::Status(c)) => c.paired,
                (O::Project(_), D::Project(p)) => p.entries.len() <= 64,
                (O::Discover(_), D::Discover(d)) => d.candidates.len() <= 64,
                (O::PrepareMutation(_), D::Preparation(l)) => l.family == "mutation",
                (O::PrepareRuntime(_), D::Preparation(l)) => l.family == "runtime",
                (O::Review(r), D::Review(l)) => r.plan_id == l.plan_id,
                (O::Experiment(r), D::Experiment(l)) => r.experiment_id == l.plan_id,
                (O::Experiment(r), D::Recorded(l)) => r.experiment_id == l.experiment_id,
                (O::Cancel(r), D::Cancel(l)) => r.experiment_id == l.experiment_id,
                (O::History(r), D::History(p)) => p.rows.len() <= usize::from(r.limit),
                (O::Report(r), D::Report(l)) => r.experiment_id == l.experiment_id,
                (O::Evidence(r), D::Stage(s)) => {
                    matches!(r.reference.kind, Kind::Stage) && r.reference.index == s.stage
                }
                (O::Evidence(r), D::Transition(t)) => {
                    matches!(r.reference.kind, Kind::Transition) && r.reference.index == t.sequence
                }
                _ => false,
            },
        };
        if !valid || !bounded(&serde_json::to_value(&frame).map_err(|_| Failure::ProtocolMismatch)?)
        {
            return Err(Failure::ProtocolMismatch);
        }
        Ok(frame)
    }
}
fn bounded(value: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match value {
        String(s) => s.len() <= 2048 && !s.chars().any(char::is_control),
        Array(v) => v.len() <= 128 && v.iter().all(bounded),
        Object(o) => o.iter().all(|(key, value)| {
            if matches!(key.as_str(), "path" | "untrustedName")
                && let Some(path) = value.as_str()
            {
                return safe_relative(path);
            }
            bounded(value)
        }),
        _ => true,
    }
}
#[test]
fn correlated_frames() {
    let op = Operation::Status {};
    let b=br#"{"protocolVersion":2,"requestId":1,"result":{"Ok":{"state":"data","data":{"type":"status","paired":true,"projectId":"x","recoveryRequired":false,"engineChecked":true}}}}"#;
    let frame = Response::parse(b, 1, &op).unwrap();
    assert!(Response::parse(&serde_json::to_vec(&frame).unwrap(), 1, &op).is_ok());
    assert!(Response::parse(b, 2, &op).is_err());
    assert!(Response::parse(b, 1, &Operation::Project(Empty {})).is_err());
    assert!(Response::parse(&vec![0; RESPONSE + 1], 1, &op).is_err());
    let bad = String::from_utf8_lossy(b).replace("true,", "true,\"permit\":0,");
    assert!(Response::parse(bad.as_bytes(), 1, &op).is_err());
}

pub fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 256
        && !path.chars().any(char::is_control)
        && !path.contains([':', char::from(92)])
        && path
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.'))
}
#[test]
fn all_error_codes_roundtrip_without_internal_text() {
    use Failure::*;
    for error in [
        InvalidInput,
        UnsupportedProfile,
        DependenciesRequired,
        IsolationUnavailable,
        RecoveryRequired,
        Busy,
        StalePlan,
        ProjectChanged,
        SessionRevoked,
        AuthorizationRequired,
        PreparationCancelled,
        DeadlineExceeded,
        OutcomeUnknown,
        InternalError,
        ResponseTooLarge,
        ProtocolMismatch,
        DesktopUnavailable,
        NotFound,
        PairingRequired,
    ] {
        let frame = Response {
            protocol_version: VERSION,
            request_id: 7,
            result: Err(error),
        };
        let bytes = serde_json::to_vec(&frame).unwrap();
        let decoded = Response::parse(&bytes, 7, &Operation::Status {}).unwrap();
        assert_eq!(decoded.result.err(), Some(error));
        assert!(!error.action().is_empty());
    }
}
#[test]
fn project_paths_and_response_limits_are_enforced() {
    let op = Operation::Project(Empty {});
    let frame = |path: &str| {
        serde_json::to_vec(&Response {
            protocol_version: VERSION,
            request_id: 1,
            result: Ok(Reply::Data {
                data: Box::new(Data::Project(ProjectData {
                    project_id: "fixture".into(),
                    untrusted_name: None,
                    entries: vec![File {
                        path: path.into(),
                        profile: "python".into(),
                    }],
                    incomplete: false,
                    verified_selection: false,
                    recovery_required: false,
                    engine_checked: true,
                })),
            }),
        })
        .unwrap()
    };
    for path in ["D:/secret", "../key", "/root", "abc/.env", "a\\b"] {
        assert!(Response::parse(&frame(path), 1, &op).is_err())
    }
    let mut bytes = frame("src/server.py");
    bytes.resize(RESPONSE, b' ');
    assert!(Response::parse(&bytes, 1, &op).is_ok());
    bytes.push(b' ');
    assert!(matches!(
        Response::parse(&bytes, 1, &op),
        Err(Failure::ResponseTooLarge)
    ));
}
