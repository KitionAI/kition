// Copied from kition-sdk crates/kition-kdm/src/stamp.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Which of two values of a bookkeeping field (`KitModel` M4d) is the later one. A time a kit
//! stamps on its writes only goes on: a draft's merge, a co-editor whose clock is slow and an undo
//! while others edit never take it back.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde_json::Value;

use crate::schema::ValueFormat;
use crate::store::op::{Name, Op};
use crate::store::scalar::{Entries, Key, Scalar};
use crate::store::{Field, Object, Store};
use crate::{ObjectId, Schema};

/// `text`, a date as M29 writes one (`2026-12-06`, `2026-12-06T10:00:00Z`,
/// `2026-12-06T10:00:00.250Z`), so that a later one sorts after an earlier one: without the `Z`
/// and the zeros a fraction ends with, which `10:00:00Z` and `10:00:00.000Z` differ in alone.
fn date_key(text: &str) -> &str {
    let text = text.trim_end_matches('Z');
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { text }
}

fn date(value: &Value) -> bool {
    value.as_str().is_some_and(|text| ValueFormat::Date.admits(text))
}

/// Whether `value` stands in time: a date or a number.
fn ordered(value: &Value) -> bool {
    value.is_number() || date(value)
}

/// How `a` stands to `b` in time: two dates, two numbers, or no value (`null`), which is before
/// any of them. `None` for values that have no order.
fn order(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Null, Value::Null) => Some(Ordering::Equal),
        (Value::Null, other) => ordered(other).then_some(Ordering::Less),
        (other, Value::Null) => ordered(other).then_some(Ordering::Greater),
        (Value::Number(a), Value::Number(b)) => match (a.as_i64(), b.as_i64()) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            _ => a.as_f64().zip(b.as_f64()).and_then(|(a, b)| a.partial_cmp(&b)),
        },
        (Value::String(from), Value::String(to)) if date(a) && date(b) => Some(date_key(from).cmp(date_key(to))),
        _ => None,
    }
}

/// Whether `value` over `held` would take a time back: an earlier one, none, or a value that is no
/// time (`"unknown"`) over a time. Two values that are no times, such as the name of an editor, never do.
pub(crate) fn is_before(value: &Value, held: &Value) -> bool {
    order(value, held).map_or(ordered(held) && !ordered(value), |order| order == Ordering::Less)
}

/// Whether the schema declares `field` of object `id` in `store` bookkeeping.
pub(crate) fn is_stamp(store: &Store, schema: &Schema, id: &ObjectId, field: &str) -> bool {
    store.object(id).is_some_and(|object| schema.is_bookkeeping(object.ty(), field))
}

/// Whether `op`, applied to `store`, would take a bookkeeping field back in time ([`is_before`]).
pub(crate) fn goes_back(store: &Store, schema: &Schema, op: &Op) -> bool {
    let (id, field) = match op {
        Op::Set { id, field, .. } | Op::MapSet { id, field, .. } => (id, field),
        _ => return false,
    };
    if !is_stamp(store, schema, id, field) {
        return false;
    }
    let (held, value) = match (op, store.field(id, field)) {
        (Op::Set { value, .. }, Some(Field::Value(held))) => (held, Some(value)),
        (Op::MapSet { key, value, .. }, Some(Field::Map(entries))) => match entries.get_text(key) {
            Some(held) => (held, value.as_ref()),
            None => return false,
        },
        _ => return false,
    };
    is_before(value.unwrap_or(&Value::Null), &held.to_value())
}

/// Whether a write of `value` stays where another side left `now` in place of `was`, the value
/// before both (`null`: none), as rule D3 has it for a bookkeeping field: the only change stays,
/// and of two the later one.
pub(crate) fn stays(was: &Value, now: &Value, value: &Value) -> bool {
    if was == now { value != now } else { value != was && is_before(now, value) }
}

/// The value of a register, or of key `key` of a map (`null`: none).
fn value_in(object: &Object, field: &str, key: Option<&str>) -> Value {
    match (object.get(field), key) {
        (Some(Field::Value(value)), None) => value.to_value(),
        (Some(Field::Map(entries)), Some(key)) => entries.get_text(key).map_or(Value::Null, Scalar::to_value),
        _ => Value::Null,
    }
}

