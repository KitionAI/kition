// Copied from kition-sdk crates/kition-kits/tests/offered_tools.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A tool the MCP server lists is never answered as an unknown one, whatever its arguments: a call that
//! breaks them answers a tool error with a published code, saying what is wrong. The tools are read
//! from `tools/list`, so one that is added is tested too.
//!
//! Its own test binary: the unified tool set is a switch for the whole process, so one test turns it.
//!
//! Case: `regressions/issue-62`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use kition_kits::definitions::Found;
use kition_kits::supply::{KitSupply, SupplyError};
use kition_kits::{KitDefinition, KitManager, mcp, tools};
use serde_json::{Map, Value, json};

#[path = "support/binary.rs"]
mod binary;

/// `kit.<name>`, which opens `.<name>` files and offers every kit tool.
fn definition(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": name }],
        "exports": [{ "extension": "txt" }],
        "agent": { "prefix": name, "tools": "document", "objectModel": true, "batch": true, "drafts": true, "export": { "command": "file.export", "data": "data" } },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

/// The mock kit as `kit.<name>`, on a workspace with `a.<name>`.
fn mock(name: &str) -> (KitManager, tempfile::TempDir) {
    let kit = definition(name);
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-mock.sh");
    std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} exec '{}' \"$@\"\n", mock.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join(format!("a.{name}")), "hello").unwrap();
    (KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))]), dir)
}

/// Offers the kit `waiting`, installs nothing, and counts how often it is asked to.
struct Asked {
    waiting: &'static KitDefinition,
    times: AtomicUsize,
}

impl KitSupply for Asked {
    fn available(&self) -> Vec<&'static KitDefinition> {
        vec![self.waiting]
    }

    fn install(&self, extension: &str) -> Result<Found, SupplyError> {
        self.times.fetch_add(1, Ordering::Relaxed);
        Err(SupplyError::new("off", format!("this test installs no .{extension} kit")))
    }
}

/// Each request is on a connection of its own: the tests run at the same time, and one connection refuses
/// a request id that is in flight.
async fn request(kits: &KitManager, method: &str, params: Value) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let connection = mcp::Session::single_message();
    mcp::handle_in(kits, &connection, &message, tools::CallOptions::default()).await.unwrap_or_else(|| panic!("{method} is answered"))
}

async fn listed(kits: &KitManager) -> Vec<Value> {
    let answer = request(kits, "tools/list", json!({})).await;
    answer["result"]["tools"].as_array().cloned().unwrap_or_else(|| panic!("no list of tools: {answer}"))
}

/// The error a call of the listed `tool` is refused with: a tool error with a published code and a message.
async fn refused(kits: &KitManager, tool: &str, arguments: Value) -> (String, String) {
    let answer = request(kits, "tools/call", json!({ "name": tool, "arguments": arguments })).await;
    assert!(answer.get("error").is_none(), "{tool} {arguments} is no tool error: {answer}");
    assert_eq!(answer["result"]["isError"], true, "{tool} {arguments}: {answer}");
    let error = &answer["result"]["structuredContent"]["error"];
    let code = error["code"].as_str().unwrap_or_default().to_owned();
    assert!(tools::ErrorCode::ALL.iter().any(|known| known.as_str() == code), "{tool} {arguments}: {error}");
    let message = error["message"].as_str().unwrap_or_default().to_owned();
    assert!(!message.is_empty(), "{tool} {arguments}: {error}");
    (code, message)
}

/// A value each required argument takes. A tool that requires another one needs its value here.
fn taken(argument: &str, name: &str) -> Value {
    match argument {
        "path" => json!(format!("a.{name}")),
        "steps" => json!([{ "command": "text.append", "params": { "text": " world" } }]),
        "ops" => json!([]),
        "to" => json!("b.txt"),
        other => panic!("say which value the required argument `{other}` takes"),
    }
}

