// Copied from kition-sdk crates/kition-kdm/tests/live_editing.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Live editors share a save point and submit opaque batches to one ordered log.
mod common;

use std::sync::Arc;

use common::{fields, person};
use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Schema};
use serde_json::{Value, json};

fn actor(id: u64) -> ActorId {
    ActorId::from_u64(id).unwrap()
}

struct Document {
    line: KdmState,
    shape: ObjectId,
    page: ObjectId,
    sheet: ObjectId,
}

fn document() -> Document {
    let mut schema: Value = serde_json::from_str(include_str!("fixtures/test-schema.json")).unwrap();
    schema["types"]["Shape"]["fields"]["label"]["marks"] = json!({"color":{"expand":"none"}});
    schema["types"]["Page"]["fields"]["cover"] = json!({"kind":"ref","of":"Shape","optional":true});
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let (line, (shape, page, sheet)) = KdmState::create_with(schema, DocId::new(), actor(1), &person(), |tx| {
        let page = tx.create("Page", fields(json!({"title":"old"})))?;
        let shape = tx.create("Shape", fields(json!({"kind":"rect","x":0,"y":0})))?;
        tx.text_insert(&shape, "label", 0, "abcd")?;
        let sheet = tx.create("Sheet", fields(json!({})))?;
        Ok((shape, page, sheet))
    })
    .unwrap();
    Document { line, shape, page, sheet }
}

fn editor(line: &KdmState, id: u64) -> KdmState {
    let mut kdm_state = line.fork(actor(id)).unwrap();
    kdm_state.start_live(0).unwrap();
    kdm_state
}

fn pending(r: &KdmState) -> Vec<u8> {
    r.export_live().unwrap()
}

fn count(bytes: &[u8]) -> usize {
    serde_json::from_slice::<Value>(bytes).unwrap()["changes"].as_array().unwrap().len()
}

fn submit(author: &mut KdmState, peer: &mut KdmState, seq: u64) -> Vec<u8> {
    let bytes = pending(author);
    author.accept_live(seq, &bytes).unwrap();
    peer.receive_live(seq, &bytes).unwrap();
    bytes
}

fn submit_and_check_replay(author: &mut KdmState, peer: &mut KdmState, seq: u64, replay: &mut KdmState) {
    replay.import_changes(&submit(author, peer, seq)).unwrap();
    let expected = replay.snapshot().unwrap();
    assert_eq!(author.snapshot().unwrap(), expected);
    assert_eq!(peer.snapshot().unwrap(), expected);
}

#[test]
fn all_position_pairs_keep_the_intended_characters() {
    for remote_insert in [false, true] {
        for local_insert in [false, true] {
            for p in 0..4 {
                for q in 0..4 {
                    let Document { line, shape, .. } = document();
                    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
                    for (r, insert, index, value) in [(&mut a, remote_insert, p, "R"), (&mut b, local_insert, q, "L")] {
                        r.transact(&person(), |tx| {
                            if insert { tx.text_insert(&shape, "label", index, value) } else { tx.text_delete(&shape, "label", index, 1) }
                        })
                        .unwrap();
                    }
                    submit(&mut a, &mut b, 1);
                    let mut expected = String::new();
                    for (i, c) in "abcd".chars().enumerate() {
                        if remote_insert && i == p {
                            expected.push('R');
                        }
                        if local_insert && i == q {
                            expected.push('L');
                        }
                        if (remote_insert || i != p) && (local_insert || i != q) {
                            expected.push(c);
                        }
                    }
                    assert_eq!(b.text(&shape, "label").unwrap(), expected, "{remote_insert} {p}, {local_insert} {q}");
                    if !remote_insert && !local_insert && p == q {
                        assert_eq!(count(&pending(&b)), 0);
                    }
                }
            }
        }
    }
}

