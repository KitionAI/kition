// Copied from kition-sdk crates/kition-kdm/tests/marks.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Marks on text (rule M19): schema declarations, transactions, reads, the canonical state, and
//! what text typed at a mark's ends takes. `packages/kdm/test/marks.test.ts` is the TypeScript twin; the canonical
//! texts asserted here are asserted there too, so both implementations write the same state.

use std::sync::Arc;

use kition_kdm::{ActorId, DocId, Expand, KdmError, KdmState, ObjectId, Origin, Schema, TextRun, UndoScope};
use serde_json::{Value, json};

mod common;
use common::{QUARTER, fields, from_code_points, person};

fn marks_schema() -> Arc<Schema> {
    Arc::new(Schema::parse(include_str!("fixtures/marks-schema.json")).expect("marks schema parses"))
}

const DOC: &str = "01920000-0000-7000-8000-0000000000bb";

fn kdm_state(actor: u64) -> KdmState {
    KdmState::create(marks_schema(), DocId::parse(DOC).unwrap(), ActorId::from_u64(actor).unwrap()).unwrap()
}

fn id(text: &str) -> ObjectId {
    ObjectId::from_string(text.to_owned())
}

/// A KDM state holding paragraph `p1` with `text` in its marked field.
fn paragraph(actor: u64, text: &str) -> KdmState {
    let mut kdm_state = kdm_state(actor);
    kdm_state
        .transact(&person(), |tx| {
            let para = tx.create_with_id("Para", &id("p1"), fields(json!({})))?;
            tx.text_insert(&para, "text", 0, text)
        })
        .unwrap();
    kdm_state
}

/// A second KDM state of `kdm_state`'s document, loaded from its snapshot.
fn peer(kdm_state: &KdmState, actor: u64) -> KdmState {
    KdmState::load(marks_schema(), &kdm_state.snapshot().unwrap(), ActorId::from_u64(actor).unwrap()).unwrap()
}

fn run(text: &str, marks: Value) -> TextRun {
    let mut out = TextRun::new(text);
    for (key, value) in marks.as_object().cloned().unwrap_or_default() {
        out = out.with(key, value);
    }
    out
}

fn delta(kdm_state: &KdmState) -> Vec<TextRun> {
    kdm_state.text_delta(&id("p1"), "text").unwrap()
}

/// The canonical text of a paragraph whose text is "Hello world", bold over "Hello", italic over
/// "lo wo", and a link over "world". The TypeScript twin asserts the same text.
const MARKED_PARAGRAPH: &str = r#""p1":{"$type":"Para","plain":"","text":[{"attributes":{"bold":true},"insert":"Hel"},{"attributes":{"bold":true,"italic":true},"insert":"lo"},{"attributes":{"italic":true},"insert":" "},{"attributes":{"italic":true,"link":"https://x"},"insert":"wo"},{"attributes":{"link":"https://x"},"insert":"rld"}]}"#;

#[test]
fn the_canonical_state_holds_a_marked_fields_runs_and_a_plain_fields_string() {
    let mut kdm_state = paragraph(1, "Hello world");
    kdm_state
        .transact(&person(), |tx| {
            let para = id("p1");
            tx.text_mark(&para, "text", 0, 5, "bold", json!(true))?;
            tx.text_mark(&para, "text", 3, 8, "italic", json!(true))?;
            tx.text_mark(&para, "text", 6, 11, "link", json!("https://x"))
        })
        .unwrap();
    let state = kdm_state.state_json().unwrap().to_string();
    assert!(state.contains(MARKED_PARAGRAPH), "{state}");
    assert_eq!(kdm_state.text(&id("p1"), "text").unwrap(), "Hello world", "the plain read is unchanged");
    assert_eq!(
        delta(&kdm_state),
        vec![
            run("Hel", json!({ "bold": true })),
            run("lo", json!({ "bold": true, "italic": true })),
            run(" ", json!({ "italic": true })),
            run("wo", json!({ "italic": true, "link": "https://x" })),
            run("rld", json!({ "link": "https://x" })),
        ]
    );
    // A reloaded KDM state reads the same state.
    assert_eq!(peer(&kdm_state, 2).state_json().unwrap(), kdm_state.state_json().unwrap());
}

