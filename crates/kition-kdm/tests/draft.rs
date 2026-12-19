// Copied from kition-sdk crates/kition-kdm/tests/draft.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Drafts (standard 2.0 A12 to A15): a fork edited apart from the live KDM state, compared, and
//! merged back as one undo step, or discarded.

mod common;

use common::{fields, page_with_shape, person, schema};
use kition_kdm::diff::diff_states;
use kition_kdm::{ActorId, DocId, KdmError, KdmState, Origin, UndoScope};
use serde_json::json;

fn actor(n: u64) -> ActorId {
    ActorId::from_u64(n).expect("actor")
}

fn agent() -> Origin {
    Origin::agent("user:test").with_label("Merged the agent's draft")
}

fn live() -> KdmState {
    KdmState::create(schema(), DocId::new(), actor(1)).expect("create")
}

#[test]
fn a_fork_holds_the_document_and_edits_apart() {
    let mut live = live();
    let (page, shape) = page_with_shape(&mut live);
    let mut draft = live.fork(actor(9)).expect("fork");
    assert_eq!(draft.state_json().expect("state"), live.state_json().expect("state"));
    assert_eq!(draft.actor(), actor(9));
    assert!(!draft.can_undo(), "a draft starts with no undo history");
    draft.transact(&Origin::agent("user:test"), |tx| tx.set(&shape, "x", json!(99))).expect("edit");
    draft.transact(&Origin::agent("user:test"), |tx| tx.set(&page, "title", json!("Draft"))).expect("edit");
    assert_eq!(live.get(&shape, "x").expect("x"), json!(10), "the live document is untouched");
    assert_eq!(draft.get(&shape, "x").expect("x"), json!(99));
}

#[test]
fn fork_at_starts_from_an_earlier_version_and_refuses_a_later_one() {
    let mut live = live();
    let (page, _) = page_with_shape(&mut live);
    let base = live.version();
    live.transact(&person(), |tx| tx.set(&page, "title", json!("Later"))).expect("edit");
    let draft = live.fork_at(&base, actor(9)).expect("fork");
    assert_eq!(draft.get(&page, "title").expect("title"), json!("One"));
    let ahead = draft.version();
    let other = live.fork(actor(10)).expect("fork");
    let mut moved = other;
    moved.transact(&person(), |tx| tx.set(&page, "title", json!("Elsewhere"))).expect("edit");
    let error = live.fork_at(&moved.version(), actor(11)).err().expect("refused");
    assert!(matches!(error, KdmError::InvalidValue { .. }), "{error:?}");
    assert!(live.version().includes(&ahead));
}

#[test]
fn a_merge_is_one_undo_step() {
    let mut live = live();
    let (page, shape) = page_with_shape(&mut live);
    let base = live.version();
    let mut draft = live.fork(actor(9)).expect("fork");
    let added = draft
        .transact(&Origin::agent("user:test"), |tx| {
            let added = tx.create("Shape", fields(json!({ "kind": "ellipse", "x": 1, "y": 2 })))?;
            tx.list_insert(&page, "shapes", 1, &added)?;
            tx.text_insert(&added, "label", 0, "Hello")?;
            Ok(added)
        })
        .expect("edit");
    draft.transact(&Origin::agent("user:test"), |tx| tx.set(&shape, "x", json!(42))).expect("edit");
    draft.transact(&Origin::agent("user:test"), |tx| tx.set(&page, "title", json!("Drafted"))).expect("edit");
    let changes = draft.export_changes(&base).expect("export");

    let mut follower = live.fork(actor(4)).expect("fork");
    let before = live.state_json().expect("state");
    let preview = live.merged_state(&changes).expect("preview");
    assert_eq!(live.state_json().expect("state"), before, "a preview changes nothing");
    live.take_changed();
    let merged = live.merge_changes(&changes, &agent()).expect("merge");
    let changed = &merged.objects;
    assert!(changed.contains(&added) && changed.contains(&shape) && changed.contains(&page), "{changed:?}");
    assert_eq!(merged.scope, Some(UndoScope::Person), "the agent's draft is the person's step");
    assert_eq!(live.state_json().expect("state"), preview);
    assert_eq!(live.state_json().expect("state"), draft.state_json().expect("state"));
    assert_eq!(live.list(&page, "shapes").expect("list").len(), 2);
    assert_eq!(live.text(&added, "label").expect("text"), "Hello");

    // Undo takes the whole merge back in one step, and redo brings it back.
    assert!(live.undo().expect("undo").is_done());
    assert_eq!(live.state_json().expect("state"), before);
    assert!(live.redo().expect("redo").is_done());
    assert_eq!(live.state_json().expect("state"), preview);
    assert!(live.undo().expect("undo").is_done());
    // The person's own edit before the draft is the next step.
    assert!(live.undo().expect("undo").is_done());
    assert!(!live.exists(&page));

    // A KDM state that syncs with this one gets the merge as ordinary changes. (Never the draft's
    // own changes as well: a KDM state holding both would show the draft's effects twice.)
    assert!(live.redo().expect("redo").is_done() && live.redo().expect("redo").is_done());
    follower.import_changes(&live.export_changes(&follower.version()).expect("export")).expect("import");
    assert_eq!(follower.state_json().expect("state"), live.state_json().expect("state"));
}