#[test]
fn range_properties_follow_survivors_and_local_writes_win_overlap() {
    let Document { line, shape, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    a.transact(&person(), |tx| {
        tx.text_mark(&shape, "label", 0, 4, "color", json!("red"))?;
        tx.text_delete(&shape, "label", 0, 1)?;
        tx.text_insert(&shape, "label", 1, "X")
    })
    .unwrap();
    b.transact(&person(), |tx| tx.text_mark(&shape, "label", 0, 3, "color", json!("blue"))).unwrap();
    submit(&mut a, &mut b, 1);
    let runs = b.text_delta(&shape, "label").unwrap();
    assert_eq!(
        runs.iter().map(|r| (r.insert.as_str(), &r.attributes["color"])).collect::<Vec<_>>(),
        vec![("b", &json!("blue")), ("X", &json!("red")), ("c", &json!("blue")), ("d", &json!("red"))]
    );
    submit(&mut b, &mut a, 2);
    assert_eq!(a.content_snapshot().unwrap(), b.content_snapshot().unwrap());
}

#[test]
fn deletion_wins_and_a_pending_register_shadows_the_agreed_write() {
    for local_delete in [true, false] {
        let Document { mut line, shape, page, .. } = document();
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        for (r, delete, title) in [(&mut a, !local_delete, "remote"), (&mut b, local_delete, "local")] {
            r.transact(&person(), |tx| {
                tx.set(&page, "title", json!(title))?;
                if delete { tx.delete(&shape) } else { tx.text_insert(&shape, "label", 1, "Q") }
            })
            .unwrap();
        }
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        assert!(!b.exists(&shape));
        assert_eq!(b.get(&page, "title").unwrap(), json!("local"));
        submit_and_check_replay(&mut b, &mut a, 2, &mut line);
        assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
        b.undo().unwrap();
        assert_eq!(b.get(&page, "title").unwrap(), json!("old"));
        submit_and_check_replay(&mut b, &mut a, 3, &mut line);
        assert!(b.redo().unwrap().is_done());
        assert_eq!(b.get(&page, "title").unwrap(), json!("local"));
        submit_and_check_replay(&mut b, &mut a, 4, &mut line);
        assert!(a.undo().unwrap().is_done());
        assert_eq!(a.get(&page, "title").unwrap(), json!("old"));
        submit_and_check_replay(&mut a, &mut b, 5, &mut line);
    }
}

#[test]
fn either_map_writer_can_restore_the_key_it_saw() {
    for old in [Some(json!("old")), None] {
        let Document { mut line, sheet, .. } = document();
        if let Some(value) = &old {
            line.transact(&person(), |tx| tx.map_set(&sheet, "cells", "k", value.clone())).unwrap();
        }
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        for (editor, value) in [(&mut a, "remote"), (&mut b, "local")] {
            editor.transact(&person(), |tx| tx.map_set(&sheet, "cells", "k", json!(value))).unwrap();
        }
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        // The key stays pending through another receive.
        a.transact(&person(), |tx| tx.map_set(&sheet, "cells", "other", json!(1))).unwrap();
        line.import_changes(&submit(&mut a, &mut b, 2)).unwrap();
        submit_and_check_replay(&mut b, &mut a, 3, &mut line);
        assert!(b.undo().unwrap().is_done());
        assert_eq!(b.map_entries(&sheet, "cells").unwrap().iter().any(|(key, _)| key == "k"), old.is_some());
        let old = old.unwrap_or(Value::Null);
        assert_eq!(b.map_get(&sheet, "cells", "k").unwrap(), old);
        assert_eq!(b.map_get(&sheet, "cells", "other").unwrap(), json!(1));
        submit_and_check_replay(&mut b, &mut a, 4, &mut line);
        assert!(b.redo().unwrap().is_done());
        assert_eq!(b.map_get(&sheet, "cells", "k").unwrap(), json!("local"));
        submit_and_check_replay(&mut b, &mut a, 5, &mut line);
        // Take back the two submissions by the first writer in their own order.
        assert!(a.undo().unwrap().is_done());
        submit_and_check_replay(&mut a, &mut b, 6, &mut line);
        assert_eq!(a.map_get(&sheet, "cells", "k").unwrap(), json!("local"));
        assert!(a.undo().unwrap().is_done());
        assert_eq!(a.map_get(&sheet, "cells", "k").unwrap(), old);
        submit_and_check_replay(&mut a, &mut b, 7, &mut line);
    }
}

#[test]
fn the_first_writer_can_undo_as_soon_as_the_overwrite_is_agreed() {
    let Document { mut line, shape, page, sheet } = document();
    let write = |r: &mut KdmState, value: &str| {
        r.transact(&person(), |tx| {
            tx.set(&page, "title", json!(value))?;
            tx.map_set(&sheet, "cells", "k", json!(value))?;
            tx.text_mark(&shape, "label", 1, 3, "color", json!(value))
        })
        .unwrap();
    };
    write(&mut line, "old");
    let old = line.content_snapshot().unwrap();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    write(&mut a, "remote");
    write(&mut b, "local");
    line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
    let remote = line.snapshot().unwrap();
    let version = line.version();
    submit_and_check_replay(&mut b, &mut a, 2, &mut line);
    // Rewinding the ordered log can still recover the first write from the second writer.
    assert_eq!(b.fork_at(&version, actor(4)).unwrap().snapshot().unwrap(), remote);
    let local = line.content_snapshot().unwrap();
    assert!(a.undo().unwrap().is_done());
    assert_eq!(a.content_snapshot().unwrap(), old);
    submit_and_check_replay(&mut a, &mut b, 3, &mut line);
    assert!(a.redo().unwrap().is_done());
    assert_eq!(a.content_snapshot().unwrap(), local);
    submit_and_check_replay(&mut a, &mut b, 4, &mut line);
}

#[test]
fn either_mark_writer_can_restore_the_values_on_its_surviving_range() {
    let Document { mut line, shape, .. } = document();
    line.transact(&person(), |tx| {
        tx.text_mark(&shape, "label", 0, 2, "color", json!("old"))?;
        tx.text_mark(&shape, "label", 2, 3, "color", json!("green"))
    })
    .unwrap();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    b.transact(&person(), |tx| tx.text_mark(&shape, "label", 0, 4, "color", json!("local"))).unwrap();
    a.transact(&person(), |tx| {
        tx.text_insert(&shape, "label", 2, "X")?;
        tx.text_mark(&shape, "label", 2, 3, "color", json!("inserted"))?;
        tx.text_delete(&shape, "label", 0, 1)
    })
    .unwrap();
    line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
    a.transact(&person(), |tx| tx.text_mark(&shape, "label", 0, 4, "color", json!("remote"))).unwrap();
    line.import_changes(&submit(&mut a, &mut b, 2)).unwrap();
    let runs = |r: &KdmState| {
        r.text_delta(&shape, "label").unwrap().into_iter().map(|run| (run.insert, run.attributes.get("color").cloned())).collect::<Vec<_>>()
    };
    let run = |s: &str, color: &str| (s.to_owned(), Some(json!(color)));
    let local = vec![run("b", "local"), run("X", "remote"), run("cd", "local")];
    assert_eq!(runs(&b), local);
    submit_and_check_replay(&mut b, &mut a, 3, &mut line);
    assert!(b.undo().unwrap().is_done());
    assert_eq!(runs(&b), vec![run("b", "old"), run("X", "remote"), run("c", "green"), ("d".into(), None)]);
    submit_and_check_replay(&mut b, &mut a, 4, &mut line);
    assert!(b.redo().unwrap().is_done());
    assert_eq!(runs(&b), local);
    submit_and_check_replay(&mut b, &mut a, 5, &mut line);
    assert!(a.undo().unwrap().is_done());
    assert_eq!(runs(&a), vec![run("b", "old"), run("X", "inserted"), run("c", "green"), ("d".into(), None)]);
    submit_and_check_replay(&mut a, &mut b, 6, &mut line);
}

#[test]
fn undo_and_redo_append_inverses_across_other_authors() {
    let Document { line, shape, page, sheet } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    a.transact(&person(), |tx| {
        tx.text_insert(&shape, "label", 1, "XY")?;
        tx.map_set(&sheet, "cells", "k", json!(1))?;
        tx.set(&page, "title", json!("mine"))
    })
    .unwrap();
    submit(&mut a, &mut b, 1);
    b.transact(&person(), |tx| {
        tx.text_insert(&shape, "label", 2, "!")?;
        tx.text_delete(&shape, "label", 3, 1)?;
        tx.map_set(&sheet, "cells", "k", json!(2))?;
        tx.set(&page, "title", json!("later"))
    })
    .unwrap();
    submit(&mut b, &mut a, 2);
    assert!(a.undo().unwrap().is_done());
    assert_eq!(a.text(&shape, "label").unwrap(), "a!bcd");
    assert_eq!(a.get(&page, "title").unwrap(), json!("old"));
    assert_eq!(a.map_get(&sheet, "cells", "k").unwrap(), Value::Null);
    submit(&mut a, &mut b, 3);
    assert!(a.redo().unwrap().is_done());
    assert_eq!(a.text(&shape, "label").unwrap(), "aX!bcd");
    assert_eq!(a.get(&page, "title").unwrap(), json!("later"));
    assert_eq!(a.map_get(&sheet, "cells", "k").unwrap(), json!(2));
    submit(&mut a, &mut b, 4);
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
}

#[test]
fn a_later_removal_cancels_the_only_inverse() {
    let Document { line, shape, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 1, "X")).unwrap();
    submit(&mut a, &mut b, 1);
    b.transact(&person(), |tx| tx.text_delete(&shape, "label", 1, 1)).unwrap();
    submit(&mut b, &mut a, 2);
    assert!(!a.undo().unwrap().is_done());
    assert_eq!(count(&pending(&a)), 0);
    assert_eq!(a.text(&shape, "label").unwrap(), "abcd");
}

