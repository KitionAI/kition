// Copied from kition-sdk crates/kition-kits/tests/placeholder_arguments.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Arguments a model fills in with placeholders (`given.rs`), from the DeepSeek Harness session
//! of 2026-11-29, where an OpenAI Responses model sent every optional parameter of the unified
//! tools: `basis: ""`, a `target` with every member the schema lists (`slide: 1` beside
//! `slideId: 0`, `page: 1`, `pageId: 0`, a timeline's `time`, a spreadsheet's `sheet`), `cursor: ""`,
//! `fields: []`; and every Kition call failed.
//!
//! - Headless (the mock kit's slides mode, with the editor-state hooks): the recorded inspects
//!   answer the part they name, a run whose steps fill `at.part` and `on` that way edits the part
//!   asked for, and the recorded `kit_commands` arguments list commands. What is still wrong
//!   stays refused: a basis that is not empty and no revision is a `conflict` on a write, and a
//!   target naming two parts by two numbers (`{slide: 2, page: 3}`) is `invalid-params`; an id
//!   beside a number names the part.
//! - In the file's open editor: inspect hands the editor's `context.set` one part member, never the
//!   target's other members, which a kit refuses there (Slide: "this kit's parts are slides").
//! - An id beside a number is settled with the document: the id a part has wins, an id no part has
//!   (a model's guess) gives way to the number, headless and in the editor.
//! - The editor opens after the headless kit gave the agent its basis (the live window opens the
//!   file for the agent's first edit): the basis stands for the editor journal's beginning while
//!   nothing changed in between, so the run applies, where it was a `conflict` ("no revision of
//!   this document"); a basis the headless kit no longer stands at is still unknown.
//!
//! Cases: `regressions/issue-placeholder-arguments`, `regressions/issue-editor-takes-over-basis`.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kition_kits::tools;
use kition_kits::{Caller, KitDefinition, KitManager};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

/// A kit `kit.<name>` editing `.<name>` files with the mock kit as its headless executable.
fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "agent": { "prefix": name, "tools": "document" },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

/// A launcher that starts the mock kit as `kit.<name>` with slides and the editor-state hooks.
fn as_kit(dir: &Path, mock: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join(format!("kition-{name}-mock.sh"));
    std::fs::write(
        &script,
        format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} KITION_KIT_MOCK_PARTS=slides exec '{}' \"$@\"\n", mock.display()),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    script
}

/// Two slides (ids 101 and 102): `s1`, `s2` on the first, `s1`, `s2`, `s3` on the second.
const DECK: &str = "a1|a2\nb1|b2|b3";

/// The `target` of the session's calls 1 and 12: empty placeholders.
fn empty_target() -> Value {
    json!({"comp":1,"frames":1,"objectId":"","page":1,"pageId":0,"paragraphs":[],"path":"","range":"","sequence":1,"sheet":"","slide":1,"slideId":0,"time":0})
}

/// The `target` of the session's calls 9 to 11: filled-in placeholders.
fn filled_target() -> Value {
    json!({"comp":1,"frames":1,"objectId":"root","page":1,"pageId":0,"paragraphs":[0],"path":"root","range":"A1","sequence":1,"sheet":"Sheet1","slide":1,"slideId":0,"time":0})
}

struct Fixture {
    kits: KitManager,
    kit: &'static KitDefinition,
    path: String,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
}

impl Fixture {
    async fn new(name: &str) -> Option<Self> {
        let Some(mock) = mock_binary() else {
            eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
            return None;
        };
        let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let path = format!("a.{name}");
        std::fs::write(workspace.path().join(&path), DECK).unwrap_or_else(|err| panic!("{err}"));
        let kit = kit(name);
        let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit, Some(as_kit(bin.path(), &mock, name)))]);
        kits.open(Caller::Agent, &path).await.unwrap_or_else(|err| panic!("{err}"));
        Some(Self { kits, kit, path, workspace, _bin: bin })
    }

    async fn call(&self, action: &str, mut input: Value) -> Result<Value, Value> {
        input["path"] = json!(self.path);
        // The fixture's kit offers agents no `<prefix>_batch` (`agent.batch` off): its operations run on
        // the environment's path, as kit-env runs them (only the route changed, owner decision P1).
        let tool = format!("{}_{action}", self.kit.agent.prefix);
        let answer = if action == "batch" {
            tools::call_as_environment(&self.kits, &tool, &input, tools::CallOptions::default(), tools::process_agent()).await
        } else {
            tools::call(&self.kits, &tool, &input).await
        };
        match answer {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{action} is not a kit tool"),
        }
    }

    async fn ok(&self, action: &str, input: Value) -> Value {
        self.call(action, input).await.unwrap_or_else(|error| panic!("{action}: {error}"))
    }

    async fn refused(&self, action: &str, input: Value) -> Value {
        match self.call(action, input).await {
            Err(error) => error,
            Ok(answer) => panic!("{action} was expected to fail: {answer}"),
        }
    }

    fn read(&self) -> String {
        std::fs::read_to_string(self.workspace.path().join(&self.path)).unwrap_or_else(|err| panic!("{err}"))
    }
}

