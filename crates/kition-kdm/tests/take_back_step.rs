// Copied from kition-sdk crates/kition-kdm/tests/take_back_step.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The step of an edit whose next value takes its place, or that is given up (a dialog's preview, a
//! drag): `KdmState::undo_step` numbers it, and `KdmState::take_back_step` takes back that step and
//! no other, without leaving it to redo (case regressions/issue-live-step-replaced-at-once).

use std::sync::Arc;

use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin, Schema, UndoScope};
use serde_json::{Value, json};

mod common;
use common::{fields, person, schema};

const PERSON: UndoScope = UndoScope::Person;

fn agent() -> Origin {
    Origin::agent("user:test").with_label("ai/run")
}

fn actor(id: u64) -> ActorId {
    ActorId::from_u64(id).unwrap()
}

/// A page "old" and a shape at x 10, made before undo history starts; `(state, page, shape)`.
fn document() -> (KdmState, ObjectId, ObjectId) {
    let (kdm_state, (page, shape)) = KdmState::create_with(schema(), DocId::new(), actor(1), &Origin::system("import"), |tx| {
        let page = tx.create("Page", fields(json!({ "title": "old" })))?;
        let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 10, "y": 20 })))?;
        Ok((page, shape))
    })
    .unwrap();
    (kdm_state, page, shape)
}

fn set(kdm_state: &mut KdmState, origin: &Origin, id: &ObjectId, field: &str, value: serde_json::Value) {
    kdm_state.transact(origin, |tx| tx.set(id, field, value)).unwrap();
}

#[test]
fn a_step_taken_back_is_not_left_to_redo() {
    let (mut kdm_state, page, shape) = document();
    assert_eq!(kdm_state.undo_step(PERSON), 0);
    set(&mut kdm_state, &person(), &page, "title", json!("first"));
    let first = kdm_state.undo_step(PERSON);
    for x in [50, 60, 70] {
        set(&mut kdm_state, &person(), &shape, "x", json!(x));
        let step = kdm_state.undo_step(PERSON);
        assert!(step > first);
        assert!(kdm_state.take_back_step(PERSON, step).unwrap());
        assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(10));
        assert_eq!((kdm_state.undo_step(PERSON), kdm_state.can_redo()), (first, false));
        // It is gone, so it is taken back once.
        assert!(!kdm_state.take_back_step(PERSON, step).unwrap());
    }
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("first"));
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("old"));
}

#[test]
fn only_the_last_step_is_taken_back() {
    let (mut kdm_state, page, shape) = document();
    set(&mut kdm_state, &person(), &shape, "x", json!(50));
    let step = kdm_state.undo_step(PERSON);
    set(&mut kdm_state, &person(), &page, "title", json!("since"));
    let version = kdm_state.version();
    assert!(!kdm_state.take_back_step(PERSON, step).unwrap());
    assert!(!kdm_state.take_back_step(PERSON, 0).unwrap());
    assert_eq!((kdm_state.version(), kdm_state.undo_depth(PERSON)), (version, 2));
    // Undone and redone, it is another step: what was undone is the person's own doing.
    kdm_state.undo().unwrap();
    assert_eq!(kdm_state.undo_step(PERSON), step);
    kdm_state.undo().unwrap();
    kdm_state.redo().unwrap();
    assert!(kdm_state.undo_step(PERSON) > step);
    assert!(!kdm_state.take_back_step(PERSON, step).unwrap());
    assert_eq!(kdm_state.get(&shape, "x").unwrap(), json!(50));
}

#[test]
fn what_is_no_step_of_the_person_neither_stands_in_the_way_nor_goes_with_it() {
    let (mut kdm_state, page, shape) = document();
    let mut other = kdm_state.fork(actor(2)).unwrap();
    set(&mut kdm_state, &person(), &shape, "x", json!(50));
    let step = kdm_state.undo_step(PERSON);
    // An agent's step on the same document, and a host's own change.
    set(&mut kdm_state, &agent(), &shape, "y", json!(99));
    set(&mut kdm_state, &Origin::system("repair"), &page, "title", json!("theirs"));
    assert_eq!(kdm_state.undo_step(PERSON), step);
    assert!(kdm_state.take_back_step(PERSON, step).unwrap());
    assert_eq!((kdm_state.get(&shape, "x").unwrap(), kdm_state.get(&shape, "y").unwrap()), (json!(10), json!(99)));
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("theirs"));
    assert!(kdm_state.can_undo_in(UndoScope::Agent) && !kdm_state.can_undo() && !kdm_state.can_redo());
    // The whole line imports elsewhere: a step taken back is a change like any other.
    let since = other.version();
    other.import_changes(&kdm_state.export_changes(&since).unwrap()).unwrap();
    assert_eq!(other.state_json().unwrap(), kdm_state.state_json().unwrap());
}

