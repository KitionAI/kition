// Copied from kition-sdk crates/kition-kits/src/tools/context.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Explicit call context: every `<prefix>_run` step says what it acts on and where, and
//! the kit's editor state (its selection, current part) is set for the call and put back after it,
//! so no call leaves hidden state behind (KHP A46, A54).
//!
//! A step is `{command, params?, on?, at?}`: `on` lists the ids of the objects it acts on, as
//! `<prefix>_inspect` lists them; `at` is `{part?}`, its `part` overriding the run's `target` for
//! that step. A time is the command's own parameter, in seconds: a step's `at.time` is refused
//! ([`refuse_step_time`]), and a step never sets the current time. A command says what it acts on in its parameter schema: the
//! parameter marked `"x-khp-role": "targets"` takes `on` (one id, or a list when it is an
//! array), and `"x-khp-reads"` at the top lists the editor state it reads (`selection`, `part`,
//! `time`; Kit Process Protocol section 6).
//!
//! Before the first step the server saves the kit's editor state (`context.get`, section 7a);
//! before each step that names a part, or a selection for a command that reads it, it
//! sets them (`context.set`); after the last step, and after a failed run is rolled back, it puts
//! the saved state back (`context.restore`). A kit without these requests still has its part
//! addressed through its `slide.go` or `page.go`, which it is then left on.
//!
//! A step may also carry `as: "<name>"`, and a later step of the same run then writes `"$<name>"`
//! wherever it gives an object id: in `on`, or as any value of its `params` (a JSON string that is
//! exactly `$<name>`, at any depth). The server puts in the id the named step answered: its
//! result's `id`, else the single id of its result's `ids`, else the one object it created (its
//! receipt's top-level `created`). A named step that answers several ids or none and creates
//! several objects or none leaves the name unbound: a later step that uses it is refused
//! (`invalid-params`) and the run is rolled back. A name is letters, digits, `_` and `-`, starting
//! with a letter or `_`, and is given once; a `$<name>` that no earlier step defines is
//! `invalid-params` before anything runs ([`step_names`]). Strings that look like references are
//! only read as such in a run where some step has `as`.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};

use super::{ErrorCode, KitToolError};
use crate::manager::{Caller, CommandView, KitManager};

/// The keys a step takes.
const STEP_KEYS: [&str; 5] = ["command", "params", "on", "at", "as"];

/// The kit's editor state as `context.get` answered it before a call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Saved {
    /// The kit has no `context.*` requests (no editor-state hooks).
    Unsupported,
    /// What `context.get` answered; `Null` for a kit that keeps no such state, left alone.
    State(Value),
}

impl Saved {
    /// Whether the kit sets and restores its editor state: it answered state that is not `Null`.
    pub(crate) fn hooks(&self) -> bool {
        matches!(self, Self::State(state) if !state.is_null())
    }
}

/// Saves the editor state of document `document_id` before a call (`context.get`).
pub(crate) async fn save(kits: &KitManager, kit_id: &str, document_id: &str) -> Result<Saved, KitToolError> {
    match kits.context(Caller::Agent, kit_id, document_id, "context.get", Map::new()).await {
        Ok(Some(answer)) => Ok(Saved::State(answer.get("state").cloned().unwrap_or(Value::Null))),
        Ok(None) => Ok(Saved::Unsupported),
        Err(error) => Err(KitToolError::from(error).context("cannot read the kit's editor state (`context.get`): ")),
    }
}

/// Puts the state `saved` back on document `document_id` (`context.restore`); a kit without
/// hooks, or one that answered `Null`, is left alone.
pub(crate) async fn restore(kits: &KitManager, kit_id: &str, document_id: &str, saved: &Saved) -> Result<(), String> {
    let Saved::State(state) = saved else { return Ok(()) };
    if state.is_null() {
        return Ok(());
    }
    let params = Map::from_iter([("state".to_owned(), state.clone())]);
    match kits.context(Caller::Agent, kit_id, document_id, "context.restore", params).await {
        Ok(_) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// [`restore`] after a call that went well: a failure is said in the call's summary, since the
/// call's edits stand.
pub(crate) async fn restore_noted(kits: &KitManager, kit_id: &str, document_id: &str, saved: &Saved) -> Option<String> {
    restore(kits, kit_id, document_id, saved).await.err().map(|reason| {
        tracing::warn!(kit = kit_id, reason = %reason, "editor state not restored");
        format!(" The kit's selection and current part could not be put back ({reason}).")
    })
}

/// What a command says about what it acts on, from its parameter schema.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Acts {
    /// The parameter marked `"x-khp-role": "targets"`, and whether it takes a list of ids.
    pub(crate) targets: Option<(String, bool)>,
    /// The JSON type of the ids the target parameter takes, when it names one: `integer` or
    /// `string` (`on` is handed to the command in that type).
    pub(crate) id_type: Option<&'static str>,
    /// `"x-khp-index"` on the target parameter: the prefix of the spelling by which it also takes
    /// an object by its place in a list, counted from 1 (`"#"`: `"#3"`, the third). Such a value
    /// is a place, not an id.
    pub(crate) index: Option<String>,
    /// `"x-khp-index-order": "reversed"` beside the index spelling: `"#1"` is the last item stored
    ///.
    pub(crate) index_reversed: bool,
    /// `"x-khp-index-numbers": true` on the target parameter: a whole number naming no object is a
    /// place in the list, counted from 1.
    pub(crate) index_numbers: bool,
    /// `"x-khp-reads"`: `selection`, `part`, `time` (set from the call context), `mode`, `active`,
    /// `area`.
    pub(crate) reads: Vec<String>,
    /// The parameters marked `"x-khp-role": "place"`: they name a place (a track, a time), not an
    /// object.
    pub(crate) places: Vec<String>,
    /// `"x-khp-position": "independent"`: what the command does to its target does not depend on
    /// where the target is.
    pub(crate) independent: bool,
    /// The parameters marked `"x-khp-part": "value"`: they name the part the command acts on (a
    /// slide, a page), so a step that gives one does not read the current part.
    pub(crate) parts: Vec<String>,
    /// `"x-khp-part": "ids"` on the target parameter: a string id given there (in it or in a
    /// step's `on`) names the part its object is on, so a step whose targets are all such ids does
    /// not read the current part. A whole number does not name a part.
    pub(crate) targets_name_part: bool,
    /// The parameters the command takes, when its schema takes no others
    /// (`additionalProperties: false`).
    pub(crate) known: Option<Vec<String>>,
    /// The parameters the command requires (the schema's `required`).
    pub(crate) required: Vec<String>,
    /// Each top-level parameter's JSON Schema, for the type a value must have.
    pub(crate) properties: Map<String, Value>,
    /// The id form of each parameter that names objects of types whose tool ids carry a prefix
    /// (`"x-khp-types": ["Layer"]` and the model's `toolId.prefix` `layer:`): `` `layer:…` ``,
    /// or `` `layer:…` or `shape:…` `` ([`with_id_forms`]). Said in a refusal of the parameter's
    /// value and of a step's `on`.
    pub(crate) id_forms: BTreeMap<String, String>,
}

/// Whether `value` has a type `schema` allows: its `type` (a name or a list of them), or one of
/// its `oneOf`/`anyOf` branches; a schema that states no type takes anything.
fn fits_type(schema: &Value, value: &Value) -> bool {
    if let Some(branches) = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array) {
        return branches.iter().any(|branch| fits_type(branch, value));
    }
    let one = |kind: &str| match kind {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|number| number.is_finite() && number.fract() == 0.0),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    };
    match schema.get("type") {
        Some(Value::String(kind)) => one(kind),
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).any(one),
        _ => true,
    }
}

/// Whether `value` holds a step's `"$name"` anywhere.
fn holds_reference(value: &Value) -> bool {
    match value {
        Value::String(_) => reference(value).is_some(),
        Value::Array(items) => items.iter().any(holds_reference),
        Value::Object(members) => members.values().any(holds_reference),
        _ => false,
    }
}

/// The first thing `value` breaks of its parameter's `schema`, where it breaks it
/// (` at /fill/color: …`); `None` when it keeps it, or when the schema cannot be compiled on its
/// own (it refers to definitions elsewhere). A member left out is never an error here: `on` may
/// give it.
/// `value` without the members that are null, at any depth (items of a list stay).
fn without_null_members(value: &Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members.iter().filter(|(_, member)| !member.is_null()).map(|(key, member)| (key.clone(), without_null_members(member))).collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_null_members).collect()),
        other => other.clone(),
    }
}

fn schema_error(schema: &Value, value: &Value) -> Option<String> {
    let validator = jsonschema::validator_for(schema).ok()?;
    let error = validator.iter_errors(value).find(|error| !matches!(error.kind(), jsonschema::error::ValidationErrorKind::Required { .. }))?;
    let at = error.instance_path().to_string();
    let at = if at.is_empty() { String::new() } else { format!(" at {at}") };
    Some(format!("{at}: {error}"))
}

/// The type a schema allows, in words (`a number`, `an integer or a string`), each named once:
/// a `oneOf` of three objects is `an object`.
fn type_words(schema: &Value) -> String {
    if let Some(branches) = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array) {
        let mut words: Vec<String> = Vec::new();
        for word in branches.iter().map(type_words) {
            if !words.contains(&word) {
                words.push(word);
            }
        }
        return words.join(" or ");
    }
    let word = |kind: &str| match kind {
        "integer" | "array" | "object" => format!("an {kind}"),
        other => format!("a {other}"),
    };
    match schema.get("type") {
        Some(Value::String(kind)) => word(kind),
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).map(word).collect::<Vec<_>>().join(" or "),
        _ => "any value".to_owned(),
    }
}

/// The list a target parameter takes: the parameter itself when it is an `array`, else an
/// `array` branch of its `oneOf` (one id or a list).
fn list_branch(property: &Value) -> Option<&Value> {
    if property.get("type").and_then(Value::as_str) == Some("array") {
        return Some(property);
    }
    property.get("oneOf")?.as_array()?.iter().find(|branch| branch.get("type").and_then(Value::as_str) == Some("array"))
}

/// What the value schema `node` declares of the file it names (`x-khp-file`, KHP A29), on it, its
/// items or a `oneOf` branch.
fn file_of(node: &Value) -> Option<&Value> {
    node.get("x-khp-file")
        .or_else(|| node.get("items").and_then(file_of))
        .or_else(|| node.get("oneOf").and_then(Value::as_array).and_then(|branches| branches.iter().find_map(file_of)))
}