fn says(error: &Value, words: &[&str]) {
    let message = error["error"]["message"].as_str().unwrap_or_default();
    for word in words {
        assert!(message.contains(word), "the message says {word}: {message}");
    }
}

/// regressions/issue-placeholder-arguments: the recorded inspects, and a run filled in the same way.
#[tokio::test]
async fn recorded_placeholder_calls_read_and_edit_the_part_they_name() {
    let Some(f) = Fixture::new("phslides").await else { return };
    // Call 1: `basis: ""` is no basis, and the empty members are not given.
    let first = f.ok("inspect", json!({"basis":"","draft":false,"maxSize":1024,"preview":false,"scale":1,"target":empty_target()})).await;
    assert!(first["edit"].as_str().is_some_and(|edit| edit.contains("is `index` 0")), "slide 1's objects: {first}");
    let revision = first["revision"].clone();
    assert!(revision.is_string(), "{first}");
    // Calls 9 to 11, on the second slide: its objects, the zero ids and other kits' members left out.
    let mut target = filled_target();
    target["slide"] = json!(2);
    let second = f.ok("inspect", json!({"basis":revision,"draft":false,"maxSize":1024,"preview":false,"scale":1,"target":target})).await;
    assert!(second["edit"].as_str().is_some_and(|edit| edit.contains("is `index` 1")), "slide 2's objects: {second}");
    // The session's commands call (`cursor: ""`).
    let listed = f.ok("commands", json!({"cursor":"","detail":true,"limit":10,"query":"text"})).await;
    assert!(listed["commands"].as_array().is_some_and(|commands| !commands.is_empty()), "{listed}");
    // A run whose step fills `at.part` the same way edits the part it names.
    let ran = f
        .ok(
            "run",
            json!({"basis":"","steps":[{"command":"shape.text","params":{"id":"s3","text":"B3"},"at":{"part":{"slide":2,"page":1,"slideId":0,"pageId":0},"time":null}}]}),
        )
        .await;
    assert_eq!(ran["saved"], true, "{ran}");
    assert_eq!(f.read(), "a1|a2\nb1|b2|B3");
    // An id beside a number names the part: beside the default number, and beside a real one.
    f.ok("run", json!({"target":{"slide":1,"page":1,"slideId":102,"pageId":0},"steps":[{"command":"shape.text","params":{"id":"s1","text":"B1"}}]}))
        .await;
    assert_eq!(f.read(), "a1|a2\nB1|b2|B3");
    f.ok("run", json!({"target":{"slide":2,"slideId":101},"steps":[{"command":"shape.text","params":{"id":"s1","text":"A1"}}]})).await;
    assert_eq!(f.read(), "A1|a2\nB1|b2|B3");
    // An id no slide has, beside a number (the owner's session of 04:31: `slide: 1, slideId: 256`
    // on a new deck): the number names the part, for an inspect and for a step's `at.part`.
    let guessed = f.ok("inspect", json!({"target":{"slide":2,"page":2,"slideId":999,"pageId":0}})).await;
    assert!(guessed["edit"].as_str().is_some_and(|edit| edit.contains("is `index` 1")), "slide 2's objects: {guessed}");
    f.ok("run", json!({"steps":[{"command":"shape.text","params":{"id":"s2","text":"B2"},"at":{"part":{"slide":2,"slideId":999}}}]})).await;
    assert_eq!(f.read(), "A1|a2\nB1|B2|B3");
    let real = f.ok("inspect", json!({"target":{"slide":1,"slideId":102}})).await;
    assert!(real["edit"].as_str().is_some_and(|edit| edit.contains("is `index` 1")), "the id a slide has wins: {real}");
    f.kits.shutdown().await;
}