#[test]
fn positions_count_unicode_scalar_values_and_the_state_matches_typescript() {
    // "a", a grinning face (one scalar, two UTF-16 units), two ideographs, "b".
    let text = format!("a{}{}b", from_code_points(&[0x1F600]), from_code_points(&QUARTER));
    let mut kdm_state = paragraph(1, &text);
    // The face and the first ideograph: scalars 1..3 here, UTF-16 units 1..4 in TypeScript.
    kdm_state.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 1, 3, "bold", json!(1.0))).unwrap();
    let marked = format!("{}{}", from_code_points(&[0x1F600]), from_code_points(&QUARTER[..1]));
    let rest = format!("{}b", from_code_points(&QUARTER[1..]));
    assert_eq!(delta(&kdm_state), vec![TextRun::new("a"), run(&marked, json!({ "bold": 1 })), TextRun::new(rest.as_str())]);
    let expected = format!(r#""text":[{{"insert":"a"}},{{"attributes":{{"bold":1}},"insert":"{marked}"}},{{"insert":"{rest}"}}]"#);
    let state = kdm_state.state_json().unwrap().to_string();
    assert!(state.contains(&expected), "{state}");
}

#[test]
fn a_field_without_marks_reads_as_one_run_and_an_empty_text_as_none() {
    let mut kdm_state = paragraph(1, "");
    assert!(delta(&kdm_state).is_empty());
    kdm_state.transact(&person(), |tx| tx.text_insert(&id("p1"), "plain", 0, "just text")).unwrap();
    assert_eq!(kdm_state.text_delta(&id("p1"), "plain").unwrap(), vec![TextRun::new("just text")]);
    let state = kdm_state.state_json().unwrap();
    assert_eq!(state["objects"]["p1"]["plain"], json!("just text"));
    assert_eq!(state["objects"]["p1"]["text"], json!([]));
}

#[test]
fn typing_at_a_marks_end_follows_its_expand() {
    let mut kdm_state = paragraph(1, "aaa bbb ccc ddd");
    let para = id("p1");
    kdm_state
        .transact(&person(), |tx| {
            tx.text_mark(&para, "text", 0, 3, "bold", json!(true))?; // after
            tx.text_mark(&para, "text", 4, 7, "link", json!("u"))?; // none
            tx.text_mark(&para, "text", 8, 11, "lead", json!(true))?; // before
            tx.text_mark(&para, "text", 12, 15, "wide", json!(true)) // both
        })
        .unwrap();
    // Each insertion goes at both ends of a range, last range first so earlier positions hold.
    for (start, end) in [(12, 15), (8, 11), (4, 7), (0, 3)] {
        kdm_state
            .transact(&person(), |tx| {
                tx.text_insert(&para, "text", end, "]")?;
                tx.text_insert(&para, "text", start, "[")
            })
            .unwrap();
    }
    assert_eq!(kdm_state.text(&para, "text").unwrap(), "[aaa] [bbb] [ccc] [ddd]");
    assert_eq!(
        delta(&kdm_state),
        vec![
            TextRun::new("["),
            run("aaa]", json!({ "bold": true })),
            TextRun::new(" ["),
            run("bbb", json!({ "link": "u" })),
            TextRun::new("] "),
            run("[ccc", json!({ "lead": true })),
            TextRun::new("] "),
            run("[ddd]", json!({ "wide": true })),
        ]
    );
}

