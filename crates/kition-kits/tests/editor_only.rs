// Copied from kition-sdk crates/kition-kits/tests/editor_only.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A kit without its headless executable in a host that shows kits in editors
//! (`KitManager::with_editors`, Kition Desktop): its tools that run on an open editor through the
//! Kit AI bridge are offered, a call on a file open in its editor goes to the editor, and a call on
//! a file no editor has open answers that the file must be open in its editor. Without the flag, a
//! kit without its executable offers nothing and answers as before; with the executable, every tool
//! is offered as before.
//!
//! Case: `regressions/issue-editor-only-kit-tools`.

use std::sync::{Arc, Mutex};

use kition_kits::tools;
use kition_kits::{KitDefinition, KitManager};
use serde_json::{Value, json};

/// A kit `kit.<name>` editing `.<name>` files, which creates files, exports PNG, keeps drafts and
/// has an object model, and names a headless executable that is not here.
fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "creates": [{ "id": name, "extension": name, "baseName": format!("Untitled {name}"), "size": { "width": 10, "height": 10 } }],
        "exports": [{ "extension": "png" }],
        "agent": {
            "prefix": name, "tools": "document", "drafts": true, "objectModel": true,
            "export": { "command": "file.exportBytes", "data": "data", "params": {} }
        },
        "headless": { "executable": format!("kition-{name}") }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

fn offered(kits: &KitManager) -> Vec<String> {
    let mut names: Vec<String> = tools::installed(kits).into_iter().map(|spec| spec.name).collect();
    names.sort();
    names
}

fn workspace() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"))
}

async fn call(kits: &KitManager, tool: &str, input: Value) -> Result<Value, Value> {
    match tools::call(kits, tool, &input).await {
        Some(Ok(output)) => Ok(output.output),
        Some(Err(error)) => Err(error.structured()),
        None => panic!("{tool} is not a kit tool"),
    }
}

#[test]
fn with_editors_a_kit_without_its_executable_offers_the_tools_its_open_editor_runs() {
    let kit = kit("edoffer");
    let dir = workspace();
    let mut every = tools::tool_names(kit);
    every.sort();
    assert!(every.contains(&"edoffer_create".to_owned()) && every.contains(&"edoffer_export".to_owned()), "{every:?}");
    let in_editor: Vec<String> = every.iter().filter(|name| *name != "edoffer_create").cloned().collect();

    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors();
    assert!(kits.editors() && !kits.has_executable(kit.id));
    assert_eq!(offered(&kits), in_editor, "every tool but create, which makes a file in the headless kit");
    assert!(!kits.statuses()[0].installed, "the kit is still not installed");

    // A server that keeps drafts headless needs the executable for them.
    let headless_drafts = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors().with_headless_drafts();
    let names = offered(&headless_drafts);
    assert!(names.contains(&"edoffer_run".to_owned()) && !names.iter().any(|name| name.contains("draft")), "{names:?}");

    // Without the flag (`kition mcp`, `kition-kits serve`): nothing, as before.
    let without = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]);
    assert!(!without.editors());
    assert!(offered(&without).is_empty());

    // With the executable: every tool, with or without editors.
    let binary = dir.path().join("kition-edoffer");
    std::fs::write(&binary, b"").unwrap_or_else(|error| panic!("{error}"));
    let installed = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(binary.clone()))]);
    assert_eq!(offered(&installed), every);
    let both = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(binary))]).with_editors();
    assert!(both.has_executable(kit.id));
    assert_eq!(offered(&both), every);
}