#[test]
fn undo_consumes_one_submission_even_if_a_peer_removed_its_entire_effect() {
    let Document { line, shape, page, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    a.transact(&person(), |tx| tx.set(&page, "title", json!("first"))).unwrap();
    submit(&mut a, &mut b, 1);
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 1, "X")).unwrap();
    submit(&mut a, &mut b, 2);
    b.transact(&person(), |tx| tx.text_delete(&shape, "label", 1, 1)).unwrap();
    submit(&mut b, &mut a, 3);

    let version = a.version();
    let undo = a.undo().unwrap();
    assert!(!undo.is_done());
    assert_eq!(undo.passed.len(), 1);
    assert_eq!(a.version(), version);
    assert_eq!(count(&pending(&a)), 0);
    assert_eq!(a.get(&page, "title").unwrap(), json!("first"));
    assert!(a.undo().unwrap().is_done());
    submit(&mut a, &mut b, 4);
    assert_eq!(b.get(&page, "title").unwrap(), json!("old"));
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
}

#[test]
fn an_acknowledgement_covers_only_the_bytes_submitted() {
    let Document { line, shape, .. } = document();
    let mut a = editor(&line, 2);
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "A")).unwrap();
    let first = pending(&a);
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 1, "B")).unwrap();
    assert!(a.accept_live(2, &first).is_err());
    assert!(a.receive_live(2, &first).is_err());
    assert_eq!(count(&pending(&a)), 2);
    a.accept_live(1, &first).unwrap();
    assert_eq!(count(&pending(&a)), 1);
    assert!(a.accept_live(2, &first).is_err());
    assert_eq!(a.text(&shape, "label").unwrap(), "ABabcd");
}

