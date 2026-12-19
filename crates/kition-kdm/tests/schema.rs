// Copied from kition-sdk crates/kition-kdm/tests/schema.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
use kition_kdm::{KdmError, Schema};
use serde_json::json;

mod common;

#[test]
fn move_consequences_require_position_paths() {
    for (path, valid) in [("address.container", true), ("address", true), ("name", false), ("missing", false), ("address.", false)] {
        let value = json!({"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{
            "address":{"kind":"json","position":true},"name":{"kind":"string"}},"moveConsequences":[path]}}});
        assert_eq!(Schema::parse(&value.to_string()).is_ok(), valid, "{path}");
    }
}

#[test]
fn on_demand_facts_require_privacy_and_survive_describe() {
    for private in [false, true] {
        let value = json!({"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{},"derived":{"fact":{"onDemand":true,"premiseOnly":private}}}}});
        let parsed = Schema::parse(&value.to_string());
        assert_eq!(parsed.is_ok(), private);
        if let Ok(schema) = parsed {
            assert!(schema.types["A"].derived["fact"].on_demand);
        }
    }
}

#[test]
fn parses_the_test_schema() {
    let schema = common::schema();
    assert_eq!(schema.root, "Page");
    assert_eq!(schema.types.len(), 3);
}

#[test]
fn rejects_an_unknown_kdm_version() {
    let error = Schema::parse(r#"{"kdm":2,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{}}}}"#).unwrap_err();
    assert!(matches!(error, KdmError::Schema(message) if message.contains("kdm 2")));
}

#[test]
fn rejects_an_undeclared_root_and_dangling_types() {
    assert!(Schema::parse(r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"B","types":{"A":{"fields":{}}}}"#).is_err());
    let dangling = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{"r":{"kind":"ref","of":"Z"}}}}}"#;
    assert!(Schema::parse(dangling).is_err());
}

#[test]
fn rejects_reserved_names_and_empty_enums() {
    let reserved = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{"$type":{"kind":"string"}}}}}"#;
    assert!(Schema::parse(reserved).is_err());
    let reserved_type = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{}},"$B":{"fields":{}}}}"#;
    assert!(matches!(Schema::parse(reserved_type), Err(KdmError::Schema(message)) if message.contains("reserved")));
    let empty = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{"e":{"kind":"enum"}}}}}"#;
    assert!(Schema::parse(empty).is_err());
}

#[test]
fn checks_register_values() {
    let schema = common::schema();
    assert!(schema.check_value("Shape", "x", &json!(1.5)).is_ok());
    assert!(schema.check_value("Shape", "x", &json!("1")).is_err());
    assert!(schema.check_value("Shape", "kind", &json!("ellipse")).is_ok());
    assert!(schema.check_value("Shape", "kind", &json!("star")).is_err());
    assert!(schema.check_value("Shape", "fill", &json!(null)).is_ok());
    assert!(schema.check_value("Shape", "x", &json!(null)).is_err());
    assert!(
        schema
            .check_value(
                "Shape",
                "image",
                &json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "image/png", "size": 3 })
            )
            .is_ok()
    );
    assert!(
        schema
            .check_value("Shape", "image", &json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08" }))
            .is_err()
    );
    // M30: the `blob` kind holds an asset reference; the hash is 64 lower-case hexadecimal characters.
    assert!(
        schema
            .check_value(
                "Shape",
                "image",
                &json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "image/png" })
            )
            .is_ok()
    );
    assert!(
        schema
            .check_value(
                "Shape",
                "image",
                &json!({ "hash": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "image/png", "size": 3 })
            )
            .is_err()
    );
    assert!(schema.check_value("Shape", "image", &json!({ "asset": "kition-asset:ab", "mime": "image/png" })).is_err());
    assert!(schema.check_value("Shape", "label", &json!("text")).is_err());
    assert!(matches!(schema.check_value("Shape", "nope", &json!(1)), Err(KdmError::UnknownField { .. })));
    // What to write instead: the type's fields, and that a field is one name, not a path.
    let unknown = schema.check_value("Shape", "look.line", &json!(1)).unwrap_err().to_string();
    assert!(unknown.contains("its fields:") && unknown.contains("kind") && unknown.contains("one name, not a path"), "{unknown}");
    let container = schema.check_value("Shape", "label", &json!("text")).unwrap_err().to_string();
    assert!(container.contains("text.insert"), "{container}");
}

#[test]
fn integers_must_be_exact_in_every_implementation() {
    let schema = Schema::parse(r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{"n":{"kind":"integer"}}}}}"#).unwrap();
    const SAFE: i64 = 1 << 53;
    for ok in [json!(0), json!(SAFE), json!(-SAFE), json!(-1)] {
        assert!(schema.check_value("A", "n", &ok).is_ok(), "{ok}");
    }
    for bad in [json!(SAFE + 1), json!(-SAFE - 1), json!(i64::MAX), json!(u64::MAX), json!(1.5), json!("1")] {
        assert!(matches!(schema.check_value("A", "n", &bad), Err(KdmError::InvalidValue { .. })), "{bad}");
    }
}

