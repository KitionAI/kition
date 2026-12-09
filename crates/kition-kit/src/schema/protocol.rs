// Copied from kition-sdk crates/kition-kit/src/schema/protocol.rs by scripts/sync-kit-host.mjs; change it there, not here.
use crate::KitCommand;
use serde_json::{Map, Value, json};

/// A command's parameters as the JSON Schema the protocol carries: the SDK's DeepSeek Harness
/// `ParameterSchemaSpec` (name to value spec) as an object's properties, or the parameter notes
/// alone when the command has no schema. A property the spec marks `required: true` is listed in
/// `required`: one a kit wrote by hand, or one its notation requires when the kit opts in
/// (`KitCommand::notation_required`, A6a).
fn json_schema(spec: Option<&Value>, notes: Option<&str>) -> Value {
    let mut schema = json!({ "type": "object" });
    if let Some(Value::Object(properties)) = spec {
        let mut required = Vec::new();
        let converted = properties
            .iter()
            .map(|(name, value)| {
                if value.get("required") == Some(&Value::Bool(true)) {
                    required.push(Value::String(name.clone()));
                }
                (name.clone(), value_schema(value))
            })
            .collect();
        schema["properties"] = Value::Object(converted);
        if !required.is_empty() {
            schema["required"] = Value::Array(required);
        }
    }
    if let Some(notes) = notes.filter(|notes| !notes.is_empty()) {
        schema["description"] = Value::String(notes.to_owned());
    }
    schema
}

/// The command’s protocol JSON Schema, saying whether its top level takes keys the schema does not
/// name: a command with a schema refuses them (`run_command`) unless it says its top level is
/// open (`KitCommand::open_params`). Its target parameter (`KitCommand::targets`) is marked
/// `"x-khp-role": "targets"` and the editor state it reads (`KitCommand::reads`) is listed as
/// `"x-khp-reads"`; its place parameters (`KitCommand::places`) are marked `"x-khp-role":
/// "place"` and those naming objects by id (`KitCommand::objects`) `"x-khp-role": "object"`, a
/// position-independent command says `"x-khp-position": "independent"`, and a target
/// parameter with an index spelling (`KitCommand::index`) has `"x-khp-index"` (and `"x-khp-index-order":
/// "reversed"` when it counts from the other end, `KitCommand::index_reversed`), and one that reads
/// a number naming no object as a place (`KitCommand::index_numbers`) `"x-khp-index-numbers":
/// true`; its part parameters (`KitCommand::part_params`) are marked `"x-khp-part": "value"`, and a
/// target parameter whose string ids name their part (`KitCommand::targets_name_part`) has
/// `"x-khp-part": "ids"` (Kit Process Protocol section 6).
pub fn params_schema(command: &KitCommand) -> Value {
    let mut schema = json_schema(command.schema.as_ref(), command.params.as_deref());
    if command.schema.as_ref().is_some_and(Value::is_object) {
        schema["additionalProperties"] = Value::Bool(command.open_params);
    }
    if let Some(property) =
        command.targets.and_then(|name| schema.get_mut("properties").and_then(|properties| properties.get_mut(name))).and_then(Value::as_object_mut)
    {
        property.insert(super::ROLE_KEYWORD.into(), json!("targets"));
        if let Some(prefix) = command.index {
            property.insert(super::INDEX_KEYWORD.into(), json!(prefix));
            if command.index_reversed {
                property.insert(super::INDEX_ORDER_KEYWORD.into(), json!("reversed"));
            }
        }
        if command.index_numbers {
            property.insert(super::INDEX_NUMBERS_KEYWORD.into(), json!(true));
        }
        if command.targets_name_part {
            property.insert(super::PART_KEYWORD.into(), json!("ids"));
        }
    }
    if !command.reads.is_empty() {
        schema[super::READS_KEYWORD] = json!(command.reads.iter().map(|read| read.as_str()).collect::<Vec<_>>());
    }
    for (names, role) in [(command.places, super::PLACE_ROLE), (command.objects, super::OBJECT_ROLE)] {
        for name in names {
            if let Some(property) = nested_property(&mut schema, name) {
                property.insert(super::ROLE_KEYWORD.into(), json!(role));
            }
        }
    }
    for name in command.part_params {
        if let Some(property) = nested_property(&mut schema, name) {
            property.insert(super::PART_KEYWORD.into(), json!("value"));
        }
    }
    for (name, types) in command.object_types {
        if let Some(property) = nested_property(&mut schema, name) {
            property.insert(super::TYPES_KEYWORD.into(), json!(types));
        }
    }
    for (name, field) in command.name_params {
        if let Some(property) = nested_property(&mut schema, name) {
            property.insert(super::NAME_KEYWORD.into(), json!(field));
            property.entry(super::ROLE_KEYWORD).or_insert(json!(super::OBJECT_ROLE));
        }
    }
    if let Some(field) = command.name_field
        && let Some(property) = command
            .targets
            .and_then(|name| schema.get_mut("properties").and_then(|properties| properties.get_mut(name)))
            .and_then(Value::as_object_mut)
    {
        property.insert(super::NAME_KEYWORD.into(), json!(field));
    }
    if command.position_independent {
        schema[super::POSITION_KEYWORD] = json!("independent");
    }
    schema
}