struct Random(u64);
impl Random {
    fn pick(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.0 >> 32) as usize) % limit
    }
}

fn schedule(seed: u64, editors: usize) {
    let Document { mut line, shape, page, sheet } = document();
    let save = line.fork(actor(10)).unwrap();
    let mut log: Vec<Vec<u8>> = Vec::new();
    let mut peers: Vec<_> = (0..editors).map(|i| (editor(&line, 2 + i as u64), 0)).collect();
    let mut rng = Random(seed);
    for turn in 0..(80 + editors) {
        let i = if turn < 80 { rng.pick(editors) } else { turn - 80 };
        let (r, synced) = &mut peers[i];
        if turn < 80 && rng.pick(3) != 0 {
            let len = r.text(&shape, "label").unwrap().chars().count();
            let list = r.list(&page, "shapes").unwrap();
            let tree = r.tree(&page, "outline").unwrap();
            let kind = rng.pick(15);
            let r_candidates: Vec<_> = r.objects_of_type("Shape").into_iter().filter(|id| r.get(id, "kind").unwrap() == "ellipse").collect();
            r.transact(&person(), |tx| match kind {
                0 => tx.set(&page, "title", json!(turn.to_string())),
                1 => tx.map_set(&sheet, "cells", &rng.pick(3).to_string(), json!(turn)),
                2 if len > 0 => tx.text_delete(&shape, "label", rng.pick(len), 1),
                3 if len > 0 => tx.text_mark(&shape, "label", 0, 1 + rng.pick(len), "color", json!(i)),
                4 if !list.is_empty() => tx.list_remove(&page, "shapes", rng.pick(list.len())),
                5 if !tree.is_empty() => tx.tree_delete(&page, "outline", &tree[rng.pick(tree.len())].node),
                8 if list.len() > 1 => tx.list_move(&page, "shapes", rng.pick(list.len()), rng.pick(list.len())),
                9 => tx.map_delete(&sheet, "cells", &rng.pick(3).to_string()),
                10 | 11 => {
                    let objects = &r_candidates;
                    if objects.is_empty() {
                        tx.create("Shape", fields(json!({"kind":"ellipse","x":1,"y":1})))?;
                        Ok(())
                    } else if kind == 10 {
                        tx.delete(&objects[rng.pick(objects.len())])
                    } else {
                        tx.set(&objects[rng.pick(objects.len())], "y", json!(turn))
                    }
                }
                6 | 7 => {
                    let made = tx.create("Shape", fields(json!({"kind":"rect","x":0,"y":0})))?;
                    tx.list_insert(&page, "shapes", rng.pick(list.len() + 1), &made)?;
                    tx.tree_create(&page, "outline", None, &made)?;
                    Ok(())
                }
                _ => tx.text_insert(&shape, "label", rng.pick(len + 1), "\u{1f342}"),
            })
            .unwrap();
        } else {
            while *synced < log.len() {
                r.receive_live((*synced + 1) as u64, &log[*synced]).unwrap();
                *synced += 1;
                let mut replay = save.fork(actor(20)).unwrap();
                for batch in &log[..*synced] {
                    replay.import_changes(batch).unwrap();
                }
                replay.import_changes(&pending(r)).unwrap();
                assert_eq!(replay.content_snapshot().unwrap(), r.content_snapshot().unwrap(), "rebase at turn {turn}");
            }
            let batch = pending(r);
            if count(&batch) > 0 {
                line.import_changes(&batch).unwrap();
                log.push(batch);
                *synced += 1;
                r.accept_live(*synced as u64, &log[*synced - 1]).unwrap();
                assert_eq!(r.snapshot().unwrap(), line.snapshot().unwrap());
            }
        }
    }
    let mut replay = save;
    for batch in &log {
        replay.import_changes(batch).unwrap();
    }
    for (mut r, synced) in peers {
        for (n, batch) in log.iter().enumerate().skip(synced) {
            r.receive_live((n + 1) as u64, batch).unwrap();
        }
        assert_eq!(r.snapshot().unwrap(), replay.snapshot().unwrap());
    }
}

