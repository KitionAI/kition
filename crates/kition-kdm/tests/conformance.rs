// Copied from kition-sdk crates/kition-kdm/tests/conformance.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! KitModel M31: a document's content checked against its schema and the shared types'
//! definitions (`kition_kdm::conformance`).

use std::collections::BTreeMap;

use kition_kdm::conformance::{SharedTypes, kdm_type_definitions, validate_content};
use kition_kdm::{ActorId, DocId, KdmState, NumberLimits, Origin, Schema};
use serde_json::{Value, json};

const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// The KDM's own shared types, and stand-ins for two of a set's (the real ones are kition-office-core's).
fn shared() -> SharedTypes {
    let mut types: BTreeMap<String, NumberLimits> = BTreeMap::new();
    for (name, def) in kdm_type_definitions() {
        types.insert(name, serde_json::from_value(def).unwrap());
    }
    let more = json!({
        "office.Frame": { "members": { "x": { "unit": "pt" }, "y": { "unit": "pt" } } },
        "office.Fill": {
            "variants": {
                "none": { "members": { "none": { "const": true } } },
                "color": { "members": { "color": { "format": "rgb" } } },
                "pattern": { "members": { "pattern": { "type": "office.Fill.Pattern" } } }
            }
        },
        "office.Fill.Pattern": { "members": { "preset": { "kind": "string" }, "sizes": { "tuple": [{ "kind": "integer" }, { "kind": "integer" }], "optional": true } } },
        "office.Stroke": {
            "tag": "kind",
            "members": { "width": { "unit": "pt", "optional": true } },
            "variants": { "*": {}, "solid": {}, "dash": { "members": { "pattern": { "items": { "kind": "number", "nullable": true } } } } }
        },
        "office.Chart": { "members": { "name": { "oneOf": [{ "kind": "string" }, { "members": { "ref": { "kind": "string" } } }] } } },
        "kdm.Color": { "kind": "array", "variants": { "comp": { "tuple": [{ "const": "comp" }] }, "lumMod": { "tuple": [{ "const": "lumMod" }, { "minimum": 0, "maximum": 10 }] } } }
    });
    for (name, def) in more.as_object().unwrap() {
        types.insert(name.clone(), serde_json::from_value(def.clone()).unwrap());
    }
    SharedTypes::new(types).unwrap()
}

fn schema() -> Schema {
    Schema::parse(
        &json!({
            "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc",
            "types": { "Doc": { "fields": {
                "title": { "kind": "string" },
                "count": { "kind": "integer", "minimum": 0, "optional": true },
                "margin": { "kind": "json", "members": { "left": { "unit": "pt", "minimum": 0 }, "top": { "unit": "pt", "optional": true } } },
                "picture": { "kind": "json", "type": "kdm.AssetRef", "members": { "width": { "kind": "integer", "unit": "px", "optional": true } } },
                "frame": { "kind": "json", "type": "office.Frame" },
                "look": { "kind": "map", "entries": { "kind": { "values": ["a", "b"] }, "weight": { "unit": "pt", "optional": true } } },
                "links": { "kind": "map", "type": "kdm.Link" },
                "body": { "kind": "text", "marks": {
                    "bold": { "expand": "after", "kind": "boolean" },
                    "size": { "expand": "after", "unit": "pt" },
                    "link": { "expand": "none", "type": "kdm.Link" }
                } },
                "items": { "kind": "list", "of": "Doc" }
            } } }
        })
        .to_string(),
    )
    .unwrap()
}

fn messages(content: &Value) -> Vec<String> {
    validate_content(&schema(), &shared(), content).iter().map(ToString::to_string).collect()
}

/// A content whose every value has its declared kind and described shape has no violation; a
/// field left out or `null` (the state a KDM state holds) is not one either.
#[test]
fn a_conforming_content_has_no_violations() {
    let content = json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "objects": {
        "a": {
            "$type": "Doc",
            "title": "Q3",
            "count": 3,
            "margin": { "left": 7.2 },
            "picture": { "asset": format!("kition-asset:{HASH}"), "mime": "image/png", "width": 640 },
            "frame": { "x": 0, "y": 1.5 },
            "look": { "kind": "a", "weight": 2 },
            "links": { "home": { "kind": "link", "target": { "url": "https://kition.ai" } } },
            "body": [{ "insert": "Hi ", "attributes": { "bold": true, "size": 12 } }, { "insert": "there", "attributes": { "link": { "kind": "card", "target": { "path": "a.md" } } } }],
            "items": ["b"]
        },
        "b": { "$type": "Doc", "title": "plain", "count": null, "body": "text" }
    } });
    assert_eq!(messages(&content), Vec::<String>::new());
}

