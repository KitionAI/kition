// Copied from kition-sdk crates/kition-kits/src/tools/receipts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Receipts: every accepted write of `<prefix>_run` and `<prefix>_batch` answers what it
//! changed, so an agent need not inspect again to see it. The SDK computes it from the document's
//! data model, with no work in the kits:
//!
//! - `changes`: the change set of the whole call (KDM `KdmState::changes_since`, through the Kit
//!   Process Protocol's `model.version` before the first step and `model.changes` after the last),
//!   objects named by the ids the tools use (tool ids where the kit declares them); by default
//!   (`changes: "summary"`) at most [`DEFAULT_CAP`] objects across its lists and
//!   [`SUMMARY_BYTES`] in all ([`within_bytes`]), with `truncated`
//!   counting what was left out, and a created object by its id, type, place and the values that
//!   name it ([`summarized`]) alone; `changes: "all"` lists every object with every value, and
//!   `changes: "none"` leaves it out.
//! - `revision`: the document's revision after the call (`journal.rs`), set by the caller from
//!   the change set this records ([`Recorded`]), whatever the call asked to be answered.
//! - `changesUnavailable`: why there is no change set (`changes` is then `null`): a kit without an
//!   object model, a document replaced while the call ran, a file open in an editor that does not
//!   list the capability `changes`. Never an empty change set, which would read as "nothing
//!   changed".
//!
//! A file open in an editor that lists `changes` (C3b) gets the same receipt: the editor answers
//! the bridge's `version`, `changes` and `check` from its KDM state ([`Source::Editor`]).
//! - `diagnostics: { new, resolved }`: the kit's check (`file.check`) before the first step and
//!   after the last, matched by `code` and `target`; `check: false` skips both checks.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::errors::KitToolError;
use crate::bridge::LiveDocument;
use crate::manager::{Caller, KitError, KitManager};

/// How many objects a receipt lists at most across `created`, `changed`, `moved` and `deleted`.
pub const DEFAULT_CAP: usize = 50;

/// How long a summary's change set is at most, in bytes of its JSON: what a call changed is
/// answered beside its results, and must not crowd them out.
pub const SUMMARY_BYTES: usize = 8_000;

/// How much of it one object's edits and field names take. A first edit that states many at once
/// (`shift`) or where a long text changed (`span`) is whole even when it is longer.
const OBJECT_BYTES: usize = 2_000;

/// Stored fields that hold a file's own parts, by type: nothing an agent names, reads or writes,
/// so a summary says that they changed and not how.
const STORED_PARTS: [(&str, &str); 1] = [("Pdf", "overlay")];

/// The lists of a change set, in the order a cut receipt keeps their objects.
const LISTS: [&str; 4] = ["created", "changed", "moved", "deleted"];

/// What a call asks of its receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// `changes`: `None` for `"none"`, else the most objects listed (`None` inside for `"all"`,
    /// which also lists every value of a created object).
    pub changes: Option<Option<usize>>,
    /// `check`: run the kit's check before and after.
    pub check: bool,
}

/// The words `changes` takes: what the answer's change set holds.
pub const CHANGES_WORDS: [&str; 3] = ["summary", "all", "none"];

/// `changes` (`"summary"`, the default: capped and compact; `"all"`; `"none"`) and `check` (a
/// boolean, `true` when absent).
pub fn wanted(input: &Value) -> Result<Wanted, KitToolError> {
    let changes = match input.get("changes") {
        None | Some(Value::Null) => Some(Some(DEFAULT_CAP)),
        Some(Value::String(word)) if word == "summary" => Some(Some(DEFAULT_CAP)),
        Some(Value::String(word)) if word == "all" => Some(None),
        Some(Value::String(word)) if word == "none" => None,
        Some(other) => {
            return Err(KitToolError::invalid(format!(
                "`changes` is {other}: one of the words \"summary\" (the default: the objects the call changed, at most {DEFAULT_CAP}, each created one by its id, type, kind and name), \"all\" (every object with every value) or \"none\" (leave `changes` out)"
            )));
        }
    };
    let check = match input.get("check") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(check)) => *check,
        Some(other) => return Err(KitToolError::invalid(format!("`check` is {other}: a boolean (true by default)"))),
    };
    Ok(Wanted { changes, check })
}

/// What a write changed, for the document's journal: its whole change set, whatever the call
/// asked to be answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Recorded {
    Changes(Value),
    /// The kit has an object model but could not say (the document was replaced meanwhile).
    Unknown,
    /// The kit has no object model.
    NoModel,
}

/// What was read before the first step.
pub struct Before {
    /// The document's version, or why it has none (and whether that is for want of an object
    /// model).
    version: Result<String, (String, bool)>,
    /// The kit's diagnostics, when it checks documents and the call asked for them.
    diagnostics: Option<Vec<Value>>,
    editor_model: Option<Map<String, Value>>,
    projected: bool,
    projection_model: Option<Map<String, Value>>,
}

/// Why a kit cannot say what changed, from its answer to `model.version` or `model.changes`, and
/// whether that is for want of an object model.
fn unavailable(kit_name: &str, error: &KitError) -> (String, bool) {
    let text = error.to_string();
    if text.contains("method not found") || text.contains("has no object model") {
        (format!("{kit_name} has no object model, so it cannot say which objects a call changed"), true)
    } else {
        (format!("{kit_name} could not say what changed: {text}"), false)
    }
}

/// Where a receipt reads the document: a kit session's document through the Kit Process Protocol, or
/// the document in its open editor through the Kit AI bridge, when the editor lists the capability
/// `changes` (C3b: the bridge's `version`, `changes` and `check`, answered from the editor's
/// KDM state as `model.version`, `model.changes` and `file.check` are).
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Kit { kit_id: &'a str, document_id: &'a str },
    Editor(&'a LiveDocument),
}

impl Source<'_> {
    async fn snapshot(&self, kits: &KitManager) -> Option<Map<String, Value>> {
        match self {
            Self::Kit { kit_id, document_id } => {
                let view = kits.document(Caller::Agent, kit_id, document_id).await.ok()?;
                super::guard::objects(kits, &view).await
            }
            Self::Editor(document) => super::derived::editor_snapshot(kits, document).await,
        }
    }
    /// `model.version` or `model.changes` (`method`), with `params`.
    async fn model(&self, kits: &KitManager, kit_name: &str, method: &str, params: Map<String, Value>) -> Result<Value, (String, bool)> {
        match self {
            Self::Kit { kit_id, document_id } => {
                kits.model(Caller::Agent, kit_id, document_id, method, params).await.map_err(|error| unavailable(kit_name, &error))
            }
            Self::Editor(document) => {
                let tool = if method == "model.version" { "version" } else { "changes" };
                kits.bridge()
                    .call(document, tool, Value::Object(params))
                    .await
                    .map_err(|failure| (format!("{kit_name} could not say what changed in its open editor: {}", failure.message), false))
            }
        }
    }

    /// A batch of no operations that only loads `load`, sent as the agent: its answer.
    pub(crate) async fn load(&self, kits: &KitManager, load: Value) -> Option<Value> {
        let request = json!({ "origin": super::model::agent_origin(), "ops": [], "load": load });
        match self {
            Self::Kit { kit_id, document_id } => {
                let Value::Object(params) = request else { return None };
                kits.model(Caller::Agent, kit_id, document_id, "model.batch", params).await.ok()
            }
            Self::Editor(document) => kits.bridge().call(document, "batch", request).await.ok(),
        }
    }

    /// What the kit's object model describes (`model.describe`), as this server keeps it; a kit
    /// session is asked when the server has not read it yet.
    pub(crate) async fn described(&self, kits: &KitManager) -> Option<Value> {
        match self {
            Self::Kit { kit_id, document_id } => match kits.described(kit_id) {
                Some(described) => Some(described),
                None => kits.model(Caller::Agent, kit_id, document_id, "model.describe", Map::new()).await.ok(),
            },
            // The open editor is asked nothing more for an answer: what the server has read of
            // its description, if anything.
            Self::Editor(document) => kits.described(&document.kit),
        }
    }

    async fn diagnostics(&self, kits: &KitManager) -> Option<Vec<Value>> {
        match self {
            Self::Kit { kit_id, document_id } => match kits.check(Caller::Agent, kit_id, document_id).await {
                Ok(Some(answer)) => answer["diagnostics"].as_array().cloned(),
                _ => None,
            },
            Self::Editor(document) => kits.bridge().call(document, "check", json!({})).await.ok()?["diagnostics"].as_array().cloned(),
        }
    }
}

/// The document's version (`model.version`), or why there is none. In the open editor, the
/// version the call's journal was just brought up to, when it was (C3b).
async fn version(kits: &KitManager, kit_name: &str, source: Source<'_>) -> Result<String, (String, bool)> {
    if let (Source::Editor(_), Some(version)) = (source, super::version_before()) {
        return Ok(version);
    }
    let answer = source.model(kits, kit_name, "model.version", Map::new()).await?;
    answer["version"].as_str().map(str::to_owned).ok_or_else(|| (format!("{kit_name} answered no version"), false))
}

