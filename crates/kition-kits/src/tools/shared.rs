// Copied from kition-sdk crates/kition-kits/src/tools/shared.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The shared values a command's parameters hold (a colour, a fill, a stroke, a frame, geometry,
//! effects, the text of a shape, a chart), typed for the agent from their one definition: the
//! shared types of `kition_office_core::stored` and the KDM (`kdm.Color`), as
//! `schemas/shared-types.json` publishes them (KitModel M31, KitDrawing section 10). A kit whose
//! command schema leaves such a parameter untyped (`fill: {}`, a `text` with only a description,
//! chart members `{}`) has it answered by `<prefix>_commands` as a reference to the type
//! (`{"$ref": "#/types/office.Fill"}`), and the answer lists each type it references once, under
//! `types`: in full as JSON Schema with `detail`, else its description and one canonical example.
//! A parameter is typed by its name as the KitDrawing set names its members (`fill`, `stroke`,
//! `frame`, `geometry`, `effects`, `text`, `chart`, `color`, ...), or by `x-khp-type` where a kit
//! names the type itself; a parameter the kit types already is left as it is.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};

/// Where an answer's references point: its `types` member.
const AT: &str = "#/types/";

/// Every shared type's definition, in the description language, by name.
static DEFINITIONS: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    let document = kition_kdm::conformance::shared_types_document(kition_office_core::stored::shared_type_definitions());
    serde_json::from_str::<Value>(&document).ok().and_then(|document| document["types"].as_object().cloned()).unwrap_or_default()
});