/// Text typed where two runs meet takes each side's marks by their expand: the left one's when it
/// grows after, the right one's when it grows before, and a mark both sides hold with one value
/// (two links to one address next to each other are one run) whatever its expand.
#[test]
fn typing_where_two_runs_meet_takes_their_marks_by_their_expand() {
    let mut kdm_state = paragraph(1, "abcdef");
    let para = id("p1");
    kdm_state
        .transact(&person(), |tx| {
            tx.text_mark(&para, "text", 0, 2, "link", json!("u"))?;
            tx.text_mark(&para, "text", 2, 4, "link", json!("u"))?;
            tx.text_mark(&para, "text", 4, 5, "bold", json!(true))?;
            tx.text_mark(&para, "text", 5, 6, "lead", json!(true))
        })
        .unwrap();
    assert_eq!(delta(&kdm_state), vec![run("abcd", json!({ "link": "u" })), run("e", json!({ "bold": true })), run("f", json!({ "lead": true }))]);
    kdm_state.transact(&person(), |tx| tx.text_insert(&para, "text", 2, "X")).unwrap();
    // Between `e` (bold, after) and `f` (lead, before): both grow into it.
    kdm_state.transact(&person(), |tx| tx.text_insert(&para, "text", 6, "Y")).unwrap();
    // Between `d` (link, none) and `e` (bold, after): neither.
    kdm_state.transact(&person(), |tx| tx.text_insert(&para, "text", 5, "Z")).unwrap();
    assert_eq!(
        delta(&kdm_state),
        vec![
            run("abXcd", json!({ "link": "u" })),
            TextRun::new("Z"),
            run("e", json!({ "bold": true })),
            run("Y", json!({ "bold": true, "lead": true })),
            run("f", json!({ "lead": true })),
        ]
    );
    // Two links to different addresses next to each other: typing between them takes neither.
    let mut other = paragraph(2, "abcd");
    other
        .transact(&person(), |tx| {
            tx.text_mark(&para, "text", 0, 2, "link", json!("u"))?;
            tx.text_mark(&para, "text", 2, 4, "link", json!("v"))?;
            tx.text_insert(&para, "text", 2, "X")
        })
        .unwrap();
    assert_eq!(delta(&other), vec![run("ab", json!({ "link": "u" })), TextRun::new("X"), run("cd", json!({ "link": "v" }))]);
}

#[test]
fn unmark_removes_a_mark_from_part_of_a_range() {
    let mut kdm_state = paragraph(1, "Hello world");
    let para = id("p1");
    kdm_state.transact(&person(), |tx| tx.text_mark(&para, "text", 0, 11, "bold", json!(true))).unwrap();
    kdm_state.transact(&person(), |tx| tx.text_unmark(&para, "text", 3, 8, "bold")).unwrap();
    assert_eq!(delta(&kdm_state), vec![run("Hel", json!({ "bold": true })), TextRun::new("lo wo"), run("rld", json!({ "bold": true }))]);
    // Unmarking unmarked characters changes nothing.
    kdm_state.transact(&person(), |tx| tx.text_unmark(&para, "text", 3, 8, "italic")).unwrap();
    assert_eq!(delta(&kdm_state).len(), 3);
}

#[test]
fn an_undone_mark_leaves_the_characters_someone_else_marked_since() {
    let mut kdm_state = paragraph(1, "Hello world");
    let agent = Origin::agent("user:test");
    let link = |value: &str| json!({ "link": value });
    kdm_state.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 5, "link", json!("old"))).unwrap();
    kdm_state.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 11, "link", json!("mine"))).unwrap();
    // The agent's mark, on the characters it moved on by three.
    kdm_state
        .transact(&agent, |tx| {
            tx.text_insert(&id("p1"), "text", 0, "Oh ")?;
            tx.text_mark(&id("p1"), "text", 7, 10, "link", json!("agent"))
        })
        .unwrap();
    let both = vec![TextRun::new("Oh "), run("Hell", link("mine")), run("o w", link("agent")), run("orld", link("mine"))];
    assert_eq!(delta(&kdm_state), both);
    kdm_state.take_changed();

    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(delta(&kdm_state), vec![TextRun::new("Oh "), run("Hell", link("old")), run("o w", link("agent")), TextRun::new("orld")]);
    assert!(kdm_state.take_changed().contains(&id("p1")));
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(delta(&kdm_state), both);

    // The agent's own undo takes its mark back; what it wrote over is there again.
    assert!(kdm_state.undo_in(UndoScope::Agent).unwrap().is_done());
    assert_eq!(delta(&kdm_state), vec![run("Hello world", link("mine"))]);
}