#[test]
fn a_step_with_nothing_left_takes_none_below_it_along() {
    let (mut kdm_state, page, shape) = document();
    set(&mut kdm_state, &person(), &page, "title", json!("first"));
    let first = kdm_state.undo_step(PERSON);
    set(&mut kdm_state, &person(), &shape, "x", json!(50));
    let step = kdm_state.undo_step(PERSON);
    kdm_state.transact(&agent(), |tx| tx.delete(&shape)).unwrap();
    // An undo would pass over it and take back the title.
    assert!(kdm_state.take_back_step(PERSON, step).unwrap());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("first"));
    assert_eq!((kdm_state.undo_step(PERSON), kdm_state.can_redo()), (first, false));
}

/// A document two people edit live: the person's editor and a peer's.
fn live() -> (KdmState, KdmState, ObjectId, ObjectId) {
    let (line, page, shape) = document();
    let editor = |id: u64| {
        let mut kdm_state = line.fork(actor(id)).unwrap();
        kdm_state.start_live(0).unwrap();
        kdm_state
    };
    (editor(2), editor(3), page, shape)
}

fn submit(author: &mut KdmState, peer: &mut KdmState, seq: u64) {
    let bytes = author.export_live().unwrap();
    author.accept_live(seq, &bytes).unwrap();
    peer.receive_live(seq, &bytes).unwrap();
}

#[test]
fn in_live_editing_a_step_keeps_its_number_whatever_the_server_agrees_to() {
    let (mut mine, mut peer, page, shape) = live();
    set(&mut mine, &person(), &page, "title", json!("first"));
    let first = mine.undo_step(PERSON);
    set(&mut mine, &person(), &shape, "x", json!(50));
    let step = mine.undo_step(PERSON);
    // A peer's change comes in under both, then the server agrees to both in one batch, which
    // makes them one step for the person's Undo.
    set(&mut peer, &person(), &shape, "y", json!(99));
    submit(&mut peer, &mut mine, 1);
    assert_eq!(mine.undo_step(PERSON), step);
    submit(&mut mine, &mut peer, 2);
    assert_eq!((mine.undo_step(PERSON), mine.undo_depth(PERSON)), (step, 1));

    assert!(mine.take_back_step(PERSON, step).unwrap());
    assert_eq!((mine.get(&shape, "x").unwrap(), mine.get(&shape, "y").unwrap()), (json!(10), json!(99)));
    assert_eq!(mine.get(&page, "title").unwrap(), json!("first"));
    assert_eq!((mine.undo_step(PERSON), mine.can_redo()), (first, false));
    submit(&mut mine, &mut peer, 3);
    assert_eq!(mine.snapshot().unwrap(), peer.snapshot().unwrap());
    assert!(mine.undo().unwrap().is_done());
    assert_eq!(mine.get(&page, "title").unwrap(), json!("old"));
}

#[test]
fn a_group_the_server_agreed_to_in_part_is_taken_back_whole() {
    let (mut mine, mut peer, page, shape) = live();
    mine.begin_undo_group().unwrap();
    set(&mut mine, &person(), &page, "title", json!("group"));
    let step = mine.undo_step(PERSON);
    let first = mine.export_live().unwrap();
    set(&mut mine, &person(), &shape, "x", json!(50));
    assert_eq!(mine.undo_step(PERSON), step);
    mine.accept_live(1, &first).unwrap();
    peer.receive_live(1, &first).unwrap();
    mine.end_undo_group();
    assert!(mine.take_back_step(PERSON, step).unwrap());
    assert_eq!((mine.get(&page, "title").unwrap(), mine.get(&shape, "x").unwrap()), (json!("old"), json!(10)));
    assert!(!mine.can_undo() && !mine.can_redo());
}