/// One canonical example of each type a command parameter is typed as: the one way to write it.
const EXAMPLES: &[(&str, &str)] = &[
    ("kdm.Color", r##"{"rgb": "#1E3A8A"}"##),
    ("office.Fill", r##"{"color": {"rgb": "#FFFFFF"}}"##),
    ("office.Stroke", r##"{"color": {"rgb": "#E2DED5"}, "width": 1}"##),
    ("office.Frame", r#"{"x": 48, "y": 150, "width": 276, "height": 120}"#),
    ("office.Geometry", r#"{"preset": "roundRect", "adjust": {"adj": 16667}}"#),
    ("office.Effects", r##"{"shadow": {"color": {"rgb": "#000000", "alpha": 0.25}, "blur": 6, "distance": 3, "angle": 90}}"##),
    ("office.Shadow", r##"{"color": {"rgb": "#000000", "alpha": 0.25}, "blur": 6, "distance": 3, "angle": 90}"##),
    ("office.Glow", r##"{"color": {"rgb": "#FFD700"}, "size": 8}"##),
    (
        "office.TextBody",
        r##"{"verticalAlign": "center", "insets": {"left": 12, "top": 12, "right": 12, "bottom": 12}, "paragraphs": [{"align": "left", "runs": [{"text": "ARR", "fontSize": 15, "bold": true, "color": {"rgb": "#6B6B6B"}}]}]}"##,
    ),
    ("office.Paragraph", r##"{"align": "center", "runs": [{"text": "Hello", "color": {"rgb": "#1E3A8A"}}]}"##),
    ("office.Run", r##"{"text": "Hello", "fontSize": 18, "bold": true, "color": {"rgb": "#1E3A8A"}}"##),
    ("office.TextBody.Autofit", r#"{"kind": "shrink"}"#),
    ("office.Sides", r#"{"left": 7.2, "top": 3.6, "right": 7.2, "bottom": 3.6}"#),
    (
        "office.Chart",
        r#"{"kind": "column", "title": "Sales", "categories": ["Q1", "Q2"], "series": [{"name": "East", "values": [10, 30], "color": {"theme": "accent1"}}], "legend": "bottom"}"#,
    ),
    (
        "office.Table",
        r##"{"cells": [["Region", "Sales"], ["East", "10"]], "widths": [200, 120], "fills": [{"cell": {"row": 1, "column": 1}, "fill": {"color": {"rgb": "#DDF1E6"}}}]}"##,
    ),
    ("office.Chart.Series", r##"{"name": "East", "values": [10, 30], "color": {"rgb": "#1E3A8A"}}"##),
    (
        "office.Chart.Described",
        r#"{"kind": "column", "title": "Sales", "categories": ["Q1", "Q2"], "series": [{"name": "East", "values": [10, 30], "color": {"theme": "accent1"}}], "legend": "bottom", "text": {"fontSize": 14}}"#,
    ),
    ("office.Chart.Described.Series", r##"{"name": "East", "values": [10, 30], "color": {"rgb": "#1E3A8A"}}"##),
    ("office.Reflection", r#"{"blur": 2, "endPosition": 0.5, "distance": 2}"#),
];

/// The members of a shared type that a command writes in a narrower type than the one the type
/// stores them in: (type, member, the type it is written in). A chart's `text` is stored as
/// `office.Chart.Text` (every run mark) and written as `office.Chart.TextMarks`, the four marks
/// `drawing.insert` and `drawing.chart` take.
const WRITTEN: [(&str, &str, &str); 1] = [("office.Chart", "text", "office.Chart.TextMarks")];

/// The type member `key` of type `ty` is written in, when narrower than the stored one ([`WRITTEN`]).
fn written_member(ty: &str, key: &str) -> Option<&'static str> {
    WRITTEN.iter().find(|(owner, member, _)| *owner == ty && *member == key).map(|(_, _, written)| *written)
}

/// Definition `def` of type `name` as a command writes it: each member of [`WRITTEN`] in its
/// narrower type, the member's description kept.
fn as_written(name: &str, def: &Value) -> Value {
    let mut def = def.clone();
    for (_, member, written) in WRITTEN.iter().filter(|(owner, _, _)| *owner == name) {
        if let Some(slot) = def.get_mut("members").and_then(|members| members.get_mut(*member)) {
            let description = slot.get("description").cloned();
            *slot = json!({ "type": written, "optional": true });
            if let Some(description) = description {
                slot["description"] = description;
            }
        }
    }
    def
}

/// The type a parameter of this name holds, as the KitDrawing set and the shared types name
/// their members.
fn named_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "fill" | "markerFill" => "office.Fill",
        "stroke" | "markerStroke" => "office.Stroke",
        "color" | "fg" | "bg" | "underlineColor" => "kdm.Color",
        "frame" => "office.Frame",
        "geometry" => "office.Geometry",
        "effects" => "office.Effects",
        "shadow" | "innerShadow" => "office.Shadow",
        "glow" => "office.Glow",
        "reflection" => "office.Reflection",
        "text" => "office.TextBody",
        "paragraphs" => "office.Paragraph",
        "runs" => "office.Run",
        "autofit" => "office.TextBody.Autofit",
        "insets" | "margins" | "padding" => "office.Sides",
        "chart" => "office.Chart.Described",
        "table" => "office.Table",
        "gradient" => "office.Gradient",
        "pattern" => "office.Fill.Pattern",
        "series" => "office.Chart.Described.Series",
        "axes" => "office.Chart.Described.Axis",
        _ => return None,
    })
}

/// The names of the value types a command's parameters are typed as (the canonical examples' and
/// the parameter names' types), sorted: what a refusal of an unknown type name lists.
pub(crate) fn value_type_names() -> Vec<&'static str> {
    const PARAMETERS: [&str; 19] = [
        "reflection",
        "fill",
        "stroke",
        "color",
        "frame",
        "geometry",
        "effects",
        "shadow",
        "glow",
        "text",
        "paragraphs",
        "runs",
        "autofit",
        "insets",
        "chart",
        "table",
        "gradient",
        "pattern",
        "series",
    ];
    let mut names: Vec<&'static str> = EXAMPLES.iter().map(|(name, _)| *name).chain(PARAMETERS.iter().filter_map(|name| named_type(name))).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// A definition's own members: its `members`, every variant's, and those of the type it extends.
fn members_of(name: &str) -> Map<String, Value> {
    fn add(def: &Value, out: &mut Map<String, Value>, depth: usize) {
        if depth > 8 {
            return;
        }
        for (key, member) in def["members"].as_object().into_iter().flatten().filter(|(key, _)| *key != "*") {
            out.entry(key.clone()).or_insert_with(|| member.clone());
        }
        for variant in def["variants"].as_object().into_iter().flatten().map(|(_, variant)| variant) {
            add(variant, out, depth + 1);
        }
        if let Some(parent) = def["type"].as_str().and_then(|name| DEFINITIONS.get(name)) {
            add(parent, out, depth + 1);
        }
    }
    let mut out = Map::new();
    if let Some(def) = DEFINITIONS.get(name) {
        add(def, &mut out, 0);
    }
    out
}

/// Every shared type name.
pub(crate) fn defined_names() -> Vec<String> {
    DEFINITIONS.keys().cloned().collect()
}

/// The names in `candidates` nearest `asked` (`office.TextRun` → `office.Run`): those whose last
/// part the asked last part holds or is held by, else those within a few letters; at most three.
pub(crate) fn nearest(asked: &str, candidates: &[String]) -> Vec<String> {
    let last = |name: &str| name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
    let want = last(asked);
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut previous = row[0];
            row[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let here = row[j + 1];
                row[j + 1] = (row[j + 1] + 1).min(row[j] + 1).min(previous + usize::from(ca != *cb));
                previous = here;
            }
        }
        row[b.len()]
    };
    let mut scored: Vec<(usize, &String)> = candidates
        .iter()
        .filter_map(|name| {
            let theirs = last(name);
            if theirs.len() >= 3 && (want.ends_with(&theirs) || want.starts_with(&theirs) || theirs.contains(&want)) {
                Some((0, name))
            } else {
                let d = distance(&want, &theirs);
                (d <= 3).then_some((d, name))
            }
        })
        .collect();
    scored.sort_by_key(|(score, name)| (*score, name.len()));
    let mut out: Vec<String> = Vec::new();
    for (_, name) in scored {
        if !out.contains(name) {
            out.push(name.clone());
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// Whether `name` is a shared type with a definition.
pub(crate) fn is_defined(name: &str) -> bool {
    DEFINITIONS.contains_key(name)
}

/// The shared type names a line of notation names (`office.Paragraph.Spacing`, `kdm.Color`).
pub(crate) fn names_in(line: &str) -> BTreeSet<String> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| (word.starts_with("office.") || word.starts_with("kdm.")) && is_defined(word))
        .map(str::to_owned)
        .collect()
}

/// A reference to the type `name`.
fn reference(name: &str) -> Value {
    json!({ "$ref": format!("{AT}{name}") })
}

/// A definition of the description language as JSON Schema; other types are referenced.
pub(crate) fn json_schema(def: &Value) -> Value {
    let Some(given) = def.as_object() else { return json!({}) };
    let mut out = Map::new();
    let extends = given.get("type").and_then(Value::as_str);
    let structured = given.contains_key("members") || given.contains_key("variants") || given.contains_key("oneOf");
    if let Some(name) = extends.filter(|_| !structured) {
        out = reference(name).as_object().cloned().unwrap_or_default();
    }
    if let Some(kind @ ("string" | "number" | "integer" | "boolean")) = given.get("kind").and_then(Value::as_str) {
        out.insert("type".into(), json!(kind));
    }
    if let Some(values) = given.get("values") {
        out.insert("type".into(), json!("string"));
        out.insert("enum".into(), values.clone());
    }
    if let Some(constant) = given.get("const") {
        out.insert("const".into(), constant.clone());
    }
    if given.get("format").and_then(Value::as_str) == Some("rgb") {
        out.insert("type".into(), json!("string"));
        out.insert("pattern".into(), json!("^#[0-9A-Fa-f]{6}$"));
    }
    if let Some(items) = given.get("items") {
        out.insert("type".into(), json!("array"));
        out.insert("items".into(), json_schema(items));
    }
    if let Some(tuple) = given.get("tuple").and_then(Value::as_array) {
        out.insert("type".into(), json!("array"));
        out.insert("prefixItems".into(), Value::Array(tuple.iter().map(json_schema).collect()));
        out.insert("minItems".into(), json!(tuple.len()));
        out.insert("maxItems".into(), json!(tuple.len()));
    }
    for key in ["minimum", "maximum", "default"] {
        if let Some(value) = given.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    if let Some(branches) = given.get("oneOf").and_then(Value::as_array) {
        out.insert("anyOf".into(), Value::Array(branches.iter().map(json_schema).collect()));
    }
    let object = |members: Option<&Map<String, Value>>, out: &mut Map<String, Value>, required_too: bool| {
        out.insert("type".into(), json!("object"));
        let properties = out.entry("properties").or_insert_with(|| json!({}));
        let mut required = Vec::new();
        for (key, member) in members.into_iter().flatten() {
            if key == "*" {
                continue;
            }
            properties[key] = json_schema(member);
            if required_too && member.get("optional") != Some(&Value::Bool(true)) && member.get("default").is_none() {
                required.push(json!(key));
            }
        }
        if let Some(any) = members.and_then(|members| members.get("*")) {
            out.insert("additionalProperties".into(), json_schema(any));
        }
        if !required.is_empty() {
            out.insert("required".into(), Value::Array(required));
        }
    };
    if let Some(members) = given.get("members").and_then(Value::as_object) {
        object(Some(members), &mut out, true);
    }
    if let Some(variants) = given.get("variants").and_then(Value::as_object) {
        match given.get("tag").and_then(Value::as_str) {
            // Told apart by a member's word (`kind`): the words, and every variant's members.
            Some(tag) => {
                object(None, &mut out, false);
                let words: Vec<&String> = variants.keys().filter(|word| *word != "*").collect();
                out["properties"][tag] = json!({ "type": "string", "enum": words });
                for variant in variants.values() {
                    for (key, member) in variant["members"].as_object().into_iter().flatten() {
                        if out["properties"].get(key).is_none() {
                            out["properties"][key] = json_schema(member);
                        }
                    }
                }
            }
            // Told apart by the one member each has.
            None => {
                let branches: Vec<Value> = variants
                    .iter()
                    .map(|(word, variant)| {
                        if word == "*" {
                            return json!({ "type": "object" });
                        }
                        let mut branch = Map::new();
                        object(variant["members"].as_object(), &mut branch, true);
                        Value::Object(branch)
                    })
                    .collect();
                out.insert("anyOf".into(), Value::Array(branches));
                out.entry("type").or_insert_with(|| json!("object"));
            }
        }
    }
    if let Some(parent) = extends.filter(|_| structured) {
        let own = Value::Object(std::mem::take(&mut out));
        out.insert("allOf".into(), json!([reference(parent), own]));
    }
    let mut description = given.get("description").and_then(Value::as_str).unwrap_or_default().to_owned();
    if let Some(unit) = given.get("unit").and_then(Value::as_str) {
        let unit = match unit {
            "pt" => "points",
            "deg" => "degrees",
            "ratio" => "a fraction",
            other => other,
        };
        description = if description.is_empty() { format!("In {unit}.") } else { format!("{description} In {unit}.") };
    }
    if !description.is_empty() {
        out.insert("description".into(), json!(description));
    }
    Value::Object(out)
}

/// The type `name` as JSON Schema, with its canonical example when it has one.
pub(crate) fn type_schema(name: &str) -> Option<Value> {
    let mut schema = json_schema(DEFINITIONS.get(name)?);
    if let Some(example) = example(name) {
        schema["examples"] = json!([example]);
    }
    Some(schema)
}

/// The canonical example of `name`.
pub(crate) fn example(name: &str) -> Option<Value> {
    EXAMPLES.iter().find(|(named, _)| *named == name).and_then(|(_, text)| serde_json::from_str(text).ok())
}

/// The type names a schema references (`$ref` into `types`).
fn referenced(schema: &Value, out: &mut BTreeSet<String>) {
    match schema {
        Value::Object(fields) => {
            if let Some(name) = fields.get("$ref").and_then(Value::as_str).and_then(|text| text.strip_prefix(AT)) {
                out.insert(name.to_owned());
            }
            fields.values().for_each(|value| referenced(value, out));
        }
        Value::Array(items) => items.iter().for_each(|item| referenced(item, out)),
        _ => {}
    }
}

/// `names` and every type they reference, each as JSON Schema with its example: what
/// `<prefix>_query {describe: "<type>"}` answers for a type, never a commands answer.
#[cfg(test)]
pub(crate) fn closure(names: &BTreeSet<String>) -> Map<String, Value> {
    let mut done: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    let mut next: Vec<String> = names.iter().cloned().collect();
    while let Some(name) = next.pop() {
        if done.contains_key(&name) {
            continue;
        }
        let Some(schema) = type_schema(&name) else { continue };
        let mut more = BTreeSet::new();
        referenced(&schema, &mut more);
        next.extend(more.into_iter().filter(|name| !done.contains_key(name)));
        done.insert(name, schema);
    }
    done.into_iter().collect()
}

/// The most members a compact line shows of one object; the rest are counted.
const SHOWN_MEMBERS: usize = 6;
/// The most words a compact line shows of one word list.
const SHOWN_WORDS: usize = 10;

/// A line short enough to write a type's every form in place (`office.Paragraph.Spacing`).
const SHORT_LINE: usize = 120;

/// The variants a compact line shows for an unrestricted type, taken from its example.
fn example_variants(name: &str) -> Option<Vec<String>> {
    let example = example(name)?;
    let def = DEFINITIONS.get(name)?;
    let variants = def["variants"].as_object()?;
    let shown: Vec<String> = match def["tag"].as_str() {
        Some(tag) => example[tag].as_str().map(|word| vec![word.to_owned()]).unwrap_or_default(),
        None => variants.keys().filter(|variant| example.get(variant.as_str()).is_some()).cloned().collect(),
    };
    (!shown.is_empty()).then_some(shown)
}

/// A definition in one line of notation: members `{a: T, b?: T}`, words `a|b`, lists `T[]`,
/// another type by its name (never expanded), and of a type's variants those `shown`, the rest
/// counted (`| …+9 (describe `kdm.Color`)`).
fn notation(def: &Value, shown: Option<&[String]>, example: Option<&Value>, more_of: &str, full: bool) -> String {
    let Some(given) = def.as_object() else { return "any".to_owned() };
    let structured = given.contains_key("members") || given.contains_key("variants") || given.contains_key("oneOf");
    if let Some(name) = given.get("type").and_then(Value::as_str).filter(|_| !structured) {
        return name.to_owned();
    }
    if let Some(words) = given.get("values").and_then(Value::as_array) {
        let shown_words = if full { words.len() } else { SHOWN_WORDS };
        let listed: Vec<String> = words.iter().take(shown_words).map(|word| word.as_str().map_or_else(|| word.to_string(), str::to_owned)).collect();
        let more = if words.len() > shown_words { format!("|… ({} words)", words.len()) } else { String::new() };
        return format!("{}{more}", listed.join("|"));
    }
    if let Some(constant) = given.get("const") {
        return constant.to_string();
    }
    if given.get("format").and_then(Value::as_str) == Some("rgb") {
        return "\"#RRGGBB\"".to_owned();
    }
    if let Some(items) = given.get("items") {
        return format!("{}[]", notation(items, None, None, more_of, full));
    }
    if let Some(tuple) = given.get("tuple").and_then(Value::as_array) {
        let items: Vec<String> = tuple.iter().map(|item| notation(item, None, None, more_of, full)).collect();
        if items.windows(2).all(|pair| pair[0] == pair[1])
            && let Some(item) = items.first()
        {
            return format!("[{item} ×{}]", items.len());
        }
        return format!("[{}]", items.join(", "));
    }
    if let Some(branches) = given.get("oneOf").and_then(Value::as_array) {
        // Every form in full while the line stays short; else the first in full and the others
        // named by their kind: one line stays one line.
        let all: Vec<String> = branches.iter().map(|branch| notation(branch, None, None, more_of, full)).collect();
        if full || all.join(" | ").chars().count() <= SHORT_LINE {
            return all.join(" | ");
        }
        let first = branches.first().map(|branch| notation(branch, None, None, more_of, full)).unwrap_or_default();
        let others: Vec<&str> = branches
            .iter()
            .skip(1)
            .map(|branch| {
                if branch.get("members").is_some() {
                    "{…}"
                } else if branch.get("items").is_some() {
                    "[…]"
                } else {
                    "…"
                }
            })
            .collect();
        return if others.is_empty() { first } else { format!("{first} | {}", others.join(" | ")) };
    }
    let members = |members: Option<&Map<String, Value>>, example: Option<&Value>| -> String {
        let Some(members) = members else { return String::new() };
        let mut names: Vec<&String> = members.keys().filter(|key| *key != "*").collect();
        // The members the example writes first, then the required, then the rest.
        let rank = |key: &String| {
            let member = &members[key.as_str()];
            if example.is_some_and(|example| example.get(key.as_str()).is_some()) {
                0
            } else if member.get("optional") != Some(&Value::Bool(true)) && member.get("default").is_none() {
                1
            } else {
                2
            }
        };
        names.sort_by_key(|key| rank(key));
        let total = names.len();
        // With an example, the members it writes and the required ones; else the first few.
        let shown = if full {
            total
        } else if example.is_some() && total > 3 {
            names.iter().filter(|key| rank(key) < 2).count().clamp(1, SHOWN_MEMBERS)
        } else {
            SHOWN_MEMBERS
        };
        let mut parts: Vec<String> = names
            .into_iter()
            .take(shown)
            .map(|key| {
                let member = &members[key.as_str()];
                let optional = member.get("optional") == Some(&Value::Bool(true)) || member.get("default").is_some();
                format!("{key}{}: {}", if optional { "?" } else { "" }, notation(member, None, None, more_of, full))
            })
            .collect();
        if total > shown {
            parts.push(format!("…+{}", total - shown));
        }
        if let Some(any) = members.get("*") {
            parts.push(format!("<name>: {}", notation(any, None, None, more_of, full)));
        }
        format!("{{{}}}", parts.join(", "))
    };
    let mut line = String::new();
    if let Some(name) = given.get("type").and_then(Value::as_str) {
        line.push_str(&format!("{name} & "));
    }
    let own = members(given.get("members").and_then(Value::as_object), example);
    if let Some(variants) = given.get("variants").and_then(Value::as_object) {
        let named: Vec<&String> = variants.keys().filter(|variant| *variant != "*").collect();
        let picked: Vec<&String> = named.iter().copied().filter(|variant| shown.is_none_or(|shown| shown.contains(*variant))).collect();
        let hidden = named.len() - picked.len();
        let tail = if hidden > 0 { format!(" | …+{hidden} (describe `{more_of}`)") } else { String::new() };
        match given.get("tag").and_then(Value::as_str) {
            Some(tag) => {
                let words: Vec<&str> = picked.iter().map(|word| word.as_str()).collect();
                let mut extra = Vec::new();
                for word in &picked {
                    if let Some(members) = variants[word.as_str()]["members"].as_object() {
                        extra.push(format!("{word}: {}", members_line(members, more_of, full)));
                    }
                }
                let with = if extra.is_empty() { String::new() } else { format!(" ({})", extra.join("; ")) };
                if !own.is_empty() {
                    line.push_str(&own);
                    line.push_str(" with ");
                }
                line.push_str(&format!("{{{tag}: {}}}{with}{tail}", words.join("|")));
            }
            None => {
                let branches: Vec<String> =
                    picked.iter().map(|variant| members(variants[variant.as_str()]["members"].as_object(), example)).collect();
                if !own.is_empty() {
                    line.push_str(&own);
                    line.push_str(" with one of ");
                }
                line.push_str(&branches.join(" | "));
                line.push_str(&tail);
            }
        }
        return line;
    }
    if !own.is_empty() {
        line.push_str(&own);
        return line;
    }
    let mut kind = match given.get("kind").and_then(Value::as_str) {
        Some(kind) => kind.to_owned(),
        None => "any".to_owned(),
    };
    match (given.get("minimum"), given.get("maximum")) {
        (Some(minimum), Some(maximum)) if maximum.as_f64().is_some_and(|maximum| maximum < 1e9) => kind.push_str(&format!(" {minimum}–{maximum}")),
        _ => {}
    }
    match given.get("unit").and_then(Value::as_str) {
        // A ratio is a fraction: 0.5 is half, never 50.
        Some("ratio") => kind.push_str(" (ratio, 1 = 100%)"),
        Some(unit) => kind.push_str(&format!(" ({unit})")),
        // A number whose definition says what it counts in (`Lines (1 is single).`).
        None if kind.starts_with("number") || kind.starts_with("integer") => {
            if let Some(about) = given.get("description").and_then(Value::as_str).filter(|about| about.chars().count() <= 60) {
                kind.push_str(&format!(" ({})", about.trim_end_matches('.')));
            }
        }
        None => {}
    }
    kind
}

/// The types of a text object listed member for member as `drawing.*` writes them: each with the
/// members the commands take, in order, and whether its first member is required (a paragraph's
/// `runs`, a run's `text`; a text object without `paragraphs` keeps its paragraphs). The stored
/// types hold more (a text body's `rotation`, `listStyle`…), which the commands refuse.
pub(crate) const DEEP: [(&str, &[&str], bool); 3] = [
    ("office.TextBody", &kition_office_core::model::TEXT_BODY_MEMBERS, false),
    ("office.Paragraph", &kition_office_core::model::PARAGRAPH_MEMBERS, true),
    ("office.Run", &kition_office_core::model::RUN_MEMBERS, true),
];

/// A member `drawing.*` writes in other words than its stored type's: the words and forms the
/// commands take, spelled out where the member is listed.
fn written_words(name: &str, key: &str) -> Option<&'static str> {
    Some(match (name, key) {
        // The stored body also has `justify` and `distributed`, which the commands refuse.
        ("office.TextBody", "verticalAlign") => "top|center|bottom",
        // Its three forms where paragraphs are listed, so a line spacing is not written another way;
        // the type is named too, for its own line.
        ("office.Paragraph", "lineSpacing") => {
            "office.Paragraph.Spacing: a number of lines (1.2; 1 is single) | {points: number (pt)} (exactly) | {atLeast: number (pt)} (at least)"
        }
        ("office.Paragraph", "level") => "integer 0–8 (the outline level)",
        _ => return None,
    })
}

/// Type `name` in one line with each of the members `taken` (its own and those of the type it
/// extends), other types named, not expanded. Each may be left out but the first when `first`
/// (`runs`, `text`), as `drawing.*` takes them.
fn every_member_line(name: &str, taken: &[&str], first: bool) -> String {
    let members = members_of(name);
    let parts: Vec<String> = taken
        .iter()
        .enumerate()
        .filter_map(|(at, key)| {
            let member = members.get(*key)?;
            let written = written_words(name, key).map_or_else(|| notation(member, None, None, name, true), str::to_owned);
            Some(format!("{key}{}: {written}", if at == 0 && first { "" } else { "?" }))
        })
        .collect();
    format!("{{{}}}", parts.join(", "))
}

fn members_line(members: &Map<String, Value>, more_of: &str, full: bool) -> String {
    notation(&json!({ "members": members }), None, None, more_of, full)
}

/// `names` as an answer of `<prefix>_commands` lists them: each in one line of notation (`is`)
/// with its canonical example, the types it names not expanded. `declared` gives the variants
/// the kit says it takes of a type (`agent.values`).
///
/// A text object's paragraph and run are listed one level deeper ([`DEEP`]): with `office.TextBody`
/// come `office.Paragraph` and `office.Run`, each in one line with every member `drawing.*` takes.
///
/// With `full`, a line hides nothing: every member, every word and every alternative (of a
/// type's variants those the kit declares it takes, else all); without, a long line shows the
/// first members and words and counts the rest.
pub(crate) fn compact(names: &BTreeSet<String>, declared: &dyn Fn(&str) -> Option<&'static [&'static str]>, full: bool) -> Map<String, Value> {
    let mut names = names.clone();
    if names.contains("office.TextBody") || names.contains("office.Paragraph") {
        names.extend(DEEP.iter().map(|(name, _, _)| (*name).to_owned()));
    }
    names
        .iter()
        .filter_map(|name| {
            let mut def = as_written(name, DEFINITIONS.get(name)?);
            // A kit's declaration is exhaustive. Only an example can leave supported variants out.
            let shown = if let Some(allowed) = declared(name) {
                if let Some(variants) = def.get_mut("variants").and_then(Value::as_object_mut) {
                    variants.retain(|key, _| key == "*" || allowed.contains(&key.as_str()));
                }
                None
            } else if full {
                None
            } else {
                example_variants(name)
            };
            let example = example(name);
            // A deeper type's example is in its holder's (`office.TextBody`).
            let (is, example) = match DEEP.iter().find(|(deep, _, _)| deep == name) {
                Some((_, taken, first)) => (every_member_line(name, taken, *first), example.filter(|_| name == "office.TextBody")),
                None => (notation(&def, shown.as_deref(), example.as_ref(), name, full), example),
            };
            let mut entry = json!({ "is": is });
            if let Some(example) = example {
                entry["example"] = example;
            }
            Some((name.clone(), entry))
        })
        .collect()
}

/// Whether a schema says nothing of its value's type: `{}`, or one with only a description.
fn untyped(schema: &Value) -> bool {
    schema.as_object().is_some_and(|schema| {
        !["type", "$ref", "enum", "const", "oneOf", "anyOf", "allOf", "properties", "items"].iter().any(|key| schema.contains_key(*key))
    })
}

/// A description without a clause it repeats: `a (left out: none); left out: none` is `a (left
/// out: none)`.
pub(crate) fn without_repeats(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for clause in text.split("; ") {
        let bare = clause.trim().trim_matches(|c: char| c == '(' || c == ')' || c == '.').trim();
        if bare.is_empty() || kept.iter().any(|earlier| earlier.contains(bare)) {
            continue;
        }
        kept.push(clause);
    }
    kept.join("; ")
}

/// A parameter schema with its shared values typed: an untyped parameter of a known type becomes a
/// reference to it (`text` either a string or the text object), and an object whose members are
/// untyped takes the type's members for them; descriptions lose the clauses they repeat. Answers
/// the type names it referenced.
pub(crate) fn typed(params: &Value) -> (Value, BTreeSet<String>) {
    let mut schema = params.clone();
    let mut used = BTreeSet::new();
    walk(&mut schema);
    clean_descriptions(&mut schema);
    referenced(&schema, &mut used);
    (schema, used)
}

/// The kit's declaration that its text parameters take the text object only
/// (`agent.values: {"office.TextBody": ["object"]}`, no `"string"`): a text parameter typed as
/// `office.TextBody` or a plain string ([`typed`]) is the text object alone.
pub(crate) fn takes_plain_text(declared: Option<&[&str]>) -> bool {
    declared.is_none_or(|forms| forms.contains(&"string"))
}

/// `schema` with every text parameter that takes `office.TextBody` or a plain string narrowed to
/// the text object, for a kit that takes no plain string ([`takes_plain_text`]).
pub(crate) fn without_plain_text(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            let plain = |branch: &Value| branch.get("description").and_then(Value::as_str) == Some("plain text only");
            let narrowed = fields.get("anyOf").and_then(Value::as_array).and_then(|branches| match branches.as_slice() {
                [object, string] if plain(string) && object.get("$ref").is_some() => Some(object.clone()),
                _ => None,
            });
            if let Some(object) = narrowed {
                fields.remove("anyOf");
                if let Some(reference) = object.get("$ref") {
                    fields.insert("$ref".into(), reference.clone());
                }
            }
            fields.values_mut().for_each(without_plain_text);
        }
        Value::Array(items) => items.iter_mut().for_each(without_plain_text),
        _ => {}
    }
}

/// Types each property of an object schema that names a shared value, and looks inside the
/// others (their members, their items, their branches).
fn walk(schema: &mut Value) {
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for (name, property) in properties.iter_mut() {
            let ty = property.get("x-khp-type").and_then(Value::as_str).map(str::to_owned).or_else(|| named_type(name).map(str::to_owned));
            match ty.filter(|ty| DEFINITIONS.contains_key(ty)) {
                Some(ty) => type_property(property, name, Some(&ty)),
                None => walk(property),
            }
        }
    }
    if let Some(items) = schema.get_mut("items") {
        walk(items);
    }
    for key in ["anyOf", "oneOf"] {
        for branch in schema.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
            walk(branch);
        }
    }
}

/// [`typed`] for one property, of the type `ty` when known.
fn type_property(property: &mut Value, name: &str, ty: Option<&str>) {
    let Some(ty) = ty.filter(|ty| DEFINITIONS.contains_key(*ty)) else { return };
    let description = property.get("description").cloned();
    if untyped(property) {
        let typed = if name == "text" && ty == "office.TextBody" {
            json!({ "anyOf": [reference(ty), { "type": "string", "description": "plain text only" }] })
        } else if matches!(
            ty,
            "office.Paragraph" | "office.Run" | "office.Chart.Series" | "office.Chart.Described.Series" | "office.Chart.Described.Axis"
        ) {
            json!({ "type": "array", "items": reference(ty) })
        } else {
            reference(ty)
        };
        *property = typed;
        if let Some(description) = description {
            property["description"] = description;
        }
        return;
    }
    // An object of the type's members only, none of them narrowed to words of the kit's own: the
    // type itself, which says each member's form once (the kit's description stays beside it).
    let members = members_of(ty);
    if let Some(properties) = property.get("properties").and_then(Value::as_object)
        && !properties.is_empty()
        && properties.iter().all(|(key, schema)| members.contains_key(key) && schema.get("enum").is_none() && schema.get("properties").is_none())
    {
        *property = reference(ty);
        if let Some(description) = description {
            property["description"] = description;
        }
        return;
    }
    // A list of the type's values (`paragraphs`, `series`): its items.
    if let Some(items) = property.get_mut("items") {
        if untyped(items) {
            *items = reference(ty);
        } else {
            type_members(items, ty);
        }
        return;
    }
    type_members(property, ty);
}

/// The untyped members of an object schema typed from the members of `ty`.
fn type_members(object: &mut Value, ty: &str) {
    let members = members_of(ty);
    let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) else { return };
    for (key, property) in properties.iter_mut() {
        // A member written in a narrower type than the one it is stored in.
        if let Some(written) = written_member(ty, key) {
            type_property(property, key, Some(written));
            continue;
        }
        let Some(member) = members.get(key) else {
            match named_type(key) {
                Some(ty) => type_property(property, key, Some(ty)),
                None => walk(property),
            }
            continue;
        };
        if untyped(property) {
            // The kit's words for its member, if any; the type's own are in its schema.
            let description = property.get("description").cloned();
            *property = json_schema(member);
            match description {
                Some(description) => property["description"] = description,
                None => {
                    if let Some(fields) = property.as_object_mut() {
                        fields.remove("description");
                    }
                }
            }
        } else {
            let inner = member["type"].as_str().or_else(|| member["items"]["type"].as_str()).map(str::to_owned);
            match inner.as_deref().or(named_type(key)) {
                Some(ty) => type_property(property, key, Some(ty)),
                None => walk(property),
            }
        }
    }
}

fn clean_descriptions(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            if let Some(Value::String(text)) = fields.get_mut("description") {
                *text = without_repeats(text);
            }
            fields.values_mut().for_each(clean_descriptions);
        }
        Value::Array(items) => items.iter_mut().for_each(clean_descriptions),
        _ => {}
    }
}

/// The described name `name` as a shared value type: the type itself (`office.Fill`), its last
/// segment (`Fill`, `Run`, `Color`), or a member name the KitDrawing set gives it (`runs`,
/// `fill`): the type's name and its JSON Schema with what it references. `None` for another name.
pub(crate) fn describe(name: &str) -> Option<(String, Value)> {
    let found = if DEFINITIONS.contains_key(name) {
        Some(name.to_owned())
    } else if let Some(ty) = named_type(&name.to_ascii_lowercase()) {
        Some(ty.to_owned())
    } else {
        let lower = name.to_ascii_lowercase();
        let matching: Vec<&String> =
            DEFINITIONS.keys().filter(|key| key.rsplit('.').next().is_some_and(|last| last.to_ascii_lowercase() == lower)).collect();
        match matching.as_slice() {
            [one] => Some((*one).clone()),
            _ => DEFINITIONS
                .keys()
                .find(|key| key.to_ascii_lowercase() == format!("office.{lower}") || key.to_ascii_lowercase() == format!("kdm.{lower}"))
                .cloned(),
        }
    }?;
    // The type alone: its own members, with their types, words and descriptions, and its example;
    // a member that holds another shared type names it (`$ref`), and those types are named once,
    // for `describe` to answer in turn, not included.
    let schema = type_schema(&found)?;
    let mut named = BTreeSet::new();
    referenced(&schema, &mut named);
    named.remove(&found);
    let mut answer = json!({ "type": found, "schema": schema });
    if !named.is_empty() {
        answer["typesMore"] = json!(named);
        answer["typesMoreHow"] = json!("each named type is `describe: \"<type>\"` in turn (several: `describe: \"office.Fill,kdm.Color\"`)");
    }
    Some((found, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The drawing parameters of a kit's command as its notation leaves them: `{}` and objects with
    /// untyped members.
    fn drawing_insert() -> Value {
        json!({ "type": "object", "properties": {
            "fill": {}, "stroke": {}, "warp": {},
            "text": { "description": "string | {paragraphs, verticalAlign?} (the text object drawing.describe reads); the text object drawing.describe reads" },
            "effects": { "type": "object", "description": "{shadow?, glow?} (as drawing.describe reads them); as drawing.describe reads them", "properties": { "shadow": {}, "glow": {} } },
            "geometry": { "type": "object", "properties": { "preset": { "type": "string" }, "adjust": {} } },
            "frame": { "type": "object", "properties": { "x": { "type": "number" } } },
            "chart": { "type": "object", "description": "{kind?, legend?}; left out: none; left out: none", "properties": {
                "kind": {}, "legend": {}, "labels": {}, "title": { "type": "string" }, "valueAxis": { "type": "object" },
                "series": { "type": "array", "items": { "type": "object", "properties": { "color": {}, "name": { "type": "string" }, "values": {} } } }
            } },
            "kind": { "type": "string", "enum": ["shape", "textBox", "chart"] }
        } })
    }

    /// Every untyped parameter a shared type is known for is typed from its one definition, with
    /// its enum words; what the kit typed stays; the types are listed once, each with an example
    /// that its own schema accepts.
    #[test]
    fn shared_values_are_typed_from_their_one_definition() {
        let (schema, used) = typed(&drawing_insert());
        let properties = &schema["properties"];
        assert_eq!(properties["fill"], json!({ "$ref": "#/types/office.Fill" }));
        assert_eq!(properties["stroke"], json!({ "$ref": "#/types/office.Stroke" }));
        assert_eq!(properties["text"]["anyOf"][0], json!({ "$ref": "#/types/office.TextBody" }), "the form drawing.describe reads back first");
        assert_eq!(properties["text"]["anyOf"][1]["description"], "plain text only");
        assert_eq!(properties["text"]["description"], "string | {paragraphs, verticalAlign?} (the text object drawing.describe reads)");
        assert_eq!(properties["effects"]["description"], "{shadow?, glow?} (as drawing.describe reads them)");
        assert_eq!(properties["chart"]["description"], "{kind?, legend?}; left out: none");
        assert_eq!(properties["effects"]["$ref"], "#/types/office.Effects", "an object of the type's members only is the type");
        assert_eq!(properties["geometry"]["$ref"], "#/types/office.Geometry", "{}", properties["geometry"]);
        assert_eq!(properties["frame"]["$ref"], "#/types/office.Frame", "an object of the type's members is the type");
        assert_eq!(
            properties["kind"],
            json!({ "type": "string", "enum": ["shape", "textBox", "chart"] }),
            "a typed parameter of no shared type stays"
        );
        let chart = &properties["chart"]["properties"];
        assert_eq!(chart["kind"]["$ref"], "#/types/office.Chart.Kind", "{}", chart["kind"]);
        assert_eq!(chart["legend"]["enum"], json!(["top", "bottom", "left", "right", "topRight"]));
        assert_eq!(chart["labels"]["$ref"], "#/types/office.Chart.Described.Labels", "{}", chart["labels"]);
        assert_eq!(chart["series"]["items"]["properties"]["color"]["$ref"], "#/types/kdm.Color");
        assert_eq!(properties["warp"], json!({}), "a name of no shared type stays as the kit gives it");
        for name in ["office.Fill", "office.Stroke", "office.TextBody", "office.Effects", "kdm.Color"] {
            assert!(used.contains(name), "{name}: {used:?}");
        }

        let types = closure(&used);
        let text = types["office.TextBody"].to_string();
        assert!(text.contains("\"verticalAlign\"") && text.contains("\"justify\""), "the vertical alignment words: {text}");
        assert!(types.contains_key("office.Run") && types.contains_key("office.Run.Marks"), "{:?}", types.keys().collect::<Vec<_>>());
        assert_eq!(types["kdm.Color"]["examples"], json!([{ "rgb": "#1E3A8A" }]));
        assert!(types["office.Chart.Kind"].to_string().contains("\"doughnut\""), "the chart kinds: {}", types["office.Chart.Kind"]);
        // Every example is valid against its type, and a colour string is not.
        let root = json!({ "types": closure(&EXAMPLES.iter().map(|(name, _)| (*name).to_owned()).collect()) });
        for (name, _) in EXAMPLES {
            let mut document = root.clone();
            document["$ref"] = json!(format!("#/types/{name}"));
            let validator = jsonschema::validator_for(&document).unwrap_or_else(|error| panic!("{name}: {error}"));
            let example = example(name).unwrap_or_else(|| panic!("{name}"));
            assert!(validator.is_valid(&example), "{name}: {example} against {}", root["types"][name]);
        }
        let mut color = root.clone();
        color["$ref"] = json!("#/types/office.Fill");
        let validator = jsonschema::validator_for(&color).unwrap_or_else(|error| panic!("{error}"));
        assert!(!validator.is_valid(&json!("#1E3A8A")) && !validator.is_valid(&json!({ "color": "#1E3A8A" })), "one way to write a colour");
        let none = |_: &str| None;
        let lines = compact(&used, &none, false);
        assert!(lines["office.Fill"]["example"].is_object());
        assert!(lines.values().all(|line| line["is"].is_string()), "one line of notation each: {lines:?}");
        // A text object brings its paragraph and run, one line each with every member drawing.* takes.
        let text = compact(&BTreeSet::from(["office.TextBody".to_owned()]), &none, false);
        let paragraph = text["office.Paragraph"]["is"].as_str().unwrap_or_default();
        for member in kition_office_core::model::PARAGRAPH_MEMBERS {
            assert!(paragraph.contains(&format!("{member}?:")) || paragraph.contains(&format!("{member}:")), "{member}: {paragraph}");
        }
        let run = text["office.Run"]["is"].as_str().unwrap_or_default();
        for member in kition_office_core::model::RUN_MEMBERS {
            assert!(run.contains(&format!("{member}?:")) || run.contains(&format!("{member}:")), "{member}: {run}");
        }
        assert!(!paragraph.contains("tabs") && !run.contains("kerningFrom"), "only what drawing.* takes: {paragraph} {run}");
        let kinds = compact(&BTreeSet::from(["office.Chart.Kind".to_owned()]), &none, false);
        assert!(kinds["office.Chart.Kind"]["is"].as_str().is_some_and(|line| line.contains("doughnut")), "{kinds:?}");
    }

    /// The `drawing.*` call that holds a type's value, `{}` marking where: every canonical example
    /// goes through the shared parser there.
    fn holder(name: &str) -> Option<(&'static str, Value)> {
        let frame = json!({ "x": 10, "y": 10, "width": 200, "height": 100 });
        let format = |member: Value| {
            let mut params = json!({ "ids": ["a"] });
            for (key, value) in member.as_object().into_iter().flatten() {
                params[key] = value.clone();
            }
            ("drawing.format", params)
        };
        let text = |body: Value| ("drawing.text", json!({ "ids": ["a"], "text": body }));
        let chart = |chart: Value| ("drawing.insert", json!({ "kind": "chart", "frame": frame, "chart": chart }));
        Some(match name {
            "kdm.Color" => format(json!({ "fill": { "color": "{}" } })),
            "office.Fill" => format(json!({ "fill": "{}" })),
            "office.Stroke" => format(json!({ "stroke": "{}" })),
            "office.Geometry" => format(json!({ "geometry": "{}" })),
            "office.Effects" => format(json!({ "effects": "{}" })),
            "office.Shadow" => format(json!({ "effects": { "shadow": "{}" } })),
            "office.Glow" => format(json!({ "effects": { "glow": "{}" } })),
            "office.Reflection" => format(json!({ "effects": { "reflection": "{}" } })),
            "office.Frame" => ("drawing.transform", json!({ "ids": ["a"], "frame": "{}" })),
            "office.TextBody" => text(json!("{}")),
            "office.Paragraph" => text(json!({ "paragraphs": ["{}"] })),
            "office.Run" => text(json!({ "paragraphs": [{ "runs": ["{}"] }] })),
            "office.TextBody.Autofit" => text(json!({ "autofit": "{}", "paragraphs": [{ "runs": [{ "text": "a" }] }] })),
            "office.Sides" => text(json!({ "insets": "{}", "paragraphs": [{ "runs": [{ "text": "a" }] }] })),
            "office.Chart" => chart(json!("{}")),
            "office.Chart.Series" => chart(json!({ "kind": "column", "categories": ["Q1", "Q2"], "series": ["{}"] })),
            "office.Chart.Described" => chart(json!("{}")),
            "office.Chart.Described.Series" => chart(json!({ "kind": "column", "categories": ["Q1", "Q2"], "series": ["{}"] })),
            "office.Table" => ("drawing.insert", json!({ "kind": "table", "frame": frame, "table": "{}" })),
            _ => return None,
        })
    }

    /// `value` with the string `"{}"` replaced by `example`.
    fn filled(value: &Value, example: &Value) -> Value {
        match value {
            Value::String(at) if at == "{}" => example.clone(),
            Value::Array(items) => Value::Array(items.iter().map(|item| filled(item, example)).collect()),
            Value::Object(members) => Value::Object(members.iter().map(|(key, item)| (key.clone(), filled(item, example))).collect()),
            other => other.clone(),
        }
    }

    /// Every member of the drawing text and effects a kit's own `format.*` commands set is written
    /// through `drawing.*` in its stored form, and described back as written.
    #[test]
    fn the_drawing_text_and_effects_members_are_taken_as_stored() {
        let text = json!({ "ids": ["a"], "text": {
            "textDirection": "vertical", "columns": 2, "columnSpacing": 12.0,
            "paragraphs": [{ "bullet": { "kind": "numbered", "scheme": "arabicPeriod" }, "runs": [{ "text": "x",
                "strikethrough": "double", "baseline": 0.3, "highlight": { "rgb": "#FFFF00" }, "caps": "small", "spacing": 1.5 }] }]
        } });
        let op = kition_office_core::ops::DrawingOp::parse("drawing.text", &text).unwrap_or_else(|error| panic!("{}", error.message));
        let kition_office_core::ops::DrawingOp::Text { body, .. } = op else { panic!("a text change") };
        let described = serde_json::to_value(&body).unwrap_or_default();
        for (at, want) in [
            ("/textDirection", json!("vertical")),
            ("/columns", json!(2)),
            ("/paragraphs/0/runs/0/strikethrough", json!("double")),
            ("/paragraphs/0/runs/0/baseline", json!(0.3)),
            ("/paragraphs/0/runs/0/caps", json!("small")),
            ("/paragraphs/0/bullet/kind", json!("numbered")),
        ] {
            assert_eq!(described.pointer(at), Some(&want), "{at} in {described}");
        }
        let effects = json!({ "ids": ["a"], "effects": { "softEdge": 4.0, "reflection": { "blur": 2.0, "endPosition": 0.5 } } });
        assert!(kition_office_core::ops::DrawingOp::parse("drawing.format", &effects).is_ok());
        let placed = json!({ "ids": ["a"], "placement": { "kind": "float" } });
        assert!(kition_office_core::ops::DrawingOp::parse("drawing.format", &placed).is_ok(), "an object's placement changes");
        let refused = json!({ "ids": ["a"], "effects": { "reflection": { "size": 2 } } });
        assert!(kition_office_core::ops::DrawingOp::parse("drawing.format", &refused).is_err(), "a member a reflection does not take");
    }

    /// Every canonical example the commands tool shows under `types` is taken, as written, by the
    /// shared `drawing.*` parser: an example never shows a form the parser refuses.
    #[test]
    fn every_canonical_example_is_taken_by_the_shared_parser() {
        for (name, _) in EXAMPLES {
            let example = example(name).unwrap_or_else(|| panic!("{name}: the example is no JSON"));
            let (command, params) = holder(name).unwrap_or_else(|| panic!("{name}: no drawing call holds it; add one to `holder`"));
            let params = filled(&params, &example);
            if let Err(error) = kition_office_core::ops::DrawingOp::parse(command, &params) {
                panic!("{name}: the parser refuses its example {example} ({command} {params}): {}", error.to_value());
            }
        }
    }

    /// The untyped schemas (`{}`, or one with only a description) at the parameters a shared type
    /// is known for, by `command.path`, anywhere in a parameter schema.
    fn untyped_shared(command: &str, schema: &Value, path: &str, out: &mut Vec<String>) {
        for (name, property) in schema["properties"].as_object().into_iter().flatten() {
            let at = format!("{path}{name}");
            if named_type(name).is_some() && untyped(property) {
                out.push(format!("{command}.{at}"));
            }
            untyped_shared(command, property, &format!("{at}."), out);
            untyped_shared(command, &property["items"], &format!("{at}[]."), out);
            for branch in property["anyOf"].as_array().into_iter().flatten() {
                untyped_shared(command, branch, &format!("{at}|"), out);
            }
        }
    }

    /// Every command of the Slide kit's catalogue (`tests/fixtures/catalogues/slide.json`, its
    /// parameters as the kit declares them) has every parameter that holds a shared value typed
    /// once the commands tool lists it: no `fill: {}`, `stroke: {}` or `text` with only a
    /// description is left.
    #[test]
    fn no_shared_value_of_the_slide_catalogue_is_left_untyped() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalogues/slide.json");
        let catalogue: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        let commands = catalogue["commands"].as_array().cloned().unwrap_or_default();
        assert!(commands.len() > 200, "the catalogue: {} commands", commands.len());
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for command in &commands {
            let id = command["id"].as_str().unwrap_or_default();
            untyped_shared(id, &command["params"], "", &mut before);
            let (typed, used) = typed(&command["params"]);
            untyped_shared(id, &typed, "", &mut after);
            for name in &used {
                assert!(type_schema(name).is_some(), "{id} references `{name}`, which has no definition");
            }
        }
        assert!(before.iter().any(|at| at == "drawing.insert.fill"), "the kit leaves them untyped: {before:?}");
        assert!(after.is_empty(), "shared values left untyped: {after:?}");
    }

    /// A text object, its paragraphs and its runs are listed with exactly the members `drawing.*`
    /// takes (one way per thing, 2026-12-10): not the stored text body's `rotation`, `upright`,
    /// `horizontalCenter`, `rightToLeftColumns`, `listStyle`, `rawScene3d` or `rawText3d`; its
    /// vertical alignment in the three words the commands take; a paragraph's line spacing in its
    /// three forms right there; a run's fonts of every script.
    #[test]
    fn the_text_lines_list_exactly_what_the_commands_take() {
        let none = |_: &str| None;
        let lines = compact(&BTreeSet::from(["office.TextBody".to_owned()]), &none, false);
        let members = |line: &str| -> BTreeSet<String> {
            // The members at the line's first level: `name?:` or `name:` after `{` or `, `.
            let mut depth = 0usize;
            let mut found = BTreeSet::new();
            let mut word: Option<String> = None;
            for c in line.chars() {
                match c {
                    '{' | '[' | '(' => {
                        depth += 1;
                        word = (depth == 1).then(String::new);
                    }
                    '}' | ']' | ')' => {
                        depth = depth.saturating_sub(1);
                        word = None;
                    }
                    ',' if depth == 1 => word = Some(String::new()),
                    ' ' if word.as_ref().is_some_and(String::is_empty) => {}
                    ':' | '?' if depth == 1 => {
                        if let Some(name) = word.take().filter(|name| !name.is_empty()) {
                            found.insert(name);
                        }
                    }
                    c if c.is_ascii_alphanumeric() => {
                        if let Some(name) = word.as_mut() {
                            name.push(c);
                        }
                    }
                    _ => word = None,
                }
            }
            found
        };
        for (name, taken) in [
            ("office.TextBody", &kition_office_core::model::TEXT_BODY_MEMBERS[..]),
            ("office.Paragraph", &kition_office_core::model::PARAGRAPH_MEMBERS[..]),
            ("office.Run", &kition_office_core::model::RUN_MEMBERS[..]),
        ] {
            let line = lines[name]["is"].as_str().unwrap_or_default();
            assert_eq!(members(line), taken.iter().map(|m| (*m).to_owned()).collect::<BTreeSet<_>>(), "{name}: {line}");
        }
        let text = lines["office.TextBody"]["is"].as_str().unwrap_or_default();
        assert!(text.starts_with("{paragraphs?: office.Paragraph[]") && text.contains("verticalAlign?: top|center|bottom,"), "{text}");
        assert!(lines["office.TextBody"]["example"].is_object(), "the text object keeps its example: {lines:?}");
        let paragraph = lines["office.Paragraph"]["is"].as_str().unwrap_or_default();
        assert!(
            paragraph
                .contains("lineSpacing?: office.Paragraph.Spacing: a number of lines (1.2; 1 is single) | {points: number (pt)} (exactly) | {atLeast: number (pt)} (at least)"),
            "{paragraph}"
        );
        assert!(!paragraph.contains("percent"), "{paragraph}");
        let run = lines["office.Run"]["is"].as_str().unwrap_or_default();
        assert!(run.contains("themeFontEastAsian?: major|minor|majorLatin|minorLatin") && run.contains("fontFamilyEastAsian?: string"), "{run}");
    }

    /// A kit that takes the text object only says so (`agent.values: {"office.TextBody":
    /// ["object"]}`), and its `text` parameters are the text object alone.
    #[test]
    fn a_kit_that_takes_no_plain_text_has_text_parameters_of_the_text_object_only() {
        let (mut schema, _) = typed(&drawing_insert());
        assert!(takes_plain_text(None) && takes_plain_text(Some(&["object", "string"])) && !takes_plain_text(Some(&["object"])));
        without_plain_text(&mut schema);
        assert_eq!(schema["properties"]["text"]["$ref"], "#/types/office.TextBody", "{}", schema["properties"]["text"]);
        assert!(schema["properties"]["text"].get("anyOf").is_none());
        assert!(schema["properties"]["text"]["description"].is_string(), "the kit's description stays");
    }

    /// Describing a type answers that type alone, its members naming the types they hold, within
    /// 8,000 characters for the largest types a kit's agents ask for.
    #[test]
    fn a_described_type_answers_itself_within_a_budget() {
        for name in ["office.TextBody", "office.Chart", "office.Run", "office.Paragraph"] {
            let (_, answer) = describe(name).unwrap_or_else(|| panic!("{name}"));
            let size = answer.to_string().len();
            assert!(size <= 8_000, "{name}: {size} characters");
            assert!(answer["schema"]["examples"].is_array() || example(name).is_none(), "{name}: its example");
        }
        let (_, text) = describe("office.TextBody").unwrap_or_else(|| panic!("text"));
        assert!(text["typesMore"].as_array().is_some_and(|named| named.iter().any(|n| n == "office.Paragraph")), "{text}");
        assert!(!text["schema"].to_string().contains("\"indentLeft\""), "a held type's members are not included");
    }

    #[test]
    fn an_unknown_type_name_is_given_its_nearest_names() {
        let names = defined_names();
        for (asked, near) in [("office.TextRun", "office.Run"), ("office.TextParagraph", "office.Paragraph"), ("office.Strok", "office.Stroke")] {
            let found = nearest(asked, &names);
            assert!(found.iter().any(|name| name == near), "{asked}: {found:?}");
        }
    }

    #[test]
    fn a_described_name_of_a_shared_value_answers_its_type() {
        for (name, ty) in [
            ("Run", "office.Run"),
            ("runs", "office.Run"),
            ("Fill", "office.Fill"),
            ("Color", "kdm.Color"),
            ("Stroke", "office.Stroke"),
            ("Frame", "office.Frame"),
            ("office.Chart", "office.Chart"),
        ] {
            let (found, answer) = describe(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(found, ty, "{name}");
            assert!(answer["schema"].is_object() && answer.get("types").is_none(), "{name}: the type alone, not every type it reaches");
        }
        assert!(describe("Slide").is_none());
        let (table, _) = describe("Table").unwrap_or_else(|| panic!("a table is a shared value"));
        assert_eq!(table, "office.Table");
        let line = compact(&BTreeSet::from([table]), &|_| None, false);
        assert!(line["office.Table"]["is"].as_str().is_some_and(|is| is.starts_with("{cells: string[][]")), "{line:?}");
    }
}
