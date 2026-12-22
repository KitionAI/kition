// Copied from kition-sdk crates/kition-kdm/src/kdm_state/invalid.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a document stores that its schema does not allow (rule M31a): the violations of declared
//! fields of declared types, which no reader refuses (content encoding C9, C16) and a kit's own
//! reader may take as absent or as the field's default without a word.
//!
//! The first call reads every declared value once; the KDM state keeps how many invalid values
//! each field holds, so a later call reads only the fields the logged changes since wrote.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::KdmState;
use crate::conformance::{FieldCheck, SharedTypes, ViolationKind, is_integer, published_shared_types, value_at};
use crate::store::op::{Name, Op};
use crate::store::scalar::Scalar;
use crate::store::{Field, Object};
use crate::tool_ids::ToolIds;
use crate::{FieldKind, ObjectId, Schema};

/// The entries of a large map checked at a time.
const ENTRIES: usize = 1024;

/// The characters of a stored value a message shows.
const SHOWN: usize = 80;

/// One stored value the schema does not allow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidValue {
    /// The object as the kit's tools name it: its tool id (a number for a type whose tool ids are
    /// numbers), else that of the nearest object holding it that has one (rule OM9), else its
    /// object id.
    pub target: Value,
    /// The path from `target` to the value: the field and the path into its value (`speed`,
    /// `fill.stops[0].color`), after the way from the holder for an object without a tool id
    /// (`body.paragraphs.0.align`).
    pub path: String,
    /// What is stored there: its JSON, cut to an excerpt.
    pub stored: String,
    /// What the schema expects, against what is there.
    pub reason: String,
}

/// What [`KdmState::invalid_values`] answers: the kit whose schema it is, the first ones by object
/// id, field and path, and how many more there are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidValues {
    pub kit: String,
    pub listed: Vec<InvalidValue>,
    pub more: usize,
}

/// How many invalid values each field of each object holds, for the fields holding any, at the
/// state `seq` of this KDM state.
#[derive(Debug, Default)]
pub(super) struct Held {
    pub(super) seq: u64,
    counts: BTreeMap<ObjectId, BTreeMap<Name, usize>>,
}

/// The fields of an object to read again.
enum Touched {
    All,
    Fields(BTreeSet<Name>),
}

/// The field checks of a schema's types, each built when an object first needs it.
struct Checks<'s> {
    schema: &'s Schema,
    shared: &'static SharedTypes,
    /// By type, then field: `None` for a field that takes anything.
    types: HashMap<&'s str, HashMap<&'s str, Option<FieldCheck<'s>>>>,
}

impl<'s> Checks<'s> {
    fn new(schema: &'s Schema) -> Option<Self> {
        Some(Self { schema, shared: published_shared_types()?, types: HashMap::new() })
    }

    /// The checks of type `ty`'s fields; `None` for a type the schema does not declare.
    fn of(&mut self, ty: &str) -> Option<&HashMap<&'s str, Option<FieldCheck<'s>>>> {
        if !self.types.contains_key(ty) {
            let (ty, def) = self.schema.types.get_key_value(ty)?;
            let fields = def.fields.iter().map(|(name, field)| (name.as_str(), Some(FieldCheck::of(field)).filter(|check| !check.takes_anything())));
            self.types.insert(ty.as_str(), fields.collect());
        }
        self.types.get(ty)
    }