/// Every violation is reported with its object, field and path into the value: a wrong kind, a
/// word that is not one of `values`, a number outside its limits, a member nobody describes, a
/// mark the field does not declare, a field or type the schema does not declare.
#[test]
fn every_violation_is_reported_with_its_object_field_and_path() {
    let content = json!({ "objects": {
        "a": {
            "$type": "Doc",
            "title": 3,
            "count": -1,
            "margin": { "left": -2, "right": 1 },
            "picture": { "asset": format!("kition-asset:{HASH}"), "mime": "image/png", "width": 1.5 },
            "frame": { "x": "1", "y": 2, "z": 0 },
            "look": { "kind": "c", "extra": 1 },
            "body": [{ "insert": "Hi", "attributes": { "bold": "yes", "size": 12, "color": "red" } }],
            "items": [1],
            "stray": true
        },
        "b": { "$type": "Nope" },
        "c": { "title": "x" }
    } });
    assert_eq!(
        messages(&content),
        [
            "a body[0].attributes.bold: expects a boolean, not a string",
            "a body[0].attributes.color: the field declares no mark `color`",
            "a count: -1 is outside minimum/maximum or is not a multipleOf the declared step",
            "a frame.x: expects a number, not a string",
            "a frame.z: is not a member here (members: `x`, `y`)",
            "a items: holds an item that is not an object id",
            "a look.extra: is not a member here (members: `kind`, `weight`)",
            "a look.kind: is `c`, not one of `a`, `b`",
            "a margin.left: is -2, not at least 0",
            "a margin.right: is not a member here (members: `left`, `top`)",
            "a picture.width: expects an integer, not a number",
            "a stray: `Doc` declares no field `stray`",
            "a title: expects a string, not a number",
            "b: type `Nope` is not declared",
            "c: the object has no `$type`",
        ]
    );
    assert_eq!(messages(&json!({ "kdm": 1 })), [": the content has no `objects`"]);
}

/// Variants by the one member an object holds, by a tag member's word and by an array's first
/// item; alternatives by the value's kind; tuples; constants; nullable items; required members.
#[test]
fn variants_alternatives_and_tuples() {
    let shared = shared();
    let check = |name: &str, value: Value| -> Vec<String> {
        shared.check_type(name, &value).into_iter().map(|(path, message)| format!("{path}: {message}")).collect()
    };
    assert!(check("office.Fill", json!({ "color": "#FF0000" })).is_empty());
    assert!(check("office.Fill", json!({ "pattern": { "preset": "dkDnDiag", "sizes": [1, 2] } })).is_empty());
    assert_eq!(check("office.Fill", json!({})), [": holds none of `color`, `none`, `pattern`"]);
    assert_eq!(
        check("office.Fill", json!({ "none": true, "color": "#000000" })),
        [": holds more than one of `color`, `none`, `pattern`: `color`, `none`"]
    );
    assert_eq!(check("office.Fill", json!({ "none": false })), ["none: is false, not true"]);
    assert_eq!(check("office.Fill", json!({ "pattern": { "preset": "x", "sizes": [1] } })), ["pattern.sizes: has 1 items, not 2"]);
    assert_eq!(check("office.Fill", json!({ "pattern": {} })), ["pattern: needs `preset`"]);
    assert!(check("office.Stroke", json!({ "width": 1 })).is_empty());
    assert!(check("office.Stroke", json!({ "kind": "dash", "pattern": [1, null, 2] })).is_empty());
    assert_eq!(check("office.Stroke", json!({ "kind": "wavy" })), ["kind: is `wavy`, not one of `dash`, `solid`"]);
    assert_eq!(check("office.Stroke", json!({ "kind": "solid", "pattern": [1] })), ["pattern: is not a member here (members: `kind`, `width`)"]);
    assert_eq!(check("office.Stroke", json!({ "kind": "dash", "pattern": ["1"] })), ["pattern[0]: expects a number, not a string"]);
    assert!(check("office.Chart", json!({ "name": "East" })).is_empty());
    assert!(check("office.Chart", json!({ "name": { "ref": "A1" } })).is_empty());
    assert_eq!(check("office.Chart", json!({ "name": 3 })), ["name: expects one of: string, object; not a number"]);
    assert_eq!(check("office.Chart", json!({ "name": null })), ["name: is null; a member that is not set is left out (KitModel M28(d))"]);
    assert!(check("kdm.Color", json!(["lumMod", 0.75])).is_empty());
    assert!(check("kdm.Color", json!(["comp"])).is_empty());
    assert_eq!(check("kdm.Color", json!(["lumMod", 75000])), ["[1]: is 75000, not at least 0 and at most 10"]);
    assert_eq!(check("kdm.Color", json!(["alpha", 0.5])), ["[0]: is `alpha`, not one of `comp`, `lumMod`"]);
    assert_eq!(check("kdm.Color", json!({ "op": "comp" })), [": expects an array, not an object"]);
    assert_eq!(check("office.Nope", json!(1)), [": `office.Nope` names no shared type"]);
}