/// The JSON Schema of the parameter `path` names in `schema`: a top-level parameter (`parent`), or a
/// member nested in one (`rules[].target`: the `target` of each item of `rules`; `a.b`: the member
/// `b` of the object `a`).
fn nested_property<'a>(schema: &'a mut Value, path: &str) -> Option<&'a mut Map<String, Value>> {
    let mut at = schema;
    for segment in path.split('.') {
        let (name, items) = match segment.strip_suffix("[]") {
            Some(name) => (name, true),
            None => (segment, false),
        };
        at = at.get_mut("properties")?.get_mut(name)?;
        if items {
            at = at.get_mut("items")?;
        }
    }
    at.as_object_mut()
}

/// A DeepSeek Harness `ValueSchemaSpec` as JSON Schema: the `json` type (any value) has no JSON
/// Schema type, and `required` is a property's flag there but its parent's list here.
pub fn value_schema(spec: &Value) -> Value {
    let Value::Object(map) = spec else { return spec.clone() };
    let mut out = Map::new();
    let mut required = Vec::new();
    for (key, value) in map {
        match key.as_str() {
            "type" if value == "json" => {}
            // A file parameter is a workspace-relative path string in JSON Schema (KHP A29).
            "type" if value == "file" => {
                out.insert(key.clone(), json!("string"));
                let file: Map<String, Value> =
                    ["access", "accept", "kind"].into_iter().filter_map(|name| map.get(name).map(|value| (name.to_owned(), value.clone()))).collect();
                out.insert("x-khp-file".into(), Value::Object(file));
            }
            "access" | "accept" | "kind" if map.get("type") == Some(&json!("file")) => {}
            // The kit's review that a string carries no path (KHP A28) is not JSON Schema.
            "notFile" => {}
            "required" if value.is_boolean() => {}
            "items" => {
                out.insert(key.clone(), value_schema(value));
            }
            "oneOf" => {
                out.insert(key.clone(), Value::Array(value.as_array().map(|all| all.iter().map(value_schema).collect()).unwrap_or_default()));
            }
            "properties" => {
                let properties = value.as_object().map(|all| {
                    all.iter()
                        .map(|(name, inner)| {
                            if inner.get("required") == Some(&Value::Bool(true)) {
                                required.push(Value::String(name.clone()));
                            }
                            (name.clone(), value_schema(inner))
                        })
                        .collect()
                });
                out.insert(key.clone(), Value::Object(properties.unwrap_or_default()));
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    if !required.is_empty() {
        out.insert("required".into(), Value::Array(required));
    }
    Value::Object(out)
}
