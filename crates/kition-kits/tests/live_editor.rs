// Copied from kition-sdk crates/kition-kits/tests/live_editor.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The live-editor path (C3b): a document open in its editor is edited through the Kit AI bridge,
//! and the agent's tools answer as on the headless path.
//!
//! - Atomic runs (KHP A53): the editor undoes the steps before a failing one in the agent's undo
//!   scope and says so; the tool answers `index`, `rolledBack` and an empty `completed`, as
//!   headless, and `editedMeanwhile` when the person edited while the run was under way. The runs
//!   are shared with the editor's own tests (`fixtures/live-runs.json`, played by
//!   `packages/kit-editor/src/useKitSession.test.tsx`), so the two sides cannot drift apart.
//!
//! - Call context: an editor that lists the capability `context` runs each step in an editor
//!   state of the agent's own, so the server plans the run as on the headless path (`on` into
//!   the command's targets, else the selection; `at.part`, else the run's `target`; `at.time`) and
//!   hands each step its `context`; a plan the headless path refuses is refused the same way and
//!   reaches nothing (`fixtures/live-context.json`, which the editor's tests play too). An editor
//!   that does not list it keeps the typed refusal (`tests/call_context.rs`).
//!
//! - Receipts: an editor that lists the capability `changes` answers the bridge's `version` and
//!   `changes {since}` from its KDM state, so `<prefix>_run` and `<prefix>_batch` in it answer
//!   `changes` and `diagnostics {new, resolved}` exactly as headless (`fixtures/live-receipts.json`,
//!   whose change set the editor's worker tests compute); one that does not keeps
//!   `changesUnavailable` (`tests/receipts.rs`).
//!
//! - The revision chain and the premise guard: an editor that lists `changes` has a journal here
//!   (`<file>#editor`). Before every call the server reads the editor's KDM state version, and
//!   what changed since the version it saw last that the agents' own calls did not make is
//!   someone else's: a journal entry by `person` (the editor reported the change as the person's)
//!   or `other`, with its change set. `basis`, `others` and `conflict` then work as headless: the
//!   person's edit of another object is named in `others` and the write applies; the person's
//!   deletion or move of the write's target refuses it as `conflict` (`deleted`, `relocated`).
//!
//! - Preview by explicit view: the picture of a view comes from the kit's render command run in
//!   the editor with that view (in the agent's own editor state, when the editor lists `context`),
//!   checked against the render command's parameter schema as the editor lists it (`schema`), so a
//!   view member it does not take is `invalid-params` and nothing is drawn
//!   (`regressions/issue-live-render-view-schema`).
//!
//! - The tools' own reads: a preview and an export run in the editor also when the kit keeps their
//!   commands from agents (`agent.editorOnly`), as headless: the refused step runs again as the
//!   host's (`regressions/issue-live-own-reads-kept`).
//!
//! - Content: `<prefix>_inspect` answers the rows or paragraphs its target names from the document
//!   in the editor, unsaved edits included, as headless (`regressions/issue-live-inspect-content`).
//!
//! - Search: `<prefix>_commands` finds in an open document what it finds in the closed file: several
//!   ids, phrases between commas, and the closest by spelling (`regressions/issue-live-command-search`).
//!
//! - Files: a step's file parameter is a workspace path (KHP A29) here too, checked before anything
//!   reaches the editor, which gets it as its document names files
//!   (`regressions/issue-files-by-workspace-path`).
//!
//! The editor window here is scripted: it answers the bridge's requests as `@kition/kit-editor`
//! answers them, from the shared fixtures.
//!
//! Cases: `sdk.agent.live-editor/atomic-run`, `sdk.agent.live-editor/call-context`,
//! `sdk.agent.live-editor/receipts`, `sdk.agent.live-editor/premise-guard`,
//! `regressions/issue-live-render-view-schema`, `regressions/issue-live-inspect-content`,
//! `regressions/issue-live-own-reads-kept`, `regressions/issue-live-command-search`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kition_kits::tools;
use kition_kits::{KitDefinition, KitManager};
use serde_json::{Value, json};

#[cfg(unix)]
#[path = "support/binary.rs"]
mod binary;

/// A kit `kit.<name>` editing `.<name>` files, with no headless kit: every call goes to the editor.
/// A name starting `lvrender` declares the render command `file.render` (`agent.render`), and one
/// starting `lvrenderkeep` the export command `file.export` too, for `.txt`.
fn kit(name: &str) -> &'static KitDefinition {
    let mut agent = json!({ "prefix": name, "tools": "document" });
    if name.starts_with("lvrender") {
        agent["render"] = json!("file.render");
    }
    if name.starts_with("lvrenderkeep") {
        agent["export"] = json!({ "command": "file.export", "data": "data" });
    }
    if matches!(name, "lvterminal" | "lvdoc" | "lvfiles") {
        agent["drafts"] = json!(true);
    }
    if name == "lvsheet" {
        agent["partIds"] = json!("sheet");
    }
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "exports": if name.starts_with("lvrenderkeep") { json!([{ "extension": "txt", "mime": "text/plain", "command": "file.export" }]) } else { json!([]) },
        "agent": agent
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{err}"))).unwrap_or_else(|err| panic!("{err}"))
}

/// How the scripted editor answers one `kit/call`: the tool and its arguments, to its answer.
type Answer = Box<dyn Fn(&str, &Value) -> Value + Send + Sync>;

#[tokio::test]
async fn raw_contract_types_are_loaded_together_without_field_contents() {
    let editor = Editor::open(
        "lvbatchtypes",
        &["model", "changes"],
        Box::new(|tool, arguments| match tool {
            "batch" => json!({"result":{"refs":{},"results":[],"loaded":arguments["load"].as_array().into_iter().flatten()
                .map(|load| json!({"id":load["target"],"type":"Shape","fields":{}})).collect::<Vec<_>>()}}),
            "version" => json!({"result":{"version":"v1"}}),
            "check" => json!({"result":{"diagnostics":[]}}),
            _ => json!({"result":{}}),
        }),
    );
    editor.kits.remember_described(
        editor.kit.id,
        &json!({"root":"Root","types":{
            "Root":{"fields":{}},"Shape":{"fields":{"name":{"kind":"string"}},"batchOps":{"set.name":{"direct":true}}}
        }}),
    );
    let ops: Vec<_> = (0..200).map(|index| json!({"op":"set","target":format!("shape:{index}"),"field":"name","value":"Uniform"})).collect();
    editor.call("batch", json!({"ops":ops,"save":false})).await.unwrap();
    let reads: Vec<_> = editor.got("batch").into_iter().filter(|args| args["load"].as_array().is_some_and(|load| !load.is_empty())).collect();
    assert_eq!(reads.len(), 1, "one type lookup serves the whole raw batch");
    assert_eq!(reads[0]["load"].as_array().unwrap().len(), 200);
    assert!(reads[0]["load"].as_array().unwrap().iter().all(|load| load["fields"] == json!([])), "contract checks need no field contents");
    editor.close().await;
}

#[tokio::test]
async fn unchanged_direct_batches_need_no_prefix_plan() {
    let editor = Editor::open(
        "lvdirectfresh",
        &["model", "changes"],
        Box::new(|tool, arguments| match tool {
            "version" => json!({"result":{"version":"v1"}}),
            "commands" => json!({"result":{"commands":[],"total":0}}),
            "premise" if arguments["method"] == "identity" => json!({"result":{"unproven":[]}}),
            "inspect" => json!({"result":{"document":{"summary":"two shapes"}}}),
            "batch" => json!({"result":{"refs":{},"results":[],"loaded":arguments["load"].as_array().into_iter().flatten()
            .map(|load| json!({"id":load["target"],"type":"Shape","fields":{"name":"Before"}})).collect::<Vec<_>>()}}),
            "check" => json!({"result":{"diagnostics":[]}}),
            _ => json!({"error":{"code":-32601,"message":"unsupported"}}),
        }),
    );
    editor.kits.remember_described(
        editor.kit.id,
        &json!({"root":"Root","types":{
            "Root":{"fields":{}},"Shape":{"fields":{"name":{"kind":"string"}},"batchOps":{"set.name":{"direct":true}}}
        }}),
    );
    let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
    let ops: Vec<_> = (0..2).map(|index| json!({"op":"set","target":format!("shape:{index}"),"field":"name","value":"After"})).collect();
    editor.call("batch", json!({"basis":basis,"ops":ops,"save":false})).await.unwrap();
    assert!(editor.got("premise").iter().all(|ask| ask["method"] != "plan"));
    editor.close().await;
}

/// A renderer window with `path` open in the editor of `kit`, listing the editor's `capabilities`
/// (Kit UI protocol: `context`, `changes`): it records every `kit/call` it gets and answers it
/// with `answer` (`{result}` or `{error}`).
struct Editor {
    kits: KitManager,
    kit: &'static KitDefinition,
    path: String,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    previews: Arc<AtomicUsize>,
    session: u64,
}

impl Editor {
    fn open(name: &str, capabilities: &[&str], answer: Answer) -> Self {
        Self::open_at(&format!("a.{name}"), name, capabilities, answer)
    }

