#![cfg(windows)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};
#[test]
fn stdio_contract() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_havoc-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |v: Value| writeln!(input, "{v}").unwrap();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"contract","version":"1"}}}),
    );
    let hello = read();
    assert_eq!(hello["result"]["serverInfo"]["name"], "HAVOC");
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    let result = read();
    let tools = result["result"]["tools"].as_array().unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "havoc_cancel_experiment",
            "havoc_discover_mutations",
            "havoc_get_evidence",
            "havoc_get_experiment",
            "havoc_get_report",
            "havoc_list_history",
            "havoc_prepare_mutation",
            "havoc_prepare_runtime",
            "havoc_project",
            "havoc_request_review",
            "havoc_status"
        ]
    );
    for t in tools {
        assert_eq!(
            t["inputSchema"]["additionalProperties"], false,
            "{}",
            t["name"]
        );
    }
    send(
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"havoc_list_history","arguments":{"limit":21}}}),
    );
    assert_eq!(
        read()["result"]["structuredContent"]["error"],
        "invalidInput"
    );
    assert!(tools.iter().any(|t| t["name"] == "havoc_status"));
    send(
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"havoc_status","arguments":{}}}),
    );
    let status = read();
    assert!(
        status["result"]["structuredContent"].is_object(),
        "{status}"
    );
    send(
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"havoc_start","arguments":{}}}),
    );
    let denied = read();
    assert!(denied["error"].is_object() || denied["result"]["isError"] == true);
    drop(input);
    assert!(child.wait().unwrap().success());
}