    /// The invalid values of `object`'s field `name`, each a path into the value and what is wrong
    /// there, one a path.
    fn field(&mut self, object: &Object, name: &str, field: &Field) -> BTreeMap<String, Vec<String>> {
        let mut out = BTreeMap::new();
        let (schema, shared) = (self.schema, self.shared);
        let Some(Some(check)) = self.of(object.ty()).and_then(|fields| fields.get(name)) else { return out };
        let mut read = |value: &Value| {
            for fault in check.faults(shared, &schema.definitions, value) {
                if fault.kind == ViolationKind::Value {
                    let reasons: &mut Vec<String> = out.entry(fault.path).or_default();
                    let reason = fault.expects.unwrap_or(fault.message);
                    if !reasons.contains(&reason) {
                        reasons.push(reason);
                    }
                }
            }
        };
        match field {
            Field::Value(value) => {
                if !allowed(check, value) {
                    read(&value.to_value());
                }
            }
            Field::Text(text) if !text.has_marks() => {}
            Field::Map(entries) if check.entry_by_entry() => {
                let mut part = Map::new();
                for (key, value) in entries.iter() {
                    part.insert(key.to_text(), value.to_value());
                    if part.len() == ENTRIES {
                        read(&Value::Object(std::mem::take(&mut part)));
                    }
                }
                if !part.is_empty() {
                    read(&Value::Object(part));
                }
            }
            other => {
                if let Some(value) = other.content() {
                    read(&value);
                }
            }
        }
        out
    }

    /// How many invalid values each of `object`'s fields holds, for the fields holding any.
    fn object(&mut self, object: &Object) -> BTreeMap<Name, usize> {
        object.fields().map(|(name, field)| (name.clone(), self.field(object, name, field).len())).filter(|(_, count)| *count > 0).collect()
    }
}

/// Whether a register's value is allowed, seen without building its JSON; `false` when only the
/// whole check can tell.
fn allowed(check: &FieldCheck<'_>, value: &Scalar) -> bool {
    match (check.field.kind, value) {
        (_, Scalar::Null) | (FieldKind::Boolean, Scalar::Bool(_)) => true,
        (FieldKind::Number | FieldKind::Integer, Scalar::Int(_) | Scalar::Float(_)) => {
            let value = value.to_value();
            (check.field.kind == FieldKind::Number || is_integer(&value))
                && value.as_f64().is_some_and(|number| number.is_finite() && check.field.accepts_number(number))
        }
        (FieldKind::String | FieldKind::Ref, value) => value.with_str(|text| text.is_some()),
        (FieldKind::Enum, value) => value.with_str(|word| word.is_some_and(|word| check.field.values.iter().any(|allowed| allowed == word))),
        _ => false,
    }
}

/// A value's JSON, cut to [`SHOWN`] characters.
fn excerpt(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(SHOWN) {
        Some((at, _)) => format!("{}...", text.get(..at).unwrap_or_default()),
        None => text,
    }
}

impl KdmState {
    /// The stored values the schema does not allow (rule M31a): a declared field of a declared type
    /// holding a value of another kind, a word or a number the field does not take, a described
    /// value of another shape. At most `limit` are told, by object id, field and path, with how
    /// many more there are. A type, a field or a mark the schema does not declare is no fault (C9),
    /// nor is a field left out (M5). The document is as it was.
    ///
    /// The first call reads every declared value; a later one only the fields the changes since
    /// wrote, while the log holds those changes.
    pub fn invalid_values(&self, limit: usize) -> InvalidValues {
        let kit = self.schema.kit.clone();
        let Some(mut checks) = Checks::new(&self.schema) else { return InvalidValues { kit, ..InvalidValues::default() } };
        let mut held = self.invalid.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = self.counted(held.take(), &mut checks);
        let held = held.insert(now);
        let all: usize = held.counts.values().flat_map(BTreeMap::values).sum();
        let mut shown: Vec<(&ObjectId, &Object, &Name, &Field, usize)> = Vec::new();
        let mut left = limit;
        for (id, name, count) in held.counts.iter().flat_map(|(id, fields)| fields.iter().map(move |(name, count)| (id, name, *count))) {
            if left == 0 {
                break;
            }
            let (Some(object), Some(field)) = (self.store.object(id), self.store.field(id, name)) else { continue };
            shown.push((id, object, name, field, left.min(count)));
            left -= left.min(count);
        }
        let ids = self.tool_ids_of(&shown.iter().map(|(id, ..)| (*id).clone()).collect());
        let mut listed = Vec::new();
        for (id, object, name, field, count) in shown {
            let (target, way) = self.shown_as(&ids, id, object);
            let value = field.content().unwrap_or(Value::Null);
            for (path, reasons) in checks.field(object, name, field).into_iter().take(count) {
                let stored = excerpt(value_at(&value, &path).unwrap_or(&value));
                let dot = if path.is_empty() || path.starts_with('[') { "" } else { "." };
                listed.push(InvalidValue { target: target.clone(), path: format!("{way}{name}{dot}{path}"), stored, reason: reasons.join("; ") });
            }
        }
        InvalidValues { kit, more: all.saturating_sub(listed.len()), listed }
    }

