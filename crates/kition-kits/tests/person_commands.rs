// Copied from kition-sdk crates/kition-kits/tests/person_commands.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A search of `<prefix>_commands` that finds only what the kit keeps for a person
//! (`agent.editorOnly`) says so, with what an agent uses instead. Those commands are never listed, so
//! the search answered the closest by spelling, which have nothing to do with the words: an agent took
//! it that the kit cannot do the thing. And the refusal of one that has no such call does not read
//! "use nothing yet: ...".
//!
//! Case: `regressions/issue-search-names-the-editors-commands`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

const NOTHING_YET: &str = "nothing yet: an agent takes no text away (text)";

struct Fixture {
    kits: KitManager,
    file: String,
    prefix: &'static str,
    _dir: tempfile::TempDir,
}

/// The mock kit as `kit.<name>`, which keeps two of its commands for a person: `text.clear` ("Clear",
/// "Removes all text."), for which an agent has nothing, and `text.insert` ("Insert text").
fn fixture(name: &'static str) -> Fixture {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": name }],
        "agent": {
            "prefix": name, "tools": "document",
            "editorOnly": { "text.clear": NOTHING_YET, "text.insert": "text.append {text}", "text.append#at": "nothing: text goes to the end" }
        },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-mock.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nKITION_KIT_MOCK_TEXT_INSERT=1 KITION_KIT_MOCK_AS=kit.{name}:{name} exec '{}' \"$@\"\n", mock.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let file = format!("a.{name}");
    std::fs::write(dir.path().join(&file), "hello").unwrap();
    Fixture { kits: KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))]), file, prefix: name, _dir: dir }
}

impl Fixture {
    /// The summary and the answer of a search for `query`.
    async fn search(&self, query: &str) -> (String, Value) {
        let input = json!({ "path": self.file, "query": query });
        match tools::call(&self.kits, &format!("{}_commands", self.prefix), &input).await {
            Some(Ok(answer)) => (answer.summary, answer.output),
            Some(Err(error)) => panic!("{query}: {}", error.message),
            None => panic!("no such tool"),
        }
    }

    async fn refusal(&self, step: Value) -> Value {
        let input = json!({ "path": self.file, "steps": [step] });
        match tools::call(&self.kits, &format!("{}_run", self.prefix), &input).await {
            Some(Err(error)) => error.structured()["error"].clone(),
            Some(Ok(answer)) => panic!("it ran: {}", answer.output),
            None => panic!("no such tool"),
        }
    }
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array().into_iter().flatten().filter_map(|row| row["id"].as_str()).collect()
}

#[tokio::test]
async fn a_search_that_finds_only_the_editors_commands_says_so() {
    let f = fixture("pcfind");
    // By its id, by a word of its id, by words of its description.
    for query in ["text.clear", "clear", "removes all"] {
        let (summary, answer) = f.search(query).await;
        assert_eq!(answer["editorOnly"], json!([{ "id": "text.clear", "title": "Clear", "instead": NOTHING_YET }]), "{query}: {answer}");
        assert!(
            summary.starts_with(&format!("`text.clear` is the editor's, not an agent's command. For an agent there is {NOTHING_YET}.\n")),
            "{query}: {summary}"
        );
        assert!(!ids(&answer["commands"]).contains(&"text.clear"), "{query}: still not listed: {answer}");
    }
    // Every word of it, where what an agent runs has only one of them.
    let (summary, answer) = f.search("insert text").await;
    assert_eq!(ids(&answer["editorOnly"]), ["text.insert"], "{answer}");
    assert!(summary.starts_with("`text.insert` is the editor's, not an agent's command: use text.append {text}.\n"), "{summary}");
    assert_eq!(ids(&answer["commands"]), ["text.append"], "{answer}");
    f.kits.shutdown().await;
}

#[tokio::test]
async fn a_search_an_agents_command_answers_names_no_other() {
    let f = fixture("pcquiet");
    for query in ["text", "append", "text.append", "qqq", ""] {
        let (summary, answer) = f.search(query).await;
        assert!(answer.get("editorOnly").is_none() && !summary.contains("the editor's"), "{query}: {summary} {answer}");
    }
    f.kits.shutdown().await;
}

#[tokio::test]
async fn a_refusal_with_nothing_to_use_instead_says_there_is_nothing() {
    let f = fixture("pcrefuse");
    let refused = f.refusal(json!({ "command": "text.clear" })).await;
    assert_eq!(refused["code"], "unknown-command", "{refused}");
    assert_eq!(
        refused["message"],
        format!("step 0: `text.clear` is the editor's, not an agent's command. For an agent there is {NOTHING_YET}. Nothing was run.")
    );
    let refused = f.refusal(json!({ "command": "text.insert", "params": { "at": 0, "text": "a" } })).await;
    assert_eq!(refused["message"], "step 0: `text.insert` is the editor's, not an agent's command: use text.append {text}. Nothing was run.");
    let refused = f.refusal(json!({ "command": "text.append", "params": { "text": "a", "at": 0 } })).await;
    assert_eq!(
        refused["message"],
        "step 0: `at` of `text.append` is the editor's, not an agent's parameter. For an agent there is nothing: text goes to the end. Nothing was run."
    );
    f.kits.shutdown().await;
}