#[test]
fn deserializing_a_schema_checks_it_too() {
    let undeclared_root = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"B","types":{"A":{"fields":{}}}}"#;
    assert!(serde_json::from_str::<Schema>(undeclared_root).is_err());
    let valid = r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{}}}}"#;
    assert_eq!(serde_json::from_str::<Schema>(valid).unwrap(), Schema::parse(valid).unwrap());
}

#[test]
fn rejects_of_and_values_on_kinds_that_do_not_take_them() {
    let field = |def: &str| format!(r#"{{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{{"A":{{"fields":{{"f":{def}}}}}}}}}"#);
    assert!(Schema::parse(&field(r#"{"kind":"ref","of":"A"}"#)).is_ok());
    assert!(Schema::parse(&field(r#"{"kind":"enum","values":["x"]}"#)).is_ok());
    for bad in [
        r#"{"kind":"string","of":"A"}"#,
        r#"{"kind":"map","of":"A"}"#,
        r#"{"kind":"text","of":"A"}"#,
        r#"{"kind":"string","values":["x"]}"#,
        r#"{"kind":"ref","of":"A","values":["x"]}"#,
    ] {
        assert!(matches!(Schema::parse(&field(bad)), Err(KdmError::Schema(_))), "{bad}");
    }
}

#[test]
fn integers_beyond_the_exact_range_never_enter_a_document() {
    let schema = Schema::parse(
        r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{
            "n":{"kind":"number"},"j":{"kind":"json"},"b":{"kind":"blob"}}}}}"#,
    )
    .unwrap();
    const SAFE: i64 = 1 << 53;
    let invalid = |field: &str, value: serde_json::Value| matches!(schema.check_value("A", field, &value), Err(KdmError::InvalidValue { .. }));
    // A number field takes whole doubles of any size, and integers within ±2^53.
    for ok in [json!(SAFE), json!(-SAFE), json!(1e16), json!(-1e300), json!(1.5)] {
        assert!(schema.check_value("A", "n", &ok).is_ok(), "{ok}");
    }
    for bad in [json!(SAFE + 1), json!(-SAFE - 1), json!(i64::MAX), json!(u64::MAX)] {
        assert!(invalid("n", bad.clone()), "{bad}");
    }
    // JSON values and blobs are checked at every depth.
    assert!(schema.check_value("A", "j", &json!({ "a": [1, { "b": SAFE }], "c": 1e16 })).is_ok());
    for bad in [json!(SAFE + 1), json!([0, [u64::MAX]]), json!({ "a": { "b": -SAFE - 1 } })] {
        assert!(invalid("j", bad.clone()), "{bad}");
    }
    assert!(
        schema
            .check_value(
                "A",
                "b",
                &json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "x/y", "size": SAFE })
            )
            .is_ok()
    );
    assert!(invalid(
        "b",
        json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "x/y", "size": SAFE + 1 })
    ));
    assert!(invalid(
        "b",
        json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "x/y", "size": 1, "extra": [u64::MAX] })
    ));
    // Nor do they hold a `__proto__` key, at any depth.
    assert!(invalid("j", json!({ "__proto__": 1 })));
    assert!(invalid("j", json!([{ "a": { "__proto__": [] } }])));
    assert!(invalid(
        "b",
        json!({ "asset": "kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", "mime": "x/y", "size": 1, "extra": { "__proto__": 1 } })
    ));
}

/// An enum refusal names the values the field takes (KHP A48: "the values themselves when there
/// are few"): up to 20 of them, then how many more and where `describe` lists them all. Kition
/// Photo's `Image.depth`, `Image.mode`, and `Layer.blend` answered only "expects a enum value".
/// `@kition/kdm`'s `schema.test.ts` holds the TypeScript twin to the same text.
#[test]
fn an_enum_refusal_lists_the_values() {
    let schema = common::schema();
    let message = schema.check_value("Shape", "kind", &json!("star")).unwrap_err().to_string();
    assert_eq!(message, "field `kind` of `Shape` takes one of `rect`, `ellipse`, not `star`");
    let message = schema.check_value("Shape", "kind", &json!(3)).unwrap_err().to_string();
    assert_eq!(message, "field `kind` of `Shape` takes one of `rect`, `ellipse`, not a number");
    let many: Vec<String> = (1..=23).map(|n| format!("v{n}")).collect();
    let schema = Schema::parse(&format!(
        r#"{{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{{"A":{{"fields":{{"e":{{"kind":"enum","values":{}}}}}}}}}}}"#,
        json!(many)
    ))
    .unwrap();
    let message = schema.check_value("A", "e", &json!("v0")).unwrap_err().to_string();
    let first: Vec<String> = many.iter().take(20).map(|value| format!("`{value}`")).collect();
    assert_eq!(message, format!("field `e` of `A` takes one of {}, and 3 more (`describe` lists them all), not `v0`", first.join(", ")));
}

