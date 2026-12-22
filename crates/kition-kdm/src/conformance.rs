// Copied from kition-sdk crates/kition-kdm/src/conformance.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A document's content checked against its schema and the shared types' definitions (`KitModel`
//! M31): every object's type is declared, every field holds its kind of value, and every
//! described `json` value, `map` entry and mark value has the described shape. A kit's
//! conformance run checks every `content.json` it writes this way
//! ([`crate::testing::conformance`]); `check-schema <schema.json> --content <content.json>` does
//! the same for a file.
//!
//! The descriptions are read as follows:
//!
//! - A description says one kind of value: its `kind`, or what its other keys imply
//!   ([`NumberLimits::implied_kind`]): a number for a `unit` or numeric limits (1.1), any value
//!   when it says nothing (`{}`).
//! - A member is required unless it is `optional` or has a `default`.
//! - A description that lists `members` is closed: a member it does not name is reported, unless
//!   it lists `*`, which describes every member and admits any name. A `json` field described by
//!   `type` and `members` takes both: the type's members and the field's own (a kit's member beside
//!   a shared type, such as an asset reference's pixel size).
//! - `type` names a shared type or a part of one, defined in [`SharedTypes`]; `variants` pick one
//!   shape by `tag`, by the one member an object holds, or by an array's first item; `oneOf` picks
//!   an alternative by the value's kind.
//!
//! Units are not checked (a unit is documentation), a field left out is not reported (an object
//! reads it as empty, M5), and the kit's own semantic rules stay the kit's.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Number, Value};

use crate::schema::{FieldDef, FieldKind, NumberLimits, SHARED_TYPES, Schema, UNITS, ValueKind, bad_member, unportable};
use crate::{KdmError, KdmState, Result};

/// The published definitions of every shared type (`schemas/shared-types.json`), generated from
/// the types' own descriptions in kition-kdm and kition-office-core.
const PUBLISHED: &str = include_str!("../../../contracts/kit/shared-types.json");

/// The version of the shared types document's format.
pub const SHARED_TYPES_FORMAT: u32 = 1;

/// The shared types' definitions by name: the names of [`SHARED_TYPES`] and their parts
/// (`office.Chart.Series`), each a description in the language a schema's members use (M31).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedTypes {
    types: BTreeMap<String, NumberLimits>,
}

impl SharedTypes {
    /// The definitions `schemas/shared-types.json` publishes.
    pub fn published() -> Result<SharedTypes> {
        SharedTypes::parse(PUBLISHED)
    }

    /// Reads a shared types document: `{ "format": 1, "description"?, "types": { name: description } }`.
    /// Refused (`KdmError::Schema`) when a description is malformed or names a type the document
    /// does not define.
    pub fn parse(json: &str) -> Result<SharedTypes> {
        let document: Value = serde_json::from_str(json).map_err(|error| KdmError::Schema(error.to_string()))?;
        let format = document.get("format").and_then(Value::as_u64);
        if format != Some(u64::from(SHARED_TYPES_FORMAT)) {
            return Err(KdmError::Schema(format!("a shared types document has `\"format\": {SHARED_TYPES_FORMAT}`")));
        }
        if let Some(key) =
            document.as_object().into_iter().flat_map(Map::keys).find(|key| !matches!(key.as_str(), "format" | "description" | "types"))
        {
            return Err(KdmError::Schema(format!("a shared types document has no member `{key}`")));
        }
        let types = document.get("types").cloned().unwrap_or(Value::Null);
        let types: BTreeMap<String, NumberLimits> = serde_json::from_value(types).map_err(|error| KdmError::Schema(error.to_string()))?;
        SharedTypes::new(types)
    }

    /// The definitions given, checked as [`SharedTypes::parse`] checks a document's.
    pub fn new(types: BTreeMap<String, NumberLimits>) -> Result<SharedTypes> {
        let known = |name: &str| types.contains_key(name);
        // The shared types use M29's units only; a kit's own units are its schema's.
        let units = |unit: &str| UNITS.contains(&unit);
        for (name, def) in &types {
            if let Some(reason) = bad_member(def, &known, &units) {
                return Err(KdmError::Schema(format!("shared type `{name}`: {reason}")));
            }
        }
        Ok(SharedTypes { types })
    }

    /// The definition of `name`.
    pub fn get(&self, name: &str) -> Option<&NumberLimits> {
        self.types.get(name)
    }

    /// Every definition, by name.
    pub fn types(&self) -> &BTreeMap<String, NumberLimits> {
        &self.types
    }

    /// The names of [`SHARED_TYPES`] the definitions lack.
    pub fn missing(&self) -> Vec<&'static str> {
        SHARED_TYPES.iter().copied().filter(|name| !self.types.contains_key(*name)).collect()
    }

    /// Every `type` a schema names (at any depth of a field's description, a member, an entry, a
    /// mark or a definition) that neither these definitions nor the schema's own
    /// ([`Schema::definitions`]) define, as `Type.field: name` and `definitions.Name: name`, in
    /// order.
    pub fn unresolved(&self, schema: &Schema) -> Vec<String> {
        let mut out = Vec::new();
        let missing = |names: BTreeSet<String>| -> Vec<String> {
            names.into_iter().filter(|name| !self.types.contains_key(name) && !schema.definitions.contains_key(name)).collect()
        };
        for (ty, def) in &schema.types {
            for (name, field) in &def.fields {
                let mut names = BTreeSet::new();
                for value_type in [&field.value_type, &field.entries_type].into_iter().flatten() {
                    names.insert(value_type.clone());
                }
                for member in field.members.values().chain(field.entries.values()).chain(field.prefixes.values()) {
                    type_names(member, &mut names);
                }
                type_names(&field.value_description(), &mut names);
                for mark in field.marks.values() {
                    type_names(&mark.value_description(), &mut names);
                }
                out.extend(missing(names).into_iter().map(|missing| format!("{ty}.{name}: {missing}")));
            }
        }
        for (name, def) in &schema.definitions {
            let mut names = BTreeSet::new();
            type_names(def, &mut names);
            out.extend(missing(names).into_iter().map(|missing| format!("definitions.{name}: {missing}")));
        }
        out
    }

    /// What is wrong with `value` as `description` describes it: each violation's path into the
    /// value (`stops[0].color.rgb`, empty for the value itself) and what is wrong.
    pub fn check(&self, description: &NumberLimits, value: &Value) -> Vec<(String, String)> {
        let mut checker = Checker { types: self, local: &NO_DEFINITIONS, out: Vec::new() };
        checker.check(value, &[description], "");
        told(checker.out)
    }

    /// [`SharedTypes::check`] against the definition of the shared type `name`.
    pub fn check_type(&self, name: &str, value: &Value) -> Vec<(String, String)> {
        self.check(&NumberLimits { value_type: Some(name.to_owned()), ..NumberLimits::default() }, value)
    }
}