/// regressions/issue-placeholder-arguments: what is wrong and not empty stays refused.
#[tokio::test]
async fn a_wrong_basis_or_two_real_parts_stay_refused() {
    let Some(f) = Fixture::new("phrefused").await else { return };
    let step = json!([{"command":"shape.text","params":{"id":"s1","text":"X"}}]);
    let conflict = f.refused("run", json!({"basis":"initial","steps":step})).await;
    assert_eq!(conflict["error"]["code"], "conflict", "a basis that is no revision: {conflict}");
    let two = f.refused("run", json!({"target":{"slide":2,"page":3},"steps":step})).await;
    assert_eq!(two["error"]["code"], "invalid-params", "{two}");
    says(&two, &["2 parts"]);
    let zero = f.refused("run", json!({"target":{"slide":0},"steps":step})).await;
    assert_eq!(zero["error"]["code"], "invalid-params", "{zero}");
    assert_eq!(f.read(), DECK, "nothing ran");
    // A read with a basis that is no revision still answers, with the revision to pass next.
    let read = f.ok("inspect", json!({"basis":"initial"})).await;
    assert!(read["revision"].is_string(), "{read}");
    f.kits.shutdown().await;
}

/// How the scripted editor answers one `kit/call`: the tool and its arguments, to its answer.
type Answer = Box<dyn Fn(&str, &Value) -> Value + Send + Sync>;