/// A refused value names its kind with the right article: "an integer", "a number".
#[test]
fn a_kind_refusal_reads_as_english() {
    let schema =
        Schema::parse(r#"{"kdm":1,"kit":"k","schemaVersion":1,"root":"A","types":{"A":{"fields":{"i":{"kind":"integer"},"n":{"kind":"number"}}}}}"#)
            .unwrap();
    assert_eq!(schema.check_value("A", "i", &json!("x")).unwrap_err().to_string(), "field `i` of `A` expects an integer value");
    assert_eq!(schema.check_value("A", "n", &json!("x")).unwrap_err().to_string(), "field `n` of `A` expects a number value");
}

/// KitModel M31: `type`, `entries`, member descriptions and typed marks are read, refused when they
/// name no shared type or unit, change no value's validity beyond numeric limits, and
/// `undescribed` lists what has no described shape.
#[test]
fn json_map_and_mark_values_are_described() {
    let schema = |fields: serde_json::Value| {
        json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": fields } } }).to_string()
    };
    let described = Schema::parse(&schema(json!({
        "xfrm": { "kind": "json", "type": "office.Frame" },
        "look": { "kind": "map", "entries": { "fill": { "type": "office.Fill" }, "dash": { "values": ["solid", "dash"], "optional": true, "default": "solid" } } },
        "margin": { "kind": "json", "members": { "left": { "unit": "pt", "minimum": 0, "description": "The left margin." }, "kind": { "values": ["a", "b"] } } },
        "body": { "kind": "text", "marks": { "link": { "expand": "none", "type": "kdm.Link" } } },
        "raw": { "kind": "json" },
        "cells": { "kind": "map" },
        "plain": { "kind": "text", "marks": { "bold": { "expand": "after" } } }
    })))
    .unwrap();
    assert_eq!(described.undescribed(), ["A.cells", "A.plain mark bold", "A.raw"]);
    assert!(described.check_value("A", "margin", &json!({ "left": 2, "kind": "a" })).is_ok());
    assert!(described.check_value("A", "margin", &json!({ "left": -1 })).is_err());
    assert!(described.check_value("A", "xfrm", &json!({ "anything": true })).is_ok());
    for bad in [
        json!({ "x": { "kind": "json", "type": "office.Nope" } }),
        json!({ "x": { "kind": "string", "type": "kdm.Color" } }),
        json!({ "x": { "kind": "json", "entries": { "a": { "type": "office.Fill" } } } }),
        json!({ "x": { "kind": "map", "entries": { "a": { "minimum": 0 } } } }),
        json!({ "x": { "kind": "json", "members": { "a": { "unit": "emu" } } } }),
        json!({ "x": { "kind": "text", "marks": { "m": { "expand": "none", "type": "Color" } } } }),
    ] {
        assert!(matches!(Schema::parse(&schema(bad.clone())), Err(KdmError::Schema(_))), "{bad}");
    }
}

/// KitModel M4c, M31: a mark definition describes its value as a member does (`unit`, `values`,
/// numeric limits, `default`, `description`) beside `expand` and `type`; such a mark is described,
/// a definition with only `expand` still loads and is listed, and a wrong unit, an empty word, an
/// `optional` mark or a mark without `expand` is refused.
#[test]
fn marks_are_described_like_members() {
    let schema = |marks: serde_json::Value| {
        json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "body": { "kind": "text", "marks": marks } } } } })
            .to_string()
    };
    let described = Schema::parse(&schema(json!({
        "size": { "expand": "after", "unit": "pt", "minimum": 1, "description": "The size." },
        "strike": { "expand": "after", "values": ["none", "single", "double"], "default": "none" },
        "color": { "expand": "after", "type": "kdm.Color" },
        "bold": { "expand": "after" }
    })))
    .unwrap();
    assert_eq!(described.undescribed(), ["A.body mark bold"]);
    let marks = &described.types["A"].fields["body"].marks;
    assert_eq!(marks["size"].value.unit.as_deref(), Some("pt"));
    assert_eq!(marks["size"].value.description.as_deref(), Some("The size."));
    assert_eq!(marks["strike"].value.values, ["none", "single", "double"]);
    assert_eq!(marks["strike"].value.default, Some(json!("none")));
    assert_eq!(marks["color"].value_description().value_type.as_deref(), Some("kdm.Color"));
    assert!(marks["bold"].value == kition_kdm::NumberLimits::default() && !marks["bold"].is_described());
    for bad in [
        json!({ "size": { "expand": "after", "unit": "emu" } }),
        json!({ "strike": { "expand": "after", "values": ["none", ""] } }),
        json!({ "size": { "expand": "after", "unit": "pt", "optional": true } }),
        json!({ "size": { "unit": "pt" } }),
        json!({ "size": { "expand": "after", "colour": "red" } }),
        json!({ "size": { "expand": "after", "minimum": 2, "maximum": 1 } }),
    ] {
        assert!(matches!(Schema::parse(&schema(bad.clone())), Err(KdmError::Schema(_))), "{bad}");
    }
}