/// Reads what the receipt compares against, before the first step: the version always, since the
/// document's journal records every write's change set.
pub async fn before(kits: &KitManager, kit_name: &str, source: Source<'_>, wanted: Wanted) -> Before {
    let version = version(kits, kit_name, source).await;
    // The derived values before the write, read once for a document this server holds none of
    //.
    if let (Source::Kit { kit_id, document_id }, Ok(version)) = (source, &version) {
        super::derived::before_write(kits, kit_id, document_id, version, source.described(kits).await.as_ref()).await;
    }
    let diagnostics = if wanted.check { source.diagnostics(kits).await } else { None };
    let editor_model = match source {
        Source::Editor(document) => super::derived::editor_snapshot(kits, document).await,
        _ => None,
    };
    let projected =
        source.described(kits).await.is_some_and(|schema| schema["types"].as_object().into_iter().flatten().any(|(_, def)| def["projected"] == true));
    let projection_model = if projected {
        match source {
            Source::Editor(_) => editor_model.clone(),
            _ => source.snapshot(kits).await,
        }
    } else {
        None
    };
    Before { version, diagnostics, editor_model, projected, projection_model }
}

/// Supplement native changes with computed objects, including unsaved human editor edits.
pub(crate) fn projected_changes(
    described: Option<&Value>,
    before: Option<&Map<String, Value>>,
    after: Option<&Map<String, Value>>,
    changes: &mut Value,
) -> Result<(), &'static str> {
    let Some(described) = described.filter(|schema| schema["types"].as_object().into_iter().flatten().any(|(_, def)| def["projected"] == true))
    else {
        return Ok(());
    };
    let (Some(before), Some(after)) = (before, after) else { return Err("projected objects could not be compared before and after this write") };
    let schema = crate::drafts::schema_of(described).map_err(|_| "projected schema unavailable")?;
    let projected = |item: &Value| item["type"].as_str().is_some_and(|ty| schema.types.get(ty).is_some_and(|def| def.projected));
    let diff =
        kition_kdm::diff::diff_states(&json!({"objects":before}), &json!({"objects":after})).without_bookkeeping(&schema).to_recorded_json(&schema);
    for list in LISTS {
        let items = changes[list].as_array_mut().ok_or("projected change lists unavailable")?;
        items.retain(|item| !projected(item));
        items.extend(diff[list].as_array().into_iter().flatten().filter(|item| projected(item)).cloned());
    }
    for key in ["$text", "$marks"] {
        for (id, value) in diff[key].as_object().into_iter().flatten() {
            changes[key][id] = value.clone();
        }
    }
    Ok(())
}

/// Adds the receipt to a successful call's `answer`: `changes` (or `changes: null` and
/// `changesUnavailable`) and `diagnostics: { new, resolved }`; and records the whole change set
/// for the document's journal, which the caller reads ([`super::recorded`]).
pub async fn add(kits: &KitManager, kit_name: &str, source: Source<'_>, before: Before, wanted: Wanted, answer: &mut Value) {
    let unavailable_as = |answer: &mut Value, why: String| {
        if wanted.changes.is_some() {
            set_unavailable(answer, why);
        }
    };
    let recorded = match &before.version {
        Ok(since) => {
            let mut params = Map::new();
            params.insert("since".into(), Value::String(since.clone()));
            let mut found = source.model(kits, kit_name, "model.changes", params).await;
            if before.projected && found.is_ok() {
                let now = source.snapshot(kits).await;
                let described = source.described(kits).await;
                if let Ok(answer) = &mut found
                    && let Err(why) = projected_changes(described.as_ref(), before.projection_model.as_ref(), now.as_ref(), &mut answer["changes"])
                {
                    found = Err((why.into(), false));
                }
            }
            match found {
                Ok(found) => match found.get("changes").filter(|changes| changes.is_object()) {
                    Some(changes) if matches!(source, Source::Editor(_)) => {
                        let mut changes = changes.clone();
                        moved_whole(&mut changes);
                        if let Source::Editor(document) = source {
                            let after = super::derived::editor_snapshot(kits, document).await;
                            super::derived::editor_changes(before.editor_model.as_ref(), after.as_ref(), &mut changes);
                            super::derived::privatize(&mut changes, source.described(kits).await.as_ref());
                        }
                        super::carried::mark_from(kits, source, &mut changes).await;
                        // The editor's KDM state is followed from after this write (C3b).
                        if let Some(version) = found["version"].as_str() {
                            super::saw_version(version.to_owned());
                        }
                        if let Some(cap) = wanted.changes {
                            answer["changes"] = shown(kits, source, &changes, cap).await;
                        }
                        Recorded::Changes(changes)
                    }
                    Some(changes) => {
                        // The derived values the write changed.
                        let mut changes = changes.clone();
                        moved_whole(&mut changes);
                        if let Source::Kit { kit_id, document_id } = source {
                            let described = source.described(kits).await;
                            super::derived::after_write(
                                kits,
                                kit_id,
                                document_id,
                                described.as_ref(),
                                since,
                                found["version"].as_str(),
                                &mut changes,
                            )
                            .await;
                            // What the changes carry with them.
                            super::carried::mark(kits, kit_id, document_id, &mut changes).await;
                        }
                        if let Some(cap) = wanted.changes {
                            answer["changes"] = shown(kits, source, &changes, cap).await;
                        }
                        Recorded::Changes(changes)
                    }
                    None => {
                        let why = found["unavailable"].as_str().unwrap_or("the kit did not say why");
                        unavailable_as(answer, format!("the document was replaced while the call ran, so what it changed is not known ({why})"));
                        Recorded::Unknown
                    }
                },
                Err((why, no_model)) => {
                    unavailable_as(answer, why);
                    if no_model { Recorded::NoModel } else { Recorded::Unknown }
                }
            }
        }
        Err((why, no_model)) => {
            unavailable_as(answer, why.clone());
            if *no_model { Recorded::NoModel } else { Recorded::Unknown }
        }
    };
    super::record(recorded);
    if let Some(was) = before.diagnostics
        && let Some(now) = source.diagnostics(kits).await
    {
        answer["diagnostics"] = delta(&was, &now);
    }
}

/// A change set as an answer shows it (`changes`, and `others` through [`compacted`]): a shift of
/// many objects stated once (`footprint`) unless the call asked for `"all"`, at most
/// `cap` objects, and integer tool ids as numbers ([`IdForm`]). The journal keeps the change set as
/// it was, object by object.
async fn shown(kits: &KitManager, source: Source<'_>, changes: &Value, cap: Option<usize>) -> Value {
    let set = match cap {
        Some(_) => compacted(kits, source, changes).await,
        None => changes.clone(),
    };
    let mut set = capped(set, cap);
    let described = source.described(kits).await;
    if cap.is_some() {
        summarized(&mut set, described.as_ref());
    }
    IdForm::of(described.as_ref()).changes(&mut set);
    unrecorded(&mut set);
    set
}

/// The fields that name an object to a person, as kit-env reads labels: a created object's values
/// in a summary (a receipt's `changes` and `others`) keep these, when strings or numbers and not
/// another object's id, and its `position` fields.
pub(crate) const NAMING_FIELDS: [&str; 6] = ["name", "title", "label", "text", "caption", "kind"];

/// A summary's created objects (`changes: "summary"`, the default, in a receipt's `changes` and in
/// `others`): each by its id, type, place (`at`) and the values that name it and say where it is
/// ([`NAMING_FIELDS`], `position` fields), not every field's value, which `changes: "all"` answers.
pub(crate) fn summarized(set: &mut Value, described: Option<&Value>) {
    stored_parts(set);
    for created in set.get_mut("created").and_then(Value::as_array_mut).into_iter().flatten() {
        let ty = created["type"].as_str().unwrap_or_default().to_owned();
        let Some(created) = created.as_object_mut() else { continue };
        created.remove("fields");
        let def = described.map(|described| &described["types"][ty.as_str()]["fields"]);
        if let Some(values) = created.get_mut("values").and_then(Value::as_object_mut) {
            values.retain(|field, value| {
                let position = def.is_some_and(|fields| fields[field.as_str()]["position"] == true);
                // A naming field that holds another object (a shape's `text` body) names nothing.
                let holds = def.is_some_and(|fields| matches!(fields[field.as_str()]["kind"].as_str(), Some("ref" | "list" | "tree" | "map")));
                let naming = NAMING_FIELDS.contains(&field.as_str()) && (value.is_string() || value.is_number()) && !holds;
                position || naming
            });
            if values.is_empty() {
                created.remove("values");
            }
        }
    }
}