#[test]
fn seeded_schedules_converge_to_save_point_plus_log() {
    for editors in [2, 3] {
        for seed in 1..=64 {
            eprintln!("editors={editors} seed={seed}");
            schedule(seed, editors);
        }
    }
}

#[test]
fn list_positions_distinguish_two_occurrences_of_one_object() {
    for insert in [true, false] {
        let Document { mut line, shape, page, .. } = document();
        line.transact(&person(), |tx| {
            tx.list_insert(&page, "shapes", 0, &shape)?;
            tx.list_insert(&page, "shapes", 1, &shape)
        })
        .unwrap();
        let (mut first, mut second) = (editor(&line, 2), editor(&line, 3));
        for (i, r) in [&mut first, &mut second].into_iter().enumerate() {
            r.transact(&person(), |tx| if insert { tx.list_insert(&page, "shapes", 1, &shape) } else { tx.list_remove(&page, "shapes", i) }).unwrap();
        }
        submit(&mut first, &mut second, 1);
        assert_eq!(second.list(&page, "shapes").unwrap().len(), if insert { 4 } else { 0 });
        submit(&mut second, &mut first, 2);
        assert_eq!(first.snapshot().unwrap(), second.snapshot().unwrap());
    }
}

#[test]
fn deleting_a_tree_parent_keeps_a_concurrently_added_child_as_a_root() {
    let Document { mut line, page, shape, .. } = document();
    let parent = line.transact(&person(), |tx| tx.tree_create(&page, "outline", None, &shape)).unwrap();
    for local_delete in [false, true] {
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        let (placing, deleting) = if local_delete { (&mut a, &mut b) } else { (&mut b, &mut a) };
        let child = placing
            .transact(&person(), |tx| {
                let child = tx.create("Shape", fields(json!({"kind":"rect","x":0,"y":0})))?;
                tx.tree_create(&page, "outline", Some(&parent), &child)?;
                Ok(child)
            })
            .unwrap();
        deleting.transact(&person(), |tx| tx.delete(&shape)).unwrap();
        submit(&mut a, &mut b, 1);
        assert!(!b.exists(&shape));
        let tree = b.tree(&page, "outline").unwrap();
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].object, child);
        assert!(tree[0].parent.is_none());
        submit(&mut b, &mut a, 2);
        assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
    }
}

#[test]
fn an_open_typing_group_can_span_two_distinct_submissions() {
    let Document { line, shape, .. } = document();
    let mut a = editor(&line, 2);
    a.begin_undo_group().unwrap();
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "A")).unwrap();
    let first = pending(&a);
    a.transact(&person(), |tx| tx.text_insert(&shape, "label", 1, "B")).unwrap();
    a.accept_live(1, &first).unwrap();
    a.accept_live(2, &pending(&a)).unwrap();
    a.end_undo_group();
    assert!(a.undo().unwrap().is_done());
    assert_eq!(a.text(&shape, "label").unwrap(), "Aabcd");
}

/// regressions/issue-undo-steps-by-number: a kit that keeps a label per undo step reads which of its steps an
/// agreed batch made one, and that a group agreed to in part is two.
#[test]
fn the_undo_steps_say_by_their_numbers_which_an_agreed_batch_made_one() {
    let person_steps = |a: &KdmState| a.undo_steps(kition_kdm::UndoScope::Person);
    let Document { line, shape, .. } = document();
    let mut a = editor(&line, 2);
    let write = |a: &mut KdmState, field: &str, value: i64| {
        a.transact(&person(), |tx| tx.set(&shape, field, json!(value))).unwrap();
        a.undo_step(kition_kdm::UndoScope::Person)
    };
    assert_eq!(person_steps(&a), Vec::<Vec<u64>>::new());
    let (first, second) = (write(&mut a, "x", 1), write(&mut a, "x", 2));
    let sent = pending(&a);
    let third = write(&mut a, "x", 3);
    assert_eq!(person_steps(&a), [[first], [second], [third]]);
    a.accept_live(1, &sent).unwrap();
    assert_eq!(person_steps(&a), [vec![first, second], vec![third]]);

    a.begin_undo_group().unwrap();
    let dragged = write(&mut a, "y", 1);
    let sent = pending(&a);
    assert_eq!(write(&mut a, "y", 2), dragged);
    assert_eq!(person_steps(&a), [vec![first, second], vec![third], vec![dragged]]);
    a.accept_live(2, &sent).unwrap();
    a.end_undo_group();
    assert_eq!(person_steps(&a), [vec![first, second], vec![third, dragged], vec![dragged]]);
    assert_eq!(a.undo_steps(kition_kdm::UndoScope::Agent), Vec::<Vec<u64>>::new());

    for (x, y) in [(3, 1), (2, 0), (0, 0)] {
        assert!(a.undo().unwrap().is_done());
        assert_eq!((a.get(&shape, "x").unwrap(), a.get(&shape, "y").unwrap()), (json!(x), json!(y)));
    }
    assert_eq!(person_steps(&a), Vec::<Vec<u64>>::new());
}