    /// [`Editor::open`] for the document at the workspace path `path`.
    fn open_at(path: &str, name: &str, capabilities: &[&str], answer: Answer) -> Self {
        let capabilities = json!(capabilities);
        let kit = kit(name);
        let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
        let path = path.to_owned();
        let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let bridge = kits.bridge().clone();
        let (session, mut rx) = bridge.connect();
        let seen = Arc::clone(&calls);
        let previews = Arc::new(AtomicUsize::new(0));
        let preview_count = Arc::clone(&previews);
        let listed = path.clone();
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let Some(id) = message["id"].as_u64() else { continue };
                let params = &message["params"];
                let mut reply = match message["method"].as_str() {
                    Some("kit/documents") => {
                        json!({ "result": { "documents": [{ "path": listed, "kit": kit.id, "dirty": false, "revision": 1, "capabilities": capabilities }] } })
                    }
                    Some("kit/call") => {
                        let tool = params["tool"].as_str().unwrap_or_default().to_owned();
                        seen.lock().unwrap_or_else(|err| panic!("{err}")).push((tool.clone(), params["arguments"].clone()));
                        answer(&tool, &params["arguments"])
                    }
                    Some("kit/preview") => {
                        preview_count.fetch_add(1, Ordering::SeqCst);
                        json!({ "error": { "code": -32000, "message": "no preview" } })
                    }
                    _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
                };
                reply["jsonrpc"] = json!("2.0");
                reply["id"] = json!(id);
                let _ = bridge.receive(session, &reply);
            }
        });
        Self { kits, kit, path, calls, previews, session }
    }

    /// The editor reports a change of the document (`kit.changed`), by `by`.
    fn changed_by(&self, by: &str, revision: u64) {
        let notice = json!({ "jsonrpc": "2.0", "method": "kit.changed", "params": { "path": self.path, "revision": revision, "by": by } });
        self.kits.bridge().receive(self.session, &notice).unwrap_or_else(|err| panic!("{err}"));
    }

    async fn call(&self, action: &str, mut input: Value) -> Result<Value, Value> {
        input["path"] = json!(self.path);
        let tool = format!("{}_{action}", self.kit.agent.prefix);
        // The fixture's kit offers agents no `<prefix>_batch` (`agent.batch` off): its operations run on
        // the environment's path, as kit-env runs them (only the route changed, owner decision P1).
        let answer = if action == "batch" {
            tools::call_as_environment(&self.kits, &tool, &input, tools::CallOptions::default(), tools::process_agent()).await
        } else {
            tools::call(&self.kits, &tool, &input).await
        };
        match answer {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{tool} is not a kit tool"),
        }
    }

    async fn refused(&self, action: &str, input: Value) -> Value {
        match self.call(action, input).await {
            Err(error) => error,
            Ok(answer) => panic!("{action} was expected to fail: {answer}"),
        }
    }

    /// The `kit/call`s of `tool` the editor got, their arguments.
    fn got(&self, tool: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap_or_else(|err| panic!("{err}"))
            .iter()
            .filter(|(called, _)| called == tool)
            .map(|(_, arguments)| arguments.clone())
            .collect()
    }

    async fn close(self) {
        self.kits.shutdown().await;
    }
}

#[tokio::test]
async fn montage_returns_the_editable_layers_without_a_snapshot_or_an_unsolicited_picture() {
    let writes = AtomicUsize::new(1);
    let editor = Editor::open(
        "motion",
        &["changes"],
        Box::new(move |tool, _| match tool {
            "run" => {
                writes.fetch_add(1, Ordering::SeqCst);
                json!({"result":{"saved":false,"document":{"summary":"Three layers","details":"x".repeat(200_000)},
            "completed":[{"command":"video.montage","changed":true,"result":{
                "title":7,"captions":[{"layer":8,"text":"Go","start":1,"end":2}],"end":9}}]}})
            }
            "version" => json!({"result":{"version":writes.load(Ordering::SeqCst).to_string()}}),
            "changes" => {
                json!({"result":{"version":writes.load(Ordering::SeqCst).to_string(),"changes":{"created":[{"id":"layer:8","type":"Layer","fields":{"name":"Caption"}}],
            "changed":[],"moved":[],"deleted":[]}}})
            }
            _ => json!({"result":{}}),
        }),
    );
    let run = json!({"steps":[{"command":"video.montage","params":{"footage":42}}],"save":false});
    let answer = editor.call("run", run.clone()).await.unwrap();
    let receipt = &answer["completed"][0]["result"];
    assert_eq!(receipt["captions"][0], json!({"layer":8,"text":"Go","start":1,"end":2}));
    assert_eq!((&receipt["title"], &receipt["end"]), (&json!(7), &json!(9)));
    assert!(answer["revision"].is_string());
    assert!(answer.get("changes").is_none());
    assert!(answer["document"].get("details").is_none());
    assert!(answer.to_string().len() < 2048);
    assert_eq!(editor.previews.load(Ordering::SeqCst), 0);
    let mut detailed = run;
    detailed["changes"] = json!("all");
    detailed["preview"] = json!(true);
    let answer = editor.call("run", detailed).await.unwrap();
    assert!(answer["changes"]["created"].as_array().is_some_and(|items| items.len() == 1));
    assert_eq!(editor.previews.load(Ordering::SeqCst), 1);
    editor.close().await;
}

/// An answer that is the editor's error `{message, data}`.
fn failing(error: &Value) -> Value {
    json!({ "error": { "code": -32000, "message": error["message"], "data": error["data"] } })
}

// ---- Atomic runs ----

#[tokio::test]
async fn terminal_close_in_an_editor_or_draft_skips_all_post_close_reads() {
    for draft in [false, true] {
        let editor = Editor::open(
            "lvterminal",
            &[],
            Box::new(|tool, _| match tool {
                "run" => json!({"result":{"completed":[{"command":"file.close","result":{"closed":true}}],
                    "saved":true,"document":{"summary":"closed"}}}),
                _ => json!({"result":{}}),
            }),
        );
        let answer = editor.call("run", json!({"draft":draft,"steps":[{"command":"file.close","params":{"force":true}}]})).await.unwrap();
        assert_eq!(answer["closed"], true, "draft={draft}: {answer}");
        assert_eq!(answer["saved"], false, "draft={draft}: {answer}");
        assert_eq!(answer["live"], true, "draft={draft}: {answer}");
        assert!(answer.get("document").is_none(), "draft={draft}: {answer}");
        assert_eq!(editor.previews.load(Ordering::SeqCst), 0, "a closed engine cannot render a preview");
        let calls: Vec<_> = editor.calls.lock().unwrap().iter().map(|(tool, _)| tool.clone()).collect();
        let run = calls.iter().position(|tool| tool == "run").expect("run was sent");
        assert!(calls[run + 1..].is_empty(), "no model, version or receipt reads after close: {calls:?}");
        editor.close().await;
    }
}

/// An editor that holds the draft says its state and version (Kit UI protocol `DraftInfo`), and the
/// tools answer them in the one form the headless drafts have (KHP A12): `draft: { state, version }`
/// of an inspect and a run, the same two members beside the `path` of ready and reopen.
#[tokio::test]
async fn an_editors_draft_is_answered_with_its_state_and_version() {
    let editor = Editor::open(
        "lvterminal",
        &[],
        Box::new(|tool, _| {
            let info = |state: &str| json!({ "state": state, "revision": 4, "version": "d1-AQ==" });
            match tool {
                "run" => {
                    json!({"result":{"completed":[{"command":"text.append","changed":true}],"saved":false,"document":{"summary":"draft","draft":info("open")}}})
                }
                "inspect" => json!({"result":{"document":{"summary":"draft","draft":info("open")}}}),
                "draft_ready" => json!({"result":info("ready")}),
                "draft_reopen" => json!({"result":info("open")}),
                _ => json!({"result":{}}),
            }
        }),
    );
    for (tool, arguments) in [("run", json!({"draft":true,"steps":[{"command":"text.append"}]})), ("inspect", json!({"draft":true}))] {
        let answer = editor.call(tool, arguments).await.unwrap();
        assert_eq!(answer["draft"], json!({ "state": "open", "version": "d1-AQ==" }), "{tool}: {answer}");
        assert!(answer["document"].get("draft").is_none(), "{tool}: {answer}");
    }
    for (tool, state) in [("draft_ready", "ready"), ("draft_reopen", "open")] {
        let answer = editor.call(tool, json!({})).await.unwrap();
        assert_eq!((&answer["state"], &answer["version"]), (&json!(state), &json!("d1-AQ==")), "{tool}: {answer}");
        assert!(answer.get("revision").is_none(), "{tool}: {answer}");
    }
    editor.close().await;
}