/// Every listed tool, without each argument it requires and with a value of another type for it.
async fn refuses_what_its_schema_refuses(kits: &KitManager, name: &str) {
    let listed = listed(kits).await;
    assert!(listed.len() >= 9, "{listed:?}");
    for tool in &listed {
        let called = tool["name"].as_str().unwrap_or_default();
        let required: Vec<&str> = tool["inputSchema"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert!(required.contains(&"path"), "{called}");
        let full: Map<String, Value> = required.iter().map(|argument| ((*argument).to_owned(), taken(argument, name))).collect();
        for argument in &required {
            let mut without = full.clone();
            without.remove(*argument);
            let mut mistyped = full.clone();
            mistyped.insert((*argument).to_owned(), json!(42));
            for arguments in [without, mistyped] {
                let (code, message) = refused(kits, called, Value::Object(arguments)).await;
                if *argument == "path" {
                    assert_eq!(code, "invalid-params", "{called}: {message}");
                    assert!(message.contains("`path`"), "{called}: {message}");
                }
            }
        }
        let (code, message) = refused(kits, called, json!({})).await;
        assert_eq!(code, "invalid-params", "{called}: {message}");
        assert!(message.starts_with("missing `path`") && message.contains(&format!("report.{name}")), "{called}: {message}");
    }
}

#[tokio::test]
async fn a_listed_tool_is_never_an_unknown_one() {
    let name = "oftool";
    let (kits, dir) = mock(name);
    for unified in [false, true] {
        tools::set_unified(unified);
        refuses_what_its_schema_refuses(&kits, name).await;

        // Schema-valid paths that pick no kit: the refusal names the file and what the kit opens.
        for tool in listed(&kits).await {
            let tool = tool["name"].as_str().unwrap_or_default();
            for path in ["report", "sub.dir/report", "report.zzzzzz"] {
                let mut arguments = json!({ "path": path });
                if tool.ends_with("_run") {
                    arguments["steps"] = taken("steps", name);
                } else if tool.ends_with("_export") {
                    arguments["to"] = taken("to", name);
                }
                let (code, message) = refused(&kits, tool, arguments).await;
                assert_eq!(code, "invalid-params", "{tool} {path}: {message}");
                assert!(message.contains(&format!("`{path}`")) && message.contains(&format!(".{name}")), "{tool} {path}: {message}");
            }
        }

        // A name the server does not list is an unknown tool, as before.
        let answer = request(&kits, "tools/call", json!({ "name": "kit_no_such_operation", "arguments": { "path": format!("a.{name}") } })).await;
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
        assert!(answer["error"]["message"].as_str().unwrap_or_default().contains("unknown tool"), "{answer}");
    }

    // The unified tools say which argument is misspelt, what a `path` is and why one picks no kit.
    let (_, message) = refused(&kits, "kit_inspect", json!({ "file": format!("a.{name}") })).await;
    assert!(message.starts_with("`kit_inspect` has no parameter `file`") && message.contains("`path`"), "{message}");
    let (_, message) = refused(&kits, "kit_inspect", json!({ "path": 42 })).await;
    assert!(message.starts_with("`path` is a string, not 42"), "{message}");
    let (_, message) = refused(&kits, "kit_inspect", json!({ "path": "report" })).await;
    assert!(message.starts_with("`report` has no file extension"), "{message}");
    let (_, message) = refused(&kits, "kit_inspect", json!({ "path": "report.zzzzzz" })).await;
    assert!(message.starts_with("no kit here opens .zzzzzz files"), "{message}");
    // One that picks a kit reaches it: a file that is not there is the call's failure.
    refused(&kits, "kit_inspect", json!({ "path": format!("missing.{name}") })).await;

    assert_eq!(std::fs::read_to_string(dir.path().join(format!("a.{name}"))).unwrap(), "hello", "nothing was run");
    tools::set_unified(false);
    kits.shutdown().await;
}

/// With a kit to install on first use, only a file of that kit asks for an install: a path that picks no
/// kit does not, and white space around a path does not make its installed kit a missing one.
#[tokio::test]
async fn only_a_file_of_a_missing_kit_asks_the_supply() {
    let name = "ofsupply";
    let (kits, _dir) = mock(name);
    let asked = Arc::new(Asked { waiting: definition("ofwaiting"), times: AtomicUsize::new(0) });
    let supply: Arc<dyn KitSupply> = asked.clone();
    let kits = kits.with_supply(supply);

    let spaced = json!({ "name": "kit_inspect", "arguments": { "path": format!(" a.{name} ") } });
    let read = request(&kits, "tools/call", spaced).await;
    assert_eq!(read["result"]["isError"], false, "{read}");
    for arguments in [json!({}), json!({ "path": 42 }), json!({ "path": "report" })] {
        let (code, message) = refused(&kits, "kit_inspect", arguments).await;
        assert_eq!(code, "invalid-params", "{message}");
    }
    assert_eq!(asked.times.load(Ordering::Relaxed), 0);

    let (code, message) = refused(&kits, "kit_inspect", json!({ "path": "a.ofwaiting" })).await;
    assert_eq!((code.as_str(), message.as_str()), ("not-allowed", "this test installs no .ofwaiting kit"));
    assert_eq!(asked.times.load(Ordering::Relaxed), 1);
    kits.shutdown().await;
}