/// The fields of [`STORED_PARTS`] that changed, each by its name alone.
fn stored_parts(set: &mut Value) {
    for object in set.get_mut("changed").and_then(Value::as_array_mut).into_iter().flatten() {
        let ty = object["type"].as_str().unwrap_or_default().to_owned();
        for (_, field) in STORED_PARTS.iter().filter(|(of, _)| *of == ty) {
            let within = |path: &Value| {
                path.as_str().is_some_and(|path| path.strip_prefix(field).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')))
            };
            if let Some(edits) = object.get_mut("edits").and_then(Value::as_array_mut) {
                edits.retain(|edit| !within(&edit["field"]));
            }
            if let Some(fields) = object.get_mut("fields").and_then(Value::as_array_mut) {
                let mut named = false;
                fields.retain_mut(|path| {
                    if !within(path) {
                        return true;
                    }
                    *path = json!(field);
                    !std::mem::replace(&mut named, true)
                });
            }
        }
    }
}

/// How many bytes `value` is, as an answer writes it.
fn bytes(value: &Value) -> usize {
    value.to_string().len()
}

/// Adds `more` to `truncated`'s count of `what`.
fn left_out(set: &mut Value, what: &str, more: usize) {
    if more > 0 {
        if !set["truncated"].is_object() {
            set["truncated"] = json!({ "created": 0, "changed": 0, "moved": 0, "deleted": 0 });
        }
        set["truncated"][what] = json!(set["truncated"][what].as_u64().unwrap_or(0) + more as u64);
    }
}

/// The room a summary's objects have: [`SUMMARY_BYTES`] less what `truncated` takes.
const ROOM: usize = SUMMARY_BYTES - 200;

/// The member that counts, while a set is cut, what was cut from the object or the edit it is in: an
/// object or an edit left out later takes its count along.
const CUT: &str = "$cut";

/// What was cut from an object: edits and field names.
#[derive(Clone, Copy, Default)]
struct Cut {
    edits: usize,
    fields: usize,
}

impl Cut {
    fn of(object: &Value) -> Self {
        let count = |at: usize| object[CUT][at].as_u64().unwrap_or(0) as usize;
        Self { edits: count(0), fields: count(1) }
    }

    /// Adds this to what `object` says was cut from it.
    fn note(self, object: &mut Value) {
        let was = Self::of(object);
        if self.edits + self.fields > 0 {
            object[CUT] = json!([was.edits + self.edits, was.fields + self.fields]);
        }
    }
}

/// The change set of a summary in [`SUMMARY_BYTES`], the last thing done to it, when its times are
/// in seconds: the edits and field names of one object in [`OBJECT_BYTES`]; then as many objects as
/// fit by what they are and which fields changed, taken from each list in turn as [`capped`] takes
/// them; then the edits there is room left for. `truncated` counts the objects left out, and of the
/// objects listed the edits, the field names and the long values left out.
pub(crate) fn within_bytes(set: &mut Value) {
    fn changed(set: &mut Value) -> impl Iterator<Item = &mut Value> {
        set.get_mut("changed").and_then(Value::as_array_mut).into_iter().flatten()
    }
    if !set.is_object() || bytes(set) <= OBJECT_BYTES {
        return;
    }
    changed(set).for_each(|object| shorter(object, OBJECT_BYTES));
    if bytes(set) > ROOM {
        let unstated = fewer_prints(set, ROOM / 2);
        left_out(set, "changed", unstated);
        let bare = |set: &Value| {
            let mut bare = set.clone();
            for object in changed(&mut bare).filter_map(Value::as_object_mut) {
                object.remove("edits");
            }
            bare
        };
        let named = bare(set);
        let objects = LISTS.iter().map(|list| set[*list].as_array().map_or(0, Vec::len)).sum::<usize>();
        let cap = (0..=objects).rev().find(|cap| bytes(&capped(named.clone(), Some(*cap))) <= ROOM).unwrap_or(0);
        if cap < objects {
            let before = set["truncated"].take();
            *set = capped(set.take(), Some(cap));
            for (what, count) in before.as_object().into_iter().flatten() {
                left_out(set, what, count.as_u64().unwrap_or(0) as usize);
            }
        }
        let mut room = ROOM.saturating_sub(bytes(&bare(set)));
        for object in changed(set).filter(|object| object["edits"].is_array()) {
            // The member's own spelling counts too: `"edits":[],`.
            let taken = fewer_edits(object, room.saturating_sub(12));
            room = room.saturating_sub(if object["edits"].is_array() { taken + 12 } else { 0 });
        }
    }
    let (mut cut, mut values) = (Cut::default(), 0);
    let mut whole = |edits: &mut Value| {
        for edit in edits.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
            values += edit.remove(CUT).and_then(|count| count.as_u64()).unwrap_or(0) as usize;
        }
    };
    for object in changed(set) {
        let of = Cut::of(object);
        cut = Cut { edits: cut.edits + of.edits, fields: cut.fields + of.fields };
        if let Some(object) = object.as_object_mut() {
            object.remove(CUT);
            object.get_mut("edits").into_iter().for_each(&mut whole);
        }
    }
    for print in set.get_mut("footprint").and_then(Value::as_array_mut).into_iter().flatten() {
        print.get_mut("edits").into_iter().for_each(&mut whole);
    }
    left_out(set, "edits", cut.edits);
    left_out(set, "fields", cut.fields);
    left_out(set, "values", values);
}

/// The footprint in `room` bytes: of a change stated for very many objects the first
/// [`DEFAULT_CAP`] ids, no value longer than a text is given, and no entry that then does not fit.
/// How many objects it no longer states.
fn fewer_prints(set: &mut Value, room: usize) -> usize {
    let Some(prints) = set.get_mut("footprint").and_then(Value::as_array_mut) else { return 0 };
    if prints.iter().map(|print| bytes(print) + 1).sum::<usize>() <= room {
        return 0;
    }
    let (mut unstated, mut size) = (0, 0);
    prints.retain_mut(|print| {
        let stated = stated_objects(print) as usize;
        if let Some(ids) = print.get_mut("ids").and_then(Value::as_array_mut) {
            ids.truncate(DEFAULT_CAP);
        }
        print.get_mut("edits").and_then(Value::as_array_mut).into_iter().flatten().for_each(without_long_values);
        let more = bytes(print) + 1;
        let fits = size + more <= room;
        if fits {
            size += more;
        }
        // Of a run of objects in order, `count` says how many without listing them.
        let listed = print["ids"].as_array().map_or(stated, Vec::len);
        unstated += stated - if fits { listed.min(stated) } else { 0 };
        fits
    });
    if prints.is_empty()
        && let Some(set) = set.as_object_mut()
    {
        set.remove("footprint");
    }
    unstated
}

/// `object`'s field names and edits in `room` bytes together, what was left out noted ([`CUT`]).
fn shorter(object: &mut Value, room: usize) {
    if bytes(&object["fields"]) + bytes(&object["edits"]) <= room {
        return;
    }
    if let Some(fields) = object.get_mut("fields").and_then(Value::as_array_mut) {
        let (was, mut size) = (fields.len(), 0);
        fields.retain(|field| {
            size += bytes(field) + 1;
            size <= room / 4
        });
        let fields = was - fields.len();
        Cut { edits: 0, fields }.note(object);
    }
    let left = room.saturating_sub(bytes(&object["fields"]));
    // The first edit is whole when it says much in one: how far many values shifted, or where a
    // long text changed.
    let first = object["edits"].get(0).filter(|edit| edit["shift"].is_object() || edit["span"].is_object() || edit["spans"].is_array()).map(bytes);
    fewer_edits(object, left.max(first.map_or(0, |size| size + 1)));
}

/// `object`'s edits in `room` bytes, in their order: each whole, else without its long values, else
/// left out, which is noted ([`CUT`]); `edits` goes when none fits. The bytes of those it keeps.
fn fewer_edits(object: &mut Value, room: usize) -> usize {
    let Some(edits) = object.get_mut("edits").and_then(Value::as_array_mut) else { return 0 };
    let (was, mut size) = (edits.len(), 0);
    edits.retain_mut(|edit| {
        if size + bytes(edit) + 1 > room {
            without_long_values(edit);
        }
        let more = bytes(edit) + 1;
        let fits = size + more <= room;
        size += if fits { more } else { 0 };
        fits
    });
    let left = was - edits.len();
    if edits.is_empty()
        && let Some(object) = object.as_object_mut()
    {
        object.remove("edits");
    }
    Cut { edits: left, fields: 0 }.note(object);
    size
}

/// `edit` without the values that are longer than a change set gives a text
/// (`kition_kdm::diff::EXCERPT_CHARS`, of its JSON; a text given by its start stays), their count
/// noted ([`CUT`]). A value is whole or not there: a part of its JSON is no value.
fn without_long_values(edit: &mut Value) {
    let long = |value: &Value| {
        let excerpt = value["excerpt"].is_string() && value["length"].is_u64();
        !excerpt && value.to_string().chars().count() > kition_kdm::diff::EXCERPT_CHARS + 2
    };
    let before = edit[CUT].as_u64().unwrap_or(0) as usize;
    let Some(edit) = edit.as_object_mut() else { return };
    edit.remove(CUT);
    let was = edit.len();
    edit.retain(|side, value| !(matches!(side.as_str(), "before" | "after") && long(value)));
    let cut = before + was - edit.len();
    if cut > 0 {
        edit.insert(CUT.into(), json!(cut));
    }
}