/// The definitions of the KDM's own shared types: `kdm.AssetRef`, `kdm.Color`, `kdm.CommentAnchor`,
/// `kdm.CommentMentions`, `kdm.Link`, `kdm.Tick`, the timeline's `kdm.FrameRate`, `kdm.TimeRange`, `kdm.Easing` and
/// `kdm.Keys`, music's `kdm.Beat` and `kdm.MusicMap`, and the words of `kdm.BlendMode` and `kdm.ColorSpace`.
pub fn kdm_type_definitions() -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("kdm.AssetRef".into(), crate::asset::AssetRef::definition());
    out.extend(crate::color::Color::definitions());
    out.insert("kdm.Tick".into(), crate::tick::Tick::definition());
    out.insert("kdm.Beat".into(), crate::beat::Beat::definition());
    out.insert("kdm.MusicMap".into(), crate::music_map::MusicMap::definition());
    out.insert("kdm.FrameRate".into(), crate::time::FrameRate::definition());
    out.insert("kdm.TimeRange".into(), crate::time::TimeRange::definition());
    out.insert("kdm.Easing".into(), crate::time::Easing::definition());
    out.insert("kdm.Keys".into(), crate::time::Key::definition());
    out.insert(crate::words::BLEND_MODE_TYPE.into(), crate::words::blend_mode_definition());
    out.insert(crate::words::COLOR_SPACE_TYPE.into(), crate::words::color_space_definition());
    out.insert("kdm.CommentAnchor".into(), crate::comment::CommentAnchor::definition());
    out.insert(crate::comment::COMMENT_MENTIONS_TYPE.into(), crate::comment::CommentMention::definition());
    out.insert("kdm.Link".into(), crate::link::Link::definition());
    out
}

/// The shared types document (`schemas/shared-types.json`) holding the KDM's own definitions and
/// `more` (the sets' types, such as kition-office-core's `office.*`), written with two-space
/// indentation and every object's keys sorted, ending with a newline.
pub fn shared_types_document(more: Map<String, Value>) -> String {
    let mut types = kdm_type_definitions();
    types.extend(more);
    let document = serde_json::json!({
        "format": SHARED_TYPES_FORMAT,
        "description": "The shared types a Kition document stores (KitModel M31): each one's members, units, words and nested types, in the description language a kit's model/schema.json uses for its json, map and mark values. Generated by `cargo run -p kition-office-core --example shared-types`; do not edit.",
        "types": Value::Object(types),
    });
    let mut text = serde_json::to_string_pretty(&sorted(document)).unwrap_or_default();
    text.push('\n');
    text
}

/// `value` with every object's keys in order, whatever the JSON map keeps.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let entries: BTreeMap<String, Value> = map.into_iter().map(|(key, value)| (key, sorted(value))).collect();
            Value::Object(entries.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// Every `type` named in `def`, at any depth.
fn type_names(def: &NumberLimits, out: &mut BTreeSet<String>) {
    if let Some(name) = &def.value_type {
        out.insert(name.clone());
    }
    for nested in def
        .members
        .values()
        .chain(def.prefixes.values())
        .chain(def.variants.values())
        .chain(def.items.as_deref())
        .chain(&def.tuple)
        .chain(&def.one_of)
    {
        type_names(nested, out);
    }
}

/// What a [`Violation`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViolationKind {
    /// A type, a field or a mark the schema does not declare. A reader keeps it as it is (content
    /// encoding C9), so it is no fault of a document: a newer version of the kit may have written
    /// it.
    Undeclared,
    /// What a declared field of a declared type stores, which the schema does not allow
    /// ([`KdmState::invalid_values`]).
    Value,
    /// The schema's own: a description naming a type nobody defines, or types in a loop.
    Schema,
}

/// One way a document's content departs from its schema: the object, the field (empty for the
/// object itself), the path into the field's value (`look.fill.gradient.stops[0]`, empty for the
/// whole value), what kind of departure it is and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    pub object: String,
    pub field: String,
    pub path: String,
    pub kind: ViolationKind,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.object)?;
        if !self.field.is_empty() {
            write!(f, " {}", self.field)?;
        }
        match self.path.chars().next() {
            None => {}
            Some('[') => write!(f, "{}", self.path)?,
            Some(_) => write!(f, ".{}", self.path)?,
        }
        write!(f, ": {}", self.message)
    }
}

/// Checks a document's content (`content.json`, a snapshot, or the state a KDM state holds as
/// [`KdmState::state_json`] answers it: a JSON object whose `objects` are the object table)
/// against `schema` and `shared`. Every violation is reported, in object, field and path order.
pub fn validate_content(schema: &Schema, shared: &SharedTypes, content: &Value) -> Vec<Violation> {
    match content.get("objects").and_then(Value::as_object) {
        Some(objects) => validate_objects(schema, shared, objects),
        None => vec![Violation {
            object: String::new(),
            field: String::new(),
            path: String::new(),
            kind: ViolationKind::Value,
            message: "the content has no `objects`".into(),
        }],
    }
}