#[test]
fn discarding_a_draft_leaves_the_live_document_untouched() {
    let mut live = live();
    let (_, shape) = page_with_shape(&mut live);
    let before = (live.version(), live.state_json().expect("state"), live.can_undo());
    {
        let mut draft = live.fork(actor(9)).expect("fork");
        draft.transact(&Origin::agent("user:test"), |tx| tx.delete(&shape)).expect("edit");
        // Discard: the draft is dropped, nothing is exported.
    }
    assert_eq!((live.version(), live.state_json().expect("state"), live.can_undo()), before);
    assert!(live.exists(&shape));
}

#[test]
fn live_edits_made_during_a_draft_survive_its_merge_and_its_undo() {
    let mut live = live();
    let (page, shape) = page_with_shape(&mut live);
    live.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "ab")).expect("edit");
    let base = live.version();
    let mut draft = live.fork(actor(9)).expect("fork");
    draft.transact(&Origin::agent("user:test"), |tx| tx.text_insert(&shape, "label", 2, "Z")).expect("draft text");
    draft.transact(&Origin::agent("user:test"), |tx| tx.set(&shape, "x", json!(42))).expect("draft x");

    // Meanwhile the person moves the shape vertically, and a collaborator renames the page: other
    // fields than the draft's.
    live.transact(&person(), |tx| tx.set(&shape, "y", json!(7))).expect("live y");
    let mut collaborator = KdmState::load(schema(), &live.snapshot().expect("snapshot"), actor(5)).expect("load");
    collaborator.transact(&person(), |tx| tx.set(&page, "title", json!("Theirs"))).expect("collaborator");
    live.import_changes(&collaborator.export_changes(&live.version()).expect("export")).expect("import");

    let changes = draft.export_changes(&base).expect("export");
    live.merge_changes(&changes, &agent()).expect("merge");
    assert_eq!(live.text(&shape, "label").expect("text"), "abZ");
    assert_eq!(live.get(&shape, "x").expect("x"), json!(42));
    assert_eq!(live.get(&shape, "y").expect("y"), json!(7));
    assert_eq!(live.get(&page, "title").expect("title"), json!("Theirs"));

    // Undoing the merge keeps everyone else's edits, including a later one to the same object.
    live.import_changes(&{
        let mut later = KdmState::load(schema(), &live.snapshot().expect("snapshot"), actor(8)).expect("load");
        later.transact(&person(), |tx| tx.set(&shape, "fill", json!("red"))).expect("later");
        later.export_changes(&live.version()).expect("export")
    })
    .expect("import");
    assert!(live.undo().expect("undo").is_done());
    assert_eq!(live.text(&shape, "label").expect("text"), "ab");
    assert_eq!(live.get(&shape, "x").expect("x"), json!(10));
    assert_eq!(live.get(&shape, "y").expect("y"), json!(7));
    assert_eq!(live.get(&shape, "fill").expect("fill"), json!("red"));
    assert_eq!(live.get(&page, "title").expect("title"), json!("Theirs"));
}