/// An object a call deleted and created again under the same id (a paragraph cut and pasted
/// elsewhere, which the kit stores as a new object with the old id) is one object moved: its
/// `deleted` and `created` entries become one `moved` entry from where it was to where it is, and
/// a `changed` entry for the values that differ. So the receipt and the premise guard see the move,
/// never a deletion of what still exists.
pub(crate) fn moved_whole(set: &mut Value) {
    let ids = |list: &str, set: &Value| -> Vec<String> {
        set[list].as_array().into_iter().flatten().filter_map(|item| item["id"].as_str().map(str::to_owned)).collect()
    };
    // The same object only when it keeps its type and stays in the same list (its holder and
    // field): an id given to an object of another type, or one taken to another list, stays a
    // deletion and a creation, as the guard and the receipts read them.
    let entry = |list: &str, id: &str, set: &Value| -> Option<(Value, Value, Value)> {
        let item = set[list].as_array()?.iter().find(|item| item["id"] == id)?;
        Some((item["type"].clone(), item["at"]["parent"].clone(), item["at"]["field"].clone()))
    };
    let created = ids("created", set);
    let again: Vec<String> = ids("deleted", set)
        .into_iter()
        .filter(|id| created.contains(id))
        .filter(|id| {
            let (was, now) = (entry("deleted", id, set), entry("created", id, set));
            matches!((was, now), (Some(was), Some(now)) if was == now && !was.1.is_null())
        })
        .collect();
    for id in again {
        let take = |set: &mut Value, list: &str| -> Option<Value> {
            let items = set.get_mut(list)?.as_array_mut()?;
            let at = items.iter().position(|item| item["id"] == id.as_str())?;
            Some(items.remove(at))
        };
        let (Some(was), Some(now)) = (take(set, "deleted"), take(set, "created")) else { continue };
        let ty = now.get("type").cloned().unwrap_or_else(|| was["type"].clone());
        if let Some(moved) = set.get_mut("moved").and_then(Value::as_array_mut) {
            moved.push(json!({ "id": id, "type": ty, "from": was.get("at").cloned().unwrap_or(Value::Null), "to": now.get("at").cloned().unwrap_or(Value::Null) }));
        }
        let before = was.get("$was").and_then(Value::as_object).cloned().unwrap_or_default();
        let after = now.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut names: Vec<&String> = before.keys().chain(after.keys()).collect();
        names.sort();
        names.dedup();
        let edits: Vec<Value> = names
            .into_iter()
            .filter(|name| before.get(*name) != after.get(*name) && !before.is_empty())
            .map(|name| json!({ "field": name, "before": before.get(name).cloned().unwrap_or(Value::Null), "after": after.get(name).cloned().unwrap_or(Value::Null) }))
            .collect();
        if !edits.is_empty()
            && let Some(changed) = set.get_mut("changed").and_then(Value::as_array_mut)
        {
            let fields: Vec<Value> = edits.iter().map(|edit| edit["field"].clone()).collect();
            changed.push(json!({ "id": id, "type": ty, "fields": fields, "edits": edits }));
        }
    }
}

/// A change set as answers show it: without what only the journal keeps (a deleted object's
/// `$was`, the times the premise guard replays).
pub(crate) fn unrecorded(set: &mut Value) {
    let mut span_bytes = 0;
    for edit in set
        .get_mut("changed")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .flat_map(|object| object.get_mut("edits").and_then(Value::as_array_mut).into_iter().flatten())
    {
        let Some(edit) = edit.as_object_mut() else { continue };
        for key in ["span", "spans"] {
            let size = edit.get(key).map_or(0, |span| span.to_string().len());
            if span_bytes + size > 65_536 {
                edit.remove(key);
                edit.insert("spansTruncated".into(), json!(true));
            } else {
                span_bytes += size;
            }
        }
    }
    if let Some(set) = set.as_object_mut() {
        set.remove("derived");
        set.remove("$unnamed");
        set.remove("$premises");
        set.remove("$objects");
        set.remove("$references");
        set.remove("$identity");
        set.remove("$text");
    }
    for deleted in set.get_mut("deleted").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(deleted) = deleted.as_object_mut() {
            deleted.remove("$was");
        }
    }
}

/// `changes` with its footprint ([`kition_kdm::footprint::with_footprint`]), the lists it names
/// read from the document as it is now, in one load; then, in each object's edits, many edits of
/// one leaf shifted by one amount stated once ([`leaf_runs`]), and the indexes a list's created,
/// deleted and moved objects shifted ([`index_shifts`]).
pub(crate) async fn compacted(kits: &KitManager, source: Source<'_>, changes: &Value) -> Value {
    let changed = changes["changed"].as_array().map_or(0, Vec::len);
    let mut lists = kition_kdm::footprint::lists(changes);
    let structural = structural_lists(changes);
    for place in &structural {
        if !lists.contains(place) {
            lists.push(place.clone());
        }
    }
    let mut items: std::collections::HashMap<(String, String), Vec<String>> = std::collections::HashMap::new();
    if (changed >= kition_kdm::footprint::MIN_RUN || !structural.is_empty()) && !lists.is_empty() {
        // A list that is a field of its parent in one load; one at a path through a ref
        // (`comp.layers` of a motion kit's item) by following it.
        let (direct, paths): (Vec<&Place>, Vec<&Place>) = lists.iter().partition(|(_, field)| !field.contains('.'));
        let load: Vec<Value> = direct.iter().map(|(parent, field)| json!({ "target": parent, "fields": [field] })).collect();
        let loaded = if load.is_empty() { None } else { source.load(kits, Value::Array(load)).await };
        for ((parent, field), object) in direct.iter().zip(loaded.as_ref().and_then(|answer| answer["loaded"].as_array()).into_iter().flatten()) {
            if let Some(listed) = object["fields"][field].as_array() {
                items.insert((parent.clone(), field.clone()), listed.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect());
            }
        }
        for (parent, field) in paths {
            if let Some(listed) = list_at(kits, source, parent, field).await {
                items.insert((parent.clone(), field.clone()), listed);
            }
        }
    }
    let mut set = if changed < kition_kdm::footprint::MIN_RUN {
        kition_kdm::footprint::with_footprint(changes, &|_, _| None)
    } else {
        kition_kdm::footprint::with_footprint(changes, &|parent, field| items.get(&(parent.to_owned(), field.to_owned())).cloned())
    };
    leaf_runs(&mut set);
    index_shifts(&mut set, &items);
    set
}

/// A list: its owner and field.
type Place = (String, String);

/// The items of the list at `path` from `parent` (`comp.layers`: the ref `comp`, then its list
/// `layers`), one load a segment; `None` when a segment is no ref or list.
async fn list_at(kits: &KitManager, source: Source<'_>, parent: &str, path: &str) -> Option<Vec<String>> {
    let mut at = parent.to_owned();
    let segments: Vec<&str> = path.split('.').collect();
    for (index, segment) in segments.iter().enumerate() {
        let answer = source.load(kits, json!([{ "target": at, "fields": [segment] }])).await?;
        let value = &answer["loaded"][0]["fields"][*segment];
        if index + 1 == segments.len() {
            return value.as_array()?.iter().map(|item| item.as_str().map(str::to_owned)).collect();
        }
        at = value.as_str()?.to_owned();
    }
    None
}

/// The lists a change set's created, deleted and moved objects changed.
fn structural_lists(changes: &Value) -> Vec<(String, String)> {
    let mut lists: Vec<(String, String)> = Vec::new();
    let mut add = |position: &Value| {
        if let (Some(parent), Some(field)) = (position["parent"].as_str(), position["field"].as_str()) {
            let place = (parent.to_owned(), field.to_owned());
            if !lists.contains(&place) {
                lists.push(place);
            }
        }
    };
    for list in ["created", "deleted"] {
        for item in changes[list].as_array().into_iter().flatten() {
            add(&item["at"]);
        }
    }
    for item in changes["moved"].as_array().into_iter().flatten() {
        add(&item["from"]);
        add(&item["to"]);
    }
    lists
}

/// A path's items with each numeric segment but the first replaced (`keys.3.time` →
/// `keys.*.time`, and the number): the edits of one leaf of many items of one list.
fn leaf_pattern(path: &str) -> Option<(String, String)> {
    let segments: Vec<&str> = path.split('.').collect();
    let at = segments.iter().rposition(|segment| segment.parse::<usize>().is_ok())?;
    let mut pattern = segments.clone();
    let index = pattern[at].to_owned();
    pattern[at] = "*";
    Some((pattern.join("."), index))
}

/// In each changed object, at least [`kition_kdm::footprint::MIN_RUN`] edits of one leaf of the
/// items of one held list (`keys.0.time`, `keys.1.time`, …) shifted by one amount (200 keys moved
/// half a second) stated once: `{ field: "<list>.*.<leaf>", named?, count, shift: { by } }` in
/// place of those edits, and `fields` likewise. `changes: "all"` lists each.
fn leaf_runs(set: &mut Value) {
    for item in set.get_mut("changed").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(edits) = item.get("edits").and_then(Value::as_array).cloned() else { continue };
        if edits.len() < kition_kdm::footprint::MIN_RUN {
            continue;
        }
        // Each edit's pattern and amount; the runs of one pattern and one amount.
        let mut runs: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for (at, edit) in edits.iter().enumerate() {
            let Some((pattern, _)) = edit["field"].as_str().and_then(leaf_pattern) else { continue };
            let Some(by) = kition_kdm::footprint::shift(&edit["before"], &edit["after"]) else { continue };
            runs.entry((pattern, by.to_string())).or_default().push(at);
        }
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        let mut told: Vec<Value> = Vec::new();
        let mut patterns: BTreeSet<String> = BTreeSet::new();
        for ((pattern, _), at) in runs.into_iter().filter(|(_, at)| at.len() >= kition_kdm::footprint::MIN_RUN) {
            let first = &edits[at[0]];
            let mut entry =
                json!({ "field": pattern, "count": at.len(), "shift": { "by": kition_kdm::footprint::shift(&first["before"], &first["after"]) } });
            if let Some((named, _)) = first["named"].as_str().and_then(leaf_pattern) {
                entry["named"] = json!(named);
            }
            patterns.insert(pattern);
            gone.extend(at);
            told.push(entry);
        }
        if told.is_empty() {
            continue;
        }
        let kept: Vec<Value> = edits.iter().enumerate().filter(|(at, _)| !gone.contains(at)).map(|(_, edit)| edit.clone()).chain(told).collect();
        let fields: BTreeSet<String> = kept.iter().filter_map(|edit| edit["field"].as_str().map(str::to_owned)).collect();
        item["edits"] = json!(kept);
        item["fields"] = json!(fields);
    }
}

