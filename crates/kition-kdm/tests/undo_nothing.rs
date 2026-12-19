// Copied from kition-sdk crates/kition-kdm/tests/undo_nothing.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! An undo step whose changes come to nothing (Enter then Backspace in one typing group, a value
//! written and written back) changes nothing when undone, so undo and redo pass over it: the same
//! undo takes back the step before it, as Loro's undo did with its own steps before the KDM state
//! kept its steps itself (case regressions/issue-kdm-undo-step-that-changed-nothing). Before, the
//! KDM state undid such a group as a step of its own: an Undo that changed nothing, and the
//! person's typing before it stayed.

use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin};
use serde_json::json;

mod common;
use common::{fields, person, schema};

fn shape() -> ObjectId {
    ObjectId::from_string("h0".to_owned())
}

/// A shape labelled "start" at x 10, made before undo history starts.
fn kdm_state() -> KdmState {
    let (kdm_state, ()) = KdmState::create_with(schema(), DocId::new(), ActorId::from_u64(1).unwrap(), &Origin::system("import"), |tx| {
        tx.create_with_id("Shape", &shape(), fields(json!({ "kind": "rect", "x": 10, "y": 20 })))?;
        tx.text_insert(&shape(), "label", 0, "start")
    })
    .unwrap();
    kdm_state
}

/// The label and x, then whether the person can undo and redo.
fn state(kdm_state: &KdmState) -> (String, i64, bool, bool) {
    let x = kdm_state.get(&shape(), "x").unwrap().as_i64().unwrap();
    (kdm_state.text(&shape(), "label").unwrap(), x, kdm_state.can_undo(), kdm_state.can_redo())
}

fn type_text(kdm_state: &mut KdmState, at: usize, text: &str) {
    kdm_state.transact(&person(), |tx| tx.text_insert(&shape(), "label", at, text)).unwrap();
}

/// The ways a step comes to nothing.
#[derive(Clone, Copy, Debug)]
enum Nothing {
    /// Enter, then Backspace, in one undo group.
    TextGroup,
    /// A line break inserted and deleted in one transaction.
    TextTransaction,
    /// x set to 1, then back to 10, in one undo group.
    RegisterGroup,
    /// x set to 1, then back to 10, in one transaction.
    RegisterTransaction,
    /// A line break typed, x set to 1, the line break deleted and x set back, in one group.
    MixedGroup,
}

const ALL: [Nothing; 5] = [Nothing::TextGroup, Nothing::TextTransaction, Nothing::RegisterGroup, Nothing::RegisterTransaction, Nothing::MixedGroup];

fn nothing(kdm_state: &mut KdmState, kind: Nothing) {
    let line_break = |kdm_state: &mut KdmState| type_text(kdm_state, 0, "\n");
    let backspace = |kdm_state: &mut KdmState| kdm_state.transact(&person(), |tx| tx.text_delete(&shape(), "label", 0, 1)).unwrap();
    let x = |kdm_state: &mut KdmState, value: i64| kdm_state.transact(&person(), |tx| tx.set(&shape(), "x", json!(value))).unwrap();
    match kind {
        Nothing::TextGroup => {
            kdm_state.begin_undo_group().unwrap();
            line_break(kdm_state);
            backspace(kdm_state);
            kdm_state.end_undo_group();
        }
        Nothing::TextTransaction => kdm_state
            .transact(&person(), |tx| {
                tx.text_insert(&shape(), "label", 0, "\n")?;
                tx.text_delete(&shape(), "label", 0, 1)
            })
            .unwrap(),
        Nothing::RegisterGroup => {
            kdm_state.begin_undo_group().unwrap();
            x(kdm_state, 1);
            x(kdm_state, 10);
            kdm_state.end_undo_group();
        }
        Nothing::RegisterTransaction => kdm_state
            .transact(&person(), |tx| {
                tx.set(&shape(), "x", json!(1))?;
                tx.set(&shape(), "x", json!(10))
            })
            .unwrap(),
        Nothing::MixedGroup => {
            kdm_state.begin_undo_group().unwrap();
            line_break(kdm_state);
            x(kdm_state, 1);
            backspace(kdm_state);
            x(kdm_state, 10);
            kdm_state.end_undo_group();
        }
    }
}

#[test]
fn one_undo_after_a_step_that_changed_nothing_takes_back_the_step_before() {
    for kind in ALL {
        let mut kdm_state = kdm_state();
        type_text(&mut kdm_state, 5, "x");
        nothing(&mut kdm_state, kind);
        assert_eq!(state(&kdm_state), ("startx".into(), 10, true, false), "{kind:?}");
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, true), "{kind:?}: the typing is undone and no step is left");
        assert!(!kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert!(kdm_state.redo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("startx".into(), 10, true, false), "{kind:?}: one redo puts the typing back, and no step is left");
        assert!(!kdm_state.redo().unwrap().is_done(), "{kind:?}");
        // Undo and redo again: the step that changed nothing stays out of both.
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, true), "{kind:?}");
        assert!(kdm_state.redo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("startx".into(), 10, true, false), "{kind:?}");
    }
}

#[test]
fn an_undo_of_only_a_step_that_changed_nothing_changes_nothing_and_answers_false() {
    for kind in ALL {
        let mut kdm_state = kdm_state();
        nothing(&mut kdm_state, kind);
        assert!(!kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, false), "{kind:?}");
        assert!(!kdm_state.redo().unwrap().is_done(), "{kind:?}");
    }
}