/// A field's `members` keyed by path (1.1) describe nested members, array items and every member.
#[test]
fn member_paths_describe_nested_values() {
    let schema = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": {
            "v": { "kind": "json", "members": {
                "size": { "members": { "w": { "unit": "pt" } } },
                "size.h": { "unit": "pt", "optional": true },
                "stops[]": { "members": { "pos": { "unit": "ratio", "minimum": 0, "maximum": 1 } } },
                "tags.*": { "kind": "string" }
            } }
        } } } })
        .to_string(),
    )
    .unwrap();
    let check = |value: Value| -> Vec<String> {
        validate_content(&schema, &shared(), &json!({ "objects": { "o": { "$type": "A", "v": value } } })).iter().map(ToString::to_string).collect()
    };
    assert!(check(json!({ "size": { "w": 1, "h": 2 }, "stops": [{ "pos": 0.5 }], "tags": { "a": "x" } })).is_empty());
    assert_eq!(
        check(json!({ "size": { "w": 1, "d": 2 }, "stops": [{ "pos": 2 }], "tags": { "a": 1 } })),
        [
            "o v.size.d: is not a member here (members: `h`, `w`)",
            "o v.stops[0].pos: is 2, not at least 0 and at most 1",
            "o v.tags.a: expects a string, not a number"
        ]
    );
}

/// The test helper a kit's conformance test calls: the schema describes everything, its types are
/// defined, and the content a KDM state writes conforms; and what it reports when not.
#[test]
fn a_kdm_state_is_checked_by_the_conformance_helper() {
    let schema = std::sync::Arc::new(
        Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc", "types": { "Doc": { "fields": {
                "title": { "kind": "string" },
                "link": { "kind": "json", "type": "kdm.Link" },
                "body": { "kind": "text", "marks": { "bold": { "expand": "after", "kind": "boolean" } } },
                "raw": { "kind": "json", "optional": true }
            } } } })
            .to_string(),
        )
        .unwrap(),
    );
    let mut kdm_state =
        KdmState::create(schema, DocId::parse("01920000-0000-7000-8000-0000000000cc").unwrap(), ActorId::from_u64(1).unwrap()).unwrap();
    kdm_state
        .transact(&Origin::person("user:test"), |tx| {
            let mut fields = serde_json::Map::new();
            fields.insert("title".into(), json!("Q3"));
            fields.insert("link".into(), json!({ "kind": "link", "target": { "path": "notes.md" }, "extra": 1 }));
            fields.insert("raw".into(), json!({ "anything": true }));
            let doc = tx.create("Doc", fields)?;
            tx.text_insert(&doc, "body", 0, "Hi")?;
            tx.text_mark(&doc, "body", 0, 2, "bold", json!(true))
        })
        .unwrap();
    let report = kition_kdm::testing::conformance(&kdm_state).unwrap();
    assert_eq!(report.undescribed, ["Doc.raw"]);
    assert!(report.unresolved.is_empty());
    let violations: Vec<String> = report.violations.iter().map(|violation| violation.to_string()).collect();
    assert_eq!(violations.len(), 1, "{report}");
    assert!(violations[0].ends_with(" link.extra: is not a member here (members: `kind`, `target`, `view`)"), "{report}");
    assert!(!report.is_clean());
    assert!(report.to_string().contains("1 values the schema does not describe"), "{report}");
}