impl Acts {
    pub(crate) fn of(params: &Value) -> Self {
        let properties = params.get("properties").and_then(Value::as_object);
        let role = |property: &Value, role: &str| property.get("x-khp-role").and_then(Value::as_str) == Some(role);
        let targets = properties.and_then(|properties| {
            properties.iter().find(|(_, property)| role(property, "targets")).map(|(name, property)| (name.clone(), list_branch(property).is_some()))
        });
        // The id type: the list's items' (one id or a list, `oneOf [integer, string, array]`: the
        // list's), else the parameter's.
        let id_type = targets.as_ref().and_then(|(name, many)| {
            let property = properties?.get(name)?;
            let id = if *many { list_branch(property)?.get("items")? } else { property };
            match id.get("type").and_then(Value::as_str) {
                Some("integer") => Some("integer"),
                Some("string") => Some("string"),
                _ => None,
            }
        });
        let prefix = |property: &Value| property.get("x-khp-index").and_then(Value::as_str).filter(|prefix| !prefix.is_empty()).map(str::to_owned);
        // The target parameter's index spelling; any other parameter may say it too (`parent`,
        // ), and a value in it is a place wherever it is.
        let spelled = targets
            .as_ref()
            .and_then(|(name, _)| properties?.get(name).filter(|property| prefix(property).is_some()))
            .or_else(|| properties.and_then(|properties| properties.values().find(|property| prefix(property).is_some())));
        let index = spelled.and_then(prefix);
        let index_reversed = spelled.is_some_and(|property| property.get("x-khp-index-order").and_then(Value::as_str) == Some("reversed"));
        let index_numbers = targets.as_ref().is_some_and(|(name, _)| {
            properties
                .and_then(|properties| properties.get(name))
                .is_some_and(|property| property.get("x-khp-index-numbers") == Some(&Value::Bool(true)))
        });
        let reads = params
            .get("x-khp-reads")
            .and_then(Value::as_array)
            .map(|reads| reads.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let places = properties
            .map(|properties| properties.iter().filter(|(_, property)| role(property, "place")).map(|(name, _)| name.clone()).collect())
            .unwrap_or_default();
        let independent = params.get("x-khp-position").and_then(Value::as_str) == Some("independent");
        let parts = properties
            .map(|properties| {
                properties
                    .iter()
                    .filter(|(_, property)| property.get("x-khp-part").and_then(Value::as_str) == Some("value"))
                    .map(|(name, _)| name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let targets_name_part = targets.as_ref().is_some_and(|(name, _)| {
            properties
                .and_then(|properties| properties.get(name))
                .is_some_and(|property| property.get("x-khp-part").and_then(Value::as_str) == Some("ids"))
        });
        let known = (params.get("additionalProperties") == Some(&Value::Bool(false)))
            .then(|| properties.map(|properties| properties.keys().cloned().collect()).unwrap_or_default());
        let required = params
            .get("required")
            .and_then(Value::as_array)
            .map(|required| required.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let properties = properties.cloned().unwrap_or_default();
        Self {
            targets,
            id_type,
            index,
            index_reversed,
            index_numbers,
            reads,
            places,
            independent,
            parts,
            targets_name_part,
            known,
            required,
            properties,
            id_forms: BTreeMap::new(),
        }
    }

    /// The id form of the parameter `name`, when it names objects of types with a tool-id prefix
    /// ([`with_id_forms`]).
    pub(crate) fn id_form(&self, name: &str) -> Option<&str> {
        self.id_forms.get(name).map(String::as_str)
    }

    /// The id form the command's target parameter takes, when it is known.
    pub(crate) fn target_form(&self) -> Option<&str> {
        self.targets.as_ref().and_then(|(name, _)| self.id_form(name))
    }

    /// The paths a step gives in the parameters the command's schema marks as files
    /// (`x-khp-file`, KHP A29, on the parameter, its items or a `oneOf` branch): each parameter's
    /// name, the path, and the extensions the parameter accepts (empty: any).
    pub(crate) fn files(&self, params: &Map<String, Value>) -> Vec<(String, String, Vec<String>)> {
        let mut found = Vec::new();
        // A file member of an object parameter (`picture.path`), one level down.
        for (name, schema) in &self.properties {
            let (Some(members), Some(given)) = (schema.get("properties").and_then(Value::as_object), params.get(name).and_then(Value::as_object))
            else {
                continue;
            };
            let inner = Acts { properties: members.clone(), ..Acts::default() };
            found.extend(inner.files(given).into_iter().map(|(member, path, accept)| (format!("{name}.{member}"), path, accept)));
        }
        for (name, schema) in &self.properties {
            let (Some(file), Some(given)) = (file_of(schema), params.get(name)) else { continue };
            let accept: Vec<String> =
                file["accept"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|extension| extension.to_ascii_lowercase()).collect();
            let paths: Vec<&str> = match given {
                Value::String(path) => vec![path.as_str()],
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            found.extend(paths.into_iter().map(|path| (name.clone(), path.to_owned(), accept.clone())));
        }
        found
    }

    /// Writes each path [`Acts::files`] finds in `params` for a file the command reads
    /// (`access: "read"`) as `place` answers it; `None` leaves it as given.
    pub(crate) fn place_files(&self, params: &mut Map<String, Value>, place: &mut dyn FnMut(&str) -> Option<String>) {
        for (name, schema) in &self.properties {
            let Some(given) = params.get_mut(name) else { continue };
            let read = file_of(schema).is_some_and(|file| file["access"] == "read");
            match given {
                Value::Object(members) => {
                    if let Some(declared) = schema.get("properties").and_then(Value::as_object) {
                        Acts { properties: declared.clone(), ..Acts::default() }.place_files(members, place);
                    }
                }
                Value::Array(items) if read => {
                    for item in items {
                        if let Some(placed) = item.as_str().and_then(&mut *place) {
                            *item = Value::String(placed);
                        }
                    }
                }
                Value::String(path) if read => {
                    if let Some(placed) = place(path) {
                        *path = placed;
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn named_values(&self, params: &Value) -> Vec<(String, String, Option<Vec<String>>)> {
        fn walk(schema: &Value, value: &Value, out: &mut Vec<(String, String, Option<Vec<String>>)>) {
            if !fits_type(schema, value) {
                return;
            }
            if let Some(field) = schema["x-khp-name"].as_str().filter(|field| !field.is_empty()) {
                let types = schema["x-khp-types"].as_array().map(|types| types.iter().filter_map(Value::as_str).map(str::to_owned).collect());
                for text in
                    value.as_str().into_iter().chain(value.as_array().into_iter().flatten().filter_map(Value::as_str)).filter(|text| !text.is_empty())
                {
                    out.push((text.to_owned(), field.to_owned(), types.clone()));
                }
            }
            for branch in schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array).into_iter().flatten() {
                walk(branch, value, out);
            }
            if let Some(items) = value.as_array() {
                if let Some(schema) = schema.get("items") {
                    for item in items {
                        walk(schema, item, out);
                    }
                }
            } else if let Some(members) = value.as_object() {
                for (name, member) in members {
                    if let Some(schema) = schema["properties"].get(name) {
                        walk(schema, member, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (name, schema) in &self.properties {
            if let Some(value) = params.get(name) {
                let mut names = Vec::new();
                walk(schema, value, &mut names);
                if self.targets.as_ref().is_some_and(|(target, _)| target == name) {
                    names.retain(|(text, _, _)| self.index_of(&json!(text)).is_none());
                }
                out.extend(names);
            }
        }
        out
    }

    /// The place (counted from 0) a target value names by the command's index spelling
    /// (`"#3"` → 2); `None` for an id, or when the command declares no index spelling.
    pub(crate) fn index_of(&self, value: &Value) -> Option<usize> {
        let prefix = self.index.as_deref()?;
        let digits = value.as_str()?.strip_prefix(prefix)?;
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits.parse::<usize>().ok()?.checked_sub(1)
    }

    /// Whether a whole number in the parameter `name` may be an object's integer tool id
    ///: the parameter says it names objects (`"x-khp-role": "object"`, on it, its
    /// items or a `oneOf` branch) or takes the index spelling (`"x-khp-index"`, which only a
    /// parameter naming objects does). A plain integer (a count, a frame delta, an element index)
    /// names none, whatever object has that number as its id.
    pub(crate) fn names_objects(&self, name: &str) -> bool {
        fn marked(schema: &Value) -> bool {
            schema.get("x-khp-role").and_then(Value::as_str) == Some(OBJECT_ROLE)
                || schema.get("x-khp-index").is_some()
                || schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array).is_some_and(|branches| branches.iter().any(marked))
                || schema.get("items").is_some_and(marked)
        }
        self.properties.get(name).is_some_and(marked)
    }

    pub(crate) fn names_objects_at(&self, name: &str, value: &Value) -> bool {
        // A name declaration at a union's position names the scalar, not the coordinates
        // of its point branch. Lists of references declare their item position (`items`).
        if !self.names_objects(name) {
            return false;
        }
        fn marked(schema: &Value, value: &Value) -> bool {
            if !fits_type(schema, value) {
                return false;
            }
            if (schema["x-khp-role"] == OBJECT_ROLE || schema.get("x-khp-index").is_some())
                && !(schema.get("x-khp-name").is_some() && (value.is_array() || value.is_object()))
            {
                return true;
            }
            schema
                .get("oneOf")
                .or_else(|| schema.get("anyOf"))
                .and_then(Value::as_array)
                .is_some_and(|branches| branches.iter().any(|schema| marked(schema, value)))
                || schema.get("items").is_some_and(|schema| value.as_array().is_some_and(|items| items.iter().any(|value| marked(schema, value))))
        }
        self.properties.get(name).is_some_and(|schema| marked(schema, value))
    }

    /// The types of the objects the parameter `name` names (`"x-khp-types"` on it, its items or a
    /// `oneOf` branch); `None`: any type.
    pub(crate) fn types_of(&self, name: &str) -> Option<Vec<String>> {
        fn types(schema: &Value) -> Option<Vec<String>> {
            if let Some(listed) = schema.get("x-khp-types").and_then(Value::as_array) {
                return Some(listed.iter().filter_map(Value::as_str).map(str::to_owned).collect());
            }
            schema
                .get("oneOf")
                .or_else(|| schema.get("anyOf"))
                .and_then(Value::as_array)
                .and_then(|branches| branches.iter().find_map(types))
                .or_else(|| schema.get("items").and_then(types))
        }
        self.properties.get(name).and_then(types)
    }

    /// Ids held only at schema-declared reference positions, at any depth.
    pub(crate) fn nested_ids(&self, name: &str, value: &Value, out: &mut std::collections::BTreeSet<String>) {
        fn ids(value: &Value, out: &mut std::collections::BTreeSet<String>) {
            match value {
                Value::String(text) if !text.is_empty() && !text.starts_with('$') => {
                    out.insert(text.clone());
                }
                Value::Number(number) if number.is_u64() => {
                    out.insert(number.to_string());
                }
                Value::Array(items) => items.iter().for_each(|item| ids(item, out)),
                _ => {}
            }
        }
        fn walk(schema: &Value, value: &Value, out: &mut std::collections::BTreeSet<String>) {
            if !fits_type(schema, value) {
                return;
            }
            if (schema.get("x-khp-role").and_then(Value::as_str) == Some(OBJECT_ROLE) || schema.get("x-khp-name").is_some())
                && !(schema.get("x-khp-name").is_some() && (value.is_array() || value.is_object()))
            {
                ids(value, out);
                return;
            }
            for branch in schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array).into_iter().flatten() {
                walk(branch, value, out);
            }
            match value {
                Value::Object(members) => {
                    for (key, member) in members {
                        if let Some(schema) = schema.get("properties").and_then(|properties| properties.get(key)) {
                            walk(schema, member, out);
                        }
                    }
                }
                Value::Array(items) => {
                    if let Some(schema) = schema.get("items") {
                        for item in items {
                            walk(schema, item, out);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(schema) = self.properties.get(name) {
            walk(schema, value, out);
        }
    }

    /// `params` with each numeric string the target parameter or a parameter naming objects holds
    /// where its schema takes integers and no strings (`clip: "9"`) given as that integer, as `on`
    /// is: receipts print such ids as numbers, and an agent may write them either way.
    pub(crate) fn coerced(&self, params: &Map<String, Value>) -> Map<String, Value> {
        fn integer_only(schema: &Value) -> bool {
            let kinds: Vec<&str> = match schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array) {
                Some(branches) => branches.iter().filter_map(|branch| branch.get("type").and_then(Value::as_str)).collect(),
                None => schema.get("type").and_then(Value::as_str).into_iter().collect(),
            };
            kinds.contains(&"integer") && !kinds.contains(&"string")
        }
        let digits = |text: &str| !text.is_empty() && text.len() < 20 && text.bytes().all(|byte| byte.is_ascii_digit());
        let mut out = params.clone();
        let target = self.targets.as_ref().map(|(name, _)| name.as_str());
        for (name, value) in out.iter_mut() {
            if Some(name.as_str()) != target && !self.names_objects_at(name, value) {
                continue;
            }
            let Some(schema) = self.properties.get(name) else { continue };
            let one = |value: &mut Value, schema: &Value| {
                if let Value::String(text) = value
                    && integer_only(schema)
                    && digits(text)
                    && let Ok(number) = text.parse::<u64>()
                {
                    *value = json!(number);
                }
            };
            match value {
                Value::Array(items) => {
                    let item_schema = list_branch(schema).and_then(|list| list.get("items")).cloned().unwrap_or(Value::Null);
                    items.iter_mut().for_each(|item| one(item, &item_schema));
                }
                other => one(other, schema),
            }
        }
        out
    }

    pub(crate) fn reads(&self, state: &str) -> bool {
        self.reads.iter().any(|read| read == state)
    }

    /// An id as `on` gives it, in the type the command's target parameter takes: a numeric string
    /// for an integer parameter is that integer, a number for a string parameter its digits.
    pub(crate) fn id_as_declared(&self, id: &Value) -> Value {
        match (self.id_type, id) {
            (Some("integer"), Value::String(text)) => text.parse::<u64>().map_or_else(|_| id.clone(), |number| json!(number)),
            (Some("string"), Value::Number(number)) => Value::String(number.to_string()),
            _ => id.clone(),
        }
    }

    /// Refuses a parameter the command's schema does not take, in the words a kit answers an
    /// agent (`kition_kit::schema::refuse_unoffered`): naming only the parameters an agent is
    /// offered (not `withheld`, those the kit keeps for a person) and the one written form (`form`,
    /// the kit's `agent.editorOnly` `<command>#*`, else the command with its offered parameters).
    /// Checked before the premise guard, so a step the kit would refuse is never answered as a
    /// conflict.
    pub(crate) fn refuse_unknown(&self, command: &str, params: Option<&Value>, withheld: &[&str], form: Option<&str>) -> Result<(), KitToolError> {
        let coerced = params.and_then(Value::as_object).map(|params| self.coerced(params));
        let given = coerced.as_ref();
        if let Some(known) = &self.known
            && let Some(unknown) = given.into_iter().flatten().map(|(key, _)| key).find(|key| !known.contains(key))
        {
            let offered: Vec<(&str, bool)> =
                known.iter().filter(|name| !withheld.contains(&name.as_str())).map(|name| (name.as_str(), self.required.contains(name))).collect();
            return Err(KitToolError::invalid(kition_kit::schema::unoffered_member(command, unknown, &offered, form)));
        }
        // A top-level value of a type its parameter does not take (`null` is a value left out):
        // the kit would refuse it too, so it is never answered as a conflict.
        if let Some((name, value, schema)) = given
            .into_iter()
            .flatten()
            .filter(|(_, value)| !value.is_null())
            .find_map(|(name, value)| self.properties.get(name).filter(|schema| !fits_type(schema, value)).map(|schema| (name, value, schema)))
        {
            let form = match (self.id_form(name), &self.targets) {
                (Some(form), Some((target, true))) if target == name => format!("; it takes a list of {form} ids, as the inspect tool lists them"),
                (Some(form), _) => format!("; it takes a {form} id, as the inspect tool lists it"),
                (None, _) => String::new(),
            };
            // The one form, as the kit's own check words it: the type, the parameter's
            // description and an example to copy (R11).
            let wanted = if schema.get("description").is_some() || schema.get("examples").is_some() || schema.get("default").is_some() {
                kition_kit::schema::expected(schema)
            } else {
                type_words(schema)
            };
            return Err(KitToolError::invalid(format!("`{command}`: `{name}` is {value}: expected {wanted}{form}")));
        }
        Ok(())
    }

    /// What `params` break inside a parameter of what its schema states (an id's pattern, a
    /// member's type, a word), where; `None` when they keep it. A value that holds a step's
    /// `"$name"` is the kit's to check once the run has made it. The premise guard answers no
    /// conflict about a step that breaks it: the kit says why.
    pub(crate) fn schema_break(&self, command: &str, params: Option<&Value>) -> Option<String> {
        let coerced = params.and_then(Value::as_object).map(|params| self.coerced(params));
        coerced.iter().flatten().filter(|(_, value)| !value.is_null() && !holds_reference(value)).find_map(|(name, value)| {
            let schema = self.properties.get(name)?;
            // A null member of an object is a member not given (a value written back as it was
            // read, `frame.rotation: null`): it never breaks the schema, so the guard still holds
            // what the step reads.
            schema_error(schema, &without_null_members(value)).map(|error| format!("`{command}`: `{name}`{error}"))
        })
    }

    /// What the command reads that no call context sets (`mode`, `active`, `area`), said to the model so
    /// it sets that state with the kit's own command earlier in the same run; `None` when the call
    /// context sets everything it reads. The server saves the editor state before a run and puts
    /// it back after, so what the run sets does not outlive it.
    pub(crate) fn depends_on(&self) -> Option<String> {
        let named: Vec<&str> = UNSET.iter().filter(|(state, _)| self.reads(state)).map(|(_, words)| *words).collect();
        if named.is_empty() {
            return None;
        }
        Some(format!(
            "It acts in {}, which neither `on` nor `at` sets: set it with the kit's own command in an earlier step of the same run. The editor state is put back after the call, so a later call sets it again.",
            named.join(" and ")
        ))
    }
}

/// The role a parameter that names objects besides the command's targets has
/// (`"x-khp-role": "object"`): a whole number there is an id.
pub(crate) const OBJECT_ROLE: &str = "object";

/// Editor state a command may read (`x-khp-reads`) that no call context member sets, and how the
/// model is told of it.
const UNSET: [(&str, &str); 3] = [
    ("mode", "the editor's current mode (`mode`)"),
    ("active", "the active layer, track or object (`active`)"),
    ("area", "the selected area (`area`)"),
];

/// One step as the server runs it: its command and parameters (with `on` written in), and what to
/// set before it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Planned {
    pub(crate) command: String,
    pub(crate) params: Map<String, Value>,
    /// `context.set`'s `{on?, part?, time?}` for this step, when there is any.
    pub(crate) set: Option<Map<String, Value>>,
    /// The part to go to through the kit's `slide.go` or `page.go` (a kit without hooks).
    pub(crate) go: Option<Value>,
    /// The step's `as`: the name later steps use (`"$name"`) for the object it creates.
    pub(crate) name: Option<String>,
}

/// The part members a kit that declares none takes: a slide or page counted from 1, or its id.
const DEFAULT_PARTS: [&str; 4] = ["slide", "page", "slideId", "pageId"];

/// `slide`, `page` or `comp`, each in backticks, joined with `or`.
fn either(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => quoted.concat(),
    }
}

/// A part as a run's `target` or a step's `at.part` names it. A kit that declares its part nouns
/// (`agent.parts`, `parts`) takes exactly one of them, naming a part by the kit's own id (a whole
/// number or a string), which goes to the kit unchanged; a kit that declares none takes `slide`,
/// `page`, `slideId` or `pageId`, a slide or page counted from 1 or a part's id. `at` names it in
/// messages.
/// What a kit that names its parts by id but keeps no current part (no `context.set`) answers a
/// call that names a part as its `target`, `at.part` or inspect `target`.
pub(crate) fn no_current_part(ty: &str) -> String {
    format!(
        "this kit keeps no current {ty}: it names the {ty} in each command's own parameter, so leave `target.id` and `at.part` out and give the {ty}'s id (`{ty}:<id>`) to the command; nothing was run."
    )
}

/// Whether `id` is a typed id, `<type>:<identity>` (`slide:257`): a lower camel case type, a
/// colon, and a non-empty identity.
pub(crate) fn is_typed_id(id: &str) -> bool {
    id.split_once(':').is_some_and(|(ty, identity)| {
        ty.starts_with(|c: char| c.is_ascii_lowercase()) && ty.chars().all(|c| c.is_ascii_alphanumeric()) && !identity.trim().is_empty()
    })
}

pub(crate) fn check_part(part: &Value, at: &str, parts: Option<&[&str]>) -> Result<(), KitToolError> {
    let accepted: &[&str] = parts.unwrap_or(&DEFAULT_PARTS);
    let Some(fields) = part.as_object().filter(|fields| !fields.is_empty()) else {
        return Err(KitToolError::invalid(match parts {
            Some(nouns) => format!(
                "`{at}` is {part}: a part of this kit is {}, by the id the inspect tool lists",
                nouns.iter().map(|noun| format!("{{\"{noun}\": id}}")).collect::<Vec<_>>().join(" or ")
            ),
            None => format!(
                "`{at}` is {part}: a part is {{\"slide\": n}} or {{\"page\": n}} (counted from 1), or {{\"slideId\": id}} or {{\"pageId\": id}} as the inspect tool lists it"
            ),
        }));
    };
    let by_id = crate::definitions::part_id_type(parts);
    let example = by_id.map(|ty| format!("{{\"id\": \"{ty}:<id>\"}}")).unwrap_or_default();
    for (key, value) in fields {
        if by_id.is_some() && key != "id" {
            return Err(KitToolError::invalid(format!(
                "`{at}` has `{key}`: this kit names a part by its id alone, `{example}` as the inspect tool lists it, never by its place"
            )));
        }
        if !accepted.contains(&key.as_str()) {
            return Err(KitToolError::invalid(format!("`{at}` has `{key}`, which names no part of this kit: a part is {}", either(accepted))));
        }
        match key.as_str() {
            "id" if by_id.is_some() => {
                if !value.as_str().is_some_and(is_typed_id) {
                    return Err(KitToolError::invalid(format!("`{at}.id` is {value}: a part's id as the inspect tool lists it, `{example}`")));
                }
            }
            // A declared noun carries the part's id as the kit lists it, even `slide` or `page`.
            _ if parts.is_some() => {
                if !(value.is_u64() || value.as_str().is_some_and(|id| !id.trim().is_empty())) {
                    return Err(KitToolError::invalid(format!(
                        "`{at}.{key}` is {value}: it names a `{key}` by the id the inspect tool lists, a whole number or a string"
                    )));
                }
            }
            "slide" | "page" if value.as_u64().is_none_or(|n| n < 1) => {
                return Err(KitToolError::invalid(format!("`{at}.{key}` is {value}: {key}s are counted from 1 here (the first is 1)")));
            }
            "slideId" | "pageId" if value.as_u64().is_none() => {
                return Err(KitToolError::invalid(format!(
                    "`{at}.{key}` is {value}: it is the `id` the inspect tool lists for a part, a whole number"
                )));
            }
            _ => {}
        }
    }
    if fields.len() > 1 {
        return Err(KitToolError::invalid(format!("`{at}` names {} parts: give one of {}", fields.len(), either(accepted))));
    }
    Ok(())
}

/// The part a run's `target` names, checked against the kit's part nouns (`parts`, [`check_part`]):
/// `None` without a target.
pub(crate) fn run_part(input: &Value, parts: Option<&[&str]>) -> Result<Option<Value>, KitToolError> {
    let Some(target) = input.get("target").filter(|target| !target.is_null()) else { return Ok(None) };
    check_part(target, "target", parts)?;
    Ok(Some(target.clone()))
}

/// Whether any step gives `on`, a numeric string a declaration may make an integer, or `at.time`
/// (refused naming the command's own place parameters).
pub(crate) fn any_on(steps: &[Value]) -> bool {
    steps.iter().any(|step| step.get("on").is_some() || has_digits(step.get("params")) || step.get("at").and_then(|at| at.get("time")).is_some())
}

/// Whether any step's parameters hold a string that may be a file path (one with a `/` or `\\`,
/// one that starts with `.` or `~`, or a name with an extension, spaces in it or not): only then are
/// the commands' declarations read to check the paths their file parameters are given ([`Acts::files`]).
pub(crate) fn any_path(steps: &[Value]) -> bool {
    fn path_like(value: &Value) -> bool {
        match value {
            Value::String(text) => {
                text.contains(['/', '\\'])
                    || text.starts_with(['.', '~'])
                    || text.rsplit_once('.').is_some_and(|(stem, extension)| {
                        !stem.is_empty() && (1..=5).contains(&extension.len()) && extension.chars().all(|c| c.is_ascii_alphanumeric())
                    })
            }
            Value::Array(items) => items.iter().any(path_like),
            Value::Object(fields) => fields.values().any(path_like),
            _ => false,
        }
    }
    steps.iter().any(|step| step.get("params").is_some_and(path_like))
}

/// Whether a step's parameters hold a numeric string at their top level or in a list there: an
/// id an integer parameter takes as that integer ([`Acts::coerced`]), for which the
/// commands' declarations are read.
fn has_digits(params: Option<&Value>) -> bool {
    let digits =
        |value: &Value| value.as_str().is_some_and(|text| !text.is_empty() && text.len() < 20 && text.bytes().all(|byte| byte.is_ascii_digit()));
    params.and_then(Value::as_object).into_iter().flatten().any(|(_, value)| match value {
        Value::Array(items) => items.iter().any(digits),
        other => digits(other),
    })
}

/// The commands' [`Acts`], by id.
pub(crate) fn acts_by_id(commands: &[CommandView]) -> HashMap<String, Acts> {
    commands.iter().map(|command| (command.id.clone(), Acts::of(&command.params))).collect()
}

/// The id forms of a kit's types (`model.describe`'s `types`, `toolId.prefix`): `Layer` →
/// `layer:`. A type without a prefix has none.
fn prefixes_of(described: &Value) -> BTreeMap<String, Vec<String>> {
    described["types"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(ty, def)| {
            let prefixes = described_prefixes(&def["toolId"]);
            (!prefixes.is_empty()).then(|| (ty.clone(), prefixes))
        })
        .collect()
}

/// Every prefix a described type's `toolId` names its objects with: `prefix`, then those of its
/// `prefixBy` (`shape:`, `layer:`), each once.
pub(crate) fn described_prefixes(tool: &Value) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let chosen = tool["prefixBy"]["prefixes"].as_object().into_iter().flatten().filter_map(|(_, prefix)| prefix.as_str());
    for prefix in tool["prefix"].as_str().into_iter().chain(chosen) {
        if !prefix.is_empty() && !all.iter().any(|known| known == prefix) {
            all.push(prefix.to_owned());
        }
    }
    all
}

/// The id forms of the prefixes `prefixes`, each once, in backticks: `` `layer:…` or `shape:…` ``.
fn form_words(prefixes: impl IntoIterator<Item = String>) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for prefix in prefixes {
        let word = format!("`{prefix}…`");
        if !words.contains(&word) {
            words.push(word);
        }
    }
    (!words.is_empty()).then(|| words.join(" or "))
}

/// Notes on each command's parameters that name objects (`"x-khp-types"`) the id form of their
/// types from the kit's object model (`described`, as `model.describe` answers it): what a refusal
/// of such a parameter's value or of a step's `on` says. Without a description nothing is noted.
pub(crate) fn with_id_forms(mut acts: HashMap<String, Acts>, described: Option<&Value>) -> HashMap<String, Acts> {
    let Some(described) = described else { return acts };
    let prefixes = prefixes_of(described);
    if prefixes.is_empty() {
        return acts;
    }
    for declared in acts.values_mut() {
        let names: Vec<String> = declared.properties.keys().cloned().collect();
        for name in names {
            let Some(types) = declared.types_of(&name) else { continue };
            if let Some(form) = form_words(types.iter().filter_map(|ty| prefixes.get(ty).cloned()).flatten()) {
                declared.id_forms.insert(name, form);
            }
        }
    }
    acts
}

/// The id forms of every type of the kit whose tool ids carry a prefix, for the run tool's
/// description of `on`: `` `layer:…` or `shape:…` ``.
pub(crate) fn all_id_forms(described: Option<&Value>) -> Option<String> {
    form_words(prefixes_of(described?).into_values().flatten())
}

/// [`plan`] for `kit`: its part nouns, and for a kit whose `on` names ranges (`agent.on:
/// "ranges"`) a step that names whole objects in `on` for a command with an id parameter refused,
/// saying to give the ids in that parameter. Every check is made before an answer is given, and
/// the refusal answered is the earliest step's (C7): for one step its own validation comes first,
/// then the run-context and the time refusals. A refusal of the whole run (`target`) comes before
/// any step's.
pub(crate) fn plan_for(
    kit: &crate::manager::KitDefinition,
    steps: &[Value],
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
    hooks: bool,
) -> Result<Vec<Planned>, KitToolError> {
    // What is refused below is not planned: a step's `at.time` ([`refuse_step_time`]), and in a
    // kit that takes no run context its `on` and, without parts, its `at.part`
    // ([`refuse_run_context`]).
    let no_context = kit.takes_no_run_context();
    let own: Vec<Value> = steps.iter().map(|step| without_refused(step, no_context, kit.agent.parts.is_none())).collect();
    let mut refused = Vec::new();
    let planned = plan(&own, target, acts, hooks, kit.agent.parts);
    let planned = match planned {
        Ok(planned) => Some(planned),
        Err(error) => {
            refused.push(error);
            None
        }
    };
    if kit.agent.on_ranges
        && let Err(error) = refuse_ranges(steps, acts)
    {
        refused.push(error);
    }
    if no_context && let Err(error) = refuse_run_context(kit, steps, target, acts) {
        refused.push(error);
    }
    if let Err(error) = refuse_step_time(steps, acts) {
        refused.push(error);
    }
    match earliest(refused) {
        Some(error) => Err(error),
        None => Ok(planned.unwrap_or_default()),
    }
}

/// For a run refused at step `index` before the commands' declarations are read (a command or a
/// parameter the kit keeps for a person): the refusal of an earlier step (its own validation, run
/// context or time), or of step `index`'s own validation, when there is one, which then comes first
/// (C7). Checked without declarations: what needs one is checked once they are read.
pub(crate) fn refusal_before(kit: &crate::manager::KitDefinition, steps: &[Value], target: Option<&Value>, index: usize) -> Option<KitToolError> {
    let acts = HashMap::new();
    let before = &steps[..index.min(steps.len())];
    let mut refused = Vec::new();
    if let Err(error) = plan_for(kit, before, target, &acts, true) {
        refused.push(error);
    }
    let own: Vec<Value> = steps[..(index + 1).min(steps.len())]
        .iter()
        .map(|step| without_refused(step, kit.takes_no_run_context(), kit.agent.parts.is_none()))
        .collect();
    if let Err(error) = plan(&own, target, &acts, true, kit.agent.parts) {
        refused.push(error);
    }
    // The names are checked against the whole run: a `$name` of a step later than `index` is a
    // forward reference, which the steps up to `index` alone do not show.
    if let Err(error) = step_names(steps)
        && error.index.is_some_and(|at| at <= index)
    {
        refused.push(error);
    }
    earliest(refused)
}

fn params_refused(given: &Value) -> KitToolError {
    KitToolError::invalid(format!("`params` is {given}: an object of the command's parameters"))
}

/// The earliest step whose `params` is given and is not an object (S3), refused as [`plan`] refuses
/// it: for a path that sends the steps as given.
pub(crate) fn refuse_params(steps: &[Value]) -> Result<(), KitToolError> {
    for (index, step) in steps.iter().enumerate() {
        if let Some(params) = step.get("params").filter(|params| !params.is_object()) {
            return Err(params_refused(params).at(Some(index)).context(&format!("step {index}: ")));
        }
    }
    Ok(())
}

/// The refusal of the earliest step among `refused` (a refusal of the whole run, without an index,
/// first); of two for the same step, the one listed first.
pub(crate) fn earliest(refused: Vec<KitToolError>) -> Option<KitToolError> {
    refused.into_iter().enumerate().min_by_key(|(order, error)| (error.index.map_or(0, |index| index + 1), *order)).map(|(_, error)| error)
}

/// `step` without `at.time`, and with `no_context` without `on` and (`no_parts`) `at.part`; an
/// `at` left empty goes too.
fn without_refused(step: &Value, no_context: bool, no_parts: bool) -> Value {
    let mut step = step.clone();
    if let Some(fields) = step.as_object_mut() {
        if no_context {
            fields.remove("on");
        }
        if let Some(Value::Object(at)) = fields.get_mut("at") {
            let removed = at.remove("time").is_some() | (no_context && no_parts && at.remove("part").is_some());
            if removed && at.is_empty() {
                fields.remove("at");
            }
        }
    }
    step
}

/// For a kit whose `on` names ranges: a step that names whole objects in `on` for a command with an
/// id parameter, refused, saying to give the ids in that parameter.
fn refuse_ranges(steps: &[Value], acts: &HashMap<String, Acts>) -> Result<(), KitToolError> {
    for (index, step) in steps.iter().enumerate() {
        let command = step["command"].as_str().unwrap_or_default();
        let Some(on) = step.get("on").and_then(Value::as_array) else { continue };
        if let (Some(id), Some(Some((name, many)))) = (on.iter().find(|item| !item.is_object()), acts.get(command).map(|declared| &declared.targets))
        {
            let parameter = if *many { format!("`params.{name}`: [{id}]") } else { format!("`params.{name}`: {id}") };
            return Err(KitToolError::invalid(format!(
                "step {index}: `on` names a range inside an object here (as the kit declares it), not a whole object: `{command}` takes {id} in {parameter}"
            ))
            .at(Some(index)));
        }
    }
    Ok(())
}

/// For a kit that takes no run context (`agent.on: "none"`): a step's `on` or `at.time`, and a
/// run's `target` or a step's `at.part` when the kit declares no parts, refused in one sentence
/// that names the command's own parameter.
pub(crate) fn refuse_run_context(
    kit: &crate::manager::KitDefinition,
    steps: &[Value],
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
) -> Result<(), KitToolError> {
    let own = |command: &str| match acts.get(command).and_then(|declared| declared.targets.as_ref()) {
        Some((name, true)) => format!("`{command}` takes what it acts on in `params.{name}`: [<id>, ...]"),
        Some((name, false)) => format!("`{command}` takes what it acts on in `params.{name}`"),
        None => format!("`{command}` names what it acts on in its own `params`"),
    };
    let parts = kit.agent.parts.is_some();
    if !parts
        && target.is_some_and(|target| !target.is_null())
        && let Some(first) = steps.first()
    {
        let command = first["command"].as_str().unwrap_or_default();
        return Err(KitToolError::invalid(format!("`target` is not taken: the kit has no parts and takes no run context, and {}.", own(command))));
    }
    for (index, step) in steps.iter().enumerate() {
        let command = step["command"].as_str().unwrap_or_default();
        let given = [
            ("on", step.get("on").is_some_and(|on| !on.is_null())),
            ("at.time", step.get("at").and_then(|at| at.get("time")).is_some_and(|time| !time.is_null())),
            ("at.part", !parts && step.get("at").and_then(|at| at.get("part")).is_some_and(|part| !part.is_null())),
        ];
        if let Some((member, _)) = given.iter().find(|(_, given)| *given) {
            // A time names the value received (R11); `on` and `at.part` are refused whatever they hold.
            let received = match *member {
                "at.time" => step.get("at").and_then(|at| at.get("time")).map(|time| format!(" (given {time})")).unwrap_or_default(),
                _ => String::new(),
            };
            return Err(KitToolError::invalid(format!(
                "step {index}: `{member}` is not taken{received}: the kit takes no run context, and {}.",
                own(command)
            ))
            .at(Some(index)));
        }
    }
    Ok(())
}

/// A step's `at.time`, refused in every kit (the vocabulary: `at.time` is not an agent's): a time
/// is the command's own parameter, in seconds, and a step never sets the current time. The refusal
/// names the command's parameters that take a time (its place parameters), when it has any.
fn refuse_step_time(steps: &[Value], acts: &HashMap<String, Acts>) -> Result<(), KitToolError> {
    for (index, step) in steps.iter().enumerate() {
        let Some(time) = step.get("at").and_then(|at| at.get("time")).filter(|time| !time.is_null()) else {
            continue;
        };
        let command = step["command"].as_str().unwrap_or_default();
        let places: Vec<String> =
            acts.get(command).into_iter().flat_map(|declared| declared.places.iter()).map(|name| format!("`params.{name}`")).collect();
        let own = if places.is_empty() {
            format!("`{command}` takes any time it acts at in its own `params`")
        } else {
            format!("`{command}` takes where it acts in {}", places.join(", "))
        };
        return Err(KitToolError::invalid(format!(
            "step {index}: `at.time` is not taken (given {time}): a time is a command's own parameter, in seconds, and a step does not set the current time; {own}. Nothing was run."
        ))
        .at(Some(index)));
    }
    Ok(())
}

/// Plans `steps` (KHP A53: every step is checked before any runs): each step's command and
/// parameters, `on` written into the command's target parameter, and the context to set before it
/// (`part` from `at.part`, else the run's `target`). `acts` holds the commands' declarations (needed
/// only when a step gives `on`); `hooks` says whether the kit sets its editor state, else a part
/// is gone to through `slide.go` or `page.go` and a selection or time cannot be set. `parts` are the
/// kit's declared part nouns ([`check_part`]).
pub(crate) fn plan(
    steps: &[Value],
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
    hooks: bool,
    parts: Option<&[&str]>,
) -> Result<Vec<Planned>, KitToolError> {
    // A step's own error and a name's (`as`, `$name`) are both checked; the earlier step's is
    // answered, and for one step its own.
    let names = step_names(steps);
    let mut planned = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        match plan_step(step, target, acts, hooks, parts) {
            Ok(step) => planned.push(step),
            Err(error) => {
                let error = error.at(Some(index)).context(&format!("step {index}: "));
                return Err(match names {
                    Err(named) if named.index.is_some_and(|at| at < index) => named,
                    _ => error,
                });
            }
        }
    }
    let names = names?;
    Ok(planned.into_iter().zip(names).map(|(planned, name)| Planned { name, ..planned }).collect())
}

/// Whether `text` is a step name: ASCII letters, digits, `_` and `-`, starting with a letter or `_`.
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|next| next.is_ascii_alphanumeric() || next == '_' || next == '-')
        && text.len() <= 64
}

/// The step name a value refers to: a string that is exactly `$<name>`.
pub(crate) fn reference(value: &Value) -> Option<&str> {
    value.as_str()?.strip_prefix('$').filter(|name| is_name(name))
}

/// Whether some step of the run names itself (`as`): only then are `"$name"` strings references.
pub(crate) fn names_steps(steps: &[Value]) -> bool {
    steps.iter().any(|step| step.get("as").is_some())
}

/// Every `$name` reference in `value`, at any depth.
fn references_in<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| references_in(item, out)),
        Value::Object(fields) => {
            // A key may name the object too (`values: {"$field": 3}`, a record's cell by its field).
            out.extend(fields.keys().filter_map(|key| key.strip_prefix('$').filter(|name| is_name(name))));
            fields.values().for_each(|field| references_in(field, out));
        }
        other => out.extend(reference(other)),
    }
}

/// The step names a run defines so far, for an error: `` `a` (step 0), `b` (step 2) ``.
fn defined_so_far(defined: &[(String, usize)]) -> String {
    if defined.is_empty() {
        return "no step before it has a name (`as`)".to_owned();
    }
    let listed: Vec<String> = defined.iter().map(|(name, index)| format!("`{name}` (step {index})")).collect();
    format!("the names defined before it are {}", listed.join(", "))
}

/// Each step's name (`as`), checked before anything runs: a name is a string of letters, digits,
/// `_` and `-` (starting with a letter or `_`) that no other step has, and every `$name` a step
/// uses (in `on` or in its `params`) is the name of a step before it. Any other is `invalid-params`
/// at the step's index, with the names defined so far. In a run where no step has `as`, strings
/// are plain values.
pub(crate) fn step_names(steps: &[Value]) -> Result<Vec<Option<String>>, KitToolError> {
    if !names_steps(steps) {
        return Ok(vec![None; steps.len()]);
    }
    let mut defined: Vec<(String, usize)> = Vec::new();
    let mut names = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let mut used = Vec::new();
        for key in ["on", "params"] {
            if let Some(value) = step.get(key) {
                references_in(value, &mut used);
            }
        }
        for name in used {
            if defined.iter().any(|(known, _)| known == name) {
                continue;
            }
            let later = steps.iter().enumerate().skip(index).find(|(_, later)| later.get("as").and_then(Value::as_str) == Some(name));
            let why = match later {
                Some((at, _)) if at == index => format!("`${name}` is this step's own name: a step can use only the names of the steps before it"),
                Some((at, _)) => {
                    format!("`${name}` is the name of step {at}, which runs later: a step can use only the names of the steps before it")
                }
                None => format!("no step before it is named `{name}`"),
            };
            return Err(KitToolError::invalid(format!(
                "step {index}: {why}; {}. Give the step that creates the object `as: \"{name}\"` and put it first, or use an id the inspect tool lists",
                defined_so_far(&defined)
            ))
            .at(Some(index)));
        }
        let name = match step.get("as") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) if is_name(name) => {
                if let Some((_, first)) = defined.iter().find(|(known, _)| known == name) {
                    return Err(KitToolError::invalid(format!(
                        "step {index}: `as` is `{name}`, the name step {first} already has: give each step its own name; {}",
                        defined_so_far(&defined)
                    ))
                    .at(Some(index)));
                }
                defined.push((name.clone(), index));
                Some(name.clone())
            }
            Some(other) => {
                return Err(KitToolError::invalid(format!(
                    "step {index}: `as` is {other}: a name of letters, digits, `_` and `-` that starts with a letter or `_` (for example \"card\"), which later steps write as `\"$card\"` where they give an object id"
                ))
                .at(Some(index)));
            }
        };
        names.push(name);
    }
    Ok(names)
}

/// What each name of a run stands for once its step ran: the id, or why it stands for none.
#[derive(Debug, Default)]
pub(crate) struct Bound {
    names: HashMap<String, Result<Value, String>>,
}

impl Bound {
    /// The id a named step stands for, from its `result` (its `id`, else the one id of its `ids`),
    /// else the one object of `created` (the top-level objects the step created, read only when
    /// the result names none); else why it stands for none.
    pub(crate) fn bind(&mut self, index: usize, step: &Planned, result: Option<&Value>, created: Option<Vec<Value>>) {
        let Some(name) = &step.name else { return };
        let id = |value: &Value| (value.is_string() || value.is_u64() || value.is_i64()).then(|| value.clone());
        let answered = result.and_then(|result| result.get("id")).and_then(id).or_else(|| {
            match result.and_then(|result| result.get("ids")).and_then(Value::as_array).map(Vec::as_slice) {
                Some([one]) => id(one),
                _ => None,
            }
        });
        let bound = match (answered, created) {
            (Some(id), _) => Ok(id),
            (None, Some(created)) if created.len() == 1 => Ok(created[0].clone()),
            (None, Some(created)) if created.len() > 1 => {
                let listed: Vec<String> =
                    created.iter().take(8).map(|id| format!("`{}`", id.as_str().map_or_else(|| id.to_string(), str::to_owned))).collect();
                Err(format!(
                    "step {index} (`{}`), named `{name}`, created {} objects ({}) and its result names no single `id`: a name stands for one object. Name a step that creates one object, or run this step alone and use the ids its answer lists",
                    step.command,
                    created.len(),
                    listed.join(", ")
                ))
            }
            _ => Err(format!(
                "step {index} (`{}`), named `{name}`, created no object and its result has no `id`: `as` names the object a step creates. Name the step that creates it, or use an id the inspect tool lists",
                step.command
            )),
        };
        self.names.insert(name.clone(), bound);
    }

    /// The id `name` stands for, once its step ran: none for a name not defined yet, or whose step
    /// created no single object.
    pub(crate) fn id(&self, name: &str) -> Option<&Value> {
        self.names.get(name)?.as_ref().ok()
    }

    /// `step` with every `$name` in its parameters and its context (`on`) replaced by the id the
    /// name stands for; `invalid-params` at `index` for a name whose step created no single object.
    pub(crate) fn resolve(&self, index: usize, step: &Planned) -> Result<Planned, KitToolError> {
        if self.names.is_empty() {
            return Ok(step.clone());
        }
        let mut resolved = step.clone();
        let mut failed = None;
        let mut params = Value::Object(std::mem::take(&mut resolved.params));
        self.replace(&mut params, &mut failed);
        resolved.params = match params {
            Value::Object(params) => params,
            _ => Map::new(),
        };
        if let Some(set) = &mut resolved.set {
            let mut value = Value::Object(std::mem::take(set));
            self.replace(&mut value, &mut failed);
            if let Value::Object(value) = value {
                *set = value;
            }
        }
        match failed {
            Some(why) => {
                Err(KitToolError::invalid(format!("step {index} (`{}`) uses a name that stands for no object: {why}", step.command)).at(Some(index)))
            }
            None => Ok(resolved),
        }
    }

    fn replace(&self, value: &mut Value, failed: &mut Option<String>) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(|item| self.replace(item, failed)),
            Value::Object(fields) => {
                // A key that names a step's object (`"$field"`) becomes its id, as a value does.
                let keys: Vec<String> = fields.keys().filter(|key| reference(&Value::String((*key).clone())).is_some()).cloned().collect();
                for key in keys {
                    let name = &key[1..];
                    match self.names.get(name) {
                        Some(Ok(id)) => {
                            if let (Some(id), Some(member)) =
                                (id.as_str().map(str::to_owned).or_else(|| id.as_u64().map(|n| n.to_string())), fields.remove(&key))
                            {
                                fields.insert(id, member);
                            }
                        }
                        Some(Err(why)) => {
                            failed.get_or_insert_with(|| why.clone());
                        }
                        None => {}
                    }
                }
                fields.values_mut().for_each(|field| self.replace(field, failed));
            }
            other => {
                if let Some(bound) = reference(other).and_then(|name| self.names.get(name)) {
                    match bound {
                        Ok(id) => *other = id.clone(),
                        Err(why) => {
                            failed.get_or_insert_with(|| why.clone());
                        }
                    }
                }
            }
        }
    }
}

fn plan_step(
    step: &Value,
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
    hooks: bool,
    parts: Option<&[&str]>,
) -> Result<Planned, KitToolError> {
    let Some(fields) = step.as_object() else {
        return Err(KitToolError::invalid("a step is an object `{command, params?, on?, at?, as?}`"));
    };
    if let Some(other) = fields.keys().find(|key| !STEP_KEYS.contains(&key.as_str())) {
        return Err(KitToolError::invalid(format!("a step has no `{other}`: it is `{{command, params?, on?, at?, as?}}`")));
    }
    let command = fields.get("command").and_then(Value::as_str).map(str::trim).unwrap_or_default().to_owned();
    if command.is_empty() {
        return Err(KitToolError::invalid("it has no `command`"));
    }
    // Omitted `params` are none; given, they are an object (S3, the run tool's schema): `null` too
    // is refused.
    let mut params = match fields.get("params") {
        None => Map::new(),
        Some(Value::Object(params)) => params.clone(),
        Some(other) => return Err(params_refused(other)),
    };
    let (part, time) = match fields.get("at") {
        None | Some(Value::Null) => (None, None),
        Some(Value::Object(at)) => {
            if let Some(other) = at.keys().find(|key| *key != "part" && *key != "time") {
                return Err(KitToolError::invalid(format!(
                    "`at` has no `{other}`: it is `{{part?}}`; a time is the command's own parameter, in seconds"
                )));
            }
            let part = at.get("part").filter(|part| !part.is_null());
            if let Some(part) = part {
                check_part(part, "at.part", parts)?;
            }
            let time = match at.get("time") {
                None | Some(Value::Null) => None,
                Some(time) => Some(
                    time.as_f64()
                        .filter(|time| time.is_finite() && *time >= 0.0)
                        .ok_or_else(|| KitToolError::invalid(format!("`at.time` is {time}: a time in seconds, 0 or more")))?,
                ),
            };
            (part.cloned(), time)
        }
        Some(other) => {
            return Err(KitToolError::invalid(format!("`at` is {other}: it is `{{part?}}`; a time is the command's own parameter, in seconds")));
        }
    };
    let part = part.or_else(|| target.cloned());
    if let Some(declared) = acts.get(&command) {
        params = declared.coerced(&params);
    }
    let mut set = Map::new();
    if let Some(on) = fields.get("on") {
        let ids = on
            .as_array()
            .filter(|ids| !ids.is_empty() && ids.iter().all(|id| id.is_string() || id.is_u64() || id.is_i64() || id.is_object()))
            .ok_or_else(|| {
                let form = acts.get(&command).and_then(Acts::target_form).map(|form| format!(" ({form} ids for `{command}`)")).unwrap_or_default();
                KitToolError::invalid(format!("`on` is {on}: a non-empty list of the ids the inspect tool lists{form}"))
            })?;
        // A range inside an object (`{para, start, end}`, as the kit declares it) is selected for a
        // command that acts on the selection; it never fills an id parameter.
        if let (Some(range), Some(Some((name, _)))) = (ids.iter().find(|id| id.is_object()), acts.get(&command).map(|declared| &declared.targets)) {
            return Err(KitToolError::invalid(format!(
                "`on` is {range}, a range inside an object, and `{command}` names whole objects in `params.{name}`: give their ids there"
            )));
        }
        // A command the kit does not list is the kit's to refuse (unknown command) when it runs.
        if let Some(declared) = acts.get(&command) {
            // `on` takes ids: a value the command reads as a place in a list is refused, so that
            // it is checked as a place (given in the target parameter) or replaced by the id.
            if let (Some(spelled), Some((name, _))) = (ids.iter().find_map(|id| declared.index_of(id).and(id.as_str())), &declared.targets) {
                let form = declared.target_form().map(|form| format!(" (a {form} id)")).unwrap_or_default();
                return Err(KitToolError::invalid(format!(
                    "`on` takes ids, and `{spelled}` names an object by its place in a list: give the object's id as the inspect tool lists it{form}, or give `{spelled}` in `params.{name}`, where a write with `basis` is refused when what it names changed"
                )));
            }
            match &declared.targets {
                Some((name, _)) if params.contains_key(name) => {
                    return Err(KitToolError::invalid(format!(
                        "`on` and `{name}` both name what `{command}` acts on: give the ids once, in `on` or in `params.{name}`"
                    )));
                }
                Some((name, false)) if ids.len() > 1 => {
                    return Err(KitToolError::invalid(format!(
                        "`{command}` acts on one object (its `{name}`), and `on` names {}: give one id, or one step per object",
                        ids.len()
                    )));
                }
                Some((name, many)) => {
                    let ids: Vec<Value> = ids.iter().map(|id| declared.id_as_declared(id)).collect();
                    params.insert(name.clone(), if *many { Value::Array(ids) } else { ids[0].clone() });
                }
                None if declared.reads("selection") => {
                    if !hooks {
                        return Err(KitToolError::new(
                            ErrorCode::Unsupported,
                            format!(
                                "`{command}` acts on the selection, and this kit cannot set its selection for a call (it has no `context.set`), so `on` cannot say which objects; nothing was run. Use a command that takes the objects' ids."
                            ),
                        ));
                    }
                    set.insert("on".into(), Value::Array(ids.clone()));
                }
                None => {
                    return Err(KitToolError::invalid(format!(
                        "`{command}` acts on no object: it has no parameter for ids and does not read the selection, so `on` has nothing to set. Leave `on` out."
                    )));
                }
            }
        }
    }
    if let Some(time) = time {
        if !hooks {
            return Err(KitToolError::new(
                ErrorCode::Unsupported,
                "this kit cannot set its current time for a call (it has no `context.set`), so `at.time` cannot be honoured; nothing was run.",
            ));
        }
        set.insert("time".into(), json!(time));
    }
    let mut go = None;
    if let Some(part) = part {
        if hooks {
            set.insert("part".into(), part);
        } else if let Some(ty) = crate::definitions::part_id_type(parts) {
            return Err(KitToolError::new(ErrorCode::Unsupported, no_current_part(ty)));
        } else if parts.is_some() {
            // A declared part noun has no command to go to it: only `context.set` reaches it.
            return Err(KitToolError::new(
                ErrorCode::Unsupported,
                format!(
                    "this kit cannot set its current part for a call (it has no `context.set`), so the part {part} cannot be honoured; nothing was run."
                ),
            ));
        } else {
            go = Some(part);
        }
    }
    Ok(Planned { command, params, set: (!set.is_empty()).then_some(set), go, name: None })
}

/// Sets what `step` acts in and on before it runs: `context.set` with the step's members, else
/// the part through the kit's part command (`go`). A kit's refusal names what it could not set.
pub(crate) async fn set(kits: &KitManager, kit_id: &str, document_id: &str, step: &Planned) -> Result<(), KitToolError> {
    let Some(members) = &step.set else { return Ok(()) };
    let named = members.keys().map(|key| format!("`{key}`")).collect::<Vec<_>>().join(", ");
    match kits.context(Caller::Agent, kit_id, document_id, "context.set", members.clone()).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(KitToolError::new(ErrorCode::Unsupported, format!("this kit cannot set {named} for a call (it has no `context.set`)"))),
        Err(error) => {
            let mut failure = KitToolError::from(error).context(&format!("the kit could not set {named}: "));
            if failure.code == ErrorCode::COMMAND_FAILED {
                failure.code = ErrorCode::Unsupported;
            }
            Err(failure)
        }
    }
}

/// Refuses a run on a document open in its editor that names a context (the run's `target`, a
/// step's `on` or `at`): the editor's run takes none, and none is accepted and ignored.
pub(crate) fn refuse_in_editor(input: &Value, steps: &[Value], path: &str, editor: &str) -> Result<(), KitToolError> {
    if input.get("target").is_some_and(|target| !target.is_null()) {
        return Err(not_in_editor("`target`", path, editor));
    }
    // The earliest step that names a context, with its index (C7: an earlier step's own refusal
    // comes first).
    let named = steps.iter().enumerate().find_map(|(index, step)| match (step.get("on"), step.get("at")) {
        (Some(_), _) => Some((index, "a step's `on`".to_owned())),
        (None, Some(at)) => Some((index, at_member(at))),
        (None, None) => None,
    });
    match named {
        None => Ok(()),
        Some((index, member)) => Err(not_in_editor(&member, path, editor).at(Some(index)).context(&format!("step {index}: "))),
    }
}

/// A step's `at` as a refusal names it: with the time it gave, when it gave one.
fn at_member(at: &Value) -> String {
    match at.get("time").filter(|time| !time.is_null()) {
        Some(time) => format!("a step's `at` (`at.time` {time}: a time is the command's own parameter, in seconds)"),
        None => format!("a step's `at` ({at})"),
    }
}

fn not_in_editor(member: &str, path: &str, editor: &str) -> KitToolError {
    KitToolError::new(
        ErrorCode::Unsupported,
        format!(
            "{member} cannot be honoured while `{path}` is open in its {editor} editor: the editor runs steps on its own current part and selection, and takes no call context. Nothing was run. Give the ids in the commands' own parameters, or ask the person to close the document so the kit edits the file."
        ),
    )
}

/// A run's steps for a document open in an editor that takes no call context, with the context
/// they name that needs none: a step's `on` written into its command's target parameter (as a
/// headless run plans it), and the run's `target` or a step's `at.part` left out of a step whose
/// command names its part itself (a part parameter, or target ids that name their part, such as
/// Slide's `shape:<guid>`), where it changes nothing. Any other context (`on` for a command that
/// acts on the selection, `at.time`, a part a command would read from the editor) is refused as
/// [`refuse_in_editor`] refuses it; `acts` are the editor's commands' declarations.
pub(crate) fn in_editor(input: &Value, steps: &[Value], acts: &HashMap<String, Acts>, path: &str, editor: &str) -> Result<Vec<Value>, KitToolError> {
    let target = input.get("target").filter(|target| !target.is_null());
    let mut out = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let at = step.get("at").filter(|at| !at.is_null());
        let at_part = at.and_then(|at| at.get("part")).filter(|part| !part.is_null());
        let on = step.get("on");
        let part = at_part.or(target);
        if on.is_none() && at.is_none() && part.is_none() {
            out.push(step.clone());
            continue;
        }
        let refused = |member: &str| not_in_editor(member, path, editor).at(Some(index));
        let (on_member, at_member, target_member) = ("a step's `on`", "a step's `at`", "`target`");
        let command = step.get("command").and_then(Value::as_str).unwrap_or_default();
        let Some(declared) = acts.get(command) else {
            return Err(refused(if on.is_some() {
                on_member
            } else if at.is_some() {
                at_member
            } else {
                target_member
            }));
        };
        if let Some(at) = at.filter(|at| at.as_object().is_none_or(|at| at.iter().any(|(key, value)| key != "part" && !value.is_null()))) {
            return Err(refused(&self::at_member(at)));
        }
        if on.is_some() && declared.targets.is_none() {
            return Err(refused(on_member));
        }
        let mut bare = step.clone();
        if let Some(fields) = bare.as_object_mut() {
            fields.remove("at");
        }
        let planned = plan_step(&bare, None, acts, false, None).map_err(|error| error.at(Some(index)).context(&format!("step {index}: ")))?;
        if planned.set.is_some() || planned.go.is_some() {
            return Err(refused(on_member));
        }
        if part.is_some() {
            let names_part = declared.parts.iter().any(|name| planned.params.get(name).is_some_and(|value| !value.is_null()))
                || (declared.targets_name_part
                    && declared.targets.as_ref().and_then(|(name, _)| planned.params.get(name)).is_some_and(|given| {
                        let ids: Vec<&Value> = match given {
                            Value::Array(items) => items.iter().collect(),
                            other => vec![other],
                        };
                        !ids.is_empty() && ids.iter().all(|id| id.as_str().is_some_and(|text| !text.is_empty() && text.parse::<i64>().is_err()))
                    }));
            if !names_part {
                return Err(refused(if at_part.is_some() { at_member } else { target_member }));
            }
        }
        let mut ready = bare;
        if let Some(fields) = ready.as_object_mut() {
            fields.remove("on");
            fields.insert("params".into(), Value::Object(planned.params));
        }
        out.push(ready);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acts() -> HashMap<String, Acts> {
        let mut acts = HashMap::new();
        acts.insert(
            "shape.text".to_owned(),
            Acts::of(&json!({ "properties": { "id": { "type": "string", "x-khp-role": "targets" } }, "x-khp-reads": ["part"] })),
        );
        acts.insert("shape.upper".to_owned(), Acts::of(&json!({ "properties": { "ids": { "type": "array", "x-khp-role": "targets" } } })));
        acts.insert("format.mark".to_owned(), Acts::of(&json!({ "type": "object", "x-khp-reads": ["selection", "part"] })));
        acts.insert("text.append".to_owned(), Acts::of(&json!({ "properties": { "text": { "type": "string" } } })));
        acts
    }

    #[test]
    fn a_commands_schema_says_what_it_acts_on() {
        let declared = &acts()["shape.upper"];
        assert_eq!(declared.targets, Some(("ids".to_owned(), true)));
        assert_eq!(acts()["shape.text"].targets, Some(("id".to_owned(), false)));
        assert_eq!(acts()["format.mark"].reads, ["selection", "part"]);
        assert_eq!(Acts::of(&json!({ "type": "object" })), Acts::default());
    }

    #[test]
    fn on_fills_the_target_parameter_and_the_part_comes_from_at_or_the_target() {
        let target = json!({ "slide": 1 });
        let steps = [
            json!({ "command": "shape.text", "on": ["s2"], "params": { "text": "x" } }),
            json!({ "command": "shape.upper", "on": ["s1", "s2"], "at": { "part": { "slideId": 7 } } }),
            json!({ "command": "format.mark", "on": ["s3"] }),
        ];
        let planned = plan(&steps, Some(&target), &acts(), true, None).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned[0].params, Map::from_iter([("text".to_owned(), json!("x")), ("id".to_owned(), json!("s2"))]));
        assert_eq!(planned[0].set, Some(Map::from_iter([("part".to_owned(), target.clone())])));
        assert_eq!(planned[1].params["ids"], json!(["s1", "s2"]));
        assert_eq!(planned[1].set.as_ref().map(|set| set["part"].clone()), Some(json!({ "slideId": 7 })));
        assert_eq!(planned[2].set, Some(Map::from_iter([("on".to_owned(), json!(["s3"])), ("part".to_owned(), target)])));
        assert!(planned.iter().all(|step| step.go.is_none()));
        // Without hooks the part is gone to instead.
        let planned = plan(&steps[..2], Some(&json!({ "slide": 2 })), &acts(), false, None).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!((planned[0].set.clone(), planned[0].go.clone()), (None, Some(json!({ "slide": 2 }))));
    }