#[test]
fn undo_and_redo_pass_over_a_step_that_changed_nothing_between_two_others() {
    for kind in ALL {
        let mut kdm_state = kdm_state();
        type_text(&mut kdm_state, 5, "a");
        nothing(&mut kdm_state, kind);
        type_text(&mut kdm_state, 6, "b");
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("starta".into(), 10, true, true), "{kind:?}");
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, true), "{kind:?}");
        assert!(kdm_state.redo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("starta".into(), 10, true, true), "{kind:?}");
        assert!(kdm_state.redo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("startab".into(), 10, true, false), "{kind:?}");
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert!(kdm_state.undo().unwrap().is_done(), "{kind:?}");
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, true), "{kind:?}");
    }
}

/// A group that changes something besides what cancels out stays a step: its undo takes back
/// only that.
#[test]
fn a_group_that_changed_something_besides_what_cancels_out_is_a_step() {
    let mut kdm_state = kdm_state();
    type_text(&mut kdm_state, 5, "x");
    kdm_state.begin_undo_group().unwrap();
    type_text(&mut kdm_state, 0, "\n");
    kdm_state.transact(&person(), |tx| tx.set(&shape(), "x", json!(1))).unwrap();
    kdm_state.transact(&person(), |tx| tx.text_delete(&shape(), "label", 0, 1)).unwrap();
    kdm_state.end_undo_group();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(state(&kdm_state), ("startx".into(), 10, true, true));
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(state(&kdm_state), ("startx".into(), 1, true, false));
    assert!(kdm_state.undo().unwrap().is_done());
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(state(&kdm_state), ("start".into(), 10, false, true));
}

/// A step that changed nothing still clears the steps to redo, as a new step does.
#[test]
fn a_step_that_changed_nothing_clears_the_redo_steps() {
    for kind in [Nothing::TextGroup, Nothing::TextTransaction, Nothing::RegisterGroup, Nothing::MixedGroup] {
        let mut kdm_state = kdm_state();
        type_text(&mut kdm_state, 5, "x");
        assert!(kdm_state.undo().unwrap().is_done());
        nothing(&mut kdm_state, kind);
        assert!(!kdm_state.can_redo(), "{kind:?}");
        assert!(!kdm_state.redo().unwrap().is_done(), "{kind:?}");
        assert_eq!(kdm_state.text(&shape(), "label").unwrap(), "start", "{kind:?}");
    }
}

/// A group whose changes another KDM state then took back (it deleted the text the group typed) has
/// nothing left to replay: undo passes over it as well, as before.
#[test]
fn a_group_whose_changes_another_kdm_state_took_back_is_passed_over() {
    let mut mine = kdm_state();
    let mut theirs = KdmState::load(schema(), &mine.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    mine.transact(&person(), |tx| tx.set(&shape(), "x", json!(50))).unwrap();
    mine.begin_undo_group().unwrap();
    type_text(&mut mine, 5, "a");
    type_text(&mut mine, 6, "b");
    mine.end_undo_group();
    theirs.import_changes(&mine.export_changes(&theirs.version()).unwrap()).unwrap();
    theirs.transact(&person(), |tx| tx.text_delete(&shape(), "label", 5, 2)).unwrap();
    mine.import_changes(&theirs.export_changes(&mine.version()).unwrap()).unwrap();
    assert_eq!(state(&mine), ("start".into(), 50, true, false));
    assert!(mine.undo().unwrap().is_done());
    assert_eq!(state(&mine), ("start".into(), 10, false, true));
    assert!(mine.redo().unwrap().is_done());
    assert_eq!(state(&mine), ("start".into(), 50, true, false));
}

/// The answer says which steps a call took (kition-slide: a call that passes over a step and
/// takes back the one below it moved two): the steps passed over, top first, and the one taken
/// back, each by its footprint. A call that only passes over steps takes them all the same,
/// changes nothing and says none was taken back; `can_undo` then says no step is left.
#[test]
fn an_undo_answers_the_steps_it_passed_over_and_the_one_it_took_back() {
    for kind in ALL {
        let mut kdm_state = kdm_state();
        type_text(&mut kdm_state, 5, "a");
        nothing(&mut kdm_state, kind);
        type_text(&mut kdm_state, 6, "b");
        let typed = kdm_state.undo_touches_in(kition_kdm::UndoScope::Person);
        let first = kdm_state.undo().unwrap();
        assert_eq!((first.passed.len(), first.taken.as_ref(), first.steps()), (0, Some(&typed), 1), "{kind:?}");
        let second = kdm_state.undo().unwrap();
        assert_eq!(
            (second.passed.len(), second.taken.is_some(), second.steps()),
            (1, true, 2),
            "{kind:?}: the step that changed nothing and the typing"
        );
        assert_eq!(state(&kdm_state), ("start".into(), 10, false, true), "{kind:?}");
        let none = kdm_state.undo().unwrap();
        assert_eq!((none.steps(), none.is_done()), (0, false), "{kind:?}: an empty stack");
        // Only a step that changes nothing: it is taken off the stack, and nothing is done.
        let mut only = kdm_state_with_nothing(kind);
        assert!(only.can_undo(), "{kind:?}");
        let passed = only.undo().unwrap();
        assert_eq!((passed.passed.len(), passed.is_done()), (1, false), "{kind:?}");
        assert!(!only.can_undo(), "{kind:?}: the step passed over is gone, as the answer says");
    }
}

fn kdm_state_with_nothing(kind: Nothing) -> KdmState {
    let mut kdm_state = kdm_state();
    nothing(&mut kdm_state, kind);
    kdm_state
}