/// The bookkeeping values that object `id` is made with, as writes of their own. One made anew
/// under the id of the object `was` takes out what that one had and it has not. (A text has no
/// order and is no such value.)
pub(crate) fn as_writes(id: &ObjectId, object: &Object, was: Option<&Object>, schema: &Schema) -> Vec<Op> {
    let set = |field: &Name, value: Value| Op::Set { id: id.clone(), field: field.clone(), value, was: Value::Null };
    let map_set = |field: &Name, key: String, value: Option<Value>| Op::MapSet { id: id.clone(), field: field.clone(), key, value, was: None };
    let mut out = Vec::new();
    for (name, field) in object.fields().filter(|(name, _)| schema.is_bookkeeping(object.ty(), name)) {
        match field {
            Field::Value(value) => out.push(set(name, value.to_value())),
            Field::Map(entries) => out.extend(entries.iter().map(|(key, value)| map_set(name, key.to_text(), Some(value.to_value())))),
            _ => {}
        }
    }
    let Some(was) = was else { return out };
    for (name, field) in was.fields().filter(|(name, _)| schema.is_bookkeeping(was.ty(), name)) {
        match field {
            Field::Value(_) if object.get(name).is_none() => out.push(set(name, Value::Null)),
            Field::Map(entries) => {
                let left = |key: &str| matches!(object.get(name), Some(Field::Map(kept)) if kept.get_text(key).is_some());
                out.extend(entries.iter().map(|(key, _)| key.to_text()).filter(|key| !left(key)).map(|key| map_set(name, key, None)));
            }
            _ => {}
        }
    }
    out
}

/// `object`, which a side deleted and made anew under its id, with the bookkeeping fields the other
/// side has the object with now (`held`); the first side's writes to them ([`as_writes`]) follow
/// it. A text the other side did not change (`was` is the object before both) stays the first
/// side's, whose edits count in it.
pub(crate) fn stamped_as(mut object: Object, held: &Object, was: &Object, schema: &Schema) -> Object {
    let names: BTreeSet<Name> =
        object.fields().chain(held.fields()).filter(|(name, _)| schema.is_bookkeeping(object.ty(), name)).map(|(name, _)| name.clone()).collect();
    for name in names {
        let now = held.get(&name);
        let text = matches!(object.get(&name).or(now), Some(Field::Text(_)));
        if text && was.get(&name) == now {
            continue;
        }
        object.put(name, now.cloned().unwrap_or(Field::Value(Scalar::Null)));
    }
    object
}

/// `object`, made anew under the id of one its author deleted while others edit: `was` is that one
/// as its author had it, and `now` as the deletion took it. What others wrote meanwhile to a
/// bookkeeping field stays as over any write of the author's ([`stays`], rule L5); the rest is as
/// the object was made.
pub(crate) fn made_anew(mut object: Object, was: &Object, now: &Object, schema: &Schema) -> Object {
    if was == now || was.ty() != object.ty() {
        return object;
    }
    let names: BTreeSet<Name> = object
        .fields()
        .chain(was.fields())
        .chain(now.fields())
        .filter(|(name, _)| schema.is_bookkeeping(now.ty(), name))
        .map(|(name, _)| name.clone())
        .collect();
    for name in names {
        let held = [object.get(&name), was.get(&name), now.get(&name)];
        if was.get(&name) == now.get(&name) {
            continue;
        }
        let of = |key: Option<&str>| {
            let (then, others, own) = (value_in(was, &name, key), value_in(now, &name, key), value_in(&object, &name, key));
            Scalar::from_value(if stays(&then, &others, &own) { own } else { others })
        };
        let field = if held.iter().any(|field| matches!(field, Some(Field::Text(_)))) {
            now.get(&name).cloned().unwrap_or(Field::Value(Scalar::Null))
        } else if held.iter().any(|field| matches!(field, Some(Field::Map(_)))) {
            let keys = held.iter().filter_map(|field| if let Some(Field::Map(entries)) = field { Some(entries) } else { None });
            let keys: BTreeSet<String> = keys.flat_map(|entries| entries.iter().map(|(key, _)| key.to_text())).collect();
            let mut entries = Entries::default();
            for key in keys {
                let value = of(Some(key.as_str()));
                if !value.is_null() {
                    entries.insert(Key::new(&key), value);
                }
            }
            Field::Map(Box::new(entries))
        } else {
            Field::Value(of(None))
        };
        object.put(name, field);
    }
    object
}

