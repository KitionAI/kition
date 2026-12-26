// Copied from kition-sdk crates/kition-kdm/tests/bulk_merge.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A draft that writes many keys of a map (a table's cells pasted or filled) merges into a document
//! that changed since in time proportional to its writes: each key's last write is read once, not
//! looked for in the whole draft (case regressions/issue-large-draft-merge).

use std::time::Instant;

use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin};
use serde_json::json;

mod common;
use common::{fields, person, schema};

/// Seconds per key to compare a draft that writes `count` keys of a sheet with a document in which a
/// person wrote another one, the fastest of three.
fn seconds_per_key(count: usize) -> f64 {
    let actor = |id| ActorId::from_u64(id).unwrap();
    let (mut line, sheet): (KdmState, ObjectId) = KdmState::create_with(schema(), DocId::new(), actor(1), &Origin::system("import"), |tx| {
        let sheet = tx.create("Sheet", fields(json!({})))?;
        for index in 0..=count {
            tx.map_set(&sheet, "cells", &format!("k{index:06}"), json!(index))?;
        }
        Ok(sheet)
    })
    .unwrap();
    let base = line.version();
    let mut draft = line.fork(actor(2)).unwrap();
    let write = |state: &mut KdmState, keys: std::ops::Range<usize>| {
        state
            .transact(&person(), |tx| {
                for index in keys {
                    tx.map_set(&sheet, "cells", &format!("k{index:06}"), json!("written"))?;
                }
                Ok(())
            })
            .unwrap();
    };
    write(&mut draft, 0..count);
    write(&mut line, count..count + 1);
    let changes = draft.export_changes(&base).unwrap();
    let fastest = (0..3)
        .map(|_| {
            let started = Instant::now();
            assert!(line.merge_conflicts(&changes).unwrap().is_empty());
            started.elapsed().as_secs_f64()
        })
        .fold(f64::INFINITY, f64::min);
    line.merge_changes(&changes, &Origin::agent("user:test")).unwrap();
    assert!((0..=count).step_by(97).all(|index| line.map_get(&sheet, "cells", &format!("k{index:06}")).unwrap() == json!("written")));
    fastest / count as f64
}

#[test]
fn a_large_draft_costs_about_the_same_per_key_to_merge_as_a_small_one() {
    let small = seconds_per_key(1_500);
    let large = seconds_per_key(24_000);
    println!("per key, 24,000 against 1,500: {:.2}", large / small);
    assert!(large < small * 4.0, "a draft of 24,000 keys costs {:.1} times as much per key as one of 1,500", large / small);
}