/// regressions/issue-undo-of-a-mark-set-over
#[test]
fn an_undo_passes_over_a_mark_someone_else_set_over_whole() {
    let mut kdm_state = paragraph(1, "Hello world");
    let agent = Origin::agent("user:test");
    let bold = |value: bool| json!({ "bold": value });
    kdm_state.transact(&person(), |tx| tx.text_insert(&id("p1"), "text", 11, "!")).unwrap();
    kdm_state.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 5, "bold", json!(true))).unwrap();
    kdm_state.transact(&agent, |tx| tx.text_mark(&id("p1"), "text", 0, 5, "bold", json!(false))).unwrap();
    let (before, version) = (delta(&kdm_state), kdm_state.version());
    assert_eq!(before, vec![run("Hello", bold(false)), TextRun::new(" world!")]);

    // The agent's value stays, and the same undo takes back what the person did before the mark.
    let outcome = kdm_state.undo().unwrap();
    assert!(outcome.is_done());
    assert_eq!(outcome.passed.len(), 1);
    assert_eq!(delta(&kdm_state), vec![run("Hello", bold(false)), TextRun::new(" world")]);
    // One redo gives that back, and nothing is left to do again.
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(delta(&kdm_state), before);
    assert!(!kdm_state.can_redo());
    assert_ne!(kdm_state.version(), version);

    // With nothing before it, the undo says that it did nothing, and there is nothing to redo.
    let mut alone = peer(&paragraph(1, "Hello"), 2);
    alone.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 5, "bold", json!(true))).unwrap();
    alone.transact(&agent, |tx| tx.text_mark(&id("p1"), "text", 0, 5, "bold", json!(false))).unwrap();
    let version = alone.version();
    assert!(!alone.undo().unwrap().is_done());
    assert_eq!((alone.version(), alone.can_undo(), alone.can_redo()), (version, false, false));
}

#[test]
fn marks_are_undone_like_any_transaction() {
    let mut kdm_state = paragraph(1, "Hello");
    kdm_state.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 5, "bold", json!(true))).unwrap();
    assert!(kdm_state.undo().unwrap().is_done());
    assert_eq!(delta(&kdm_state), vec![TextRun::new("Hello")]);
    assert!(kdm_state.redo().unwrap().is_done());
    assert_eq!(delta(&kdm_state), vec![run("Hello", json!({ "bold": true }))]);
}

#[test]
fn a_mark_in_the_transaction_that_typed_the_text_uses_the_pending_length() {
    let mut kdm_state = kdm_state(1);
    kdm_state
        .transact(&person(), |tx| {
            let para = tx.create_with_id("Para", &id("p1"), fields(json!({})))?;
            tx.text_insert(&para, "text", 0, "new")?;
            tx.text_mark(&para, "text", 0, 3, "italic", json!(true))?;
            assert!(matches!(tx.text_mark(&para, "text", 0, 4, "italic", json!(true)), Err(KdmError::OutOfRange { index: 4, len: 3 })));
            Ok(())
        })
        .unwrap();
    assert_eq!(delta(&kdm_state), vec![run("new", json!({ "italic": true }))]);
}