#[test]
fn a_number_is_never_given_twice() {
    let (mut kdm_state, page, _) = document();
    set(&mut kdm_state, &person(), &page, "title", json!("before"));
    let before = kdm_state.undo_step(PERSON);
    // Live editing starts with an empty history.
    kdm_state.start_live(0).unwrap();
    assert_eq!(kdm_state.undo_step(PERSON), 0);
    set(&mut kdm_state, &person(), &page, "title", json!("live"));
    assert!(kdm_state.undo_step(PERSON) > before);
    assert!(!kdm_state.take_back_step(PERSON, before).unwrap());
    assert_eq!(kdm_state.get(&page, "title").unwrap(), json!("live"));
}

/// Two editors of one document, and the objects whose title, cell `k` and marked label they both
/// write.
struct Both {
    mine: KdmState,
    peer: KdmState,
    page: ObjectId,
    sheet: ObjectId,
    shape: ObjectId,
}

fn both() -> Both {
    let mut schema: Value = serde_json::from_str(include_str!("fixtures/test-schema.json")).unwrap();
    schema["types"]["Shape"]["fields"]["label"]["marks"] = json!({ "color": { "expand": "none" } });
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let (line, (page, sheet, shape)) = KdmState::create_with(schema, DocId::new(), actor(1), &Origin::system("import"), |tx| {
        let page = tx.create("Page", fields(json!({ "title": "before" })))?;
        let sheet = tx.create("Sheet", fields(json!({})))?;
        tx.map_set(&sheet, "cells", "k", json!("before"))?;
        let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
        tx.text_insert(&shape, "label", 0, "abcd")?;
        tx.text_mark(&shape, "label", 0, 4, "color", json!("before"))?;
        Ok((page, sheet, shape))
    })
    .unwrap();
    let editor = |id: u64| {
        let mut kdm_state = line.fork(actor(id)).unwrap();
        kdm_state.start_live(0).unwrap();
        kdm_state
    };
    Both { mine: editor(2), peer: editor(3), page, sheet, shape }
}

impl Both {
    /// Writes `value` to the title, to the cell and as the mark of the label's characters 1 and 2.
    fn write(&mut self, by_me: bool, value: &str) -> u64 {
        let Self { mine, peer, page, sheet, shape } = self;
        let kdm_state = if by_me { mine } else { peer };
        kdm_state
            .transact(&person(), |tx| {
                tx.set(page, "title", json!(value))?;
                tx.map_set(sheet, "cells", "k", json!(value))?;
                tx.text_mark(shape, "label", 1, 3, "color", json!(value))
            })
            .unwrap();
        kdm_state.undo_step(PERSON)
    }

    fn values(&self, kdm_state: &KdmState) -> (Value, Value, Vec<(String, Value)>) {
        let marks = kdm_state.text_delta(&self.shape, "label").unwrap();
        let marks = marks.into_iter().map(|run| (run.insert, run.attributes.get("color").cloned().unwrap_or(Value::Null))).collect();
        (kdm_state.get(&self.page, "title").unwrap(), kdm_state.map_get(&self.sheet, "cells", "k").unwrap(), marks)
    }

    fn assert_mine(&self, value: &str, when: &str) {
        assert_eq!(self.values(&self.mine), written(value), "{when}");
    }

    /// The server agrees to what is still pending of mine, and both editors hold the same document.
    fn converge(&mut self, seq: u64, value: &str, when: &str) {
        let pending: Value = serde_json::from_slice(&self.mine.export_live().unwrap()).unwrap();
        if !pending["changes"].as_array().unwrap().is_empty() {
            submit(&mut self.mine, &mut self.peer, seq);
        }
        self.assert_mine(value, when);
        assert_eq!(self.mine.snapshot().unwrap(), self.peer.snapshot().unwrap(), "{when}");
    }
}

fn written(value: &str) -> (Value, Value, Vec<(String, Value)>) {
    let marks = if value == "before" {
        vec![("abcd".to_owned(), json!("before"))]
    } else {
        vec![("a".to_owned(), json!("before")), ("bc".to_owned(), json!(value)), ("d".to_owned(), json!("before"))]
    };
    (json!(value), json!(value), marks)
}

