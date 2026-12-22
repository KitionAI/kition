// Copied from kition-sdk crates/kition-kits/src/tools/names.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The names an agent reads and writes for stored members (KitObjectModel OM10, a type's
//! `agentNames` in the KDM schema): one member under another name (kition-cad's `start` for the
//! stored `a`), several stored members as one object (kition-board's `frame` for `position`,
//! `size` and `rotation`) or as one list (`at` for `insert.x`, `insert.y`, `insert.z`).
//!
//! The KDM state, the file and the guard keep the stored paths. What reaches an agent is told in
//! the agent names: a query's objects and the fields it asks for, the types `describe` lists, a
//! receipt's and `others`' change sets (created values, changed fields and their edits), and a
//! batch's `set` of an agent name, which writes the stored members it stands for. A kit's premise
//! (`context.under`) may name either; the guard reads the stored paths.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

/// One agent name: the stored paths it stands for, each with its place in the agent's value
/// (`None`: the whole value; a member's name; an item's index).
#[derive(Clone, Debug, PartialEq)]
struct Name {
    agent: String,
    stored: Vec<(Option<String>, String)>,
    items: bool,
    /// For a name a type gives only the objects whose member holds a word (`agentNamesBy`): that
    /// member and the word (`kind.kind`, `line`).
    when: Option<(String, String)>,
}

/// One declaration of names (`{name: path | {member: path} | [path, …]}`), each scoped by `when`.
/// Names and members are in their words' order, whether or not the host's JSON maps keep the order
/// they were read in, so what a name writes and says is the same in every host.
fn names_of(declared: &Map<String, Value>, when: Option<(String, String)>) -> Vec<Name> {
    let mut all = Vec::new();
    for (agent, stands) in declared {
        let (stored, items) = match stands {
            Value::String(path) => (vec![(None, path.clone())], false),
            Value::Object(members) => {
                let mut stored: Vec<_> =
                    members.iter().filter_map(|(member, path)| Some((Some(member.clone()), path.as_str()?.to_owned()))).collect();
                stored.sort();
                (stored, false)
            }
            Value::Array(items) => {
                (items.iter().enumerate().filter_map(|(index, path)| Some((Some(index.to_string()), path.as_str()?.to_owned()))).collect(), true)
            }
            _ => continue,
        };
        if !stored.is_empty() {
            all.push(Name { agent: agent.clone(), stored, items, when: when.clone() });
        }
    }
    all.sort_by(|a, b| a.agent.cmp(&b.agent));
    all
}

/// Every type's agent names, read from the kit's description (`model.describe`).
#[derive(Clone, Debug, Default)]
pub(crate) struct AgentNames {
    types: BTreeMap<String, Vec<Name>>,
    /// The precision each stored path keeps (`agentPrecision`), by type.
    precision: BTreeMap<String, Vec<(String, Precision)>>,
}

/// How a stored number is kept (`agentPrecision`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Precision {
    F32,
    Byte,
}

/// The shortest decimal (at most nine places) that `stores` keeps as `kept`.
fn shortest(kept: f32, stores: impl Fn(f64) -> f32) -> Option<f64> {
    (0..=9).map(|places| 10f64.powi(places)).map(|scale| (f64::from(kept) * scale).round() / scale).find(|d| stores(*d).to_bits() == kept.to_bits())
}

/// A number as the shortest decimal stored as the same value; a whole number, and a number that
/// is no such stored value (not an `f32`), as it is.
fn shown_number(value: &mut Value, precision: Precision) {
    let Some(v) = value.as_f64().filter(|v| v.is_finite() && v.fract() != 0.0) else { return };
    let kept = v as f32;
    if f64::from(kept) != v {
        return;
    }
    let as_f32 = |kept: f32| format!("{kept}").parse::<f64>().ok();
    let byte = |d: f64| f32::from(((d as f32).clamp(0.0, 1.0) * 255.0).round() as u8) / 255.0;
    let shown = match precision {
        Precision::Byte if byte(v).to_bits() == kept.to_bits() => shortest(kept, byte).or_else(|| as_f32(kept)),
        _ => as_f32(kept),
    };
    if let Some(number) = shown.and_then(serde_json::Number::from_f64) {
        *value = Value::Number(number);
    }
}

/// Every number in `value` (a json value's members and items too) as [`shown_number`] shows it.
fn shown_numbers(value: &mut Value, precision: Precision) {
    match value {
        Value::Number(_) => shown_number(value, precision),
        Value::Array(items) => items.iter_mut().for_each(|item| shown_numbers(item, precision)),
        Value::Object(members) => members.values_mut().for_each(|member| shown_numbers(member, precision)),
        _ => {}
    }
}