/// A draft and the live document that both changed one field of one object since the draft was
/// made cannot be merged (positions in a text both edited would land in the wrong place): the
/// merge is refused as stale, names the field, and changes nothing. So is a draft that changed an
/// object the document deleted since.
#[test]
fn a_merge_refuses_a_field_both_sides_changed_and_changes_nothing() {
    let mut live = live();
    let (page, shape) = page_with_shape(&mut live);
    live.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "ab")).expect("edit");
    let base = live.version();
    let mut draft = live.fork(actor(9)).expect("fork");
    draft.transact(&Origin::agent("user:test"), |tx| tx.text_insert(&shape, "label", 2, "Z")).expect("draft text");
    live.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "12")).expect("live text");
    let before = (live.version(), live.state_json().expect("state"), live.can_redo());
    let error = live.merge_changes(&draft.export_changes(&base).expect("export"), &agent()).expect_err("conflict");
    assert!(matches!(&error, KdmError::Stale(message) if message.contains(&format!("{shape}.label"))), "{error:?}");
    assert!(live.merged_state(&draft.export_changes(&base).expect("export")).is_err());
    assert_eq!((live.version(), live.state_json().expect("state"), live.can_redo()), before);

    let mut other = live.fork(actor(10)).expect("fork");
    let since = other.version();
    other.transact(&Origin::agent("user:test"), |tx| tx.set(&shape, "x", json!(1))).expect("draft x");
    live.transact(&person(), |tx| {
        tx.list_remove(&page, "shapes", 0)?;
        tx.delete(&shape)
    })
    .expect("delete");
    let error = live.merge_changes(&other.export_changes(&since).expect("export"), &agent()).expect_err("deleted");
    assert!(matches!(&error, KdmError::Stale(message) if message.contains("deleted")), "{error:?}");
}

#[test]
fn a_merge_refuses_changes_it_cannot_take_and_changes_nothing() {
    let mut live = live();
    let (page, _) = page_with_shape(&mut live);
    let before = (live.version(), live.state_json().expect("state"));
    let other = KdmState::create(schema(), DocId::new(), actor(2)).expect("create");
    let error = live.merge_changes(&other.export_changes(&kition_kdm::Version::empty()).expect("export"), &agent()).expect_err("other document");
    assert!(matches!(error, KdmError::WrongDocument { .. }), "{error:?}");
    // Changes made on top of something this KDM state lacks.
    let mut ahead = live.fork(actor(9)).expect("fork");
    ahead.transact(&person(), |tx| tx.set(&page, "title", json!("A"))).expect("edit");
    let gap = ahead.version();
    ahead.transact(&person(), |tx| tx.set(&page, "title", json!("B"))).expect("edit");
    let error = live.merge_changes(&ahead.export_changes(&gap).expect("export"), &agent()).expect_err("pending");
    assert!(matches!(error, KdmError::Stale(_)), "{error:?}");
    assert!(live.merge_changes(b"not a kdm export", &agent()).is_err());
    assert_eq!((live.version(), live.state_json().expect("state")), before);
    // An empty draft merges to nothing, with no undo step.
    let empty = live.fork(actor(10)).expect("fork");
    let merged = live.merge_changes(&empty.export_changes(&live.version()).expect("export"), &agent()).expect("merge");
    assert!(merged.objects.is_empty());
    assert_eq!(merged.scope, None, "no step recorded");
    assert_eq!(live.version(), before.0);
}