/// [`validate_content`] for an object table, `{ "<id>": { "$type": "...", <field>: <value> } }`.
pub fn validate_objects(schema: &Schema, shared: &SharedTypes, objects: &Map<String, Value>) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut ids: Vec<&String> = objects.keys().collect();
    ids.sort();
    for id in ids {
        let Some(object) = objects.get(id) else { continue };
        let report = |out: &mut Vec<Violation>, field: &str, kind: ViolationKind, path: String, message: String| {
            out.push(Violation { object: id.clone(), field: field.to_owned(), path, kind, message });
        };
        let Some(fields) = object.as_object() else {
            report(&mut out, "", ViolationKind::Value, String::new(), "an object is a JSON object".into());
            continue;
        };
        let Some(ty) = fields.get("$type").and_then(Value::as_str) else {
            report(&mut out, "", ViolationKind::Value, String::new(), "the object has no `$type`".into());
            continue;
        };
        let Some(def) = schema.types.get(ty) else {
            report(&mut out, "", ViolationKind::Undeclared, String::new(), format!("type `{ty}` is not declared"));
            continue;
        };
        let mut names: Vec<&String> = fields.keys().filter(|name| name.as_str() != "$type").collect();
        names.sort();
        for name in names {
            let Some(value) = fields.get(name) else { continue };
            let Some(field) = def.fields.get(name) else {
                report(&mut out, name, ViolationKind::Undeclared, String::new(), format!("`{ty}` declares no field `{name}`"));
                continue;
            };
            for fault in FieldCheck::of(field).faults(shared, &schema.definitions, value) {
                report(&mut out, name, fault.kind, fault.path, fault.message);
            }
        }
    }
    out
}

/// The published shared types ([`SharedTypes::published`]), read once; `None` when the published
/// document cannot be read (it is part of this crate, so a build where it cannot is broken).
pub fn published_shared_types() -> Option<&'static SharedTypes> {
    static PUBLISHED_TYPES: std::sync::OnceLock<Option<SharedTypes>> = std::sync::OnceLock::new();
    PUBLISHED_TYPES.get_or_init(|| SharedTypes::published().ok()).as_ref()
}

/// What is wrong with `value` as the value of `ty`'s register `field`, as [`validate_content`]
/// checks it in a document: each violation's path into the value (empty for the value itself) and
/// what is wrong. Nothing for a field `ty` does not declare (the caller refuses that), for `null`,
/// and for what the schema leaves open: a `json` field without a `type`, `members` or a
/// description of its value, or a description that lists no members (any member then fits).
pub fn field_violations(schema: &Schema, shared: &SharedTypes, ty: &str, field: &str, value: &Value) -> Vec<(String, String)> {
    match schema.types.get(ty).and_then(|def| def.fields.get(field)) {
        Some(def) => told(FieldCheck::of(def).faults(shared, &schema.definitions, value)),
        None => Vec::new(),
    }
}

/// What is wrong with `value` as the value of mark `key` of `ty`'s text `field`: nothing for a mark
/// the field does not declare (the caller refuses that) or one that says nothing of its value.
pub fn mark_violations(schema: &Schema, shared: &SharedTypes, ty: &str, field: &str, key: &str, value: &Value) -> Vec<(String, String)> {
    let Some(mark) = schema.types.get(ty).and_then(|def| def.fields.get(field)).and_then(|def| def.marks.get(key)) else { return Vec::new() };
    if !mark.is_described() || value.is_null() {
        return Vec::new();
    }
    let description = mark.value_description();
    let mut checker = Checker { types: shared, local: &schema.definitions, out: Vec::new() };
    checker.check(value, &[&description], "");
    told(checker.out)
}