/// The published shared types define every name of `SHARED_TYPES`, and a part a schema names that
/// they do not define is reported.
#[test]
fn the_published_shared_types_define_every_shared_type() {
    let shared = SharedTypes::published().unwrap();
    assert!(shared.missing().is_empty(), "{:?}", shared.missing());
    let schema = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": {
            "s": { "kind": "json", "type": "office.Chart.Series" },
            "n": { "kind": "json", "type": "office.Chart.Nope" }
        } } } })
        .to_string(),
    )
    .unwrap();
    assert_eq!(shared.unresolved(&schema), ["A.n: office.Chart.Nope"]);
}

/// The description language's own rules: a schema whose member descriptions contradict
/// themselves is refused, and the new keys change no value's validity on a write.
#[test]
fn descriptions_that_contradict_themselves_are_refused() {
    let schema = |member: Value| {
        json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "v": { "kind": "json", "members": { "m": member } } } } } }).to_string()
    };
    for bad in [
        json!({ "kind": "string", "members": { "a": {} } }),
        json!({ "items": {}, "tuple": [{}] }),
        json!({ "tag": "kind" }),
        json!({ "oneOf": [{ "kind": "string" }] }),
        json!({ "oneOf": [{ "kind": "string" }, { "values": ["a"] }] }),
        json!({ "kind": "text" }),
        json!({ "format": "email" }),
        json!({ "members": { "a": { "type": "office.Nope" } } }),
        json!({ "variants": { "a": { "unit": "emu" } } }),
    ] {
        assert!(Schema::parse(&schema(bad.clone())).is_err(), "{bad}");
    }
    let described = Schema::parse(&schema(json!({ "kind": "string", "optional": true }))).unwrap();
    assert!(described.check_value("A", "v", &json!({ "m": "text" })).is_ok());
    assert!(described.undescribed().is_empty());
    assert!(Schema::parse(&schema(json!({ "type": "office.Chart.Series" }))).is_ok(), "a part of a shared type");
}

/// KitModel M31: a `json` field whose whole value is an array, a word or a tagged union, a map's
/// keys that share a prefix, a map whose entries are a shared type's members, and the schema's own
/// definitions, recursive ones included, are checked as a member's description is; a name the
/// schema neither shares nor defines is reported unresolved.
#[test]
fn whole_values_prefixes_entry_types_and_definitions_are_checked() {
    let schema = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A",
            "definitions": {
                "Font": { "members": { "name": { "kind": "string" }, "font": { "type": "kdm.AssetRef" } } },
                "Group": { "members": { "name": { "kind": "string" }, "children": { "items": { "type": "Group" }, "optional": true } } }
            },
            "types": { "A": { "fields": {
                "fonts": { "kind": "json", "items": { "type": "Font" } },
                "word": { "kind": "json", "values": ["a", "b"] },
                "background": { "kind": "json", "tag": "kind", "variants": {
                    "fill": { "members": { "fill": { "type": "office.Fill" } } },
                    "ref": { "members": { "idx": { "kind": "integer" }, "color": { "kind": "string", "optional": true } } }
                } },
                "tree": { "kind": "json", "type": "Group" },
                "ink": { "kind": "map", "entries": { "tool": { "values": ["pen"], "optional": true } }, "prefixes": {
                    "stroke:": { "members": { "n": { "kind": "integer" } } },
                    "stroke:x:": { "kind": "string" }
                } },
                "chart": { "kind": "map", "entriesType": "office.Chart", "entries": { "extra": { "kind": "boolean", "optional": true } } }
            } } } })
        .to_string(),
    )
    .unwrap();
    let check = |value: Value| -> Vec<String> {
        validate_content(&schema, &shared(), &json!({ "objects": { "o": value } })).iter().map(ToString::to_string).collect()
    };
    let font = json!({ "name": "Inter", "font": { "asset": format!("kition-asset:{HASH}"), "mime": "font/ttf" } });
    assert_eq!(
        check(json!({ "$type": "A",
            "fonts": [font],
            "word": "a",
            "background": { "kind": "ref", "idx": 1001 },
            "tree": { "name": "g", "children": [{ "name": "h", "children": [{ "name": "i" }] }] },
            "ink": { "tool": "pen", "stroke:ab:1": { "n": 1 }, "stroke:x:1": "kept" },
            "chart": { "name": "East", "extra": true }
        })),
        Vec::<String>::new()
    );
    assert_eq!(
        check(json!({ "$type": "A",
            "fonts": [{ "name": 1, "font": { "asset": format!("kition-asset:{HASH}"), "mime": "font/ttf" } }, "Inter"],
            "word": "c",
            "background": { "kind": "image" },
            "tree": { "name": "g", "children": [{ "name": 2 }] },
            "ink": { "stroke:ab:1": { "n": "one" }, "stroke:x:1": 3, "line:1": {} },
            "chart": { "name": 3, "other": 1 }
        })),
        [
            "o background.kind: is `image`, not one of `fill`, `ref`",
            "o chart.name: expects one of: string, object; not a number",
            "o chart.other: is not a member here (members: `extra`, `name`)",
            "o fonts[0].name: expects a string, not a number",
            "o fonts[1]: expects an object, not a string",
            "o ink.line:1: is not a member here (members: `stroke:x:…`, `stroke:…`, `tool`)",
            "o ink.stroke:ab:1.n: expects an integer, not a string",
            "o ink.stroke:x:1: expects a string, not a number",
            "o tree.children[0].name: expects a string, not a number",
            "o word: is `c`, not one of `a`, `b`",
        ]
    );
    let shared = shared();
    assert!(shared.unresolved(&schema).is_empty(), "{:?}", shared.unresolved(&schema));
    let unresolved = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A",
            "definitions": { "Part": { "members": { "chart": { "type": "office.Chart.Nope" } } } },
            "types": { "A": { "fields": { "m": { "kind": "map", "entriesType": "office.Fill.Nope" }, "p": { "kind": "json", "type": "Part" } } } } })
        .to_string(),
    )
    .unwrap();
    assert_eq!(shared.unresolved(&unresolved), ["A.m: office.Fill.Nope", "definitions.Part: office.Chart.Nope"]);
}