    /// The object `id` as the kit's tools name it, and the way to it from what the name names
    /// (empty, or ending in a dot).
    fn shown_as(&self, ids: &ToolIds, id: &ObjectId, object: &Object) -> (Value, String) {
        if let Some(own) = ids.tool_id(id) {
            return (self.tool_id_value(own, object.ty()), String::new());
        }
        match ids.attributed(id) {
            Some((holder, way)) => (self.tool_id_value(&holder, ids.type_of(&holder).unwrap_or_default()), format!("{way}.")),
            None => (Value::String(id.to_string()), String::new()),
        }
    }

    /// A tool id of an object of type `ty` as a tool answers it: a number where the type's tool ids
    /// are the values of an integer field alone, else text.
    fn tool_id_value(&self, id: &str, ty: &str) -> Value {
        let number = self.schema.types.get(ty).is_some_and(|def| {
            def.tool_id.as_ref().is_some_and(|tool| {
                tool.prefix.is_empty()
                    && tool.parent.is_none()
                    && tool.prefix_by.is_none()
                    && def.fields.get(&tool.field).is_some_and(|field| field.kind == FieldKind::Integer)
            })
        });
        id.parse::<i64>().ok().filter(|_| number).map_or_else(|| Value::String(id.to_owned()), Value::from)
    }

    /// The counts of the state as it is: `held` brought up to it by the changes logged since, else
    /// read from every object.
    fn counted(&self, held: Option<Held>, checks: &mut Checks<'_>) -> Held {
        let Some(mut held) = held.filter(|held| held.seq <= self.seq && self.log.covers(held.seq)) else {
            let counts = self.store.objects().map(|(id, object)| (id.clone(), checks.object(object))).filter(|(_, fields)| !fields.is_empty());
            return Held { seq: self.seq, counts: counts.collect() };
        };
        for (id, touched) in self.fields_touched_since(held.seq) {
            let Some(object) = self.store.object(&id) else {
                held.counts.remove(&id);
                continue;
            };
            let fields = match touched {
                Touched::All => checks.object(object),
                Touched::Fields(names) => {
                    let mut fields = held.counts.remove(&id).unwrap_or_default();
                    for name in names {
                        fields.remove(&name);
                        let count = object.get(&name).map_or(0, |field| checks.field(object, &name, field).len());
                        if count > 0 {
                            fields.insert(name, count);
                        }
                    }
                    fields
                }
            };
            if fields.is_empty() {
                held.counts.remove(&id);
            } else {
                held.counts.insert(id, fields);
            }
        }
        held.seq = self.seq;
        held
    }

    /// The fields the logged changes after `seq` wrote, by object.
    fn fields_touched_since(&self, seq: u64) -> BTreeMap<ObjectId, Touched> {
        let mut out: BTreeMap<ObjectId, Touched> = BTreeMap::new();
        for op in self.log.after(seq).flat_map(|entry| entry.ops.ops.iter()) {
            let Some(id) = op.object() else { continue };
            match (op, op.field()) {
                (Op::Create { .. } | Op::Delete { .. }, _) | (_, None) => {
                    out.insert(id.clone(), Touched::All);
                }
                (_, Some(name)) => {
                    if let Touched::Fields(names) = out.entry(id.clone()).or_insert_with(|| Touched::Fields(BTreeSet::new())) {
                        names.insert(name.clone());
                    }
                }
            }
        }
        out
    }
}
