// Copied from kition-sdk crates/kition-kit-process-protocol/src/seconds.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Time at the agent boundary (decisions-batch3 F1, F2; time-and-layers S-1, S-6): an agent writes
//! and reads every time and duration as one JSON number of seconds; a kit stores and takes ticks
//! (`kdm.Tick`). The boundary converts here, so a kit changes nothing but its declarations. Two
//! boundaries use it: Kition's MCP server (`kition-kits`), and `kition-kit-server` on a connection
//! that asked for [`crate::TIME_SECONDS_FEATURE`] at `kit.initialize` (protocol section 4).
//!
//! - a command parameter or a member of one that the kit's command schema marks `"unit": "tick"`
//!   or `"x-khp-type": "kdm.Tick"` (or a shared type holding times: `kdm.TimeRange`, `kdm.Keys`) is
//!   read from the agent's seconds, exactly from the decimal it wrote, as the nearest tick; any
//!   other form (ticks in `{seconds}`, a string) is refused naming the one form;
//! - what a command answers (its output schema), the objects `<prefix>_query` reads and a
//!   receipt's changes (the model's fields marked `unit: tick` or typed `kdm.Tick`), and a
//!   diagnostic's `target.time` are written back as the shortest decimal of seconds that reads back
//!   as the same tick.
//!
//! A position in music (`"unit": "beat"`, `kdm.Beat`, and `kdm.MusicMap`, which holds them) passes the
//! same way at the same places: the agent's number is quarter notes, the kit's is beat units.
//! Whatever is said of a time below holds for both.
//!
//! JSON numbers pass through `serde_json` as floats, which hold a time exactly up to 2^50 ticks
//! (about 74 minutes). Past that the decimal text itself is kept: the boundary reads each number
//! the agent wrote as text ([`literals`], [`scope`]) and writes the times of its answer as text
//! ([`to_string`]), so a time read and written back is the same tick over the whole range.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use kition_kdm::beat::Beat;
use kition_kdm::tick::Tick;
use serde_json::{Map, Value};

/// The shared types that hold times, and their definitions in the description language.
fn shared_definition(name: &str) -> Option<Value> {
    static DEFINITIONS: OnceLock<Map<String, Value>> = OnceLock::new();
    DEFINITIONS.get_or_init(kition_kdm::conformance::kdm_type_definitions).get(name).cloned()
}

/// What a time counts: how the kit stores it and what an agent writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// Ticks in the kit, seconds to the agent (`kdm.Tick`).
    Seconds,
    /// Beat units in the kit, quarter notes to the agent (`kdm.Beat`).
    Quarters,
}

impl Clock {
    fn of_unit(unit: Option<&Value>) -> Option<Clock> {
        match unit?.as_str()? {
            "tick" => Some(Clock::Seconds),
            "beat" => Some(Clock::Quarters),
            _ => None,
        }
    }

    fn of_type(name: Option<&Value>) -> Option<Clock> {
        match name?.as_str()? {
            "kdm.Tick" => Some(Clock::Seconds),
            "kdm.Beat" => Some(Clock::Quarters),
            _ => None,
        }
    }

    /// The clock of a JSON Schema node that is one time: by its `unit`, its `x-khp-type`, or a
    /// reference to the type. The `unit` of a list is its numbers' ([`list_of_times`]).
    fn of_node(node: &Value) -> Option<Clock> {
        if node["type"] == "array" {
            return None;
        }
        let referred = || match node.get("$ref")?.as_str()? {
            reference if reference.ends_with("kdm.Tick") => Some(Clock::Seconds),
            reference if reference.ends_with("kdm.Beat") => Some(Clock::Quarters),
            _ => None,
        };
        Clock::of_unit(node.get("unit")).or_else(|| Clock::of_type(node.get("x-khp-type"))).or_else(referred)
    }

    /// The clock of a definition in the description language that is one time.
    fn of_def(def: &Value) -> Option<Clock> {
        Clock::of_type(def.get("type")).or_else(|| Clock::of_unit(def.get("unit")))
    }
}

/// A JSON Schema list whose `unit` is that of the numbers in it (`{ "type": "array", "unit": "tick",
/// "items": { "type": "integer" } }`), written with the unit on its items, where a time is one number;
/// `None` for a node that is no such list of times.
fn list_of_times(node: &Value) -> Option<Value> {
    let unit = node.get("unit").filter(|unit| node["type"] == "array" && Clock::of_unit(Some(unit)).is_some())?;
    let mut list = node.as_object()?.clone();
    list.remove("unit");
    let items = list.entry("items").or_insert_with(|| Value::Object(Map::new())).as_object_mut()?;
    if matches!(items.get("type").and_then(Value::as_str), None | Some("array" | "integer" | "number")) {
        items.entry("unit").or_insert_with(|| unit.clone());
    }
    Some(Value::Object(list))
}

/// Whether a JSON Schema node is one time: `"unit": "tick"` or `"beat"`, `"x-khp-type"` `kdm.Tick`
/// or `kdm.Beat`, or a reference to one of them.
pub fn is_time(node: &Value) -> bool {
    Clock::of_node(node).is_some()
}

/// Whether a JSON Schema node holds a time anywhere.
pub fn holds_time(node: &Value) -> bool {
    if is_time(node) || node.get("x-khp-type").and_then(Value::as_str).and_then(shared_definition).is_some_and(|def| def_holds_time(&def)) {
        return true;
    }
    if let Some(list) = list_of_times(node) {
        return holds_time(&list);
    }
    match node {
        Value::Object(map) => map.iter().any(|(key, inner)| key != "description" && key != "x-khp-type" && holds_time(inner)),
        Value::Array(items) => items.iter().any(holds_time),
        _ => false,
    }
}

/// Whether a definition in the description language holds a time.
fn def_holds_time(def: &Value) -> bool {
    holds_time_within(def, 0)
}

/// [`def_holds_time`], following shared types (`kdm.TimeRange`, `kdm.Keys`) at most a few deep: a
/// shared type may name itself (a colour's members are colours).
fn holds_time_within(def: &Value, depth: usize) -> bool {
    if def_is_time(def) {
        return true;
    }
    if depth < 4
        && let Some(shared) = def.get("type").and_then(Value::as_str).filter(|name| name.starts_with("kdm.")).and_then(shared_definition)
        && holds_time_within(&shared, depth + 1)
    {
        return true;
    }
    match def {
        Value::Object(map) => map.iter().any(|(key, inner)| key != "description" && holds_time_within(inner, depth)),
        Value::Array(items) => items.iter().any(|item| holds_time_within(item, depth)),
        _ => false,
    }
}

/// A command's JSON Schema as an agent is shown it: every time (`unit: tick`, `kdm.Tick`) a
/// number of seconds, and every position in music (`unit: beat`, `kdm.Beat`) a number of quarter
/// notes, without the stored range.
pub fn as_seconds(schema: &mut Value) {
    if let Some(list) = list_of_times(schema) {
        *schema = list;
    }
    if let Some(clock) = Clock::of_node(schema)
        && let Value::Object(node) = schema
    {
        for key in ["minimum", "maximum", "$ref", "x-khp-type"] {
            node.remove(key);
        }
        node.insert("type".into(), Value::from("number"));
        let (unit, form) = match clock {
            Clock::Seconds => ("s", "In seconds, on the composition's or sequence's time (a JSON number, `1.5`)."),
            Clock::Quarters => ("quarter", "In quarter notes (a JSON number, `1.5`; write a third with four decimals, `0.3333`)."),
        };
        node.insert("unit".into(), Value::from(unit));
        let said = node.get("description").and_then(Value::as_str).map(str::to_owned);
        node.insert("description".into(), Value::from(said.map_or_else(|| form.to_owned(), |said| format!("{said} {form}"))));
        return;
    }
    match schema {
        Value::Object(map) => map.iter_mut().filter(|(key, _)| key.as_str() != "description").for_each(|(_, inner)| as_seconds(inner)),
        Value::Array(items) => items.iter_mut().for_each(as_seconds),
        _ => {}
    }
}

/// The exact text of the number at `pointer` of the call's input, when the server kept it.
fn literal(pointer: &str) -> Option<String> {
    EXACT.try_with(|exact| exact.input.get(pointer).cloned()).ok().flatten()
}

/// What the kit stores for the agent's number at `pointer`: ticks for its seconds, beat units for
/// its quarter notes; `name` words the refusal.
fn stored_of(clock: Clock, value: &Value, pointer: &str, name: &str) -> Result<Value, String> {
    let text = literal(pointer).filter(|_| value.is_number());
    let stored = match (clock, text) {
        (Clock::Seconds, Some(text)) => Tick::from_seconds_text(&text).map(Tick::ticks),
        (Clock::Seconds, None) => Tick::from_seconds_value(value).map(Tick::ticks),
        (Clock::Quarters, Some(text)) => Beat::from_quarters_text(&text).map(Beat::units),
        (Clock::Quarters, None) => Beat::from_quarters_value(value).map(Beat::units),
    };
    stored.map(Value::from).map_err(|why| format!("`{name}` is a {}: {why}", if clock == Clock::Seconds { "time" } else { "position in music" }))
}