/// The bookkeeping values of `made`, what another writer made object `id` as, that are later than
/// the ones it holds (`held`), as writes.
pub(crate) fn later_writes(id: &ObjectId, held: &Object, made: &Object, schema: &Schema) -> Vec<Op> {
    if held.ty() != made.ty() {
        return Vec::new();
    }
    let mut writes = as_writes(id, made, None, schema);
    writes.retain(|op| match op {
        Op::Set { field, value, .. } => match held.get(field) {
            Some(Field::Value(held)) => is_before(&held.to_value(), value),
            _ => is_before(&Value::Null, value),
        },
        Op::MapSet { field, key, value: Some(value), .. } => match held.get(field) {
            Some(Field::Map(entries)) => is_before(&entries.get_text(key).map_or(Value::Null, Scalar::to_value), value),
            _ => is_before(&Value::Null, value),
        },
        _ => false,
    });
    writes
}

/// Whether two objects are the same but for their bookkeeping fields, which are no content.
pub(crate) fn same_but_stamps(a: &Object, b: &Object, schema: &Schema) -> bool {
    let content = |name: &str| !schema.is_bookkeeping(a.ty(), name);
    a == b || (a.ty() == b.ty() && a.fields().filter(|(name, _)| content(name)).eq(b.fields().filter(|(name, _)| content(name))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dates_and_numbers_have_an_order_no_value_is_before_them_and_other_values_have_none() {
        for (earlier, later) in [
            (json!("2026-12-24T09:06:00.000Z"), json!("2026-12-24T10:05:00.000Z")),
            (json!("2026-12-24T10:05:00Z"), json!("2026-12-24T10:05:00.250Z")),
            (json!("2026-12-24T10:05:00.250Z"), json!("2026-12-24T10:05:01Z")),
            (json!("2026-12-24T10:05:00.25Z"), json!("2026-12-24T10:05:00.251Z")),
            (json!("2026-12-24"), json!("2026-12-24T10:05:00Z")),
            (json!(9), json!(10)),
            (json!(9.5), json!(10)),
            (json!(null), json!("2026-12-24")),
            (json!(null), json!(0)),
        ] {
            assert_eq!(order(&earlier, &later), Some(Ordering::Less), "{earlier} {later}");
            assert_eq!(order(&later, &earlier), Some(Ordering::Greater), "{earlier} {later}");
        }
        for (one, other) in [
            (json!("2026-12-24T10:05:00Z"), json!("2026-12-24T10:05:00.000Z")),
            (json!("2026-12-24T10:05:00.5Z"), json!("2026-12-24T10:05:00.500Z")),
            (json!(10), json!(10)),
            (json!(null), json!(null)),
        ] {
            assert_eq!(order(&one, &other), Some(Ordering::Equal), "{one} {other}");
        }
        // Over a time, a value that is none takes it back as an earlier time does.
        let time = json!("2026-12-24T10:05:00Z");
        for value in [json!("2026-12-24T10:04:00Z"), json!(null), json!("unknown"), json!({ "at": 1 }), json!(true)] {
            assert!(is_before(&value, &time) && !is_before(&time, &value), "{value}");
        }
        for (value, held) in [(json!("unknown"), json!("abc")), (json!({ "name": "a" }), json!({ "name": "b" })), (json!(null), json!("unknown"))] {
            assert!(!is_before(&value, &held) && !is_before(&held, &value), "{value} {held}");
        }
        for (one, other) in [
            (json!("abc"), json!("abd")),
            (json!("2026-12-24"), json!(5)),
            (json!({ "at": 1 }), json!({ "at": 2 })),
            (json!(null), json!({ "at": 2 })),
            (json!(false), json!(true)),
        ] {
            assert_eq!(order(&one, &other), None, "{one} {other}");
        }
    }
}