#[test]
fn in_live_editing_a_value_of_another_editor_stays_when_the_step_is_taken_back() {
    for order in
        ["agreed before theirs", "agreed after theirs", "pending over theirs", "agreed before theirs, taken back first", "pending, taken back first"]
    {
        let mut both = both();
        let step = both.write(true, "mine");
        if order.starts_with("agreed before") {
            submit(&mut both.mine, &mut both.peer, 1);
        }
        let first = order.ends_with("taken back first");
        if first {
            assert!(both.mine.take_back_step(PERSON, step).unwrap(), "{order}");
            both.assert_mine("before", order);
        }
        both.write(false, "theirs");
        let next = if order.starts_with("agreed before") { 2 } else { 1 };
        submit(&mut both.peer, &mut both.mine, next);
        if order.starts_with("agreed after") {
            submit(&mut both.mine, &mut both.peer, 2);
        }
        if !first {
            // Written after theirs, mine is what the document shows until it is given up.
            both.assert_mine(if order.starts_with("agreed before") { "theirs" } else { "mine" }, order);
            assert!(both.mine.take_back_step(PERSON, step).unwrap(), "{order}");
        }
        both.assert_mine("theirs", order);
        assert!(!both.mine.can_undo() && !both.mine.can_redo(), "{order}");
        both.converge(if order.starts_with("agreed after") { 3 } else { next + 1 }, "theirs", order);
    }
}

#[test]
fn in_live_editing_a_value_that_comes_during_a_preview_is_there_when_it_ends() {
    let mut both = both();
    // Each value of the dialog takes the last one's place, with nothing agreed to yet.
    let mut step = both.write(true, "first");
    for value in ["second", "third"] {
        assert!(both.mine.take_back_step(PERSON, step).unwrap());
        step = both.write(true, value);
    }
    both.write(false, "theirs");
    submit(&mut both.peer, &mut both.mine, 1);
    both.assert_mine("third", "the preview goes on");
    // One more value, then Cancel.
    assert!(both.mine.take_back_step(PERSON, step).unwrap());
    step = both.write(true, "fourth");
    assert!(both.mine.take_back_step(PERSON, step).unwrap());
    both.assert_mine("theirs", "the preview was given up");
    assert!(!both.mine.can_undo() && !both.mine.can_redo());
    both.converge(2, "theirs", "all agreed");
}

/// The log keeps the last 10,000 changes, and beyond them the step that a pending taking back names:
/// what others wrote over it is known however much they write.
#[test]
fn a_value_that_comes_after_very_many_changes_stays_too() {
    let mut both = both();
    let step = both.write(true, "mine");
    submit(&mut both.mine, &mut both.peer, 1);
    assert!(both.mine.take_back_step(PERSON, step).unwrap());
    for x in 0..10_000 {
        set(&mut both.peer, &person(), &both.shape, "x", json!(x));
    }
    submit(&mut both.peer, &mut both.mine, 2);
    both.assert_mine("before", "still taken back");
    both.write(false, "theirs");
    submit(&mut both.peer, &mut both.mine, 3);
    both.assert_mine("theirs", "written over the step");
    both.converge(4, "theirs", "all agreed");
}

#[test]
fn a_mark_another_editor_wrote_over_a_part_of_the_step_stays_there() {
    let Both { mut mine, mut peer, shape, .. } = both();
    mine.transact(&person(), |tx| tx.text_mark(&shape, "label", 0, 4, "color", json!("mine"))).unwrap();
    let step = mine.undo_step(PERSON);
    submit(&mut mine, &mut peer, 1);
    peer.transact(&person(), |tx| {
        tx.text_insert(&shape, "label", 0, "+")?;
        tx.text_mark(&shape, "label", 3, 5, "color", json!("theirs"))
    })
    .unwrap();
    submit(&mut peer, &mut mine, 2);
    assert!(mine.take_back_step(PERSON, step).unwrap());
    let marks = |kdm_state: &KdmState| {
        let runs = kdm_state.text_delta(&shape, "label").unwrap();
        runs.into_iter().filter(|run| run.insert != "+").map(|run| (run.insert, run.attributes.get("color").cloned())).collect::<Vec<_>>()
    };
    assert_eq!(marks(&mine), vec![("ab".to_owned(), Some(json!("before"))), ("cd".to_owned(), Some(json!("theirs")))]);
    submit(&mut mine, &mut peer, 3);
    assert_eq!(mine.snapshot().unwrap(), peer.snapshot().unwrap());
}

