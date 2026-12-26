// Copied from kition-sdk crates/kition-kits/tests/unknown_arguments.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! An argument a kit tool does not take is refused before anything runs (KitAgent A1a): the refusal is
//! `invalid-params`, names the argument and lists the ones the tool takes. Left out without a
//! word, a misspelt `draft` wrote the file the person has, and `ids` for `objects` answered the
//! whole document as if that had been asked for. An `objects` that names nothing says so.
//!
//! Case: `sdk.agent.unknown-arguments/refused`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

struct Fixture {
    kits: KitManager,
    dir: tempfile::TempDir,
}

impl Fixture {
    /// The mock kit as `kit.<name>`, offering every kit tool, on a workspace with `a.<name>`.
    fn new(name: &str) -> Self {
        let manifest = json!({
            "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
            "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
            "creates": [{ "id": "mock.text", "extension": name }],
            "exports": [{ "extension": "txt" }],
            "agent": { "prefix": name, "tools": "document", "objectModel": true, "batch": true, "drafts": true, "export": { "command": "file.export", "data": "data" } },
            "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
        });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("kition-mock.sh");
        std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} exec '{}' \"$@\"\n", mock.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join(format!("a.{name}")), "hello").unwrap();
        Self { kits: KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))]), dir }
    }

    async fn call(&self, tool: &str, input: Value) -> Result<Value, Value> {
        match tools::call(&self.kits, tool, &input).await {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()["error"].clone()),
            None => panic!("{tool} is not a kit tool"),
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

/// The arguments a call of each tool may give, beside `path`.
const TAKEN: &[(&str, &[&str])] = &[
    ("inspect", &["basis", "draft", "maxSize", "preview", "scale", "target"]),
    ("commands", &["cursor", "detail", "limit", "query"]),
    ("run", &["basis", "changes", "check", "draft", "preview", "save", "steps", "target", "view"]),
    ("query", &["basis", "describe", "draft", "fields", "follow", "limit", "objects"]),
    ("batch", &["basis", "changes", "check", "draft", "load", "ops", "save"]),
    ("check", &["basis", "code", "cursor", "draft"]),
    ("export", &["draft", "format", "options", "to"]),
    ("create", &["from", "kind", "size"]),
    ("draft_ready", &[]),
    ("draft_reopen", &[]),
];

#[tokio::test]
async fn every_tool_refuses_an_argument_it_does_not_take_and_lists_its_own() {
    let f = Fixture::new("ukall");
    let published = tools::specs();
    for (action, taken) in TAKEN {
        // By the kit's own tool and by the unified one.
        for tool in [format!("ukall_{action}"), format!("kit_{action}")] {
            let refused = match f.call(&tool, json!({ "path": "a.ukall", "bar": 2 })).await {
                Err(refused) => refused,
                Ok(answer) => panic!("{tool} took `bar`: {answer}"),
            };
            assert_eq!(refused["code"], "invalid-params", "{refused}");
            let message = refused["message"].as_str().unwrap_or_default();
            assert!(message.starts_with(&format!("`{tool}` has no parameter `bar`")), "{message}");
            assert!(message.contains("`path`") && taken.iter().all(|name| message.contains(&format!("`{name}`"))), "{message}");
        }
        // The published schema says the same: these arguments and no others.
        let spec = published.iter().find(|spec| spec.name == format!("ukall_{action}")).unwrap_or_else(|| panic!("{action}"));
        assert_eq!(spec.input_schema["additionalProperties"], false, "{action}");
        let mut listed: Vec<&str> = spec.input_schema["properties"].as_object().into_iter().flatten().map(|(name, _)| name.as_str()).collect();
        listed.retain(|name| *name != "path");
        listed.sort_unstable();
        assert_eq!(listed, *taken, "{action}");
    }
    assert_eq!(std::fs::read_to_string(f.file("a.ukall")).unwrap(), "hello");
    f.kits.shutdown().await;
}

#[tokio::test]
async fn a_misspelt_argument_changes_and_reads_nothing() {
    let f = Fixture::new("ukmiss");
    let step = json!({ "command": "text.append", "params": { "text": " world" } });

    // The edit asked for a draft, in a word the tool does not have: the file stays as it is.
    let refused = f.call("ukmiss_run", json!({ "path": "a.ukmiss", "steps": [step], "drafts": true })).await.unwrap_err();
    let message = refused["message"].as_str().unwrap_or_default();
    assert!(message.contains("`drafts`; did you mean `draft`?") && message.ends_with("Nothing was run."), "{message}");
    // So it is for a member a step does not have, before the step ahead of it runs.
    let bare = json!({ "command": "text.append", "param": { "text": " world" } });
    let refused = f.call("ukmiss_run", json!({ "path": "a.ukmiss", "steps": [step, bare] })).await.unwrap_err();
    assert_eq!((&refused["code"], &refused["index"]), (&json!("invalid-params"), &json!(1)), "{refused}");
    assert!(refused["message"].as_str().unwrap_or_default().contains("a step has no `param`"), "{refused}");
    assert_eq!(std::fs::read_to_string(f.file("a.ukmiss")).unwrap(), "hello");

    // Nor is a yes or no taken as left out when it is neither: `"draft": "true"` edited the file.
    for (name, value) in [("draft", json!("true")), ("save", json!("false")), ("draft", json!(1))] {
        let refused = f.call("ukmiss_run", json!({ "path": "a.ukmiss", "steps": [step], name: value })).await.unwrap_err();
        assert_eq!(refused["code"], "invalid-params", "{refused}");
        assert!(refused["message"].as_str().unwrap_or_default().starts_with(&format!("`{name}` is `true` or `false`")), "{refused}");
    }
    // One document has one path: the guards of its edits are kept by it.
    for path in ["./a.ukmiss", "sub/../a.ukmiss", "sub/./a.ukmiss"] {
        for tool in ["ukmiss_run", "kit_run"] {
            let refused = f.call(tool, json!({ "path": path, "steps": [step] })).await.unwrap_err();
            assert_eq!(refused["code"], "invalid-params", "{refused}");
        }
    }
    // And one that leads out of the workspace is not a wrong word but a file no one may have (KHP A29).
    for path in ["../a.ukmiss", "sub/../../a.ukmiss", "./../missing.ukmiss"] {
        for tool in ["ukmiss_run", "ukmiss_inspect", "kit_run"] {
            let steps = if tool == "ukmiss_inspect" { json!({ "path": path }) } else { json!({ "path": path, "steps": [step] }) };
            let refused = f.call(tool, steps).await.unwrap_err();
            assert_eq!(refused["code"], "not-allowed", "{tool} {path}: {refused}");
        }
    }
    assert_eq!(std::fs::read_to_string(f.file("a.ukmiss")).unwrap(), "hello");

    // `ids` is no argument of a query, which answered the whole root object for it.
    let refused = f.call("ukmiss_query", json!({ "path": "a.ukmiss", "ids": ["tag:nope"] })).await.unwrap_err();
    assert_eq!(refused["code"], "invalid-params", "{refused}");
    assert!(refused["message"].as_str().unwrap_or_default().contains("`objects`"), "{refused}");
    // Its own argument for that says when it finds nothing, also beside one it finds.
    for objects in [json!(["tag:nope"]), json!(["root", "tag:nope"])] {
        let missing = f.call("ukmiss_query", json!({ "path": "a.ukmiss", "objects": objects })).await.unwrap_err();
        assert_eq!(missing["code"], "not-found", "{missing}");
        assert!(missing["message"].as_str().unwrap_or_default().contains("tag:nope"), "{missing}");
    }

    // A call with the tool's own arguments runs, those a client fills in empty too.
    let ran = f.call("ukmiss_run", json!({ "path": "a.ukmiss", "steps": [step], "basis": "", "draft": false, "target": {}, "view": null })).await;
    assert_eq!(ran.unwrap_or_else(|error| panic!("{error}"))["saved"], true);
    assert_eq!(std::fs::read_to_string(f.file("a.ukmiss")).unwrap(), "hello world");
    f.kits.shutdown().await;
}
