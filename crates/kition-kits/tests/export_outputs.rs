// Copied from kition-sdk crates/kition-kits/tests/export_outputs.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `<prefix>_export` of a kit that answers the files it makes as `outputs` (engine contract E16):
//! a file larger than one message of the Kit Process Protocol (64 MiB) and several files of one
//! export (a song's stems), headless (the feature `file.takeOutput`) and in an open editor (the
//! editor capability `outputs`), always as new files named from `to`. A kit that does not hand
//! outputs over still exports each page of a picture on its own, and a file it answers in `data` is
//! exported whole past the size of a message too (the feature `answer.parts`).
//!
//! Cases: `sdk.agent.export-outputs/headless`, `sdk.agent.export-outputs/open-editor`,
//! `regressions/issue-export-answer-says-more`, `regressions/issue-export-times-in-seconds`,
//! `regressions/issue-large-movie-in-one-message`, `regressions/issue-export-warnings-dropped`.
//!
//! The mock kit executable is built with the workspace (`cargo build -p kition-kit-mock`); the
//! headless tests fail without it, so none passes without running.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kition_kits::tools;
use kition_kits::{KitDefinition, KitManager};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

/// A kit `kit.<name>` editing `.<name>` files that exports wav and png through `file.export`.
fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "exports": [{ "extension": "wav" }, { "extension": "png" }],
        "agent": { "prefix": name, "tools": "document", "export": { "command": "file.export", "data": "data", "params": {} } },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

struct Fixture {
    kits: KitManager,
    kit: &'static KitDefinition,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
}

impl Fixture {
    /// `Song.<name>` in a workspace, and the mock kit with `KITION_KIT_MOCK_OUTPUTS=<outputs>`; no
    /// executable when `outputs` is empty.
    fn new(name: &str, outputs: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join(format!("Song.{name}")), "la la").unwrap();
        let executable: Option<PathBuf> = (!outputs.is_empty()).then(|| {
            let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
            let script = bin.path().join("kit.sh");
            let start =
                format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} KITION_KIT_MOCK_OUTPUTS={outputs} exec '{}' \"$@\"\n", mock.display());
            std::fs::write(&script, start).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            script
        });
        let kit = kit(name);
        let kits = KitManager::new(Some(workspace.path().canonicalize().unwrap()), vec![(kit, executable)]);
        Self { kits, kit, workspace, _bin: bin }
    }

    async fn export(&self, to: &str, options: Value) -> Result<Value, Value> {
        let prefix = self.kit.agent.prefix;
        let input = json!({ "path": format!("Song.{prefix}"), "to": to, "options": options });
        match tools::call(&self.kits, &format!("{prefix}_export"), &input).await {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{prefix}_export is not a kit tool"),
        }
    }

    fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.workspace.path().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    /// The files of the folder `out`, by name.
    fn written(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.workspace.path().join("out"))
            .map(|entries| entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }
}