/// The form `ty`'s `field` declares at `path` inside its value (`""` the value itself, `top`,
/// `stops[0].color`), in words for an error: the shared type it names and its members, the members
/// a description lists (`{top, bottom, inside?, outside?}`, `?` after an optional one), its words,
/// or its kind. `None` when nothing is declared there.
pub fn declared_form(schema: &Schema, shared: &SharedTypes, ty: &str, field: &str, path: &str) -> Option<String> {
    let def = schema.types.get(ty)?.fields.get(field)?;
    let mut owned: Vec<NumberLimits> = Vec::new();
    match def.kind {
        FieldKind::Json => {
            if let Some(name) = &def.value_type {
                owned.push(NumberLimits { value_type: Some(name.clone()), ..NumberLimits::default() });
            }
            if !def.members.is_empty() {
                owned.push(nest(&def.members));
            }
            let mut whole = def.value_description();
            if def.value_type.is_some() {
                whole.unit = None;
            }
            if whole.says_what() {
                owned.push(whole);
            }
        }
        FieldKind::Map => {
            let mut members = BTreeMap::new();
            if let Some(name) = &def.value_type {
                members.insert("*".to_owned(), NumberLimits { value_type: Some(name.clone()), ..NumberLimits::default() });
            }
            owned.push(NumberLimits { members, ..NumberLimits::default() });
            if !def.entries.is_empty() || !def.prefixes.is_empty() {
                owned.push(NumberLimits { members: def.entries.clone(), prefixes: def.prefixes.clone(), ..NumberLimits::default() });
            }
            if let Some(name) = &def.entries_type {
                owned.push(NumberLimits { value_type: Some(name.clone()), ..NumberLimits::default() });
            }
            if !def.members.is_empty() {
                owned.push(nest(&def.members));
            }
        }
        FieldKind::Enum => return Some(format!("one of {}", word_list(&def.values))),
        FieldKind::String | FieldKind::Ref => return Some("a string".into()),
        FieldKind::Number => return Some("a number".into()),
        FieldKind::Integer => return Some("an integer".into()),
        FieldKind::Boolean => return Some("a boolean".into()),
        FieldKind::Blob => return Some("an asset reference".into()),
        FieldKind::Text | FieldKind::List | FieldKind::Tree => return None,
    }
    let checker = Checker { types: shared, local: &schema.definitions, out: Vec::new() };
    let mut level: Vec<&NumberLimits> = owned.iter().collect();
    for step in path_steps(path) {
        let expanded = checker.resolve(&level);
        let mut next: Vec<&NumberLimits> = Vec::new();
        for def in expanded {
            match &step {
                PathStep::Member(name) => {
                    next.extend(def.members.get(name.as_str()));
                    next.extend(def.members.get("*"));
                    let longest = def.prefixes.keys().filter(|prefix| name.starts_with(prefix.as_str())).map(String::len).max();
                    next.extend(def.prefixes.iter().filter(|(prefix, _)| Some(prefix.len()) == longest).map(|(_, member)| member));
                }
                PathStep::Item(index) => {
                    next.extend(def.items.as_deref());
                    next.extend(def.tuple.get(*index));
                }
            }
        }
        level = next;
    }
    let level = checker.resolve(&level);
    if level.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let named: Vec<&str> = level.iter().filter_map(|def| def.value_type.as_deref()).collect();
    if let Some(name) = named.first() {
        parts.push(format!("a `{name}`"));
    }
    let mut members: Vec<String> = Vec::new();
    for def in &level {
        for (name, member) in &def.members {
            let shown = if name == "*" {
                "<any name>".to_owned()
            } else if member.optional || member.default.is_some() {
                format!("{name}?")
            } else {
                name.clone()
            };
            if !members.contains(&shown) {
                members.push(shown);
            }
        }
    }
    if !members.is_empty() {
        parts.push(format!("an object {{{}}}", members.join(", ")));
    }
    if let Some(def) = level.iter().find(|def| !def.values.is_empty()) {
        parts.push(format!("one of {}", word_list(&def.values)));
    }
    if parts.is_empty()
        && let Some(kind) = level.iter().find_map(|def| checker.kind_of(def))
    {
        parts.push(article(kind.as_str()));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The part of `value` at `path` (`stops[0].color`, as a violation names it); `value` for `""`.
pub fn value_at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    let mut at = value;
    for step in path_steps(path) {
        at = match step {
            PathStep::Member(name) => at.get(name.as_str())?,
            PathStep::Item(index) => at.get(index)?,
        };
    }
    Some(at)
}

/// One step of a path into a value: a member, or an array's item.
enum PathStep {
    Member(String),
    Item(usize),
}

/// `stops[0].color` as its steps: a name between dots is a member (a map's key `0` too), `[n]` an
/// item.
fn path_steps(path: &str) -> Vec<PathStep> {
    let mut out = Vec::new();
    for segment in path.split('.').filter(|segment| !segment.is_empty()) {
        let (name, rest) = segment.split_once('[').map_or((segment, ""), |(name, rest)| (name, rest));
        if !name.is_empty() {
            out.push(PathStep::Member(name.to_owned()));
        }
        for index in rest.split('[') {
            if let Ok(index) = index.trim_end_matches(']').parse::<usize>() {
                out.push(PathStep::Item(index));
            }
        }
    }
    out
}

/// No definitions of a schema's own, for a check against the shared types alone.
static NO_DEFINITIONS: BTreeMap<String, NumberLimits> = BTreeMap::new();

/// One thing [`Checker`] finds: its path into the value, what kind of departure it is, what is
/// wrong, and, for a number outside the field's limits, what the field takes in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fault {
    pub(crate) path: String,
    pub(crate) kind: ViolationKind,
    pub(crate) message: String,
    pub(crate) expects: Option<String>,
}

/// What is wrong, as a path and a message.
fn told(faults: Vec<Fault>) -> Vec<(String, String)> {
    faults.into_iter().map(|fault| (fault.path, fault.message)).collect()
}

/// The descriptions a field's values are checked against, built once for all of them.
pub(crate) struct FieldCheck<'s> {
    pub(crate) field: &'s FieldDef,
    /// Of a `json` value or a whole `map`.
    descriptions: Vec<NumberLimits>,
    /// Of the marks of a text that say something of their value.
    marks: BTreeMap<&'s str, NumberLimits>,
}

impl<'s> FieldCheck<'s> {
    pub(crate) fn of(field: &'s FieldDef) -> Self {
        let mut descriptions: Vec<NumberLimits> = Vec::new();
        let named = |name: &String| NumberLimits { value_type: Some(name.clone()), ..NumberLimits::default() };
        match field.kind {
            FieldKind::Json => {
                descriptions.extend(field.value_type.as_ref().map(named));
                if !field.members.is_empty() {
                    descriptions.push(nest(&field.members));
                }
                let mut whole = field.value_description();
                if field.value_type.is_some() {
                    // A `unit` beside a `type` is that of the numbers the type holds, not a number's.
                    whole.unit = None;
                }
                if whole.says_what() {
                    descriptions.push(whole);
                }
            }
            FieldKind::Map => {
                if let Some(name) = &field.value_type {
                    descriptions.push(NumberLimits { members: BTreeMap::from([("*".to_owned(), named(name))]), ..NumberLimits::default() });
                }
                if !field.entries.is_empty() || !field.prefixes.is_empty() {
                    descriptions.push(NumberLimits { members: field.entries.clone(), prefixes: field.prefixes.clone(), ..NumberLimits::default() });
                }
                descriptions.extend(field.entries_type.as_ref().map(named));
                if !field.members.is_empty() {
                    descriptions.push(nest(&field.members));
                }
            }
            _ => {}
        }
        let marks = field.marks.iter().filter(|(_, mark)| mark.is_described()).map(|(key, mark)| (key.as_str(), mark.value_description())).collect();
        Self { field, descriptions, marks }
    }