#[test]
fn undeclared_keys_bad_values_and_bad_ranges_are_refused() {
    let mut kdm_state = paragraph(1, "Hello");
    let para = id("p1");
    let before = kdm_state.version();
    let refused = |kdm_state: &mut KdmState, f: &dyn Fn(&mut kition_kdm::Tx<'_>) -> kition_kdm::Result<()>| {
        kdm_state.transact(&person(), |tx| f(tx)).unwrap_err()
    };
    assert!(
        matches!(refused(&mut kdm_state, &|tx| tx.text_mark(&para, "text", 0, 2, "color", json!("red"))), KdmError::InvalidValue { reason, .. } if reason.contains("declares no mark `color`"))
    );
    assert!(matches!(refused(&mut kdm_state, &|tx| tx.text_mark(&para, "plain", 0, 0, "bold", json!(true))), KdmError::InvalidValue { .. }));
    assert!(matches!(refused(&mut kdm_state, &|tx| tx.text_unmark(&para, "text", 0, 2, "color")), KdmError::InvalidValue { .. }));
    assert!(matches!(refused(&mut kdm_state, &|tx| tx.text_mark(&para, "text", 0, 2, "bold", Value::Null)), KdmError::InvalidValue { .. }));
    assert!(matches!(
        refused(&mut kdm_state, &|tx| tx.text_mark(&para, "text", 0, 2, "bold", json!({ "n": 1u64 << 60 }))),
        KdmError::InvalidValue { .. }
    ));
    assert!(matches!(
        refused(&mut kdm_state, &|tx| tx.text_mark(&para, "text", 0, 6, "bold", json!(true))),
        KdmError::OutOfRange { index: 6, len: 5 }
    ));
    assert!(matches!(
        refused(&mut kdm_state, &|tx| tx.text_mark(&para, "text", 4, 2, "bold", json!(true))),
        KdmError::OutOfRange { index: 4, len: 2 }
    ));
    assert!(matches!(refused(&mut kdm_state, &|tx| tx.text_mark(&para, "nope", 0, 2, "bold", json!(true))), KdmError::UnknownField { .. }));
    // An empty range is no operation: the transaction changes nothing.
    kdm_state.transact(&person(), |tx| tx.text_mark(&para, "text", 2, 2, "bold", json!(true))).unwrap();
    assert_eq!(kdm_state.version(), before);
}

#[test]
fn a_mark_key_a_newer_schema_declares_is_left_out_of_an_older_readers_state() {
    let mut json: Value = serde_json::from_str(include_str!("fixtures/marks-schema.json")).unwrap();
    json["schemaVersion"] = json!(2);
    json["types"]["Para"]["fields"]["text"]["marks"]["color"] = json!({ "expand": "after" });
    let newer = Arc::new(Schema::parse(&json.to_string()).unwrap());
    let old = paragraph(1, "Hello");
    let mut new = KdmState::load(newer, &old.snapshot().unwrap(), ActorId::from_u64(2).unwrap()).unwrap();
    new.transact(&person(), |tx| tx.text_mark(&id("p1"), "text", 0, 5, "color", json!("red"))).unwrap();
    assert_eq!(new.text_delta(&id("p1"), "text").unwrap(), vec![run("Hello", json!({ "color": "red" }))]);
    let mut old = old;
    old.import_changes(&new.export_changes(&old.version()).unwrap()).unwrap();
    assert_eq!(delta(&old), vec![TextRun::new("Hello")], "rule M15: the canonical state follows the reader's schema");
}

fn schema_with_field(field: Value) -> kition_kdm::Result<Schema> {
    Schema::parse(&json!({ "kdm": 1, "kit": "k", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "f": field } } } }).to_string())
}