/// The person's Undo is not that: it puts back what the author saw (rule L8).
#[test]
fn an_undo_in_live_editing_still_puts_back_what_the_author_saw() {
    let mut both = both();
    both.write(true, "mine");
    submit(&mut both.mine, &mut both.peer, 1);
    both.write(false, "theirs");
    submit(&mut both.peer, &mut both.mine, 2);
    assert!(both.mine.undo().unwrap().is_done());
    both.assert_mine("before", "undone");
    both.converge(3, "before", "undone and agreed");
}

/// Two editors on one ordered log.
struct Two {
    mine: KdmState,
    peer: KdmState,
    seq: u64,
}

impl Two {
    fn on(line: &KdmState) -> Self {
        let editor = |id: u64| {
            let mut kdm_state = line.fork(actor(id)).unwrap();
            kdm_state.start_live(0).unwrap();
            kdm_state
        };
        Self { mine: editor(2), peer: editor(3), seq: 0 }
    }

    /// The server agrees to what is pending of one editor, and the other gets it.
    fn agree(&mut self, mine: bool) {
        let (author, other) = if mine { (&mut self.mine, &mut self.peer) } else { (&mut self.peer, &mut self.mine) };
        let pending: Value = serde_json::from_slice(&author.export_live().unwrap()).unwrap();
        if !pending["changes"].as_array().unwrap().is_empty() {
            self.seq += 1;
            submit(author, other, self.seq);
        }
    }

    fn take_back(&mut self, step: u64) {
        assert!(self.mine.take_back_step(PERSON, step).unwrap());
    }

    /// Everything is agreed, and both hold the same document.
    fn converge(&mut self, when: &str) {
        self.agree(true);
        assert_eq!(self.mine.snapshot().unwrap(), self.peer.snapshot().unwrap(), "{when}");
    }
}

/// When the step is agreed to, and when it is taken back, as seen from the peer's change.
const ORDERS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[test]
fn a_step_taken_back_while_others_edit_takes_no_time_back() {
    const MADE: &str = "2026-12-24T10:00:00Z";
    const MINE: &str = "2026-12-24T10:06:00Z";
    let mut schema: Value = serde_json::from_str(include_str!("fixtures/test-schema.json")).unwrap();
    schema["types"]["Page"]["fields"]["updatedAt"] = json!({ "kind": "string", "optional": true, "bookkeeping": true });
    schema["types"]["Page"]["fields"]["seen"] = json!({ "kind": "map", "bookkeeping": true });
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let (line, page) = KdmState::create_with(schema, DocId::new(), actor(1), &Origin::system("import"), |tx| {
        let page = tx.create("Page", fields(json!({ "title": "before", "updatedAt": MADE })))?;
        tx.map_set(&page, "seen", "k", json!(MADE))?;
        Ok(page)
    })
    .unwrap();
    let write = |kdm_state: &mut KdmState, title: Option<&str>, at: &str| {
        kdm_state
            .transact(&person(), |tx| {
                if let Some(title) = title {
                    tx.set(&page, "title", json!(title))?;
                }
                tx.set(&page, "updatedAt", json!(at))?;
                tx.map_set(&page, "seen", "k", json!(at))
            })
            .unwrap();
        kdm_state.undo_step(PERSON)
    };
    let read = |kdm_state: &KdmState| {
        let value = |field: &str| kdm_state.get(&page, field).unwrap();
        (value("title"), value("updatedAt"), kdm_state.map_get(&page, "seen", "k").unwrap())
    };
    let held = |title: &str, at: &str| (json!(title), json!(at), json!(at));

    // The peer's clock is behind mine, or ahead of it.
    for theirs in ["2026-12-24T10:05:00Z", "2026-12-24T10:07:00Z"] {
        let latest = if theirs > MINE { theirs } else { MINE };
        for (agreed, back_first) in ORDERS {
            let when = format!("theirs {theirs}, agreed first {agreed}, taken back first {back_first}");
            let mut two = Two::on(&line);
            let step = write(&mut two.mine, Some("mine"), MINE);
            write(&mut two.peer, None, theirs);
            if agreed {
                two.agree(true);
            }
            if back_first {
                two.take_back(step);
                assert_eq!(read(&two.mine), held("before", MINE), "{when}");
            }
            two.agree(false);
            if !back_first {
                two.take_back(step);
            }
            assert_eq!(read(&two.mine), held("before", latest), "{when}");
            two.converge(&when);
            assert_eq!(read(&two.peer), held("before", latest), "{when}");
        }
    }
    // In a file nobody else edits the document is as it was.
    let mut alone = line.fork(actor(2)).unwrap();
    let step = write(&mut alone, Some("mine"), MINE);
    assert!(alone.take_back_step(PERSON, step).unwrap());
    assert_eq!(read(&alone), held("before", MADE));
}