    /// Whether any value the store holds in such a field is allowed: a list, a tree, a text whose
    /// marks say nothing of their values, a `json` or `map` field that describes nothing. (Its
    /// shape is checked when the content is read, C16.)
    pub(crate) fn takes_anything(&self) -> bool {
        match self.field.kind {
            FieldKind::List | FieldKind::Tree => true,
            FieldKind::Text => self.marks.is_empty(),
            FieldKind::Json => self.descriptions.is_empty() && !self.has_limits(),
            FieldKind::Map => self.descriptions.is_empty(),
            _ => false,
        }
    }

    fn has_limits(&self) -> bool {
        self.field.minimum.is_some() || self.field.maximum.is_some() || self.field.multiple_of.is_some()
    }

    /// Whether each entry of a `map` is checked by itself, so a large map can be checked a part at
    /// a time: no description asks for an entry, or reads the map as a whole.
    pub(crate) fn entry_by_entry(&self) -> bool {
        self.descriptions.iter().all(|def| {
            *def == NumberLimits { members: def.members.clone(), prefixes: def.prefixes.clone(), ..NumberLimits::default() }
                && def.members.iter().all(|(name, member)| name == "*" || member.optional || member.default.is_some())
        })
    }

    /// What the field's number may be, in words.
    fn number(&self) -> String {
        let kind = if self.field.kind == FieldKind::Integer { "an integer" } else { "a number" };
        let limits = limits_words(self.field.minimum.as_ref(), self.field.maximum.as_ref(), self.field.multiple_of.as_ref());
        if limits.is_empty() { format!("expects {kind}") } else { format!("expects {kind}, {limits}") }
    }

    /// The faults of the field's `value`, the schema's own definitions `local` beside the shared
    /// types.
    pub(crate) fn faults(&self, shared: &SharedTypes, local: &BTreeMap<String, NumberLimits>, value: &Value) -> Vec<Fault> {
        let mut checker = Checker { types: shared, local, out: Vec::new() };
        if value.is_null() {
            return checker.out;
        }
        let field = self.field;
        if let Some(reason) = unportable(value) {
            checker.report("", reason.into());
        }
        let expect = |checker: &mut Checker<'_>, ok: bool, what: &str| {
            if !ok {
                checker.report("", format!("expects {what}, not {}", kind_name(value)));
            }
        };
        let limits = |checker: &mut Checker<'_>| {
            if let Some(number) = value.as_f64().filter(|number| !field.accepts_number(*number)) {
                checker.out.push(Fault {
                    path: String::new(),
                    kind: ViolationKind::Value,
                    message: format!("{number} is outside minimum/maximum or is not a multipleOf the declared step"),
                    expects: Some(self.number()),
                });
            }
        };
        match field.kind {
            FieldKind::String | FieldKind::Ref => expect(&mut checker, value.is_string(), "a string"),
            FieldKind::Boolean => expect(&mut checker, value.is_boolean(), "a boolean"),
            FieldKind::Number | FieldKind::Integer => {
                let integer = field.kind == FieldKind::Integer;
                expect(&mut checker, if integer { is_integer(value) } else { value.is_number() }, if integer { "an integer" } else { "a number" });
                limits(&mut checker);
            }
            FieldKind::Enum => match value.as_str() {
                Some(word) if field.values.iter().any(|allowed| allowed == word) => {}
                Some(word) => checker.report("", format!("is `{word}`, not one of {}", word_list(&field.values))),
                None => expect(&mut checker, false, "a word"),
            },
            FieldKind::Blob => expect(&mut checker, crate::asset::is_asset_ref_value(value), "an asset reference"),
            FieldKind::Json => {
                if self.has_limits() {
                    limits(&mut checker);
                }
                if !self.descriptions.is_empty() {
                    checker.check(value, &self.descriptions.iter().collect::<Vec<_>>(), "");
                }
            }
            FieldKind::Map => {
                expect(&mut checker, value.is_object(), "an object of entries");
                if value.is_object() && !self.descriptions.is_empty() {
                    checker.check(value, &self.descriptions.iter().collect::<Vec<_>>(), "");
                }
            }
            FieldKind::Text => self.check_text(&mut checker, value),
            FieldKind::List => match value.as_array() {
                Some(items) if items.iter().all(Value::is_string) => {}
                Some(_) => checker.report("", "holds an item that is not an object id".into()),
                None => expect(&mut checker, false, "an array of object ids"),
            },
            FieldKind::Tree => expect(&mut checker, value.is_array(), "an array of tree nodes"),
        }
        checker.out
    }

    /// A text field: a string, or, when it declares marks, its runs (M19), each mark a declared key
    /// whose value has the mark's described shape.
    fn check_text(&self, checker: &mut Checker<'_>, value: &Value) {
        if value.is_string() {
            return;
        }
        let Some(runs) = value.as_array() else {
            checker.report("", format!("expects text, a string or runs, not {}", kind_name(value)));
            return;
        };
        if self.field.marks.is_empty() {
            checker.report_as(ViolationKind::Undeclared, "", "holds runs, but the field declares no marks".into());
            return;
        }
        for (index, run) in runs.iter().enumerate() {
            let at = format!("[{index}]");
            let Some(run) = run.as_object() else {
                checker.report(&at, "a run is an object".into());
                continue;
            };
            if !run.get("insert").is_some_and(Value::is_string) {
                checker.report(&at, "a run has a string `insert`".into());
            }
            if let Some(key) = run.keys().find(|key| !matches!(key.as_str(), "insert" | "attributes")) {
                checker.report(&at, format!("a run has no member `{key}`"));
            }
            let Some(attributes) = run.get("attributes") else { continue };
            let Some(attributes) = attributes.as_object() else {
                checker.report(&format!("{at}.attributes"), "the marks are an object".into());
                continue;
            };
            let mut keys: Vec<&String> = attributes.keys().collect();
            keys.sort();
            for key in keys {
                let path = format!("{at}.attributes.{key}");
                if !self.field.marks.contains_key(key) {
                    checker.report_as(ViolationKind::Undeclared, &path, format!("the field declares no mark `{key}`"));
                    continue;
                }
                let Some(mark_value) = attributes.get(key) else { continue };
                if let Some(description) = self.marks.get(key.as_str()) {
                    checker.check(mark_value, &[description], &path);
                }
            }
        }
    }
}