#[test]
fn the_comparison_lists_created_changed_and_deleted_objects_and_texts() {
    let mut live = live();
    let (page, shape) = page_with_shape(&mut live);
    let other = live
        .transact(&person(), |tx| {
            let other = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
            tx.list_insert(&page, "shapes", 1, &other)?;
            tx.text_insert(&shape, "label", 0, "Old")?;
            Ok(other)
        })
        .expect("edit");
    let base = live.version();
    let mut draft = live.fork(actor(9)).expect("fork");
    let added = draft
        .transact(&Origin::agent("user:test"), |tx| {
            let added = tx.create("Shape", fields(json!({ "kind": "ellipse", "x": 5, "y": 6 })))?;
            tx.list_insert(&page, "shapes", 0, &added)?;
            tx.text_insert(&added, "label", 0, "New")?;
            tx.text_delete(&shape, "label", 0, 3)?;
            tx.text_insert(&shape, "label", 0, "Renamed")?;
            tx.set(&shape, "x", json!(11))?;
            tx.list_remove(&page, "shapes", 2)?;
            tx.delete(&other)?;
            Ok(added)
        })
        .expect("edit");
    let summary = diff_states(&live.state_json().expect("state"), &live.merged_state(&draft.export_changes(&base).expect("export")).expect("merged"));
    assert_eq!(summary.created.len(), 1);
    assert_eq!(summary.created[0].id, added.to_string());
    assert_eq!(summary.created[0].ty, "Shape");
    assert_eq!(summary.created[0].fields, ["kind", "label", "x", "y"]);
    assert_eq!(summary.deleted.len(), 1);
    assert_eq!(summary.deleted[0].id, other.to_string());
    let changed: Vec<(&str, Vec<&str>)> =
        summary.changed.iter().map(|change| (change.ty.as_str(), change.fields.iter().map(String::as_str).collect())).collect();
    assert!(changed.contains(&("Page", vec!["shapes"])), "{changed:?}");
    assert!(changed.contains(&("Shape", vec!["label", "x"])), "{changed:?}");
    let texts: Vec<(&str, &str, &str)> = summary.texts.iter().map(|text| (text.field.as_str(), text.before.as_str(), text.after.as_str())).collect();
    assert!(texts.contains(&("label", "Old", "Renamed")) && texts.contains(&("label", "", "New")), "{texts:?}");
    assert!(!summary.is_empty());
    assert_eq!(summary.to_json()["created"][0]["type"], "Shape");
    assert!(diff_states(&live.state_json().expect("state"), &live.state_json().expect("state")).is_empty());
}

/// The kit's repair of a merged state is part of the merge's one change and undo step (data model
/// 6.6, D9): one undo gives back the exact state before the merge, one redo the exact repaired
/// state; a repair that fails refuses the merge, which changes nothing.
#[test]
fn a_merges_repair_joins_its_change_and_undo_step() {
    let mut live = KdmState::create(schema(), DocId::new(), actor(1)).unwrap();
    let (page, shape) = page_with_shape(&mut live);
    let mut draft = live.fork(actor(2)).unwrap();
    let base = draft.version();
    draft.transact(&agent(), |tx| tx.set(&shape, "x", json!(500))).unwrap();
    let before = live.state_json().unwrap();
    let merged = live
        .merge_changes_repaired(&draft.export_changes(&base).unwrap(), &agent(), |tx, changed| {
            assert!(changed.contains(&shape));
            // The kit keeps x at most 100.
            tx.set(&shape, "x", json!(100))
        })
        .unwrap();
    assert_eq!(merged.scope, Some(UndoScope::Person));
    assert_eq!(live.get(&shape, "x").unwrap(), json!(100));
    let repaired = live.state_json().unwrap();
    assert!(live.undo().unwrap().is_done());
    assert_eq!(live.state_json().unwrap(), before, "one undo: the exact state before the merge");
    assert!(live.redo().unwrap().is_done());
    assert_eq!(live.state_json().unwrap(), repaired, "one redo: the exact repaired state");

    let mut other = live.fork(actor(3)).unwrap();
    let since = other.version();
    other.transact(&agent(), |tx| tx.set(&page, "title", json!("Draft"))).unwrap();
    let version = live.version();
    let refused = live.merge_changes_repaired(&other.export_changes(&since).unwrap(), &agent(), |_, _| Err(KdmError::Engine("refused".into())));
    assert!(refused.is_err());
    assert_eq!((live.version(), live.state_json().unwrap()), (version, repaired));
}
