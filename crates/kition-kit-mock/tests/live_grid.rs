// Copied from kition-sdk crates/kition-kit-mock/tests/live_grid.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Exercise the grid fixture through the same process protocol as a host.
use std::time::Duration;

use kition_kit_host::{HeadlessKit, LaunchOptions};
use serde_json::json;

#[tokio::test]
async fn remote_row_changes_move_the_held_cell_and_its_open_editor() {
    let workspace = tempfile::tempdir().unwrap();
    let mut options = LaunchOptions::new(env!("CARGO_BIN_EXE_kition-kit-mock"));
    options.workspace = Some(workspace.path().to_owned());
    options.env.extend([("KITION_KIT_MOCK_SCHEMA".into(), "grid".into()), ("KITION_KIT_MOCK_KDM_STATE".into(), "full".into())]);
    let kit = HeadlessKit::launch(options).await.unwrap();
    let limit = Duration::from_secs(10);
    let rpc = |method, params| kit.request(method, params, limit);
    let writer = kit.create("grid.mocktext", "mock.text", limit).await.unwrap()["documentId"].clone();
    let snapshot = rpc("model.export", json!({"documentId":writer})).await.unwrap()["changes"].clone();
    let reader = rpc("model.open", json!({"snapshot":snapshot})).await.unwrap()["documentId"].clone();
    for doc in [&reader, &writer] {
        rpc("model.liveStart", json!({"documentId":doc, "seq":0})).await.unwrap();
    }
    let sheet = rpc("model.describe", json!({"documentId":writer})).await.unwrap()["rootId"].clone();
    let state = |row| {
        let rect = json!({"scope":sheet, "rows":[row,row+1], "cols":[1,2]});
        json!({"held":rect,"editRange":rect,"draft":"unfinished","caret":2})
    };
    rpc("context.restore", json!({"documentId":reader,"state":state(1)})).await.unwrap();
    let make = json!({"op":"create","type":"Line","in":"root.rows"});
    let made = rpc("model.batch", json!({"documentId":writer,"ops":[make]})).await.unwrap();
    let row = made["results"][0].as_str().unwrap();
    for (seq, kind, held) in [(1, "insert", 2), (2, "delete", 1)] {
        if seq == 2 {
            rpc("model.batch", json!({"documentId":writer,"ops":[{"op":"delete","target":row}]})).await.unwrap();
        }
        let batch = rpc("model.liveExport", json!({"documentId":writer})).await.unwrap();
        assert_eq!(batch["axisMoves"], json!([{"scope":sheet,"axis":"rows","at":0,"count":1,"kind":kind}]));
        rpc("model.liveAccept", json!({"documentId":writer,"seq":seq,"changes":batch["changes"]})).await.unwrap();
        let mut receive = batch;
        receive["documentId"] = reader.clone();
        receive["seq"] = json!(seq);
        rpc("model.liveReceive", receive.clone()).await.unwrap();
        assert!(rpc("model.liveReceive", receive).await.is_err());
        assert_eq!(rpc("context.get", json!({"documentId":reader})).await.unwrap()["state"], state(held));
    }
    assert_eq!(rpc("model.liveExport", json!({"documentId":writer})).await.unwrap(), json!({"changes":""}));
    kit.shutdown(limit).await;
}