/// KitModel M31: a `json` field describes its whole value with a member's keys (`valueKind`,
/// `items`, `tuple`, `oneOf`, `tag` and `variants`, `const`, `format`, `values`, `prefixes`,
/// `description`), a `map` field its keys by `prefixes` and its entries as a type's members by
/// `entriesType`, and a schema names its own value shapes once in `definitions`; such fields are
/// described, a definition is named apart from the shared types and the object types, and a name
/// neither shared nor defined is refused as before. Write checks are unchanged.
#[test]
fn whole_values_prefixes_entry_types_and_definitions_are_read() {
    let schema = |fields: serde_json::Value, definitions: serde_json::Value| {
        json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": fields } }, "definitions": definitions })
            .to_string()
    };
    let described = Schema::parse(&schema(
        json!({
            "fonts": { "kind": "json", "items": { "members": { "name": { "kind": "string" }, "font": { "type": "kdm.AssetRef" } } }, "description": "The embedded fonts." },
            "parts": { "kind": "json", "items": { "type": "KeptPart" } },
            "background": { "kind": "json", "tag": "kind", "variants": { "fill": { "members": { "fill": { "type": "office.Fill" } } }, "ref": { "members": { "idx": { "kind": "integer" } } } } },
            "word": { "kind": "json", "values": ["a", "b"] },
            "tree": { "kind": "json", "type": "Group" },
            "ink": { "kind": "map", "prefixes": { "stroke:": { "members": { "n": { "kind": "integer" }, "stroke": { "type": "office.InkStroke" } } } } },
            "chart": { "kind": "map", "entriesType": "office.Chart" },
            "raw": { "kind": "json", "description": "Anything." }
        }),
        json!({
            "KeptPart": { "members": { "path": { "kind": "string" }, "bytes": { "type": "kdm.AssetRef" } } },
            "Group": { "members": { "name": { "kind": "string" }, "children": { "items": { "type": "Group" }, "optional": true } } },
            "kit.t.Mark": { "kind": "boolean" }
        }),
    ))
    .unwrap();
    assert_eq!(described.undescribed(), ["A.raw"]);
    assert_eq!(described.definitions.len(), 3);
    assert_eq!(described.types["A"].fields["fonts"].description.as_deref(), Some("The embedded fonts."));
    assert!(described.check_value("A", "background", &json!("anything")).is_ok(), "write checks do not change");
    assert!(described.check_value("A", "word", &json!("c")).is_ok(), "write checks do not change");
    for (fields, definitions) in [
        (json!({ "x": { "kind": "json", "type": "Nope" } }), json!({})),
        (json!({ "x": { "kind": "string", "items": {} } }), json!({})),
        (json!({ "x": { "kind": "map", "tag": "kind", "variants": { "a": {} } } }), json!({})),
        (json!({ "x": { "kind": "json", "entriesType": "office.Chart" } }), json!({})),
        (json!({ "x": { "kind": "map", "entriesType": "office.Nope" } }), json!({})),
        (json!({ "x": { "kind": "text", "prefixes": { "a": {} } } }), json!({})),
        (json!({ "x": { "kind": "map", "prefixes": { "": {} } } }), json!({})),
        (json!({ "x": { "kind": "map", "prefixes": { "a:": { "minimum": 0 } } } }), json!({})),
        (json!({ "x": { "kind": "json", "items": {}, "tuple": [{}] } }), json!({})),
        (json!({ "x": { "kind": "json", "valueKind": "array", "members": { "a": {} } } }), json!({})),
        (json!({ "x": { "kind": "string", "values": ["a"] } }), json!({})),
        (json!({ "x": { "kind": "json" } }), json!({ "office.Mine": {} })),
        (json!({ "x": { "kind": "json" } }), json!({ "Other.Mine": {} })),
        (json!({ "x": { "kind": "json" } }), json!({ "A": {} })),
        (json!({ "x": { "kind": "json" } }), json!({ "B": { "type": "Nope" } })),
    ] {
        assert!(matches!(Schema::parse(&schema(fields.clone(), definitions.clone())), Err(KdmError::Schema(_))), "{fields} {definitions}");
    }
}