/// A number's limits in words: `at least 0 and at most 100`, empty without limits.
fn limits_words(minimum: Option<&Number>, maximum: Option<&Number>, multiple_of: Option<&Number>) -> String {
    let mut range = Vec::new();
    range.extend(minimum.map(|minimum| format!("at least {minimum}")));
    range.extend(maximum.map(|maximum| format!("at most {maximum}")));
    range.extend(multiple_of.map(|step| format!("a multiple of {step}")));
    range.join(" and ")
}

/// A field's `members`, keyed by path (`a`, `a.b`, `a[]`, `a[].b`, `*`, 1.1), as one nested
/// description of the value. A member a path passes through without naming it is optional.
fn nest(paths: &BTreeMap<String, NumberLimits>) -> NumberLimits {
    let mut root = NumberLimits::default();
    for (path, def) in paths {
        let mut node = &mut root;
        for segment in path.split('.') {
            let name = segment.trim_end_matches("[]");
            let arrays = (segment.len() - name.len()) / 2;
            node = node.members.entry(name.to_owned()).or_insert_with(|| NumberLimits { optional: true, ..NumberLimits::default() });
            for _ in 0..arrays {
                node = node.items.get_or_insert_with(Box::default);
            }
        }
        let members = std::mem::take(&mut node.members);
        let items = node.items.take();
        *node = def.clone();
        node.members.extend(members);
        if node.items.is_none() {
            node.items = items;
        }
    }
    root
}

/// The deepest a description may lead through `type`s that name more types without a value
/// between them.
const MAX_TYPE_STEPS: usize = 64;

struct Checker<'a> {
    types: &'a SharedTypes,
    /// The schema's own definitions (M31), beside the shared types.
    local: &'a BTreeMap<String, NumberLimits>,
    out: Vec<Fault>,
}

