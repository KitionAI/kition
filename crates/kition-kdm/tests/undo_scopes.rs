// Copied from kition-sdk crates/kition-kdm/tests/undo_scopes.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Undo scopes (rule M12a): on one KDM state, the person's undo and an agent's undo each take back
//! only their own steps and keep the other's, as undo keeps other KDM states' changes.
//! `packages/kdm/test/undo-scopes.test.ts` is the TypeScript twin.

use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin, OriginKind, UndoScope};
use serde_json::json;

mod common;
use common::{fields, page_with_shape, person, schema};

fn agent() -> Origin {
    Origin::agent("user:test").with_label("ai/run")
}

fn kdm_state() -> (KdmState, ObjectId, ObjectId) {
    let mut kdm_state = KdmState::create(schema(), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let (page, shape) = page_with_shape(&mut kdm_state);
    (kdm_state, page, shape)
}

fn label(kdm_state: &KdmState, shape: &ObjectId) -> String {
    kdm_state.text(shape, "label").unwrap()
}

fn append(kdm_state: &mut KdmState, origin: &Origin, shape: &ObjectId, text: &str) {
    kdm_state
        .transact(origin, |tx| {
            let at = tx.text_len(shape, "label")?;
            tx.text_insert(shape, "label", at, text)
        })
        .unwrap();
}

fn set_title(kdm_state: &mut KdmState, origin: &Origin, page: &ObjectId, title: &str) {
    kdm_state.transact(origin, |tx| tx.set(page, "title", json!(title))).unwrap();
}

#[test]
fn list_footprints_follow_earlier_edits_and_new_owners() {
    let (mut kdm_state, page, shape) = kdm_state();
    let (second, third) = kdm_state
        .transact(&Origin::system("fixture"), |tx| {
            let b = tx.create("Shape", fields(json!({"kind":"rect", "x":0, "y":0})))?;
            let c = tx.create("Shape", fields(json!({"kind":"rect", "x":0, "y":0})))?;
            tx.list_insert(&page, "shapes", 1, &b)?;
            tx.list_insert(&page, "shapes", 2, &c)?;
            Ok((b, c))
        })
        .unwrap();
    kdm_state
        .transact(&agent(), |tx| {
            tx.list_remove(&page, "shapes", 0)?;
            tx.list_move(&page, "shapes", 0, 1)
        })
        .unwrap();
    let touches = kdm_state.undo_touches_in(UndoScope::Agent);
    assert!(touches.iter().any(|touch| touch.id == shape.as_str() && touch.fields.as_ref().is_some_and(|fields| fields.is_empty())));
    assert!(touches.iter().any(|touch| touch.id == second.as_str() && touch.fields.as_ref().is_some_and(|fields| fields.is_empty())));
    assert!(!touches.iter().any(|touch| touch.id == third.as_str()));
    kdm_state
        .transact(&agent(), |tx| {
            let owner = tx.create("Page", fields(json!({"title":"New"})))?;
            tx.list_insert(&owner, "shapes", 0, &shape)?;
            tx.list_move(&owner, "shapes", 0, 0)?;
            tx.list_remove(&owner, "shapes", 0)
        })
        .unwrap();
    assert!(kdm_state.undo_touches_in(UndoScope::Agent).iter().any(|touch| touch.id == shape.as_str()));
}

#[test]
fn the_persons_undo_skips_the_agents_steps_and_keeps_their_text() {
    let (mut kdm_state, _, shape) = kdm_state();
    append(&mut kdm_state, &person(), &shape, "Mine.");
    append(&mut kdm_state, &agent(), &shape, " Agent.");
    assert!(kdm_state.can_undo_in(UndoScope::Agent));

    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), " Agent.");
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), "Mine. Agent.");
}

#[test]
fn the_agents_undo_takes_back_only_its_step_and_keeps_the_persons_later_typing() {
    let (mut kdm_state, _, shape) = kdm_state();
    append(&mut kdm_state, &agent(), &shape, "Agent.");
    append(&mut kdm_state, &person(), &shape, " Mine.");

    assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), " Mine.");
    assert!(!kdm_state.can_undo_in(UndoScope::Agent));
    assert!(kdm_state.can_redo_in(UndoScope::Agent));
    assert!(kdm_state.redo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), "Agent. Mine.");
}

#[test]
fn an_undo_keeps_a_register_the_other_scope_wrote_later() {
    let (mut kdm_state, page, _) = kdm_state();
    set_title(&mut kdm_state, &person(), &page, "Mine");
    set_title(&mut kdm_state, &agent(), &page, "Agent");
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("Agent"), "the agent wrote the title after the person");

    let (mut kdm_state, page, _) = self::kdm_state();
    set_title(&mut kdm_state, &agent(), &page, "Agent");
    set_title(&mut kdm_state, &person(), &page, "Mine");
    assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("Mine"), "the person wrote the title after the agent");
    // The person's own undo still takes their title back.
    assert!(kdm_state.undo().unwrap().is_done());
    assert_ne!(kdm_state.get(&page, "title").unwrap(), json!("Mine"));
}