/// KitModel M29, M31: a schema declares its domain's units in `units` and names them in `unit`
/// beside M29's; a `number` or `integer` field takes a `unit` and a `description`; a `unit` beside
/// a `type` (a point `[x, y]`) is that of the numbers the type holds, so the value is not taken
/// for a number; a word of `values` may be empty; `format` `hex` and `date` and the lengths
/// `minLength` and `maxLength` are checked against the content. Write checks are unchanged.
#[test]
fn domain_units_unit_beside_a_type_empty_words_hex_and_dates() {
    let schema = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A",
            "units": { "pulse": { "description": "a pulse of the machine" }, "du": {} },
            "definitions": { "Vector": { "items": { "kind": "number" } } },
            "types": { "A": { "fields": {
                "start": { "kind": "integer", "unit": "pulse" },
                "turn": { "kind": "number", "unit": "deg", "description": "The rotation, clockwise." },
                "at": { "kind": "json", "type": "Vector", "unit": "m" },
                "fingerprint": { "kind": "json", "format": "hex", "minLength": 8, "maxLength": 8 },
                "part": { "kind": "json", "members": {
                    "from": { "values": ["package", "presentation", ""] },
                    "digest": { "format": "hex", "minLength": 16, "maxLength": 16 },
                    "made": { "format": "date" },
                    "pos": { "type": "Vector", "unit": "du" }
                } }
            } } } })
        .to_string(),
    )
    .unwrap();
    assert_eq!(schema.units["pulse"].description.as_deref(), Some("a pulse of the machine"));
    assert!(schema.knows_unit("du") && schema.knows_unit("pt") && !schema.knows_unit("emu"));
    assert_eq!(schema.types["A"].fields["turn"].unit.as_deref(), Some("deg"));
    assert!(schema.undescribed().is_empty(), "{:?}", schema.undescribed());
    let check = |value: Value| -> Vec<String> {
        validate_content(&schema, &shared(), &json!({ "objects": { "o": value } })).iter().map(ToString::to_string).collect()
    };
    assert_eq!(
        check(json!({ "$type": "A",
            "start": 254_016_000_000_u64,
            "turn": 90,
            "at": [1.5, 2],
            "fingerprint": "DEADbeef",
            "part": { "from": "", "digest": "0123456789abcdef", "made": "2026-12-06T10:00:00.250Z", "pos": [1, 2] }
        })),
        Vec::<String>::new()
    );
    assert!(check(json!({ "$type": "A", "part": { "from": "package", "digest": "0123456789ABCDEF", "made": "2024-02-29", "pos": [] } })).is_empty());
    assert_eq!(
        check(json!({ "$type": "A",
            "start": 1.5,
            "turn": "90",
            "at": 3,
            "fingerprint": "xyz",
            "part": { "from": "slides", "digest": "0123", "made": "2026-02-30", "pos": [1, "2"] }
        })),
        [
            "o at: expects an array, not a number",
            "o fingerprint: is `xyz`, which is not hexadecimal digits",
            "o fingerprint: has 3 characters, not 8",
            "o part.digest: has 4 characters, not 16",
            "o part.from: is `slides`, not one of `package`, `presentation`, ``",
            "o part.made: is `2026-02-30`, which is not an ISO 8601 UTC date (`2026-12-06` or `2026-12-06T10:00:00Z`)",
            "o part.pos[1]: expects a number, not a string",
            "o start: expects an integer, not a number",
            "o turn: expects a number, not a string",
        ]
    );
    assert!(schema.check_value("A", "at", &json!("anything")).is_ok(), "write checks do not change");
    assert!(schema.check_value("A", "fingerprint", &json!("xyz")).is_ok(), "write checks do not change");
    for date in ["2026-12-06", "2026-12-06T10:00:00Z", "2026-12-06T23:59:60.5Z", "2000-02-29T00:00:00Z"] {
        assert!(kition_kdm::ValueFormat::Date.admits(date), "{date}");
    }
    for date in [
        "2026-12-6",
        "2026-13-01",
        "1900-02-29",
        "2026-12-06T10:00:00",
        "2026-12-06T10:00:00+00:00",
        "2026-12-06T24:00:00Z",
        "2026-12-06T10:00Z",
        "2026-12-06T10:00:00.Z",
        "2026-12-06 10:00:00Z",
    ] {
        assert!(!kition_kdm::ValueFormat::Date.admits(date), "{date}");
    }
    assert!(kition_kdm::ValueFormat::Hex.admits("0aF9") && !kition_kdm::ValueFormat::Hex.admits("") && !kition_kdm::ValueFormat::Hex.admits("0x1"));

    let refused = |fields: Value, units: Value| {
        Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "units": units, "types": { "A": { "fields": fields } } }).to_string(),
        )
        .is_err()
    };
    for (fields, units) in [
        (json!({ "x": { "kind": "number", "unit": "pulse" } }), json!({})),
        (json!({ "x": { "kind": "json", "members": { "a": { "unit": "pulse" } } } }), json!({ "pulses": {} })),
        (json!({ "x": { "kind": "string", "unit": "pt" } }), json!({})),
        (json!({ "x": { "kind": "map", "unit": "pt" } }), json!({})),
        (json!({ "x": { "kind": "json", "unit": "pt", "members": { "a": {} } } }), json!({})),
        (json!({ "x": { "kind": "number" } }), json!({ "pt": {} })),
        (json!({ "x": { "kind": "number" } }), json!({ "tick": {} })),
        (json!({ "x": { "kind": "number" } }), json!({ "1/s": {} })),
        (json!({ "x": { "kind": "number" } }), json!({ "pulse": { "size": 1 } })),
        (json!({ "x": { "kind": "json", "members": { "a": { "minLength": 3, "maxLength": 2 } } } }), json!({})),
        (json!({ "x": { "kind": "json", "members": { "a": { "kind": "number", "maxLength": 2 } } } }), json!({})),
        (json!({ "x": { "kind": "json", "members": { "a": { "format": "hex", "members": { "b": {} } } } } }), json!({})),
        (json!({ "x": { "kind": "json", "members": { "a": { "format": "uuid" } } } }), json!({})),
        (json!({ "x": { "kind": "string", "minLength": 1 } }), json!({})),
        (json!({ "x": { "kind": "text", "marks": { "m": { "expand": "after", "values": ["a", ""] } } } }), json!({})),
    ] {
        assert!(refused(fields.clone(), units.clone()), "{fields} {units}");
    }
    assert!(!refused(json!({ "x": { "kind": "json", "values": ["a", ""] }, "y": { "kind": "enum", "values": ["", "b"] } }), json!({})));
    assert!(!refused(json!({ "x": { "kind": "text", "marks": { "m": { "expand": "after", "unit": "pulse" } } } }), json!({ "pulse": {} })));
}