impl<'a> Checker<'a> {
    /// The definition `name` names: the schema's own, else a shared type's.
    fn definition(&self, name: &str) -> Option<&'a NumberLimits> {
        self.local.get(name).or_else(|| self.types.get(name))
    }

    /// `descriptions` with the definitions of every `type` they name, in turn (no value picks a
    /// variant or an alternative here).
    fn resolve<'d>(&self, descriptions: &[&'d NumberLimits]) -> Vec<&'d NumberLimits>
    where
        'a: 'd,
    {
        let mut list: Vec<&'d NumberLimits> = Vec::new();
        let mut queue: Vec<&'d NumberLimits> = descriptions.to_vec();
        while let Some(def) = queue.pop() {
            if list.len() > MAX_TYPE_STEPS {
                break;
            }
            list.push(def);
            if let Some(shared) = def.value_type.as_deref().and_then(|name| self.definition(name)) {
                queue.push(shared);
            }
        }
        list
    }

    fn report(&mut self, path: &str, message: String) {
        self.report_as(ViolationKind::Value, path, message);
    }

    fn report_as(&mut self, kind: ViolationKind, path: &str, message: String) {
        self.out.push(Fault { path: path.to_owned(), kind, message, expects: None });
    }

    /// Checks `value` against every one of `descriptions` together: each one's kind, words and
    /// limits, and the union of their members, items and variants.
    fn check<'d>(&mut self, value: &Value, descriptions: &[&'d NumberLimits], path: &str)
    where
        'a: 'd,
    {
        let list = self.expand(value, descriptions, path);
        if value.is_null() {
            if !list.iter().any(|def| def.nullable) {
                self.report(path, "is null; a member that is not set is left out (KitModel M28(d))".into());
            }
            return;
        }
        for def in &list {
            self.check_scalar(value, def, path);
        }
        if let Some(object) = value.as_object() {
            self.check_members(object, &list, path);
        }
        if let Some(items) = value.as_array() {
            self.check_items(items, &list, path);
        }
    }

    /// `descriptions` with every `type` they name, the variant each picks and the alternative
    /// each `oneOf` picks, in turn.
    fn expand<'d>(&mut self, value: &Value, descriptions: &[&'d NumberLimits], path: &str) -> Vec<&'d NumberLimits>
    where
        'a: 'd,
    {
        let mut list: Vec<&'d NumberLimits> = Vec::new();
        let mut queue: Vec<&'d NumberLimits> = descriptions.to_vec();
        let mut steps = 0;
        while let Some(def) = queue.pop() {
            steps += 1;
            if steps > MAX_TYPE_STEPS {
                self.report_as(ViolationKind::Schema, path, "the descriptions name types in a loop".into());
                break;
            }
            list.push(def);
            if let Some(name) = &def.value_type {
                match self.definition(name) {
                    Some(shared) => queue.push(shared),
                    None => self.report_as(ViolationKind::Schema, path, format!("`{name}` names no shared type")),
                }
            }
            if !def.variants.is_empty()
                && let Some(variant) = self.variant(def, value, path)
            {
                queue.push(variant);
            }
            if !def.one_of.is_empty() && !value.is_null() {
                match def.one_of.iter().find(|alternative| self.kind_of(alternative).is_none_or(|kind| kind.admits(ValueKind::of(value)))) {
                    Some(alternative) => queue.push(alternative),
                    None => {
                        let kinds: Vec<&str> = def.one_of.iter().filter_map(|alternative| self.kind_of(alternative)).map(ValueKind::as_str).collect();
                        self.report(path, format!("expects one of: {}; not {}", kinds.join(", "), kind_name(value)));
                    }
                }
            }
        }
        list
    }

    /// The kind of value `def` describes, resolving `type`s; `None` for alternatives of several
    /// kinds or a description that names none.
    fn kind_of(&self, def: &NumberLimits) -> Option<ValueKind> {
        let mut def = def;
        for _ in 0..MAX_TYPE_STEPS {
            if let Some(kind) = def.implied_kind() {
                return Some(kind);
            }
            def = self.definition(def.value_type.as_deref()?)?;
        }
        None
    }

    /// The variant of `def` that `value` takes, or `None` (reported) when it takes none.
    fn variant<'d>(&mut self, def: &'d NumberLimits, value: &Value, path: &str) -> Option<&'d NumberLimits> {
        let names = || word_list(&def.variants.keys().filter(|name| name.as_str() != "*").cloned().collect::<Vec<_>>());
        let none = |checker: &mut Self, message: String| match def.variants.get("*") {
            Some(variant) => Some(variant),
            None => {
                checker.report(path, message);
                None
            }
        };
        if let Some(tag) = &def.tag {
            let object = value.as_object()?;
            return match object.get(tag) {
                None => none(self, format!("needs `{tag}`, one of {}", names())),
                Some(Value::String(word)) if word != "*" => match def.variants.get(word) {
                    Some(variant) => Some(variant),
                    None => {
                        self.report(&child(path, tag), format!("is `{word}`, not one of {}", names()));
                        None
                    }
                },
                Some(other) => {
                    self.report(&child(path, tag), format!("expects a word, not {}", kind_name(other)));
                    None
                }
            };
        }
        if def.kind == Some(ValueKind::Array) {
            // Told apart by the first item; a value that is not an array is the kind check's.
            let items = value.as_array()?;
            return match items.first() {
                Some(Value::String(word)) if word != "*" => match def.variants.get(word) {
                    Some(variant) => Some(variant),
                    None => {
                        self.report(&format!("{path}[0]"), format!("is `{word}`, not one of {}", names()));
                        None
                    }
                },
                _ => none(self, format!("starts with one of {}", names())),
            };
        }
        let object = value.as_object()?;
        let held: Vec<&String> = def.variants.keys().filter(|name| name.as_str() != "*" && object.contains_key(name.as_str())).collect();
        match held.as_slice() {
            [one] => def.variants.get(one.as_str()),
            [] => none(self, format!("holds none of {}", names())),
            several => {
                let several: Vec<String> = several.iter().map(|name| (*name).clone()).collect();
                self.report(path, format!("holds more than one of {}: {}", names(), word_list(&several)));
                None
            }
        }
    }

    /// One description's kind, words, constant, form and numeric limits.
    fn check_scalar(&mut self, value: &Value, def: &NumberLimits, path: &str) {
        let kind = ValueKind::of(value);
        if let Some(expected) = def.implied_kind()
            && !expected.admits(kind)
        {
            self.report(path, format!("expects {}, not {}", article(expected.as_str()), kind_name(value)));
            return;
        }
        if kind == ValueKind::Integer && def.implied_kind() == Some(ValueKind::Integer) && !is_integer(value) {
            self.report(path, "is a whole number beyond ±2^53".into());
        }
        if let Some(word) = value.as_str() {
            if !def.values.is_empty() && !def.values.iter().any(|allowed| allowed == word) {
                self.report(path, format!("is `{word}`, not one of {}", word_list(&def.values)));
            }
            if let Some(format) = def.format
                && !format.admits(word)
            {
                let form = match format {
                    crate::ValueFormat::Rgb => "`#RRGGBB`",
                    crate::ValueFormat::AssetUrl => "`kition-asset:` and a SHA-256 in lower-case hexadecimal",
                    crate::ValueFormat::Char => "one character",
                    crate::ValueFormat::NonEmpty => "not empty",
                    crate::ValueFormat::Hex => "hexadecimal digits",
                    crate::ValueFormat::Date => "an ISO 8601 UTC date (`2026-12-06` or `2026-12-06T10:00:00Z`)",
                };
                self.report(path, format!("is `{word}`, which is not {form}"));
            }
            let length = word.chars().count() as u64;
            if def.min_length.is_some_and(|min| length < min) || def.max_length.is_some_and(|max| length > max) {
                let range = match (def.min_length, def.max_length) {
                    (Some(min), Some(max)) if min == max => format!("{min}"),
                    (Some(min), Some(max)) => format!("{min} to {max}"),
                    (Some(min), None) => format!("at least {min}"),
                    (None, Some(max)) => format!("at most {max}"),
                    (None, None) => String::new(),
                };
                self.report(path, format!("has {length} characters, not {range}"));
            }
        }
        if let Some(constant) = &def.constant
            && constant != value
        {
            self.report(path, format!("is {value}, not {constant}"));
        }
        if let Some(number) = value.as_f64()
            && !def.accepts_value(value)
        {
            let limits = limits_words(def.minimum.as_ref(), def.maximum.as_ref(), def.multiple_of.as_ref());
            self.report(path, format!("is {number}, not {limits}"));
        }
    }

    /// An object's members against the union of the descriptions' members.
    fn check_members<'d>(&mut self, object: &Map<String, Value>, list: &[&'d NumberLimits], path: &str)
    where
        'a: 'd,
    {
        let mut named: BTreeMap<&str, Vec<&'d NumberLimits>> = BTreeMap::new();
        let mut prefixed: Vec<(&'d str, &'d NumberLimits)> = Vec::new();
        let mut every: Vec<&'d NumberLimits> = Vec::new();
        let mut required: BTreeSet<&str> = BTreeSet::new();
        let mut tags: BTreeSet<&str> = BTreeSet::new();
        let mut closed = false;
        for def in list.iter().copied() {
            closed |= !def.members.is_empty() || !def.prefixes.is_empty() || def.tag.is_some();
            prefixed.extend(def.prefixes.iter().map(|(prefix, member)| (prefix.as_str(), member)));
            if let Some(tag) = &def.tag {
                tags.insert(tag.as_str());
            }
            for (name, member) in &def.members {
                if name == "*" {
                    every.push(member);
                    continue;
                }
                named.entry(name.as_str()).or_default().push(member);
                if !member.optional && member.default.is_none() {
                    required.insert(name.as_str());
                }
            }
        }
        if !closed {
            return;
        }
        let mut keys: Vec<&String> = object.keys().collect();
        keys.sort();
        for key in keys {
            let Some(value) = object.get(key) else { continue };
            let mut descriptions = named.get(key.as_str()).cloned().unwrap_or_default();
            if descriptions.is_empty() {
                // The longest prefix the key starts with; every description giving that prefix.
                let longest = prefixed.iter().filter(|(prefix, _)| key.starts_with(prefix)).map(|(prefix, _)| prefix.len()).max();
                descriptions.extend(
                    prefixed.iter().filter(|(prefix, _)| Some(prefix.len()) == longest && key.starts_with(prefix)).map(|(_, member)| *member),
                );
            }
            descriptions.extend(every.iter().copied());
            if descriptions.is_empty() {
                if !tags.contains(key.as_str()) {
                    let mut known: Vec<String> = named.keys().map(|name| (*name).to_owned()).collect();
                    known.extend(tags.iter().map(|tag| (*tag).to_owned()));
                    known.extend(prefixed.iter().map(|(prefix, _)| format!("{prefix}…")));
                    known.sort();
                    self.report(&child(path, key), format!("is not a member here (members: {})", word_list(&known)));
                }
                continue;
            }
            self.check(value, &descriptions, &child(path, key));
        }
        for name in required {
            if !object.contains_key(name) {
                self.report(path, format!("needs `{name}`"));
            }
        }
    }

    /// An array's items against the descriptions' `items` and `tuple`.
    fn check_items<'d>(&mut self, items: &[Value], list: &[&'d NumberLimits], path: &str)
    where
        'a: 'd,
    {
        let every: Vec<&'d NumberLimits> = list.iter().copied().filter_map(|def| def.items.as_deref()).collect();
        let tuples: Vec<&'d Vec<NumberLimits>> = list.iter().copied().map(|def| &def.tuple).filter(|tuple| !tuple.is_empty()).collect();
        for tuple in &tuples {
            if tuple.len() != items.len() {
                self.report(path, format!("has {} items, not {}", items.len(), tuple.len()));
                return;
            }
        }
        for (index, item) in items.iter().enumerate() {
            let mut descriptions = every.clone();
            descriptions.extend(tuples.iter().filter_map(|tuple| tuple.get(index)));
            if !descriptions.is_empty() {
                self.check(item, &descriptions, &format!("{path}[{index}]"));
            }
        }
    }
}

