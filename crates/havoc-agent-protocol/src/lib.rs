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
    Status {},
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
    PairingRequired {
        code: String,
    },
    Paired {
        #[serde(rename = "projectId")]
        project_id: String,
    },
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Failure {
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
        if r.protocol_version != 1 || r.request_id != expected {
            return Err(Failure::ProtocolMismatch);
        }
        Ok(r)
    }
}
#[test]
fn strict_sequence_and_bounds() {
    let valid = br#"{"protocolVersion":1,"requestId":1,"operation":{"kind":"status"}}"#;
    assert!(Request::parse(valid, 1).is_ok());
    assert!(Request::parse(valid, 2).is_err());
    assert!(Request::parse(&valid[1..], 1).is_err());
    assert!(
        Request::parse(
            br#"{"protocolVersion":1,"requestId":1,"operation":{"kind":"status","start":true}}"#,
            1
        )
        .is_err()
    );
    for n in [0u32, 32769, u32::MAX] {
        assert!(length(n.to_le_bytes(), REQUEST).is_err())
    }
    assert_eq!(length(32768u32.to_le_bytes(), REQUEST).unwrap(), REQUEST);
}