/// The value at a dotted `path` inside `value`, to change.
fn at_mut<'a>(value: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut at = value;
    for part in path.split('.').filter(|part| !part.is_empty()) {
        at = match at {
            Value::Object(members) => members.get_mut(part)?,
            Value::Array(items) => items.get_mut(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(at)
}

/// The value at a dotted `path` of `object`'s fields.
fn get<'a>(fields: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let mut at = fields.get(parts.next()?)?;
    for part in parts {
        at = match at {
            Value::Object(members) => members.get(part)?,
            Value::Array(items) => items.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(at)
}

/// Sets the value at a dotted `path` of `fields`, making the objects on the way.
fn set(fields: &mut Map<String, Value>, path: &str, value: Value) {
    let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
    match rest {
        None => {
            fields.insert(head.to_owned(), value);
        }
        Some(rest) => {
            let entry = fields.entry(head.to_owned()).or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            if let Some(members) = entry.as_object_mut() {
                set(members, rest, value);
            }
        }
    }
}

/// Takes the value at a dotted `path` out of `fields`; an object left empty on the way goes too.
fn take(fields: &mut Map<String, Value>, path: &str) -> Option<Value> {
    let (head, rest) = path.split_once('.').map_or((path, None), |(head, rest)| (head, Some(rest)));
    match rest {
        None => fields.remove(head),
        Some(rest) => {
            let taken = take(fields.get_mut(head)?.as_object_mut()?, rest);
            if fields.get(head).and_then(Value::as_object).is_some_and(Map::is_empty) {
                fields.remove(head);
            }
            taken
        }
    }
}

/// Whether `path` is `prefix` or a path inside it.
fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.'))
}

impl AgentNames {
    pub(crate) fn of(described: Option<&Value>) -> Self {
        let mut types = BTreeMap::new();
        let mut precision = BTreeMap::new();
        for (ty, def) in described.and_then(|described| described["types"].as_object()).into_iter().flatten() {
            let kept: Vec<(String, Precision)> = def
                .get("agentPrecision")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(path, kind)| match kind.as_str()? {
                    "f32" => Some((path.clone(), Precision::F32)),
                    "byte" => Some((path.clone(), Precision::Byte)),
                    _ => None,
                })
                .collect();
            if !kept.is_empty() {
                precision.insert(ty.clone(), kept);
            }
            let mut all = def.get("agentNames").and_then(Value::as_object).map(|names| names_of(names, None)).unwrap_or_default();
            // Names by a word the object holds (`agentNamesBy`): a line's `kind.start` is its `kind.a`,
            // an arc's `kind.start` its own angle.
            if let (Some(member), Some(words)) = (def["agentNamesBy"]["member"].as_str(), def["agentNamesBy"]["names"].as_object()) {
                for (word, names) in words {
                    if let Some(names) = names.as_object() {
                        all.extend(names_of(names, Some((member.to_owned(), word.clone()))));
                    }
                }
            }
            if !all.is_empty() {
                types.insert(ty.clone(), all);
            }
        }
        Self { types, precision }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.types.is_empty() && self.precision.is_empty()
    }

    /// The stored value at `path` of an object of `ty` (a field, or a path inside a json field),
    /// its numbers shown at the precision they are kept.
    fn values_out(&self, ty: &str, path: &str, value: &mut Value) {
        for (kept, precision) in self.precision.get(ty).into_iter().flatten() {
            if under(path, kept) {
                shown_numbers(value, *precision);
            } else if under(kept, path)
                && let Some(inner) = at_mut(value, &kept[path.len() + 1..])
            {
                shown_numbers(inner, *precision);
            }
        }
    }

    fn names(&self, ty: &str) -> &[Name] {
        self.types.get(ty).map_or(&[], Vec::as_slice)
    }

    /// An object's stored fields as the agent reads them: each agent name in place of the stored
    /// members it stands for, where the object holds them (a name for a member its variant does
    /// not have is left out, and the stored member of the same name stays).
    pub(crate) fn fields_out(&self, ty: &str, fields: &mut Map<String, Value>) {
        for (field, value) in fields.iter_mut() {
            self.values_out(ty, field, value);
        }
        // Every name reads the object as stored: what one name sets is never read again by
        // another (a line's `kind.end`, from `b`, is no `kind.endAngle`, whose stored path is
        // `kind.end`).
        let stored = fields.clone();
        // A stored null is no value: a member of a name that holds none is left out, never null
        // (`frame` of an unturned box has no `rotation`).
        let value_at = |path: &str| get(&stored, path).filter(|value| !value.is_null());
        let mut shown: Vec<(&str, Value)> = Vec::new();
        for name in self.names(ty).iter().filter(|name| Self::applies(name, &stored)) {
            // The stored fields the name reads go, with a null field holding its members (an
            // auto-sized text's `size: null` beside its `frame`).
            for (_, path) in &name.stored {
                take(fields, path);
                let root = path.split('.').next().unwrap_or(path);
                if fields.get(root).is_some_and(Value::is_null) {
                    fields.remove(root);
                }
            }
            if !name.stored.iter().any(|(_, path)| value_at(path).is_some()) {
                continue;
            }
            let value = match &name.stored[..] {
                [(None, path)] => value_at(path).cloned().unwrap_or(Value::Null),
                parts if name.items => {
                    if !parts.iter().all(|(_, path)| value_at(path).is_some()) {
                        continue;
                    }
                    Value::Array(parts.iter().filter_map(|(_, path)| value_at(path).cloned()).collect())
                }
                parts => Value::Object(parts.iter().filter_map(|(member, path)| Some((member.clone()?, value_at(path)?.clone()))).collect()),
            };
            shown.push((&name.agent, value));
        }
        for (agent, value) in shown {
            set(fields, agent, value);
        }
    }

    /// Whether `name` applies to an object whose fields are `fields`: always, or, for a name
    /// scoped by a word (`agentNamesBy`), when its member holds that word.
    fn applies(name: &Name, fields: &Map<String, Value>) -> bool {
        name.when.as_ref().is_none_or(|(member, word)| get(fields, member).and_then(Value::as_str) == Some(word.as_str()))
    }

    /// The names that apply to a change of an object of `ty` whose word is not known (an edit of
    /// a path): the names every object has.
    fn unscoped(&self, ty: &str) -> impl Iterator<Item = &Name> {
        self.names(ty).iter().filter(|name| name.when.is_none())
    }

    /// The agent's paths for a stored `path` of an object of `ty` a change names (`position` ->
    /// `frame`, `position.x` -> `frame.x`, `kind.a` -> `kind.start`); itself where no name stands
    /// for it. A whole field stands as the agent names' fields, a path inside one as each name's
    /// path.
    pub(crate) fn paths_out(&self, ty: &str, path: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let whole = !path.contains('.');
        for name in self.unscoped(ty) {
            for (place, stored) in &name.stored {
                let shown = if whole && (under(path, stored) || under(stored, path)) {
                    // A whole field: the name as a whole (`rotation`, `position` -> `frame`).
                    name.agent.split('.').next().unwrap_or(&name.agent).to_owned()
                } else if under(path, stored) {
                    let rest = &path[stored.len()..];
                    match place {
                        None => format!("{}{rest}", name.agent),
                        Some(place) => format!("{}.{place}{rest}", name.agent),
                    }
                } else if under(stored, path) {
                    // A change of a member holding the stored one: the name's place.
                    match place {
                        None => name.agent.clone(),
                        Some(place) => format!("{}.{place}", name.agent),
                    }
                } else {
                    continue;
                };
                if !out.contains(&shown) {
                    out.push(shown);
                }
            }
        }
        if out.is_empty() {
            out.push(path.to_owned());
        }
        out
    }

    /// The stored paths an agent's `path` of `ty` stands for (`frame` -> `position.x`,
    /// `position.y`, `size.width`, …; `frame.x` -> `position.x`); `None` when it is no agent name.
    pub(crate) fn paths_in(&self, ty: &str, path: &str) -> Option<Vec<String>> {
        self.paths_in_by(self.names(ty).iter(), path)
    }

    /// [`AgentNames::paths_in`] among `names`.
    fn paths_in_by<'a>(&self, names: impl Iterator<Item = &'a Name>, path: &str) -> Option<Vec<String>> {
        for name in names {
            if path == name.agent {
                return Some(name.stored.iter().map(|(_, stored)| stored.clone()).collect());
            }
            if let Some(rest) = path.strip_prefix(&name.agent).and_then(|rest| rest.strip_prefix('.')) {
                let (head, tail) = rest.split_once('.').map_or((rest, ""), |(head, tail)| (head, tail));
                for (place, stored) in &name.stored {
                    match place {
                        Some(place) if place == head => {
                            return Some(vec![if tail.is_empty() { stored.clone() } else { format!("{stored}.{tail}") }]);
                        }
                        None => return Some(vec![format!("{stored}.{rest}")]),
                        _ => {}
                    }
                }
            }
        }
        None
    }

    /// The stored paths of agent `fields` a premise or a query names, in any type that declares
    /// them (the caller does not know the object's type): every other name stays.
    pub(crate) fn fields_in_any(&self, fields: &[String], keep: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for field in fields {
            let declared: Vec<&Name> = self.types.values().flatten().filter(|name| name.agent == *field || under(field, &name.agent)).collect();
            let mut stored: Vec<String> = self.types.values().filter_map(|names| self.paths_in_by(names.iter(), field)).flatten().collect();
            // The name itself stays where it may also be a stored member: always for a premise
            // (holding more never drops protection), and wherever a name holds for some objects
            // of a type only (an arc's `kind.start` is its own).
            if stored.is_empty() || keep || declared.iter().any(|name| name.when.is_some()) {
                stored.insert(0, field.clone());
            }
            for path in stored {
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
        out
    }

    /// A `set` of an agent name: the stored writes it stands for, each a field or a member path
    /// inside a json field, which a batch's `set` writes alone (`frame {x: 10}` -> `set
    /// position.x 10`; the members not given stay); `None` when `field` is no agent name, or
    /// names stored members differently in several types. A value that is not the name's shape is
    /// refused.
    pub(crate) fn set_in(&self, field: &str, value: &Value) -> Option<Result<Vec<(String, Value)>, String>> {
        let mut declared = self.types.values().flatten().filter(|name| name.agent == field);
        let name = declared.next()?;
        if name.when.is_some() || declared.any(|other| other != name) {
            return None;
        }
        let wrong = |shape: &str| Err(format!("`{field}` is {shape}, as the object's `{field}` reads"));
        Some(match &name.stored[..] {
            [(None, path)] => Ok(vec![(path.clone(), value.clone())]),
            stored if name.items => match value.as_array().filter(|items| items.len() == stored.len()) {
                Some(items) => Ok(stored.iter().zip(items).map(|((_, path), item)| (path.clone(), item.clone())).collect()),
                None => wrong(&format!("a list of {}", stored.len())),
            },
            stored => match value.as_object() {
                None => wrong("an object"),
                Some(members) => match members.keys().find(|member| !stored.iter().any(|(place, _)| place.as_deref() == Some(member.as_str()))) {
                    Some(unknown) => {
                        let known: Vec<String> = stored.iter().filter_map(|(place, _)| place.clone()).collect();
                        Err(format!("`{field}` has no `{unknown}`: its members are {}", known.join(", ")))
                    }
                    None => Ok(stored.iter().filter_map(|(place, path)| Some((path.clone(), members.get(place.as_deref()?)?.clone()))).collect()),
                },
            },
        })
    }

    /// A batch's operations with each `set` of an agent name as the `set`s of the stored members it
    /// writes ([`AgentNames::set_in`]), and how many stored operations each one became.
    pub(crate) fn ops_in(&self, ops: &[Value]) -> Result<(Vec<Value>, Vec<usize>), String> {
        let mut out = Vec::new();
        let mut spans = Vec::new();
        for (index, op) in ops.iter().enumerate() {
            let writes = op["field"].as_str().filter(|_| op["op"] == "set").and_then(|field| self.set_in(field, &op["value"]));
            match writes {
                None => {
                    out.push(op.clone());
                    spans.push(1);
                }
                Some(Err(message)) => return Err(format!("ops[{index}]: {message}")),
                Some(Ok(writes)) => {
                    spans.push(writes.len());
                    for (path, value) in writes {
                        let mut write = op.clone();
                        write["field"] = json!(path);
                        write["value"] = value;
                        out.push(write);
                    }
                }
            }
        }
        Ok((out, spans))
    }

    /// A change set as the agent reads it: created objects' `values` and `fields`, changed
    /// objects' `fields` and `edits`, in the agent names.
    pub(crate) fn changes(&self, set: &mut Value) {
        if self.is_empty() {
            return;
        }
        for item in set.get_mut("created").and_then(Value::as_array_mut).into_iter().flatten() {
            let ty = item["type"].as_str().unwrap_or_default().to_owned();
            if let Some(values) = item.get_mut("values").and_then(Value::as_object_mut) {
                self.fields_out(&ty, values);
            }
            self.fields_list(&ty, item);
        }
        for item in set.get_mut("changed").and_then(Value::as_array_mut).into_iter().flatten() {
            let ty = item["type"].as_str().unwrap_or_default().to_owned();
            self.fields_list(&ty, item);
            if let Some(edits) = item.get_mut("edits").and_then(Value::as_array_mut) {
                let mut shown = Vec::new();
                for edit in edits.drain(..) {
                    shown.extend(self.edit_out(&ty, edit));
                }
                *edits = shown;
            }
        }
    }

    /// An item's `fields` in the agent names.
    fn fields_list(&self, ty: &str, item: &mut Value) {
        let Some(fields) = item.get_mut("fields").and_then(Value::as_array_mut) else { return };
        let mut shown: Vec<Value> = Vec::new();
        for field in fields.iter().filter_map(Value::as_str) {
            for path in self.paths_out(ty, field) {
                if !shown.iter().any(|known| known == path.as_str()) {
                    shown.push(Value::String(path));
                }
            }
        }
        *fields = shown;
    }

    /// One edit (`{field, before, after}`) in the agent names: a path inside a stored member as the
    /// agent's path with the same values; a whole field as the agent names it holds, each with its
    /// part of the values (`frame` `{x, y}` for a change of `position`).
    fn edit_out(&self, ty: &str, mut edit: Value) -> Vec<Value> {
        let Some(field) = edit["field"].as_str().map(str::to_owned) else { return vec![edit] };
        // One shift of many members (`{field: "kind.*.x", keys: ["defpt", "p13"], shift}`): each
        // key is the member the agent names (`p13` -> `p1`), and the pattern the agent's path.
        if field.contains('*')
            && let Some(keys) = edit.get("keys").and_then(Value::as_array).cloned()
        {
            let at = field.split('.').position(|part| part == "*").unwrap_or(0);
            let mut pattern = field.clone();
            let shown: Vec<Value> = keys
                .iter()
                .map(|key| {
                    let Some(key) = key.as_str() else { return key.clone() };
                    let stored = field.replacen('*', key, 1);
                    match self.paths_out(ty, &stored).as_slice() {
                        [one] if *one != stored => {
                            let parts: Vec<&str> = one.split('.').collect();
                            if parts.len() == field.split('.').count() {
                                pattern =
                                    parts.iter().enumerate().map(|(index, part)| if index == at { "*" } else { *part }).collect::<Vec<_>>().join(".");
                            }
                            json!(parts.get(at).copied().unwrap_or(key))
                        }
                        _ => json!(key),
                    }
                })
                .collect();
            edit["keys"] = Value::Array(shown);
            edit["field"] = json!(pattern);
            return vec![edit];
        }
        for side in ["before", "after"] {
            self.values_out(ty, &field, &mut edit[side]);
        }
        let touches = |name: &Name| name.stored.iter().any(|(_, path)| under(path, &field) || under(&field, path));
        // An edit of a path inside a field does not say the object's word (`kind.kind`): only the
        // names every object has apply, so a leaf edit a scoped name touches (`kind.a.y` of a
        // line) keeps its stored path, as the change's `fields` do ([`AgentNames::paths_out`]).
        if field.contains('.') && !self.unscoped(ty).any(touches) || !self.names(ty).iter().any(touches) {
            return vec![edit];
        }
        if field.contains('.') {
            let paths = self.paths_out(ty, &field);
            if let [one] = paths.as_slice()
                && self.paths_in(ty, one).is_some_and(|stored| stored.iter().any(|stored| under(&field, stored)))
            {
                let mut edit = edit;
                edit["field"] = json!(one);
                return vec![edit];
            }
        }
        let side = |value: &Value| {
            let mut fields = Map::new();
            set(&mut fields, &field, value.clone());
            self.fields_out(ty, &mut fields);
            fields
        };
        let (before, after) = (side(&edit["before"]), side(&edit["after"]));
        let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
        keys.sort();
        keys.dedup();
        keys.into_iter()
            .filter(|key| before.get(*key) != after.get(*key))
            .map(|key| {
                let mut shown = edit.clone();
                shown["field"] = json!(key);
                shown["before"] = before.get(key).cloned().unwrap_or(Value::Null);
                shown["after"] = after.get(key).cloned().unwrap_or(Value::Null);
                if let Some(shown) = shown.as_object_mut() {
                    shown.remove("named");
                }
                shown
            })
            .collect()
    }

    /// The kit's description as an agent reads it: each type's fields with its agent names in
    /// place of the stored fields they take whole (a json value of the name's members), and the
    /// declaration left out. A name scoped by a word (`agentNamesBy`) is added beside the stored
    /// fields, which stay for the objects of every other word: a description lists one set of
    /// fields per type, so it says the name's word in the name's description, and a stored field
    /// of the name's own name is left as it is.
    pub(crate) fn described_out(&self, described: &mut Value) {
        for (ty, names) in &self.types {
            let Some(def) = described["types"].get_mut(ty).and_then(Value::as_object_mut) else { continue };
            def.remove("agentNames");
            let Some(fields) = def.get_mut("fields").and_then(Value::as_object_mut) else { continue };
            for name in names {
                if name.agent.contains('.') {
                    continue;
                }
                let members: Vec<String> = name.stored.iter().filter_map(|(place, _)| place.clone()).collect();
                let stands: Vec<String> = name.stored.iter().map(|(_, path)| path.clone()).collect();
                let whole: Vec<String> = stands.iter().filter(|path| !path.contains('.')).cloned().collect();
                let mut def = match &name.stored[..] {
                    [(None, path)] => fields.get(path.as_str()).cloned().unwrap_or_else(|| json!({ "kind": "json" })),
                    _ if name.items => json!({ "kind": "json", "valueKind": "array" }),
                    _ => {
                        json!({ "kind": "json", "members": members.iter().map(|member| (member.clone(), json!({}))).collect::<Map<String, Value>>() })
                    }
                };
                if name.stored.len() > 1 {
                    def["description"] = json!(format!("{} ({})", if name.items { "A list" } else { "An object" }, members.join(", ")));
                }
                if let Some((member, word)) = &name.when {
                    if !fields.contains_key(&name.agent) {
                        let said = def.get("description").and_then(Value::as_str).map(|said| format!("{said}. ")).unwrap_or_default();
                        def["description"] =
                            json!(format!("{said}On an object whose `{member}` is `{word}`, in place of `{}`.", stands.join("`, `")));
                        fields.insert(name.agent.clone(), def);
                    }
                    continue;
                }
                for path in &whole {
                    fields.remove(path.as_str());
                }
                // A field the name takes part of (`position` for `position.x`) goes when every
                // member path in it is the name's.
                for path in stands.iter().filter(|path| path.contains('.')) {
                    let root = path.split('.').next().unwrap_or(path);
                    let others = names
                        .iter()
                        .filter(|other| other.when.is_none())
                        .flat_map(|other| other.stored.iter())
                        .filter(|(_, stored)| under(stored, root))
                        .count();
                    let named_members = fields.get(root).and_then(|def| def["members"].as_object()).map_or(0, Map::len);
                    if others >= named_members {
                        fields.remove(root);
                    }
                }
                fields.insert(name.agent.clone(), def);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> AgentNames {
        AgentNames::of(Some(&json!({ "types": { "Element": {
            "fields": { "position": { "kind": "json" }, "size": { "kind": "json" }, "rotation": { "kind": "number" }, "name": { "kind": "string" } },
            "agentNames": { "frame": { "x": "position.x", "y": "position.y", "width": "size.width", "height": "size.height", "rotation": "rotation" } }
        }, "Entity": {
            "fields": { "kind": { "kind": "json" }, "insert": { "kind": "json" } },
            "agentNames": { "kind.start": "kind.a", "kind.end": "kind.b", "at": ["insert.x", "insert.y", "insert.z"] }
        } } })))
    }

    #[test]
    fn a_composed_member_reads_and_writes_as_one() {
        let names = board();
        let mut fields =
            json!({ "position": { "x": 1, "y": 2 }, "size": { "width": 3, "height": 4 }, "rotation": 5, "name": "A" }).as_object().cloned().unwrap();
        names.fields_out("Element", &mut fields);
        assert_eq!(Value::Object(fields.clone()), json!({ "frame": { "x": 1, "y": 2, "width": 3, "height": 4, "rotation": 5 }, "name": "A" }));
        let writes = names.set_in("frame", &json!({ "x": 9, "width": 8 })).unwrap().unwrap();
        assert_eq!(writes, [("size.width".into(), json!(8)), ("position.x".into(), json!(9))]);
        assert!(names.set_in("frame", &json!({ "z": 1 })).is_some_and(|refused| refused.is_err()));
        assert_eq!(names.set_in("name", &json!("B")), None);
        let at = names.set_in("at", &json!([1, 2, 3]));
        assert_eq!(at, Some(Ok(vec![("insert.x".into(), json!(1)), ("insert.y".into(), json!(2)), ("insert.z".into(), json!(3))])));
        assert_eq!(names.paths_out("Element", "position"), ["frame"]);
        assert_eq!(names.paths_out("Element", "position.x"), ["frame.x"]);
        assert_eq!(names.paths_out("Element", "name"), ["name"]);
        assert_eq!(names.paths_in("Element", "frame.width"), Some(vec!["size.width".to_owned()]));
        let mut fields = names.fields_in_any(&["frame".to_owned(), "name".to_owned()], false);
        fields.sort();
        assert_eq!(fields, ["name", "position.x", "position.y", "rotation", "size.height", "size.width"]);
        let mut held = names.fields_in_any(&["frame".to_owned()], true);
        held.sort();
        assert_eq!(held, ["frame", "position.x", "position.y", "rotation", "size.height", "size.width"], "a premise keeps the name too");
    }

    /// kition-board: a stored null is no value: an unturned box's `frame` has no `rotation`, an
    /// auto-sized text keeps no `size: null` beside its `frame`, a connector with only a null
    /// rotation has no `frame`.
    #[test]
    fn a_stored_null_reads_as_absent() {
        let names = board();
        let mut boxed =
            json!({ "position": { "x": 1, "y": 2 }, "size": { "width": 3, "height": 4 }, "rotation": null }).as_object().cloned().unwrap();
        names.fields_out("Element", &mut boxed);
        assert_eq!(Value::Object(boxed), json!({ "frame": { "x": 1, "y": 2, "width": 3, "height": 4 } }));
        let mut text = json!({ "position": { "x": 1, "y": 2 }, "size": null, "rotation": 0 }).as_object().cloned().unwrap();
        names.fields_out("Element", &mut text);
        assert_eq!(Value::Object(text), json!({ "frame": { "x": 1, "y": 2, "rotation": 0 } }));
        let mut connector = json!({ "rotation": null, "name": "C" }).as_object().cloned().unwrap();
        names.fields_out("Element", &mut connector);
        assert_eq!(Value::Object(connector), json!({ "name": "C" }));
    }

    #[test]
    fn a_renamed_member_and_a_list_read_as_the_agent_writes_them() {
        let names = board();
        let mut line = json!({ "kind": { "kind": "line", "a": { "x": 0 }, "b": { "x": 1 } }, "insert": { "x": 1, "y": 2, "z": 3 } })
            .as_object()
            .cloned()
            .unwrap();
        names.fields_out("Entity", &mut line);
        assert_eq!(Value::Object(line), json!({ "kind": { "kind": "line", "start": { "x": 0 }, "end": { "x": 1 } }, "at": [1, 2, 3] }));
        let mut arc = json!({ "kind": { "kind": "arc", "start": 30 } }).as_object().cloned().unwrap();
        names.fields_out("Entity", &mut arc);
        assert_eq!(Value::Object(arc), json!({ "kind": { "kind": "arc", "start": 30 } }), "a variant without `a` keeps its own `start`");
        assert_eq!(names.paths_out("Entity", "kind"), ["kind"]);
        assert_eq!(names.paths_out("Entity", "kind.a.x"), ["kind.start.x"]);
        assert_eq!(names.paths_out("Entity", "insert"), ["at"]);
    }

    #[test]
    fn a_change_set_speaks_the_agent_names() {
        let names = board();
        let mut set = json!({
            "created": [{ "id": "shape:a", "type": "Element", "fields": ["position", "rotation", "size"], "values": { "position": { "x": 1, "y": 2 }, "size": { "width": 3, "height": 4 }, "rotation": 0 } }],
            "changed": [{ "id": "shape:b", "type": "Element", "fields": ["position"], "edits": [{ "field": "position", "before": { "x": 1, "y": 2 }, "after": { "x": 5, "y": 2 } }] }]
        });
        names.changes(&mut set);
        assert_eq!(set["created"][0]["fields"], json!(["frame"]));
        assert_eq!(set["created"][0]["values"], json!({ "frame": { "x": 1, "y": 2, "width": 3, "height": 4, "rotation": 0 } }));
        assert_eq!(set["changed"][0]["fields"], json!(["frame"]));
        assert_eq!(set["changed"][0]["edits"], json!([{ "field": "frame", "before": { "x": 1, "y": 2 }, "after": { "x": 5, "y": 2 } }]));
    }

    /// kition-cad: a line's `kind.start`/`kind.end` are its stored `a`/`b`, while an arc keeps its
    /// own `start` and `end` angles, which the agent reads as `startAngle`/`endAngle`; a
    /// dimension's `p1`/`p2` are its stored `p13`/`p14`. Every name reads the stored object, so a
    /// line's `kind.end` is never taken again as `kind.endAngle`; a name scoped by the kind
    /// applies to that kind only; a premise keeps the name beside the stored path; a shift of many
    /// members names their keys as the agent does.
    #[test]
    fn names_scoped_by_a_kind_read_the_stored_object_once() {
        let names = AgentNames::of(Some(&json!({ "types": { "Entity": {
            "fields": { "kind": { "kind": "json" } },
            "agentNames": { "kind.p1": "kind.p13", "kind.p2": "kind.p14" },
            "agentNamesBy": { "member": "kind.kind", "names": {
                "line": { "kind.start": "kind.a", "kind.end": "kind.b" },
                "arc": { "kind.startAngle": "kind.start", "kind.endAngle": "kind.end" }
            } }
        } } })));
        let mut line = json!({ "kind": { "kind": "line", "a": [0, 0, 0], "b": [1, 1, 0] } }).as_object().cloned().unwrap();
        names.fields_out("Entity", &mut line);
        assert_eq!(Value::Object(line), json!({ "kind": { "kind": "line", "start": [0, 0, 0], "end": [1, 1, 0] } }));
        let mut arc = json!({ "kind": { "kind": "arc", "start": 30, "end": 90 } }).as_object().cloned().unwrap();
        names.fields_out("Entity", &mut arc);
        assert_eq!(Value::Object(arc), json!({ "kind": { "kind": "arc", "startAngle": 30, "endAngle": 90 } }));
        let mut held = names.fields_in_any(&["kind.start".to_owned()], true);
        held.sort();
        assert_eq!(held, ["kind.a", "kind.start"], "an arc's own `kind.start` stays held");
        assert_eq!(names.set_in("kind.start", &json!(1)), None, "a scoped name is no batch name");
        let mut set = json!({ "changed": [{ "id": "entity:1", "type": "Entity", "fields": ["kind.*.x"], "edits": [
            { "field": "kind.*.x", "count": 3, "keys": ["defpt", "p13", "p14"], "shift": { "by": 2 } }
        ] }] });
        names.changes(&mut set);
        assert_eq!(set["changed"][0]["edits"][0]["keys"], json!(["defpt", "p1", "p2"]), "{set}");
    }

    /// regressions (kition-cad): a leaf edit of a member a scoped name stands for came back as
    /// the whole field (`{field: "kind", before: {a: {y: 0}}}`) while `fields` said `kind.a.y`;
    /// and a scoped name that takes a whole stored field (a dimension's `textOverride`, its
    /// `text`) took that field out of the type for every kind.
    #[test]
    fn a_scoped_names_leaf_edit_and_description_keep_the_stored_member_of_every_other_word() {
        let names = AgentNames::of(Some(&json!({ "types": { "Entity": {
            "fields": { "kind": { "kind": "json" }, "text": { "kind": "text" }, "layer": { "kind": "string" } },
            "agentNames": { "kind.p1": "kind.p13" },
            "agentNamesBy": { "member": "kind.kind", "names": {
                "line": { "kind.start": "kind.a" },
                "dimension": { "textOverride": "text" }
            } }
        } } })));
        let mut set = json!({ "changed": [{ "id": "entity:1", "type": "Entity", "fields": ["kind.a.y"], "edits": [
            { "field": "kind.a.y", "before": 0, "after": 5 },
            { "field": "kind.p13.x", "before": 1, "after": 2 }
        ] }] });
        names.changes(&mut set);
        assert_eq!(set["changed"][0]["fields"], json!(["kind.a.y"]), "{set}");
        assert_eq!(
            set["changed"][0]["edits"],
            json!([{ "field": "kind.a.y", "before": 0, "after": 5 }, { "field": "kind.p1.x", "before": 1, "after": 2 }]),
            "a scoped leaf keeps its stored path; an unscoped one reads the agent's: {set}"
        );
        // A whole field still reads by the word it holds.
        let mut whole = json!({ "changed": [{ "id": "entity:1", "type": "Entity", "fields": ["kind"], "edits": [
            { "field": "kind", "before": { "kind": "line", "a": [0, 0, 0] }, "after": { "kind": "line", "a": [0, 5, 0] } }
        ] }] });
        names.changes(&mut whole);
        assert_eq!(whole["changed"][0]["edits"][0]["after"], json!({ "kind": "line", "start": [0, 5, 0] }), "{whole}");

        let mut described = json!({ "types": { "Entity": {
            "fields": { "kind": { "kind": "json" }, "text": { "kind": "text" }, "layer": { "kind": "string" } },
            "agentNamesBy": {}
        } } });
        names.described_out(&mut described);
        let fields = &described["types"]["Entity"]["fields"];
        assert_eq!(fields["text"], json!({ "kind": "text" }), "every other kind keeps its `text`: {described}");
        assert_eq!(fields["textOverride"]["kind"], "text", "{described}");
        assert!(fields["textOverride"]["description"].as_str().unwrap().contains("`kind.kind` is `dimension`, in place of `text`"), "{described}");
        assert!(fields.get("kind").is_some() && fields.get("layer").is_some(), "{described}");
    }

    #[test]
    fn a_stored_number_reads_as_the_shortest_decimal_kept_alike() {
        let names = AgentNames::of(Some(&json!({ "types": { "Layer": {
            "fields": { "opacity": { "kind": "number" }, "blur": { "kind": "json" } },
            "agentPrecision": { "opacity": "byte", "blur": "f32" }
        } } })));
        let byte = f64::from(f32::from(217u8) / 255.0);
        let mut fields = json!({ "opacity": byte, "blur": { "radius": f64::from(0.3f32), "steps": 3 } }).as_object().cloned().unwrap();
        names.fields_out("Layer", &mut fields);
        assert_eq!(Value::Object(fields), json!({ "opacity": 0.85, "blur": { "radius": 0.3, "steps": 3 } }));
        let mut f32_only = json!({ "opacity": f64::from(0.851f32) }).as_object().cloned().unwrap();
        names.fields_out("Layer", &mut f32_only);
        assert_eq!(f32_only["opacity"], json!(0.851), "no byte: its f32");
        let mut set = json!({ "changed": [{ "id": "layer:1", "type": "Layer", "fields": ["opacity"], "edits": [{ "field": "opacity", "before": 1.0, "after": byte }] }] });
        names.changes(&mut set);
        assert_eq!(set["changed"][0]["edits"][0]["after"], json!(0.85), "{set}");
    }

    #[test]
    fn describe_lists_the_agent_names() {
        let names = board();
        let mut described = json!({ "types": { "Element": {
            "fields": { "position": { "kind": "json", "members": { "x": {}, "y": {} } }, "size": { "kind": "json", "members": { "width": {}, "height": {} } }, "rotation": { "kind": "number" }, "name": { "kind": "string" } },
            "agentNames": {}
        } } });
        names.described_out(&mut described);
        let fields = described["types"]["Element"]["fields"].as_object().unwrap();
        let mut keys: Vec<_> = fields.keys().collect();
        keys.sort();
        assert_eq!(keys, ["frame", "name"]);
        assert!(described["types"]["Element"].get("agentNames").is_none());
    }
}