/// KitModel M23, M31: `COMMENT_THREAD_TYPE_DESCRIBED_JSON` is the reserved thread type with its
/// `anchor` typed `kdm.CommentAnchor`, the rest as `COMMENT_THREAD_TYPE_JSON` (which kits compare
/// against, and which stays as it was); a schema using it leaves no comment value undescribed, an
/// anchor holds the shared type's members, and a kit's own anchor members go beside the `type`.
#[test]
fn the_described_comment_thread_types_its_anchor() {
    use kition_kdm::comment::{COMMENT_THREAD_TYPE_DESCRIBED_JSON, COMMENT_THREAD_TYPE_JSON, COMMENT_TYPE_JSON};
    let plain: Value = serde_json::from_str(COMMENT_THREAD_TYPE_JSON).unwrap();
    let described: Value = serde_json::from_str(COMMENT_THREAD_TYPE_DESCRIBED_JSON).unwrap();
    assert_eq!(plain["fields"]["anchor"], json!({ "kind": "json" }));
    assert_eq!(described["fields"]["anchor"], json!({ "kind": "json", "type": "kdm.CommentAnchor" }));
    let mut same = described.clone();
    same["fields"]["anchor"] = plain["fields"]["anchor"].clone();
    assert_eq!(same, plain);
    let schema = |thread: Value| {
        let comment: Value = serde_json::from_str(COMMENT_TYPE_JSON).unwrap();
        Schema::parse(
            &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc", "types": {
                "Doc": { "fields": { "title": { "kind": "string" } } }, "CommentThread": thread, "Comment": comment
            } })
            .to_string(),
        )
        .unwrap()
    };
    let check = |schema: &Schema, anchor: Value| -> Vec<String> {
        validate_content(schema, &shared(), &json!({ "objects": { "t": { "$type": "CommentThread", "anchor": anchor, "comments": [] } } }))
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(schema(plain).undescribed(), ["CommentThread.anchor"]);
    let typed = schema(described.clone());
    assert!(typed.undescribed().is_empty(), "{:?}", typed.undescribed());
    assert!(check(&typed, json!({ "ids": ["root"], "field": "title", "range": { "start": 0, "end": 2 }, "page": "p1" })).is_empty());
    assert_eq!(
        check(&typed, json!({ "ids": ["root"], "frame": 7 })),
        ["t anchor.frame: is not a member here (members: `area`, `field`, `ids`, `label`, `node`, `page`, `point`, `quote`, `range`, `time`)"]
    );
    let mut own = described;
    own["fields"]["anchor"]["members"] = json!({ "frame": { "kind": "integer", "optional": true } });
    assert!(check(&schema(own), json!({ "ids": ["root"], "frame": 7 })).is_empty());
}