/// The agent's seconds in `value` as ticks, at every time `node` (a JSON Schema) marks; `pointer`
/// is where `value` is in the call's input, `name` how a refusal names it.
pub fn ticks_in(node: &Value, value: &mut Value, pointer: &str, name: &str) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    if let Some(clock) = Clock::of_node(node) {
        *value = stored_of(clock, value, pointer, name)?;
        return Ok(());
    }
    if let Some(def) = node.get("x-khp-type").and_then(Value::as_str).and_then(shared_definition).filter(def_holds_time) {
        return def_ticks_in(&def, value, pointer, name);
    }
    if let Some(list) = list_of_times(node) {
        return ticks_in(&list, value, pointer, name);
    }
    if let Some(branches) = node.get("oneOf").or_else(|| node.get("anyOf")).and_then(Value::as_array) {
        // The branch of the value's own kind: a number for a time, an object or a list for one holding times.
        let fits = |branch: &&Value| match value {
            Value::Number(_) => is_time(branch),
            Value::Object(_) => branch.get("properties").is_some() || branch.get("x-khp-type").is_some(),
            Value::Array(_) => branch.get("items").is_some(),
            _ => false,
        };
        if let Some(branch) = branches.iter().find(fits) {
            return ticks_in(branch, value, pointer, name);
        }
    }
    match value {
        Value::Object(members) => {
            let properties = node.get("properties").and_then(Value::as_object);
            // An open member (`additionalProperties`, `patternProperties`'s one schema) holds
            // times where its schema marks them.
            let open = open_schema(node);
            for (key, inner) in members.iter_mut() {
                if let Some(schema) = properties.and_then(|properties| properties.get(key)).or(open) {
                    ticks_in(schema, inner, &format!("{pointer}/{}", token(key)), &format!("{name}.{key}"))?;
                }
            }
        }
        Value::Array(items) => {
            if let Some(schema) = node.get("items") {
                for (index, item) in items.iter_mut().enumerate() {
                    ticks_in(schema, item, &format!("{pointer}/{index}"), &format!("{name}[{index}]"))?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// [`ticks_in`] for a definition in the description language (`members`, `entries`, `items`,
/// `variants`, `type`).
fn def_ticks_in(def: &Value, value: &mut Value, pointer: &str, name: &str) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    if let Some(clock) = Clock::of_def(def) {
        *value = stored_of(clock, value, pointer, name)?;
        return Ok(());
    }
    if let Some(inner) = def.get("type").and_then(Value::as_str).and_then(shared_definition).filter(def_holds_time) {
        return def_ticks_in(&inner, value, pointer, name);
    }
    let variant = variant_of(def, value);
    match value {
        Value::Object(members) => {
            for (key, inner) in members.iter_mut() {
                if let Some(member) = described_member(def, key).or_else(|| described_member(variant.as_ref()?, key)) {
                    def_ticks_in(&member, inner, &format!("{pointer}/{}", token(key)), &format!("{name}.{key}"))?;
                }
            }
        }
        Value::Array(items) => {
            if let Some(item) = def.get("items") {
                for (index, value) in items.iter_mut().enumerate() {
                    def_ticks_in(item, value, &format!("{pointer}/{index}"), &format!("{name}[{index}]"))?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// The one schema of a JSON Schema object's open members: `additionalProperties` when it is a
/// schema, else the schema of a lone `patternProperties`.
fn open_schema(node: &Value) -> Option<&Value> {
    if let Some(open) = node.get("additionalProperties").filter(|open| open.is_object()) {
        return Some(open);
    }
    match node.get("patternProperties").and_then(Value::as_object) {
        Some(patterns) if patterns.len() == 1 => patterns.values().next(),
        _ => None,
    }
}

/// How a description in the description language (M31) describes its member or map key `key`:
/// `members`, then `entries` (a key, else `*`), then the longest of `prefixes` that starts it.
fn described_member(def: &Value, key: &str) -> Option<Value> {
    if let Some(member) = def.get("members").and_then(|members| members.get(key)) {
        return Some(member.clone());
    }
    if let Some(entry) = def.get("entries").and_then(|entries| entries.get(key).or_else(|| entries.get("*"))) {
        return Some(entry.clone());
    }
    def.get("prefixes")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(prefix, _)| key.starts_with(prefix.as_str()))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, described)| described.clone())
}

/// The one of `def`'s `variants` that the object `value` takes, by the rule of the description
/// language (M31): the word in the member `tag` names, else the one variant a member of the object
/// is called like, else `*`. A shared type it names is written out.
fn variant_of(def: &Value, value: &Value) -> Option<Value> {
    let (variants, held) = (def.get("variants")?.as_object()?, value.as_object()?);
    let name = match def.get("tag").and_then(Value::as_str) {
        Some(tag) => held.get(tag).and_then(Value::as_str),
        None => variants.keys().map(String::as_str).find(|name| held.contains_key(*name)),
    };
    let taken = name.filter(|name| *name != "*").and_then(|name| variants.get(name)).or_else(|| variants.get("*"))?;
    Some(taken.get("type").and_then(Value::as_str).and_then(shared_definition).unwrap_or_else(|| taken.clone()))
}

/// The description of the member `key` of a value whose variant nobody knows, a path alone being
/// given: where every variant that has the member holds the same kind of time in it, or none does.
fn agreed_member(def: &Value, key: &str) -> Option<Value> {
    let mut found = def.get("variants")?.as_object()?.values().filter_map(|variant| described_member(variant, key));
    let first = found.next()?;
    let alike = |other: Value| match (Clock::of_def(&first), Clock::of_def(&other)) {
        (None, None) => other == first || !(def_holds_time(&first) || def_holds_time(&other)),
        (one, another) => one == another,
    };
    found.all(alike).then_some(first)
}

/// A JSON Pointer token.
fn token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The seconds an agent reads for the tick `value` (left as it is when it is no tick).
fn seconds_of(value: &Value) -> Value {
    match value.as_i64().and_then(|ticks| Tick::new(ticks).ok()) {
        Some(tick) => {
            let seconds = tick.seconds_value();
            record(&seconds, tick);
            seconds
        }
        None => value.clone(),
    }
}

/// The number an agent reads for the stored `value`: seconds for a tick, quarter notes for a beat.
fn read_of(clock: Clock, value: &Value) -> Value {
    match clock {
        Clock::Seconds => seconds_of(value),
        Clock::Quarters => Beat::from_value(value).map_or_else(|_| value.clone(), Beat::quarters_value),
    }
}

/// Ticks in `value` (a command's answer) as seconds, at every time `node` (its output JSON Schema)
/// marks.
pub fn seconds_out(node: &Value, value: &mut Value) {
    if let Some(clock) = Clock::of_node(node) {
        *value = read_of(clock, value);
        return;
    }
    if let Some(def) = node.get("x-khp-type").and_then(Value::as_str).and_then(shared_definition).filter(def_holds_time) {
        return def_seconds_out(&def, value);
    }
    if let Some(list) = list_of_times(node) {
        return seconds_out(&list, value);
    }
    if let Some(branches) = node.get("oneOf").or_else(|| node.get("anyOf")).and_then(Value::as_array) {
        for branch in branches {
            seconds_out(branch, value);
        }
        return;
    }
    match value {
        Value::Object(members) => {
            let properties = node.get("properties").and_then(Value::as_object);
            let open = open_schema(node);
            for (key, inner) in members.iter_mut() {
                if let Some(schema) = properties.and_then(|properties| properties.get(key)).or(open) {
                    seconds_out(schema, inner);
                }
            }
        }
        Value::Array(items) => {
            if let Some(schema) = node.get("items") {
                items.iter_mut().for_each(|item| seconds_out(schema, item));
            }
        }
        _ => {}
    }
}

/// [`seconds_out`] for a definition in the description language.
fn def_seconds_out(def: &Value, value: &mut Value) {
    if let Some(clock) = Clock::of_def(def) {
        *value = read_of(clock, value);
        return;
    }
    if let Some(inner) = def.get("type").and_then(Value::as_str).and_then(shared_definition).filter(def_holds_time) {
        return def_seconds_out(&inner, value);
    }
    let variant = variant_of(def, value);
    match value {
        Value::Object(members) => {
            for (key, inner) in members.iter_mut() {
                if let Some(member) = described_member(def, key).or_else(|| described_member(variant.as_ref()?, key)) {
                    def_seconds_out(&member, inner);
                }
            }
        }
        Value::Array(items) => {
            if let Some(item) = def.get("items") {
                items.iter_mut().for_each(|value| def_seconds_out(item, value));
            }
        }
        _ => {}
    }
}

/// The fields of each type of the kit's object model (`model.describe`) that hold times: a
/// field's description (`kind`, `unit`, `type`, its `members`, `items`), the schema's own value
/// shapes (`definitions`) a `type` names written out in place. Beside them, the fields that lead to
/// objects holding times (a `ref`, `list` or `map` of such a type, `{kind, of}`): a receipt names
/// a change of an owned object by a path through them (`sequence.duration`,
/// `effects.1.params.opacity.keyframes`). A field of one of these names in another type is there too,
/// though it holds no time: a write by its name is not one of a time ([`ops_in`]).
pub fn timed_fields(described: &Value) -> HashMap<String, Map<String, Value>> {
    let definitions = described.get("definitions").and_then(Value::as_object);
    let mut out: HashMap<String, Map<String, Value>> = HashMap::new();
    for (ty, def) in described["types"].as_object().into_iter().flatten() {
        let fields: Map<String, Value> = def["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, field)| (name, definitions.map_or_else(|| field.clone(), |definitions| written_out(field, definitions, 0))))
            .filter(|(_, field)| def_holds_time(field))
            .map(|(name, field)| (name.clone(), field))
            .collect();
        if !fields.is_empty() {
            out.insert(ty.clone(), fields);
        }
    }
    // The fields that lead to a type holding times, until no more do.
    loop {
        let mut links: Vec<(String, String, Value)> = Vec::new();
        for (ty, def) in described["types"].as_object().into_iter().flatten() {
            for (name, field) in def["fields"].as_object().into_iter().flatten() {
                let kind = field["kind"].as_str().filter(|kind| matches!(*kind, "ref" | "list" | "map"));
                let of = field["of"].as_str().filter(|of| out.contains_key(*of));
                if let (Some(kind), Some(of)) = (kind, of)
                    && out.get(ty).is_none_or(|fields| !fields.contains_key(name))
                {
                    links.push((ty.clone(), name.clone(), serde_json::json!({ "kind": kind, "of": of })));
                }
            }
        }
        if links.is_empty() {
            break;
        }
        for (ty, name, link) in links {
            out.entry(ty).or_default().insert(name, link);
        }
    }
    let names: std::collections::HashSet<String> = out.values().flat_map(|fields| fields.keys().cloned()).collect();
    for (ty, def) in described["types"].as_object().into_iter().flatten() {
        for (name, field) in def["fields"].as_object().into_iter().flatten().filter(|(name, _)| names.contains(*name)) {
            out.entry(ty.clone()).or_default().entry(name.clone()).or_insert_with(|| field.clone());
        }
    }
    out
}

/// `def` with every `type` that names one of the schema's own `definitions` written out in place
/// (its description's members beside the node's own), a few deep: a definition may name itself.
fn written_out(def: &Value, definitions: &Map<String, Value>, depth: usize) -> Value {
    match def {
        Value::Object(node) => {
            let mut out = Map::new();
            if depth < 4
                && let Some(named) = node.get("type").and_then(Value::as_str).and_then(|name| definitions.get(name)).and_then(Value::as_object)
            {
                for (key, inner) in named {
                    if key != "description" {
                        out.insert(key.clone(), written_out(inner, definitions, depth + 1));
                    }
                }
            }
            for (key, inner) in node {
                let local = key == "type" && inner.as_str().is_some_and(|name| definitions.contains_key(name));
                if !local && !out.contains_key(key) {
                    out.insert(key.clone(), if key == "description" { inner.clone() } else { written_out(inner, definitions, depth) });
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| written_out(item, definitions, depth)).collect()),
        other => other.clone(),
    }
}

/// A field that leads to objects (`{kind: ref | list | map, of}` in [`timed_fields`]): the type
/// of the objects it holds.
fn link_of(def: &Value) -> Option<(&str, &str)> {
    Some((def["kind"].as_str()?, def["of"].as_str()?))
}

/// Where a path of a receipt (`sequence.markers.0`, `keys.*.time`) ends: at a value a description
/// describes, or at an object of a type (an item of a list of objects, a map's object).
#[derive(Clone, Debug, PartialEq)]
enum At {
    Value(Value),
    Object(String),
}

/// Where `path` ends from an object of type `ty`, by the kit's `timed` fields: through its fields,
/// the objects a `ref`, `list` or `map` holds, and a value's members, items (an index or `*`) and
/// shared types. `None` where the path leaves what holds times.
fn path_at(timed: &HashMap<String, Map<String, Value>>, ty: &str, path: &str) -> Option<At> {
    let mut at = At::Object(ty.to_owned());
    for part in path.split('.') {
        at = match at {
            At::Object(ty) => At::Value(timed.get(&ty)?.get(part)?.clone()),
            At::Value(def) => match link_of(&def) {
                Some(("ref", of)) => At::Value(timed.get(of)?.get(part)?.clone()),
                Some((_, of)) => At::Object(of.to_owned()),
                None => At::Value(member_def(&def, Some(part))?),
            },
        };
    }
    Some(at)
}

/// The ticks in `value`, at `at`, as seconds: a value by its description; an object (its fields
/// by name) by its type's fields, and the objects a link holds written out in place likewise.
fn at_seconds_out(timed: &HashMap<String, Map<String, Value>>, at: &At, value: &mut Value) {
    match at {
        At::Object(ty) => {
            let (Some(fields), Value::Object(values)) = (timed.get(ty), value) else { return };
            for (name, field) in fields {
                if let Some(value) = values.get_mut(name) {
                    at_seconds_out(timed, &At::Value(field.clone()), value);
                }
            }
        }
        At::Value(def) => match link_of(def) {
            Some((kind, of)) => {
                let object = At::Object(of.to_owned());
                match value {
                    Value::Object(_) if kind == "ref" => at_seconds_out(timed, &object, value),
                    Value::Object(entries) => entries.values_mut().for_each(|value| at_seconds_out(timed, &object, value)),
                    Value::Array(items) => items.iter_mut().for_each(|value| at_seconds_out(timed, &object, value)),
                    _ => {}
                }
            }
            None => def_seconds_out(def, value),
        },
    }
}

/// A footprint names no type. Every type with the first field must agree on the path.
fn path_agreed(timed: &HashMap<String, Map<String, Value>>, types: &[&str], path: &str) -> Option<At> {
    // One time is one time, whatever else its description says (its limits, its display).
    let same = |a: &At, b: &At| match (a, b) {
        (At::Value(a), At::Value(b)) if def_is_time(a) || def_is_time(b) => Clock::of_def(a) == Clock::of_def(b),
        _ => a == b,
    };
    let head = path.split('.').next()?;
    let mut found =
        types.iter().copied().filter(|ty| timed.get(*ty).is_some_and(|fields| fields.contains_key(head))).map(|ty| path_at(timed, ty, path));
    let first = found.next()??;
    found.all(|other| other.is_some_and(|at| same(&at, &first))).then_some(first)
}

/// The description of a value with times in it that a write to `path` of an object writes, `at` answering
/// it for a type. The object is of type `ty`; of one whose type is not known here, it is what every type
/// with the field `head` has there. Where only some types have a time there, it is what they all make of
/// `value`, as they do of one without that time; refused when they make different values of it: a number
/// would be stored as another one.
fn written(
    timed: &HashMap<String, Map<String, Value>>,
    ty: Option<&str>,
    (head, path, target): (&str, &str, &str),
    value: &Value,
    at: impl Fn(&str) -> Option<Value>,
) -> Result<Option<Value>, String> {
    let at = |ty: &str| at(ty).filter(|def| link_of(def).is_none() && def_holds_time(def));
    if let Some(ty) = ty {
        return Ok(at(ty));
    }
    let found: Vec<Option<Value>> = timed.iter().filter(|(_, fields)| fields.contains_key(head)).map(|(ty, _)| at(ty)).collect();
    let Some(first) = found.iter().flatten().next() else { return Ok(None) };
    let same = |other: &Value| if def_is_time(first) || def_is_time(other) { Clock::of_def(first) == Clock::of_def(other) } else { first == other };
    if found.iter().all(|def| def.as_ref().is_some_and(same)) {
        return Ok(Some(first.clone()));
    }
    let made = |def: &Option<Value>| {
        let mut made = value.clone();
        def.as_ref().map_or(Ok(()), |def| def_ticks_in(def, &mut made, "", path)).ok().map(|()| made)
    };
    if let Some(one) = made(&found[0])
        && found.iter().all(|def| made(def).as_ref() == Some(&one))
    {
        return Ok(Some(first.clone()));
    }
    let instead = if path == head { String::new() } else { format!("set the whole `{head}`, or ") };
    Err(format!(
        "`{path}` is a time in objects of some types and not of others, and the type of `{target}` is not known here: {instead}use one of the kit's commands"
    ))
}

/// [`written`] for a `set` of `path`.
fn written_path(
    timed: &HashMap<String, Map<String, Value>>,
    ty: Option<&str>,
    path: &str,
    target: &str,
    value: &Value,
) -> Result<Option<Value>, String> {
    // A map key can contain a slash. Even a plain value at that key ends the search.
    let literal = |ty: &str| matches!(path_at(timed, ty, path), Some(At::Value(_)));
    let split = path.contains('/') && !ty.map_or_else(|| timed.keys().any(|ty| literal(ty)), literal);
    let dotted = split.then(|| path.replace('/', "."));
    let path = dotted.as_deref().unwrap_or(path);
    let head = path.split('.').next().unwrap_or(path);
    written(timed, ty, (head, path, target), value, |ty| match path_at(timed, ty, path) {
        Some(At::Value(def)) => Some(def),
        _ => None,
    })
}

/// Whether a description in the description language is one time.
fn def_is_time(def: &Value) -> bool {
    Clock::of_def(def).is_some()
}

/// Ticks as seconds in a change set's footprint (`footprint[]`): a shift of the items of a
/// list (`{parent, field, shift: {field, by}}`) by the list's item type, and the same edits of
/// many objects (`{ids, edits: [{field, by | after}]}`) by the field where every type agrees.
fn footprint_out(timed: &HashMap<String, Map<String, Value>>, prints: &mut [Value]) {
    let all: Vec<&str> = timed.keys().map(String::as_str).collect();
    for print in prints {
        if let Some(list) = print["field"].as_str().map(str::to_owned)
            && let Some(field) = print["shift"]["field"].as_str().map(str::to_owned)
        {
            // The types of the lists of that name, and the shifted field of their items.
            let items: Vec<&str> = timed
                .values()
                .filter_map(|fields| fields.get(&list).and_then(link_of))
                .filter(|(kind, _)| *kind != "ref")
                .map(|(_, of)| of)
                .collect();
            if let Some(at) = path_agreed(timed, &items, &field)
                && let Some(by) = print["shift"].get_mut("by")
            {
                at_seconds_out(timed, &at, by);
            }
        }
        for edit in print.get_mut("edits").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(at) = edit["field"].as_str().and_then(|field| path_agreed(timed, &all, field)) else { continue };
            for side in ["by", "after"] {
                if let Some(value) = edit.get_mut(side) {
                    at_seconds_out(timed, &at, value);
                }
            }
        }
    }
}

/// Ticks as seconds in every object of `value` the object model names (`{type, fields}`: what
/// `<prefix>_query` reads and a receipt's created and changed objects), by the kit's `timed`
/// fields; a changed field given as `{from, to}` has both converted.
pub fn objects_out(timed: &HashMap<String, Map<String, Value>>, value: &mut Value) {
    if timed.is_empty() {
        return;
    }
    match value {
        Value::Object(members) => {
            let ty = members.get("type").and_then(Value::as_str).map(str::to_owned);
            if let Some(fields) = ty.as_deref().and_then(|ty| timed.get(ty)) {
                // A read's `fields` and a created object's `values`: field names to values.
                for key in ["fields", "values"] {
                    let Some(Value::Object(values)) = members.get_mut(key) else { continue };
                    for (name, field) in fields {
                        let Some(value) = values.get_mut(name) else { continue };
                        match value {
                            Value::Object(change) if change.contains_key("from") || change.contains_key("to") => {
                                for side in ["from", "to"] {
                                    if let Some(side) = change.get_mut(side) {
                                        at_seconds_out(timed, &At::Value(field.clone()), side);
                                    }
                                }
                            }
                            _ => at_seconds_out(timed, &At::Value(field.clone()), value),
                        }
                    }
                }
                // A changed object's `edits`: `{field, before, after}`, the field a path into
                // a field (`range.start`) or through the objects it owns (`sequence.duration`,
                // `effects.1.params.opacity.keyframes`); a run of one leaf's edits stated once
                // (`keys.*.time`) shifted `by`.
                let ty = ty.unwrap_or_default();
                for edit in members.get_mut("edits").and_then(Value::as_array_mut).into_iter().flatten() {
                    let Some(at) = edit["field"].as_str().and_then(|path| path_at(timed, &ty, path)) else { continue };
                    for side in ["before", "after"] {
                        if let Some(value) = edit.get_mut(side) {
                            at_seconds_out(timed, &at, value);
                        }
                    }
                    if let Some(by) = edit.get_mut("shift").and_then(|shift| shift.get_mut("by")) {
                        at_seconds_out(timed, &at, by);
                    }
                }
            }
            if let Some(prints) = members.get_mut("footprint").and_then(Value::as_array_mut) {
                footprint_out(timed, prints);
            }
            for (key, inner) in members.iter_mut() {
                if !matches!(key.as_str(), "fields" | "values" | "edits" | "footprint") {
                    objects_out(timed, inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| objects_out(timed, item)),
        _ => {}
    }
}

/// The description of the member at `path` (`start`, `keys.0.time`, `keys.*.time`) inside a
/// field described by `def`, through its `members`, `items` (an index or `*`), map entries,
/// shared types and variants that agree; the field's own for no path.
fn member_def(def: &Value, path: Option<&str>) -> Option<Value> {
    let mut at = def.clone();
    for part in path.into_iter().flat_map(|path| path.split('.')) {
        if let Some(shared) = at.get("type").and_then(Value::as_str).and_then(shared_definition) {
            at = shared;
        }
        at = if let Some(items) = at.get("items").filter(|_| part == "*" || part.parse::<usize>().is_ok()) {
            items.clone()
        } else if let Some(member) = at.get("members").and_then(|members| members.get(part)) {
            member.clone()
        } else {
            described_member(&at, part).or_else(|| agreed_member(&at, part))?
        };
    }
    Some(at)
}

/// Seconds as ticks in a `<prefix>_batch`'s operations (`ops`, at `pointer`): a `create`'s
/// `fields` by its type, a `set`'s `value` by its `field`, a path into a field or a held object
/// included, and a `map.set`'s `value` by its `field` and `key`. The type of the object says which field
/// it is. For an object the batch does not make, a write is refused where types make different values of it.
pub fn ops_in(timed: &HashMap<String, Map<String, Value>>, ops: &mut Value, pointer: &str) -> Result<(), String> {
    if timed.is_empty() {
        return Ok(());
    }
    // The type of each object that an earlier operation makes, by the id and the name it is given.
    let mut made: HashMap<String, String> = HashMap::new();
    // A whole number names the object whose id has its digits, and `root` is the document's own, also
    // when an object made here is called that.
    let target_of = |op: &Value| match &op["target"] {
        Value::Number(number) => number.to_string(),
        target => target.as_str().unwrap_or_default().to_owned(),
    };
    fn type_of<'a>(made: &'a HashMap<String, String>, target: &str) -> Option<&'a str> {
        made.get(target).filter(|_| target != "root").map(String::as_str)
    }
    for (index, op) in ops.as_array_mut().into_iter().flatten().enumerate() {
        let at = format!("{pointer}/{index}");
        match op["op"].as_str() {
            Some("create") => {
                for name in ["ref", "id"].iter().filter_map(|key| op[*key].as_str()) {
                    made.insert(name.to_owned(), op["type"].as_str().unwrap_or_default().to_owned());
                }
                let Some(fields) = op["type"].as_str().and_then(|ty| timed.get(ty)).cloned() else { continue };
                if let Some(values) = op.get_mut("fields").and_then(Value::as_object_mut) {
                    for (name, field) in &fields {
                        if let Some(value) = values.get_mut(name) {
                            def_ticks_in(field, value, &format!("{at}/fields/{}", token(name)), name)?;
                        }
                    }
                }
            }
            Some("set") => {
                let Some(name) = op["field"].as_str().map(str::to_owned) else { continue };
                let target = target_of(op);
                let ty = type_of(&made, &target);
                if let Some(field) = written_path(timed, ty, &name, &target, &op["value"])?
                    && let Some(value) = op.get_mut("value")
                {
                    def_ticks_in(&field, value, &format!("{at}/value"), &name)?;
                }
            }
            Some("map.set") => {
                let (Some(name), Some(key)) = (op["field"].as_str(), op["key"].as_str()) else { continue };
                let (target, path) = (target_of(op), format!("{name}.{key}"));
                let ty = type_of(&made, &target);
                let entry = written(timed, ty, (name, &path, &target), &op["value"], |ty| described_member(timed.get(ty)?.get(name)?, key))?;
                let name = path;
                if let Some(entry) = entry
                    && let Some(value) = op.get_mut("value")
                {
                    def_ticks_in(&entry, value, &format!("{at}/value"), &name)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Every conflict's place (`conflicts[].place`) with the times of its windows
/// (`within[].time.from`/`to`, ticks from the kit, a whole number or its digits) as seconds: for a
/// kit whose object model keeps times in ticks.
pub fn places_out(value: &mut Value) {
    for conflict in value.get_mut("conflicts").and_then(Value::as_array_mut).into_iter().flatten() {
        for window in conflict.pointer_mut("/place/within").and_then(Value::as_array_mut).into_iter().flatten() {
            for side in ["from", "to"] {
                let Some(time) = window.get_mut("time").and_then(|time| time.get_mut(side)) else { continue };
                let ticks = time.as_i64().or_else(|| time.as_str().and_then(|text| text.parse::<i64>().ok()));
                if let Some(ticks) = ticks {
                    *time = seconds_of(&Value::from(ticks));
                }
            }
        }
    }
}

/// A diagnostic's `target.time` (ticks, from the kit) as seconds, in every diagnostic of `value`.
/// A diagnostic's `fix` (`{command, params}`) has its params' times in seconds too, by the
/// command's parameter schema in `commands` (each command's params and output schemas).
pub fn diagnostics_out(value: &mut Value, commands: &HashMap<String, (Value, Option<Value>)>) {
    match value {
        Value::Object(members) => {
            let diagnostic = members.contains_key("code") && members.contains_key("severity");
            if diagnostic && let Some(time) = members.get_mut("target").and_then(|target| target.get_mut("time")) {
                *time = seconds_of(time);
            }
            if diagnostic
                && let Some(fix) = members.get_mut("fix")
                && let Some((schema, _)) = fix["command"].as_str().and_then(|command| commands.get(command))
                && let Some(params) = fix.get_mut("params")
            {
                seconds_out(schema, params);
            }
            for (key, inner) in members.iter_mut() {
                if key != "target" && key != "fix" {
                    diagnostics_out(inner, commands);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| diagnostics_out(item, commands)),
        _ => {}
    }
}

/// The exact texts of one request and its answer: the agent's numbers by their pointer in the
/// call's arguments, and the seconds the answer writes by the float that carries them.
#[derive(Default)]
pub struct Exact {
    input: HashMap<String, String>,
    output: Mutex<HashMap<u64, Option<String>>>,
}

tokio::task_local! {
    static EXACT: Arc<Exact>;
}

/// Runs `call` with the exact numbers of its request (`literals` of its arguments); what it
/// answers is written with [`to_string`] in the same scope.
pub async fn scope<F: std::future::Future>(input: HashMap<String, String>, call: F) -> F::Output {
    EXACT.scope(Arc::new(Exact { input, output: Mutex::default() }), call).await
}

/// Notes that the float `seconds` carries the time `tick`, whose exact text the answer writes.
fn record(seconds: &Value, tick: Tick) {
    let Some(float) = seconds.as_f64() else { return };
    let text = tick.seconds_text();
    if Tick::from_seconds_text(&seconds.to_string()).is_ok_and(|back| back == tick) {
        return;
    }
    let _ = EXACT.try_with(|exact| {
        if let Ok(mut output) = exact.output.lock() {
            // Two times one float carries are two texts: neither is written exactly.
            let slot = output.entry(float.to_bits()).or_insert_with(|| Some(text.clone()));
            if slot.as_deref() != Some(text.as_str()) {
                *slot = None;
            }
        }
    });
}

/// `value` as JSON text, each time of the answer in the scope written as its exact seconds.
pub fn to_string(value: &Value) -> String {
    let texts: HashMap<u64, String> = EXACT
        .try_with(|exact| {
            exact.output.lock().map(|output| output.iter().filter_map(|(bits, text)| Some((*bits, text.clone()?))).collect()).unwrap_or_default()
        })
        .unwrap_or_default();
    if texts.is_empty() {
        return value.to_string();
    }
    let mut out = String::new();
    write(value, &texts, &mut out);
    out
}

fn write(value: &Value, texts: &HashMap<u64, String>, out: &mut String) {
    match value {
        Value::Number(number) => match number.as_f64().filter(|_| number.is_f64()).and_then(|float| texts.get(&float.to_bits())) {
            Some(text) => out.push_str(text),
            None => out.push_str(&number.to_string()),
        },
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, texts, out);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (key, item)) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write(item, texts, out);
            }
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The text of every number with a fraction or an exponent in the JSON `text`, by its JSON
/// Pointer, for the part of it at `under` (`/params/arguments`), relative to that part. Malformed
/// text answers nothing.
pub fn literals(text: &str, under: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut scanner = Scanner { bytes: text.as_bytes(), at: 0 };
    let mut path: Vec<String> = Vec::new();
    let _ = scanner.value(&mut path, &mut |pointer, number| {
        if let Some(rest) = pointer.strip_prefix(under)
            && (rest.is_empty() || rest.starts_with('/'))
            && number.contains(['.', 'e', 'E'])
        {
            out.insert(rest.to_owned(), number.to_owned());
        }
    });
    out
}

struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn space(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn string(&mut self) -> Option<String> {
        let start = self.at;
        self.at += 1;
        while let Some(byte) = self.bytes.get(self.at) {
            match byte {
                b'\\' => self.at += 2,
                b'"' => {
                    self.at += 1;
                    let raw = std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?;
                    return serde_json::from_str::<String>(raw).ok();
                }
                _ => self.at += 1,
            }
        }
        None
    }

    fn value(&mut self, path: &mut Vec<String>, found: &mut dyn FnMut(&str, &str)) -> Option<()> {
        self.space();
        match *self.bytes.get(self.at)? {
            b'{' => {
                self.at += 1;
                loop {
                    self.space();
                    match *self.bytes.get(self.at)? {
                        b'}' => {
                            self.at += 1;
                            return Some(());
                        }
                        b',' => self.at += 1,
                        b'"' => {
                            let key = self.string()?;
                            self.space();
                            (*self.bytes.get(self.at)? == b':').then_some(())?;
                            self.at += 1;
                            path.push(token(&key));
                            self.value(path, found)?;
                            path.pop();
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.at += 1;
                let mut index = 0usize;
                loop {
                    self.space();
                    match *self.bytes.get(self.at)? {
                        b']' => {
                            self.at += 1;
                            return Some(());
                        }
                        b',' => self.at += 1,
                        _ => {
                            path.push(index.to_string());
                            self.value(path, found)?;
                            path.pop();
                            index += 1;
                        }
                    }
                }
            }
            b'"' => self.string().map(drop),
            _ => {
                let start = self.at;
                while self.bytes.get(self.at).is_some_and(|byte| !matches!(byte, b',' | b'}' | b']') && !byte.is_ascii_whitespace()) {
                    self.at += 1;
                }
                let token = std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?;
                if token.starts_with(|c: char| c == '-' || c.is_ascii_digit()) {
                    let pointer: String = path.iter().map(|segment| format!("/{segment}")).collect();
                    found(&pointer, token);
                }
                Some(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    const TICKS: i64 = kition_kdm::tick::TICKS_PER_SECOND;

    #[test]
    fn a_marked_time_is_read_from_seconds_and_any_other_form_is_refused() {
        let schema = json!({ "type": "object", "properties": {
            "time": { "type": "number", "unit": "tick" },
            "span": { "x-khp-type": "kdm.TimeRange" },
            "keys": { "x-khp-type": "kdm.Keys" },
            "times": { "type": "array", "items": { "x-khp-type": "kdm.Tick" } },
            "name": { "type": "string" }
        } });
        let mut params = json!({ "time": 1.5, "span": { "start": 2, "duration": 0.5 }, "keys": [{ "time": 0, "value": 3 }, { "time": 1, "value": 4, "easing": "hold" }], "times": [0.25], "name": "1" });
        ticks_in(&schema, &mut params, "", "params").unwrap();
        assert_eq!(
            params,
            json!({ "time": 381_024_000_000_i64, "span": { "start": 2 * TICKS, "duration": TICKS / 2 }, "keys": [{ "time": 0, "value": 3 }, { "time": TICKS, "value": 4, "easing": "hold" }], "times": [TICKS / 4], "name": "1" })
        );
        for refused in [json!({ "time": { "seconds": 1 } }), json!({ "time": "1.5" }), json!({ "time": 40000 })] {
            let mut given = refused.clone();
            let why = ticks_in(&schema, &mut given, "", "params").unwrap_err();
            assert!(why.contains("`params.time` is a time"), "{refused}: {why}");
        }
        assert!(holds_time(&schema) && !holds_time(&json!({ "type": "object", "properties": { "name": { "type": "string" } } })));
        let mut shown = json!({ "type": "object", "properties": { "time": { "type": "integer", "unit": "tick", "minimum": -9_007_199_254_740_992_i64, "description": "Where." } } });
        as_seconds(&mut shown);
        assert_eq!(
            shown["properties"]["time"],
            json!({ "type": "number", "unit": "s", "description": "Where. In seconds, on the composition's or sequence's time (a JSON number, `1.5`)." })
        );
    }

    /// The `unit` of a list is that of its numbers, as `"unit": "px"` of a size `[width, height]` is:
    /// Motion declares the beats and cuts of a sound so, and an agent read them in ticks.
    #[test]
    fn the_unit_of_a_list_is_that_of_its_numbers() {
        let schema = json!({ "type": "object", "properties": {
            "beats": { "type": "array", "unit": "tick", "items": { "type": "number" } },
            "ranges": { "type": "array", "unit": "tick", "items": { "type": "array", "items": { "type": "integer" } } },
            "size": { "type": "array", "unit": "px", "items": { "type": "integer" } }
        } });
        assert!(holds_time(&schema) && !holds_time(&schema["properties"]["size"]));
        let seconds = json!({ "beats": [0.5, 1], "ranges": [[0, 2]], "size": [640, 360] });
        let mut value = seconds.clone();
        ticks_in(&schema, &mut value, "", "params").unwrap();
        assert_eq!(value, json!({ "beats": [TICKS / 2, TICKS], "ranges": [[0, 2 * TICKS]], "size": [640, 360] }));
        assert!(ticks_in(&schema, &mut json!({ "beats": ["1"] }), "", "params").unwrap_err().contains("`params.beats[0]` is a time"));
        seconds_out(&schema, &mut value);
        assert_eq!(value, seconds);
        let mut shown = schema;
        as_seconds(&mut shown);
        assert_eq!(
            (&shown["properties"]["beats"]["type"], &shown["properties"]["beats"]["items"]["unit"], &shown["properties"]["beats"]["unit"]),
            (&json!("array"), &json!("s"), &Value::Null)
        );
        assert_eq!(shown["properties"]["ranges"]["items"]["items"]["unit"], "s");
    }

    #[test]
    fn answers_objects_and_diagnostics_read_seconds() {
        let output = json!({ "type": "object", "properties": { "at": { "x-khp-type": "kdm.Tick" }, "span": { "x-khp-type": "kdm.TimeRange" } } });
        let mut answer = json!({ "at": 3 * TICKS, "span": { "start": TICKS, "duration": TICKS / 2 } });
        seconds_out(&output, &mut answer);
        assert_eq!(answer, json!({ "at": 3, "span": { "start": 1, "duration": 0.5 } }));

        let described =
            json!({ "types": { "Layer": { "fields": { "startTime": { "kind": "integer", "unit": "tick" }, "name": { "kind": "string" } } } } });
        let timed = timed_fields(&described);
        let mut read = json!({ "objects": [{ "id": "layer:1", "type": "Layer", "fields": { "startTime": TICKS * 2, "name": "A" } }], "changes": { "changed": [{ "id": "layer:1", "type": "Layer", "fields": { "startTime": { "from": 0, "to": TICKS } } }] } });
        objects_out(&timed, &mut read);
        assert_eq!(read["objects"][0]["fields"], json!({ "startTime": 2, "name": "A" }));
        assert_eq!(read["changes"]["changed"][0]["fields"]["startTime"], json!({ "from": 0, "to": 1 }));
        let mut ops = json!([{ "op": "create", "type": "Layer", "fields": { "startTime": 1.5 } }, { "op": "set", "target": "layer:1", "field": "startTime", "value": 2 }]);
        ops_in(&timed, &mut ops, "/ops").unwrap();
        assert_eq!((ops[0]["fields"]["startTime"].clone(), ops[1]["value"].clone()), (json!(381_024_000_000_i64), json!(2 * TICKS)));

        let mut checked = json!({ "diagnostics": [{ "code": "motion.gap", "severity": "warning", "message": "A gap.", "target": { "objectId": "layer:1", "time": TICKS / 4 } }] });
        diagnostics_out(&mut checked, &HashMap::new());
        assert_eq!(checked["diagnostics"][0]["target"]["time"], json!(0.25));
    }

    #[test]
    fn a_plain_map_key_with_a_slash_keeps_its_value() {
        let timed = timed_fields(&json!({ "types": {
            "Clip": { "fields": { "cues": { "kind": "map", "entries": {
                "intro/outro": { "kind": "number" },
                "intro": { "members": { "outro": { "unit": "tick" }, "end": { "unit": "tick" } } }
            } } } }
        } }));
        let mut ops = json!([
            { "op": "create", "type": "Clip", "ref": "$clip" },
            { "op": "set", "target": "$clip", "field": "cues.intro/outro", "value": 2 },
            { "op": "set", "target": "clip:1", "field": "cues.intro/outro", "value": 2 },
            { "op": "set", "target": "clip:1", "field": "cues.intro.outro", "value": 2 },
            { "op": "set", "target": "$clip", "field": "cues.intro/end", "value": 2 }
        ]);
        ops_in(&timed, &mut ops, "/ops").unwrap();
        assert_eq!(ops[1]["value"], 2);
        assert_eq!(ops[2]["value"], 2);
        assert_eq!(ops[3]["value"], 2 * TICKS);
        assert_eq!(ops[4]["value"], 2 * TICKS);
    }

    /// regressions/issue-seconds-in-a-path: these were written as given, seconds as ticks.
    #[test]
    fn a_path_and_a_map_entry_are_written_in_seconds() {
        let described = json!({ "types": {
            "Clip": { "fields": {
                "range": { "kind": "json", "type": "kdm.TimeRange" },
                "cues": { "kind": "map", "entries": { "*": { "kind": "integer", "unit": "tick" } } },
                "scale": { "kind": "json", "members": { "x": { "kind": "number" } } }
            } },
            "Sequence": { "fields": { "clips": { "kind": "list", "of": "Clip" } } }
        } });
        let timed = timed_fields(&described);
        let mut ops = json!([
            { "op": "set", "target": "clip:1", "field": "range.duration", "value": 2 },
            { "op": "set", "target": "sequence:1", "field": "clips/0/range/start", "value": 0.5 },
            { "op": "map.set", "target": "clip:1", "field": "cues", "key": "in.out", "value": 1.5 },
            { "op": "set", "target": "clip:1", "field": "scale.x", "value": 2 },
            { "op": "set", "target": "clip:1", "field": "cues.end", "value": 3 }
        ]);
        ops_in(&timed, &mut ops, "/ops").unwrap();
        let values: Vec<&Value> = ops.as_array().unwrap().iter().map(|op| &op["value"]).collect();
        assert_eq!(values, [&json!(2 * TICKS), &json!(TICKS / 2), &json!(TICKS / 2 * 3), &json!(2), &json!(3 * TICKS)]);
    }

    #[test]
    fn a_whole_field_is_written_by_the_type_of_its_object() {
        let timed = timed_fields(&json!({ "types": {
            "Clip": { "fields": { "start": { "unit": "tick" }, "range": { "type": "kdm.TimeRange" } } },
            "Word": { "fields": { "start": { "kind": "number" }, "range": { "kind": "json" } } }
        } }));
        for (field, plain, stored) in [("start", json!(2), json!(2 * TICKS)), ("range", json!({ "start": 2 }), json!({ "start": 2 * TICKS }))] {
            let mut unknown = json!([{ "op": "set", "target": "one", "field": field, "value": plain }]);
            let why = ops_in(&timed, &mut unknown, "/ops").unwrap_err();
            assert_eq!(
                why,
                format!(
                    "`{field}` is a time in objects of some types and not of others, and the type of `one` is not known here: use one of the kit's commands"
                )
            );
            assert_eq!(unknown[0]["value"], plain);
            let mut known = json!([
                { "op": "create", "type": "Clip", "ref": "$clip" },
                { "op": "create", "type": "Word", "id": "word:1" },
                { "op": "set", "target": "$clip", "field": field, "value": plain },
                { "op": "set", "target": "word:1", "field": field, "value": plain }
            ]);
            ops_in(&timed, &mut known, "/ops").unwrap();
            assert_eq!(known[2]["value"], stored);
            assert_eq!(known[3]["value"], plain);
            // A number stands for its digits; `root` is no object made here, whatever that is called.
            let written = |id: &str, target: Value| {
                let mut ops = json!([
                    { "op": "create", "type": "Clip", "id": id },
                    { "op": "set", "target": target, "field": field, "value": plain }
                ]);
                ops_in(&timed, &mut ops, "/ops").map(|()| ops[1]["value"].clone())
            };
            assert_eq!(written("123", json!(123)).as_ref(), Ok(&stored));
            assert_eq!(written("123", json!("123")).as_ref(), Ok(&stored));
            assert!(written("root", json!("root")).unwrap_err().contains("`root` is not known here"));
        }
    }

    /// A table's properties were refused because the field of that name holds a time in another type.
    #[test]
    fn a_whole_field_without_the_time_is_written_whatever_the_type() {
        let timed = timed_fields(&json!({ "types": {
            "Picture": { "fields": { "props": { "kind": "json", "members": { "delay": { "unit": "tick" }, "width": { "kind": "number" } } } } },
            "Table": { "fields": { "props": { "kind": "json", "members": { "width": { "kind": "number" } } } } },
            "Row": { "fields": { "props": { "kind": "json" } } }
        } }));
        let set = |value: Value| {
            let mut ops = json!([{ "op": "set", "target": "one", "field": "props", "value": value }]);
            ops_in(&timed, &mut ops, "/ops").map(|()| ops[0]["value"].clone())
        };
        for plain in [json!({ "width": 234, "style": "TableGrid" }), json!({}), json!(null)] {
            assert_eq!(set(plain.clone()).as_ref(), Ok(&plain));
        }
        assert!(set(json!({ "width": 234, "delay": 2 })).unwrap_err().contains("the type of `one` is not known here"));
        let entry = |key: &str, value: Value| {
            let mut ops = json!([{ "op": "map.set", "target": "one", "field": "props", "key": key, "value": value }]);
            ops_in(&timed, &mut ops, "/ops").map(|()| ops[0]["value"].clone())
        };
        assert_eq!(entry("width", json!(3)), Ok(json!(3)));
        assert!(entry("delay", json!(3)).is_err());
    }

    /// A number that is no time in one type stayed one, or was taken for the time that another type has there.
    #[test]
    fn a_path_is_written_by_the_type_of_its_object() {
        let tick = json!({ "kind": "integer", "unit": "tick" });
        let timed = timed_fields(&json!({ "types": {
            "Clip": { "fields": { "range": { "kind": "json", "type": "kdm.TimeRange" }, "cues": { "kind": "map", "entries": { "*": tick } }, "marks": { "kind": "map", "entries": { "*": tick } } } },
            "Word": { "fields": { "range": { "kind": "json" }, "cues": { "kind": "map", "entries": { "*": { "kind": "number" } } } } }
        } }));
        let run = |target: Value| {
            let mut ops = json!([
                { "op": "create", "type": "Clip", "ref": "$clip" },
                { "op": "create", "type": "Word", "id": "word:9" },
                { "op": "set", "target": target, "field": "range.duration", "value": 2 },
                { "op": "map.set", "target": target, "field": "cues", "key": "0", "value": 2 },
                { "op": "set", "target": target, "field": "marks.0", "value": 2 },
                { "op": "set", "target": target, "field": "marks.intro/outro", "value": 2 }
            ]);
            ops_in(&timed, &mut ops, "/ops").map(|()| ops.as_array().unwrap()[2..].iter().map(|op| op["value"].clone()).collect::<Vec<_>>())
        };
        assert_eq!(run(json!("$clip")).unwrap(), vec![json!(2 * TICKS); 4]);
        assert_eq!(run(json!("word:9")).unwrap()[..2], [json!(2), json!(2)]);
        let why = run(json!("clip:1")).unwrap_err();
        assert!(why.contains("`range.duration`") && why.contains("`clip:1`"), "{why}");
        let mut alike = json!([{ "op": "set", "target": "clip:1", "field": "marks.0", "value": 2 }]);
        ops_in(&timed, &mut alike, "/ops").unwrap();
        assert_eq!(alike[0]["value"], json!(2 * TICKS), "every type with that field has a time there");
    }

    /// regressions (kition-film, second pass): a receipt names a change's fields as a list and
    /// tells its values in `edits` and a created object's `values`; open members, a map's entries,
    /// a diagnostic's `fix` and a conflict's place in time were all left in ticks.
    #[test]
    fn receipts_open_members_fixes_and_places_read_seconds() {
        let described = json!({ "types": { "Clip": { "fields": {
            "start": { "kind": "integer", "unit": "tick" },
            "range": { "kind": "json", "type": "kdm.TimeRange" },
            "cues": { "kind": "map", "entries": { "*": { "kind": "integer", "unit": "tick" } } },
            "name": { "kind": "string" }
        } } } });
        let timed = timed_fields(&described);
        let mut receipt = json!({
            "created": [{ "id": "clip:2", "type": "Clip", "fields": ["start", "name"], "values": { "start": TICKS, "name": "B" } }],
            "changed": [{ "id": "clip:1", "type": "Clip", "fields": ["start", "range.duration", "cues"], "edits": [
                { "field": "start", "before": 0, "after": 2 * TICKS },
                { "field": "range.duration", "before": TICKS, "after": TICKS / 2 },
                { "field": "cues", "before": { "a": TICKS }, "after": { "a": TICKS, "b": 3 * TICKS } }
            ] }]
        });
        objects_out(&timed, &mut receipt);
        assert_eq!(receipt["created"][0]["values"], json!({ "start": 1, "name": "B" }));
        let edits = &receipt["changed"][0]["edits"];
        assert_eq!(
            (edits[0]["after"].clone(), edits[1]["after"].clone(), edits[2]["after"].clone()),
            (json!(2), json!(0.5), json!({ "a": 1, "b": 3 }))
        );

        let open = json!({ "type": "object", "additionalProperties": { "type": "integer", "unit": "tick" } });
        let mut value = json!({ "in": TICKS, "out": 2 * TICKS });
        seconds_out(&open, &mut value);
        assert_eq!(value, json!({ "in": 1, "out": 2 }));
        let mut written = json!({ "in": 1.5 });
        ticks_in(&open, &mut written, "/params", "params").unwrap();
        assert_eq!(written, json!({ "in": 381_024_000_000_i64 }));

        let commands = HashMap::from([(
            "clip.trim".to_owned(),
            (json!({ "type": "object", "properties": { "duration": { "type": "integer", "unit": "tick" } } }), None),
        )]);
        let mut checked = json!({ "diagnostics": [{ "code": "film.gap", "severity": "warning", "message": "A gap.", "fix": { "command": "clip.trim", "params": { "duration": TICKS / 2 } } }] });
        diagnostics_out(&mut checked, &commands);
        assert_eq!(checked["diagnostics"][0]["fix"]["params"]["duration"], json!(0.5));

        let mut refused = json!({ "conflicts": [{ "reason": "relocated", "place": { "within": [{ "parent": "track:1", "time": { "from": TICKS.to_string(), "to": 2 * TICKS } }] } }] });
        places_out(&mut refused);
        assert_eq!(refused["conflicts"][0]["place"]["within"][0]["time"], json!({ "from": 1, "to": 2 }));
    }

    #[test]
    fn a_footprint_converts_only_times_the_types_agree_on() {
        let timed = timed_fields(&json!({ "types": {
            "Clip": { "fields": { "start": { "unit": "tick" }, "range": { "type": "kdm.TimeRange" }, "end": { "unit": "tick" } } },
            "Word": { "fields": { "start": { "kind": "number" }, "range": { "kind": "json" } } },
            "Track": { "fields": { "items": { "kind": "list", "of": "Clip" }, "clips": { "kind": "list", "of": "Clip" } } },
            "Line": { "fields": { "items": { "kind": "list", "of": "Word" } } }
        } }));
        let mut receipt = json!({
            "footprint": [
                { "ids": ["a", "b"], "edits": [
                    { "field": "start", "by": 2 }, { "field": "start", "after": TICKS },
                    { "field": "range.start", "by": 2 }, { "field": "end", "after": TICKS }
                ] },
                { "field": "items", "shift": { "field": "start", "by": 2 } },
                { "field": "clips", "shift": { "field": "start", "by": TICKS } }
            ],
            "changed": [{ "type": "Clip", "edits": [{ "field": "start", "after": TICKS }] }]
        });
        objects_out(&timed, &mut receipt);
        let prints = &receipt["footprint"];
        assert_eq!(prints[0]["edits"][0]["by"], 2);
        assert_eq!(prints[0]["edits"][1]["after"], TICKS);
        assert_eq!(prints[0]["edits"][2]["by"], 2);
        assert_eq!(prints[0]["edits"][3]["after"], 1);
        assert_eq!(prints[1]["shift"]["by"], 2);
        assert_eq!(prints[2]["shift"]["by"], 1);
        assert_eq!(receipt["changed"][0]["edits"][0]["after"], 1);
    }

    /// A description shaped as kition-film's: an item owns its sequence (`ref`), which lists
    /// markers (objects); a clip lists effects, whose parameters (a `map` of objects) keep
    /// keyframes described by the schema's own definition; a track lists clips.
    fn owned_objects() -> Value {
        json!({
            "types": {
                "Item": { "fields": { "name": { "kind": "string" }, "sequence": { "kind": "ref", "of": "Sequence", "owns": true, "optional": true } } },
                "Sequence": { "fields": {
                    "duration": { "kind": "integer", "unit": "tick", "readOnly": true, "position": true },
                    "markers": { "kind": "list", "of": "Marker" },
                    "tracks": { "kind": "list", "of": "Track" }
                } },
                "Marker": { "fields": { "start": { "kind": "integer", "unit": "tick" }, "name": { "kind": "string" } } },
                "Track": { "fields": { "clips": { "kind": "list", "of": "Clip" }, "name": { "kind": "string" } } },
                "Clip": { "fields": {
                    "start": { "kind": "integer", "unit": "tick" },
                    "duration": { "kind": "integer", "unit": "tick" },
                    "effects": { "kind": "list", "of": "Effect" },
                    "props": { "kind": "json", "type": "ClipProps" },
                    "speed": { "kind": "number" }
                } },
                "Effect": { "fields": { "params": { "kind": "map", "of": "Param", "owns": true, "entries": { "*": { "kind": "string" } } } } },
                "Param": { "fields": { "value": { "kind": "json" }, "keyframes": { "kind": "json", "optional": true, "items": { "type": "Keyframe" } } } },
                "Note": { "fields": { "text": { "kind": "string" } } }
            },
            "definitions": {
                "Keyframe": { "members": { "time": { "type": "kdm.Tick" }, "value": { "kind": "number" } } },
                "ClipProps": { "members": { "name": { "kind": "string" }, "frameHold": { "type": "kdm.Tick", "optional": true } } }
            }
        })
    }

    /// regressions (kition-film, third pass): a receipt's edit of a field reached through an owned
    /// `ref` (`sequence.duration`, a marker of `sequence.markers`), keyframes in an effect's
    /// parameters (the schema's own definition, through a `list` and a `map` of objects), a
    /// footprint's `shift.by` and a run of one leaf's edits stated once were left in ticks.
    #[test]
    fn edits_through_owned_objects_keyframes_and_footprints_read_seconds() {
        let timed = timed_fields(&owned_objects());
        assert!(!timed.contains_key("Note") && !timed["Item"].contains_key("name"), "{timed:?}");
        let mut receipt = json!({
            "changed": [
                { "id": "sequence:7", "type": "Item", "fields": ["sequence.duration", "sequence.markers.0", "name"], "edits": [
                    { "field": "sequence.duration", "before": 0, "after": 4 * TICKS },
                    { "field": "sequence.markers.0", "before": null, "after": { "start": 2 * TICKS, "name": "Beat" } },
                    { "field": "sequence.markers.1.start", "before": TICKS, "after": TICKS / 2 },
                    { "field": "name", "before": "A", "after": "B" }
                ] },
                { "id": "clip:9", "type": "Clip", "fields": ["effects.1.params.opacity.keyframes", "props", "speed"], "edits": [
                    { "field": "effects.1.params.opacity.keyframes", "before": null, "after": [{ "time": 0, "value": 0 }, { "time": TICKS, "value": 1 }] },
                    { "field": "effects.1.params.opacity.keyframes.1.time", "before": TICKS, "after": 3 * TICKS },
                    { "field": "props", "before": { "name": "A" }, "after": { "name": "A", "frameHold": TICKS / 4 } },
                    { "field": "speed", "before": 1, "after": 2 },
                    { "field": "effects.1.params.opacity.keyframes.*.time", "count": 8, "shift": { "by": TICKS / 2 } }
                ] }
            ],
            "created": [{ "id": "clip:12", "type": "Clip", "values": { "start": TICKS, "props": { "frameHold": TICKS }, "effects": ["e1"] } }],
            "footprint": [
                { "parent": "track:1", "field": "clips", "from": 1, "count": 4, "shift": { "field": "start", "by": TICKS } },
                { "ids": ["clip:1", "clip:2", "clip:3"], "edits": [{ "field": "duration", "by": -TICKS / 2 }, { "field": "start", "after": 2 * TICKS }] },
                { "parent": "track:1", "field": "clips", "from": 1, "count": 4, "shift": { "index": 1 } }
            ]
        });
        objects_out(&timed, &mut receipt);
        let sequence = &receipt["changed"][0]["edits"];
        assert_eq!(
            (sequence[0]["after"].clone(), sequence[1]["after"].clone(), sequence[2]["after"].clone(), sequence[3]["after"].clone()),
            (json!(4), json!({ "start": 2, "name": "Beat" }), json!(0.5), json!("B")),
            "{receipt}"
        );
        let clip = &receipt["changed"][1]["edits"];
        assert_eq!(clip[0]["after"], json!([{ "time": 0, "value": 0 }, { "time": 1, "value": 1 }]), "{receipt}");
        assert_eq!((clip[1]["before"].clone(), clip[1]["after"].clone()), (json!(1), json!(3)), "{receipt}");
        assert_eq!(clip[2]["after"], json!({ "name": "A", "frameHold": 0.25 }), "{receipt}");
        assert_eq!(clip[3]["after"], json!(2), "a number that is no time stays: {receipt}");
        assert_eq!(clip[4]["shift"]["by"], json!(0.5), "{receipt}");
        assert_eq!(receipt["created"][0]["values"], json!({ "start": 1, "props": { "frameHold": 1 }, "effects": ["e1"] }), "{receipt}");
        let prints = &receipt["footprint"];
        assert_eq!(prints[0]["shift"], json!({ "field": "start", "by": 1 }), "{receipt}");
        assert_eq!(prints[1]["edits"], json!([{ "field": "duration", "by": -0.5 }, { "field": "start", "after": 2 }]), "{receipt}");
        assert_eq!(prints[2]["shift"], json!({ "index": 1 }), "an index shift is no time: {receipt}");

        // A batch's `set` of a field that leads to objects is no time.
        let mut ops = json!([{ "op": "set", "target": "clip:9", "field": "effects", "value": ["e1"] }]);
        ops_in(&timed, &mut ops, "/ops").unwrap();
        assert_eq!(ops[0]["value"], json!(["e1"]));
    }

    /// Past 2^50 ticks a float no longer holds every tick: the server reads the agent's decimal as
    /// text and writes the answer's seconds as text, so a time read and written back is the tick.
    #[tokio::test]
    async fn a_time_past_seventy_four_minutes_reads_and_writes_exactly() {
        let tick = Tick::new((1_i64 << 53) - 12_345).unwrap();
        let text = tick.seconds_text();
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"motion_run","arguments":{{"steps":[{{"command":"layer.move","params":{{"time":{text}}}}}]}}}}}}"#
        );
        let input = literals(&line, "/params/arguments");
        assert_eq!(input.get("/steps/0/params/time"), Some(&text));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        let schema = json!({ "type": "object", "properties": { "time": { "unit": "tick" } } });
        let printed = scope(input, async {
            let mut params = parsed["params"]["arguments"]["steps"][0]["params"].clone();
            ticks_in(&schema, &mut params, "/steps/0/params", "params").unwrap();
            assert_eq!(params["time"], json!(tick.ticks()), "read exactly from the text");
            let mut answer = json!({ "time": tick.ticks() });
            seconds_out(&schema, &mut answer);
            to_string(&answer)
        })
        .await;
        assert_eq!(Tick::from_seconds_text(&literals(&printed, "")["/time"]), Ok(tick), "{printed}");
        // Without the server's texts, the float of the shortest decimal loses ticks past 2^50.
        let lost = (0..64).map(|step| Tick::new((1_i64 << 53) - 1 - step * 7).unwrap()).filter(|tick| {
            let float: Value = serde_json::from_str(&tick.seconds_text()).unwrap();
            Tick::from_seconds_text(&float.to_string()) != Ok(*tick)
        });
        assert!(lost.count() > 0);
    }

    /// regressions (kition-motion, Time Remap): a time in a value of several kinds (`variants`) went
    /// to the agent in ticks, and one it wrote was taken for ticks. The kind is told by the `tag`
    /// member, or by the member that names it.
    #[test]
    fn a_time_among_the_kinds_of_a_value_reads_and_writes_seconds() {
        let timed = timed_fields(&json!({
            "types": { "Node": { "fields": {
                "keys": { "kind": "json", "items": { "type": "Key" } },
                "span": { "kind": "json", "type": "Span" },
                "data": { "kind": "json", "type": "Data" }
            } } },
            "definitions": {
                "Key": { "members": { "time": { "type": "kdm.Tick" }, "value": { "type": "PropValue" } } },
                "PropValue": { "tag": "kind", "variants": {
                    "scalar": { "members": { "value": { "kind": "number" } } },
                    "time": { "members": { "value": { "type": "kdm.Tick" } } }
                } },
                "Span": { "tag": "kind", "variants": { "workArea": {}, "custom": { "members": { "start": { "type": "kdm.Tick" }, "end": { "type": "kdm.Tick" } } } } },
                "Data": { "members": { "common": { "kind": "string" } }, "variants": {
                    "range": { "members": { "range": { "type": "kdm.TimeRange" } } },
                    "*": { "members": { "length": { "type": "kdm.Tick" } } }
                } }
            }
        }));
        let agent = json!({
            "keys": [{ "time": 0, "value": { "kind": "time", "value": 1.5 } }, { "time": 2, "value": { "kind": "scalar", "value": 1.5 } }],
            "span": { "kind": "custom", "start": 1, "end": 2 },
            "data": { "common": "A", "range": { "start": 1, "duration": 0.5 } }
        });
        let stored = json!({
            "keys": [{ "time": 0, "value": { "kind": "time", "value": TICKS * 3 / 2 } }, { "time": 2 * TICKS, "value": { "kind": "scalar", "value": 1.5 } }],
            "span": { "kind": "custom", "start": TICKS, "end": 2 * TICKS },
            "data": { "common": "A", "range": { "start": TICKS, "duration": TICKS / 2 } }
        });
        let mut read = json!({ "objects": [{ "type": "Node", "fields": stored }] });
        objects_out(&timed, &mut read);
        assert_eq!(read["objects"][0]["fields"], agent);
        let mut ops = json!([{ "op": "create", "type": "Node", "fields": agent }]);
        ops_in(&timed, &mut ops, "/ops").unwrap();
        assert_eq!(ops[0]["fields"], stored);
        let mut plain = json!({ "objects": [{ "type": "Node", "fields": { "span": { "kind": "workArea" }, "data": { "length": TICKS } } }] });
        objects_out(&timed, &mut plain);
        assert_eq!(plain["objects"][0]["fields"], json!({ "span": { "kind": "workArea" }, "data": { "length": 1 } }));

        // A change of one member names a path and not the kind: a time where every kind that has the
        // member says so; a number of an unknown kind is left as it is.
        let mut receipt = json!({ "changed": [{ "id": "node:1", "type": "Node", "fields": [], "edits": [
            { "field": "keys.0", "before": null, "after": { "time": TICKS, "value": { "kind": "time", "value": TICKS } } },
            { "field": "span.start", "before": 0, "after": TICKS },
            { "field": "data.range.duration", "before": 0, "after": TICKS },
            { "field": "keys.0.value.value", "before": 1, "after": 2 }
        ] }] });
        objects_out(&timed, &mut receipt);
        let edits = &receipt["changed"][0]["edits"];
        assert_eq!(edits[0]["after"], json!({ "time": 1, "value": { "kind": "time", "value": 1 } }), "{receipt}");
        assert_eq!((edits[1]["after"].clone(), edits[2]["after"].clone(), edits[3]["after"].clone()), (json!(1), json!(1), json!(2)), "{receipt}");
    }

    /// A position in music is read from quarter notes and written back in them, beside a time in
    /// seconds in the same call; the agent's schema says which is which.
    #[test]
    fn positions_in_music_are_quarter_notes_to_the_agent() {
        let schema = json!({ "type": "object", "properties": {
            "notes": { "type": "array", "items": { "type": "object", "properties": { "start": { "type": "integer", "unit": "beat", "minimum": 0 }, "pitch": { "type": "integer" } } } },
            "length": { "x-khp-type": "kdm.Beat" },
            "duration": { "type": "integer", "unit": "tick" },
            "map": { "x-khp-type": "kdm.MusicMap" }
        } });
        let agent = json!({ "notes": [{ "start": 0.3333, "pitch": 60 }], "length": 4, "duration": 1.5,
            "map": { "tempos": [{ "start": 0, "bpm": 120 }, { "start": 16, "bpm": 90 }], "sections": [{ "name": "A", "start": 0, "duration": 16 }] } });
        let stored = json!({ "notes": [{ "start": 3360, "pitch": 60 }], "length": 40_320, "duration": 381_024_000_000_i64,
            "map": { "tempos": [{ "start": 0, "bpm": 120 }, { "start": 161_280, "bpm": 90 }], "sections": [{ "name": "A", "start": 0, "duration": 161_280 }] } });
        assert!(holds_time(&schema["properties"]["map"]));
        let mut value = agent.clone();
        ticks_in(&schema, &mut value, "", "params").unwrap();
        assert_eq!(value, stored);
        seconds_out(&schema, &mut value);
        assert_eq!(value, agent);
        for refused in [json!({ "length": "1:2:0" }), json!({ "length": { "beats": 1 } }), json!({ "length": 70_000 })] {
            let error = ticks_in(&schema, &mut refused.clone(), "", "params").unwrap_err();
            assert!(error.contains("`params.length` is a position in music"), "{error}");
        }
        let mut shown = schema;
        as_seconds(&mut shown);
        assert_eq!(shown["properties"]["notes"]["items"]["properties"]["start"]["unit"], "quarter");
        assert_eq!(shown["properties"]["length"]["type"], "number");
        assert_eq!(shown["properties"]["duration"]["unit"], "s");
    }

    /// The objects of a kit's model read quarter notes too, and a field that is a time in one type
    /// and a position in music in another is left alone where the type is not said.
    #[test]
    fn objects_holding_beats_read_quarter_notes() {
        let timed = timed_fields(&json!({ "types": {
            "Note": { "fields": { "start": { "kind": "integer", "unit": "beat" }, "pitch": { "kind": "integer" } } },
            "Cue": { "fields": { "start": { "kind": "integer", "unit": "tick" } } }
        } }));
        let mut read = json!({ "objects": [
            { "type": "Note", "fields": { "start": 15_120, "pitch": 60 } },
            { "type": "Cue", "fields": { "start": 381_024_000_000_i64 } }
        ] });
        objects_out(&timed, &mut read);
        assert_eq!(read["objects"][0]["fields"], json!({ "start": 1.5, "pitch": 60 }));
        assert_eq!(read["objects"][1]["fields"], json!({ "start": 1.5 }));
        assert_eq!(path_agreed(&timed, &["Note", "Cue"], "start"), None);
    }
}
