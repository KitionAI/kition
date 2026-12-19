// Copied from kition-sdk crates/kition-kdm/tests/reproducible_ids.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A document created by the same steps in a reproducible build (the `reproducible-ids` feature,
//! which this crate's tests enable, and `KITION_REPRODUCIBLE_IDS` set, as a showcase sample or a
//! gating test is built) saves the same bytes: new document ids, actors and object ids are counted
//! from the seed instead of drawn at random. `SOURCE_DATE_EPOCH` alone, which hosts pass to every
//! kit, leaves them random. Each build runs in a process of its own: this test starts itself
//! several times.

mod common;

use std::path::PathBuf;
use std::process::Command;

use common::{fields, person, schema};
use kition_kdm::{ActorId, DocId, KdmState};
use serde_json::json;

const OUT: &str = "KITION_KDM_REPRODUCIBLE_OUT";

/// The document's snapshot followed by its changes after its creation: both are the same bytes.
fn build() -> Vec<u8> {
    let mut kdm_state = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
    let created = kdm_state.version();
    kdm_state
        .transact(&person(), |tx| {
            let page = tx.create("Page", fields(json!({ "title": "One" })))?;
            let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 1, "y": 2 })))?;
            tx.list_insert(&page, "shapes", 0, &shape)?;
            Ok(())
        })
        .unwrap();
    [kdm_state.snapshot().unwrap(), kdm_state.export_changes(&created).unwrap()].join(&b'\n')
}

/// The child's half: builds the document into the file `OUT` names (nothing without it).
#[test]
fn child_builds_a_document() {
    if let Ok(path) = std::env::var(OUT) {
        std::fs::write(path, build()).unwrap();
    }
}

const SEED: &str = "KITION_REPRODUCIBLE_IDS";

fn build_in_a_process(path: &PathBuf, env: &[(&str, &str)]) -> Vec<u8> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "child_builds_a_document", "--test-threads=1", "--quiet"])
        .env(OUT, path)
        .env_remove("SOURCE_DATE_EPOCH")
        .env_remove(SEED);
    for (name, value) in env {
        command.env(name, value);
    }
    assert!(command.status().unwrap().success(), "the child build failed");
    std::fs::read(path).unwrap()
}

#[test]
fn the_same_steps_save_the_same_bytes_in_a_reproducible_build() {
    let dir = std::env::temp_dir().join(format!("kition-kdm-reproducible-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = build_in_a_process(&dir.join("0"), &[(SEED, "1794182400")]);
    for build in 1..3 {
        let again = build_in_a_process(&dir.join(build.to_string()), &[(SEED, "1794182400")]);
        assert!(first == again, "build {build} saved other bytes");
    }
    // Without the seed, ids stay random: two builds differ.
    let a = build_in_a_process(&dir.join("random-a"), &[]);
    let b = build_in_a_process(&dir.join("random-b"), &[]);
    assert!(a != b, "random ids outside a reproducible build");
    std::fs::remove_dir_all(&dir).ok();
}

/// The object ids of a build's snapshot (its first part), in the order the file lists them.
fn object_ids(saved: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(saved);
    let snapshot = text.split("\n}}\n").next().unwrap_or_default();
    snapshot.lines().skip(1).filter_map(|line| line.strip_prefix('"')?.split_once("\":").map(|(id, _)| id.to_owned())).collect()
}

/// A reproducible build mints its object ids in the compact form (owner, 2026-12-17): the same
/// counted values as before, written as 22 base-62 digits.
#[test]
fn a_reproducible_build_mints_the_same_compact_ids_for_the_same_seed() {
    let dir = std::env::temp_dir().join(format!("kition-kdm-compact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = build_in_a_process(&dir.join("0"), &[(SEED, "1794182400")]);
    std::fs::remove_dir_all(&dir).ok();
    let ids = object_ids(&saved);
    assert_eq!(ids, ["3NIxJWyMRVllZgiK8n89XK", "3hzj0WOUK6lnWU6lwGNZxC"], "{}", String::from_utf8_lossy(&saved));
    for id in &ids {
        assert!(kition_kdm::ObjectId::is_minted_form(id) && id.len() == 22, "{id}");
    }
}

/// A host passes `SOURCE_DATE_EPOCH` to every kit it launches (for timestamps): two kit processes
/// started with the same epoch still mint different ids.
#[test]
fn source_date_epoch_alone_leaves_ids_random() {
    let dir = std::env::temp_dir().join(format!("kition-kdm-epoch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = build_in_a_process(&dir.join("a"), &[("SOURCE_DATE_EPOCH", "1794182400")]);
    let b = build_in_a_process(&dir.join("b"), &[("SOURCE_DATE_EPOCH", "1794182400")]);
    assert!(a != b, "SOURCE_DATE_EPOCH made two processes mint the same ids");
    std::fs::remove_dir_all(&dir).ok();
}
