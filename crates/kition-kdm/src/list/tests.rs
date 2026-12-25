// Copied from kition-sdk crates/kition-kdm/src/list/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
use serde_json::{Map, Value, json};

use super::*;
use crate::{ActorId, DocId, KdmState, Origin, Schema};

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn new_shape(tx: &mut Tx<'_>) -> Result<ObjectId> {
    tx.create("Shape", fields(json!({ "kind": "rect", "x": 0, "y": 0 })))
}

fn page_with_shapes(count: usize) -> (KdmState, Vec<ObjectId>) {
    let schema = Schema::parse(include_str!("../../tests/fixtures/test-schema.json")).unwrap();
    let mut state = KdmState::create(std::sync::Arc::new(schema), DocId::new(), ActorId::from_u64(1).unwrap()).unwrap();
    let shapes = state
        .transact(&Origin::system("test"), |tx| {
            tx.create_with_id("Page", &page(), fields(json!({ "title": "One" })))?;
            (0..count)
                .map(|index| {
                    let shape = new_shape(tx)?;
                    tx.list_insert(&page(), "shapes", index, &shape)?;
                    Ok(shape)
                })
                .collect::<Result<Vec<_>>>()
        })
        .unwrap();
    (state, shapes)
}

fn page() -> ObjectId {
    ObjectId::from_string("page")
}

/// Lists the shapes at `order` of `shapes`; answers how many operations that took.
fn list(state: &mut KdmState, shapes: &[ObjectId], order: &[usize]) -> usize {
    let target: Vec<ObjectId> = order.iter().map(|&at| shapes[at].clone()).collect();
    let ops = state.transact(&Origin::system("test"), |tx| sync_list(tx, &page(), "shapes", &target)).unwrap();
    assert_eq!(state.list(&page(), "shapes").unwrap(), target);
    ops
}

#[test]
fn one_moved_element_is_one_operation() {
    let (mut state, shapes) = page_with_shapes(5);
    assert_eq!(list(&mut state, &shapes, &[1, 2, 3, 4, 0]), 1, "the first to the end");
    assert_eq!(list(&mut state, &shapes, &[0, 1, 2, 3, 4]), 1, "and back");
    assert_eq!(list(&mut state, &shapes, &[0, 3, 1, 2, 4]), 1);
    assert_eq!(list(&mut state, &shapes, &[4, 3, 2, 1, 0]), 3, "3 is before 2 and 1 already");
    assert_eq!(list(&mut state, &shapes, &[4, 3, 2, 1, 0]), 0);
}

#[test]
fn elements_are_removed_inserted_and_moved_together() {
    let (mut state, mut shapes) = page_with_shapes(4);
    shapes.push(state.transact(&Origin::system("test"), new_shape).unwrap());
    assert_eq!(list(&mut state, &shapes, &[3, 4, 0, 2]), 3);
    assert_eq!(list(&mut state, &shapes, &[3, 4]), 2);
    assert_eq!(list(&mut state, &shapes, &[3, 4, 1, 0]), 2, "appended");
    assert_eq!(list(&mut state, &shapes, &[]), 4);
    assert_eq!(list(&mut state, &shapes, &[2, 1]), 2, "an empty list is filled");
}

#[test]
fn an_element_listed_twice_is_listed_once() {
    let (mut state, shapes) = page_with_shapes(2);
    state.transact(&Origin::system("test"), |tx| tx.list_insert(&page(), "shapes", 2, &shapes[0])).unwrap();
    assert_eq!(list(&mut state, &shapes, &[0, 1]), 1);
}

#[test]
fn a_set_keeps_its_order_and_appends() {
    let (mut state, mut shapes) = page_with_shapes(4);
    shapes.push(state.transact(&Origin::system("test"), new_shape).unwrap());
    let target = [shapes[4].clone(), shapes[3].clone(), shapes[0].clone()];
    let mut sync = || state.transact(&Origin::system("test"), |tx| sync_set(tx, &page(), "shapes", &target)).unwrap();
    assert_eq!(sync(), 3, "two removed, one appended");
    assert_eq!(sync(), 0);
    assert_eq!(state.list(&page(), "shapes").unwrap(), [shapes[0].clone(), shapes[3].clone(), shapes[4].clone()]);
}

#[test]
fn a_changed_element_pairs_with_what_it_was() {
    let keyless = |values: &[i32]| values.iter().map(|value| (*value, ())).collect::<Vec<_>>();
    // 1 and 2 are untouched; 3 became 30, paired in its gap; 9 is new.
    assert_eq!(align(&keyless(&[1, 2, 3]), &keyless(&[1, 9, 2, 30])), [Some(0), None, Some(1), Some(2)]);
    assert_eq!(align(&[(1, 'a'), (2, 'b')], &[(20, 'b'), (10, 'a')]), [Some(1), Some(0)]);
    assert_eq!(align(&keyless(&[]), &keyless(&[1])), [None]);
}

#[test]
fn a_renamed_element_pairs_only_where_names_change() {
    // One element changed its value and its key between two untouched ones.
    let (before, after) = ([(1, 'a'), (2, 'b'), (3, 'c')], [(1, 'a'), (20, 'x'), (3, 'c')]);
    assert_eq!(align_named(&before, &after), [Some(0), Some(1), Some(2)]);
    assert_eq!(align(&before, &after), [Some(0), None, Some(2)]);
    // One deleted and one inserted in different gaps are two elements.
    assert_eq!(align_named(&before, &[(1, 'a'), (3, 'c'), (4, 'd')]), [Some(0), Some(2), None]);
}

#[test]
fn a_longest_increasing_run() {
    assert_eq!(longest_increasing(&[3, 0, 1, 2]), [1, 2, 3]);
    assert_eq!(longest_increasing(&[2.5, 1.0, 0.5]).len(), 1);
    assert_eq!(longest_increasing::<usize>(&[]), Vec::<usize>::new());
}