    #[test]
    fn on_that_cannot_be_honoured_is_refused_and_says_why() {
        let refused = |step: Value, hooks: bool| {
            plan(&[json!({ "command": "text.append", "params": { "text": "a" } }), step], None, &acts(), hooks, None)
                .err()
                .unwrap_or_else(|| panic!("refused"))
        };
        let both = refused(json!({ "command": "shape.text", "on": ["s1"], "params": { "id": "s1" } }), true);
        assert_eq!((both.code, both.index), (ErrorCode::InvalidParams, Some(1)));
        assert!(both.message.contains("`on` and `id`"), "{}", both.message);
        let many = refused(json!({ "command": "shape.text", "on": ["s1", "s2"] }), true);
        assert!(many.message.contains("one object"), "{}", many.message);
        let aimless = refused(json!({ "command": "text.append", "on": ["s1"] }), true);
        assert!(aimless.message.contains("acts on no object"), "{}", aimless.message);
        let selection = refused(json!({ "command": "format.mark", "on": ["s1"] }), false);
        assert_eq!(selection.code, ErrorCode::Unsupported);
        let time = refused(json!({ "command": "text.append", "at": { "time": 2.5 } }), false);
        assert_eq!(time.code, ErrorCode::Unsupported);
        for bad in [
            json!({ "command": "x", "on": [] }),
            json!({ "command": "x", "on": "s1" }),
            json!({ "command": "x", "as": 1 }),
            json!({ "command": "x", "at": { "part": { "slide": 1, "page": 1 } } }),
        ] {
            assert_eq!(refused(bad.clone(), true).code, ErrorCode::InvalidParams, "{bad}");
        }
    }