/// An id that comes from its place: a preview makes the shape anew under it, and is given up. What
/// the undos after it find is the making and the deletion before it, not the preview's.
#[test]
fn a_making_taken_back_is_none_that_a_later_undo_takes_back() {
    let (line, page, _) = document();
    let id = ObjectId::from_string("cell-1");
    let make = |kdm_state: &mut KdmState, x: i32| {
        let given = fields(json!({ "kind": "rect", "x": x, "y": 0 }));
        kdm_state.transact(&person(), |tx| tx.create_with_id("Shape", &id, given).map(drop)).unwrap();
        kdm_state.undo_step(PERSON)
    };
    let mut two = Two::on(&line);
    make(&mut two.mine, 1);
    two.mine.transact(&person(), |tx| tx.delete(&id)).unwrap();
    let step = make(&mut two.mine, 2);
    two.take_back(step);
    assert!(two.mine.undo().unwrap().is_done());
    assert_eq!(two.mine.get(&id, "x").unwrap(), json!(1));
    assert!(two.mine.undo().unwrap().is_done());
    assert!(!two.mine.exists(&id) && !two.mine.can_undo());

    // The peer made one under the same id: all of mine is taken back, so theirs stays.
    make(&mut two.peer, 9);
    set(&mut two.peer, &person(), &page, "title", json!("theirs"));
    two.agree(false);
    assert!(two.mine.exists(&id));
    assert_eq!(two.mine.get(&id, "x").unwrap(), json!(9));
    two.converge("all undone");
    assert_eq!(two.peer.get(&id, "x").unwrap(), json!(9));
}

/// A preview that makes an object under an id the peer used too leaves the peer's when it is given up.
#[test]
fn a_making_taken_back_leaves_another_editors_object() {
    let (line, page, _) = document();
    let id = ObjectId::from_string("cell-1");
    let make = |kdm_state: &mut KdmState, x: i32| {
        let given = fields(json!({ "kind": "rect", "x": x, "y": 0 }));
        let made = |tx: &mut kition_kdm::Tx<'_>| {
            tx.create_with_id("Shape", &id, given)?;
            tx.list_insert(&page, "shapes", 0, &id)
        };
        kdm_state.transact(&person(), made).unwrap();
        kdm_state.undo_step(PERSON)
    };
    for back_first in [false, true] {
        let mut two = Two::on(&line);
        let step = make(&mut two.mine, 1);
        make(&mut two.peer, 9);
        if back_first {
            two.take_back(step);
            assert!(!two.mine.exists(&id));
        }
        two.agree(false);
        if !back_first {
            two.take_back(step);
        }
        assert_eq!(two.mine.get(&id, "x").unwrap(), json!(9), "taken back first: {back_first}");
        assert_eq!(two.mine.list(&page, "shapes").unwrap(), std::slice::from_ref(&id), "taken back first: {back_first}");
        two.converge("theirs");
        assert_eq!(two.peer.list(&page, "shapes").unwrap(), std::slice::from_ref(&id));
    }
}