#[test]
fn the_schema_declares_marks_on_text_fields_only_with_valid_keys_and_one_expand_each() {
    let marks = schema_with_field(json!({ "kind": "text", "marks": { "bold": { "expand": "after" }, "link": { "expand": "none" } } })).unwrap();
    let field = marks.field("A", "f").unwrap();
    assert!(field.has_marks());
    assert_eq!(field.marks["link"].expand, Expand::None);
    for bad in [
        json!({ "kind": "string", "marks": { "bold": { "expand": "after" } } }),
        json!({ "kind": "text", "marks": { "a:b": { "expand": "after" } } }),
        json!({ "kind": "text", "marks": { "$bold": { "expand": "after" } } }),
        json!({ "kind": "text", "marks": { "": { "expand": "after" } } }),
        json!({ "kind": "text", "marks": { "__proto__": { "expand": "after" } } }),
        json!({ "kind": "text", "marks": { "bold": { "expand": "sideways" } } }),
        json!({ "kind": "text", "marks": { "bold": {} } }),
        json!({ "kind": "text", "marks": { "bold": { "expand": "after", "color": 1 } } }),
        json!({ "kind": "text", "marks": ["bold"] }),
    ] {
        assert!(matches!(schema_with_field(bad.clone()), Err(KdmError::Schema(_))), "{bad}");
    }
    let conflicting = json!({
        "kdm": 1, "kit": "k", "schemaVersion": 1, "root": "A",
        "types": {
            "A": { "fields": { "f": { "kind": "text", "marks": { "bold": { "expand": "after" } } } } },
            "B": { "fields": { "g": { "kind": "text", "marks": { "bold": { "expand": "none" } } } } }
        }
    });
    assert!(matches!(Schema::parse(&conflicting.to_string()), Err(KdmError::Schema(message)) if message.contains("one expand")));
}

/// A transaction reads a text field and its runs with its own insertions, deletions and marks,
/// exactly as the KDM state reads them once it applies (a kit's repair inside a merge reads the
/// merged text this way, data model 6.6 D9): typing at a mark's end follows its expand there too.
#[test]
fn a_transaction_reads_its_own_text_and_marks_as_the_kdm_state_will() {
    let mut kdm_state = paragraph(1, "aaa bbb ccc ddd");
    let para = id("p1");
    let (staged, plain, fresh) = kdm_state
        .transact(&person(), |tx| {
            assert_eq!(tx.text(&para, "text")?, "aaa bbb ccc ddd", "the committed text");
            assert_eq!(tx.text_delta(&para, "text")?, vec![TextRun::new("aaa bbb ccc ddd")]);
            assert_eq!(tx.text(&para, "plain")?, "", "a field never written");
            assert!(tx.text_delta(&para, "plain")?.is_empty());
            tx.text_mark(&para, "text", 0, 3, "bold", json!(true))?;
            tx.text_mark(&para, "text", 4, 7, "link", json!("u"))?;
            tx.text_mark(&para, "text", 8, 11, "lead", json!(true))?;
            tx.text_mark(&para, "text", 12, 15, "wide", json!(true))?;
            for (start, end) in [(12, 15), (8, 11), (4, 7), (0, 3)] {
                tx.text_insert(&para, "text", end, "]")?;
                tx.text_insert(&para, "text", start, "[")?;
            }
            tx.text_delete(&para, "text", 5, 1)?;
            tx.text_unmark(&para, "text", 1, 2, "bold")?;
            tx.text_insert(&para, "plain", 0, "just text")?;
            let made = tx.create("Para", fields(json!({})))?;
            tx.text_insert(&made, "text", 0, "new")?;
            tx.text_mark(&made, "text", 0, 3, "italic", json!(true))?;
            Ok((tx.text_delta(&para, "text")?, tx.text(&para, "plain")?, (made.clone(), tx.text(&made, "text")?, tx.text_delta(&made, "text")?)))
        })
        .unwrap();
    assert_eq!(kdm_state.text(&para, "text").unwrap(), "[aaa][bbb] [ccc] [ddd]");
    assert_eq!(staged, delta(&kdm_state), "the staged runs are the applied runs");
    assert_eq!(plain, kdm_state.text(&para, "plain").unwrap());
    let (made, text, runs) = fresh;
    assert_eq!((text, runs), (kdm_state.text(&made, "text").unwrap(), kdm_state.text_delta(&made, "text").unwrap()));
    assert_eq!(kdm_state.text_delta(&made, "text").unwrap(), vec![run("new", json!({ "italic": true }))]);

    let refused = kdm_state.transact(&person(), |tx| {
        tx.delete(&para)?;
        tx.text(&para, "text").map(drop)
    });
    assert!(refused.is_err(), "a deleted object's text is not read");
}