    /// A step named with `as` is used by a later step of the same run as `"$name"`, in `on` and in
    /// any value of its parameters; the name stands for the id the step answered (its `id`, the
    /// one id of its `ids`, else the one object it created). An unknown name, a name given twice,
    /// a name used before its step, and a malformed name are `invalid-params` at the step, with
    /// the names defined so far; a name whose step created several objects or none refuses the
    /// step that uses it.
    #[test]
    /// kition-table: a key may name an earlier step's object too (a record's cell by its field,
    /// `values: {"$field": 3}`): it becomes the object's id, as a value does, and a key naming no
    /// step before it is refused as a value would be.
    fn a_key_names_an_earlier_steps_object_too() {
        let steps = [
            json!({ "command": "text.append", "as": "field", "params": { "text": "x" } }),
            json!({ "command": "shape.text", "params": { "id": "shape:1", "values": { "$field": 3, "plain": 4 } } }),
        ];
        let planned = plan(&steps, None, &acts(), true, None).unwrap_or_else(|error| panic!("{}", error.message));
        let mut bound = Bound::default();
        bound.bind(0, &planned[0], Some(&json!({ "id": "field:7" })), None);
        let resolved = bound.resolve(1, &planned[1]).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(resolved.params["values"], json!({ "field:7": 3, "plain": 4 }));
        let unknown =
            plan(&[json!({ "command": "shape.text", "params": { "values": { "$nothing": 1 } } }), steps[0].clone()], None, &acts(), true, None)
                .err()
                .unwrap_or_else(|| panic!("refused"));
        assert!(unknown.message.contains("no step before it is named `nothing`"), "{}", unknown.message);
    }