/// regressions/issue-undo-limit-after-live-grouping: the batch the server agreed to parts the open typing
/// group in two steps, which are no more than the kit keeps.
#[test]
fn parting_an_open_group_keeps_no_more_steps_than_the_limit() {
    for limit in [1, 2] {
        let Document { line, shape, .. } = document();
        let mut a = editor(&line, 2);
        a.set_undo_limit(limit);
        let depth = |a: &KdmState| a.undo_depth(kition_kdm::UndoScope::Person);
        a.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "0")).unwrap();
        a.accept_live(1, &pending(&a)).unwrap();
        a.begin_undo_group().unwrap();
        a.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, "A")).unwrap();
        let first = pending(&a);
        a.transact(&person(), |tx| tx.text_insert(&shape, "label", 1, "B")).unwrap();
        a.accept_live(2, &first).unwrap();
        assert_eq!(depth(&a), limit);
        a.end_undo_group();
        for typed in ["C", "D"] {
            a.transact(&person(), |tx| tx.text_insert(&shape, "label", 0, typed)).unwrap();
            assert_eq!(depth(&a), limit);
        }
    }
}

/// Others delete the object the open group wrote on, and nothing is left of its step: what the group does
/// next is a step of its own, and undoing it leaves the step from before the group.
#[test]
fn a_group_whose_step_comes_to_nothing_joins_no_step_from_before_it() {
    let Document { line, shape, page, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    let title = |r: &mut KdmState, title: &str| r.transact(&person(), |tx| tx.set(&page, "title", json!(title))).unwrap();
    title(&mut a, "before");
    a.begin_undo_group().unwrap();
    a.transact(&person(), |tx| tx.set(&shape, "x", json!(5))).unwrap();
    b.transact(&person(), |tx| tx.delete(&shape)).unwrap();
    submit(&mut b, &mut a, 1);
    title(&mut a, "in the group");
    a.end_undo_group();
    for left in ["before", "old"] {
        assert!(a.undo().unwrap().is_done());
        assert_eq!(a.get(&page, "title").unwrap(), json!(left));
    }
    assert!(!a.undo().unwrap().is_done());
}

/// What the server has agreed to is not taken back under it: a group that began before that stays
/// open and whole, and what is written after it reaches the others.
#[test]
fn a_group_the_server_has_agreed_to_is_not_cancelled() {
    let Document { line, page, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    let title = |r: &mut KdmState, title: &str| r.transact(&person(), |tx| tx.set(&page, "title", json!(title))).unwrap();
    a.begin_undo_group().unwrap();
    title(&mut a, "A");
    submit(&mut a, &mut b, 1);
    let (version, state) = (a.version(), a.snapshot().unwrap());
    assert!(matches!(a.cancel_undo_group(), Err(kition_kdm::KdmError::HistoryMissing(_))));
    assert!(a.in_undo_group());
    assert_eq!((a.version(), a.snapshot().unwrap()), (version, state));
    title(&mut a, "B");
    submit(&mut a, &mut b, 2);
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());

    // One that began where the server is goes back to there, also with others' changes before it.
    a.end_undo_group();
    title(&mut b, "C");
    submit(&mut b, &mut a, 3);
    let (version, state) = (a.version(), a.snapshot().unwrap());
    a.begin_undo_group().unwrap();
    title(&mut a, "D");
    a.cancel_undo_group().unwrap();
    assert_eq!((a.version(), a.snapshot().unwrap()), (version, state));
    assert_eq!(count(&pending(&a)), 0);
    title(&mut a, "E");
    submit(&mut a, &mut b, 4);
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
}

/// Changes that wait are taken back to the version read before the first of them, as to one between them; what the
/// server agreed to stays.
#[test]
fn changes_that_wait_are_taken_back_to_the_version_before_the_first() {
    let Document { line, page, shape, .. } = document();
    let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
    let title = |r: &mut KdmState, title: &str| r.transact(&person(), |tx| tx.set(&page, "title", json!(title))).unwrap();
    let start = a.version();
    title(&mut b, "theirs");
    submit(&mut b, &mut a, 1);
    let (before, state) = (a.version(), a.snapshot().unwrap());
    title(&mut a, "A");
    let between = a.version();
    a.transact(&person(), |tx| tx.set(&shape, "x", json!(5))).unwrap();
    assert_eq!(a.take_back_to(&between).unwrap(), [shape.clone()].into());
    assert_eq!(a.get(&page, "title").unwrap(), json!("A"));
    assert_eq!(a.take_back_to(&before).unwrap(), [page.clone()].into());
    assert_eq!((a.version(), a.snapshot().unwrap()), (before.clone(), state));
    assert_eq!(count(&pending(&a)), 0);
    assert!(!a.undo().unwrap().is_done(), "the steps go with the changes");
    // Nothing waits: there is nothing to take back, and nothing before it is.
    assert!(a.take_back_to(&before).unwrap().is_empty());
    title(&mut a, "B");
    assert!(matches!(a.take_back_to(&start), Err(kition_kdm::KdmError::HistoryMissing(_))));
    assert_eq!(a.get(&page, "title").unwrap(), json!("B"));
    submit(&mut a, &mut b, 2);
    assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
}

/// A change may put an object in a list before it makes it. The entry stays when others changed the
/// document meanwhile, whichever came first and whether one change does both or two.
#[test]
fn an_object_put_in_a_list_before_it_is_made_stays_there() {
    for (listed_first, two_changes) in [(true, false), (false, false), (true, true), (false, true)] {
        let Document { mut line, page, .. } = document();
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        let made = ObjectId::from_string("made-later");
        let step = |tx: &mut kition_kdm::Tx<'_>, list: bool| {
            if list {
                tx.list_insert(&page, "shapes", 0, &made)
            } else {
                tx.create_with_id("Shape", &made, fields(json!({"kind":"rect","x":0,"y":0}))).map(drop)
            }
        };
        if two_changes {
            b.transact(&person(), |tx| step(tx, listed_first)).unwrap();
            b.transact(&person(), |tx| step(tx, !listed_first)).unwrap();
        } else {
            b.transact(&person(), |tx| {
                step(tx, listed_first)?;
                step(tx, !listed_first)
            })
            .unwrap();
        }
        a.transact(&person(), |tx| tx.set(&page, "title", json!("remote"))).unwrap();
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        assert!(b.exists(&made));
        assert_eq!(b.list(&page, "shapes").unwrap(), std::slice::from_ref(&made), "{listed_first} {two_changes}");
        submit_and_check_replay(&mut b, &mut a, 2, &mut line);
        assert_eq!(a.list(&page, "shapes").unwrap(), [made]);
    }
}

