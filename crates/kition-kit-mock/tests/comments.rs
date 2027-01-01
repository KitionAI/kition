// Copied from kition-sdk crates/kition-kit-mock/tests/comments.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The contract of the seven comment commands on a kit's process, driven as a host drives it.
use std::time::Duration;

use kition_kit::comments::Role;
use kition_kit::testing::{CommentCaller, CommentKit, CommentPlace, CommentPlaces, CommentRefusal, Orphan, Selected, check_comments};
use kition_kit_host::{ClientError, HeadlessKit, LaunchOptions};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

const LIMIT: Duration = Duration::from_secs(30);
const FILE: &str = "shapes.mocktext";

/// A document open in a kit process of its own.
struct Mock {
    runtime: Runtime,
    kit: Option<HeadlessKit>,
    /// The workspace, and beside it the file that says what the person may do.
    folder: tempfile::TempDir,
    id: String,
}

/// A command's refusal, with the reason of the error's data as its code.
fn refused(error: ClientError) -> CommentRefusal {
    let data = |key: &str| error.rpc().and_then(|rpc| rpc.data.as_ref()?.get(key)?.as_str().map(str::to_owned));
    let engine = CommentRefusal::new(data("detail").unwrap_or_default(), &data("reason").unwrap_or_default().replace('_', "-"));
    CommentRefusal { words: said(error), ..engine }
}

fn said(error: ClientError) -> String {
    match error.rpc() {
        Some(rpc) => format!("{} {}", rpc.message, rpc.data.clone().unwrap_or_default()),
        None => error.to_string(),
    }
}

impl Mock {
    fn new() -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|error| error.to_string())?;
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        let workspace = folder.path().join("workspace");
        std::fs::create_dir(&workspace).map_err(|error| error.to_string())?;
        let mut options = LaunchOptions::new(env!("CARGO_BIN_EXE_kition-kit-mock"));
        options.workspace = Some(workspace);
        options.env.extend([
            ("KITION_KIT_MOCK_ORDER".into(), "list".into()),
            ("KITION_KIT_MOCK_COMMENTS".into(), "shared".into()),
            ("KITION_KIT_MOCK_COMMENT_ROLE".into(), folder.path().join("role").into()),
        ]);
        let kit = runtime.block_on(HeadlessKit::launch(options)).map_err(said)?;
        let state = runtime.block_on(kit.create(FILE, "mock.text", LIMIT)).map_err(said)?;
        let id = state["documentId"].as_str().unwrap_or_default().to_owned();
        Ok(Self { runtime, kit: Some(kit), folder, id })
    }

    fn kit(&self) -> Result<&HeadlessKit, String> {
        self.kit.as_ref().ok_or_else(|| "the kit is gone".to_owned())
    }

    fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.runtime.block_on(self.kit()?.request(method, params, LIMIT)).map_err(said)
    }
}

impl CommentKit for Mock {
    fn places(&mut self) -> Result<CommentPlaces, String> {
        Ok(CommentPlaces {
            anchor: CommentPlace::new(json!({ "ids": ["circle"] })),
            elsewhere: CommentPlace::new(json!({ "ids": ["square"] })),
            orphan: Orphan::After(vec![("shape.delete".to_owned(), json!({ "id": "circle" }))]),
        })
    }

    fn run(&mut self, caller: CommentCaller, command: &str, params: Value) -> Result<Value, CommentRefusal> {
        let origin = match caller {
            CommentCaller::Agent => "agent",
            CommentCaller::Person => "user",
        };
        let call = json!({ "documentId": self.id, "command": command, "params": params, "origin": origin });
        let kit = self.kit().map_err(|error| CommentRefusal::new(error, "stopped"))?;
        Ok(self.runtime.block_on(kit.request("command.execute", call, LIMIT)).map_err(refused)?["result"].clone())
    }

    fn describe(&mut self) -> Result<Option<Value>, String> {
        self.request("model.describe", json!({ "documentId": self.id })).map(Some)
    }

    fn batch(&mut self, ops: Value) -> Result<Value, CommentRefusal> {
        let call = json!({ "documentId": self.id, "ops": ops, "origin": { "kind": "agent", "principal": "person:local" } });
        let kit = self.kit().map_err(|error| CommentRefusal::new(error, "stopped"))?;
        self.runtime.block_on(kit.request("model.batch", call, LIMIT)).map_err(|error| {
            let code = error.rpc().and_then(|rpc| rpc.data.as_ref()?["model"]["code"].as_str().map(str::to_owned));
            CommentRefusal { code: code.unwrap_or_default(), words: said(error) }
        })
    }

    fn state(&mut self) -> Result<Value, String> {
        let open = self.request("file.list", json!({}))?;
        let documents = open["documents"].as_array().ok_or_else(|| format!("no documents in {open}"))?;
        documents.iter().find(|state| state["documentId"] == self.id.as_str()).cloned().ok_or_else(|| format!("{} is not open", self.id))
    }

    fn select(&mut self, _place: &CommentPlace) -> Result<Selected, String> {
        Ok(Selected::Never("a page of the mock kit has no selection"))
    }

    fn set_role(&mut self, role: Role) -> Result<(), String> {
        std::fs::write(self.folder.path().join("role"), role.as_str()).map_err(|error| error.to_string())
    }

    fn reopen(&mut self) -> Result<(), String> {
        self.request("file.save", json!({ "documentId": self.id }))?;
        self.request("file.close", json!({ "documentId": self.id }))?;
        let state = self.runtime.block_on(self.kit()?.open(FILE, false, LIMIT)).map_err(said)?;
        self.id = state["documentId"].as_str().ok_or("the file did not open again")?.to_owned();
        Ok(())
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        if let Some(kit) = self.kit.take() {
            self.runtime.block_on(kit.shutdown(LIMIT));
        }
    }
}

#[test]
fn an_agents_comments_keep_the_contract_over_the_process_protocol() {
    check_comments(Mock::new).unwrap_or_else(|failures| panic!("{failures:#?}"));
}