    /// kition-cad (R11): a parameter of the wrong JSON type is refused with its one form to copy:
    /// the type, the parameter's description and an example, as the kit's own check words it.
    #[test]
    fn a_value_of_the_wrong_type_is_refused_with_the_form_to_copy() {
        let acts = Acts::of(&json!({ "type": "object", "properties": {
            "center": { "type": "object", "description": "The centre point, in drawing units", "examples": [{ "x": 0, "y": 0 }] },
            "radius": { "type": "number" }
        } }));
        let refused = acts.refuse_unknown("circle.add", Some(&json!({ "center": [0, 0] })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert!(
            refused.message.contains("`center` is [0,0]: expected an object (The centre point, in drawing units), for example {\"x\":0,\"y\":0}"),
            "{}",
            refused.message
        );
        let plain = acts.refuse_unknown("circle.add", Some(&json!({ "radius": "5" })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert!(plain.message.ends_with("expected a number"), "{}", plain.message);
    }

    #[test]
    fn a_step_uses_the_object_an_earlier_step_of_the_run_created_by_its_name() {
        let steps = [
            json!({ "command": "text.append", "as": "card", "params": { "text": "x" } }),
            json!({ "command": "shape.upper", "on": ["$card"] }),
            json!({ "command": "shape.text", "params": { "id": "$card", "text": "$card is plain text here?", "nested": [{ "to": "$card" }] } }),
        ];
        let planned = plan(&steps, None, &acts(), true, None).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned.iter().map(|step| step.name.clone()).collect::<Vec<_>>(), [Some("card".to_owned()), None, None]);
        assert_eq!(planned[1].params["ids"], json!(["$card"]), "`on` is written into the targets before the run");
        let mut bound = Bound::default();
        assert_eq!(bound.resolve(1, &planned[1]).map(|step| step.params).ok(), Some(planned[1].params.clone()), "nothing is bound yet");
        bound.bind(0, &planned[0], Some(&json!({ "id": "shape:7" })), None);
        let resolved = bound.resolve(1, &planned[1]).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(resolved.params["ids"], json!(["shape:7"]));
        let resolved = bound.resolve(2, &planned[2]).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(resolved.params["id"], "shape:7");
        assert_eq!(resolved.params["text"], "$card is plain text here?", "only a string that is exactly `$name` is a reference");
        assert_eq!(resolved.params["nested"], json!([{ "to": "shape:7" }]));

        // The id comes from `ids` with one id, else from the one object the step created.
        let named = Planned { name: Some("n".to_owned()), ..planned[0].clone() };
        let uses = Planned { params: Map::from_iter([("id".to_owned(), json!("$n"))]), ..planned[2].clone() };
        let bound_to = |result: Value, created: Option<Vec<Value>>| {
            let mut bound = Bound::default();
            bound.bind(0, &named, Some(&result), created);
            bound.resolve(1, &uses)
        };
        assert_eq!(bound_to(json!({ "ids": [12] }), None).map(|step| step.params["id"].clone()).ok(), Some(json!(12)));
        assert_eq!(bound_to(json!({}), Some(vec![json!("shape:9")])).map(|step| step.params["id"].clone()).ok(), Some(json!("shape:9")));
        let several = bound_to(json!({}), Some(vec![json!("a"), json!("b")])).err().unwrap_or_else(|| panic!("several objects bind no name"));
        assert_eq!((several.code, several.index), (ErrorCode::InvalidParams, Some(1)));
        assert!(several.message.contains("created 2 objects (`a`, `b`)") && several.message.contains("one object"), "{}", several.message);
        let none = bound_to(json!({ "ids": [1, 2] }), Some(Vec::new())).err().unwrap_or_else(|| panic!("no object binds no name"));
        assert!(none.message.contains("created no object"), "{}", none.message);

        let refused = |steps: &[Value]| plan(steps, None, &acts(), true, None).err().unwrap_or_else(|| panic!("refused: {steps:?}"));
        let unknown = refused(&[steps[0].clone(), json!({ "command": "shape.upper", "on": ["$cart"] })]);
        assert_eq!((unknown.code, unknown.index), (ErrorCode::InvalidParams, Some(1)));
        assert!(unknown.message.contains("no step before it is named `cart`") && unknown.message.contains("`card` (step 0)"), "{}", unknown.message);
        let early = refused(&[json!({ "command": "shape.text", "params": { "id": "$card" } }), steps[0].clone()]);
        assert_eq!(early.index, Some(0));
        assert!(early.message.contains("step 1, which runs later") && early.message.contains("no step before it has a name"), "{}", early.message);
        let own = refused(&[json!({ "command": "shape.text", "as": "me", "params": { "id": "$me" } })]);
        assert!(own.message.contains("this step's own name"), "{}", own.message);
        let twice = refused(&[steps[0].clone(), steps[0].clone()]);
        assert_eq!((twice.code, twice.index), (ErrorCode::InvalidParams, Some(1)));
        assert!(twice.message.contains("the name step 0 already has"), "{}", twice.message);
        for bad in [json!(1), json!(""), json!("2nd"), json!("a b"), json!("$a")] {
            let malformed = refused(&[json!({ "command": "text.append", "as": bad })]);
            assert_eq!(malformed.code, ErrorCode::InvalidParams, "{bad}");
        }
        // Without a named step, strings are plain values.
        let plain = plan(
            &[
                json!({ "command": "text.append", "params": { "text": "$5 and $card" } }),
                json!({ "command": "text.append", "params": { "text": "$card" } }),
            ],
            None,
            &acts(),
            true,
            None,
        );
        assert!(plain.is_ok_and(|planned| planned[1].params["text"] == "$card"));
    }

    /// The rule for `on`: it fills the command's declared `targets` when there is one
    /// (and then sets no selection, even for a command that also reads it: explicit ids else the
    /// selection, as the video kit's `clip.enable`); else it becomes the selection when the command
    /// reads it, and the step's other parameters go as given, an id parameter that is not the
    /// declared `targets` among them (the video kit's commands that take clips and items declare
    /// none); else it is refused. Giving both `on` and the declared `targets` parameter is refused,
    /// even with the same ids; no other parameter conflicts with `on`.
    #[test]
    fn on_fills_the_targets_else_the_selection_and_conflicts_only_with_the_targets_parameter() {
        let mut acts = acts();
        acts.insert(
            "clip.enable".to_owned(),
            Acts::of(&json!({ "properties": { "clips": { "type": "array", "x-khp-role": "targets" }, "on": { "type": "boolean" } }, "x-khp-reads": ["selection", "part"] })),
        );
        acts.insert(
            "clip.label".to_owned(),
            Acts::of(&json!({ "properties": { "clips": { "type": "array" }, "items": { "type": "array" } }, "x-khp-reads": ["selection"] })),
        );
        let planned = |step: Value| plan(&[step], None, &acts, true, None);
        let filled =
            planned(json!({ "command": "clip.enable", "on": [4, 5], "params": { "on": false } })).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(filled[0].params, Map::from_iter([("on".to_owned(), json!(false)), ("clips".to_owned(), json!([4, 5]))]));
        assert_eq!(filled[0].set, None, "the declared targets take the ids; the selection is not set");
        let selected =
            planned(json!({ "command": "clip.label", "on": [4], "params": { "items": [9] } })).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(selected[0].params["items"], json!([9]), "an id parameter that is not the declared targets goes as given");
        assert_eq!(selected[0].set, Some(Map::from_iter([("on".to_owned(), json!([4]))])), "`on` is the selection");
        for both in [
            json!({ "command": "clip.enable", "on": [4], "params": { "clips": [4] } }),
            json!({ "command": "clip.enable", "on": [4], "params": { "clips": [5] } }),
        ] {
            let refused = planned(both.clone()).err().unwrap_or_else(|| panic!("{both} refused"));
            assert_eq!(refused.code, ErrorCode::InvalidParams, "{both}");
            assert!(refused.message.contains("`on` and `clips`"), "{}", refused.message);
        }
        let aimless = planned(json!({ "command": "text.append", "on": [4] })).err().map(|error| error.code);
        assert_eq!(aimless, Some(ErrorCode::InvalidParams), "neither targets nor the selection");
    }

    /// `on` reaches a command in the id type its target parameter declares; a schema
    /// says which parameters name a place, whether the command depends on its target's position,
    /// and which parameters it takes, so one it does not take is refused in the kit's words.
    #[test]
    fn on_takes_the_declared_id_type_and_a_schema_says_places_position_and_parameters() {
        let mut acts = acts();
        let clip = Acts::of(&json!({
            "type": "object", "additionalProperties": false, "x-khp-position": "independent",
            "properties": { "clip": { "type": "integer", "x-khp-role": "targets" }, "track": { "type": "string", "x-khp-role": "place" }, "opacity": { "type": "number" } }
        }));
        assert_eq!((clip.id_type, clip.independent, clip.places.clone()), (Some("integer"), true, vec!["track".to_owned()]));
        acts.insert("clip.opacity".to_owned(), clip.clone());
        let many = Acts::of(&json!({ "properties": { "ids": { "type": "array", "items": { "type": "string" }, "x-khp-role": "targets" } } }));
        acts.insert("shape.many".to_owned(), many);
        let planned =
            plan(&[json!({ "command": "clip.opacity", "on": ["9"] }), json!({ "command": "shape.many", "on": [7, "s2"] })], None, &acts, true, None)
                .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned[0].params["clip"], json!(9), "a numeric string for an integer id");
        assert_eq!(planned[1].params["ids"], json!(["7", "s2"]), "a number for a string id");
        let refused =
            clip.refuse_unknown("clip.opacity", Some(&json!({ "clip": 9, "near": "3" })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(refused.code, ErrorCode::InvalidParams);
        assert!(refused.message.contains("`near`") && refused.message.contains("`opacity`"), "{}", refused.message);
        // An agent is told only what it is offered: a member kept for a person is neither listed
        // nor suggested, and the refusal ends with the one form, the kit's or the offered members.
        let refused = clip.refuse_unknown("clip.opacity", Some(&json!({ "trak": "a" })), &["track"], None).err().unwrap_or_else(|| panic!("refused"));
        assert!(!refused.message.contains("track"), "{}", refused.message);
        assert!(refused.message.ends_with("write it as clip.opacity {clip?, opacity?}"), "{}", refused.message);
        let refused = clip
            .refuse_unknown("clip.opacity", Some(&json!({ "alpha": 1 })), &["track"], Some("clip.opacity {clip, opacity: 0..1}"))
            .err()
            .unwrap_or_else(|| panic!("refused"));
        assert_eq!(
            refused.message,
            "`clip.opacity` has no parameter `alpha` (it takes `clip`, `opacity`); write it as clip.opacity {clip, opacity: 0..1}"
        );
        assert!(acts["shape.text"].refuse_unknown("shape.text", Some(&json!({ "anything": 1 })), &[], None).is_ok(), "an open schema takes any key");
    }

    /// What a parameter's schema states inside it (an id's pattern, a member's type) is checked
    /// before the guard, so a malformed value is never answered as a conflict; a member `on` may
    /// give, or a step's `"$name"`, is not counted. A type error names each type once.
    #[test]
    fn a_parameter_is_checked_whole_before_the_guard() {
        let format = Acts::of(&json!({ "type": "object", "properties": {
            "id": { "type": "string", "pattern": "^shape:", "x-khp-role": "targets" },
            "fill": { "type": "object", "properties": { "color": { "oneOf": [
                { "type": "object", "required": ["rgb"] }, { "type": "object", "required": ["theme"] }, { "type": "object", "required": ["auto"] }
            ] } } }
        } }));
        let malformed = format.schema_break("drawing.format", Some(&json!({ "id": "nope" }))).unwrap_or_else(|| panic!("broken"));
        assert!(malformed.contains("`id`"), "{malformed}");
        assert!(format.refuse_unknown("drawing.format", Some(&json!({ "id": "nope" })), &[], None).is_ok(), "the type fits: the kit says why");
        let deep = format.schema_break("drawing.format", Some(&json!({ "fill": { "color": "#FF0000" } }))).unwrap_or_else(|| panic!("broken"));
        assert!(deep.contains("/color"), "where inside: {deep}");
        assert!(format.schema_break("drawing.format", Some(&json!({ "fill": { "color": { "rgb": "#FF0000" } } }))).is_none());
        assert!(
            format.schema_break("drawing.format", Some(&json!({ "fill": { "color": "$shade" } }))).is_none(),
            "a step's name is the kit's to check"
        );
        let colour = json!({ "oneOf": [{ "type": "object" }, { "type": "object" }, { "type": "object" }] });
        assert_eq!(type_words(&colour), "an object");
        assert_eq!(type_words(&json!({ "oneOf": [{ "type": "integer" }, { "type": "string" }, { "type": "integer" }] })), "an integer or a string");
    }

    /// a target parameter's index spelling (`x-khp-index`) is a place: `on` refuses it
    /// and takes ids; the parameter itself takes it.
    #[test]
    fn on_refuses_a_declared_index_spelling() {
        let mut acts = acts();
        let layer = Acts::of(
            &json!({ "properties": { "layer": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "x-khp-role": "targets", "x-khp-index": "#" } } }),
        );
        assert_eq!(
            (layer.index_of(&json!("#3")), layer.index_of(&json!("#x")), layer.index_of(&json!(3)), layer.index_of(&json!("#0"))),
            (Some(2), None, None, None)
        );
        acts.insert("prop.set".to_owned(), layer);
        let refused = plan(&[json!({ "command": "prop.set", "on": ["#3"] })], None, &acts, true, None).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(refused.code, ErrorCode::InvalidParams);
        assert!(refused.message.contains("`#3`") && refused.message.contains("params.layer"), "{}", refused.message);
        assert!(plan(&[json!({ "command": "prop.set", "on": [7] })], None, &acts, true, None).is_ok());
        assert!(plan(&[json!({ "command": "prop.set", "params": { "layer": "#3" } })], None, &acts, true, None).is_ok());
        assert!(acts["shape.text"].index_of(&json!("#3")).is_none(), "no spelling declared: an id");
    }

    /// A kit that names parts by id (`agent.partIds`) takes `{id: "slide:257"}` alone: a place
    /// (`{slide: 3}`), a bare number or an id without its type is refused, saying the one form.
    #[test]
    fn a_kit_that_names_parts_by_id_takes_the_id_alone() {
        let by_id: Option<&[&str]> = Some(&["id", "slide"]);
        assert!(check_part(&json!({ "id": "slide:257" }), "target", by_id).is_ok());
        for refused in [json!({ "slide": 3 }), json!({ "slideId": 257 }), json!({ "id": 257 }), json!({ "id": "257" }), json!({ "id": "slide:" })] {
            let error = check_part(&refused, "target", by_id).err().unwrap_or_else(|| panic!("{refused} refused"));
            assert!(error.message.contains("slide:<id>"), "{refused}: {}", error.message);
        }
        let planned = plan(&[json!({ "command": "text.append", "at": { "part": { "id": "page:p12" } } })], None, &acts(), true, by_id)
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned[0].set.as_ref().and_then(|set| set.get("part")), Some(&json!({ "id": "page:p12" })));
        assert!(is_typed_id("sheet:2") && !is_typed_id("Sheet:2") && !is_typed_id("2"));
    }

    /// A range inside an object (`{para, start, end}`) in `on` is selected for a command that acts
    /// on the selection, and never fills an id parameter.
    #[test]
    fn on_takes_a_range_for_a_command_on_the_selection_only() {
        let range = json!({ "para": "para:12", "start": 0, "end": 5 });
        let planned = plan(&[json!({ "command": "format.mark", "on": [range.clone()] })], None, &acts(), true, None)
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned[0].set.as_ref().and_then(|set| set.get("on")), Some(&json!([range.clone()])));
        let refused =
            plan(&[json!({ "command": "shape.text", "on": [range] })], None, &acts(), true, None).err().unwrap_or_else(|| panic!("refused"));
        assert!(refused.message.contains("params.id"), "{}", refused.message);
    }

    #[test]
    fn names_in_other_parameters_keep_names_that_look_like_target_indexes() {
        let acts = Acts::of(&json!({ "properties": {
            "object": { "type": "string", "x-khp-role": "targets", "x-khp-index": "#", "x-khp-name": "name", "x-khp-types": ["Object"] },
            "material": { "type": "string", "x-khp-role": "object", "x-khp-name": "name", "x-khp-types": ["Material"] },
            "rules": { "type": "array", "items": { "type": "object", "properties": {
                "source": { "type": "string", "x-khp-name": "name", "x-khp-types": ["Material"] }
            } } }
        } }));
        let names = acts.named_values(&json!({ "object": "#2", "material": "#3", "rules": [{ "source": "#4" }] }));
        assert_eq!(
            names,
            vec![
                ("#3".to_owned(), "name".to_owned(), Some(vec!["Material".to_owned()])),
                ("#4".to_owned(), "name".to_owned(), Some(vec!["Material".to_owned()]))
            ]
        );
    }

    #[test]
    fn name_union_does_not_treat_point_coordinates_as_object_ids() {
        let acts = Acts::of(&json!({"properties":{"focus":{
            "oneOf":[{"type":"string"},{"type":"integer"},{"type":"array","items":{"type":"number"}},{"type":"object","properties":{"x":{"type":"number"}}}],
            "x-khp-name":"name","x-khp-role":"object","x-khp-types":["Node"]
        }}}));
        for value in [json!([1, 2, 3]), json!({"x":1})] {
            let mut ids = std::collections::BTreeSet::new();
            acts.nested_ids("focus", &value, &mut ids);
            assert!(ids.is_empty());
            assert!(acts.named_values(&json!({"focus":value})).is_empty());
        }
        assert!(acts.names_objects("focus"));
        assert_eq!(acts.named_values(&json!({"focus":"Box"}))[0].0, "Box");
    }

    #[test]
    fn a_kit_s_declared_part_nouns_are_its_parts_and_pass_through() {
        let parts: Option<&[&str]> = Some(&["sequence", "comp"]);
        for part in [json!({ "sequence": 2 }), json!({ "sequence": "seq-9" }), json!({ "comp": 0 })] {
            assert!(check_part(&part, "target", parts).is_ok(), "{part}");
        }
        let unknown = check_part(&json!({ "slide": 1 }), "at.part", parts).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(unknown.code, ErrorCode::InvalidParams);
        assert!(unknown.message.contains("`slide`") && unknown.message.contains("`sequence` or `comp`"), "{}", unknown.message);
        for bad in [json!({ "sequence": true }), json!({ "sequence": "" }), json!({ "sequence": 1, "comp": 1 }), json!({})] {
            assert_eq!(check_part(&bad, "target", parts).err().map(|error| error.code), Some(ErrorCode::InvalidParams), "{bad}");
        }
        let target = json!({ "sequence": "seq-9" });
        let planned =
            plan(&[json!({ "command": "text.append" })], Some(&target), &acts(), true, parts).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(planned[0].set, Some(Map::from_iter([("part".to_owned(), target.clone())])), "the part goes to the kit unchanged");
        let without_hooks = plan(&[json!({ "command": "text.append" })], Some(&target), &acts(), false, parts).err().map(|error| error.code);
        assert_eq!(without_hooks, Some(ErrorCode::Unsupported), "only context.set reaches a declared part");
        assert!(check_part(&json!({ "sequence": 1 }), "target", None).is_err(), "a kit that declares none keeps slides and pages");
    }

    #[test]
    fn a_run_in_an_open_editor_takes_the_context_its_steps_name_themselves() {
        let mut acts = acts();
        acts.insert(
            "drawing.describe".to_owned(),
            Acts::of(&json!({ "properties": { "ids": { "type": "array", "x-khp-role": "targets", "x-khp-part": "ids" } }, "x-khp-reads": ["part"] })),
        );
        // `on` goes into the command's target parameter, and a part the ids name is not needed.
        let steps = [json!({ "command": "drawing.describe", "on": ["shape:ab12"], "params": {} })];
        let ready = in_editor(&json!({ "target": { "slide": 1 } }), &steps, &acts, "a.x", "X").unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(ready, [json!({ "command": "drawing.describe", "params": { "ids": ["shape:ab12"] } })]);
        let one = in_editor(&json!({}), &[json!({ "command": "shape.text", "on": ["s1"], "as": "t" })], &acts, "a.x", "X")
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(one, [json!({ "command": "shape.text", "params": { "id": "s1" }, "as": "t" })]);
        // Steps that name no context pass as they are.
        let plain = [json!({ "command": "text.append", "params": { "text": "!" } })];
        assert_eq!(in_editor(&json!({}), &plain, &acts, "a.x", "X").ok(), Some(plain.to_vec()));
        // Context the editor would have to set is refused, naming what cannot be honoured.
        let refusal = |input: Value, step: Value| in_editor(&input, &[step], &acts, "a.x", "X").err().map(|error| (error.code, error.message));
        let refused = |input: Value, step: Value, member: &str| {
            let (code, message) = refusal(input, step).unwrap_or_else(|| panic!("refused"));
            assert_eq!(code, ErrorCode::Unsupported, "{message}");
            assert!(message.starts_with(member) && message.contains("open in its X editor"), "{message}");
        };
        refused(json!({ "target": { "slide": 1 } }), json!({ "command": "text.append" }), "`target`");
        refused(json!({ "target": { "slide": 1 } }), json!({ "command": "shape.text", "on": [7] }), "`target`");
        refused(json!({}), json!({ "command": "format.mark", "on": ["s1"] }), "a step's `on`");
        refused(json!({}), json!({ "command": "unknown.command", "on": ["s1"] }), "a step's `on`");
        refused(json!({}), json!({ "command": "drawing.describe", "on": ["shape:ab12"], "at": { "time": 1 } }), "a step's `at`");
        refused(json!({}), json!({ "command": "text.append", "at": { "part": { "slide": 2 } } }), "a step's `at`");
        // A mistake in the step itself is said as a headless run says it.
        let (_, both) =
            refusal(json!({}), json!({ "command": "shape.text", "on": ["s1"], "params": { "id": "s2" } })).unwrap_or_else(|| panic!("refused"));
        assert!(both.contains("give the ids once"), "{both}");
    }

    #[test]
    fn a_run_in_an_open_editor_names_the_context_it_cannot_honour() {
        let steps = [json!({ "command": "a" })];
        assert!(refuse_in_editor(&json!({}), &steps, "a.x", "X").is_ok());
        let refused = refuse_in_editor(&json!({ "target": { "slide": 1 } }), &steps, "a.x", "X").err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert!(refused.message.contains("`target`") && refused.message.contains("open in its X editor"), "{}", refused.message);
    }

    #[test]
    fn a_file_name_with_a_space_is_a_path() {
        let step = |params: Value| any_path(&[json!({ "command": "media.add", "params": params })]);
        for name in ["photo.png", "team photo.png", "Q3 plan (final).docx", "a/b", "~", "foto do time \u{e9}.png"] {
            assert!(step(json!({ "path": name })) && step(json!({ "paths": [{ "path": name }] })), "{name}");
        }
        for text in ["team photo", "The plan is ready.", "v2", ""] {
            assert!(!step(json!({ "text": text })), "{text}");
        }
    }
}