/// The path of member `key` under `path`.
fn child(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") }
}

/// A whole number within ±2^53.
pub(crate) fn is_integer(value: &Value) -> bool {
    const LIMIT: f64 = 9_007_199_254_740_992.0;
    match (value.as_i64(), value.as_u64(), value.as_f64()) {
        (Some(integer), _, _) => integer.unsigned_abs() <= 1 << 53,
        (None, Some(integer), _) => integer <= 1 << 53,
        (None, None, Some(number)) => number.fract() == 0.0 && number.abs() <= LIMIT,
        _ => false,
    }
}

fn kind_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn article(kind: &str) -> String {
    match kind {
        "any" => "any value".into(),
        _ if kind.starts_with(['a', 'e', 'i', 'o', 'u']) => format!("an {kind}"),
        _ => format!("a {kind}"),
    }
}

/// Words as a list a message shows: `a`, `b`, at most 20 of them.
fn word_list(words: &[String]) -> String {
    const SHOWN: usize = 20;
    let shown: Vec<String> = words.iter().take(SHOWN).map(|word| format!("`{word}`")).collect();
    let more = words.len().saturating_sub(SHOWN);
    if more > 0 { format!("{} and {more} more", shown.join(", ")) } else { shown.join(", ") }
}

/// What a kit's conformance run asserts of a document ([`crate::testing::conformance`]): what the
/// schema leaves undescribed ([`Schema::undescribed`]), the types it names that the shared types
/// do not define ([`SharedTypes::unresolved`]), and the content's violations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conformance {
    pub undescribed: Vec<String>,
    pub unresolved: Vec<String>,
    pub violations: Vec<Violation>,
}

impl Conformance {
    /// Checks a KDM state's content (what its file holds, [`KdmState::content_snapshot`]) against its
    /// schema and the published shared types.
    pub fn of(kdm_state: &KdmState) -> Result<Conformance> {
        let shared = SharedTypes::published()?;
        let bytes = kdm_state.content_snapshot()?;
        let content: Value = serde_json::from_slice(&bytes).map_err(|error| KdmError::Encoding(error.to_string()))?;
        let schema = kdm_state.schema();
        Ok(Conformance {
            undescribed: schema.undescribed(),
            unresolved: shared.unresolved(schema),
            violations: validate_content(schema, &shared, &content),
        })
    }

    /// Nothing undescribed, unresolved or violated.
    pub fn is_clean(&self) -> bool {
        self.undescribed.is_empty() && self.unresolved.is_empty() && self.violations.is_empty()
    }
}

impl fmt::Display for Conformance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_clean() {
            return write!(f, "the schema describes every value and the content conforms");
        }
        for (title, lines) in [
            ("values the schema does not describe (KitModel M31)", self.undescribed.clone()),
            ("types the shared types do not define", self.unresolved.clone()),
            ("violations", self.violations.iter().map(Violation::to_string).collect()),
        ] {
            if !lines.is_empty() {
                writeln!(f, "{} {title}:", lines.len())?;
                for line in lines {
                    writeln!(f, "  {line}")?;
                }
            }
        }
        Ok(())
    }
}