/// Taking back a step that took an object out of a list does not list it when others deleted it since.
#[test]
fn an_object_deleted_since_is_not_listed_again() {
    let (mut line, page, shape) = document();
    line.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &shape)).unwrap();
    for back_first in [false, true] {
        let mut two = Two::on(&line);
        two.mine.transact(&person(), |tx| tx.list_remove(&page, "shapes", 0)).unwrap();
        let step = two.mine.undo_step(PERSON);
        two.agree(true);
        if back_first {
            two.take_back(step);
            assert_eq!(two.mine.list(&page, "shapes").unwrap(), std::slice::from_ref(&shape));
        }
        two.peer.transact(&person(), |tx| tx.delete(&shape)).unwrap();
        two.agree(false);
        if !back_first {
            two.take_back(step);
        }
        assert!(!two.mine.exists(&shape));
        assert!(two.mine.list(&page, "shapes").unwrap().is_empty(), "taken back first: {back_first}");
        two.converge("deleted");
    }

    // Deleted before the step was agreed to, and left in the list: that is the document without the step.
    let mut two = Two::on(&line);
    let taken_out = |tx: &mut kition_kdm::Tx<'_>| {
        tx.list_remove(&page, "shapes", 0)?;
        tx.delete(&shape)
    };
    two.mine.transact(&person(), taken_out).unwrap();
    let step = two.mine.undo_step(PERSON);
    two.take_back(step);
    two.peer.transact(&person(), |tx| tx.delete(&shape)).unwrap();
    two.agree(false);
    assert!(!two.mine.exists(&shape));
    assert_eq!(two.mine.state_json().unwrap(), two.peer.state_json().unwrap());
    two.converge("as the peer left it");
}

/// An object the page lists and nobody has made: taking it out of the list and giving that up lists it
/// again, also when somebody made it meanwhile and took that back. One that was deleted stays out.
#[test]
fn an_object_whose_making_was_taken_back_was_not_deleted() {
    let id = ObjectId::from_string("cell-1");
    let make = |kdm_state: &mut KdmState, origin: &Origin| {
        let given = fields(json!({ "kind": "rect", "x": 1, "y": 0 }));
        kdm_state.transact(origin, |tx| tx.create_with_id("Shape", &id, given).map(drop)).unwrap();
    };
    for (by, deleted) in [("me", false), ("my agent", false), ("the peer", false), ("my agent", true), ("the peer", true)] {
        let when = format!("made by {by}, deleted {deleted}");
        let (mut line, page, _) = document();
        line.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &id)).unwrap();
        let mut two = Two::on(&line);
        two.mine.transact(&person(), |tx| tx.list_remove(&page, "shapes", 0)).unwrap();
        let removal = two.mine.undo_step(PERSON);
        let (scope, origin) = if by == "my agent" { (UndoScope::Agent, agent()) } else { (PERSON, person()) };
        if by == "the peer" {
            two.agree(true);
        }
        let maker = if by == "the peer" { &mut two.peer } else { &mut two.mine };
        make(maker, &origin);
        if deleted {
            maker.transact(&origin, |tx| tx.delete(&id)).unwrap();
            // Made anew, and that taken back: it is as deleted as before.
            make(maker, &origin);
        }
        let making = maker.undo_step(scope);
        assert!(maker.take_back_step(scope, making).unwrap(), "{when}");
        two.agree(false);
        assert!(!two.mine.exists(&id) && two.mine.list(&page, "shapes").unwrap().is_empty(), "{when}");

        two.take_back(removal);
        let listed = if deleted { Vec::new() } else { vec![id.clone()] };
        assert_eq!(two.mine.list(&page, "shapes").unwrap(), listed, "{when}");
        two.converge(&when);
    }
}