/// The indexes a list's created, deleted and moved objects shifted, stated once per run of at
/// least [`kition_kdm::footprint::MIN_RUN`] items kept in the list whose index moved by one amount
/// (`{ parent, field, from, count, shift: { index } }` in `footprint`; the bottom layer moved to
/// the top of 200 shifts the 199 others by one): what the moved objects' `from` and `to` imply,
/// said. A list a footprint of a field already states is left as it is.
fn index_shifts(set: &mut Value, items: &std::collections::HashMap<(String, String), Vec<String>>) {
    let stated: BTreeSet<(String, String)> = set["footprint"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|print| Some((print["parent"].as_str()?.to_owned(), print["field"].as_str()?.to_owned())))
        .collect();
    let mut prints: Vec<Value> = Vec::new();
    for place in structural_lists(set) {
        let Some(listed) = items.get(&place).filter(|_| !stated.contains(&place)) else { continue };
        let at = |item: &Value, side: &str| {
            let position = &item[side];
            (position["parent"].as_str() == Some(place.0.as_str()) && position["field"].as_str() == Some(place.1.as_str()))
                .then(|| position["index"].as_u64().and_then(|index| usize::try_from(index).ok()))
                .flatten()
        };
        let mut removed: BTreeSet<usize> = BTreeSet::new();
        let mut added: BTreeSet<usize> = BTreeSet::new();
        for item in set["created"].as_array().into_iter().flatten() {
            added.extend(at(item, "at"));
        }
        for item in set["deleted"].as_array().into_iter().flatten() {
            removed.extend(at(item, "at"));
        }
        for item in set["moved"].as_array().into_iter().flatten() {
            removed.extend(at(item, "from"));
            added.extend(at(item, "to"));
        }
        // Each item kept: its index before, from its index now.
        let before = |index: usize| -> Option<usize> {
            if added.contains(&index) {
                return None;
            }
            let rank = index - added.range(..index).count();
            let mut seen = 0;
            let mut was = 0;
            loop {
                if !removed.contains(&was) {
                    if seen == rank {
                        return Some(was);
                    }
                    seen += 1;
                }
                was += 1;
            }
        };
        let shifts: Vec<Option<i64>> = (0..listed.len())
            .map(|index| before(index).and_then(|was| i64::try_from(index).ok()?.checked_sub(i64::try_from(was).ok()?)).filter(|by| *by != 0))
            .collect();
        let mut index = 0;
        while index < shifts.len() {
            let Some(by) = shifts[index] else {
                index += 1;
                continue;
            };
            let mut end = index + 1;
            while end < shifts.len() && shifts[end] == Some(by) {
                end += 1;
            }
            if end - index >= kition_kdm::footprint::MIN_RUN {
                prints.push(json!({ "parent": place.0, "field": place.1, "from": index, "count": end - index, "shift": { "index": by } }));
            }
            index = end;
        }
    }
    if !prints.is_empty() {
        let mut all = set["footprint"].as_array().cloned().unwrap_or_default();
        all.extend(prints);
        set["footprint"] = json!(all);
    }
}

/// How the answers name objects whose tool id is a whole number (a kit's `toolId` on an
/// `integer` field, no prefix, no parent: a clip `9`): as that number, the form the kit's commands
/// take, never as the string `"9"`, in change sets, conflicts, `_query` and a batch's
/// `loaded`. An object is named by its type; a position's parent by the type whose
/// field (or path through refs, `comp.layers`) the position names, when the schema says it; only
/// where it does not (no such type, or several that disagree) by its form, all digits.
#[derive(Debug, Default)]
pub(crate) struct IdForm {
    integer: std::collections::BTreeSet<String>,
    /// The kit's description, read for the types of parents and fields.
    described: Option<Value>,
    /// The agent's names for stored members (`agentNames`, KitObjectModel OM10): objects and
    /// change sets are told in them.
    names: super::names::AgentNames,
}

impl IdForm {
    pub(crate) fn of(described: Option<&Value>) -> Self {
        let mut integer = std::collections::BTreeSet::new();
        for (ty, def) in described.and_then(|described| described["types"].as_object()).into_iter().flatten() {
            let Some(tool) = def.get("toolId").filter(|tool| tool.is_object()) else { continue };
            let plain = tool["prefix"].as_str().is_none_or(str::is_empty) && tool.get("parent").is_none_or(Value::is_null);
            let field = tool["field"].as_str().unwrap_or_default();
            if plain && def["fields"][field]["kind"] == "integer" {
                integer.insert(ty.clone());
            }
        }
        Self { described: (!integer.is_empty()).then(|| described.cloned()).flatten(), integer, names: super::names::AgentNames::of(described) }
    }

    /// Whether the objects of `ty` have integer tool ids.
    fn is_integer(&self, ty: &str) -> bool {
        self.integer.contains(ty)
    }