#[tokio::test]
async fn atomic_a_failed_run_answers_what_the_editor_rolled_back_as_headless_does() {
    let runs = fixture("live-runs.json");
    for (at, run) in runs["runs"].as_array().into_iter().flatten().enumerate() {
        let name = run["name"].as_str().unwrap_or_default();
        let error = run["editor"].clone();
        let editor = Editor::open(
            &format!("lvatomic{at}"),
            &[],
            Box::new(move |tool, _| if tool == "run" { failing(&error) } else { json!({ "result": {} }) }),
        );
        let refused = editor.refused("run", json!({ "steps": run["steps"], "save": false })).await;
        let expected = &run["tool"];
        assert_eq!(refused["error"]["code"], expected["code"], "{name}: {refused}");
        assert_eq!(refused["error"]["index"], expected["index"], "{name}: {refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(run["editor"]["message"].as_str().unwrap_or_default()), "{name}: the editor's account is passed on: {message}");
        let mut output = refused.clone();
        output.as_object_mut().map(|fields| fields.remove("error"));
        assert_eq!(output, expected["output"], "{name}");
        // The steps reach the editor as given, an undo in the agent's undo scope, which the SDK sets.
        let sent = if run["editorSteps"].is_null() { &run["steps"] } else { &run["editorSteps"] };
        assert_eq!(editor.got("run"), [json!({ "steps": sent, "save": false })], "{name}: the steps went to the editor as given");
        editor.close().await;
    }
}

/// The steps ran in the editor and its save failed: the file may hold them, so whether it was saved
/// is not known, no step is named as the one that failed, and the call is not to be repeated.
#[tokio::test]
async fn atomic_a_save_that_failed_in_the_editor_is_not_called_unsaved() {
    let steps = json!([{ "command": "layer.new", "changed": true }, { "command": "image.crop", "changed": true }]);
    let error = json!({ "message": "the steps ran, but the document could not be saved", "data": { "completed": steps, "savedUnknown": true } });
    let editor = Editor::open("lvsave", &[], Box::new(move |tool, _| if tool == "run" { failing(&error) } else { json!({ "result": {} }) }));
    let refused = editor.refused("run", json!({ "steps": [{ "command": "layer.new" }, { "command": "image.crop" }] })).await;
    assert_eq!(refused["saved"], Value::Null, "{refused}");
    assert_eq!(refused["savedUnknown"], true, "{refused}");
    assert_eq!(refused["completed"].as_array().map(Vec::len), Some(2), "{refused}");
    assert!(refused.get("rolledBack").is_none(), "{refused}");
    assert!(refused["error"].get("index").is_none() && refused["error"].get("retryable").is_none(), "{refused}");
    editor.close().await;
}

#[tokio::test]
async fn atomic_an_editor_that_does_not_say_what_it_rolled_back_is_said_loudly() {
    // An editor before C3b answers a failing step with no `completed` or `rolledBack`.
    let editor = Editor::open(
        "lvolder",
        &[],
        Box::new(|tool, _| {
            if tool == "run" {
                json!({ "error": { "code": -32000, "message": "step 1 (`image.crop`) failed: broken" } })
            } else {
                json!({ "result": {} })
            }
        }),
    );
    let refused = editor.refused("run", json!({ "steps": [{ "command": "layer.new" }, { "command": "image.crop" }] })).await;
    assert_eq!(refused["error"]["code"], "command-failed", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("did not say whether the step(s) before it"), "{message}");
    assert!(refused.get("completed").is_none() && refused.get("rolledBack").is_none(), "nothing is claimed: {refused}");
    editor.close().await;
}

#[tokio::test]
async fn atomic_a_step_refused_for_another_session_s_lease_keeps_the_steps_before_it_and_says_so() {
    // The Kit UI protocol (section 7b): a lease refusal runs nothing, and the steps before it stay.
    let editor = Editor::open(
        "lvheld",
        &[],
        Box::new(|tool, _| {
            if tool == "run" {
                json!({ "error": { "code": -32000, "message": "step 1 (`image.crop`) is not allowed: Alice holds the lease on `*`", "data": { "reason": "held", "command": "image.crop", "step": 1, "scope": "*" } } })
            } else {
                json!({ "result": {} })
            }
        }),
    );
    let refused = editor.refused("run", json!({ "steps": [{ "command": "layer.new" }, { "command": "image.crop" }] })).await;
    assert_eq!(refused["error"]["index"], 1, "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("Alice holds the lease") && message.contains("the 1 step(s) before it stay"), "{message}");
    editor.close().await;
}

// ---- Call context ----

/// An editor that lists `context` and the fixture's commands, and runs every run.
fn context_editor(name: &str, commands: Value) -> Editor {
    Editor::open(
        name,
        &["context"],
        Box::new(move |tool, arguments| match tool {
            "commands" => json!({ "result": { "commands": commands, "total": 3 } }),
            "run" => {
                let completed: Vec<Value> = arguments["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| json!({ "command": step["command"], "changed": true, "result": null }))
                    .collect();
                json!({ "result": { "completed": completed, "saved": false, "document": { "summary": "2 slides" } } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    )
}

#[tokio::test]
async fn context_each_step_reaches_the_editor_with_the_context_the_headless_path_would_set() {
    let fixture = fixture("live-context.json");
    for (at, run) in fixture["runs"].as_array().into_iter().flatten().enumerate() {
        let name = run["name"].as_str().unwrap_or_default();
        let editor = context_editor(&format!("lvctx{at}"), fixture["commands"].clone());
        let mut input = run["input"].clone();
        input["save"] = json!(false);
        let answer = editor.call("run", input).await.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(answer["live"], true, "{name}: {answer}");
        assert_eq!(editor.got("run"), [json!({ "steps": run["editorSteps"], "save": false })], "{name}");
        editor.close().await;
    }
}

#[tokio::test]
async fn context_a_plan_the_headless_path_refuses_is_refused_the_same_way_and_reaches_nothing() {
    let fixture = fixture("live-context.json");
    for (at, case) in fixture["refused"].as_array().into_iter().flatten().enumerate() {
        let name = case["name"].as_str().unwrap_or_default();
        let editor = context_editor(&format!("lvctxno{at}"), fixture["commands"].clone());
        let refused = editor.refused("run", case["input"].clone()).await;
        assert_eq!(refused["error"]["code"], case["code"], "{name}: {refused}");
        assert_eq!(refused["error"]["index"], case["index"], "{name}: {refused}");
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(case["says"].as_str().unwrap_or_default()), "{name}: {message}");
        assert!(editor.got("run").is_empty(), "{name}: nothing reached the editor");
        editor.close().await;
    }
}

#[tokio::test]
async fn context_a_run_on_the_agent_s_draft_in_the_editor_still_refuses_a_context() {
    // The draft is a second engine in the editor; its runs take no call context yet.
    let editor = context_editor("lvctxdraft", json!([]));
    let refused = editor.refused("run", json!({ "target": { "slide": 1 }, "steps": [{ "command": "text.append" }], "draft": true })).await;
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
    editor.close().await;
}

// ---- Step names ----

/// An editor listing `capabilities` whose run answers `completed` as the editor's `ai/run` names it.
fn naming_editor(name: &str, capabilities: &[&str]) -> Editor {
    Editor::open(
        name,
        capabilities,
        Box::new(|tool, arguments| match tool {
            "run" => {
                let completed: Vec<Value> = arguments["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| {
                        let mut entry = json!({ "command": step["command"], "changed": true, "result": { "id": "shape:4" } });
                        if let Some(name) = step.get("as") {
                            entry["as"] = name.clone();
                            entry["id"] = json!("shape:4");
                        }
                        entry
                    })
                    .collect();
                json!({ "result": { "completed": completed, "saved": false, "document": { "summary": "1 shape" } } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    )
}

/// An editor that lists `step-names` binds a step's `as` and a later step's `$name` itself (SDK
/// round 7): the steps reach it as the agent wrote them, and the answer keeps each named step's
/// `as` and `id`. One that does not list it refuses the run, and nothing reaches it.
#[tokio::test]
async fn names_an_editor_that_names_steps_gets_them_and_answers_the_names() {
    let steps = json!([
        { "command": "shape.add", "params": { "kind": "rect" }, "as": "card" },
        { "command": "shape.text", "params": { "id": "$card", "text": "Hi" } }
    ]);
    let editor = naming_editor("lvnames", &["step-names"]);
    let answer = editor.call("run", json!({ "steps": steps, "save": false })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(editor.got("run"), [json!({ "steps": steps, "save": false })]);
    assert_eq!(answer["completed"][0]["as"], "card", "{answer}");
    assert_eq!(answer["completed"][0]["id"], "shape:4", "{answer}");
    assert!(answer["completed"][1].get("as").is_none(), "{answer}");
    // A `$name` only a later step defines is refused as on the headless path, before the editor sees it.
    let later = json!([{ "command": "shape.text", "params": { "id": "$card" } }, { "command": "shape.add", "as": "card" }]);
    let refused = editor.refused("run", json!({ "steps": later, "save": false })).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    assert_eq!(editor.got("run").len(), 1);
    editor.close().await;

    let old = naming_editor("lvnonames", &[]);
    let refused = old.refused("run", json!({ "steps": steps, "save": false })).await;
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap_or_default().contains("the editor runs all steps at once"), "{refused}");
    assert!(old.got("run").is_empty());
    old.close().await;
}

/// A name's refusal never hides an earlier step's own (C7): step 0's `params` that are not an
/// object come before step 1's `as` that is not a name. An editor that takes no call context gets
/// the steps as given, so `params` that are not an object (`null` included, S3) are refused before
/// anything reaches it, as on every other path.
#[tokio::test]
async fn names_and_params_are_refused_at_the_earliest_step_before_the_editor_sees_them() {
    let editor = naming_editor("lvearliest", &["step-names"]);
    let refused = editor
        .refused("run", json!({ "steps": [{ "command": "shape.add", "params": 5 }, { "command": "shape.add", "as": "1bad" }], "save": false }))
        .await;
    assert_eq!((refused["error"]["code"].clone(), refused["error"]["index"].clone()), (json!("invalid-params"), json!(0)), "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap_or_default().contains("`params` is 5"), "{refused}");
    for params in [Value::Null, json!([])] {
        let refused = editor
            .refused("run", json!({ "steps": [{ "command": "shape.add" }, { "command": "edit.undo", "params": params }], "save": false }))
            .await;
        assert_eq!((refused["error"]["code"].clone(), refused["error"]["index"].clone()), (json!("invalid-params"), json!(1)), "{refused}");
    }
    assert!(editor.got("run").is_empty(), "nothing reached the editor");
    editor.close().await;
}

/// With `context`, the planned steps reach the editor with their names too.
#[tokio::test]
async fn names_reach_an_editor_that_takes_a_call_context() {
    let editor = naming_editor("lvnamesctx", &["step-names", "context"]);
    let steps = json!([
        { "command": "shape.add", "params": { "kind": "rect" }, "as": "card" },
        { "command": "shape.text", "params": { "id": "$card", "text": "Hi" } }
    ]);
    editor.call("run", json!({ "steps": steps, "save": false })).await.unwrap_or_else(|error| panic!("{error}"));
    let sent = editor.got("run");
    assert_eq!(sent[0]["steps"][0]["as"], "card", "{sent:?}");
    assert_eq!(sent[0]["steps"][1]["params"]["id"], "$card", "{sent:?}");
    editor.close().await;
}

// ---- Receipts ----

/// An editor that lists `changes`: its KDM state is at `v<n>` after `n - 1` writes; `changes`
/// answers `found` (the fixture's change set, or no change set and why); `check` answers the
/// fixture's checks in turn.
fn receipts_editor(name: &str, found: Value) -> Editor {
    let receipts = fixture("live-receipts.json");
    let writes = Arc::new(AtomicUsize::new(1));
    let checks = Arc::new(AtomicUsize::new(0));
    Editor::open(
        name,
        &["changes"],
        Box::new(move |tool, arguments| match tool {
            "version" => json!({ "result": { "version": format!("v{}", writes.load(Ordering::SeqCst)) } }),
            "changes" => {
                let mut answer = found.clone();
                answer["version"] = json!(format!("v{}", writes.load(Ordering::SeqCst)));
                json!({ "result": answer })
            }
            "check" => {
                let at = checks.fetch_add(1, Ordering::SeqCst).min(1);
                json!({ "result": { "diagnostics": receipts["checks"][at] } })
            }
            "run" => {
                writes.fetch_add(1, Ordering::SeqCst);
                let completed: Vec<Value> = arguments["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| json!({ "command": step["command"], "changed": true, "result": null }))
                    .collect();
                json!({ "result": { "completed": completed, "saved": false, "document": { "summary": "1 page" } } })
            }
            "batch" => {
                writes.fetch_add(1, Ordering::SeqCst);
                json!({ "result": { "refs": {}, "results": [null], "loaded": [], "saved": false } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    )
}

/// The bridge tools the editor got, in order.
fn tools_called(editor: &Editor) -> Vec<String> {
    editor.calls.lock().unwrap_or_else(|err| panic!("{err}")).iter().map(|(tool, _)| tool.clone()).collect()
}

#[tokio::test]
async fn receipts_a_run_and_a_batch_in_the_editor_answer_what_they_changed_as_headless() {
    let receipts = fixture("live-receipts.json");
    for (at, (action, input)) in [
        ("run", json!({ "steps": [{ "command": "page.rename", "params": { "title": "Two" } }], "save": false })),
        ("batch", json!({ "ops": [{ "op": "set", "target": "page", "field": "title", "value": "Two" }], "save": false })),
    ]
    .into_iter()
    .enumerate()
    {
        let editor = receipts_editor(&format!("lvrc{at}"), json!({ "changes": receipts["changes"] }));
        let answer = editor.call(action, input).await.unwrap_or_else(|error| panic!("{action}: {error}"));
        assert_eq!(answer["changes"], receipts["changes"], "{action}: {answer}");
        assert!(answer.get("changesUnavailable").is_none(), "{action}: {answer}");
        assert_eq!(answer["diagnostics"], receipts["diagnostics"], "{action}: {answer}");
        let called = tools_called(&editor);
        let write = called.iter().position(|tool| tool == action).unwrap_or_else(|| panic!("{action} reached the editor"));
        assert_eq!(called[..write], ["version", "check"], "{action}: the version and the diagnostics before the write: {called:?}");
        assert_eq!(called[write + 1..], ["changes", "check"], "{action}: the change set and the diagnostics after it: {called:?}");
        assert_eq!(editor.got("changes"), [json!({ "since": "v1" })], "{action}: since the version before the write");
        editor.close().await;
    }
}

#[tokio::test]
async fn receipts_an_editor_that_cannot_say_answers_why_never_an_empty_change_set() {
    let editor = receipts_editor("lvrcno", json!({ "changes": null, "unavailable": "the version is not in this KDM state's history" }));
    let answer =
        editor.call("run", json!({ "steps": [{ "command": "page.rename" }], "save": false })).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(answer["changes"].is_null(), "{answer}");
    assert!(answer["changesUnavailable"].as_str().is_some_and(|why| why.contains("replaced while the call ran")), "{answer}");
    editor.close().await;
}

#[tokio::test]
async fn receipts_a_call_that_asks_for_neither_reads_no_diagnostics_and_answers_no_change_set() {
    let receipts = fixture("live-receipts.json");
    let editor = receipts_editor("lvrcoff", json!({ "changes": receipts["changes"] }));
    let answer = editor
        .call("run", json!({ "steps": [{ "command": "page.rename" }], "save": false, "changes": "none", "check": false }))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(answer.get("changes").is_none() && answer.get("diagnostics").is_none(), "{answer}");
    assert!(!tools_called(&editor).contains(&"check".to_owned()), "no check was asked for");
    editor.close().await;
}

// ---- The revision chain and the premise guard ----

#[tokio::test]
async fn live_plan_state_implicit_live_state_reads_refuse_unknown_without_a_state_history() {
    let editor = Editor::open(
        "lvstateunknown",
        &["changes", "context"],
        Box::new(|tool, _| match tool {
            "version" => json!({"result":{"version":"v1"}}),
            "inspect" => json!({"result":{"document":{"summary":"one shape"}}}),
            "commands" => {
                json!({"result":{"commands":[{"id":"shape.mode","title":"Mode-dependent edit","enabled":true,"mutates":true,"schema":{"type":"object","x-khp-reads":["mode"],"properties":{}}}],"total":1}})
            }
            "run" => json!({"result":{"completed":[{"command":"shape.mode"}],"document":{"summary":"changed"}}}),
            "check" => json!({"result":{"diagnostics":[]}}),
            _ => json!({"result":{}}),
        }),
    );
    let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
    let refused = editor.refused("run", json!({"basis":basis,"steps":[{"command":"shape.mode"}],"save":false})).await;
    assert!(refused["conflicts"].as_array().unwrap().iter().any(|c| c["reason"] == "unknown"), "{refused}");
    let message = refused["error"]["message"].as_str().unwrap();
    for detail in ["step 0 `shape.mode`", "reads `mode`", "split", "without a basis"] {
        assert!(message.contains(detail), "{message}");
    }
    assert!(editor.got("run").is_empty());
    editor.close().await;
}

#[tokio::test]
async fn live_plan_state_refusal_names_the_failed_prefix_and_the_next_step() {
    let calls: Value = serde_json::from_str(include_str!("fixtures/live-plan-state.json")).unwrap();
    let editor = Editor::open(
        "lvplanprefix",
        &["changes", "premises"],
        Box::new(|tool, arguments| match tool {
            "version" => json!({"result":{"version":"v1"}}),
            "inspect" => json!({"result":{"document":{"summary":"one slide"}}}),
            "commands" => json!({"result":{"commands":[],"total":0}}),
            "premise" if arguments["method"] == "plan" => match arguments["params"]["action"].as_str() {
                Some("begin") => json!({"result":{"token":"scratch","changes":{}}}),
                Some("advance") => json!({"error":{"code":-32000,"message":"none of the shapes [260] is on slide 1"}}),
                _ => json!({"result":null}),
            },
            _ => json!({"result":{}}),
        }),
    );
    let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
    let error = editor.refused("run", json!({"steps": calls["8"], "basis": basis})).await;
    let message = error["error"]["message"].as_str().unwrap();
    for detail in ["step 1 `format.fontSize`", "step 2 `format.color`", "shapes [260]", "split", "ids returned"] {
        assert!(message.contains(detail), "{message}");
    }
    assert!(editor.got("run").is_empty());
    editor.close().await;
}

/// The document in a scripted editor with a KDM state: shapes `shape:1`, `shape:2`, `shape:3` in
/// the page's list, a version `v<n>` that moves with each change, and each change's change set.
#[derive(Default)]
struct Sim {
    shapes: Vec<String>,
    /// The change set of each change, the first moving `v1` to `v2`.
    log: Vec<Value>,
    /// What the person changes while a write is checked: when the diagnostics before it are read.
    while_checked: Option<Value>,
    /// Whether the editor then does not answer the next request for its version.
    silent: bool,
}

impl Sim {
    fn version(&self) -> String {
        format!("v{}", self.log.len() + 1)
    }

    /// The change sets since `since`, their lists joined.
    fn since(&self, since: &str) -> Value {
        let from = since.trim_start_matches('v').parse::<usize>().unwrap_or(1).saturating_sub(1);
        let mut joined = json!({ "created": [], "changed": [], "moved": [], "deleted": [] });
        for change in self.log.iter().skip(from) {
            for list in ["created", "changed", "moved", "deleted"] {
                if let (Some(into), Some(items)) = (joined[list].as_array_mut(), change[list].as_array()) {
                    into.extend(items.iter().cloned());
                }
            }
        }
        joined
    }

    fn change(&mut self, change: Value) {
        self.log.push(change);
    }
}

fn changed(id: &str, field: &str, before: &str, after: &str) -> Value {
    json!({ "created": [], "changed": [{ "id": id, "type": "Shape", "fields": [field], "edits": [{ "field": field, "before": before, "after": after }] }], "moved": [], "deleted": [] })
}

/// An editor that lists `changes` over `sim`: an agent's `shape.text` run is a change of its own.
fn journaled_editor(name: &str, sim: Arc<Mutex<Sim>>) -> Editor {
    sim.lock().unwrap_or_else(|err| panic!("{err}")).shapes = vec!["shape:1".into(), "shape:2".into(), "shape:3".into()];
    let commands = json!([{ "id": "shape.text", "title": "Set text", "description": null, "enabled": true, "mutates": true, "schema": { "type": "object", "properties": { "id": { "type": "string", "x-khp-role": "targets" }, "text": { "type": "string" } } } }]);
    Editor::open(
        name,
        &["changes", "premises"],
        Box::new(move |tool, arguments| {
            let mut sim = sim.lock().unwrap_or_else(|err| panic!("{err}"));
            match tool {
                "premise" if arguments["method"] == "under" => json!({"result":null}),
                "premise" if arguments["method"] == "identity" => json!({"result":{"unproven":[]}}),
                "version" if sim.while_checked.is_none() && std::mem::take(&mut sim.silent) => {
                    json!({ "error": { "code": -32000, "message": "the editor is busy" } })
                }
                "version" => json!({ "result": { "version": sim.version() } }),
                "changes" => json!({ "result": { "changes": sim.since(arguments["since"].as_str().unwrap_or_default()), "version": sim.version() } }),
                "check" => {
                    if let Some(change) = sim.while_checked.take() {
                        sim.change(change);
                    }
                    json!({ "result": { "diagnostics": [] } })
                }
                "commands" => json!({ "result": { "commands": commands, "total": 1 } }),
                "inspect" => json!({ "result": { "document": { "summary": "3 shapes" } } }),
                "batch" => {
                    let loaded: Vec<Value> = arguments["load"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|load| json!({ "id": load["target"], "type": "Page", "fields": { "shapes": sim.shapes } }))
                        .collect();
                    json!({ "result": { "refs": {}, "results": [], "loaded": loaded, "saved": false } })
                }
                "run" => {
                    let mut completed = Vec::new();
                    for step in arguments["steps"].as_array().into_iter().flatten() {
                        let id = step["params"]["id"].as_str().unwrap_or_default();
                        let text = step["params"]["text"].as_str().unwrap_or_default();
                        sim.change(changed(id, "text", "", text));
                        completed.push(json!({ "command": step["command"], "changed": true, "result": null }));
                    }
                    json!({ "result": { "completed": completed, "saved": false, "document": { "summary": "3 shapes" } } })
                }
                _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
            }
        }),
    )
}

fn set_text(id: &str, text: &str) -> Value {
    json!({ "command": "shape.text", "params": { "id": id, "text": text } })
}

#[tokio::test]
async fn editor_uses_the_kits_narrowed_call_premises() {
    let mut failures = Vec::new();
    for relevant in [false, true] {
        let sim = Arc::new(Mutex::new(Sim::default()));
        let state = Arc::clone(&sim);
        let editor = Editor::open(
            &format!("lvpremise{}", u8::from(relevant)),
            &["changes", "premises"],
            Box::new(move |tool, arguments| {
                let mut sim = state.lock().unwrap();
                match tool {
                    "version" => json!({"result":{"version":sim.version()}}),
                    "changes" => json!({"result":{"changes":sim.since(arguments["since"].as_str().unwrap()),"version":sim.version()}}),
                    "inspect" => json!({"result":{"document":{"summary":"One shape"}}}),
                    "check" => json!({"result":{"diagnostics":[]}}),
                    "commands" => json!({"result":{"commands":[{"id":"shape.text","title":"Set text","enabled":true,"mutates":true,
                        "schema":{"type":"object","properties":{"id":{"type":"string","x-khp-role":"targets"},"text":{"type":"string"}}}}],"total":1}}),
                    "premise" if arguments["method"] == "under" => {
                        json!({"result":{"objects":[],"premises":[{"id":"shape:1","fields":["sourceFact"],"positions":[]}]}})
                    }
                    "premise" if arguments["method"] == "inputs" => json!({"result":{"inputs":[]}}),
                    "premise" if arguments["method"] == "identity" => json!({"result":{"unproven":[]}}),
                    "batch" => json!({"result":{"refs":{},"results":[],"loaded":arguments["load"].as_array().into_iter().flatten()
                        .map(|load|json!({"id":load["target"],"type":"Shape","fields":{"text":"One","sourceFact":"stable"}})).collect::<Vec<_>>()}}),
                    "run" => {
                        sim.change(changed("shape:1", "text", "One", "Agent"));
                        json!({"result":{"completed":[{"command":"shape.text","changed":true}],"saved":false}})
                    }
                    _ => json!({"error":{"code":-32000,"message":"unexpected call"}}),
                }
            }),
        );
        editor.kits.remember_described(
            editor.kit.id,
            &json!({"root":"Page","types":{
                "Page":{"fields":{"shapes":{"kind":"list","of":"Shape"}}},
                "Shape":{"fields":{"text":{"kind":"text"},"sourceFact":{"kind":"string"}}}
            }}),
        );
        let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
        sim.lock().unwrap().change(changed("shape:1", if relevant { "sourceFact" } else { "text" }, "stable", "Other"));
        editor.changed_by("person", 2);
        let result = editor.call("run", json!({"basis":basis,"steps":[set_text("shape:1","Agent")],"save":false})).await;
        match (relevant, &result) {
            (false, Ok(_)) => assert_eq!(editor.got("run").len(), 1),
            (true, Err(error)) if error["conflicts"].as_array().is_some_and(|items| items.iter().any(|item| item["reason"] == "changed")) => {
                assert!(editor.got("run").is_empty());
            }
            _ => failures.push(format!("relevant={relevant}: {result:?}")),
        }
        if editor.got("premise").is_empty() {
            failures.push(format!("relevant={relevant}: the guard never asked the editor's kit"));
        }
        editor.close().await;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn unavailable_editor_premises_refuse_before_the_write() {
    for answer in [json!({"error":{"code":-32601,"message":"unsupported"}}), json!({"result":{"unexpected":true}})] {
        let sim = Arc::new(Mutex::new(Sim::default()));
        let state = Arc::clone(&sim);
        let editor = Editor::open(
            "lvunavailablepremise",
            &["changes"],
            Box::new(move |tool, arguments| {
                let sim = state.lock().unwrap();
                match tool {
                    "version" => json!({"result":{"version":sim.version()}}),
                    "changes" => json!({"result":{"changes":sim.since(arguments["since"].as_str().unwrap()),"version":sim.version()}}),
                    "inspect" => json!({"result":{"document":{"summary":"One shape"}}}),
                    "commands" => json!({"result":{"commands":[{"id":"shape.text","title":"Set text","enabled":true,"mutates":true,
                    "schema":{"type":"object","properties":{"id":{"type":"string","x-khp-role":"targets"},"text":{"type":"string"}}}}],"total":1}}),
                    "premise" => answer.clone(),
                    "run" => panic!("an unavailable premise must refuse before run"),
                    _ => json!({"error":{"code":-32601,"message":"unsupported"}}),
                }
            }),
        );
        let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
        sim.lock().unwrap().change(changed("shape:2", "text", "Two", "Other"));
        editor.changed_by("person", 2);
        let refused = editor.refused("run", json!({"basis":basis,"steps":[set_text("shape:1","Agent")],"save":false})).await;
        assert_eq!(refused["error"]["code"], "conflict", "{refused}");
        assert_eq!(refused["conflicts"][0]["reason"], "unknown", "{refused}");
        assert!(editor.got("run").is_empty());
        editor.close().await;
    }
}

#[tokio::test]
async fn editor_on_demand_facts_fail_closed_and_stored_facts_preserve_independence() {
    for on_demand in [false, true] {
        for relevant in [false, true] {
            let sim = Arc::new(Mutex::new(Sim::default()));
            let state = Arc::clone(&sim);
            let editor = Editor::open(
                &format!("lvfacts{}{}", u8::from(on_demand), u8::from(relevant)),
                &["changes", "premises"],
                Box::new(move |tool, arguments| {
                    let mut sim = state.lock().unwrap();
                    match tool {
                        "premise" if arguments["method"] == "under" => json!({"result":null}),
                        "premise" if arguments["method"] == "identity" => json!({"result":{"unproven":[]}}),
                        "version" => json!({"result":{"version":sim.version()}}),
                        "changes" => json!({"result":{"changes":sim.since(arguments["since"].as_str().unwrap()),"version":sim.version()}}),
                        "inspect" => json!({"result":{"document":{"summary":"Two shapes"}}}),
                        "check" => json!({"result":{"diagnostics":[]}}),
                        "commands" => json!({"result":{"commands":[{"id":"shape.text","title":"Set text","enabled":true,"mutates":true,
                            "schema":{"type":"object","properties":{"id":{"type":"string","x-khp-role":"targets"},"text":{"type":"string"}}}}],"total":1}}),
                        "batch" if arguments["objects"] == true => {
                            json!({"result":{"objects":[{"id":"shape:1","type":"Shape"},{"id":"shape:2","type":"Shape"}]}})
                        }
                        "batch" => json!({"result":{"refs":{},"results":[],"loaded":arguments["load"].as_array().into_iter().flatten()
                            .map(|load|json!({"id":load["target"],"type":"Shape","fields":{"text":"One","sourceFact":"stable"}})).collect::<Vec<_>>()}}),
                        "run" => {
                            sim.change(changed("shape:1", "text", "One", "Agent"));
                            json!({"result":{"completed":[{"command":"shape.text","changed":true}],"saved":false}})
                        }
                        _ => json!({"error":{"code":-32000,"message":"unexpected call"}}),
                    }
                }),
            );
            let mut described = json!({"root":"Page","types":{
                "Page":{"fields":{"shapes":{"kind":"list","of":"Shape"}}},
                "Shape":{"fields":{"text":{"kind":"text"},"sourceFact":{"kind":"string","readOnly":true,"sample":false}}}
            }});
            if on_demand {
                described["types"]["Shape"]["derived"] = json!({"sources":{"premiseOnly":true,"onDemand":true}});
            }
            editor.kits.remember_described(editor.kit.id, &described);
            let basis = editor.call("inspect", json!({})).await.unwrap()["revision"].clone();
            // A kit materializes sourceFact on the holder only when its inputs change.
            let change = if relevant { changed("shape:1", "sourceFact", "stable", "changed") } else { changed("shape:2", "text", "Two", "Other") };
            sim.lock().unwrap().change(change);
            editor.changed_by("person", 2);
            let result = editor.call("run", json!({"basis":basis,"steps":[set_text("shape:1","Agent")],"save":false})).await;
            if on_demand || relevant {
                let refused = result.expect_err("held facts must not be silently ignored");
                let reason = if on_demand { "unknown" } else { "changed" };
                assert!(
                    refused["conflicts"].as_array().unwrap().iter().any(|conflict| conflict["id"] == "shape:1" && conflict["reason"] == reason),
                    "{refused}"
                );
                assert!(editor.got("run").is_empty());
            } else {
                result.unwrap_or_else(|error| panic!("an unrelated edit must apply with a stored holder fact: {error}"));
                assert_eq!(editor.got("run").len(), 1);
            }
            editor.close().await;
        }
    }
}

#[tokio::test]
async fn guard_the_person_s_edit_of_another_object_is_named_in_others_and_the_write_applies() {
    let sim = Arc::new(Mutex::new(Sim::default()));
    let editor = journaled_editor("lvgdother", Arc::clone(&sim));
    let basis = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"))["revision"].clone();
    assert!(basis.is_string(), "an answer in the editor names its revision: {basis}");
    // The person retitles shape:2 in the editor.
    sim.lock().unwrap_or_else(|err| panic!("{err}")).change(changed("shape:2", "text", "Two", "Mine"));
    editor.changed_by("person", 2);
    let ran = editor
        .call("run", json!({ "basis": basis, "steps": [set_text("shape:1", "Agent")], "save": false }))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(ran["others"]["by"], json!(["person"]), "{ran}");
    assert_eq!(ran["others"]["changed"][0]["id"], "shape:2", "{ran}");
    assert_eq!(ran["changes"]["changed"][0]["id"], "shape:1", "the receipt is the agent's write alone: {ran}");
    assert!(ran["revision"].is_string() && ran["revision"] != basis, "{ran}");
    assert_eq!(editor.got("run").len(), 1, "the write applied");
    // The agent's own write is not someone else's: from its revision, nothing happened since.
    let next = editor.call("inspect", json!({ "basis": ran["revision"] })).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(next.get("others").is_none(), "{next}");
    assert_eq!(next["revision"], ran["revision"], "{next}");
    editor.close().await;
}

#[tokio::test]
async fn guard_the_person_deleting_the_write_s_target_refuses_it_as_a_conflict() {
    let sim = Arc::new(Mutex::new(Sim::default()));
    let editor = journaled_editor("lvgddel", Arc::clone(&sim));
    let basis = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"))["revision"].clone();
    {
        let mut sim = sim.lock().unwrap_or_else(|err| panic!("{err}"));
        sim.shapes.retain(|id| id != "shape:1");
        sim.change(json!({ "created": [], "changed": [], "moved": [], "deleted": [{ "id": "shape:1", "type": "Shape", "fields": [], "at": { "parent": "page", "field": "shapes", "index": 0 } }] }));
    }
    editor.changed_by("person", 2);
    let refused = editor.refused("run", json!({ "basis": basis, "steps": [set_text("shape:1", "Agent")], "save": false })).await;
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert_eq!(refused["conflicts"], json!([{ "id": "shape:1", "reason": "deleted" }]), "{refused}");
    assert_eq!(refused["others"]["by"], json!(["person"]), "{refused}");
    assert!(editor.got("run").is_empty(), "nothing was run");
    editor.close().await;
}

#[tokio::test]
async fn guard_the_person_moving_the_write_s_target_refuses_it_and_says_where_it_is_now() {
    let sim = Arc::new(Mutex::new(Sim::default()));
    let editor = journaled_editor("lvgdmove", Arc::clone(&sim));
    let basis = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"))["revision"].clone();
    {
        let mut sim = sim.lock().unwrap_or_else(|err| panic!("{err}"));
        sim.shapes = vec!["shape:2".into(), "shape:3".into(), "shape:1".into()];
        sim.change(json!({ "created": [], "changed": [], "moved": [{ "id": "shape:1", "type": "Shape", "from": { "parent": "page", "field": "shapes", "index": 0 }, "to": { "parent": "page", "field": "shapes", "index": 2 } }], "deleted": [] }));
    }
    let refused = editor.refused("run", json!({ "basis": basis, "steps": [set_text("shape:1", "Agent")], "save": false })).await;
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert_eq!(refused["conflicts"][0]["id"], "shape:1", "{refused}");
    assert_eq!(refused["conflicts"][0]["reason"], "relocated", "{refused}");
    assert_eq!(refused["conflicts"][0]["now"], json!({ "parent": "page", "field": "shapes", "index": 2 }), "{refused}");
    // No `kit.changed` said whose change it was: it is someone else's, `other`.
    assert_eq!(refused["others"]["by"], json!(["other"]), "{refused}");
    assert!(editor.got("run").is_empty(), "nothing was run");
    editor.close().await;
}

/// regressions/issue-changed-while-checked: the person edits the write's target after its `basis` was
/// checked and before it is sent. It is checked again; it overwrote the person's words.
#[tokio::test]
async fn guard_what_the_person_changes_while_a_write_is_checked_is_checked_too() {
    let sim = Arc::new(Mutex::new(Sim::default()));
    let editor = journaled_editor("lvgdwhile", Arc::clone(&sim));
    let run = |basis: &Value, id: &str| json!({ "basis": basis, "steps": [set_text(id, "Agent")], "save": false });
    let person = |id: &str| sim.lock().unwrap_or_else(|err| panic!("{err}")).while_checked = Some(changed(id, "text", "One", "Person"));
    let basis = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"))["revision"].clone();
    person("shape:1");
    let refused = editor.refused("run", run(&basis, "shape:1")).await;
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert_eq!(refused["conflicts"][0]["id"], "shape:1", "{refused}");
    assert!(editor.got("run").is_empty(), "nothing was run");
    // An edit of something else is told, and the write runs.
    person("shape:2");
    let answer = editor.call("run", run(&refused["revision"], "shape:1")).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(answer["others"].is_object(), "{answer}");
    assert_eq!(editor.got("run").len(), 1);
    editor.close().await;
}

/// The editor does not say at which version its document is just before the write is sent, though it did
/// when the write was checked: that is no document nobody changed, and the write is checked again.
#[tokio::test]
async fn guard_what_the_person_changes_while_an_editor_does_not_answer_is_checked_too() {
    let sim = Arc::new(Mutex::new(Sim::default()));
    let editor = journaled_editor("lvgdsilent", Arc::clone(&sim));
    let basis = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"))["revision"].clone();
    {
        let mut sim = sim.lock().unwrap_or_else(|err| panic!("{err}"));
        sim.while_checked = Some(changed("shape:1", "text", "One", "Person"));
        sim.silent = true;
    }
    let run = json!({ "basis": basis, "steps": [set_text("shape:1", "Agent")], "save": false });
    let refused = editor.refused("run", run).await;
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert!(!sim.lock().unwrap_or_else(|err| panic!("{err}")).silent, "the editor was asked for its version");
    assert!(editor.got("run").is_empty(), "nothing was run");
    editor.close().await;
}

#[tokio::test]
async fn guard_an_editor_that_cannot_say_what_changed_keeps_saying_the_guard_is_unavailable() {
    // Without a change history the basis cannot be checked: the write runs unchecked and says so,
    // as the editor's reads do.
    let editor = Editor::open(
        "lvgdnone",
        &[],
        Box::new(|tool, _| match tool {
            "run" => {
                json!({ "result": { "completed": [{ "command": "shape.text", "changed": true, "result": null }], "saved": false, "document": { "summary": "x" } } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    );
    let answer = editor
        .call("run", json!({ "basis": "x1", "steps": [set_text("shape:1", "A")], "save": false }))
        .await
        .unwrap_or_else(|error| panic!("an unchecked write runs: {error}"));
    assert!(answer["guardUnavailable"].as_str().is_some_and(|why| why.contains("not checked")), "{answer}");
    assert!(answer.get("conflicts").is_none(), "{answer}");
    assert_eq!(editor.got("run").len(), 1, "the write ran");
    editor.close().await;
}

// ---- Preview by explicit view ----

/// An editor whose kit renders views with `file.render`, which takes `target.time` and
/// `target.sequence`, as `ai/commands` lists it (`schema`).
fn rendering_editor(name: &str) -> Editor {
    let commands = json!([{ "id": "file.render", "title": "Render", "description": null, "enabled": true, "mutates": false, "schema": { "type": "object", "properties": { "target": { "type": "object", "properties": { "time": { "type": "number" }, "id": { "type": "string" } } }, "scale": { "type": "number" } } } }]);
    Editor::open(
        name,
        &[],
        Box::new(move |tool, arguments| match tool {
            "commands" => json!({ "result": { "commands": commands, "total": 1 } }),
            "inspect" => json!({ "result": { "document": { "summary": "a film" } } }),
            "run" => {
                json!({ "result": { "completed": [{ "command": "file.render", "changed": false, "result": { "png": "iVBORw0KGgo=", "time": arguments["steps"][0]["params"]["target"]["time"] } }], "saved": false } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    )
}

#[tokio::test]
async fn render_a_view_member_the_editor_s_render_command_does_not_take_is_invalid_params_and_nothing_is_drawn() {
    let editor = rendering_editor("lvrenderno");
    let refused = editor.refused("inspect", json!({ "preview": true, "target": { "time": 3, "zoom": 2 } })).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("`target.zoom`") && message.contains("`file.render`") && message.contains("`time`"), "{message}");
    assert!(editor.got("run").is_empty(), "nothing was drawn");
    editor.close().await;
}

#[tokio::test]
async fn render_the_view_reaches_the_editor_s_render_command_intact() {
    let editor = rendering_editor("lvrenderok");
    let answer = editor
        .call("inspect", json!({ "preview": true, "target": { "time": 3, "id": "sequence:2" } }))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["live"], true, "{answer}");
    let runs = editor.got("run");
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["steps"][0]["command"], "file.render");
    assert_eq!(runs[0]["steps"][0]["params"]["target"], json!({ "time": 3, "id": "sequence:2" }), "the view as asked");
    assert_eq!(runs[0]["save"], false, "a preview is never saved");
    editor.close().await;
}

/// regressions/issue-enabled-of-an-editor: a command that acts on what a step names is not marked
/// because nothing is selected in the editor; one this editor refuses whatever a step names is, with why.
#[tokio::test]
async fn a_command_the_editor_refuses_is_marked_with_why_and_a_grey_menu_is_not() {
    let editor = Editor::open(
        "lvenabled",
        &[],
        Box::new(|tool, _| {
            let schema =
                json!({ "type": "object", "properties": { "ids": { "type": "array", "items": { "type": "string" }, "x-khp-role": "targets" } } });
            let command = |id: &str, enabled: bool| json!({ "id": id, "title": id, "enabled": enabled, "mutates": true, "schema": schema });
            let mut kept = command("shape.lock", false);
            kept["refused"] = json!("read-only");
            match tool {
                "commands" => json!({ "result": { "commands": [kept, command("shape.group", false), command("shape.show", true)], "total": 3 } }),
                _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
            }
        }),
    );
    for input in
        [json!({ "query": "shape" }), json!({ "query": "shape", "detail": true }), json!({ "query": "shape.lock shape.group shape.show" }), json!({})]
    {
        let answer = editor.call("commands", input.clone()).await.unwrap_or_else(|error| panic!("{input}: {error}"));
        let listed = answer["commands"].as_array().unwrap_or_else(|| panic!("{answer}"));
        let marks = |id: &str| {
            let command = listed.iter().find(|command| command["id"] == id).unwrap_or_else(|| panic!("{id}: {answer}"));
            (command.get("enabled").cloned(), command.get("refused").cloned())
        };
        assert_eq!(marks("shape.lock"), (Some(json!(false)), Some(json!("read-only"))), "{answer}");
        assert_eq!(marks("shape.group"), (None, None), "{answer}");
        assert_eq!(marks("shape.show"), (None, None), "{answer}");
    }
}

// ---- The tools' own reads of a command the kit keeps from agents ----

/// A kit whose render and export commands are kept from agents, as its editor refuses them: the
/// words of Note, HTML and Vector. A host's step runs them.
fn keeping_editor(name: &str, words: &'static str) -> Editor {
    Editor::open(
        name,
        &[],
        Box::new(move |tool, arguments| {
            let command = arguments["steps"][0]["command"].as_str().unwrap_or_default().to_owned();
            match tool {
                "commands" => json!({ "result": { "commands": [], "total": 0 } }),
                "inspect" => json!({ "result": { "document": { "summary": "a note" } } }),
                "run" if arguments["origin"] == "system" => {
                    json!({ "result": { "completed": [{ "command": command, "changed": false, "result": { "png": "iVBORw0KGgo=", "data": "aGk=" } }], "saved": false } })
                }
                "run" => {
                    json!({ "error": { "code": -32000, "message": format!("step 0 (`{command}`) failed: {}", words.replace("{command}", &command)) } })
                }
                _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
            }
        }),
    )
}

const KEPT: [&str; 3] = [
    "unknown-command: `{command}` is the editor's, not an agent's command: use the note_inspect tool {path, preview: true, target?}",
    "`{command}` is the editor's, not an agent's command: use html_inspect {path, preview: true}",
    "unknown-command: `{command}` is a command of the person's editor; vector_commands lists the commands an agent runs",
];

#[tokio::test]
async fn own_reads_a_preview_and_an_export_run_in_the_editor_though_the_kit_keeps_the_commands_from_agents() {
    for (index, words) in KEPT.into_iter().enumerate() {
        let editor = keeping_editor(["lvrenderkeepa", "lvrenderkeepb", "lvrenderkeepc"][index], words);
        let answer = editor.call("inspect", json!({ "preview": true })).await.unwrap_or_else(|error| panic!("{words}: {error}"));
        assert_eq!(answer["live"], true, "{answer}");
        editor.call("export", json!({ "to": "out.txt" })).await.unwrap_or_else(|error| panic!("{words}: {error}"));
        let runs = editor.got("run");
        let asked: Vec<_> =
            runs.iter().map(|run| (run["steps"][0]["command"].as_str().unwrap_or_default(), run["origin"].as_str(), run["form"].as_str())).collect();
        let host = (Some("system"), Some("published"));
        assert_eq!(
            asked,
            [("file.render", None, None), ("file.render", host.0, host.1), ("file.export", None, None), ("file.export", host.0, host.1)],
            "as the agent first, then as the host: {words}"
        );
        assert!(runs.iter().all(|run| run["save"] == false), "a read is never saved");
        editor.close().await;
    }
}

#[tokio::test]
async fn own_reads_another_refusal_is_not_asked_again_as_the_host() {
    let editor = keeping_editor("lvrenderbad", "invalid-params: {command}'s scale is 9: at most 2");
    let refused = editor.refused("inspect", json!({ "preview": true, "scale": 9 })).await;
    assert!(refused["error"]["message"].as_str().is_some_and(|message| message.contains("scale is 9")), "{refused}");
    assert_eq!(editor.got("run").len(), 1, "what the kit refuses an agent is not run as the host's");
    editor.close().await;
}

#[tokio::test]
async fn own_reads_an_agents_own_step_is_never_run_as_the_host() {
    let editor = keeping_editor("lvrenderstep", KEPT[0]);
    editor.refused("run", json!({ "steps": [{ "command": "text.keep", "params": {} }] })).await;
    let runs = editor.got("run");
    assert!(runs.iter().all(|run| run.get("origin").is_none()), "{runs:?}");
    editor.close().await;
}

// ---- Content ----

#[tokio::test]
async fn inspect_answers_the_rows_its_target_names_from_the_open_workbook() {
    let editor = Editor::open(
        "lvsheet",
        &[],
        Box::new(|tool, arguments| match tool {
            "inspect" => json!({ "result": { "document": { "summary": "2 sheets, unsaved", "details": { "sheets": [] } } } }),
            "commands" => {
                json!({ "result": { "commands": [{ "id": "sheet.read", "title": "Read Range", "enabled": true, "mutates": false }], "total": 1 } })
            }
            // The editor's workbook, unsaved edits and all: B3 was typed since the last save.
            "run" => {
                let range = arguments["steps"][0]["params"]["range"].as_str().unwrap_or("A1:B3");
                let values = match range {
                    "B2:B3" => json!([[12], ["typed, not saved"]]),
                    "B3" => json!([["typed, not saved"]]),
                    _ => json!([["Item", "Count"], ["Pens", 12], ["Ink", "typed, not saved"]]),
                };
                json!({ "result": { "completed": [{ "command": "sheet.read", "changed": false, "result": { "sheet": "Data", "range": range, "values": values } }], "saved": false } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    );
    let answer = editor.call("inspect", json!({ "target": { "id": "sheet:2", "range": "B2:B3" } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["live"], true, "{answer}");
    assert_eq!(
        answer["content"],
        json!({ "sheet": "Data", "range": "B2:B3", "columns": ["B"], "rows": [[2, 12], [3, "typed, not saved"]] }),
        "{answer}"
    );
    // A diagnostic's target names a cell.
    let answer = editor.call("inspect", json!({ "target": { "id": "sheet:2", "cell": "B3" } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"]["rows"], json!([[3, "typed, not saved"]]), "{answer}");
    // Without a target, the rows of the sheet, as headless.
    let answer = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"]["rows"].as_array().map(Vec::len), Some(3), "{answer}");
    let runs = editor.got("run");
    assert_eq!(runs.len(), 3, "{runs:?}");
    // Read on the sheet the target names, in the agent's own editor state, and never saved.
    assert_eq!(runs[0]["steps"][0]["context"], json!({ "part": { "id": "sheet:2" } }), "{runs:?}");
    assert!(runs[2]["steps"][0].get("context").is_none(), "{runs:?}");
    assert!(runs.iter().all(|run| run["save"] == false && run["steps"][0]["command"] == "sheet.read"), "{runs:?}");
    editor.close().await;
}

/// A kit that lists its sheets by their ids gives the content of an open workbook itself, asked once
/// with what the target names; the forms are the kit's and pass through as they are.
#[tokio::test]
async fn an_open_workbooks_content_is_the_kits_own() {
    let editor = Editor::open(
        "lvbook",
        &[],
        Box::new(|tool, arguments| match tool {
            "inspect" => {
                let sheets = json!([{ "id": "sheet:1", "name": "Data" }, { "id": "sheet:2", "name": "Rates" }]);
                json!({ "result": { "document": { "summary": "2 sheets, unsaved", "details": { "sheets": ["Data", "Rates"], "workbook": { "sheets": sheets } } } } })
            }
            "run" => {
                let sheet = if arguments["steps"][0]["params"]["sheet"].is_null() { "sheet:1" } else { "sheet:2" };
                let content = json!({ "id": sheet, "rows": [[1, "typed, not saved"]], "ranges": [{ "range": "A1", "format": "f1" }], "formats": { "f1": { "font": { "bold": true } } } });
                json!({ "result": { "completed": [{ "command": "file.inspect", "changed": false, "result": { "content": content } }], "saved": false } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    );
    let answer = editor.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"]["rows"], json!([[1, "typed, not saved"]]), "{answer}");
    assert_eq!(answer["content"]["formats"]["f1"], json!({ "font": { "bold": true } }), "{answer}");
    let answer = editor.call("inspect", json!({ "target": { "id": "sheet:2", "range": "A1:B9" } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"]["id"], "sheet:2", "{answer}");
    let runs = editor.got("run");
    assert_eq!(runs.len(), 2, "one read for each: {runs:?}");
    assert!(runs.iter().all(|run| run["save"] == false && run["steps"][0]["command"] == "file.inspect"), "{runs:?}");
    assert_eq!(runs[1]["steps"][0]["params"]["range"], "A1:B9", "{runs:?}");
    editor.close().await;
}

#[tokio::test]
async fn inspect_answers_the_paragraphs_its_target_names_from_the_open_document_and_from_its_draft() {
    let editor = Editor::open(
        "lvdoc",
        &[],
        Box::new(|tool, arguments| match tool {
            "inspect" => {
                json!({ "result": { "document": { "summary": "3 paragraphs", "details": { "blocks": ["0 Title", "1 First", "2 Last"] } } } })
            }
            // The text reader is Kition's own, not offered to agents, so it is not listed.
            "commands" => json!({ "result": { "commands": [], "total": 0 } }),
            "run" => {
                let last = if arguments["draft"] == true { "In the draft" } else { "Typed, not saved" };
                let block = |index: usize, text: &str| json!({ "index": index, "id": format!("para:{index}"), "kind": "paragraph", "style": "Normal", "text": text, "len": text.len() });
                json!({ "result": { "completed": [{ "command": "file.inspect", "changed": false, "result": { "blocks": [block(0, "Title"), block(1, "First"), block(2, last)] } }], "saved": false } })
            }
            _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
        }),
    );
    let paragraph =
        |index: usize, text: &str| json!({ "index": index, "id": format!("para:{index}"), "kind": "paragraph", "style": "Normal", "text": text });
    let answer = editor.call("inspect", json!({ "target": { "paragraphs": [1, 2] } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"], json!({ "paragraphs": [paragraph(1, "First"), paragraph(2, "Typed, not saved")], "total": 3 }), "{answer}");
    let answer = editor.call("inspect", json!({ "draft": true, "target": { "paragraphs": [2, 2] } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer["content"]["paragraphs"], json!([paragraph(2, "In the draft")]), "{answer}");
    let runs = editor.got("run");
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!(runs.iter().all(|run| run["save"] == false && run["steps"][0]["command"] == "file.inspect"), "{runs:?}");
    editor.close().await;
}

#[tokio::test]
async fn inspect_sends_no_reader_to_an_editor_whose_kit_has_none() {
    let editor = rendering_editor("lvnoreader");
    let answer = editor.call("inspect", json!({ "target": { "range": "A1" } })).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(answer.get("content").is_none(), "{answer}");
    assert!(editor.got("run").is_empty() && editor.got("commands").is_empty(), "one call, as before: {:?}", editor.calls);
    editor.close().await;
}

// ---- A host's system write ----

#[tokio::test]
async fn a_hosts_system_run_reaches_the_editor_as_the_app_it_names() {
    let editor = Editor::open(
        "lvsystem",
        &[],
        Box::new(|tool, _| match tool {
            "run" => {
                json!({"result":{"completed":[{"command":"text.append","changed":true,"result":null}],"saved":true,"document":{"summary":"one line"}}})
            }
            _ => json!({"result":{}}),
        }),
    );
    let options = tools::CallOptions { system: tools::SystemOrigin::new("emailsync"), ..tools::CallOptions::default() };
    let input = json!({ "path": editor.path, "steps": [{ "command": "text.append", "params": { "text": "x" } }] });
    let tool = format!("{}_run", editor.kit.agent.prefix);
    let answer = tools::call_with(&editor.kits, &tool, &input, options).await.and_then(Result::ok).unwrap_or_else(|| panic!("the run failed"));
    assert_eq!(answer.output["live"], true, "{}", answer.output);
    let sent = editor.got("run");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0]["origin"].as_str(), sent[0]["originLabel"].as_str()), (Some("system"), Some("emailsync")), "{sent:?}");

    // The steps are in the form the tools take, the published one: the editor runs them so, not in
    // the form of its own person's calls (regressions/issue-host-run-in-open-editor).
    assert_eq!(sent[0]["form"], "published", "{sent:?}");

    // An agent's run carries no origin: the editor runs it as the agent.
    editor.call("run", json!({ "steps": [{ "command": "text.append", "params": { "text": "y" } }] })).await.unwrap_or_else(|err| panic!("{err}"));
    let sent = editor.got("run");
    assert!(sent[1].get("origin").is_none(), "{sent:?}");
    assert!(sent[1].get("form").is_none(), "an agent's steps are always in it: {sent:?}");
    editor.close().await;
}

/// A file parameter's workspace path reaches the editor as its document names the file, in a run on
/// the document, one on the agent's draft of it, and a batch, also a name alone with a space in it. One
/// outside the workspace reaches nothing, and the editor's error names the file as the agent did.
#[tokio::test]
async fn files_reach_the_editor_as_its_document_names_them() {
    let commands = json!([{ "id": "media.add", "title": "Add media", "enabled": true, "mutates": true,
        "schema": { "type": "object", "properties": { "path": { "type": "string", "x-khp-file": { "access": "read" } } } } }]);
    let editor = Editor::open_at(
        "docs/a.lvfiles",
        "lvfiles",
        &["model"],
        Box::new(move |tool, arguments| match tool {
            "commands" => json!({ "result": { "commands": commands, "total": 1 } }),
            "run" => match arguments["steps"][0]["params"]["path"].as_str() {
                Some(path) if path.contains("none") => {
                    json!({ "error": { "code": -32000, "message": format!("{path}: no such file"), "data": { "step": 0, "completed": [], "rolledBack": [] } } })
                }
                _ => {
                    json!({ "result": { "completed": [{ "command": "media.add", "changed": true }], "saved": true, "document": { "summary": "a" } } })
                }
            },
            "batch" => json!({ "result": { "refs": {}, "results": [null] } }),
            _ => json!({ "result": {} }),
        }),
    );
    let run = |path: &str, draft: bool| json!({ "draft": draft, "steps": [{ "command": "media.add", "params": { "path": path } }] });
    for draft in [false, true] {
        for (given, sent) in [("assets/a.mp4", "../assets/a.mp4"), ("docs/a.mp4", "a.mp4"), ("team clip.mp4", "../team clip.mp4")] {
            editor.call("run", run(given, draft)).await.unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(editor.got("run").last().map(|call| call["steps"][0]["params"]["path"].clone()), Some(json!(sent)), "draft: {draft}");
        }
        let missing = editor.refused("run", run("assets/none.mp4", draft)).await;
        let said = missing["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains(" assets/none.mp4: no such file"), "{said}");
        let ran = editor.got("run").len();
        let refused = editor.refused("run", run("../a.mp4", draft)).await;
        assert_eq!((&refused["error"]["code"], editor.got("run").len()), (&json!("not-allowed"), ran), "{refused}");
    }
    let batch = |path: &str| json!({ "save": false, "ops": [{ "op": "command", "id": "media.add", "params": { "path": path } }] });
    editor.call("batch", batch("assets/a.mp4")).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(editor.got("batch").last().map(|call| call["ops"][0]["params"]["path"].clone()), Some(json!("../assets/a.mp4")));
    let refused = editor.refused("batch", batch("../a.mp4")).await;
    assert_eq!(refused["error"]["code"], "not-allowed", "{refused}");
    assert_eq!(editor.got("batch").len(), 1, "a refused batch reaches nothing");
    editor.call("batch", batch("team clip.mp4")).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(editor.got("batch").last().map(|call| call["ops"][0]["params"]["path"].clone()), Some(json!("../team clip.mp4")));
    editor.close().await;
}

// ---- `<prefix>_commands`: one search, open or closed ----

/// The commands of a document open in an editor, which searches as a kit's page does: a command with
/// every word of the query.
#[cfg(unix)]
fn searching_editor(name: &str, commands: Vec<Value>) -> Editor {
    Editor::open(
        name,
        &[],
        Box::new(move |tool, arguments| match tool {
            "commands" => {
                let query = arguments["query"].as_str().unwrap_or_default().to_lowercase();
                let has = |command: &Value| {
                    let text = format!("{} {} {}", command["id"], command["title"], command["description"]).to_lowercase();
                    query.split_whitespace().all(|word| text.contains(word))
                };
                let found: Vec<&Value> = commands.iter().filter(|command| has(command)).collect();
                json!({ "result": { "commands": found, "total": found.len() } })
            }
            _ => json!({ "result": {} }),
        }),
    )
}

#[cfg(unix)]
fn command_ids(answer: &Value) -> Vec<&str> {
    answer["commands"].as_array().into_iter().flatten().filter_map(|command| command["id"].as_str()).collect()
}

/// The same searches of the same commands: in the file through the kit's program, and in the editor.
#[cfg(unix)]
#[tokio::test]
async fn search_finds_in_an_open_document_what_it_finds_in_the_closed_file() {
    use std::os::unix::fs::PermissionsExt;
    let Some(mock) = binary::mock_binary() else { return };
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let script = dir.path().join("kition-mock.sh");
    std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.lvsearch:lvsearch exec '{}' \"$@\"\n", mock.display()))
        .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(dir.path().join("a.lvsearch"), "hello").unwrap_or_else(|err| panic!("{err}"));
    let manifest = json!({
        "khp": "1.0", "id": "kit.lvsearch", "name": "Kition lvsearch", "version": "0.0.0",
        "formats": [{ "id": "lvsearch", "extensions": ["lvsearch"], "role": "edit" }],
        "agent": { "prefix": "lvsearch", "tools": "document" },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    let headless = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let closed = KitManager::new(Some(dir.path().to_path_buf()), vec![(headless, Some(script))]);
    let search = async |query: &str| {
        let input = json!({ "path": "a.lvsearch", "query": query, "detail": true });
        match tools::call(&closed, "lvsearch_commands", &input).await {
            Some(Ok(answer)) => answer.output,
            other => panic!("{query}: {:?}", other.map(|answer| answer.map(|_| ()).map_err(|error| error.message))),
        }
    };
    let all = search("").await;
    let rows: Vec<Value> = all["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .cloned()
        .map(|mut command| {
            command["schema"] = command["params"].take();
            command
        })
        .collect();
    assert!(rows.len() >= 3, "{all}");
    let editor = searching_editor("lvsearch", rows);
    let queries = [
        "text.clear text.append",
        "text.clear, text.append",
        "append text, removes all",
        "append somewhere",
        "text.apend",
        "text.append text.nosuch",
    ];
    for query in queries {
        let in_file = search(query).await;
        let open = editor.call("commands", json!({ "query": query, "detail": true })).await.unwrap_or_else(|error| panic!("{error}"));
        assert!(!command_ids(&in_file).is_empty(), "{query}: {in_file}");
        assert_eq!(command_ids(&open), command_ids(&in_file), "{query}: {open}");
    }
    let two = editor.call("commands", json!({ "query": "text.clear text.append" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(command_ids(&two), ["text.clear", "text.append"], "{two}");
    assert!(two["commands"][1]["params"]["properties"]["text"].is_object(), "in full: {two}");
    editor.close().await;
    closed.shutdown().await;
}

/// A host whose kits are its editors has no `<prefix>_create`, so a search does not send the agent to it.
#[tokio::test]
async fn search_names_no_create_tool_where_there_is_none() {
    let manifest = json!({
        "khp": "1.0", "id": "kit.lvnocreate", "name": "Kition lvnocreate", "version": "0.0.0",
        "formats": [{ "id": "lvnocreate", "extensions": ["lvnocreate"], "role": "edit" }],
        "creates": [{ "id": "lvnocreate.blank", "extension": "lvnocreate" }],
        "agent": { "prefix": "lvnocreate", "tools": "document" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    for (editors, told) in [(false, true), (true, false)] {
        let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
        let kits = if editors { kits.with_editors() } else { kits };
        let bridge = kits.bridge().clone();
        let (session, mut rx) = bridge.connect();
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let result = match message["method"].as_str() {
                    Some("kit/documents") => {
                        json!({ "documents": [{ "path": "a.lvnocreate", "kit": "kit.lvnocreate", "dirty": false, "revision": 1, "capabilities": [] }] })
                    }
                    _ => json!({ "commands": [{ "id": "text.append", "title": "Append text", "schema": { "type": "object" } }], "total": 1 }),
                };
                let _ = bridge.receive(session, &json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }));
            }
        });
        let input = json!({ "path": "a.lvnocreate", "query": "new document" });
        let answer = match tools::call(&kits, "lvnocreate_commands", &input).await {
            Some(Ok(answer)) => answer,
            Some(Err(error)) => panic!("{}", error.message),
            None => panic!("no such tool"),
        };
        assert_eq!(answer.summary.contains("lvnocreate_create"), told, "{}", answer.summary);
        assert_eq!(answer.output.to_string().contains("lvnocreate_create"), told, "{}", answer.output);
        kits.shutdown().await;
    }
}