/// KitModel M23, M31: a kit's `Comment` with `mentions` (`COMMENT_MENTIONS_FIELD_JSON`) leaves no
/// comment value undescribed, and a stored mention holds `kdm.CommentMentions`' members: a person,
/// a name, a start of at least 0 and a length of at least 1.
#[test]
fn a_comments_mentions_are_described_and_checked() {
    use kition_kdm::comment::{COMMENT_MENTIONS_FIELD_JSON, COMMENT_THREAD_TYPE_DESCRIBED_JSON, COMMENT_TYPE_JSON};
    let thread: Value = serde_json::from_str(COMMENT_THREAD_TYPE_DESCRIBED_JSON).unwrap();
    let mut comment: Value = serde_json::from_str(COMMENT_TYPE_JSON).unwrap();
    comment["fields"]["mentions"] = serde_json::from_str(COMMENT_MENTIONS_FIELD_JSON).unwrap();
    let schema = Schema::parse(
        &json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc", "types": {
            "Doc": { "fields": { "title": { "kind": "string" } } }, "CommentThread": thread, "Comment": comment
        } })
        .to_string(),
    )
    .unwrap();
    assert!(schema.undescribed().is_empty(), "{:?}", schema.undescribed());
    let check = |mentions: Value| -> Vec<String> {
        let content = json!({ "objects": { "c": { "$type": "Comment", "author": "u:ann", "body": "@Bo, look", "mentions": mentions } } });
        validate_content(&schema, &shared(), &content).iter().map(ToString::to_string).collect()
    };
    assert!(check(json!([{ "person": "u:bo", "name": "Bo", "start": 0, "length": 3 }])).is_empty());
    assert_eq!(check(json!([{ "person": "u:bo", "name": "Bo", "start": 0, "length": 0 }])).len(), 1);
    assert_eq!(check(json!([{ "person": "u:bo", "start": -1, "length": 3 }])).len(), 2);
    assert_eq!(check(json!([{ "person": "u:bo", "name": "Bo", "start": 0, "length": 3, "id": "m1" }])).len(), 1);
}
