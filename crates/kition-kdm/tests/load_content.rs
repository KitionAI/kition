// Copied from kition-sdk crates/kition-kdm/tests/load_content.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `KdmState::load_content` reads the content of a person's file (data model 7.4): what
//! `KdmState::load` makes of the same content, except that a host's snapshot is refused (C10) with an
//! error of its own, which a kit can tell from damaged bytes, another kit's document and a newer one.

use std::sync::Arc;

use kition_kdm::{ActorId, KdmError, KdmState, Schema};

fn schema() -> Arc<Schema> {
    Arc::new(Schema::parse(include_str!("fixtures/content/schema.json")).expect("content schema parses"))
}

fn actor() -> ActorId {
    ActorId::from_u64(3).expect("actor")
}

const BOARD: &str = include_str!("fixtures/content/board.content.json");
const SNAPSHOT: &str = include_str!("fixtures/content/snapshot.content.json");

fn refused(bytes: &str) -> KdmError {
    KdmState::load_content(schema(), bytes.as_bytes(), actor()).err().unwrap_or_else(|| panic!("opened as a file: {bytes}"))
}

/// `snapshot` with its header's `version` moved to the end: the keys' order says nothing (C15).
fn version_last(snapshot: &str) -> String {
    let start = snapshot.find("\"version\":").expect("a snapshot has a version");
    let end = start + snapshot[start..].find('}').expect("the version ends") + 1;
    let version = &snapshot[start..end];
    let rest = format!("{}{}", &snapshot[..start], &snapshot[end + 1..]);
    let body = rest.trim_end().strip_suffix('}').expect("the document ends").to_owned();
    format!("{body},{version}}}\n")
}

#[test]
fn a_files_content_opens_as_load_opens_it() {
    let file = KdmState::load_content(schema(), BOARD.as_bytes(), actor()).expect("the content opens");
    let loaded = KdmState::load(schema(), BOARD.as_bytes(), actor()).expect("the content loads");
    assert_eq!(file.doc_id(), loaded.doc_id());
    assert_eq!(file.state_json().expect("state"), loaded.state_json().expect("state"));
    assert_eq!(file.content_snapshot().expect("content"), BOARD.as_bytes());
    // A new line of changes at each opening, as every opening of a file starts.
    let again = KdmState::load_content(schema(), BOARD.as_bytes(), actor()).expect("the content opens");
    assert!(!file.version().includes(&again.version()), "two openings share no line of changes");
    assert!(!file.can_undo());
}

#[test]
fn a_file_holding_a_hosts_snapshot_is_refused_with_its_own_error() {
    // The stored state stays readable as one; only a file may not hold it.
    let stored = KdmState::load(schema(), SNAPSHOT.as_bytes(), actor()).expect("a stored state");
    assert_eq!(stored.snapshot().expect("snapshot"), SNAPSHOT.as_bytes());
    let moved = version_last(SNAPSHOT);
    assert!(KdmState::load(schema(), moved.as_bytes(), actor()).is_ok(), "the same snapshot: {moved}");
    for held in [SNAPSHOT, &moved] {
        assert_eq!(refused(held), KdmError::HostSnapshot);
    }
    assert!(KdmError::HostSnapshot.to_string().contains("host's snapshot"));
}

#[test]
fn a_snapshot_naming_a_missing_object_is_a_snapshot_and_a_file_naming_one_is_damaged() {
    // A snapshot may name a deleted object (C13), so it loads as a stored state.
    let page = "\"pages\":[";
    let dangling = |text: &str| {
        let changed = text.replacen(page, "\"pages\":[\"0000000000000000000001\",", 1);
        assert_ne!(changed, text, "the fixture has a list of pages");
        changed
    };
    let header = "\"schemaVersion\":";
    let version = "\"version\":{\"lineage\":\"0193a5c4-0000-7000-8000-0000000000ff\",\"seq\":42},\"schemaVersion\":";
    let snapshot = dangling(&BOARD.replacen(header, version, 1));
    assert!(KdmState::load(schema(), snapshot.as_bytes(), actor()).is_ok(), "a stored state may name it");
    assert_eq!(refused(&snapshot), KdmError::HostSnapshot);
    assert!(matches!(refused(&dangling(BOARD)), KdmError::Encoding(_)));
}

#[test]
fn a_damaged_file_another_kits_and_a_newer_one_are_refused_as_that_with_a_version_or_without() {
    for text in [BOARD, SNAPSHOT] {
        let cut = &text[..text.len() / 2];
        assert!(matches!(refused(cut), KdmError::Encoding(_)), "cut short");
        assert!(matches!(refused(&text.replacen("\"kit\":\"", "\"kit\":\"other.", 1)), KdmError::Schema(_)), "another kit");
        let newer = text.replacen("\"schemaVersion\":", "\"schemaVersion\":9", 1);
        assert!(matches!(refused(&newer), KdmError::NewerSchema { .. }), "a newer schema");
    }
    let null = SNAPSHOT.replacen("\"version\":{", "\"version\":null,\"was\":{", 1);
    assert!(matches!(refused(&null), KdmError::Encoding(_)), "an unknown key");
}