#[test]
fn an_undo_group_makes_one_step_in_each_scope() {
    let (mut kdm_state, _, shape) = kdm_state();
    kdm_state.begin_undo_group().unwrap();
    append(&mut kdm_state, &agent(), &shape, "One.");
    append(&mut kdm_state, &agent(), &shape, " Two.");
    kdm_state.end_undo_group();
    append(&mut kdm_state, &person(), &shape, " Mine.");

    assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), " Mine.");
    assert!(!kdm_state.can_undo_in(UndoScope::Agent));
}

#[test]
fn scripts_are_the_persons_steps_and_repairs_are_nobodys() {
    let (mut kdm_state, _, shape) = kdm_state();
    // `page_with_shape` was the person's first step.
    append(&mut kdm_state, &Origin::new(OriginKind::Extension, "user:test"), &shape, "Script.");
    append(&mut kdm_state, &Origin::system("repair"), &shape, " Repair.");
    assert!(!kdm_state.can_undo_in(UndoScope::Agent));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), " Repair.");
}

#[test]
fn a_draft_the_agent_made_merges_as_the_persons_step() {
    let (mut kdm_state, _, shape) = kdm_state();
    let mut draft = kdm_state.fork(ActorId::from_u64(9).unwrap()).unwrap();
    append(&mut draft, &agent(), &shape, "Drafted.");
    let since = kdm_state.version();
    let merged = kdm_state.merge_changes(&draft.export_changes(&since).unwrap(), &agent()).unwrap();
    // The answer names the scope the step went to, so a kit with an undo history of its own
    // records it there: the person's, though the origin is the agent's.
    assert_eq!(agent().kind, OriginKind::Agent);
    assert_eq!(merged.scope, Some(UndoScope::Person));
    assert!(merged.objects.contains(&shape));
    assert_eq!(label(&kdm_state, &shape), "Drafted.");
    assert!(!kdm_state.can_undo_in(UndoScope::Agent));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(label(&kdm_state, &shape), "");
    // A merge recorded with a `system` origin is no step: no scope.
    let mut draft = kdm_state.fork(ActorId::from_u64(10).unwrap()).unwrap();
    append(&mut draft, &agent(), &shape, "Again.");
    let since = kdm_state.version();
    let merged = kdm_state.merge_changes(&draft.export_changes(&since).unwrap(), &Origin::system("sync")).unwrap();
    assert_eq!((merged.scope, label(&kdm_state, &shape).as_str()), (None, "Again."));
}

#[test]
fn next_history_step_exposes_fields_without_changing_state_or_history() {
    let (mut kdm_state, page, shape) = kdm_state();
    assert!(kdm_state.undo_touches_in(UndoScope::Agent).is_empty());
    kdm_state.begin_undo_group().unwrap();
    append(&mut kdm_state, &agent(), &shape, "Agent");
    set_title(&mut kdm_state, &agent(), &page, "Title");
    kdm_state.end_undo_group();
    append(&mut kdm_state, &person(), &shape, " Person");
    let before = kdm_state.version();
    let touches = kdm_state.undo_touches_in(UndoScope::Agent);
    assert_eq!(touches.len(), 2);
    assert!(touches.iter().any(|touch| touch.id == shape.as_str() && touch.fields.as_ref().unwrap().contains("label")));
    assert!(touches.iter().any(|touch| touch.id == page.as_str() && touch.fields.as_ref().unwrap().contains("title")));
    assert_eq!(kdm_state.version(), before);
    assert_eq!(kdm_state.undo_touches_in(UndoScope::Agent), touches);
    assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    assert!(kdm_state.undo_touches_in(UndoScope::Agent).is_empty());
    assert_eq!(kdm_state.redo_touches_in(UndoScope::Agent), touches);
    assert!(kdm_state.redo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(kdm_state.undo_touches_in(UndoScope::Agent), touches);
}

/// A kit that keeps an undo label of its own per step keeps as many as `undo_depth` answers: an
/// undo group (a `model/batch`) is one step however many transactions joined it.
#[test]
fn undo_depth_counts_steps_and_a_group_is_one() {
    let (mut kdm_state, page, shape) = kdm_state();
    let start = kdm_state.undo_depth(UndoScope::Person);
    assert!(!kdm_state.in_undo_group());
    kdm_state.begin_undo_group().unwrap();
    assert!(kdm_state.in_undo_group());
    append(&mut kdm_state, &person(), &shape, "a");
    set_title(&mut kdm_state, &person(), &page, "T");
    assert_eq!(kdm_state.undo_depth(UndoScope::Person), start + 1);
    kdm_state.end_undo_group();
    assert!(!kdm_state.in_undo_group());
    append(&mut kdm_state, &agent(), &shape, "b");
    assert_eq!((kdm_state.undo_depth(UndoScope::Person), kdm_state.undo_depth(UndoScope::Agent)), (start + 1, 1));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!((kdm_state.undo_depth(UndoScope::Person), kdm_state.redo_depth(UndoScope::Person)), (start, 1));
}