    /// The type a path of fields from `ty` (`comp.layers`, positions skipped) ends at, with the
    /// last field's definition.
    fn walk<'a>(&'a self, ty: &str, path: &str) -> Option<&'a Value> {
        let types = self.described.as_ref()?.get("types")?;
        let mut ty = ty.to_owned();
        let segments: Vec<&str> = path.split('.').filter(|segment| segment.parse::<usize>().is_err()).collect();
        let (last, through) = segments.split_last()?;
        for segment in through {
            ty = types.get(&ty)?.get("fields")?.get(*segment)?.get("of")?.as_str()?.to_owned();
        }
        types.get(&ty)?.get("fields")?.get(*last)
    }

    /// Whether the parent of a position in `field` (of an object of `child` when known) has an
    /// integer tool id: `Some` when every type with such a list or tree field agrees, `None` when
    /// none has one or they disagree.
    fn parent_is_integer(&self, field: &str, child: Option<&str>) -> Option<bool> {
        let types = self.described.as_ref()?.get("types")?.as_object()?;
        let mut verdict: Option<bool> = None;
        for ty in types.keys() {
            let Some(def) = self.walk(ty, field) else { continue };
            let holds = matches!(def["kind"].as_str(), Some("list" | "tree")) && child.is_none_or(|child| def["of"] == child);
            if !holds {
                continue;
            }
            let integer = self.is_integer(ty);
            match verdict {
                Some(known) if known != integer => return None,
                _ => verdict = Some(integer),
            }
        }
        verdict
    }

    /// A position's parent (`{ parent, field }`) in the form of its type.
    fn parent(&self, position: &mut Value, child: Option<&str>) {
        let field = position["field"].as_str().unwrap_or_default().to_owned();
        match self.parent_is_integer(&field, child) {
            Some(true) => self.number(&mut position["parent"]),
            Some(false) => {}
            None => self.number(&mut position["parent"]),
        }
    }

    /// An id as a number when its object's type `ty` has integer tool ids.
    fn typed(&self, ty: Option<&str>, value: &mut Value) {
        if ty.is_some_and(|ty| self.is_integer(ty)) {
            self.number(value);
        }
    }

    /// Objects as a load answers them (`_query`'s `objects`, a batch's `loaded`): each object's
    /// id by its type, and the ids its ref, list and tree fields hold by the type they declare.
    pub(crate) fn loaded(&self, objects: &mut [Value]) {
        if !self.names.is_empty() {
            for object in objects.iter_mut() {
                let ty = object["type"].as_str().unwrap_or_default().to_owned();
                if let Some(fields) = object.get_mut("fields").and_then(Value::as_object_mut) {
                    self.names.fields_out(&ty, fields);
                }
            }
        }
        if self.integer.is_empty() {
            return;
        }
        for object in objects {
            let ty = object["type"].as_str().unwrap_or_default().to_owned();
            self.typed(Some(&ty), &mut object["id"]);
            let Some(fields) = object.get_mut("fields").and_then(Value::as_object_mut) else { continue };
            for (name, value) in fields.iter_mut() {
                let Some(def) = self.walk(&ty, name) else { continue };
                let of = def["of"].as_str();
                match def["kind"].as_str() {
                    Some("ref") => self.typed(of, value),
                    Some("list") => value.as_array_mut().into_iter().flatten().for_each(|item| self.typed(of, item)),
                    Some("tree") => {
                        for entry in value.as_array_mut().into_iter().flatten() {
                            for key in ["object", "parent"] {
                                if entry.get(key).is_some_and(Value::is_string) {
                                    self.typed(of, &mut entry[key]);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// An id of all digits as a number, when the kit has integer tool ids.
    fn number(&self, value: &mut Value) {
        if self.integer.is_empty() {
            return;
        }
        if let Some(number) = value
            .as_str()
            .filter(|text| !text.is_empty() && text.len() < 20 && text.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|text| text.parse::<u64>().ok())
        {
            *value = json!(number);
        }
    }

    /// A batch's `results`: each created object's id (`types`: each operation's type, for a
    /// `create`) in the form of its type.
    pub(crate) fn results(&self, types: &[Option<String>], results: &mut [Value]) {
        for (ty, result) in types.iter().zip(results.iter_mut()) {
            if ty.is_some() && result.is_string() {
                self.typed(ty.as_deref(), result);
            }
        }
    }

    /// A change set's ids (by their type), positions' parents and footprint parents.
    pub(crate) fn changes(&self, set: &mut Value) {
        if set.is_object() {
            self.names.changes(set);
        }
        if self.integer.is_empty() || !set.is_object() {
            return;
        }
        // Draft comparisons carry `texts` too: their ids take the same form as the receipt's
        // corresponding object, including an attributed text under its holder.
        let types: BTreeMap<String, String> = LISTS
            .iter()
            .flat_map(|list| set[*list].as_array().into_iter().flatten())
            .filter_map(|item| Some((item["id"].as_str()?.to_owned(), item["type"].as_str()?.to_owned())))
            .collect();
        for text in set.get_mut("texts").and_then(Value::as_array_mut).into_iter().flatten() {
            let ty = text["id"].as_str().and_then(|id| types.get(id));
            self.typed(ty.map(String::as_str), &mut text["id"]);
        }
        for list in LISTS {
            for item in set.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten() {
                let ty = item["type"].as_str().map(str::to_owned);
                self.typed(ty.as_deref(), &mut item["id"]);
                for side in ["at", "from", "to"] {
                    if item.get(side).is_some_and(Value::is_object) {
                        self.parent(&mut item[side], ty.as_deref());
                    }
                }
            }
        }
        for print in set.get_mut("footprint").and_then(Value::as_array_mut).into_iter().flatten() {
            // Objects stated by their ids: each id by its form.
            if let Some(ids) = print.get_mut("ids").and_then(Value::as_array_mut) {
                ids.iter_mut().for_each(|id| self.number(id));
                continue;
            }
            self.parent(print, None);
        }
    }

    /// A conflict's id, by its type `ty` when known, else
    /// by its form, and where it is now.
    pub(crate) fn conflict(&self, conflict: &mut Value, ty: Option<&str>) {
        if self.integer.is_empty() {
            return;
        }
        if conflict.get("id").is_some() {
            match ty {
                Some(ty) => self.typed(Some(ty), &mut conflict["id"]),
                None => self.number(&mut conflict["id"]),
            }
        }
        if conflict["now"].get("parent").is_some() {
            self.parent(&mut conflict["now"], None);
        }
    }
}

/// `changes: null` with `changesUnavailable`, unless the call left `changes` out.
pub fn set_unavailable(answer: &mut Value, why: String) {
    answer["changes"] = Value::Null;
    answer["changesUnavailable"] = Value::String(why);
}

/// What a write in a file's open editor that does not list the capability `changes` answers: no
/// change set, and why.
pub fn in_editor(answer: &mut Value, wanted: Wanted, editor: &str) {
    if wanted.changes.is_some() {
        set_unavailable(
            answer,
            format!("the file is open in its {editor} editor, which does not report what a call changed yet; inspect it to see the result"),
        );
    }
}

/// The arguments a writing tool takes for its receipt: `changes` and `check`.
pub fn input_properties() -> [(&'static str, Value); 2] {
    [
        (
            "changes",
            json!({ "type": "string", "enum": CHANGES_WORDS, "description": format!("What the answer's `changes` lists: \"summary\" (the default) the objects the call created, changed, moved and deleted, at most {DEFAULT_CAP} and {SUMMARY_BYTES} bytes in all with `truncated` counting the rest, a created object by its id, type, place and the values that name it (`kind`, `name`); \"all\" every object, a created one with every value; \"none\" leaves `changes` out.") }),
        ),
        (
            "check",
            json!({ "type": "boolean", "description": "Check the document before and after the call and answer `diagnostics: { new, resolved }`. Defaults to true; false skips both checks." }),
        ),
    ]
}

/// The sentence a writing tool's description adds about its receipt.
pub const DESCRIBED: &str = "The answer says what the call changed (`changes`: created, changed with each field before and after, moved, deleted, by the ids the inspect and query tools use; `revision`), so there is no need to inspect again just to see that, and which diagnostics it introduced or resolved (`diagnostics: { new, resolved }`); `changesUnavailable` says why when it cannot.";

/// How many changed objects a footprint entry stands for.
fn stated_objects(print: &Value) -> u64 {
    print["count"].as_u64().unwrap_or_else(|| print["ids"].as_array().map_or(0, Vec::len) as u64)
}

/// One line on a receipt for a call's summary: how many objects of each kind changed, and the
/// diagnostics the call introduced and resolved. Empty without a change set.
pub fn summary(answer: &Value) -> String {
    let mut parts = Vec::new();
    if answer["changes"].is_object() {
        // A footprint states changed objects that are in no list: `count` in a row, or its `ids`.
        let stated: u64 = answer["changes"]["footprint"].as_array().into_iter().flatten().map(stated_objects).sum();
        let count = |list: &str| {
            let listed = answer["changes"][list].as_array().map_or(0, Vec::len) as u64 + answer["changes"]["truncated"][list].as_u64().unwrap_or(0);
            if list == "changed" { listed + stated } else { listed }
        };
        let counts: Vec<String> =
            LISTS.iter().map(|list| (list, count(list))).filter(|(_, n)| *n > 0).map(|(list, n)| format!("{n} {list}")).collect();
        parts.push(if counts.is_empty() { "no object changed".to_owned() } else { format!("objects {}", counts.join(", ")) });
    }
    let diagnostics = |kind: &str| answer["diagnostics"][kind].as_array().map_or(0, Vec::len);
    if answer["diagnostics"].is_object() && diagnostics("new") + diagnostics("resolved") > 0 {
        parts.push(format!("{} new diagnostic(s), {} resolved", diagnostics("new"), diagnostics("resolved")));
    }
    if parts.is_empty() { String::new() } else { format!(" Changes: {}.", parts.join("; ")) }
}

/// The change set with at most `cap` objects across its lists (`None`: all), taken from each list
/// in turn so every kind of change shows; `truncated` counts what each list left out.
pub fn capped(changes: Value, cap: Option<usize>) -> Value {
    capped_by(changes, cap, &|_, _| 0)
}

/// [`capped`], the objects of a lower `rank` (given each object's list and entry) taken first:
/// within one rank, from each list in turn. The objects kept keep their order in their lists.
pub fn capped_by(mut changes: Value, cap: Option<usize>, rank: &dyn Fn(&str, &Value) -> u8) -> Value {
    let Some(cap) = cap else { return changes };
    let lengths: Vec<usize> = LISTS.iter().map(|list| changes[*list].as_array().map_or(0, Vec::len)).collect();
    if lengths.iter().sum::<usize>() <= cap {
        return changes;
    }
    // Each list's items by rank, in order.
    let mut ranks: std::collections::BTreeMap<u8, Vec<Vec<usize>>> = std::collections::BTreeMap::new();
    for (at, list) in LISTS.iter().enumerate() {
        for (index, item) in changes[*list].as_array().into_iter().flatten().enumerate() {
            ranks
                .entry(rank(list, item))
                .or_insert_with(|| vec![Vec::new(); LISTS.len()])
                .get_mut(at)
                .into_iter()
                .for_each(|items| items.push(index));
        }
    }
    let mut kept: Vec<std::collections::BTreeSet<usize>> = vec![std::collections::BTreeSet::new(); LISTS.len()];
    let mut left = cap;
    for lists in ranks.values() {
        let mut next = vec![0usize; LISTS.len()];
        while left > 0 {
            let mut took = false;
            for (at, items) in lists.iter().enumerate() {
                if left > 0
                    && let Some(index) = items.get(next[at])
                {
                    kept[at].insert(*index);
                    next[at] += 1;
                    left -= 1;
                    took = true;
                }
            }
            if !took {
                break;
            }
        }
    }
    let mut truncated = Map::new();
    for ((list, length), keep) in LISTS.iter().zip(&lengths).zip(&kept) {
        if let Some(items) = changes[*list].as_array_mut() {
            let mut index = 0;
            items.retain(|_| {
                index += 1;
                keep.contains(&(index - 1))
            });
        }
        truncated.insert((*list).to_owned(), json!(length - keep.len()));
    }
    changes["truncated"] = Value::Object(truncated);
    changes
}

/// The diagnostics `now` has that `was` had not (`new`) and those it no longer has (`resolved`),
/// matched by `code` and `target`, each as many times as it occurs.
pub fn delta(was: &[Value], now: &[Value]) -> Value {
    // A diagnostic is the same one while its code and what it is about are: the object (its
    // `objectId`, else its `path`), else the target without the members that count a part by its
    // place (`slide`, `page`), which a slide added before it moves; never its message, which may
    // name that place.
    let key = |diagnostic: &Value| {
        let target = diagnostic.get("target").cloned().unwrap_or(Value::Null);
        let about = match target.get("objectId").or_else(|| target.get("path")).filter(|id| !id.is_null()) {
            Some(id) => id.to_string(),
            None => {
                let mut stable = target.clone();
                if let Some(members) = stable.as_object_mut() {
                    for numbered in ["slide", "page", "index"] {
                        members.remove(numbered);
                    }
                }
                stable.to_string()
            }
        };
        (diagnostic["code"].to_string(), about)
    };
    let only = |these: &[Value], those: &[Value]| -> Vec<Value> {
        let mut unmatched: Vec<(String, String)> = those.iter().map(key).collect();
        these
            .iter()
            .filter(|diagnostic| match unmatched.iter().position(|other| *other == key(diagnostic)) {
                Some(at) => {
                    unmatched.remove(at);
                    false
                }
                None => true,
            })
            .cloned()
            .collect()
    };
    json!({ "new": only(now, was), "resolved": only(was, now) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn objects(prefix: &str, count: usize) -> Value {
        Value::Array((0..count).map(|at| json!({ "id": format!("{prefix}{at:03}"), "type": "T" })).collect())
    }

    /// regressions/issue-footprint-only-receipt: the same value given to four objects is stated once,
    /// in `footprint` alone; the summary counts them, and the published schema takes the entry.
    #[test]
    fn a_receipt_that_is_a_footprint_alone_says_what_changed() {
        let changed: Vec<Value> = (0..4)
            .map(|at| json!({ "id": format!("o{at}"), "type": "T", "fields": ["locked"], "edits": [{ "field": "locked", "before": false, "after": true }] }))
            .collect();
        let set = kition_kdm::footprint::with_footprint(&json!({ "created": [], "changed": changed, "moved": [], "deleted": [] }), &|_, _| None);
        assert_eq!(set["changed"], json!([]), "{set}");
        assert_eq!(set["footprint"][0]["edits"], json!([{ "field": "locked", "after": true }]), "{set}");
        assert_eq!(summary(&json!({ "changes": set })), " Changes: objects 4 changed.");
        let edits = &super::super::schemas::changes_schema()["properties"]["footprint"]["items"]["properties"]["edits"]["items"];
        assert_eq!(edits["required"], json!(["field"]), "an edit is told by `by` or by `after`: {edits}");
        assert!(edits["properties"]["after"].is_object(), "{edits}");
    }

    /// A summary of a call that changed much is 8,000 bytes at most, `truncated` and all: edits whole,
    /// without their long values or counted, every object that fits by its id and its fields.
    #[test]
    fn a_summary_keeps_to_its_bytes_and_counts_what_it_left_out() {
        let edit = |field: String, after: Value| json!({ "field": field, "before": null, "after": after });
        let object = |id: usize, edits: Vec<Value>| {
            let fields: Vec<Value> = edits.iter().map(|edit| edit["field"].clone()).collect();
            json!({ "id": format!("o:{id}"), "type": "T", "fields": fields, "edits": edits })
        };
        let set = |changed: Vec<Value>| json!({ "created": [], "changed": changed, "moved": [], "deleted": [] });
        let long = json!({ "words": "长文字".repeat(60) });
        let listed = |set: &Value, member: &str| -> usize {
            set["changed"].as_array().into_iter().flatten().map(|object| object[member].as_array().map_or(0, Vec::len)).sum()
        };
        let cut = |set: &Value, what: &str| set["truncated"][what].as_u64().unwrap_or(0) as usize;

        // One object with much in it: 2,000 bytes of it, the first edits whole, the rest counted.
        let mut one = set(vec![object(1, (0..60).map(|at| edit(format!("cells.{at}"), long.clone())).collect())]);
        within_bytes(&mut one);
        assert!(bytes(&one["changed"][0]) < OBJECT_BYTES + 100, "{one}");
        assert_eq!(one["changed"][0]["edits"][0]["after"], long, "{one}");
        let bare = one["changed"][0]["edits"].as_array().into_iter().flatten().filter(|edit| edit.get("after").is_none()).count();
        assert!(bare > 3 && cut(&one, "values") == bare, "{one}");
        assert_eq!((listed(&one, "edits") + cut(&one, "edits"), listed(&one, "fields") + cut(&one, "fields")), (60, 60), "{one}");

        // Many objects: all of them named, their edits as far as they go.
        let mut many = set((0..50).map(|at| object(at, (0..4).map(|n| edit(format!("f{n}"), long.clone())).collect())).collect());
        within_bytes(&mut many);
        assert!(bytes(&many) <= SUMMARY_BYTES, "{}", bytes(&many));
        assert_eq!(many["changed"].as_array().map(Vec::len), Some(50));
        assert_eq!(many["changed"][49]["fields"], json!(["f0", "f1", "f2", "f3"]));
        assert!(many["changed"][49].get("edits").is_none() && listed(&many, "edits") > 4, "{many}");
        assert_eq!((listed(&many, "edits") + cut(&many, "edits"), cut(&many, "changed")), (200, 0), "{many}");
        // The values are those of the edits given, not of the ones left out after them.
        let edits = many["changed"].as_array().into_iter().flatten().flat_map(|object| object["edits"].as_array().into_iter().flatten());
        assert_eq!(edits.filter(|edit| edit.get("after").is_none()).count(), cut(&many, "values"), "{many}");
        assert!(!many.to_string().contains(CUT), "{many}");

        // Objects that do not fit by name go whole: what was cut from them is not counted again.
        let mut names =
            set((0..20).map(|at| object(at, (0..100).map(|n| edit(format!("a.rather.long.field.name.{n}"), json!(n))).collect())).collect());
        within_bytes(&mut names);
        assert!(bytes(&names) <= SUMMARY_BYTES, "{}", bytes(&names));
        let kept = names["changed"].as_array().map_or(0, Vec::len);
        assert!(kept < 20 && kept + cut(&names, "changed") == 20, "{names}");
        assert_eq!((listed(&names, "edits") + cut(&names, "edits"), listed(&names, "fields") + cut(&names, "fields")), (kept * 100, kept * 100));

        // More than fits by name alone: from each list in turn, the counts together.
        let wide = |prefix: &str| {
            let items = (0..25).map(|at| json!({ "id": format!("{prefix}{at}"), "type": "T", "values": { "name": "n".repeat(400) } }));
            Value::Array(items.collect())
        };
        let mut wider = json!({ "created": wide("c"), "changed": [], "moved": [], "deleted": wide("d"),
            "truncated": { "created": 7, "changed": 0, "moved": 0, "deleted": 0 } });
        within_bytes(&mut wider);
        assert!(bytes(&wider) <= SUMMARY_BYTES, "{}", bytes(&wider));
        let count = |list: &str| wider[list].as_array().map_or(0, Vec::len);
        assert!(count("created") > 5 && count("created").abs_diff(count("deleted")) <= 1, "{wider}");
        assert_eq!((cut(&wider, "created") + count("created"), cut(&wider, "deleted") + count("deleted")), (32, 25));

        // Edits that say nothing take no room either.
        let mut empty =
            set((0..50).map(|at| json!({ "id": "i".repeat(111) + &format!("{at:02}"), "type": "T", "fields": ["items"], "edits": [] })).collect());
        within_bytes(&mut empty);
        assert!(bytes(&empty) <= SUMMARY_BYTES, "{}", bytes(&empty));
        assert_eq!((empty["changed"].as_array().map(Vec::len), empty.get("truncated")), (Some(50), None), "{empty}");

        // A set as long as there is room for is cut before its counts take it over.
        for more in 0..40 {
            let mut near = set(vec![object(1, (0..60).map(|at| edit(format!("f{at}"), long.clone())).collect())]);
            near["created"] =
                Value::Array((0..15).map(|at| json!({ "id": format!("c{at}"), "values": { "name": "n".repeat(350 + more) } })).collect());
            within_bytes(&mut near);
            assert!(bytes(&near) <= SUMMARY_BYTES, "{more}: {}", bytes(&near));
        }
    }

    /// What a footprint states for many objects at once keeps to the summary's bytes too, and the
    /// objects it no longer states are counted.
    #[test]
    fn a_summarys_footprint_keeps_to_its_bytes() {
        let ids = |count: usize| (0..count).map(|at| format!("shape:{at}")).collect::<Vec<_>>();
        let stating = |footprint: Value| json!({ "created": [], "changed": [], "moved": [], "deleted": [], "footprint": footprint });
        let counted = |set: &Value| summary(&json!({ "changes": set }));
        // One value given to thousands of objects: the first of them.
        let mut stated = stating(json!([{ "ids": ids(3_000), "edits": [{ "field": "locked", "after": true }] }]));
        within_bytes(&mut stated);
        assert!(bytes(&stated) < 2_000, "{stated}");
        assert_eq!(counted(&stated), " Changes: objects 3000 changed.");
        // A long value given to four: the four, without it.
        let mut long = stating(json!([{ "ids": ids(4), "edits": [{ "field": "data", "after": { "words": "w".repeat(10_000) } }] }]));
        within_bytes(&mut long);
        assert_eq!(long["footprint"], json!([{ "ids": ids(4), "edits": [{ "field": "data" }] }]));
        assert_eq!(long["truncated"]["values"], 1, "{long}");
        // Many of them: those that fit.
        let shift =
            |at: usize| json!({ "parent": format!("slide:{at}"), "field": "shapes", "from": 0, "count": 7, "shift": { "field": "x", "by": 3 } });
        let mut many = stating(Value::Array((0..200).map(shift).collect()));
        within_bytes(&mut many);
        assert!(bytes(&many) <= SUMMARY_BYTES, "{}", bytes(&many));
        assert_eq!(counted(&many), " Changes: objects 1400 changed.");
    }

    /// Many values shifted at once are one edit, whole; and what fits is as it was.
    #[test]
    fn a_summary_keeps_a_shift_whole_and_a_small_change_as_it_was() {
        let keys: Vec<String> = (0..200).map(|at| format!("annotation-{at}")).collect();
        let shifted = json!({ "field": "data.*.x", "count": 200, "keys": keys, "shift": { "by": 3 } });
        let name = json!({ "field": "name", "before": "A", "after": "B" });
        let set = |edits: Value| json!({ "created": [], "changed": [{ "id": "o:1", "type": "T", "fields": ["data"], "edits": edits }], "moved": [], "deleted": [] });
        let mut shift = set(json!([shifted, name]));
        within_bytes(&mut shift);
        assert_eq!(shift["changed"][0]["edits"], json!([shifted]));
        assert_eq!(shift["truncated"], json!({ "created": 0, "changed": 0, "moved": 0, "deleted": 0, "edits": 1 }));
        let small = set(json!([{ "field": "props", "before": null, "after": { "words": "w".repeat(500) } }]));
        let mut same = small.clone();
        within_bytes(&mut same);
        assert_eq!(same, small);
    }

    /// A file's own parts are no object an agent knows: that they changed is said, not how.
    #[test]
    fn a_summary_says_that_a_files_stored_parts_changed_and_not_how() {
        let part = |key: &str| json!({ "field": format!("overlay.{key}"), "before": null, "after": { "object": { "inline": "789c" } } });
        let mut set = json!({ "created": [], "moved": [], "deleted": [], "changed": [
            { "id": "pdf", "type": "Pdf", "fields": ["epoch", "overlay.4", "overlay.a.1"], "edits": [{ "field": "epoch", "after": "b" }, part("4"), part("a.1")] },
            { "id": "o:1", "type": "T", "fields": ["overlay.4"], "edits": [part("4")] }
        ] });
        summarized(&mut set, None);
        assert_eq!(
            set["changed"][0],
            json!({ "id": "pdf", "type": "Pdf", "fields": ["epoch", "overlay"], "edits": [{ "field": "epoch", "after": "b" }] })
        );
        assert_eq!(set["changed"][1]["edits"], json!([part("4")]), "another kit's field of that name");
    }

    #[test]
    fn a_receipt_is_cut_from_every_list_in_turn_and_says_what_it_left_out() {
        let changes = json!({ "created": objects("c", 40), "changed": objects("h", 3), "moved": [], "deleted": objects("d", 20) });
        let cut = capped(changes.clone(), Some(DEFAULT_CAP));
        let count = |list: &str| cut[list].as_array().map_or(0, Vec::len);
        assert_eq!((count("created"), count("changed"), count("moved"), count("deleted")), (27, 3, 0, 20));
        assert_eq!(cut["truncated"], json!({ "created": 13, "changed": 0, "moved": 0, "deleted": 0 }));
        assert_eq!(cut["created"][26]["id"], "c026", "the first objects of each list are kept");
        assert_eq!(capped(changes.clone(), None), changes, "\"all\" lifts the cap");
        let small = json!({ "created": objects("c", 2), "changed": [], "moved": [], "deleted": [] });
        assert_eq!(capped(small.clone(), Some(DEFAULT_CAP)), small, "nothing cut, no `truncated`");
    }

    /// regressions/issue-guard-id-forms: a conflict's id takes its type's form when the
    /// guard knows the type (a track named `2` stays `"2"`, a clip `2` is `2`), else the all-digits
    /// rule; a batch's created ids take their type's form.
    #[test]
    fn conflicts_and_results_name_ids_in_their_types_form() {
        let described = json!({ "root": "Timeline", "types": {
            "Timeline": { "fields": { "tracks": { "kind": "list", "of": "Track" } } },
            "Track": { "fields": { "name": { "kind": "string" }, "clips": { "kind": "list", "of": "Clip" } }, "toolId": { "field": "name", "prefix": "" } },
            "Clip": { "fields": { "id": { "kind": "integer" } }, "toolId": { "field": "id", "prefix": "" } }
        } });
        let form = IdForm::of(Some(&described));
        let mut track = json!({ "id": "2", "reason": "changed" });
        form.conflict(&mut track, Some("Track"));
        assert_eq!(track["id"], json!("2"));
        let mut clip = json!({ "id": "2", "reason": "changed" });
        form.conflict(&mut clip, Some("Clip"));
        assert_eq!(clip["id"], json!(2));
        let mut unknown = json!({ "id": "7", "reason": "unknown" });
        form.conflict(&mut unknown, None);
        assert_eq!(unknown["id"], json!(7));
        let mut results = vec![json!("12"), json!(null), json!("V3")];
        form.results(&[Some("Clip".to_owned()), None, Some("Track".to_owned())], &mut results);
        assert_eq!(results, [json!(12), json!(null), json!("V3")]);
    }

    #[test]
    fn diagnostics_match_by_code_and_target() {
        let todo = json!({ "code": "k.todo", "severity": "warning", "target": {}, "message": "a" });
        let on = |id: &str| json!({ "code": "k.empty", "severity": "error", "target": { "objectId": id }, "message": id });
        let reworded = json!({ "code": "k.todo", "severity": "warning", "target": {}, "message": "another wording" });
        let found = delta(&[todo.clone(), on("a")], &[reworded, on("b")]);
        assert_eq!(found, json!({ "new": [on("b")], "resolved": [on("a")] }));
        assert_eq!(delta(&[], &[]), json!({ "new": [], "resolved": [] }));
        // A slide added before the object moves it to slide 2, and the message names the slide:
        // the same diagnostic, neither new nor resolved.
        let placed = |slide: u64| json!({ "code": "slide.text-overlap", "severity": "warning", "message": format!("runs into another on slide {slide}"), "target": { "objectId": "shape:a", "path": "shape:a", "slide": slide } });
        assert_eq!(delta(&[placed(1)], &[placed(2)]), json!({ "new": [], "resolved": [] }));
        let part = |slide: u64, id: u64| json!({ "code": "slide.empty", "target": { "slide": slide, "slideId": id } });
        assert_eq!(delta(&[part(1, 7)], &[part(2, 7)]), json!({ "new": [], "resolved": [] }), "a part by its id");
        assert_eq!(delta(&[part(1, 7)], &[part(1, 8)]), json!({ "new": [part(1, 8)], "resolved": [part(1, 7)] }));
    }

    /// A summary names a created object by its id, type, place and naming values; every value is
    /// `changes: "all"`'s.
    #[test]
    fn a_summary_names_created_objects_without_their_values() {
        let mut set = json!({ "created": [
            { "id": "shape:a", "type": "Shape", "fields": ["frame", "kind", "name", "style"], "values": { "frame": { "x": 1 }, "kind": "shape", "name": "Box", "style": {} }, "at": { "parent": "slide:1", "field": "shapes", "index": 0 } },
            { "id": "tag:1", "type": "Tag", "fields": ["color"], "values": { "color": "red" } }
        ], "changed": [{ "id": "x", "type": "T", "fields": ["name"], "edits": [] }], "moved": [], "deleted": [] });
        summarized(&mut set, None);
        assert_eq!(
            set["created"],
            json!([
                { "id": "shape:a", "type": "Shape", "values": { "kind": "shape", "name": "Box" }, "at": { "parent": "slide:1", "field": "shapes", "index": 0 } },
                { "id": "tag:1", "type": "Tag" }
            ])
        );
        assert_eq!(set["changed"][0]["fields"], json!(["name"]), "a change keeps the fields it changed");
    }

    /// A paragraph cut and pasted under its id is one moved object, with what changed in it.
    #[test]
    fn an_object_deleted_and_created_under_one_id_is_moved() {
        let mut set = json!({
            "created": [{ "id": "para:7", "type": "Paragraph", "fields": ["text"], "values": { "text": "Hello" }, "at": { "parent": "body", "field": "paragraphs", "index": 4 } }],
            "changed": [],
            "moved": [],
            "deleted": [{ "id": "para:7", "type": "Paragraph", "fields": [], "at": { "parent": "body", "field": "paragraphs", "index": 1 }, "$was": { "text": "Hello" } }]
        });
        moved_whole(&mut set);
        assert_eq!(
            set["moved"],
            json!([{ "id": "para:7", "type": "Paragraph", "from": { "parent": "body", "field": "paragraphs", "index": 1 }, "to": { "parent": "body", "field": "paragraphs", "index": 4 } }])
        );
        assert_eq!(
            (set["created"].as_array().map(Vec::len), set["deleted"].as_array().map(Vec::len), set["changed"].as_array().map(Vec::len)),
            (Some(0), Some(0), Some(0))
        );
        let mut other =
            json!({ "created": [{ "id": "para:8", "type": "P" }], "changed": [], "moved": [], "deleted": [{ "id": "para:7", "type": "P" }] });
        let kept = other.clone();
        moved_whole(&mut other);
        assert_eq!(other, kept, "different ids stay a deletion and a creation");
        let at = |field: &str| json!({ "parent": "root", "field": field, "index": 0 });
        for (was, now) in [(("Item", at("items")), ("Other", at("items"))), (("Item", at("items")), ("Item", at("other")))] {
            let mut set = json!({ "created": [{ "id": "A", "type": now.0, "at": now.1 }], "changed": [], "moved": [], "deleted": [{ "id": "A", "type": was.0, "at": was.1 }] });
            let kept = set.clone();
            moved_whole(&mut set);
            assert_eq!(set, kept, "another type, or another list: a deletion and a creation");
        }
    }

    #[test]
    fn a_call_asks_for_its_receipt_with_changes_and_check() {
        assert_eq!(wanted(&json!({})).ok(), Some(Wanted { changes: Some(Some(DEFAULT_CAP)), check: true }));
        assert_eq!(wanted(&json!({ "changes": "all", "check": false })).ok(), Some(Wanted { changes: Some(None), check: false }));
        assert_eq!(wanted(&json!({ "changes": "none" })).ok().map(|wanted| wanted.changes), Some(None));
        assert_eq!(wanted(&json!({ "changes": "summary" })).ok().map(|wanted| wanted.changes), Some(Some(Some(DEFAULT_CAP))));
        assert!(wanted(&json!({ "changes": "some" })).is_err());
        // One way to say it: words, not a boolean or a boolean's spelling.
        for refused in [json!(false), json!(true), json!("false"), json!("true")] {
            let error = wanted(&json!({ "changes": refused })).err().map(|error| error.message).unwrap_or_default();
            assert!(error.contains("\"none\"") && error.contains("\"summary\""), "{refused}: {error}");
        }
        assert!(wanted(&json!({ "check": "yes" })).is_err());
    }
}