fn paths(answer: &Value) -> Vec<&str> {
    answer["files"].as_array().unwrap().iter().map(|file| file["path"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn headless_a_file_larger_than_a_message_arrives_whole() {
    let f = Fixture::new("expbig", "1");
    let size = (64 << 20) + 5;
    let answer = f.export("out/mix.wav", json!({ "bytes": size })).await.unwrap();
    assert_eq!((paths(&answer), &answer["bytes"], &answer["live"]), (vec!["out/mix.wav"], &json!(size), &json!(false)));
    let mut expected = (0..=250u8).collect::<Vec<_>>().repeat(size / 251 + 1);
    expected.truncate(size);
    assert!(f.read("out/mix.wav") == expected, "no chunk lost, repeated or out of order");
    f.kits.shutdown().await;
}

/// Five kits answer a movie in `data`, however long it is. The host skipped an answer longer than a
/// message, so an export of 48 MB never ended, and later failed: the answer arrives in parts now,
/// and the file is the one the kit made.
#[tokio::test]
async fn headless_a_file_in_the_answer_itself_arrives_whole_past_the_message_limit() {
    let f = Fixture::new("expdata", "data");
    // In base64, 64 MiB and one group more.
    for (name, size) in [("small", 5), ("large", (48 << 20) + 1)] {
        let to = format!("out/{name}.wav");
        let answer = f.export(&to, json!({ "bytes": size, "note": name })).await.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!((paths(&answer), &answer["bytes"], &answer["note"]), (vec![to.as_str()], &json!(size), &json!(name)));
        let mut expected = (0..=250u8).collect::<Vec<_>>().repeat(size / 251 + 1);
        expected.truncate(size);
        assert!(f.read(&to) == expected, "{name}: byte for byte the kit's file");
    }
    f.kits.shutdown().await;
}

#[tokio::test]
async fn headless_stems_are_new_files_named_from_to() {
    let f = Fixture::new("expstems", "1");
    let answer = f.export("out/mix.wav", json!({ "stems": true })).await.unwrap();
    assert_eq!(paths(&answer), ["out/mix - Drums.wav", "out/mix - Bass.wav"]);
    assert_eq!(f.read("out/mix - Drums.wav"), b"Drums".repeat(3 << 20), "more than one chunk");
    assert_eq!(f.read("out/mix - Bass.wav"), b"Bass".repeat(3 << 20));
    assert!(answer["files"][0].get("page").is_none(), "a stem is no page");
    let again = f.export("out/mix.wav", json!({ "stems": true })).await.unwrap();
    assert_eq!(paths(&again), ["out/mix - Drums 2.wav", "out/mix - Bass 2.wav"], "an export never replaces a file");
    f.kits.shutdown().await;
}

/// A picture for each page is named by its page, whether the kit hands its outputs over or is asked
/// for each page on its own.
#[tokio::test]
async fn headless_a_picture_per_page_keeps_its_name_with_and_without_the_feature() {
    for (name, outputs) in [("exppages", "1"), ("expunlisted", "unlisted")] {
        let f = Fixture::new(name, outputs);
        let answer = f.export("out/song.png", json!({ "pages": "1-2" })).await.unwrap_or_else(|error| panic!("{outputs}: {error}"));
        assert_eq!(paths(&answer), ["out/song-1.png", "out/song-2.png"], "{outputs}");
        assert_eq!((&answer["files"][0]["page"], &answer["files"][1]["page"]), (&json!(1), &json!(2)), "{outputs}");
        assert_eq!((f.read("out/song-1.png"), f.read("out/song-2.png")), (b"page 1".to_vec(), b"page 2".to_vec()), "{outputs}");
        f.kits.shutdown().await;
    }
}

/// What each picture does not hold reaches the agent, whether the kit hands its pictures over or is
/// asked for each page on its own: there every page's answer says it, and none was kept but the first.
/// What the answer for all pages said is not said again for one.
#[tokio::test]
async fn headless_a_picture_per_page_keeps_what_each_one_lost() {
    for (name, outputs, lost) in [
        ("expwarnpages", "1", json!(["font replaced"])),
        ("expwarnunlisted", "unlisted", json!(["font replaced", "page 1: picture left out", "page 2: picture left out"])),
    ] {
        let f = Fixture::new(name, outputs);
        let options = json!({ "pages": "1-2", "warnings": ["font replaced"], "lost": true });
        let answer = f.export("out/song.png", options).await.unwrap_or_else(|error| panic!("{outputs}: {error}"));
        assert_eq!(paths(&answer), ["out/song-1.png", "out/song-2.png"], "{outputs}");
        assert_eq!(answer["warnings"], lost, "{outputs}: {answer}");
        f.kits.shutdown().await;
    }
}

/// The open editor of `f`'s file, listing `capabilities`: `run` answers two stems of `size` bytes
/// said, `take_output` the next of `chunks` of an output. Answers the `kit/call`s it got.
fn editor(f: &Fixture, capabilities: &[&str], size: u64, chunks: &'static [&'static str]) -> Arc<Mutex<Vec<(String, Value)>>> {
    use base64::Engine as _;
    let bridge = f.kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    let document =
        json!({ "path": format!("Song.{}", f.kit.agent.prefix), "kit": f.kit.id, "dirty": true, "revision": 1, "capabilities": capabilities });
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let seen = Arc::clone(&calls);
    tokio::spawn(async move {
        let mut taken = std::collections::HashMap::<String, usize>::new();
        while let Some(message) = rx.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let (tool, arguments) = (message["params"]["tool"].as_str().unwrap_or_default(), &message["params"]["arguments"]);
            let mut reply = match (message["method"].as_str(), tool) {
                (Some("kit/documents"), _) => json!({ "result": { "documents": [document] } }),
                (_, "run") => {
                    let output = |name: &str| json!({ "id": name, "suggestedName": format!("Song - {name}.wav"), "mime": "audio/wav", "size": size });
                    let mut result = json!({ "outputs": [output("Drums"), output("Bass")] });
                    let params = &arguments["steps"][0]["params"];
                    if params["note"].is_string() {
                        result = json!({ "data": base64::engine::general_purpose::STANDARD.encode("abc"), "note": params["note"] });
                    }
                    json!({ "result": { "completed": [{ "command": "file.export", "changed": false, "result": result }], "saved": false } })
                }
                (_, "take_output") => {
                    let next = taken.entry(arguments["output"].as_str().unwrap().to_owned()).or_default();
                    let chunk = chunks.get(*next).copied().unwrap_or_default();
                    *next += 1;
                    json!({ "result": { "data": base64::engine::general_purpose::STANDARD.encode(chunk) } })
                }
                _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
            };
            if !tool.is_empty() {
                seen.lock().unwrap().push((tool.to_owned(), arguments.clone()));
            }
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });
    calls
}

/// What a kit says about the file it made (`note`, for example that the one sheet a CSV holds is
/// empty) reaches the agent, headless and from an open editor, for one file, several and one a page;
/// a kit that says nothing adds nothing.
#[tokio::test]
async fn what_the_kit_says_about_the_file_reaches_the_agent() {
    let said = "The sheet is empty; sheet:2 holds data.";
    for (name, outputs) in [("expnote", "1"), ("expnoteold", "unlisted")] {
        let f = Fixture::new(name, outputs);
        let calls: &[Value] = if outputs == "1" {
            &[json!({}), json!({ "stems": true }), json!({ "pages": "1-2" })]
        } else {
            &[json!({ "pages": "2" }), json!({ "pages": "1-2" })]
        };
        for (index, options) in calls.iter().enumerate() {
            let to = format!("out/{index}.{}", if options.get("pages").is_some() { "png" } else { "wav" });
            let plain = f.export(&to, options.clone()).await.unwrap_or_else(|error| panic!("{outputs} {options}: {error}"));
            assert!(plain.get("note").is_none(), "{outputs} {options}: {plain}");
            let mut noted = options.clone();
            noted["note"] = json!(said);
            let answer = f.export(&to, noted).await.unwrap_or_else(|error| panic!("{outputs} {options}: {error}"));
            assert_eq!(answer["note"], said, "{outputs} {options}: {answer}");
        }
        f.kits.shutdown().await;
    }
    let f = Fixture::new("expnotelive", "");
    editor(&f, &["outputs"], 3, &["abc"]);
    let input = json!({ "path": "Song.expnotelive", "to": "out/mix.wav", "options": { "note": said } });
    let answer = match tools::call(&f.kits, "expnotelive_export", &input).await {
        Some(Ok(answer)) => answer,
        Some(Err(error)) => panic!("{}", error.structured()),
        None => panic!("expnotelive_export is a kit tool"),
    };
    assert_eq!((&answer.output["note"], &answer.output["live"]), (&json!(said), &json!(true)));
    assert!(answer.summary.ends_with(said), "a client that shows only the text says it too: {}", answer.summary);
    f.kits.shutdown().await;
}

/// An agent writes an export's times in seconds, as every other time and as a search for exporting
/// lists them; the kit takes the ticks its export command declares. They reached the kit as they
/// were written, so the picture at 1 second was the one at tick 1, the first frame, and 1.5 was
/// refused.
#[tokio::test]
async fn an_exports_times_are_seconds() {
    let f = Fixture::new("exptimed", "timed");
    for (options, said) in [
        (json!({ "time": 1 }), "time 254016000000, timeSpan null"),
        (json!({ "time": 1.5 }), "time 381024000000, timeSpan null"),
        (json!({ "timeSpan": { "start": 0, "end": 0.5 } }), r#"time null, timeSpan {"end":127008000000,"start":0}"#),
        (json!({ "timeSpan": "all" }), r#"time null, timeSpan "all""#),
        (json!({}), "time null, timeSpan null"),
    ] {
        let answer = f.export("out/frame.png", options.clone()).await.unwrap_or_else(|error| panic!("{options}: {error}"));
        assert_eq!(answer["note"], said, "{options}: {answer}");
    }
    let before = f.written().len();
    for options in [json!({ "time": { "seconds": 1 } }), json!({ "time": "1.5" }), json!({ "time": 254_016_000_000u64 })] {
        let refused = f.export("out/frame.png", options.clone()).await.unwrap_err().to_string();
        assert!(refused.contains("options.time") && refused.contains("Nothing was exported"), "{options}: {refused}");
    }
    assert_eq!(f.written().len(), before, "a refused export writes nothing");
    f.kits.shutdown().await;
}

#[tokio::test]
async fn open_editor_hands_over_its_outputs_in_chunks() {
    let f = Fixture::new("explive", "");
    let calls = editor(&f, &["outputs"], 5, &["abc", "de"]);
    let answer = f.export("out/mix.wav", json!({ "stems": true })).await.unwrap();
    assert_eq!(paths(&answer), ["out/mix - Drums.wav", "out/mix - Bass.wav"]);
    assert_eq!((&answer["live"], &answer["bytes"]), (&json!(true), &json!(10)));
    assert_eq!(f.read("out/mix - Bass.wav"), b"abcde");
    let taken: Vec<Value> = calls.lock().unwrap().iter().filter(|(tool, _)| tool == "take_output").map(|(_, given)| given.clone()).collect();
    assert_eq!(taken, [json!({ "output": "Drums" }), json!({ "output": "Drums" }), json!({ "output": "Bass" }), json!({ "output": "Bass" })]);
    f.kits.shutdown().await;
}

#[tokio::test]
async fn open_editor_that_sends_too_little_or_lists_no_outputs_writes_nothing() {
    let f = Fixture::new("expshort", "");
    editor(&f, &["outputs"], 9, &["abc"]);
    let short = f.export("out/mix.wav", json!({ "stems": true })).await.unwrap_err();
    assert!(short.to_string().contains("has 9 bytes and sent 3"), "{short}");
    assert!(f.written().is_empty());
    f.kits.shutdown().await;

    let f = Fixture::new("expnone", "");
    let calls = editor(&f, &[], 3, &["abc"]);
    let refused = f.export("out/mix.wav", json!({ "stems": true })).await.unwrap_err();
    assert!(refused.to_string().contains("answered no `data`"), "{refused}");
    assert!(calls.lock().unwrap().iter().all(|(tool, _)| tool != "take_output"), "never asked of an editor that does not list it");
    assert!(f.written().is_empty());
    f.kits.shutdown().await;
}