#[tokio::test]
async fn with_editors_a_call_on_a_file_open_in_its_editor_goes_through_the_bridge() {
    let kit = kit("edlive");
    let dir = workspace();
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors();
    let calls: Arc<Mutex<Vec<String>>> = Arc::default();
    let bridge = kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    let seen = Arc::clone(&calls);
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let mut reply = match message["method"].as_str() {
                Some("kit/documents") => {
                    json!({ "result": { "documents": [{ "path": "deck/a.edlive", "kit": "kit.edlive", "dirty": false, "revision": 1 }] } })
                }
                Some("kit/call") => {
                    let tool = message["params"]["tool"].as_str().unwrap_or_default().to_owned();
                    seen.lock().unwrap_or_else(|error| panic!("{error}")).push(tool.clone());
                    match tool.as_str() {
                        "inspect" => json!({ "result": { "document": { "summary": "Two slides" } } }),
                        "commands" => {
                            json!({ "result": { "commands": [{ "id": "slide.add", "title": "Add slide", "schema": { "type": "object" } }], "total": 1 } })
                        }
                        "check" => json!({ "result": { "diagnostics": [] } }),
                        _ => json!({ "error": { "code": -32601, "message": "unsupported" } }),
                    }
                }
                _ => json!({ "error": { "code": -32000, "message": "no preview" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });

    let inspected = call(&kits, "edlive_inspect", json!({ "path": "deck/a.edlive" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(inspected["live"], true, "{inspected}");
    assert_eq!(inspected["document"]["summary"], "Two slides");
    let listed = call(&kits, "edlive_commands", json!({ "path": "deck/a.edlive" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(listed.to_string().contains("slide.add"), "{listed}");
    let checked = call(&kits, "edlive_check", json!({ "path": "deck/a.edlive" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(checked["diagnostics"], json!([]));
    let got = calls.lock().unwrap_or_else(|error| panic!("{error}")).clone();
    for tool in ["inspect", "commands", "check"] {
        assert!(got.iter().any(|called| called == tool), "the editor got {tool}: {got:?}");
    }
    kits.shutdown().await;
}

#[tokio::test]
async fn with_editors_a_call_on_a_file_no_editor_has_open_says_to_open_it() {
    let kit = kit("edclosed");
    let dir = workspace();
    std::fs::create_dir_all(dir.path().join("deck")).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(dir.path().join("deck/a.edclosed"), b"{}").unwrap_or_else(|error| panic!("{error}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors();
    for (tool, input) in [
        ("edclosed_inspect", json!({ "path": "deck/a.edclosed" })),
        ("edclosed_commands", json!({ "path": "deck/a.edclosed", "query": "add" })),
        ("edclosed_run", json!({ "path": "deck/a.edclosed", "steps": [{ "command": "slide.add" }] })),
        ("edclosed_check", json!({ "path": "deck/a.edclosed" })),
        ("edclosed_export", json!({ "path": "deck/a.edclosed", "to": "out/a.png" })),
    ] {
        let refused = call(&kits, tool, input).await.err().unwrap_or_else(|| panic!("{tool} on a closed file was answered"));
        assert_eq!(refused["error"]["code"], "not-open", "{tool}: {refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.starts_with("`deck/a.edclosed` is not open in the edclosed editor")
                && message.contains("Ask the person to open `deck/a.edclosed` in Kition")
                && message.contains(tool)
                && !message.contains("not installed"),
            "{tool}: {message}"
        );
    }
    // A tool no editor runs, called anyway.
    let refused = call(&kits, "edclosed_create", json!({ "path": "deck/b.edclosed" })).await.err().unwrap_or_else(|| panic!("create was answered"));
    assert_eq!(refused["error"]["code"], "unavailable", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("edclosed_create needs the headless edclosed kit"), "{message}");
    assert!(!dir.path().join("deck/b.edclosed").exists());
    kits.shutdown().await;
}

#[tokio::test]
async fn without_editors_a_kit_without_its_executable_answers_as_before() {
    let kit = kit("edbefore");
    let dir = workspace();
    std::fs::write(dir.path().join("a.edbefore"), b"{}").unwrap_or_else(|error| panic!("{error}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]);
    let refused = call(&kits, "edbefore_inspect", json!({ "path": "a.edbefore" })).await.err().unwrap_or_else(|| panic!("inspect was answered"));
    assert_eq!(refused["error"]["code"], "unavailable", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("is not installed") && !message.contains("is not open"), "{message}");
    kits.shutdown().await;
}

/// A host that opens files itself (Kition Desktop's `show_document`) is named in the refusal, so
/// the agent opens the file instead of asking the person to.
#[tokio::test]
async fn a_closed_file_names_the_host_s_own_opener() {
    let kit = kit("edclosed");
    let dir = workspace();
    std::fs::create_dir_all(dir.path().join("deck")).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(dir.path().join("deck/a.edclosed"), b"{}").unwrap_or_else(|error| panic!("{error}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors().with_opener("show_document");
    let refused = call(&kits, "edclosed_run", json!({ "path": "deck/a.edclosed", "steps": [{ "command": "slide.add" }] }))
        .await
        .err()
        .unwrap_or_else(|| panic!("a run on a closed file was answered"));
    assert_eq!(refused["error"]["code"], "not-open", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("Call `show_document` with `path` `deck/a.edclosed` to open it in Kition, then call edclosed_run again"), "{message}");
    assert!(!message.contains("Ask the person"), "{message}");
}

/// A file the host says no agent may have opened ([`KitManager::with_refused_files`]) is refused with the
/// host's words before any editor is asked for it; every other file, and one that is not there, is as ever.
#[tokio::test]
async fn a_file_the_host_refuses_is_never_opened_for_a_call() {
    let kit = kit("edrefused");
    let dir = workspace();
    for name in ["old.edrefused", "new.edrefused"] {
        std::fs::write(dir.path().join(name), b"{}").unwrap_or_else(|error| panic!("{error}"));
    }
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let asks = Arc::clone(&asked);
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)])
        .with_editors()
        .with_opener("show_document")
        .with_unseen_opener(Arc::new(move |path| {
            asks.lock().unwrap_or_else(|error| panic!("{error}")).push(path);
            Box::pin(async { false })
        }))
        .with_refused_files(Arc::new(|file| file.ends_with("old.edrefused").then(|| "a person has to open it once".to_owned())));
    let file = json!({ "path": "old.edrefused" });
    let run = json!({ "path": "old.edrefused", "steps": [{ "command": "edit.rename" }] });
    for (tool, input) in [("edrefused_inspect", file), ("edrefused_run", run)] {
        let refused = call(&kits, tool, input).await;
        let refused = refused.err().unwrap_or_else(|| panic!("{tool} read a refused file"));
        assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
        assert_eq!(refused["error"]["message"], "`old.edrefused`: a person has to open it once.");
    }
    assert!(asked.lock().unwrap_or_else(|error| panic!("{error}")).is_empty());
    for name in ["new.edrefused", "none.edrefused"] {
        let refused = call(&kits, "edrefused_inspect", json!({ "path": name })).await;
        assert_eq!(refused.err().map(|refused| refused["error"]["code"].clone()), Some(json!("not-open")), "{name}");
    }
    assert_eq!(*asked.lock().unwrap_or_else(|error| panic!("{error}")), ["new.edrefused"]);
}

/// A host that opens a file out of the person's sight ([`KitManager::with_unseen_opener`]) does so for a call
/// on a file no editor has open, and the call runs in that editor. When it cannot, the call is refused as
/// without it.
#[tokio::test]
async fn a_call_on_a_closed_file_opens_it_out_of_sight() {
    let kit = kit("edunseen");
    let dir = workspace();
    for name in ["a.edunseen", "stuck.edunseen"] {
        std::fs::write(dir.path().join(name), b"{}").unwrap_or_else(|error| panic!("{error}"));
    }
    let open: Arc<Mutex<Vec<String>>> = Arc::default();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let (opens, asks) = (Arc::clone(&open), Arc::clone(&asked));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, None)]).with_editors().with_opener("show_document").with_unseen_opener(
        Arc::new(move |path| {
            let (opens, asks) = (Arc::clone(&opens), Arc::clone(&asks));
            Box::pin(async move {
                asks.lock().unwrap_or_else(|error| panic!("{error}")).push(path.clone());
                let opened = !path.starts_with("stuck");
                if opened {
                    opens.lock().unwrap_or_else(|error| panic!("{error}")).push(path);
                }
                opened
            })
        }),
    );
    let bridge = kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let mut reply = match message["method"].as_str() {
                Some("kit/documents") => {
                    let open = open.lock().unwrap_or_else(|error| panic!("{error}")).clone();
                    let listed: Vec<Value> = open
                        .iter()
                        .map(|path| json!({ "path": path, "kit": "kit.edunseen", "dirty": false, "revision": 1, "shown": false }))
                        .collect();
                    json!({ "result": { "documents": listed } })
                }
                Some("kit/call") if message["params"]["tool"] == "inspect" => json!({ "result": { "document": { "summary": "Two slides" } } }),
                _ => json!({ "error": { "code": -32601, "message": "unsupported" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });

    for _ in 0..2 {
        let read = call(&kits, "edunseen_inspect", json!({ "path": "a.edunseen" })).await.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(read["document"]["summary"], "Two slides");
    }
    assert_eq!(*asked.lock().unwrap_or_else(|error| panic!("{error}")), ["a.edunseen"], "asked once: it is open then");

    let refused = call(&kits, "edunseen_inspect", json!({ "path": "stuck.edunseen" }))
        .await
        .err()
        .unwrap_or_else(|| panic!("a read of a closed file was answered"));
    assert_eq!(refused["error"]["code"], "not-open", "{refused}");
    kits.shutdown().await;
}