/// Values of mine delete what a peer deletes too, each is given up, and I edit on, with nothing agreed
/// to yet: what I did after them is where I did it. A value may be more than one change.
#[test]
fn what_follows_a_taking_back_is_carried_over_the_same_deletion_of_another_editor() {
    let (mut line, page, shape) = document();
    let listed = line
        .transact(&person(), |tx| {
            tx.text_insert(&shape, "label", 0, "abc")?;
            let mut listed = Vec::new();
            for at in 0..3 {
                let one = tx.create("Shape", fields(json!({ "kind": "rect", "x": at, "y": 0 })))?;
                tx.list_insert(&page, "shapes", at, &one)?;
                listed.push(one);
            }
            Ok(listed)
        })
        .unwrap();
    let added = ObjectId::from_string("added");
    let unlabel = |tx: &mut kition_kdm::Tx<'_>, at: usize| tx.text_delete(&shape, "label", at, 1);
    let unlist = |tx: &mut kition_kdm::Tx<'_>| tx.list_remove(&page, "shapes", 0);
    for changes in [1, 2] {
        let mut two = Two::on(&line);
        for _ in 0..2 {
            two.mine.begin_undo_group().unwrap();
            if changes == 1 {
                two.mine.transact(&person(), |tx| unlabel(tx, 0).and_then(|()| unlist(tx))).unwrap();
            } else {
                two.mine.transact(&person(), |tx| unlabel(tx, 0)).unwrap();
                two.mine.transact(&person(), unlist).unwrap();
            }
            two.mine.end_undo_group();
            let step = two.mine.undo_step(PERSON);
            two.take_back(step);
        }
        assert_eq!((two.mine.text(&shape, "label").unwrap(), two.mine.can_undo()), ("abc".to_owned(), false));
        let after = |tx: &mut kition_kdm::Tx<'_>| {
            unlabel(tx, 1)?;
            tx.create_with_id("Shape", &added, fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
            tx.list_insert(&page, "shapes", 1, &added)
        };
        two.mine.transact(&person(), after).unwrap();
        two.peer.transact(&person(), |tx| unlabel(tx, 0).and_then(|()| unlist(tx))).unwrap();
        two.agree(false);
        assert_eq!(two.mine.text(&shape, "label").unwrap(), "c", "{changes}");
        assert_eq!(two.mine.list(&page, "shapes").unwrap(), [added.clone(), listed[1].clone(), listed[2].clone()], "{changes}");
        two.converge("all agreed");
    }
}

/// A preview's object listed before it is made, under one id for every value of the preview.
#[test]
fn an_object_listed_before_it_is_made_stays_listed_after_a_taking_back() {
    let (line, page, _) = document();
    let id = ObjectId::from_string("preview");
    let mut two = Two::on(&line);
    let show = |kdm_state: &mut KdmState, x: i32| {
        let given = fields(json!({ "kind": "rect", "x": x, "y": 0 }));
        let made = |tx: &mut kition_kdm::Tx<'_>| {
            tx.list_insert(&page, "shapes", 0, &id)?;
            tx.create_with_id("Shape", &id, given).map(drop)
        };
        kdm_state.transact(&person(), made).unwrap();
        kdm_state.undo_step(PERSON)
    };
    let mut step = show(&mut two.mine, 1);
    for x in [2, 3] {
        two.take_back(step);
        step = show(&mut two.mine, x);
    }
    set(&mut two.peer, &person(), &page, "title", json!("theirs"));
    two.agree(false);
    assert_eq!(two.mine.get(&id, "x").unwrap(), json!(3));
    assert_eq!(two.mine.list(&page, "shapes").unwrap(), std::slice::from_ref(&id));
    two.take_back(step);
    assert!(!two.mine.exists(&id) && two.mine.list(&page, "shapes").unwrap().is_empty());
    two.converge("given up");
    assert_eq!(two.peer.get(&page, "title").unwrap(), json!("theirs"));
}

/// What a peer put under a node the step made stays, as a root (rule L6).
#[test]
fn a_node_taken_back_leaves_what_others_put_under_it() {
    let (line, page, shape) = document();
    for back_first in [false, true] {
        let mut two = Two::on(&line);
        let node = two.mine.transact(&person(), |tx| tx.tree_create(&page, "outline", None, &shape)).unwrap();
        let step = two.mine.undo_step(PERSON);
        two.agree(true);
        if back_first {
            two.take_back(step);
            assert!(two.mine.tree(&page, "outline").unwrap().is_empty());
        }
        let place = |tx: &mut kition_kdm::Tx<'_>| {
            let child = tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))?;
            tx.tree_create(&page, "outline", Some(&node), &child).map(|_| child)
        };
        let child = two.peer.transact(&person(), place).unwrap();
        two.agree(false);
        if !back_first {
            two.take_back(step);
        }
        let tree = two.mine.tree(&page, "outline").unwrap();
        assert_eq!(tree.iter().map(|entry| (&entry.object, entry.parent.is_none())).collect::<Vec<_>>(), [(&child, true)], "{back_first}");
        two.converge("the child stays");
    }
}