/// An object that others deleted is not put in a list, also when an undo that would give it back
/// lists it first.
#[test]
fn an_object_others_deleted_is_not_put_in_a_list() {
    for undone in [false, true] {
        let Document { mut line, shape, page, .. } = document();
        if undone {
            line.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &shape)).unwrap();
        }
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        if undone {
            b.transact(&person(), |tx| {
                tx.delete(&shape)?;
                tx.list_remove(&page, "shapes", 0)
            })
            .unwrap();
            assert!(b.undo().unwrap().is_done());
            assert_eq!(b.list(&page, "shapes").unwrap(), std::slice::from_ref(&shape));
        } else {
            b.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &shape)).unwrap();
        }
        a.transact(&person(), |tx| tx.delete(&shape)).unwrap();
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        assert!(!b.exists(&shape));
        assert!(b.list(&page, "shapes").unwrap().is_empty(), "{undone}");
        if count(&pending(&b)) > 0 {
            submit_and_check_replay(&mut b, &mut a, 2, &mut line);
        }
    }
}

/// An insertion that is dropped, for others deleted its object, was there for its author: what the
/// author did to the list after it keeps its place without it, in one change or in two, and so does
/// what an undo takes back, whether it came before the deletion or after.
#[test]
fn what_follows_a_dropped_insertion_in_a_list_keeps_its_place() {
    for (two_changes, undone_before) in [(true, false), (false, false), (true, true)] {
        let Document { mut line, shape: dropped, page, .. } = document();
        let shapes = line
            .transact(&person(), |tx| {
                let mut made = Vec::new();
                for index in 0..3 {
                    made.push(tx.create("Shape", fields(json!({"kind":"rect","x":index,"y":0})))?);
                    tx.list_insert(&page, "shapes", index, &made[index])?;
                }
                Ok(made)
            })
            .unwrap();
        let [first, second, third] = shapes.as_slice() else { panic!("three shapes") };
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        if undone_before {
            b.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &dropped)).unwrap();
            assert!(b.undo().unwrap().is_done());
        }
        let insert = |tx: &mut kition_kdm::Tx<'_>| tx.list_insert(&page, "shapes", 0, &dropped);
        // The third shape, after the inserted one and before the others.
        let reorder = |tx: &mut kition_kdm::Tx<'_>| tx.list_move(&page, "shapes", 3, 1);
        if two_changes {
            b.transact(&person(), insert).unwrap();
            b.transact(&person(), reorder).unwrap();
        } else {
            b.transact(&person(), |tx| insert(tx).and_then(|()| reorder(tx))).unwrap();
        }
        assert_eq!(b.list(&page, "shapes").unwrap(), [dropped.clone(), third.clone(), first.clone(), second.clone()]);
        a.transact(&person(), |tx| tx.delete(&dropped)).unwrap();
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        let moved = [third.clone(), first.clone(), second.clone()];
        assert_eq!(b.list(&page, "shapes").unwrap(), moved, "{two_changes} {undone_before}");
        submit_and_check_replay(&mut b, &mut a, 2, &mut line);
        assert_eq!(a.list(&page, "shapes").unwrap(), moved);
        // One undo or two: the shapes are back in their order, and none is taken out for the dropped one.
        while b.undo().unwrap().is_done() {}
        assert_eq!(b.list(&page, "shapes").unwrap(), shapes, "{two_changes} {undone_before}");
    }
}