/// A renderer window with `path` open in the editor of `kit` on `kits`, listing `capabilities`:
/// it records every `kit/call` and answers it with `answer`.
fn attach_editor(
    kits: &KitManager,
    kit: &'static KitDefinition,
    path: &str,
    capabilities: &[&str],
    answer: Answer,
) -> Arc<Mutex<Vec<(String, Value)>>> {
    let capabilities = json!(capabilities);
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let bridge = kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    let seen = Arc::clone(&calls);
    let listed = path.to_owned();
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
                _ => json!({ "error": { "code": -32000, "message": "no preview" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });
    calls
}

fn got(calls: &Arc<Mutex<Vec<(String, Value)>>>, tool: &str) -> Vec<Value> {
    calls.lock().unwrap_or_else(|err| panic!("{err}")).iter().filter(|(called, _)| called == tool).map(|(_, arguments)| arguments.clone()).collect()
}

/// An editor whose KDM state stays at `v1`, and whose runs succeed.
fn steady(tool: &str, arguments: &Value) -> Value {
    match tool {
        "version" => json!({"result":{"version":"v1"}}),
        "changes" => json!({"result":{"changes":{"created":[],"changed":[],"moved":[],"deleted":[]},"version":"v1"}}),
        "inspect" if arguments["context"]["part"]["slideId"] == 999 => {
            json!({"error":{"code":-32000,"message":"the kit could not set `part`: no slide has id 999"}})
        }
        "inspect" => json!({"result":{"document":{"summary":"2 slides"}}}),
        "commands" => json!({"result":{"commands":[],"total":0}}),
        "run" => json!({"result":{"completed":[{"command":"shape.text"}],"saved":true,"document":{"summary":"2 slides"}}}),
        "check" => json!({"result":{"diagnostics":[]}}),
        "premise" => json!({"result":null}),
        _ => json!({"result":{}}),
    }
}

/// regressions/issue-placeholder-arguments: in the open editor, inspect hands `context.set` the
/// part alone.
#[tokio::test]
async fn in_the_editor_inspect_sets_the_part_alone() {
    let kit = kit("phlive");
    let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
    let path = "a.phlive";
    let calls = attach_editor(&kits, kit, path, &[], Box::new(steady));
    let call = |target: Value| {
        let kits = kits.clone();
        async move { tools::call(&kits, "phlive_inspect", &json!({"path":path,"basis":"","preview":false,"target":target})).await }
    };
    for target in [empty_target(), filled_target()] {
        let answer = call(target).await.unwrap_or_else(|| panic!("a kit tool"));
        assert!(answer.is_ok(), "{:?}", answer.err().map(|error| error.message));
    }
    let mut by_id = filled_target();
    by_id["slideId"] = json!(260);
    call(by_id).await.unwrap_or_else(|| panic!("a kit tool")).unwrap_or_else(|error| panic!("{}", error.message));
    call(json!({"objectId":"shape:1","range":""})).await.unwrap_or_else(|| panic!("a kit tool")).unwrap_or_else(|error| panic!("{}", error.message));
    let mut guessed = filled_target();
    guessed["slideId"] = json!(999);
    call(guessed).await.unwrap_or_else(|| panic!("a kit tool")).unwrap_or_else(|error| panic!("{}", error.message));
    let contexts: Vec<Value> = got(&calls, "inspect").into_iter().map(|arguments| arguments.get("context").cloned().unwrap_or(Value::Null)).collect();
    assert_eq!(
        contexts,
        [
            json!({"part":{"slide":1}}),
            json!({"part":{"slide":1}}),
            json!({"part":{"slideId":260}}),
            json!({"part":{"slideId":260}}),
            Value::Null,
            json!({"part":{"slideId":999}}),
            json!({"part":{"slide":1}})
        ],
        "one part member, the kit's noun (no headless kit lists `page.go`); an id beside a number asked of the editor first (the id it has wins, else the number); none for a target without a part"
    );
    kits.shutdown().await;
}

/// regressions/issue-editor-takes-over-basis: the editor opens between the headless kit's answer
/// and the agent's run on that basis.
#[tokio::test]
async fn a_basis_from_before_the_editor_opened_stands_for_its_beginning() {
    let Some(f) = Fixture::new("phtakeover").await else { return };
    let before = f.ok("inspect", json!({})).await["revision"].clone();
    f.ok("run", json!({"steps":[{"command":"shape.text","params":{"id":"s1","text":"A1"}}]})).await;
    let latest = f.ok("inspect", json!({})).await["revision"].clone();
    assert_ne!(before, latest);
    let calls = attach_editor(&f.kits, f.kit, &f.path, &["changes"], Box::new(steady));
    let step = json!([{"command":"shape.text","params":{"id":"s2","text":"A2"}}]);
    let stale = f.refused("run", json!({"basis":before,"steps":step})).await;
    assert_eq!(stale["error"]["code"], "conflict", "a basis the headless kit no longer stands at is unknown: {stale}");
    assert!(got(&calls, "run").is_empty(), "nothing ran");
    let ran = f.ok("run", json!({"basis":latest,"steps":step})).await;
    assert_eq!(ran["live"], true, "{ran}");
    assert_eq!(got(&calls, "run").len(), 1, "the run went to the editor");
    assert!(ran["revision"].is_string() && ran["revision"] != latest, "the editor journal's revision follows: {ran}");
    f.kits.shutdown().await;
}

/// regressions/issue-editor-state-after-own-run: in the open editor, a run moves the editor's state
/// (Slide's makes the slide it adds current); the agent's next write, on the `revision` that run
/// answered, of a command that reads the editor state, applies. Before, the state seen at the next
/// call was recorded as the person's change, and every such write on the new basis was refused
/// ("Editor state unavailable"), as in the real-model run on the main build of 2026-11-29.
#[tokio::test]
async fn the_editor_state_a_live_run_moved_is_the_agent_s_own() {
    let kit = kit("phstate");
    let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
    let path = "a.phstate";
    let runs = Arc::new(Mutex::new(0u64));
    let counted = Arc::clone(&runs);
    let calls = attach_editor(
        &kits,
        kit,
        path,
        &["changes", "premises"],
        Box::new(move |tool, arguments| {
            let mut runs = counted.lock().unwrap_or_else(|err| panic!("{err}"));
            let version = format!("v{}", *runs + 1);
            match tool {
                "version" => json!({"result":{"version":version}}),
                "changes" => {
                    let since = arguments["since"].as_str().unwrap_or_default();
                    let changed = if since == version {
                        json!([])
                    } else {
                        json!([{"id":"shape:1","type":"Shape","fields":["text"],"edits":[{"field":"text","before":"","after":"x"}]}])
                    };
                    json!({"result":{"changes":{"created":[],"changed":changed,"moved":[],"deleted":[]},"version":version}})
                }
                "premise" if arguments["method"] == "state" => json!({"result":{"state":{"slide":*runs}}}),
                "premise" if arguments["method"] == "identity" => json!({"result":{"unproven":[]}}),
                "premise" if arguments["method"] == "inputs" => json!({"result":{"inputs":[]}}),
                "premise" => json!({"result":null}),
                "commands" => json!({"result":{"commands":[{"id":"slide.add","title":"Add a slide","enabled":true,"mutates":true,
                    "schema":{"type":"object","x-khp-reads":["part"],"properties":{}}}],"total":1}}),
                "inspect" => json!({"result":{"document":{"summary":"slides"}}}),
                "check" => json!({"result":{"diagnostics":[]}}),
                "batch" => json!({"result":{"refs":{},"results":[],"loaded":[]}}),
                "run" => {
                    *runs += 1;
                    json!({"result":{"completed":[{"command":"slide.add","changed":true}],"saved":true,"document":{"summary":"slides"}}})
                }
                _ => json!({"result":{}}),
            }
        }),
    );
    let call = |input: Value| {
        let kits = kits.clone();
        async move {
            match tools::call(&kits, "phstate_run", &input).await {
                Some(Ok(output)) => Ok(output.output),
                Some(Err(error)) => Err(error.structured()),
                None => panic!("a kit tool"),
            }
        }
    };
    let first = tools::call(&kits, "phstate_inspect", &json!({"path":path}))
        .await
        .unwrap_or_else(|| panic!("a kit tool"))
        .unwrap_or_else(|error| panic!("{}", error.message));
    let step = json!([{"command":"slide.add"}]);
    let ran = call(json!({"path":path,"basis":first.output["revision"],"steps":step})).await.unwrap_or_else(|error| panic!("first run: {error}"));
    let again = call(json!({"path":path,"basis":ran["revision"],"steps":step}))
        .await
        .unwrap_or_else(|error| panic!("the run on the revision the first one answered: {error}"));
    assert!(again["revision"].is_string(), "{again}");
    assert_eq!(got(&calls, "run").len(), 2);
    kits.shutdown().await;
}

/// regressions/issue-placeholder-arguments: a preview in the open editor, whose render command's
/// schema the editor does not list, of a target with a slide and the members a model filled in for
/// other kinds of file: each member the kit's render command refuses by name goes, the part stays,
/// and the picture is drawn (the real-model run on the main build of 2026-11-29 got "`target.comp`
/// is not a view it draws" instead).
#[tokio::test]
async fn a_preview_in_the_editor_leaves_out_the_members_the_render_command_refuses() {
    let manifest = json!({
        "khp": "1.0", "id": "kit.phrender", "name": "Kition phrender", "version": "0.0.0",
        "formats": [{ "id": "phrender", "extensions": ["phrender"], "role": "edit" }],
        "agent": { "prefix": "phrender", "tools": "document", "render": "file.render" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
    let calls = attach_editor(
        &kits,
        kit,
        "a.phrender",
        &[],
        Box::new(|tool, arguments| match tool {
            "commands" => json!({"result":{"commands":[{"id":"file.render","title":"Render","enabled":true,"mutates":false}],"total":1}}),
            "run" => {
                let target = &arguments["steps"][0]["params"]["target"];
                match ["id", "time", "frames"].into_iter().find(|member| target.get(*member).is_some()) {
                    Some(member) => {
                        json!({"error":{"code":-32000,"message":format!("step 0 (`file.render`) failed: invalid parameters for `file.render`: `target.{member}` is not a view it draws")}})
                    }
                    None => json!({"result":{"completed":[{"command":"file.render","result":{"png":"iVBORw0KGgo="}}],"saved":false}}),
                }
            }
            "inspect" => json!({"result":{"document":{"summary":"slides"}}}),
            _ => json!({"result":{}}),
        }),
    );
    let answer =
        tools::call(&kits, "phrender_inspect", &json!({"path":"a.phrender","preview":true,"target":{"slide":2,"id":"comp:1","time":0,"frames":1}}))
            .await
            .unwrap_or_else(|| panic!("a kit tool"))
            .unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(answer.previews.len(), 1, "{}", answer.output);
    let params: Vec<Value> = got(&calls, "run").into_iter().map(|run| run["steps"][0]["params"].clone()).collect();
    assert_eq!(params.len(), 4, "id, time and frames refused in turn, then drawn: {params:?}");
    assert!(
        params.last().is_some_and(|last| last.get("target").is_none_or(|target| target.as_object().is_some_and(serde_json::Map::is_empty))),
        "{params:?}"
    );
    assert!(
        params.iter().all(|params| params["slide"] == 1),
        "the part (slide 2, as the render command's `slide` from 0) is never left out: {params:?}"
    );
    kits.shutdown().await;
}