/// Two editors make objects of different types under one id: the one the server agreed to first
/// stays, the other is left out with what its author wrote to it and the places it had, whichever
/// type came first. Both go on, and what its author did elsewhere is there, also a text that is the
/// same as the id: a field that holds ids alone refers to the object. (It was refused whole, and nothing
/// of the others reached that editor again.)
#[test]
fn an_id_others_gave_an_object_of_another_type_does_not_stop_an_editor() {
    for (shape_first, text) in [(false, "second"), (true, "second"), (false, "one-id"), (true, "one-id")] {
        let Document { mut line, shape, page, sheet } = document();
        line.transact(&person(), |tx| tx.list_insert(&page, "shapes", 0, &shape)).unwrap();
        let (mut a, mut b) = (editor(&line, 2), editor(&line, 3));
        let id = ObjectId::from_string("one-id");
        let make = |r: &mut KdmState, ty: &str, title: &str| {
            r.transact(&person(), |tx| {
                if ty == "Shape" {
                    tx.create_with_id("Shape", &id, fields(json!({"kind":"rect","x":0,"y":0})))?;
                    tx.list_insert(&page, "shapes", 0, &id)?;
                    tx.set(&page, "cover", json!("one-id"))?;
                } else {
                    tx.create_with_id("Sheet", &id, fields(json!({})))?;
                }
                tx.map_set(&sheet, "cells", "k", json!(title))?;
                tx.set(&page, "title", json!(title))
            })
            .unwrap();
            if ty == "Shape" {
                r.transact(&person(), |tx| {
                    tx.set(&id, "x", json!(5))?;
                    tx.text_insert(&id, "label", 0, "mine")?;
                    tx.list_move(&page, "shapes", 0, 1)
                })
                .unwrap();
                r.transact(&person(), |tx| tx.delete(&id)).unwrap();
                assert!(r.undo().unwrap().is_done());
            }
        };
        let (first, second) = if shape_first { ("Shape", "Sheet") } else { ("Sheet", "Shape") };
        make(&mut a, first, "first");
        make(&mut b, second, text);
        line.import_changes(&submit(&mut a, &mut b, 1)).unwrap();
        for r in [&a, &b] {
            assert_eq!(r.object_type(&id).unwrap(), first);
            let listed = if shape_first { vec![shape.clone(), id.clone()] } else { vec![shape.clone()] };
            assert_eq!(r.list(&page, "shapes").unwrap(), listed, "{first}");
            assert_eq!(r.get(&page, "cover").unwrap(), if shape_first { json!("one-id") } else { Value::Null }, "{first}");
        }
        assert_eq!(b.get(&page, "title").unwrap(), json!(text));
        assert_eq!(b.map_get(&sheet, "cells", "k").unwrap(), json!(text));
        submit_and_check_replay(&mut b, &mut a, 2, &mut line);
        // Both write on, the second editor to the object that is there too.
        b.transact(&person(), |tx| tx.delete(&id)).unwrap();
        submit_and_check_replay(&mut b, &mut a, 3, &mut line);
        assert!(!a.exists(&id));
    }
}
