// Copied from kition-sdk crates/kition-kits/src/tools.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Kit tools (KHP A3): for every kit, inspect a file, search its commands, and
//! edit it by running them: `<prefix>_inspect`, `<prefix>_commands`, and `<prefix>_run`, named
//! and worded from the kit's definition (its `kit.json`). The object-model tools `<prefix>_query`
//! and `<prefix>_batch` (`model.rs`) read and edit the document as typed objects, with argument
//! schemas generated from the kit's `model.describe`; `<prefix>_check` reports what the kit finds
//! wrong with the document (standard 2.0 A21 to A23), so the agent can verify its own edits. Every failure carries a structured error
//! code (`errors.rs`) beside its message. An agent may edit a draft instead of
//! the live document (standard 2.0 A12, `draft: true`), and asks for its review with
//! `<prefix>_draft_ready` (or takes it back with `<prefix>_draft_reopen`); merging or
//! discarding a draft is the person's alone, never a tool.
//!
//! One implementation serves every harness: Kition's own agent and any MCP client (DeepSeek
//! Harness through `dsh-mcp-client`, and others) through `mcp.rs`. A file open in a kit editor
//! is edited live through the Kit AI bridge (A7); otherwise through the kit's headless
//! executable on its `agent` connection, so the kit enforces the workspace and the agent role.

mod carried;
mod context;
pub(crate) mod derived;
mod errors;
mod export;
pub(crate) use export::free_name;
mod files;
mod found;
mod given;
pub(crate) mod guard;
pub(crate) mod history;
mod inputs;
pub mod journal;
mod later;
pub mod media;
pub mod model;
pub(crate) mod names;
mod outside;
pub(crate) mod reads;
pub mod receipts;
pub mod schemas;
mod selector;
mod shared;
/// Time at the agent boundary, shared with `kition-kit-server`.
pub(crate) use kition_kit_process_protocol::seconds as time;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value, json};

pub use errors::{ErrorCode, KitToolError};

use crate::bridge::{BridgeFailure, LiveDocument};
use crate::definitions::{KitExport, known};
use crate::drafts::{self, DraftState};
use crate::manager::{Caller, CommandView, DocumentView, ExecuteFailure, KitDefinition, KitError, KitManager, PreviewRequest, SaveFailure};
use kition_kit::paging::STEP_RESULT_LIMIT;
use kition_kit::schema::editor_only_instead;
use kition_kit_process_protocol::types::CommandInfo;
use kition_kit_process_protocol::{ErrorReason, Origin};

const PREVIEW_SIZE: u32 = 1024;
const MAX_COMMANDS: usize = 12;

/// The most steps one `<prefix>_run` takes (KHP A1, its schema's `maxItems`).
const MAX_STEPS: usize = 50;
/// Commands a page when `<prefix>_commands` lists every command (no query, KHP A5b): the default
/// and the most a page may hold. A page also stops at [`PAGE_BUDGET`] characters, so a kit's whole
/// catalogue (485 commands for Doc) is listed in a few pages of one line each.
const DEFAULT_LISTED: usize = 200;
const MAX_LISTED: usize = 500;
/// The most characters a page of the whole listing holds (one command at least).
const PAGE_BUDGET: usize = 24_000;

/// What a kit tool does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Inspect,
    Commands,
    Run,
    /// The agent asks the person to review its draft (standard 2.0 A12).
    DraftReady,
    /// The agent takes its draft back to keep working on it.
    DraftReopen,
    /// Read objects from the document's object model.
    Query,
    /// Edit the document's object model with one `model/batch`.
    Batch,
    /// The kit's diagnostics on the document (standard 2.0 A22).
    Check,
    /// Write the document to a new file in a format the kit exports (KHP A41).
    Export,
    /// A new, empty file of a kind the kit creates (KHP A41).
    Create,
}

impl Action {
    pub const ALL: [Action; 10] = [
        Action::Inspect,
        Action::Commands,
        Action::Run,
        Action::DraftReady,
        Action::DraftReopen,
        Action::Query,
        Action::Batch,
        Action::Check,
        Action::Export,
        Action::Create,
    ];

    fn suffix(self) -> &'static str {
        match self {
            Action::Inspect => "inspect",
            Action::Commands => "commands",
            Action::Run => "run",
            Action::DraftReady => "draft_ready",
            Action::DraftReopen => "draft_reopen",
            Action::Query => "query",
            Action::Batch => "batch",
            Action::Check => "check",
            Action::Export => "export",
            Action::Create => "create",
        }
    }

    /// Whether the tool changes files: edits, or a new file (an export, a created file).
    pub fn writes(self) -> bool {
        matches!(self, Action::Run | Action::Batch | Action::Export | Action::Create)
    }
}

/// How a harness runs kit tools: Kition's agent passes the run's choice of live or draft editing
/// (the agent UI's setting); a tool call's own `draft` argument wins over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallOptions {
    /// Edit drafts unless a call says `draft: false`.
    pub draft: bool,
    /// How a write that passes `basis` is checked against what others changed since.
    pub guard: Guard,
    /// Refuse `<prefix>_run` and `<prefix>_batch` without `basis` (`--require-basis`).
    pub require_basis: bool,
    /// The host's own write (`origin: "system"` on a gateway connection that showed the host's
    /// token): `<prefix>_run` steps run as the app named by the label, never as an agent, so they
    /// are no step in any undo history and the editor says the app made them.
    pub system: Option<SystemOrigin>,
}

/// The label of a host's system write (`originLabel`, such as `emailsync`): 1 to 64 letters,
/// digits, `-`, `_` or `.`, as the Kit Process Protocol takes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SystemOrigin {
    label: [u8; 64],
    len: u8,
}

impl SystemOrigin {
    /// The label a system write carries when the host names none.
    pub const DEFAULT_LABEL: &'static str = kition_kit_process_protocol::types::SYSTEM_LABEL;

    /// `label` as a system origin, or `None` when it is no origin label.
    pub fn new(label: &str) -> Option<Self> {
        if !kition_kit_process_protocol::types::is_origin_label(label) {
            return None;
        }
        let mut bytes = [0; 64];
        bytes[..label.len()].copy_from_slice(label.as_bytes());
        Some(Self { label: bytes, len: u8::try_from(label.len()).ok()? })
    }

    pub fn label(&self) -> &str {
        std::str::from_utf8(&self.label[..usize::from(self.len)]).unwrap_or(Self::DEFAULT_LABEL)
    }
}

impl std::fmt::Debug for SystemOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SystemOrigin").field(&self.label()).finish()
    }
}

/// How a write with `basis` is checked against the changes others made since (the server's
/// `--guard`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Guard {
    /// Refuse a write whose premises others changed: a target or its part deleted or relocated,
    /// a field it replaces (a batch) or any field of its target (a command step) changed.
    #[default]
    Premise,
    /// Refuse a write whenever anyone else changed the document since `basis`.
    Epoch,
    /// Never refuse; still say what others changed.
    Off,
}

impl Guard {
    /// `premise`, `epoch` or `off`, as `--guard` takes them.
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "premise" => Self::Premise,
            "epoch" => Self::Epoch,
            "off" => Self::Off,
            _ => return None,
        })
    }
}

/// One kit tool as a harness offers it to a model.
#[derive(Clone, Debug)]
pub struct KitToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments.
    pub input_schema: Value,
    /// Whether the tool changes files (`<prefix>_run`, `<prefix>_batch`, `<prefix>_export`).
    pub writes: bool,
}

/// A rendered preview of the document, for the model to see.
#[derive(Clone, Debug)]
pub struct Preview {
    pub caption: String,
    pub png: Vec<u8>,
}

/// A tool's answer: a one-line summary, its canonical output, and previews.
#[derive(Clone, Debug)]
pub struct KitToolOutput {
    pub summary: String,
    pub output: Value,
    pub previews: Vec<Preview>,
}

impl KitToolOutput {
    pub(crate) fn new(summary: String, output: Value) -> Self {
        Self { summary, output, previews: Vec::new() }
    }

    /// The answer as an agent is sent it: the summary, and the output as JSON, its times as their
    /// exact seconds ([`time`]).
    pub(crate) fn text(&self) -> String {
        format!("{}\n{}", self.summary, time::to_string(&self.output))
    }
}

pub type KitToolResult = Result<KitToolOutput, KitToolError>;

pub fn tool_name(kit: &KitDefinition, action: Action) -> String {
    if unified() {
        return format!("kit_{}", action.suffix());
    }
    format!("{}_{}", kit.agent.prefix, action.suffix())
}

/// One entry point for every kit: tools named `kit_<action>`, routed by the extension of the
/// call's `path`, so the tool list does not grow with the number of kits (`kition-kits-mcp
/// --unified`). Off unless a program turns it on, for the whole process.
static UNIFIED: AtomicBool = AtomicBool::new(false);

/// Turns the unified tool set on or off for this process.
pub fn set_unified(on: bool) {
    UNIFIED.store(on, Ordering::Relaxed);
}

/// Whether the tools are the unified set (`kit_<action>`).
pub fn unified() -> bool {
    UNIFIED.load(Ordering::Relaxed)
}

/// The kit and action of a unified tool call (`kit_run` on `report.xlsx` is Sheet's run).
fn unified_route(name: &str, input: &Value) -> Option<(&'static KitDefinition, Action)> {
    let suffix = name.strip_prefix("kit_")?;
    let action = Action::ALL.into_iter().find(|action| action.suffix() == suffix)?;
    let extension = extension_of(input.get("path")?.as_str()?)?;
    let kit = known().into_iter().find(|kit| kit.extensions.contains(&extension.as_str()))?;
    Some((kit, action))
}

/// The extension of the file `path` names, lowercase and without the dot: what picks the kit of a
/// unified call.
pub(crate) fn extension_of(path: &str) -> Option<String> {
    let (_, extension) = path.trim().rsplit_once('.')?;
    (!extension.is_empty() && !extension.contains(['/', '\\'])).then(|| extension.to_ascii_lowercase())
}

/// The kit and action the call of `name` with `input` runs: a kit's own tool by its name, a unified
/// one by the extension of its `path`. `None` only when `name` is no kit tool: a unified tool whose
/// `path` picks no kit is refused for its `path` (KHP A18, A48), never answered as a tool there is not.
fn route(kits: &KitManager, name: &str, input: &Value) -> Option<Result<(&'static KitDefinition, Action), KitToolError>> {
    if let Some(found) = parse(name).or_else(|| unified_route(name, input)) {
        return Some(Ok(found));
    }
    let action = parse_unified(name)?;
    Some(Err(refuse_unrouted(kits, name, action, input)))
}

/// Why the unified tool `name` finds no kit for `input`: an argument no kit's tool takes beside no
/// `path`, a `path` that is missing or no string, one without an extension, or one whose extension
/// no kit of this server opens. Says what `path` is, and the files the server's kits open.
fn refuse_unrouted(kits: &KitManager, name: &str, action: Action, input: &Value) -> KitToolError {
    let editors = kits.editors();
    let installed: Vec<&str> = kits.statuses().into_iter().filter(|kit| kit.installed).map(|kit| kit.id).collect();
    let mut on: Vec<&'static KitDefinition> = kits.definitions().filter(|kit| editors || installed.contains(&kit.id)).collect();
    let waiting = kits.supply().map(|supply| supply.available()).unwrap_or_default();
    on.extend(waiting.into_iter().filter(|kit| !installed.contains(&kit.id)));
    // A misspelt `path` is named as such, when no kit's tool takes that argument.
    if input.get("path").is_none_or(Value::is_null) {
        let mut refusals = on.iter().copied().map(|kit| refuse_unknown_arguments(kit, name, action, input));
        if let Some(Err(refused)) = refusals.next()
            && refusals.all(|refusal| refusal.is_err())
        {
            return refused;
        }
    }
    let extension = on.iter().find_map(|kit| kit.extensions.first()).copied();
    let path = match given_path(input, extension) {
        Ok(path) => path,
        Err(refused) => return refused,
    };
    let opens = if on.is_empty() {
        "No kit is installed".to_owned()
    } else {
        format!("The kits here open {}", on.iter().map(|kit| format!("{} ({})", kit.agent.formats, kit.name)).collect::<Vec<_>>().join("; "))
    };
    let extension = extension_of(path);
    let path = found::short(path, 200);
    KitToolError::invalid(match extension {
        None => {
            format!("`{path}` has no file extension, so no kit can be chosen for it: name the file with its extension. {opens}. Nothing was run.")
        }
        Some(extension) => format!("no kit here opens .{extension} files (`{path}`). {opens}. Nothing was run."),
    })
}

/// `kit` as the unified tools speak of it: under the unified names, and, one of several (`on`), in words
/// that hold for every kit. The examples are those of `on`'s first. What each kit opens and exports is
/// listed by [`unified_specs`].
fn worded_for(kit: &KitDefinition, on: &[&'static KitDefinition]) -> KitDefinition {
    let mut worded = kit.clone();
    worded.agent.prefix = "kit";
    if on.len() > 1 {
        worded.name = "its kit";
        worded.agent.noun = "file";
        worded.agent.covers = "those of the kit that opens `path`";
        worded.agent.queries = on[0].agent.queries;
        worded.agent.command = on[0].agent.command;
        worded.agent.batch = on.iter().all(|kit| kit.agent.batch);
        worded.agent.export = None;
    }
    worded
}

/// One schema that takes what any of `schemas` takes, each by the name of its kit: the properties of all,
/// and of two that differ in how they take a value, both ways. A text that is not the same for all, and a
/// property that not all have, says which kits it is for. A kit still refuses what it does not take, and
/// says so itself.
fn union_of(schemas: &[(&str, &Value)]) -> Value {
    let first = schemas[0].1;
    if schemas.iter().all(|(_, schema)| *schema == first) {
        return first.clone();
    }
    let mut union = serde_json::Map::new();
    for key in schemas.iter().filter_map(|(_, schema)| schema.as_object()).flat_map(serde_json::Map::keys) {
        if union.contains_key(key) {
            continue;
        }
        let given: Vec<(&str, &Value)> = schemas.iter().filter_map(|(kit, schema)| Some((*kit, schema.get(key)?))).collect();
        let in_all = given.len() == schemas.len();
        let value = match key.as_str() {
            "description" => Some(texts_of(&given)),
            "properties" => Some(properties_of(&given)),
            "items" => Some(union_of(&given)),
            // Asked for only where every kit asks for it.
            "required" => Some(Value::Array(
                listed_once(&given).into_iter().filter(|name| in_all && given.iter().all(|(_, names)| holds(names, name))).collect(),
            )),
            _ if in_all && given.iter().all(|(_, value)| *value == given[0].1) => Some(given[0].1.clone()),
            // A value one kit takes is taken; a kit that names none takes any.
            "type" | "enum" if in_all => Some(Value::Array(listed_once(&given))),
            "pattern" if in_all => {
                let patterns: Vec<String> = listed_once(&given).iter().filter_map(Value::as_str).map(|pattern| format!("(?:{pattern})")).collect();
                Some(json!(patterns.join("|")))
            }
            // A limit of some kits only is theirs to say.
            _ => None,
        };
        if let Some(value) = value {
            union.insert(key.clone(), value);
        }
    }
    Value::Object(union)
}

/// The properties of an object that any of `objects` has. One that not all of them have says whose it is: a
/// model that reads one schema for every kit has to know it before it calls, not from the refusal.
fn properties_of(objects: &[(&str, &Value)]) -> Value {
    let mut union = serde_json::Map::new();
    for name in objects.iter().filter_map(|(_, properties)| properties.as_object()).flat_map(serde_json::Map::keys) {
        if !union.contains_key(name) {
            let given: Vec<(&str, &Value)> = objects.iter().filter_map(|(kit, properties)| Some((*kit, properties.get(name)?))).collect();
            let mut property = union_of(&given);
            if given.len() < objects.len()
                && let Some(property) = property.as_object_mut()
            {
                let whose = format!("For {} only", given.iter().map(|(kit, _)| *kit).collect::<Vec<_>>().join(", "));
                let text = property.get("description").and_then(Value::as_str);
                let said = text.map_or_else(|| format!("{whose}."), |text| format!("{whose}: {text}"));
                property.insert("description".into(), said.into());
            }
            union.insert(name.clone(), property);
        }
    }
    Value::Object(union)
}

fn holds(list: &Value, item: &Value) -> bool {
    list.as_array().map_or(list == item, |list| list.contains(item))
}

/// What the lists hold (a value that is no list is a list of one), each once.
fn listed_once(lists: &[(&str, &Value)]) -> Vec<Value> {
    let mut all: Vec<Value> = Vec::new();
    for (_, list) in lists {
        for item in list.as_array().map_or_else(|| std::slice::from_ref(*list), Vec::as_slice) {
            if !all.contains(item) {
                all.push(item.clone());
            }
        }
    }
    all
}

/// The one text of all, or each text after the names of the kits it is for.
fn texts_of(texts: &[(&str, &Value)]) -> Value {
    let mut said: Vec<(&Value, Vec<&str>)> = Vec::new();
    for (kit, text) in texts {
        match said.iter_mut().find(|(other, _)| other == text) {
            Some((_, kits)) => kits.push(kit),
            None => said.push((text, vec![kit])),
        }
    }
    if let [(text, _)] = said.as_slice() {
        return (*text).clone();
    }
    let each = said.iter().map(|(text, kits)| format!("{}: {}", kits.join(", "), text.as_str().unwrap_or_default()));
    json!(each.collect::<Vec<_>>().join(" "))
}

/// The unified tool set: each tool takes what any of the kits `on` takes that offers it here (`offer`),
/// whichever comes first. None for no kit.
fn unified_specs(on: &[&'static KitDefinition], offer: impl Fn(&KitDefinition, Action) -> bool) -> Vec<KitToolSpec> {
    if on.is_empty() {
        return Vec::new();
    }
    let mut on = on.to_vec();
    on.sort_by_key(|kit| kit.id);
    let on = on.as_slice();
    let each: Vec<[KitToolSpec; 10]> = on.iter().map(|kit| specs_described(&worded_for(kit, on), None)).collect();
    let opens = on.iter().map(|kit| format!("{}: {}", kit.name, kit.agent.formats)).collect::<Vec<_>>().join("; ");
    let creating: Vec<&&KitDefinition> = on.iter().filter(|kit| offer(kit, Action::Create)).collect();
    each[0]
        .iter()
        .enumerate()
        .map(|(tool, unified)| {
            let mut unified = unified.clone();
            // What a kit that does not offer the tool here would take says nothing: none of its files gets there. A tool
            // no kit offers is of them all, and is not listed ([`unified_here`]).
            let here = |kit: &KitDefinition| parse_unified(&unified.name).is_none_or(|action| offer(kit, action));
            let offered = on.iter().any(|kit| here(kit));
            let schemas: Vec<(&str, &Value)> =
                on.iter().zip(&each).filter(|(kit, _)| !offered || here(kit)).map(|(kit, specs)| (kit.name, &specs[tool].input_schema)).collect();
            unified.input_schema = union_of(&schemas);
            if on.len() > 1 {
                unified.input_schema["properties"]["path"]["description"] =
                    json!(format!("Workspace-relative path to a file. Its extension picks the kit: {opens}."));
            }
            if unified.name == "kit_export" && on.len() > 1 {
                let exports = on
                    .iter()
                    .filter(|kit| offer(kit, Action::Export))
                    .filter_map(|kit| kit.agent.export.as_ref().map(|export| format!("{} {}", kit.name, export::listed(export))))
                    .collect::<Vec<_>>()
                    .join("; ");
                unified.description.push_str(&format!(" What each kit exports: {exports}."));
            }
            // What each kit creates, not the first kit's alone, its usual format first.
            if unified.name == "kit_create"
                && let Some(example) = creating.first()
            {
                unified.description = format!(
                    "Create a new file at `path` and save it, in the kit for its extension: {}. A kit's first extension is its usual format: use it unless the person names another. The file is always new: when `path` exists, or is a deleted file whose draft is still here, the next free name is used. Returns the saved path and revision. Pass them as path and basis on the first edit.",
                    creating.iter().map(|kit| format!("{} {}", kit.name, kit.creates.iter().map(|(extension, _)| format!(".{extension}")).collect::<Vec<_>>().join(" or "))).collect::<Vec<_>>().join("; ")
                );
                if creating.iter().any(|kit| kit.id == "kit.photo") {
                    unified.input_schema["properties"]["source"] = photo_source_property();
                    unified.description.push_str(" For Photo, pass source to cover the canvas with a workspace image.");
                }
                unified.input_schema["properties"]["kind"] = kind_property(&creating.iter().map(|kit| **kit).collect::<Vec<_>>());
                unified.input_schema["properties"]["path"]["description"] = json!(format!(
                    "Workspace-relative path of the new file, for example `{}.{}`.",
                    example.base_name,
                    example.creates[0].0
                ));
            }
            unified
        })
        .collect()
}

/// The kit and action a tool name names, if it is a kit tool.
pub fn parse(name: &str) -> Option<(&'static KitDefinition, Action)> {
    Action::ALL.into_iter().find_map(|action| {
        let prefix = name.strip_suffix(action.suffix())?.strip_suffix('_')?;
        let kit = known().into_iter().find(|kit| kit.agent.prefix == prefix)?;
        Some((kit, action))
    })
}

/// The kit's display name without the product prefix: `Slide` for `Kition Slide`.
pub fn short(kit: &KitDefinition) -> &'static str {
    kit.name.strip_prefix("Kition ").unwrap_or(kit.name)
}

pub(crate) fn path_property(kit: &KitDefinition) -> Value {
    json!({ "type": "string", "description": format!("Workspace-relative path to a {} file.", kit.agent.formats) })
}

/// The argument every tool on a document's contents takes for the revision chain.
pub(crate) fn basis_property() -> Value {
    json!({ "type": "string", "description": "The `revision` of the last answer you were given for this file. The answer then says what others (other agents, edits to the file) changed since (`others`); a write whose objects or part they, or an earlier call on this connection after that revision, deleted, moved or changed is refused with `conflict` and runs nothing." })
}

/// What a writing tool's description says about `basis` and `conflict`.
pub(crate) const BASIS: &str = "Pass the latest `revision` you were given for the file as `basis`: the answer then lists what others changed since (`others`), and a `conflict` (nothing ran) means others, or an earlier call on this connection after that revision, deleted, moved or changed what this call acts on: look at `others` and `conflicts`, decide again, and pass the `revision` the refusal gives.";

pub(crate) fn draft_property() -> Value {
    json!({ "type": "boolean", "description": "Work on your draft of the file instead of the live document: the person reviews it and merges or discards it. Defaults to the run's mode." })
}

/// What a run's `target` and a step's `at.part` take: one of the kit's declared part nouns
/// (`agent.parts`), each a part's id as the inspect tool lists it, or else a slide or page.
fn part_schema(kit: &KitDefinition) -> Value {
    if let Some(ty) = crate::definitions::part_id_type(kit.agent.parts) {
        let properties = json!({ "id": {
            "type": "string",
            "pattern": format!("^{ty}:.+$"),
            "description": format!("A part by its id as the inspect tool lists it (`{ty}:<id>`): it names the same part after parts are added, deleted or moved.")
        } });
        return json!({ "type": "object", "properties": properties, "additionalProperties": false, "minProperties": 1, "maxProperties": 1 });
    }
    let properties = match kit.agent.parts {
        Some(nouns) => Value::Object(
            nouns
                .iter()
                .map(|noun| {
                    (
                        (*noun).to_owned(),
                        json!({ "type": ["integer", "string"], "description": format!("A {noun}, by the id the inspect tool lists.") }),
                    )
                })
                .collect(),
        ),
        None => {
            json!({ "slide": { "type": "integer", "minimum": 1 }, "page": { "type": "integer", "minimum": 1 }, "slideId": { "type": "integer", "minimum": 0 }, "pageId": { "type": "integer", "minimum": 0 } })
        }
    };
    json!({ "type": "object", "properties": properties, "additionalProperties": false, "minProperties": 1, "maxProperties": 1 })
}

/// A run step's `on`: the objects it acts on by their ids, or, for a kit whose `on` names ranges
/// (`agent.on: "ranges"`), ranges inside objects selected for a command that acts on the
/// selection.
fn on_schema(kit: &KitDefinition, inspect: &str, commands: &str, described: Option<&Value>) -> Value {
    if kit.agent.on_ranges {
        return json!({ "type": "array", "minItems": 1, "items": { "type": "object" }, "description": format!("Ranges inside objects the step acts on, as {} declares them (for example {{\"para\": \"para:12\", \"start\": 0, \"end\": 5}}): selected for a command that acts on the selection (`reads` lists `selection` in {commands} with `detail`), and the selection is put back afterwards. Whole objects are named in the command's own `id` or `ids`, never in `on`.", kit.name) });
    }
    let forms = context::all_id_forms(described).map(|forms| format!(" ({forms})")).unwrap_or_default();
    json!({ "type": "array", "minItems": 1, "items": { "type": ["string", "integer"] }, "description": format!("The objects the step acts on, by the ids {inspect} lists{forms}. They go into the command's id parameter (its `targets` in {commands} with `detail`; do not give that parameter too), or are selected for a command that acts on the selection (`reads` lists `selection`); the selection is put back afterwards. A command that takes neither refuses `on`.") })
}

/// `<prefix>_inspect`'s `target`: for a kit that names its parts by id alone (`agent.partIds`)
/// `id`, with the kit's pattern, as its run's `target`, and of a sheet the cells to read (`range`,
/// `cell`); for every other kit the members a view may give. It is not closed for the first: a
/// diagnostic's `target` goes as the check tool gave it, with its `part` and its object.
fn inspect_target_schema(kit: &KitDefinition) -> Value {
    if let Some(ty) = crate::definitions::part_id_type(kit.agent.parts) {
        let mut properties = json!({ "id": {
            "type": "string",
            "pattern": format!("^{ty}:.+$"),
            "description": format!("A {ty} by its id (`{ty}:<id>`).")
        } });
        // What its render command draws by an id, a paragraph or a form field, is the kit's to say.
        if kit.agent.render.is_some() {
            properties["id"]["pattern"] = json!("^[a-z][A-Za-z0-9]*:.+$");
            properties["id"]["description"] =
                json!(format!("A {ty} by its id (`{ty}:<id>`), or an object by its own where the kit reads or draws one (it refuses any other)."));
        }
        let mut more = "";
        if ty == "sheet" {
            properties["range"] = json!({ "type": "string", "description": "The cells to read and to draw (`A1:J20`), objects over them included." });
            properties["cell"] =
                json!({ "type": "string", "description": "A spreadsheet's cell or cells (`B7`, `A1:C4`), as a diagnostic's `target` gives them." });
            more = ", with `range` for only those cells";
        }
        // Whether the kit keeps a current part is known when it runs, not from its manifest: some
        // kits of pages do not.
        let picture = if kit.agent.render.is_some() && (ty == "page" || kit.takes_no_run_context()) {
            format!(" With `preview: true` the picture is of that {ty}; a kit that keeps no current {ty} takes `target` only with it.")
        } else {
            String::new()
        };
        return json!({ "type": "object", "description": format!("The part to read, by its id as the inspect tool lists it: {{\"id\": \"{ty}:<id>\"}}{more}; or a diagnostic's `target` as the check tool gave it (its `part` is that id).{picture} Omit target for an overview."), "properties": properties });
    }
    json!({ "type": "object", "additionalProperties": false, "description": "Supply only the view you need: `{id, time}` for one frame, `{id, range: {start, duration}, frames}` for a contact sheet, or a diagnostic's `target` as the check tool gave it. Omit target for an overview.", "properties": { "slide": { "type": "integer", "minimum": 1 }, "page": { "type": "integer", "minimum": 1 }, "slideId": { "type": "integer", "minimum": 0 }, "pageId": { "type": "integer", "minimum": 0 }, "id": { "type": "string", "description": "What to look at, by its typed id as the inspect tool lists it: a part (`slide:257`), a composition or sequence (`comp:3`, `sequence:2`), a layer or clip (`layer:12`, `clip:4`)." }, "time": { "type": "number", "minimum": 0, "description": "A timeline's time in seconds: the frame shown then." }, "range": { "oneOf": [{ "type": "string", "description": "A spreadsheet's cells (`A1:J20`)." }, { "type": "object", "additionalProperties": false, "required": ["start", "duration"], "properties": { "start": { "type": "number", "minimum": 0 }, "duration": { "type": "number", "exclusiveMinimum": 0 } }, "description": "A timeline's span in seconds, for a contact sheet of `frames`." }] }, "frames": { "type": "integer", "minimum": 1, "description": "How many frames a timeline's contact sheet of `range` shows." }, "sheet": { "type": "string" }, "paragraphs": { "type": "array", "items": { "type": "integer" } }, "objectId": { "type": ["string", "integer"], "description": "The object to look at, as a diagnostic's `target` names it." }, "path": { "type": "string", "description": "What to look at by its path inside the document, as a diagnostic's `target` gives it." }, "cell": { "type": "string", "description": "A spreadsheet's cell or cells (`B7`, `A1:C4`), as a diagnostic's `target` gives them." } } })
}

/// A step's `at`: only `part`. A time is a command's own parameter, never the step's (`at.time` is
/// refused, [`context::plan_for`]).
fn at_schema(_kit: &KitDefinition, part: Value) -> Value {
    json!({ "type": "object", "description": "Where the step acts, for this step only: `part` as in `target` (it overrides the run's `target`). A time is the command's own parameter, in seconds.", "properties": { "part": part }, "additionalProperties": false })
}

/// A run's `target` ([`part_schema`]), described.
fn run_target_schema(kit: &KitDefinition) -> Value {
    let mut schema = part_schema(kit);
    if let Some(ty) = crate::definitions::part_id_type(kit.agent.parts) {
        schema["description"] = json!(format!(
            "The part the steps act on, by its id as the inspect tool lists it: {{\"id\": \"{ty}:<id>\"}}. The ids the inspect tool listed for that part work in the steps; a step's `at.part` overrides it for that step. The kit's current part is as it was after the call."
        ));
        return schema;
    }
    schema["description"] = json!(match kit.agent.parts {
        Some(nouns) => format!(
            "The part the steps act on: {}, by the id the inspect tool lists. The ids the inspect tool listed for that part work in the steps; a step's `at.part` overrides it for that step. The kit's current part is as it was after the call.",
            nouns.iter().map(|noun| format!("{{\"{noun}\": id}}")).collect::<Vec<_>>().join(" or ")
        ),
        None => "The part the steps act on, as in the inspect tool's target: {\"slideId\": 260} (the slide's `id` as inspect lists it; it names the same slide after slides are added, deleted or moved) or {\"slide\": 3} (counted from 1; whatever slide is third then). The ids the inspect tool listed for that part work in the steps; a step's `at.part` overrides it for that step. The kit's current part is as it was after the call.".to_owned(),
    });
    schema
}

fn create_schema(kit: &KitDefinition) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": format!("Workspace-relative path of the new file, for example `{}`.", kit.creates.first().map_or_else(|| "name.<extension>".to_owned(), |(extension, _)| format!("{}.{extension}", kit.base_name))) },
            "kind": kind_property(&[kit]),
            "from": from_property(),
            "size": { "type": "object", "description": "The document size, in the kit's own unit (pixels; points where a document has pages), for example {\"width\": 1920, \"height\": 1080}. Left out: the size a new document of the kit has.", "properties": { "width": { "type": "integer", "minimum": 1 }, "height": { "type": "integer", "minimum": 1 } } }
        },
        "required": ["path"]
    });
    // A kit whose new documents have no size of their own (`agent.createSize: false`) takes none.
    if !kit.agent.create_size
        && let Some(properties) = schema["properties"].as_object_mut()
    {
        properties.remove("size");
    }
    if matches!(kit.id, "kit.photo" | "kit.<kit>") {
        schema["properties"]["source"] = photo_source_property();
    }
    schema
}

/// `<prefix>_create`'s `kind` (KHP A41): the ids of `kits`' `creates`, each once.
fn kind_property(kits: &[&KitDefinition]) -> Value {
    let mut ids: Vec<&str> = Vec::new();
    for (_, id) in kits.iter().flat_map(|kit| kit.creates) {
        if !ids.contains(id) {
            ids.push(id);
        }
    }
    let mut kind = json!({ "type": "string", "description": "The kind of file to make. Leave it out: the extension of `path` says it. A kind the kit does not make with that extension is refused." });
    // The published schemas are of no kit in particular.
    if !ids.is_empty() {
        kind["enum"] = json!(ids);
    }
    kind
}

fn from_property() -> Value {
    json!({ "type": "string", "description": "Workspace-relative path of a template file to start from: the new file is a document of its own with the template's content but not its comments (a copy of the file itself keeps them), and the template is not changed. Not together with `size`. A kit that makes nothing from that file refuses it with `unsupported`." })
}

fn photo_source_property() -> Value {
    json!({"type": "string", "description": "Photo only. Workspace-relative PNG or JPEG path. Photo embeds the image as a layer and scales it to cover the canvas."})
}

fn specs_of(kit: &'static KitDefinition) -> [KitToolSpec; 10] {
    specs_described(kit, None)
}

/// The kit's tools, with the object-model tools' arguments generated from `described` (what the
/// kit's `model.describe` answered) when it is known.
fn specs_described(kit: &KitDefinition, described: Option<&Value>) -> [KitToolSpec; 10] {
    let agent = &kit.agent;
    let (name, noun) = (kit.name, agent.noun);
    let commands = tool_name(kit, Action::Commands);
    let run = tool_name(kit, Action::Run);
    let query = tool_name(kit, Action::Query);
    let inspect = tool_name(kit, Action::Inspect);
    let mut run_changes = receipts::input_properties()[0].1.clone();
    run_changes["description"] = json!(
        "What the answer's `changes` lists: \"summary\" (the default) the objects created, changed, moved and deleted, up to 50 and 8,000 bytes (`truncated` counts the rest), a created object by its id, type, place, kind and name; \"all\" every object with every value; \"none\" leaves the lists out. Montage, storyboard and Motion text edits leave them out unless `changes` is given."
    );
    let part_schema = part_schema(kit);
    let ready = tool_name(kit, Action::DraftReady);
    let mut specs = [
        KitToolSpec {
            name: tool_name(kit, Action::Inspect),
            description: format!("Inspect a {noun} in {name}. Returns its structure and revision. Request a preview only to see a specific view."),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": path_property(kit),
                    "preview": { "type": "boolean", "description": "Attach a rendered preview image of what you look at. Defaults to false: pass true when you need to see it (layout, overlaps, colours)." },
                    "target": inspect_target_schema(kit),
                    "scale": { "type": "number", "exclusiveMinimum": 0, "maximum": 2, "description": "Preview pixels per document unit, up to 2 (default 1). A kit that cannot draw that scale fails the preview with `unsupported`, saying the scale it draws at most." },
                    "maxSize": { "type": "integer", "minimum": 16, "maximum": 4096, "description": "The most preview pixels on the longer side (default 1024 for kits without their own render command)." },
                    "basis": basis_property(),
                    "draft": draft_property()
                },
                "required": ["path"]
            }),
            writes: false,
        },
        KitToolSpec {
            name: commands.clone(),
            description: format!(
                "Search {name}'s editing commands ({}) by keywords. Returns command ids, what each does, and its parameters in one line; pass `detail: true` (or a command id as the query) for the full parameter schema, with what the command acts on (`targets`, the parameter a run step's `on` fills) and the editor state it reads (`reads`: selection, part, time). Without a query it lists every command by id in one line each, a page at a time (`next` while more follow: pass it as `cursor`). A parameter that holds a shared value (a colour, fill, stroke, frame, geometry, effects, a shape's text, a chart) names its type (`fill?: office.Fill`), and the answer lists each type it names once under `types`, in one line with its one way to write it as an example; {query} with `describe: \"<type>\"` answers a type's whole schema. A command's id as the query answers that command alone, in full, and several ids, with spaces between, each of them; phrases between commas are each a search of their own, so ask in one call for all you will use. `enabled: false` marks a command that cannot run as the document is now, whatever a step names: no step to undo, no password to take off, or an open editor that refuses it (`refused` says why: `read-only`, `not-allowed`). Pass an id to {run}.",
                agent.covers
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": path_property(kit),
                    "query": { "type": "string", "description": format!("Keywords to match in the command id, title, or description, for example {}. Leave it out to list every command.", agent.queries) },
                    "detail": { "type": "boolean", "description": "List each command's full parameter and result schemas instead of one line." },
                    "cursor": { "type": "string", "description": "Without a query: the `next` of the previous page." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LISTED, "description": format!("Without a query: commands a page, at most {MAX_LISTED} (default {DEFAULT_LISTED}); a page also stops at {PAGE_BUDGET} characters.") }
                },
                "required": ["path"]
            }),
            writes: false,
        },
        KitToolSpec {
            name: run.clone(),
            description: format!(
                "Edit a {noun} in {name} by running commands in order, then save the file. Each step is one undoable command with a JSON object of params, as documented by {commands}; `on` names the objects a step acts on by the ids {inspect} lists, and `at.part` the part it acts in (a time is the command's own parameter, in seconds). A step that creates an object may be named (`as: \"card\"`); a later step of the same run then writes `\"$card\"` wherever it gives that object's id (in `on` or in `params`), so one call can create an object and format, connect, group or animate it. The kit's selection and current part are set for each step and put back after the call, so a call leaves no state behind. Stops at the first failing step and takes the steps before it back: the error lists them in `rolledBack` when the document is as it was before the call (nothing saved), in `completed` when they could not be taken back and stay unsaved, and in neither when it is not known which stay (inspect the document); `alsoWrong` lists the later steps that are wrong too, to correct in one go; `saved: true` means the file was saved with the steps and only reading it afterwards failed (do not run them again). Answers each step's result and a short document summary. {} {BASIS} With `draft`, the steps edit your draft of the file instead (never saved); call {ready} when it is done.",
                receipts::DESCRIBED
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": path_property(kit),
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_STEPS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "command": { "type": "string", "description": format!("A command id from {commands}, for example `{}`.", agent.command) },
                                "params": { "type": "object", "description": "Command parameters." },
                                "on": on_schema(kit, &inspect, &commands, described),
                                "at": at_schema(kit, part_schema.clone()),
                                "as": { "type": "string", "pattern": "^[A-Za-z_][A-Za-z0-9_-]{0,63}$", "description": "A name for the object this step creates. A later step of this run writes `\"$<name>\"` where it gives an object id (in `on`, or as any value of `params`); the server puts in the id this step answered (its result's `id`), or the one object it created. A step that answers several ids or none and creates several objects or none cannot be used by name: the step that uses it fails and the run is rolled back. Each name once; a step uses only the names of steps before it." }
                            },
                            "required": ["command"],
                            "additionalProperties": false
                        }
                    },
                    "save": { "type": "boolean", "description": "Save the file after the steps. Defaults to true; a draft is never saved." },
                    "target": run_target_schema(kit),
                    "preview": { "type": "boolean", "description": "Attach a rendered preview of the document after the steps: the whole document, or `view`. Defaults to false." },
                    "view": { "type": "object", "description": "What the preview shows, for a kit with its own render command (`agent.render`): a view as the inspect tool's `target` names it, for example {\"time\": 3} or {\"slide\": 2}. It is checked before any step runs; `preview` in the answer says what the picture shows. Not for drafts." },
                    "changes": run_changes,
                    "check": receipts::input_properties()[1].1.clone(),
                    "basis": basis_property(),
                    "draft": draft_property()
                },
                "required": ["path", "steps"]
            }),
            writes: true,
        },
        KitToolSpec {
            name: ready.clone(),
            description: format!(
                "Ask the person to review your draft of a {noun} in {name}: they see a comparison with the document and merge it or discard it. Call it when the draft is done; do not merge or discard it yourself."
            ),
            input_schema: json!({
                "type": "object",
                "properties": { "path": path_property(kit) },
                "required": ["path"]
            }),
            writes: false,
        },
        KitToolSpec {
            name: tool_name(kit, Action::DraftReopen),
            description: format!(
                "Take your draft of a {noun} in {name} back from review to keep editing it (after {ready}); edits with `draft` also do."
            ),
            input_schema: json!({
                "type": "object",
                "properties": { "path": path_property(kit) },
                "required": ["path"]
            }),
            writes: false,
        },
        model::query_spec(kit, described),
        model::batch_spec(kit, described),
        KitToolSpec {
            name: tool_name(kit, Action::Check),
            description: format!(
                "Check a {noun} in {name}: lists what the kit finds wrong with it (broken references, overflowing text, formula errors), each with a stable `code`, a `severity` (error, warning, info), its `target` (object id, slide, page, sheet, cell), a message, and sometimes a `fix` command for {run}. Lists the first {} of each code and counts the others (`truncated`); `code` lists one code whole. Call it after editing and fix the errors it reports. Changes nothing.",
                found::OF_A_CODE
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": path_property(kit),
                    "basis": basis_property(),
                    "code": { "type": "string", "description": "List every diagnostic of this code alone, a page at a time." },
                    "cursor": { "type": "string", "description": "The `next` of the previous page, with the same `code`, if one was given." },
                    "draft": draft_property()
                },
                "required": ["path"]
            }),
            writes: false,
        },
        KitToolSpec {
            name: tool_name(kit, Action::Export),
            description: format!(
                "Export a {noun} from {name} to a new file{}, as the kit's engine draws it. The file is always new: when `to` exists the next free name is used. Lists the file it wrote; changes nothing in the {noun}. A file asked for in the format it already is (a .pptx as pptx) needs no export: the answer says so (`already`), and a `to` elsewhere gets a copy of it.",
                kit.agent.export.as_ref().map(|export| format!(" ({})", export::listed(export))).unwrap_or_default()
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": path_property(kit),
                    "to": { "type": "string", "description": "Workspace-relative path of the new file, for example `exports/Screen.png`." },
                    "format": { "type": "string", "description": "The format, a file extension; defaults to the extension of `to`." },
                    "options": { "type": "object", "description": format!("What this format takes besides, for example the pages to write: {commands} {{path, query: \"export\"}} lists them (`export.options`).") },
                    "draft": draft_property()
                },
                "required": ["path", "to"]
            }),
            writes: true,
        },
        KitToolSpec {
            name: tool_name(kit, Action::Create),
            description: format!(
                "Create a new {noun} in {name} at `path` ({}) and save it. The file is always new: when `path` exists, or is a deleted file whose draft is still here, the next free name is used. Returns the saved path and revision. Pass them as path and basis on the first edit.",
                kit.creates.iter().map(|(extension, _)| format!(".{extension}")).collect::<Vec<_>>().join(", ")
            ),
            input_schema: create_schema(kit),
            writes: true,
        },
    ];
    if kit.takes_no_run_context() {
        without_run_context(kit, &mut specs[2].input_schema);
    }
    // An argument a tool does not list is refused (`refuse_unknown_arguments`).
    for spec in &mut specs {
        spec.input_schema["additionalProperties"] = Value::Bool(false);
    }
    specs
}

/// The run tool's schema for a kit that takes no run context (`agent.on: "none"`): no step `on`,
/// and no `at` or run `target` unless the kit declares parts. Every command
/// names what it acts on in its own parameters.
fn without_run_context(kit: &KitDefinition, run: &mut Value) {
    let step = &mut run["properties"]["steps"]["items"]["properties"];
    if let Some(step) = step.as_object_mut() {
        step.remove("on");
        if kit.agent.parts.is_none() {
            step.remove("at");
        }
    }
    if kit.agent.parts.is_none()
        && let Some(properties) = run["properties"].as_object_mut()
    {
        properties.remove("target");
    }
}

/// Every known kit's tools.
pub fn specs() -> Vec<KitToolSpec> {
    known().into_iter().flat_map(|kit| specs_of(kit).into_iter().chain((kit.id == "kit.motion").then(media::spec))).collect()
}

/// The tools of the kits installed in this runtime. A kit whose object model Kition has seen
/// (`model.describe`) gets `<prefix>_query` and `<prefix>_batch` arguments generated from it. In
/// a host that shows kits in editors ([`KitManager::with_editors`]), a kit without its headless
/// executable offers the tools that run on a file open in its editor ([`runs_in_editor`]).
pub fn installed(kits: &KitManager) -> Vec<KitToolSpec> {
    let installed: Vec<&str> = kits.statuses().into_iter().filter(|kit| kit.installed).map(|kit| kit.id).collect();
    let editors = kits.editors();
    if unified() {
        let on: Vec<&'static KitDefinition> = kits.definitions().filter(|kit| editors || installed.contains(&kit.id)).collect();
        if !on.is_empty() {
            // An action no editor runs is offered only by a kit with its executable.
            let mut specs =
                unified_here(&on, |kit, action| offers_action(kit, action) && (installed.contains(&kit.id) || runs_in_editor(kits, action)));
            if installed.contains(&"kit.motion") {
                specs.push(media::spec());
            }
            return specs;
        }
    }
    kits.definitions()
        .filter(|kit| editors || installed.contains(&kit.id))
        .flat_map(|kit| {
            let headless = installed.contains(&kit.id);
            specs_described(kit, kits.described(kit.id).as_ref())
                .into_iter()
                .filter(move |spec| {
                    offers(kit, &spec.name)
                        && (headless || Action::ALL.into_iter().any(|action| spec.name == tool_name(kit, action) && runs_in_editor(kits, action)))
                })
                .chain((kit.id == "kit.motion" && headless).then(media::spec))
        })
        .collect()
}

/// Whether `action` runs on a file open in its kit's editor through the Kit AI bridge, so a kit
/// without its headless executable offers it in a host with editors: inspect, commands, run, query,
/// batch, check and export go to the open editor (`live`); create makes a new file in the headless
/// kit, and so do the draft tools of a server that keeps drafts headless
/// ([`KitManager::with_headless_drafts`]). Motion's media tool works on a scratch project in the
/// headless kit, so it is not offered either.
fn runs_in_editor(kits: &KitManager, action: Action) -> bool {
    match action {
        Action::Create => false,
        Action::DraftReady | Action::DraftReopen => !kits.headless_drafts(),
        Action::Inspect | Action::Commands | Action::Run | Action::Query | Action::Batch | Action::Check | Action::Export => true,
    }
}

/// A call of a kit that has no headless executable here, in a host that shows kits in editors: a
/// file no editor has open cannot be read or changed, and an action no editor runs cannot run.
/// Answered before anything else, so the agent is told what is true and what to do instead of
/// that the kit is not installed.
async fn refuse_without_executable(kits: &KitManager, kit: &KitDefinition, action: Action, input: &Value, draft: bool) -> Result<(), KitToolError> {
    if !kits.editors() || kits.has_executable(kit.id) {
        return Ok(());
    }
    if !runs_in_editor(kits, action) || (draft && kits.headless_drafts()) {
        return Err(KitToolError::new(
            ErrorCode::Unavailable,
            format!(
                "{} needs the headless {name} kit, which this app does not have: the {name} tools here work only on a file open in its editor. Nothing was run.",
                tool_name(kit, action),
                name = short(kit)
            ),
        ));
    }
    // A missing or wrong path is answered by the tool itself.
    let Ok(path) = kit_path(input, kit) else { return Ok(()) };
    if live(kits, kit, &path).await.is_some() {
        return Ok(());
    }
    // The host opens it out of the person's sight, when it does that; a missing file it is not asked for.
    let exists = kits.resolve(&path).is_ok_and(|file| file.is_file());
    if exists && kits.open_unseen(&path).await && live(kits, kit, &path).await.is_some() {
        return Ok(());
    }
    let name = short(kit);
    let tool = tool_name(kit, action);
    let open = match kits.opener() {
        Some(opener) => format!("Call `{opener}` with `path` `{path}` to open it in Kition"),
        None => format!("Ask the person to open `{path}` in Kition"),
    };
    Err(KitToolError::new(
        ErrorCode::NotOpen,
        format!(
            "`{path}` is not open in the {name} editor: the {name} tools here work only on a file open in its editor (this app has no headless {name} kit). {open}, then call {tool} again. Nothing was run."
        ),
    ))
}

/// A call that names a file the host lets no agent have opened ([`KitManager::with_refused_files`]), as its document
/// or as what a new one is made from: refused before anything is read for the call, whether the kit has an
/// executable here or an editor. A document an editor has open is there for the agent as any other; what a new
/// file is made from (`from`, `source`) is read from the disk, open or not.
async fn refuse_host_file(kits: &KitManager, kit: &KitDefinition, action: Action, input: &Value) -> Result<(), KitToolError> {
    if action == Action::Create {
        ["from", "source"].into_iter().filter_map(|name| input[name].as_str()).try_for_each(|path| kits.refuse_to_agent(path))?;
        return Ok(());
    }
    let Ok(path) = kit_path(input, kit) else { return Ok(()) };
    match kits.refuse_to_agent(&path) {
        Err(refused) if live(kits, kit, &path).await.is_none() => Err(refused.into()),
        _ => Ok(()),
    }
}

/// The unified tools of the kits `on`, without the tools none of them offers once installed; none for no kit.
fn unified_offered(on: &[&'static KitDefinition]) -> Vec<KitToolSpec> {
    unified_here(on, offers_action)
}

/// The unified tools of the kits `on`, without those that `offer` says none of them offers here.
fn unified_here(on: &[&'static KitDefinition], offer: impl Fn(&KitDefinition, Action) -> bool) -> Vec<KitToolSpec> {
    let mut specs = unified_specs(on, &offer);
    specs.retain(|spec| on.iter().any(|kit| parse_unified(&spec.name).is_none_or(|action| offer(kit, action))));
    specs
}

/// The tools a server offers: [`installed`], and, when the manager has a kit supply
/// ([`KitManager::with_supply`]) with kits not installed yet, the tools that install them on
/// first use. With the unified tools (`--unified`), those are the `kit_<action>` tools worded for
/// the installed kits and the ones the supply has; else `kit_inspect` beside each installed kit's
/// own tools: inspecting a file of a kit not installed installs it, and its own tools appear
/// (the server announces `notifications/tools/list_changed`).
pub fn offered(kits: &KitManager) -> Vec<KitToolSpec> {
    let mut specs = installed(kits);
    let Some(supply) = kits.supply() else { return specs };
    let installed: Vec<&'static KitDefinition> = kits
        .statuses()
        .into_iter()
        .filter(|status| status.installed)
        .filter_map(|status| kits.definitions().find(|kit| kit.id == status.id))
        .collect();
    let waiting: Vec<&'static KitDefinition> =
        supply.available().into_iter().filter(|kit| !installed.iter().any(|known| known.id == kit.id)).collect();
    if waiting.is_empty() {
        return specs;
    }
    let names: Vec<String> = waiting.iter().map(|kit| format!("{} ({})", kit.name, kit.agent.formats)).collect();
    let note = if supply.installs() {
        format!(
            " A file of a kit that is not installed yet ({}) installs that kit first, which takes a moment{}.",
            names.join("; "),
            if unified() { "" } else { "; its own tools then appear" }
        )
    } else {
        format!(" A file of a kit that is not installed ({}) answers how the person installs it.", names.join("; "))
    };
    let on: Vec<&'static KitDefinition> = installed.iter().chain(waiting.iter()).copied().collect();
    let mut extra: Vec<KitToolSpec> = unified_offered(&on);
    if !unified() {
        extra.retain(|spec| parse_unified(&spec.name) == Some(Action::Inspect));
    }
    for spec in &mut extra {
        spec.description.push_str(&note);
    }
    if unified() {
        extra.extend(specs.into_iter().filter(|spec| spec.name == media::TOOL));
        return extra;
    }
    specs.extend(extra);
    specs
}

/// Whether `kit` offers the tool `name` once installed ([`offers_action`]).
fn offers(kit: &KitDefinition, name: &str) -> bool {
    Action::ALL.into_iter().find(|action| name == tool_name(kit, *action)).is_none_or(|action| offers_action(kit, action))
}

/// Whether `kit` offers the tool of `action` once installed (KHP A35, A41): `<prefix>_export` only
/// when it exports for the agent, `<prefix>_create` only when it creates files, the draft tools
/// only when its manifest declares drafts (`agent.drafts`), `<prefix>_query` only when it has an
/// object model (`agent.objectModel`), and `<prefix>_batch` only when it also offers it
/// (`agent.batch`, default false); every other tool always.
fn offers_action(kit: &KitDefinition, action: Action) -> bool {
    match action {
        Action::Export => kit.agent.export.is_some(),
        Action::Create => !kit.creates.is_empty(),
        Action::DraftReady | Action::DraftReopen => kit.agent.drafts,
        Action::Query => kit.agent.object_model,
        Action::Batch => kit.agent.batch,
        Action::Inspect | Action::Commands | Action::Run | Action::Check => true,
    }
}

/// The tools `kit` offers the agent once installed, by name (`<prefix>_inspect`, ...), as its
/// manifest declares them (KHP A3, A35, A41).
pub fn tool_names(kit: &KitDefinition) -> Vec<String> {
    Action::ALL
        .into_iter()
        .map(|action| tool_name(kit, action))
        .filter(|name| offers(kit, name))
        .chain((kit.id == "kit.motion").then(|| media::TOOL.to_owned()))
        .collect()
}

/// The action of a unified tool name (`kit_export`).
fn parse_unified(name: &str) -> Option<Action> {
    let suffix = name.strip_prefix("kit_")?;
    Action::ALL.into_iter().find(|action| action.suffix() == suffix)
}

/// The activity label of a kit tool, for example `Edit layered image in Photo`.
pub fn label(name: &str) -> Option<String> {
    if name == media::TOOL {
        return Some("Process media in Motion".into());
    }
    let Some((kit, action)) = parse(name) else {
        // A unified tool (`kit_<action>`): one for every kit.
        let suffix = name.strip_prefix("kit_")?;
        let action = Action::ALL.into_iter().find(|action| action.suffix() == suffix)?;
        return Some(
            match action {
                Action::Inspect => "Inspect a file",
                Action::Commands => "Find a kit's commands",
                Action::Run => "Edit a file",
                Action::DraftReady => "Ask for review of the draft",
                Action::DraftReopen => "Reopen the draft",
                Action::Query => "Read a file's objects",
                Action::Batch => "Edit a file's objects",
                Action::Check => "Check a file",
                Action::Export => "Export a file",
                Action::Create => "Create a file",
            }
            .to_owned(),
        );
    };
    let (noun, kit_name) = (kit.agent.noun, short(kit));
    Some(match action {
        Action::Inspect => format!("Inspect {noun} in {kit_name}"),
        Action::Commands => format!("Find {kit_name} commands"),
        Action::Run => format!("Edit {noun} in {kit_name}"),
        Action::DraftReady => format!("Ask for review of the {kit_name} draft"),
        Action::DraftReopen => format!("Reopen the {kit_name} draft"),
        Action::Query => format!("Read {noun} objects in {kit_name}"),
        Action::Batch => format!("Edit {noun} objects in {kit_name}"),
        Action::Check => format!("Check {noun} in {kit_name}"),
        Action::Export => format!("Export {noun} from {kit_name}"),
        Action::Create => format!("Create {noun} in {kit_name}"),
    })
}

/// Formats whose text `document_read` extracts (PDF and Office), which a kit also edits.
const TEXT_EXTRACTED: &[&str] = &["pdf", "docx", "xlsx", "pptx"];
/// Text formats a kit edits (Markdown, in the Note kit): `document_read` reads them as they are.
const PLAIN_TEXT: &[&str] = &["md", "markdown"];

/// The instructions for a file of a kit: inspect and edit it through the kit's tools, never as
/// text. Names only the tools in `offered` (the tools of this turn). `None` when no kit opens the
/// file, and for a text file (Markdown) whose kit offers no tools to edit it.
pub fn linked_file_prompt(path: &str, offered: &[String]) -> Option<String> {
    let extension = path.trim().rsplit_once('.')?.1.to_ascii_lowercase();
    let kit = known().into_iter().find(|kit| kit.extensions.contains(&extension.as_str()))?;
    let (inspect, commands, run, check) =
        (tool_name(kit, Action::Inspect), tool_name(kit, Action::Commands), tool_name(kit, Action::Run), tool_name(kit, Action::Check));
    // Only the tools this turn offers are named.
    let has = |name: &String| offered.contains(name);
    let edits = has(&commands) && has(&run) && (kit.id == "kit.motion" || has(&check));
    // A text file whose kit offers no edit tools is a text file to the agent.
    if PLAIN_TEXT.contains(&extension.as_str()) && !edits {
        return None;
    }
    let lines = [
        Some(format!("Current linked {}: `{}`, open in {}.", kit.agent.noun, path.trim(), kit.name)),
        has(&inspect).then(|| {
            if kit.id == "kit.motion" {
                format!("Use the motion-editing skill. If you need a revision or layer ID, call {inspect} without preview.")
            } else {
                format!("Call {inspect} on this path to see {} (and, with `preview: true`, a rendered preview) before describing or changing it.", kit.agent.reports)
            }
        }),
        edits.then(|| {
            if kit.id == "kit.motion" {
                format!("Use {commands} for unfamiliar commands and {run} for edits. Use video.montage to cut supplied footage and keep the returned revision for the next edit.")
            } else {
                format!(
                    "To edit it, find command ids with {commands} (search by keywords such as {}), then call {run} with the steps. {run} saves the file and returns a new preview; check it, call {check} to list what the kit finds wrong, and fix or undo (`edit.undo`) when the result is wrong.",
                    kit.agent.queries
                )
            }
        }),
        Some(if TEXT_EXTRACTED.contains(&extension.as_str()) {
            if edits {
                "document_read extracts its text for reading; edit it only through the kit tools, never with document_write, fs_read, or apply_patch.".to_owned()
            } else {
                "document_read extracts its text for reading; never edit it with document_write, fs_read, or apply_patch.".to_owned()
            }
        } else if PLAIN_TEXT.contains(&extension.as_str()) {
            format!(
                "document_read reads its text as it is; edit it only through the kit tools, never with document_write, fs_read, or apply_patch. To put a generated image in it, call image_search, then insert the returned workspace-relative path as a Markdown image link such as `![Title](<Ideas/assets/image.png>)` with {run} (`text.insert`)."
            )
        } else {
            "Do not use document_read, document_write, fs_read, or apply_patch on this file: it is binary data.".to_owned()
        }),
    ];
    Some(lines.into_iter().flatten().collect::<Vec<_>>().join("\n"))
}

fn text_field(input: &Value, key: &str) -> String {
    input.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_owned()
}

/// The call's `path`, without the white space around it. Refused when it is missing or no string,
/// saying what it is, with a file of `extension` as the example.
fn given_path<'a>(input: &'a Value, extension: Option<&str>) -> Result<&'a str, KitToolError> {
    let example = extension.map(|extension| format!(", for example {{\"path\": \"report.{extension}\"}}")).unwrap_or_default();
    let form = format!("the file's path from the workspace folder, with its extension{example}");
    match input.get("path") {
        Some(Value::String(path)) if !path.trim().is_empty() => Ok(path.trim()),
        None | Some(Value::Null | Value::String(_)) => Err(KitToolError::invalid(format!("missing `path`: {form}. Nothing was run."))),
        Some(other) => {
            let other = found::short(&other.to_string(), 80);
            Err(KitToolError::invalid(format!("`path` is a string, not {other}: {form}. Nothing was run.")))
        }
    }
}

/// The path from the input, which must be a file of `kit`.
pub fn kit_path(input: &Value, kit: &KitDefinition) -> Result<String, KitToolError> {
    let path = given_path(input, kit.extensions.first().copied())?.to_owned();
    let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    if kit.extensions.contains(&extension.as_str()) {
        return Ok(path);
    }
    let hint = known()
        .into_iter()
        .find(|other| other.extensions.contains(&extension.as_str()))
        .map(|other| format!("; use the {}_* tools for it", other.agent.prefix))
        .unwrap_or_default();
    Err(KitToolError::invalid(format!("`{path}` is not a {} ({}){hint}", kit.agent.noun, kit.agent.formats)))
}

fn document_json(view: &DocumentView) -> Value {
    json!({
        "path": view.path,
        "summary": view.summary,
        "dirty": view.dirty,
        "canUndo": view.can_undo,
        "canRedo": view.can_redo,
        "details": view.details,
    })
}

/// A document answer without its structure (`details`): what `<prefix>_run` reports after
/// edits, so a long document's outline is not repeated on every call. `<prefix>_inspect` still
/// answers the whole of it.
fn document_summary_json(view: &DocumentView) -> Value {
    let mut document = json!({
        "path": view.path,
        "summary": view.summary,
        "dirty": view.dirty,
        "canUndo": view.can_undo,
        "canRedo": view.can_redo,
    });
    if !view.warnings.is_empty() {
        document["warnings"] = json!(view.warnings);
    }
    document
}

/// A `target.slide` or `target.page` that is not a whole number from 1 is an error: dropped, it
/// left inspect on the whole document and run on whatever part the kit was on. So is a
/// `target.slideId` or `target.pageId` that is not a whole number. A kit that declares its part
/// nouns (`parts`, `agent.parts`) takes each as the part's id as it lists it, even `slide` or
/// `page` ([`context::check_part`]); its `target` may name content of its kind (`range`) too.
fn check_target_part(input: &Value, parts: Option<&[&str]>) -> Result<(), KitToolError> {
    let Some(target) = input.get("target") else {
        return Ok(());
    };
    if let Some(ty) = crate::definitions::part_id_type(parts)
        && let Some(place) = ["slide", "page", "slideId", "pageId", "sheet"].into_iter().find(|key| target.get(*key).is_some())
    {
        return Err(KitToolError::invalid(format!(
            "`target` has `{place}`: this kit names a part by its id alone, `{{\"id\": \"{ty}:<id>\"}}` as the inspect tool lists it, never by its place"
        )));
    }
    if let Some(nouns) = parts {
        let named = declared_part(target, nouns);
        return named.map_or(Ok(()), |named| context::check_part(&named, "target", parts));
    }
    for key in ["slide", "page"] {
        if let Some(value) = target.get(key)
            && value.as_u64().is_none_or(|n| n < 1)
        {
            return Err(KitToolError::invalid(format!("`target.{key}` is {value}: {key}s are counted from 1 here (the first is 1)")));
        }
        let id = format!("{key}Id");
        if let Some(value) = target.get(&id)
            && value.as_u64().is_none()
        {
            return Err(KitToolError::invalid(format!(
                "`target.{id}` is {value}: it is the `id` the inspect tool lists for a {key}, a whole number"
            )));
        }
    }
    Ok(())
}

/// The members of `target` that name a part by one of the kit's declared nouns (`nouns`).
fn declared_part(target: &Value, nouns: &[&str]) -> Option<Value> {
    let named: Map<String, Value> = target
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| nouns.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!named.is_empty()).then_some(Value::Object(named))
}

/// The part an inspect's `target` names for a kit that declares its part nouns, as `context.set` takes
/// it. For a kit that names its parts by id alone, a diagnostic's `target` works as it is (KHP A24):
/// its `part` is that id.
fn inspected_part(kit: &KitDefinition, target: &Value) -> Option<Value> {
    let nouns = kit.agent.parts?;
    declared_part(target, nouns).or_else(|| {
        crate::definitions::part_id_type(kit.agent.parts)?;
        Some(json!({ "id": target.get("part").filter(|part| part.is_string())? }))
    })
}

/// `target.slide` or `target.page` of a `<prefix>_inspect` call, counted from 1; none for a kit
/// that declares its part nouns (`agent.parts`), whose nouns carry the part's id.
fn target_part(kit: &KitDefinition, input: &Value) -> Option<u64> {
    if kit.agent.parts.is_some() {
        return None;
    }
    numbered_part(input)
}

/// `target.slide` or `target.page`, counted from 1, as a kit that declares no part nouns takes it.
fn numbered_part(input: &Value) -> Option<u64> {
    let target = input.get("target")?;
    target.get("slide").or_else(|| target.get("page")).and_then(Value::as_u64).filter(|n| *n >= 1)
}

/// `target.slideId` or `target.pageId`: a part by its stable id, which names the same slide or
/// page after parts are added, deleted or moved, where a number names whatever is at that place.
/// None for a kit that declares its part nouns.
fn target_part_id(kit: &KitDefinition, input: &Value) -> Option<u64> {
    if kit.agent.parts.is_some() {
        return None;
    }
    part_by_id(input)
}

/// `target.slideId` or `target.pageId`, as a kit that declares no part nouns takes it.
fn part_by_id(input: &Value) -> Option<u64> {
    let target = input.get("target")?;
    target.get("slideId").or_else(|| target.get("pageId")).and_then(Value::as_u64)
}

/// How to address an inspected part again: by its stable id when the kit lists one (`id` of
/// `slide.inspect` or `page.inspect`), since a number names whatever is at that place after
/// parts are added, deleted or moved.
fn come_back(input: &Value, objects: &Value) -> String {
    let key = if input.get("target").and_then(|t| t.get("page").or_else(|| t.get("pageId"))).is_some() { "page" } else { "slide" };
    if let Some(id) = objects.get("id").and_then(Value::as_str).filter(|id| context::is_typed_id(id)) {
        return format!(
            "to come back to it later, pass `target: {{\"id\": \"{id}\"}}` to the run tool: it names this {key} even after {key}s are added, deleted or moved."
        );
    }
    match objects.get("id").and_then(Value::as_u64) {
        Some(id) => format!(
            "to come back to it later, pass `target: {{\"{key}Id\": {id}}}` to the run tool: it names this {key} even after {key}s are added, deleted or moved, where `{{\"{key}\": n}}` names whatever {key} is n-th by then."
        ),
        None => "to come back to it later, pass the same `target` to the run tool.".to_owned(),
    }
}

/// Goes to the `target` part, by number or by id: its number (counted from 1) and the document
/// there. `Ok(None)` without a part target, or when the kit has no `slide.go` or `page.go`.
/// A kit that declares its part nouns is never sent here: its parts are set through `context.set`.
async fn resolve_part(kits: &KitManager, view: &DocumentView, input: &Value) -> Result<Option<(u64, DocumentView)>, KitToolError> {
    if let Some(part) = numbered_part(input) {
        return Ok(go_to_part(kits, view, part).await?.map(|moved| (part, moved)));
    }
    let Some(id) = part_by_id(input) else { return Ok(None) };
    let mut params = Map::new();
    params.insert("id".into(), json!(id));
    let Some(executed) = part_command(kits, view, ["slide.go", "page.go"], params, &format!("part id {id}: ")).await? else {
        return Ok(None);
    };
    let index = executed.result.as_ref().and_then(|r| r.get("index")).and_then(Value::as_u64).ok_or_else(|| {
        KitToolError::invalid(format!("cannot go to part id {id}: the kit did not say which part it is; use `target: {{\"slide\": n}}`"))
    })?;
    Ok(executed.document.map(|document| (index + 1, document)))
}

/// The part members of a `target` the tools address themselves: a slide or page counted from 1, or
/// its stable id.
const PART_MEMBERS: [&str; 4] = ["slide", "page", "slideId", "pageId"];

/// A part named by an id and a number both (`{slide: 3, slideId: 275}`, `given.rs`): the id's
/// member and value, and the number's member.
fn id_and_number(part: &Value) -> Option<(&'static str, u64, &'static str)> {
    let id = ["slideId", "pageId"].into_iter().find(|key| part.get(*key).and_then(Value::as_u64).is_some_and(|id| id != 0))?;
    let number = ["slide", "page"].into_iter().find(|key| part.get(*key).and_then(Value::as_u64).is_some())?;
    Some((id, part.get(id).and_then(Value::as_u64)?, number))
}

/// Whether the document has a part with the id `id` (`key` is `slideId` or `pageId`): in the file's
/// open editor, an inspect in the agent's own editor state at that part; headless, the kit's part
/// command (`slide.go`, `page.go`) inside its editor state saved and put back. A kit that can tell
/// neither way (no editor-state hooks, no part command) is taken at its word: `true`.
async fn has_part_id(kits: &KitManager, editor: Option<&LiveDocument>, headless: Option<&DocumentView>, key: &str, id: u64) -> bool {
    if let Some(document) = editor {
        return kits.bridge().call(document, "inspect", json!({ "context": { "part": { key: id } } })).await.is_ok();
    }
    let Some(view) = headless else { return true };
    let mut params = Map::new();
    params.insert("id".into(), json!(id));
    part_command(kits, view, ["slide.go", "page.go"], params, "").await.is_ok()
}

/// The call with every part named by an id and a number both (its `target`, `view` and steps'
/// `at.part`) settled with the document: the id when the document has a part with it (it names the
/// same part after parts are added or moved), else the number (a model that fills in every member
/// may guess an id beside the number it means). A kit that declares its part nouns names a part
/// by its id alone.
async fn settled(kits: &KitManager, kit: &KitDefinition, path: &str, input: &Value) -> Value {
    let mut out = input.clone();
    if kit.agent.parts.is_some() {
        return out;
    }
    let mut parts: Vec<&mut Value> = Vec::new();
    if let Value::Object(members) = &mut out {
        for (key, value) in members.iter_mut() {
            match key.as_str() {
                "target" | "view" => parts.push(value),
                "steps" => {
                    parts.extend(value.as_array_mut().into_iter().flatten().filter_map(|step| step.get_mut("at").and_then(|at| at.get_mut("part"))))
                }
                _ => {}
            }
        }
    }
    parts.retain(|part| id_and_number(part).is_some());
    if parts.is_empty() {
        return out;
    }
    let editor = live(kits, kit, path).await;
    let headless = match &editor {
        Some(_) => None,
        None => kits.open(Caller::Agent, path).await.ok(),
    };
    let saved = match &headless {
        Some(view) => context::save(kits, view.kit_id, &view.document_id).await.ok(),
        None => None,
    };
    // Without the editor-state hooks a part command would move the kit's current part for good.
    let headless = headless.filter(|_| saved.as_ref().is_some_and(context::Saved::hooks));
    for part in parts {
        let Some((key, id, number)) = id_and_number(part) else { continue };
        let has = has_part_id(kits, editor.as_ref(), headless.as_ref(), key, id).await;
        if let Some(members) = part.as_object_mut() {
            members.remove(if has { number } else { key });
        }
    }
    if let (Some(view), Some(saved)) = (&headless, &saved) {
        let _ = context::restore(kits, view.kit_id, &view.document_id, saved).await;
    }
    out
}

/// The members the tools' `target` lists for the views of the kits' render commands, beside the
/// part members: what to look at by its typed `id`, a timeline's `time`, `range` and `frames`, a
/// spreadsheet's `sheet` and `range`, a document's `paragraphs`, and what else a diagnostic's
/// `target` names (KHP A24): the `objectId`, the `path`, the `cell`.
const VIEW_MEMBERS: [&str; 9] = ["id", "time", "range", "frames", "sheet", "paragraphs", "objectId", "path", "cell"];

/// Those of them that say what of a part is read, and name no part.
const CONTENT_MEMBERS: [&str; 3] = ["range", "cell", "paragraphs"];

/// The view a kit's render command ([`KitAgent::render`]) takes, read from the parameter schema the
/// kit publishes for it (`command.list`), so a kit adds a view member (`time`, `range`,
/// `sequence`, `comp`, …) without a change here.
///
/// [`KitAgent::render`]: crate::KitAgent::render
#[derive(Clone, Debug, PartialEq)]
enum RenderView {
    /// The kit publishes no parameter schema for it (it does not list the command, or its open
    /// editor does not say): the call's `target` goes as it is, and the kit refuses what it cannot
    /// draw.
    Unknown,
    Declared {
        /// The members its `target` declares; `None` when `target` takes any member.
        members: Option<Vec<String>>,
        /// Whether it takes a `target` at all.
        target: bool,
        /// Whether it takes a part as `slide`, counted from 0, beside its `target`.
        slide: bool,
    },
}

impl RenderView {
    fn of(params: &Value) -> Self {
        let Some(properties) = params.get("properties").and_then(Value::as_object) else { return Self::Unknown };
        let target = properties.get("target");
        let members = target.and_then(|target| match target.get("properties").and_then(Value::as_object) {
            Some(members) => Some(members.keys().cloned().collect()),
            None if target.get("additionalProperties") == Some(&Value::Bool(false)) => Some(Vec::new()),
            None => None,
        });
        Self::Declared { members, target: target.is_some(), slide: properties.contains_key("slide") }
    }

    /// Whether the render command's `target` names `member`.
    fn lists(&self, member: &str) -> bool {
        matches!(self, Self::Declared { members: Some(members), .. } if members.iter().any(|listed| listed == member))
    }

    /// Whether its `target` takes members it does not name (or the kit does not say).
    fn open(&self) -> bool {
        matches!(self, Self::Unknown | Self::Declared { target: true, members: None, .. })
    }

    /// Whether a part (`slide`, `page`, `slideId`, `pageId`) it does not name goes as `slide`.
    fn takes_slide(&self) -> bool {
        matches!(self, Self::Unknown | Self::Declared { slide: true, .. })
    }

    /// The view members a call may give: those its `target` names, and the parts it takes as
    /// `slide`.
    fn accepted(&self) -> Vec<String> {
        let mut accepted = match self {
            Self::Declared { members: Some(members), .. } => members.clone(),
            _ => Vec::new(),
        };
        if self.takes_slide() {
            accepted.extend(PART_MEMBERS.iter().filter(|part| !self.lists(part)).map(|part| (*part).to_owned()));
        }
        accepted
    }
}

/// Why a call's `target` cannot go to the render command.
#[derive(Debug, PartialEq)]
enum ViewRefused {
    /// A member the render command's schema does not declare.
    Undeclared(String),
    /// A part by id the tools could not number (the kit has no `slide.go` or `page.go`).
    Unnumbered(String),
}

/// What the kit's render command draws for a call (KHP A24, A39): the call's whole `target`, as it
/// gives it, at `scale` (1 unless given) and within `maxSize`. A part member (`slide`, `page`,
/// `slideId`, `pageId`) the command's `target` does not name goes as `slide`, counted from 0 (`part`
/// is it counted from 1); any other member it does not declare is refused, never dropped
/// ([`ViewRefused`]). Without a `target` the kit draws the document framed to its content.
///
/// Once the target names a part the command takes (a part member, or one of the kit's part
/// `nouns` it lists), the members the tools' `target` lists for other kits' views
/// ([`VIEW_MEMBERS`]: a timeline's `time`, a spreadsheet's `range`) that the command does not take
/// are another kind of file's and are left out: a model that fills in every member the schema
/// lists sends them all (`given.rs`). A member no kit's view has is still refused.
fn render_params(input: &Value, part: Option<u64>, view: &RenderView, nouns: &[&str]) -> Result<Map<String, Value>, ViewRefused> {
    let mut params = Map::new();
    let mut target = input.get("target").and_then(Value::as_object).cloned().unwrap_or_default();
    let parts: Vec<String> = target.keys().filter(|key| PART_MEMBERS.contains(&key.as_str()) && !view.lists(key)).cloned().collect();
    let names_part = (!parts.is_empty() && view.takes_slide())
        || target.keys().any(|key| view.lists(key) && (PART_MEMBERS.contains(&key.as_str()) || nouns.contains(&key.as_str())));
    if names_part && !view.open() {
        target.retain(|key, _| view.lists(key) || parts.contains(key) || !VIEW_MEMBERS.contains(&key.as_str()));
    }
    if let Some(first) = parts.first() {
        if view.takes_slide() {
            let part = part.ok_or_else(|| ViewRefused::Unnumbered(first.clone()))?;
            for key in &parts {
                target.remove(key);
            }
            params.insert("slide".into(), json!(part - 1));
        } else if !view.open() {
            return Err(ViewRefused::Undeclared(first.clone()));
        }
    }
    if !view.open()
        && let Some(member) = target.keys().find(|key| !view.lists(key))
    {
        return Err(ViewRefused::Undeclared(member.clone()));
    }
    if !target.is_empty() {
        params.insert("target".into(), Value::Object(target));
    }
    let scale = input.get("scale").filter(|scale| scale.is_number());
    params.insert("scale".into(), scale.cloned().unwrap_or(json!(1)));
    if let Some(size) = input.get("maxSize").filter(|size| size.is_u64()) {
        params.insert("maxSize".into(), size.clone());
    }
    Ok(params)
}

/// [`ViewRefused`] as the call's error: `invalid-params`, naming the member and the members the
/// kit's render command takes (A18, A48). Nothing was drawn.
fn view_refused(kit: &KitDefinition, command: &str, view: &RenderView, refused: ViewRefused) -> KitToolError {
    let inspect = tool_name(kit, Action::Inspect);
    match refused {
        ViewRefused::Undeclared(member) => {
            let accepted = view.accepted();
            let takes = if accepted.is_empty() {
                "it takes no `target`: call it without one for the whole document".to_owned()
            } else {
                format!("its `target` takes {}", accepted.iter().map(|member| format!("`{member}`")).collect::<Vec<_>>().join(", "))
            };
            KitToolError::invalid(format!(
                "`target.{member}` is not a view {}'s render command `{command}` (`agent.render`) draws: {takes} (its parameter schema, listed by {} with `{command}`). Nothing was drawn; call {inspect} with those members, or without `preview` to read that part as JSON.",
                short(kit),
                tool_name(kit, Action::Commands)
            ))
        }
        ViewRefused::Unnumbered(member) => KitToolError::invalid(format!(
            "cannot preview `target.{member}`: {}'s render command `{command}` takes a part by its number, and the kit has no `slide.go` or `page.go` to find it. Call {inspect} with `target: {{\"slide\": n}}` (counted from 1).",
            short(kit)
        )),
    }
}

/// What a rendered preview shows, for its caption: `part 2 of `a.kmockup``, `layer:12 of `a.kmockup``,
/// `{"id":"sequence:2","time":3} of `a.kfilm``.
fn rendered_caption(kit: &KitDefinition, params: &Map<String, Value>, file: &str) -> String {
    let what = if let Some(target) = params.get("target") {
        let named = target.get("id").filter(|_| target.as_object().is_some_and(|members| members.len() == 1)).and_then(|id| match id {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        });
        match named {
            Some(named) => format!("Preview of {named} in `{file}`"),
            None => format!("Preview of {target} in `{file}`"),
        }
    } else if let Some(slide) = params.get("slide").and_then(Value::as_u64) {
        format!("Preview of part {} of `{file}`", slide + 1)
    } else {
        format!("Preview of `{file}`")
    };
    format!("{what} from {}.", kit.name)
}

/// The shape of a value, for a message: `{change, result: {png}}`, keys two levels deep.
fn shape(value: &Value, depth: usize) -> String {
    match value {
        Value::Object(fields) if depth > 0 => {
            let keys: Vec<String> = fields
                .iter()
                .take(8)
                .map(|(key, value)| if value.is_object() && depth > 1 { format!("{key}: {}", shape(value, depth - 1)) } else { key.clone() })
                .collect();
            let more = if fields.len() > keys.len() { ", ..." } else { "" };
            format!("{{{}{more}}}", keys.join(", "))
        }
        Value::Object(_) => "{...}".to_owned(),
        Value::Array(_) => "an array".to_owned(),
        Value::String(_) => "a string".to_owned(),
        Value::Number(_) => "a number".to_owned(),
        Value::Bool(_) => "a boolean".to_owned(),
        Value::Null => "null".to_owned(),
    }
}

/// The failure of a kit's declared render command (`agent.render`), which never falls back to the
/// screenshot: the screenshot draws no `target`, so the model would see something other than what
/// it asked for and the kit's author would never learn the render command is broken (KHP A39,
/// A18). The message says what the command did and what it must answer (A48).
fn render_failure(kit: &KitDefinition, command: &str, what: &str, retryable: bool) -> KitToolError {
    let mut failure = KitToolError::new(
        ErrorCode::Failed,
        format!(
            "{} cannot preview: its render command `{command}` (`agent.render` in its kit.json) {what}. A render command takes `scale`, `maxSize`, and `target` or `slide` and answers `{{png}}`, a base64 PNG, at the top of its result. \
             Call {} without `preview` to read the document as JSON; the render command is the kit's to fix.",
            short(kit),
            tool_name(kit, Action::Inspect)
        ),
    );
    failure.retryable = retryable;
    failure
}

/// The base64 PNG a render command answered (`{png}`), decoded, and the rest of its answer: what
/// the picture shows (its size and scale, and for a timeline the frames and their times), which
/// the tools answer as `preview`. Any other answer is the render command's failure.
fn rendered_png(kit: &KitDefinition, command: &str, answer: Option<&Value>) -> Result<(Vec<u8>, Value), KitToolError> {
    use base64::Engine as _;
    let Some(answer) = answer.filter(|answer| !answer.is_null()) else {
        return Err(render_failure(kit, command, "answered nothing", false));
    };
    let Some(data) = answer.get("png").and_then(Value::as_str) else {
        return Err(render_failure(kit, command, &format!("answered `{}`, with no `png` string at the top", shape(answer, 2)), false));
    };
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| render_failure(kit, command, &format!("answered a `png` that is not base64 ({error})"), false))?;
    let shows: Map<String, Value> =
        answer.as_object().into_iter().flatten().filter(|(key, _)| *key != "png").map(|(key, value)| (key.clone(), value.clone())).collect();
    Ok((png, Value::Object(shows)))
}

/// The render command's own refusal, as a render failure: a kit that stopped or did not answer in
/// time may answer on a retry.
fn render_refused(kit: &KitDefinition, command: &str, error: KitToolError) -> KitToolError {
    render_failure(kit, command, &format!("failed: {}", error.message), error.retryable)
}

/// A preview drawn by the kit's own render command, and what it shows ([`rendered_png`]).
type Rendered = (Vec<Preview>, Value);

/// The view the kit's render command takes ([`RenderView`]), from the commands the kit lists for
/// the document.
async fn render_view(kits: &KitManager, view: &DocumentView, command: &str) -> RenderView {
    match kits.commands(Caller::Agent, view.kit_id, Some(&view.document_id), None).await {
        Ok(listed) => listed.iter().find(|listed| listed.id == command).map_or(RenderView::Unknown, |listed| RenderView::of(&listed.params)),
        Err(_) => RenderView::Unknown,
    }
}

/// [`render_view`] from the file's open editor (A7): the Kit UI protocol's `ai/commands` gives
/// each command's parameter schema as `schema`.
async fn live_render_view(kits: &KitManager, document: &LiveDocument, command: &str) -> RenderView {
    match kits.bridge().call(document, "commands", json!({ "query": command })).await {
        Ok(answer) => answer["commands"]
            .as_array()
            .and_then(|listed| listed.iter().find(|listed| listed["id"] == command))
            .and_then(|listed| listed.get("schema"))
            .map_or(RenderView::Unknown, RenderView::of),
        Err(_) => RenderView::Unknown,
    }
}

/// Whether `request` gives a `target` with members.
fn has_target(request: &Value) -> bool {
    request.get("target").and_then(Value::as_object).is_some_and(|target| !target.is_empty())
}

/// The render command's parameters for `request` (`target`, `scale`, `maxSize`): the view is
/// checked against the command's schema only when there is one to check.
async fn checked_render_params(
    kit: &KitDefinition,
    command: &str,
    request: &Value,
    part: Option<u64>,
    view: impl std::future::Future<Output = RenderView>,
) -> Result<Map<String, Value>, KitToolError> {
    let view = if has_target(request) { view.await } else { RenderView::Unknown };
    render_params(request, part, &view, kit.agent.parts.unwrap_or(&[])).map_err(|refused| view_refused(kit, command, &view, refused))
}

/// A preview drawn by the kit's own render command (KHP A24, A39) for `request` (`target`,
/// `scale`, `maxSize`, as `<prefix>_inspect` takes them; `part` is a part target's number, counted
/// from 1, when the tools know it): the call's view, never the kit's current part or time.
/// `Ok(None)` when the kit declares no render command, and its screenshot is the preview; a
/// declared one that fails or answers another shape is an error ([`render_failure`]). An inspect
/// is never an edit, whatever the kit reports about the command having changed its view.
async fn rendered_preview(
    kits: &KitManager,
    kit: &KitDefinition,
    view: &DocumentView,
    request: &Value,
    part: Option<u64>,
) -> Result<Option<Rendered>, KitToolError> {
    let Some(command) = kit.agent.render else { return Ok(None) };
    let params = checked_render_params(kit, command, request, part, render_view(kits, view, command)).await?;
    let caption = rendered_caption(kit, &params, view.path.as_deref().unwrap_or(&view.title));
    let mut params = params;
    let executed = loop {
        match kits.execute(Caller::User, view.kit_id, &view.document_id, command, params.clone()).await {
            Err(error) if let Some(narrowed) = part_alone(kit, &params, &error.to_string()) => params = narrowed,
            other => break other,
        }
    }
    .map_err(|error| render_refused(kit, command, KitToolError::from(error)))?;
    let (png, shows) = rendered_png(kit, command, executed.result.as_ref())?;
    Ok(Some((vec![Preview { caption, png }], shows)))
}

/// The render command's parameters without the view members its refusal (`refusal`) names, when
/// its `target` names a part beside other kits' view members ([`VIEW_MEMBERS`]): the render
/// command's schema was not known (an editor that does not list it), so the members a model
/// filled in for other kinds of file reached the kit (`given.rs`), which refused one. Only members
/// the kit itself refused go, never the part, nor the cells of a sheet: those are what the call asks
/// for, and their refusal its answer. `None` when there is nothing to leave out.
fn part_alone(kit: &KitDefinition, params: &Map<String, Value>, refusal: &str) -> Option<Map<String, Value>> {
    let target = params.get("target")?.as_object()?;
    let nouns = kit.agent.parts.unwrap_or(&[]);
    let is_part = |key: &str| PART_MEMBERS.contains(&key) || nouns.contains(&key);
    let of_cells = |key: &str| matches!(key, "range" | "cell") && crate::definitions::part_id_type(kit.agent.parts) == Some("sheet");
    // The part is in the target, or went as the render command's `slide` (`render_params`).
    if !target.keys().any(|key| is_part(key)) && !params.contains_key("slide") {
        return None;
    }
    let refused: Vec<&String> = target
        .keys()
        .filter(|key| !is_part(key) && !of_cells(key) && VIEW_MEMBERS.contains(&key.as_str()) && refusal.contains(&format!("target.{key}`")))
        .collect();
    if refused.is_empty() {
        return None;
    }
    let mut narrowed = params.clone();
    narrowed.insert(
        "target".into(),
        Value::Object(target.iter().filter(|(key, _)| !refused.contains(key)).map(|(key, value)| (key.clone(), value.clone())).collect()),
    );
    Some(narrowed)
}

/// Runs `step`, a read of the tools' own (the render command of a preview, an export, what an
/// inspect goes with), in the file's open editor, never saved: the answer of its `ai/run`.
///
/// The editor runs it as the agent. A kit may keep such a command from agents, who have the tool
/// for it (`agent.editorOnly`: "use the note_export tool"), and then refuses it; the tools' own
/// reads run all the same, as they do headless, so it runs again as the host's (`origin:
/// "system"`), in the form the tools list. It is not the host's from the start: an editor that
/// does not know `form` takes a host's step as a call of its person's.
async fn own_read(kits: &KitManager, document: &LiveDocument, step: Value) -> Result<Value, BridgeFailure> {
    let mut run = json!({ "steps": [step], "save": false });
    match kits.bridge().call(document, "run", run.clone()).await {
        Err(refused) if kept_from_agents(&refused.message) => {
            run["origin"] = json!("system");
            run["form"] = json!("published");
            kits.bridge().call(document, "run", run).await
        }
        answer => answer,
    }
}

/// Whether an open editor refused a step because its kit keeps the command from agents: the code
/// `unknown-command` before the refusal, or the words every kit refuses with.
fn kept_from_agents(refusal: &str) -> bool {
    refusal.contains("unknown-command: ") || refusal.contains("is the editor's, not an agent's command")
}

/// [`rendered_preview`] from the file's open editor (A7), through its `ai/run`, never saved
/// ([`own_read`]).
async fn live_rendered_preview(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    request: &Value,
    part: Option<u64>,
) -> Result<Option<Rendered>, KitToolError> {
    let Some(command) = kit.agent.render else { return Ok(None) };
    let params = checked_render_params(kit, command, request, part, live_render_view(kits, document, command)).await?;
    let caption = rendered_caption(kit, &params, &document.path);
    let mut params = params;
    let answer = loop {
        match own_read(kits, document, json!({ "command": command, "params": params })).await {
            Err(error) if let Some(narrowed) = part_alone(kit, &params, &error.to_string()) => params = narrowed,
            other => break other,
        }
    }
    .map_err(|error| render_refused(kit, command, KitToolError::from(error)))?;
    let (png, shows) = rendered_png(kit, command, export::first_result(&answer))?;
    Ok(Some((vec![Preview { caption, png }], shows)))
}

/// The objects of one slide or page, through the kit's `slide.inspect` or `page.inspect` query
/// (`{index}` counted from 0) when it has one: what an agent needs to find the object to edit.
/// What a spreadsheet or document holds, through the kit's own readers (`file.inspect {text}`,
/// `sheet.read`), cut to a size an agent can read: the content an inspect answer
/// lists, so cells and paragraphs need not be read through the object model. None for kits
/// without them, and for a slide or page target (listed as objects).
async fn part_content(kits: &KitManager, view: &DocumentView, input: &Value) -> Option<Value> {
    let target = input.get("target");
    if target.and_then(|t| t.get("slide").or_else(|| t.get("page"))).is_some() {
        return None;
    }
    if let Ok(executed) = kits.execute(Caller::User, view.kit_id, &view.document_id, "file.inspect", text_params(target)).await
        && let Some(content) = executed.result.and_then(|read| read_content(read, target))
    {
        return Some(content);
    }
    let (params, asked) = content_params(target);
    let executed = kits.execute(Caller::User, view.kit_id, &view.document_id, "sheet.read", params).await.ok()?;
    Some(sheet_content(&executed.result?, asked))
}

/// [`part_content`] from the file's open editor (A7), unsaved edits and all, or from the agent's
/// draft in it: what the editor's `inspect` (`answer`, asked with `inspection`) goes with. The
/// readers run through its `ai/run` in the part the inspect named and are never saved. They run
/// only for a document whose details say it has such content, so the inspect of any other kit
/// makes no call more: `blocks`, a document's paragraphs, and `sheets`, a workbook's. A workbook
/// whose kit gives no content of its own is read with `sheet.read`, which that kit must list
/// (`file.inspect` is not offered to agents, so it is in no list).
async fn live_content(kits: &KitManager, document: &LiveDocument, inspection: &Value, answer: &Value, input: &Value) -> Option<Value> {
    let target = input.get("target");
    if target.and_then(|t| t.get("slide").or_else(|| t.get("page"))).is_some() {
        return None;
    }
    let read = async |command: &str, params: Map<String, Value>| {
        let mut step = json!({ "command": command, "params": params });
        if let Some(context) = inspection.get("context") {
            step["context"] = context.clone();
        }
        let ran = if inspection["draft"] == true {
            kits.bridge().call(document, "run", json!({ "steps": [step], "save": false, "draft": true })).await
        } else {
            own_read(kits, document, step).await
        };
        export::first_result(&ran.ok()?).cloned()
    };
    let details = &answer["document"]["details"];
    let written = details["blocks"].is_array();
    if !written && !details["sheets"].is_array() {
        return None;
    }
    // A kit that lists its sheets by their ids gives a workbook's content itself.
    if written || details["workbook"]["sheets"].is_array() {
        let own = read("file.inspect", text_params(target)).await.and_then(|own| read_content(own, target));
        if written || own.is_some() {
            return own;
        }
    }
    let listed = kits.bridge().call(document, "commands", json!({ "query": "sheet.read" })).await.ok()?;
    if !listed["commands"].as_array()?.iter().any(|command| command["id"] == "sheet.read") {
        return None;
    }
    let (params, asked) = content_params(target);
    Some(sheet_content(&read("sheet.read", params).await?, asked))
}

/// The first and last paragraph an inspect's `target.paragraphs` asks for, counted from 0.
fn paragraph_span(target: Option<&Value>) -> Option<(usize, Option<usize>)> {
    let asked = target?.get("paragraphs")?.as_array()?;
    Some((asked.first().and_then(Value::as_u64).unwrap_or(0) as usize, asked.get(1).and_then(Value::as_u64).map(|n| n as usize)))
}

/// The first paragraph, the limit for this answer and the limit for all continuations
/// (both exclusive). Only an open-ended read continues to the end of the document.
fn paragraph_limits(span: Option<(usize, Option<usize>)>, total: usize) -> (usize, usize, usize) {
    let (from, last) = span.unwrap_or_default();
    let from = from.min(total);
    match last {
        Some(last) => {
            let end = last.saturating_add(1).min(total);
            (from, end, end)
        }
        None => (from, total.min(from + CONTENT_BLOCKS), total),
    }
}

/// The first and last paragraph of the page an inspect's `target` names (`page:<n>`), by the `pages` a
/// kit's content gives: the pair for each page, or `[]` for one without a paragraph.
fn page_span(target: Option<&Value>, pages: Option<&Value>) -> Option<(usize, Option<usize>)> {
    let number: usize = target?.get("id")?.as_str()?.strip_prefix("page:")?.parse().ok()?;
    let page = pages?.as_array()?.get(number.checked_sub(1)?)?.as_array()?;
    let at = |i: usize| page.get(i).and_then(Value::as_u64).map(|n| n as usize);
    // A blank page: no paragraph from the first on.
    Some(at(0).zip(at(1)).map_or((usize::MAX, None), |(from, to)| (from, Some(to))))
}

/// The parameters of a kit's `file.inspect` that reads the document's content: `text`, and the sheet
/// and range of a workbook an inspect's `target` names ([`content_params`]).
fn text_params(target: Option<&Value>) -> Map<String, Value> {
    let (mut params, _) = content_params(target);
    params.insert("text".into(), json!(true));
    params
}

/// The sheet and the range an inspect's `target` asks for, as a kit's `sheet.read` takes them
/// (`range`, or the `cell` of a diagnostic's target, and `sheet`, or a sheet's `id`), and whether a
/// range was asked for.
fn content_params(target: Option<&Value>) -> (Map<String, Value>, bool) {
    let mut params = Map::new();
    let asked = target.and_then(|t| t.get("range").or_else(|| t.get("cell"))).and_then(Value::as_str).map(str::to_owned);
    if let Some(range) = &asked {
        params.insert("range".into(), json!(range));
    }
    // A part noun's value is the part's id as the kit lists it: a string or a whole number.
    let by_id = target.and_then(|t| t.get("id")).filter(|id| id.as_str().is_some_and(|id| id.starts_with("sheet:")));
    if let Some(sheet) = target.and_then(|t| t.get("sheet")).filter(|sheet| sheet.is_string() || sheet.is_u64()).or(by_id) {
        params.insert("sheet".into(), sheet.clone());
    }
    (params, asked.is_some())
}

const CONTENT_ROWS: usize = 40;
const CONTENT_BLOCKS: usize = 80;

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_owned() } else { format!("{}…", text.chars().take(max).collect::<String>()) }
}

/// `sheet.read`'s rows as `[row number, values…]` under their column letters.
fn sheet_content(read: &Value, asked: bool) -> Value {
    let range = read["range"].as_str().unwrap_or("A1");
    let start = range.split(':').next().unwrap_or("A1");
    let letters: String = start.chars().take_while(char::is_ascii_alphabetic).collect();
    let first_row: usize = start[letters.len()..].parse().unwrap_or(1);
    let first_col = letters.chars().fold(0usize, |n, c| n * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1));
    let column = |mut n: usize| {
        let mut out = String::new();
        while n > 0 {
            out.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
            n = (n - 1) / 26;
        }
        out
    };
    let values = read["values"].as_array().cloned().unwrap_or_default();
    let width = values.iter().filter_map(Value::as_array).map(Vec::len).max().unwrap_or(0);
    let shown = if asked { values.len() } else { values.len().min(CONTENT_ROWS) };
    let rows: Vec<Value> = values
        .iter()
        .take(shown)
        .enumerate()
        .map(|(i, row)| {
            let mut out = vec![json!(first_row + i)];
            for v in row.as_array().into_iter().flatten() {
                out.push(match v {
                    Value::String(s) => json!(cut(s, 60)),
                    other => other.clone(),
                });
            }
            Value::Array(out)
        })
        .collect();
    let mut content = json!({
        "sheet": read["sheet"],
        "range": range,
        "columns": (0..width).map(|i| column(first_col + i)).collect::<Vec<_>>(),
        "rows": rows,
    });
    if shown < values.len() {
        content["more"] = json!(format!(
            "rows {}–{} of {} shown; pass target {{\"range\": \"{}{}:...\"}} for the rest",
            first_row,
            first_row + shown - 1,
            first_row + values.len() - 1,
            letters,
            first_row + shown
        ));
    }
    content
}

/// What `file.inspect` answered (`read`) as an inspect's `content`: the kit's own `content` when it
/// gives one, a document's `paragraphs` and their `formats` cut to a size an agent reads
/// ([`cut_content`]), a sheet's `rows` and theirs as the kit cut them; else the document's `blocks` as
/// paragraphs.
fn read_content(mut read: Value, target: Option<&Value>) -> Option<Value> {
    if let Some(Value::Object(content)) = read.get_mut("content").map(Value::take)
        && content.get("formats").is_some_and(Value::is_object)
    {
        if content.get("paragraphs").is_some_and(Value::is_array) {
            return Some(cut_content(content, target));
        }
        if content.get("rows").is_some_and(Value::is_array) {
            return Some(Value::Object(content));
        }
    }
    Some(document_content(read["blocks"].as_array()?, paragraph_span(target)))
}

/// Puts `content` in an inspect's `answer`. A kit's own content (the one with `formats`) says all its
/// outline of the document (`details.blocks`) does, so the outline does not go with it: the text
/// would be there twice, and the outline of a long document is not cut. Nor do the places of its
/// pages in the editor's window (`details.pages`), an entry for each: the `summary` says how many
/// there are.
fn with_content(answer: &mut Value, content: Value) {
    if content["formats"].is_object() {
        for details in ["/details", "/document/details"] {
            if let Some(details) = answer.pointer_mut(details).and_then(Value::as_object_mut) {
                details.remove("blocks");
                details.remove("pages");
            }
        }
    }
    answer["content"] = content;
}

/// The most bytes of JSON one answer's `content` takes, all its members together, and of one table
/// in it: about 10,000 tokens, less than the 50,000 characters over which a client puts an answer
/// in a file instead of showing it. The rest is asked for by its place.
const CONTENT_SIZE: usize = 40_000;
const CONTENT_TABLE_SIZE: usize = 20_000;
/// The most rows of a table listed with the rest of the document, and the characters of a text.
const CONTENT_TABLE_ROWS: usize = 40;
const CONTENT_TEXT: usize = 200;

/// The bytes `value` takes in an answer. A Chinese character is three, as it is about three times
/// the tokens of a Latin one.
fn size_of(value: &Value) -> usize {
    value.to_string().len()
}

/// A kit's own `content`: `paragraphs` (the body's blocks, each with its `id`, a table with its
/// `rows` of `cells` of `paragraphs`), the `formats` they name, and what else the kit gives with the
/// whole document (its page, headers, footers, named fields).
///
/// Without a target, the first blocks, long texts and long tables cut, each cut said in its place.
/// With `target.paragraphs` or the `id` of a page those blocks, and with the `id` of a table or a
/// paragraph, wherever it is, that one alone and whole. `formats` are those the answer names.
fn cut_content(mut content: Map<String, Value>, target: Option<&Value>) -> Value {
    let Some(Value::Array(blocks)) = content.remove("paragraphs") else { return Value::Object(content) };
    let formats = content.remove("formats");
    let total = blocks.len();
    let named = target.and_then(|t| t.get("id")).and_then(Value::as_str);
    let part = named.and_then(|id| {
        let parts = ["headers", "footers"].iter().filter_map(|part| content.get(*part)?.as_array()).flatten();
        blocks.iter().chain(parts).find_map(|block| block_of(block, id))
    });
    let mut out = Map::new();
    if let Some(block) = part {
        out.insert("paragraphs".into(), json!([block]));
    } else {
        let span = paragraph_span(target).or_else(|| page_span(target, content.get("pages")));
        let (from, to, end) = paragraph_limits(span, total);
        if span.is_none() {
            for (_, more) in &mut content {
                cut_block(more);
            }
            out = content;
        }
        // The headers, the fields and the page first, then as many blocks as the rest holds, with the
        // formats only they name.
        let mut used = HashSet::new();
        out.values().for_each(|value| formats_in(value, &mut used));
        let formats_size =
            |names: &HashSet<String>| -> usize { names.iter().filter_map(|name| Some(name.len() + 4 + size_of(formats.as_ref()?.get(name)?))).sum() };
        let others = out.values().map(size_of).sum::<usize>() + formats_size(&used);
        let mut left = CONTENT_SIZE.saturating_sub(others).max(CONTENT_SIZE / 4);
        let mut shown: Vec<Value> = Vec::new();
        for mut block in blocks.into_iter().skip(from).take(to.saturating_sub(from)) {
            cut_block(&mut block);
            let mut named = HashSet::new();
            formats_in(&block, &mut named);
            named.retain(|name| !used.contains(name));
            let size = size_of(&block) + formats_size(&named);
            if size > left && !shown.is_empty() {
                break;
            }
            left = left.saturating_sub(size);
            used.extend(named);
            shown.push(block);
        }
        let to = from + shown.len();
        let some = !shown.is_empty();
        out.insert("paragraphs".into(), Value::Array(shown));
        if some && to < end {
            out.insert("more".into(), json!(more_paragraphs(from, to, end, total)));
        }
    }
    out.insert("total".into(), json!(total));
    if let Some(Value::Object(mut formats)) = formats {
        let mut used = HashSet::new();
        out.values().for_each(|value| formats_in(value, &mut used));
        formats.retain(|name, _| used.contains(name.as_str()));
        out.insert("formats".into(), Value::Object(formats));
    }
    Value::Object(out)
}

/// The block with `id`: `block` itself, or one in its cells.
fn block_of(block: &Value, id: &str) -> Option<Value> {
    if block["id"] == id {
        return Some(block.clone());
    }
    match block {
        Value::Object(members) => ["rows", "cells", "paragraphs"].iter().filter_map(|m| members.get(*m)).find_map(|v| block_of(v, id)),
        Value::Array(items) => items.iter().find_map(|item| block_of(item, id)),
        _ => None,
    }
}

/// Cuts the long texts in `value` (a block's `text`, a field's `value`), each with its `length` in
/// characters, and its long tables, each with how to read the rest.
fn cut_block(value: &mut Value) {
    match value {
        Value::Object(members) => {
            for name in ["text", "value"] {
                if let Some(Value::String(text)) = members.get(name)
                    && text.chars().count() > CONTENT_TEXT
                {
                    let (short, length) = (cut(text, CONTENT_TEXT), text.chars().count());
                    members.insert(name.into(), json!(short));
                    members.insert("length".into(), json!(length));
                }
            }
            members.values_mut().for_each(cut_block);
            let id = members.get("id").cloned();
            if let Some(Value::Array(rows)) = members.get_mut("rows") {
                let (all, mut size) = (rows.len(), 0);
                let fit = rows.iter().take(CONTENT_TABLE_ROWS).take_while(|row| {
                    size += size_of(row);
                    size <= CONTENT_TABLE_SIZE
                });
                let kept = fit.count().max(1);
                if kept < all {
                    rows.truncate(kept);
                    let whole = format!("rows 0–{} of {all} shown; pass target {{\"id\": {}}} for the whole table", kept - 1, id.unwrap_or_default());
                    members.insert("more".into(), json!(whole));
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(cut_block),
        _ => {}
    }
}

/// The names in every `format` member of `value`.
fn formats_in(value: &Value, used: &mut HashSet<String>) {
    match value {
        Value::Object(members) => {
            for (name, member) in members {
                match member {
                    Value::String(format) if name == "format" => {
                        used.insert(format.clone());
                    }
                    member => formats_in(member, used),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| formats_in(item, used)),
        _ => {}
    }
}

/// That the paragraphs from `to` up to `end` were cut off, and how to read them.
fn more_paragraphs(from: usize, to: usize, end: usize, total: usize) -> String {
    format!("paragraphs {from}–{} of {total} shown; pass target {{\"paragraphs\": [{to}, {}]}} for the rest", to - 1, end - 1)
}

/// `file.inspect`'s blocks as paragraphs: index, style, kind and text.
fn document_content(blocks: &[Value], span: Option<(usize, Option<usize>)>) -> Value {
    let (from, to, end) = paragraph_limits(span, blocks.len());
    let paragraphs: Vec<Value> = blocks
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .map(|b| {
            let mut paragraph =
                json!({ "index": b["index"], "kind": b["kind"], "style": b["style"], "text": cut(b["text"].as_str().unwrap_or_default(), 200) });
            // Its id where the kit gives one: what a command names it by.
            if !b["id"].is_null() {
                paragraph["id"] = b["id"].clone();
            }
            paragraph
        })
        .collect();
    let mut content = json!({ "paragraphs": paragraphs, "total": blocks.len() });
    if to < end {
        content["more"] = json!(more_paragraphs(from, to, end, blocks.len()));
    }
    content
}

/// The commands nearest an unknown id, by the words in it (`paragraph.insertAfter` searches
/// `paragraph insert after`), for the error that tells the agent the id does not exist.
async fn nearest_commands(kits: &KitManager, view: &DocumentView, id: &str) -> String {
    let mut words = String::new();
    for ch in id.chars() {
        if ch == '.' || ch == '_' || ch == '-' {
            words.push(' ');
        } else if ch.is_uppercase() {
            words.push(' ');
            words.extend(ch.to_lowercase());
        } else {
            words.push(ch);
        }
    }
    match kits.commands(Caller::Agent, view.kit_id, Some(&view.document_id), Some(&words)).await {
        Ok(found) if !found.is_empty() => {
            let near: Vec<String> = found.iter().take(5).map(|c| format!("{} {}", c.id, c.description.as_deref().unwrap_or_default())).collect();
            format!(" — nearest commands: {}", near.join("; "))
        }
        _ => String::new(),
    }
}

/// Goes to one slide or page (`{index}` counted from 0) through the kit's `slide.go` or
/// `page.go`, so that its commands, which address the part being edited, address this one.
/// The first of `commands` the kit has, run with `params` (`{index: part - 1}` or `{id}`): `Ok(None)`
/// when it has none of them, the kit's error when it has one and refuses (a part past the end, an
/// unknown id), so a missing part is said and never quietly replaced by the whole document or the
/// part the kit was on.
async fn part_command(
    kits: &KitManager,
    view: &DocumentView,
    commands: [&str; 2],
    params: Map<String, Value>,
    context: &str,
) -> Result<Option<crate::manager::ExecuteView>, KitToolError> {
    for command in commands {
        match kits.execute(Caller::User, view.kit_id, &view.document_id, command, params.clone()).await {
            Ok(executed) => return Ok(Some(executed)),
            Err(KitError::Kit { reason: Some(ErrorReason::CommandNotFound), .. }) => {}
            Err(error) => return Err(KitToolError::from(error).context(context)),
        }
    }
    Ok(None)
}

fn part_index(part: u64) -> Map<String, Value> {
    Map::from_iter([("index".to_owned(), json!(part - 1))])
}

async fn go_to_part(kits: &KitManager, view: &DocumentView, part: u64) -> Result<Option<DocumentView>, KitToolError> {
    let context = format!("part {part} (counted from 1): ");
    Ok(part_command(kits, view, ["slide.go", "page.go"], part_index(part), &context).await?.and_then(|executed| executed.document))
}

async fn part_objects(kits: &KitManager, view: &DocumentView, part: u64) -> Result<Option<Value>, KitToolError> {
    model::warm(kits, view).await;
    let context = format!("part {part} (counted from 1): ");
    Ok(part_command(kits, view, ["slide.inspect", "page.inspect"], part_index(part), &context).await?.and_then(|executed| executed.result))
}

/// The kit's `view.screenshot` of `view` as `request` asks (KHP A39). A failure is no preview,
/// except when the call asked for a `scale` or a `target`: the kit's refusal then fails the call
/// ([`preview_failed`]) rather than leave the model without the image it asked for.
async fn preview(kits: &KitManager, kit: &KitDefinition, view: &DocumentView, request: &PreviewRequest) -> Result<Vec<Preview>, KitToolError> {
    let file = view.path.as_deref().unwrap_or(&view.title);
    match kits.preview_of(view.kit_id, &view.document_id, request).await {
        Ok(png) => Ok(vec![Preview { caption: format!("Preview of `{file}` from {}.", kit.name), png }]),
        Err(error) if asks_more(request) => Err(preview_failed(kit, file, request, error)),
        Err(error) => {
            tracing::warn!(error = %error, kit = kit.id, "kit preview failed");
            Ok(Vec::new())
        }
    }
}

/// What `<prefix>_inspect` with `preview: true` asks a kit without a render command for (KHP
/// A39): the call's `maxSize` (1024 unless given) and `scale`, and its `target`, less the part
/// the kit already went to (`went_to_part`, through `slide.go` or `page.go`), which its
/// screenshot then draws.
fn screenshot_request(input: &Value, went_to_part: bool) -> Result<PreviewRequest, KitToolError> {
    let max_size = match input.get("maxSize") {
        None | Some(Value::Null) => PREVIEW_SIZE,
        Some(size) => size.as_u64().filter(|size| (16..=4096).contains(size)).and_then(|size| u32::try_from(size).ok()).ok_or_else(|| {
            KitToolError::invalid(format!("`maxSize` is {size}: the most preview pixels on the longer side, a whole number from 16 to 4096"))
        })?,
    };
    let scale = match input.get("scale") {
        None | Some(Value::Null) => None,
        Some(scale) => Some(scale.as_f64().filter(|scale| scale.is_finite() && *scale > 0.0 && *scale <= 2.0).ok_or_else(|| {
            KitToolError::invalid(format!("`scale` is {scale}: preview pixels per document unit, above 0 and at most 2 (default 1)"))
        })?),
    };
    let mut target = input.get("target").and_then(Value::as_object).cloned().unwrap_or_default();
    if went_to_part {
        for key in ["slide", "page", "slideId", "pageId"] {
            target.remove(key);
        }
    }
    Ok(PreviewRequest { max_size, scale, target: (!target.is_empty()).then_some(target) })
}

/// Whether `request` asks for more than the whole document within a size, which every kit draws.
fn asks_more(request: &PreviewRequest) -> bool {
    request.scale.is_some() || request.target.is_some()
}

/// A preview the kit could not draw as the call asked. The kit's refusal (`invalid_params`: a
/// `target`, or a scale its engine would only enlarge) is `unsupported`, with the kit's reason
/// and the call that previews instead (KHP A18, A24, A39, A48); never another image instead.
fn preview_failed(kit: &KitDefinition, file: &str, request: &PreviewRequest, error: KitError) -> KitToolError {
    let refused = matches!(&error, KitError::Kit { reason: Some(ErrorReason::InvalidParams), .. });
    if !refused {
        return KitToolError::from(error).context(&format!("{} cannot preview `{file}`: ", short(kit)));
    }
    preview_unsupported(kit, file, request, &error.to_string())
}

/// [`preview_failed`]'s `unsupported`: what the call asked, `reason`, and what to call instead.
fn preview_unsupported(kit: &KitDefinition, file: &str, request: &PreviewRequest, reason: &str) -> KitToolError {
    let inspect = tool_name(kit, Action::Inspect);
    let (what, next) = match (&request.target, request.scale) {
        (Some(target), _) => (
            format!("of `target` {}", Value::Object(target.clone())),
            format!(
                "Call {inspect} without `target` for the whole document's preview, or with `target` and without `preview` to read that part as JSON. A kit previews a target through its render command (`agent.render` in its kit.json, KHP A24, A39)."
            ),
        ),
        (None, scale) => (
            format!("at scale {}", scale.unwrap_or(1.0)),
            format!(
                "Call {inspect} without `scale` (or with a smaller one) for its preview at the scale it draws; drawing previews at scale 2 is the kit's to add (KHP A39)."
            ),
        ),
    };
    KitToolError::new(ErrorCode::Unsupported, format!("{} cannot preview `{file}` {what}: {reason}. {next}", short(kit)))
}

/// The preview of a document open in its editor (`ai/preview`, `draft` for the agent's draft
/// there), which draws the whole document at scale 1 within `maxSize`: a `scale` or `target` it
/// cannot draw is refused ([`preview_unsupported`]) before anything is drawn.
fn editor_draws(kit: &KitDefinition, file: &str, request: &PreviewRequest) -> Result<(), KitToolError> {
    if request.target.is_some() || request.scale.is_some_and(|scale| (scale - 1.0).abs() > 1e-9) {
        return Err(preview_unsupported(kit, file, request, "its open editor previews the whole document at scale 1"));
    }
    Ok(())
}

/// The editor in the renderer that has `path` open, if one does (the Kit AI bridge, A7): the
/// agent's edits then go to it, so the person sees them and they join its undo history.
pub(crate) async fn live(kits: &KitManager, kit: &KitDefinition, path: &str) -> Option<LiveDocument> {
    kits.bridge().find(path).await.filter(|document| document.kit == kit.id)
}

async fn live_preview(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    request: &PreviewRequest,
) -> Result<Vec<Preview>, KitToolError> {
    editor_draws(kit, &document.path, request)?;
    Ok(match kits.bridge().preview(document, request.max_size).await {
        Ok(png) => vec![Preview { caption: format!("Preview of `{}` from {}.", document.path, kit.name), png }],
        Err(error) => {
            tracing::warn!(error = %error, kit = kit.id, "live kit preview failed");
            Vec::new()
        }
    })
}

/// Runs the kit tool `name` with `input`, editing live documents. `None` when `name` is not a
/// kit tool.
pub async fn call(kits: &KitManager, name: &str, input: &Value) -> Option<KitToolResult> {
    call_with(kits, name, input, CallOptions::default()).await
}

/// Runs the kit tool `name` with `input` and the harness's `options`, as this process's agent.
pub async fn call_with(kits: &KitManager, name: &str, input: &Value, options: CallOptions) -> Option<KitToolResult> {
    call_as(kits, name, input, options, process_agent()).await
}

/// The agent of a server that does not tell its connections apart: `agent-` and a suffix drawn
/// once per process.
pub fn process_agent() -> &'static str {
    static AGENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| format!("agent-{}", suffix()))
}

/// Four random lower-case letters and digits.
pub(crate) fn suffix() -> String {
    const DIGITS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    (0..4).map(|_| char::from(DIGITS[usize::from(rand::random::<u8>()) % DIGITS.len()])).collect()
}

/// Runs the kit tool `name` with `input` and the harness's `options` as the agent `agent` (its
/// connection's principal, the author of its writes in the document's journal).
pub async fn call_as(kits: &KitManager, name: &str, input: &Value, options: CallOptions, agent: &str) -> Option<KitToolResult> {
    call_routed(kits, name, input, options, agent, false).await
}

/// Runs the kit tool `name` as [`call_as`] does, for the environment (kition-env), which is not an
/// agent: it generates tasks and replays their object-model operations through `<prefix>_batch`
/// whether or not the kit offers that tool to agents (`agent.batch`). An agent's call of
/// `<prefix>_batch` that the kit does not offer is refused; nothing an agent sends reaches this.
pub async fn call_as_environment(kits: &KitManager, name: &str, input: &Value, options: CallOptions, agent: &str) -> Option<KitToolResult> {
    call_routed(kits, name, input, options, agent, true).await
}

async fn call_routed(kits: &KitManager, name: &str, input: &Value, options: CallOptions, agent: &str, environment: bool) -> Option<KitToolResult> {
    if name == media::TOOL {
        return Some(media::workspace(kits, input).await);
    }
    // On the heap: inline, a call takes hundreds of KiB of its caller's stack in a debug build.
    kits.in_document(kits.document_key(input), Box::pin(call_timed(kits, name, input, options, agent, environment))).await
}

/// What the kit answered to a read a call needs before it runs, `None` when the kit refused it (the call
/// then says why, in its own words). A kit that could not be reached ends the call: it did not start in
/// time, say. The next request starts it again, so a call that went on would answer from a kit it had not
/// read: a `revision` with no state behind it, which a later write is refused for or, worse, passes with.
fn reached<T>(answer: Result<T, KitError>) -> Result<Option<T>, KitToolError> {
    match answer {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.unreached() => {
            let mut failure = KitToolError::from(error);
            if failure.retryable {
                failure.message = format!("{}. Nothing was run: make the same call again.", failure.message.trim_end_matches('.'));
            }
            Err(failure)
        }
        Err(_) => Ok(None),
    }
}

/// The commands of `kit` whose parameters or answer hold a time (`unit: tick`, `kdm.Tick`), with
/// those schemas: what [`call_timed`] converts. Read once per kit from its headless executable's
/// command list, or, for a kit whose executable is not here in a host with editors, from the
/// editor that has the call's `path` open; a kit with neither has none here. An executable that could
/// not be reached ([`reached`]) fails the call, whose times would go to the kit unconverted, unless that
/// editor lists the commands.
async fn timed_commands(kits: &KitManager, kit: &'static KitDefinition, input: &Value) -> Result<Timed, KitToolError> {
    static TIMED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<&'static str, Timed>>> = std::sync::LazyLock::new(Default::default);
    if let Some(known) = TIMED.lock().ok().and_then(|known| known.get(kit.id).cloned()) {
        return Ok(known);
    }
    if kit.executable.is_none() {
        return Ok(Timed::default());
    }
    let asked = kits.has_executable(kit.id) || !kits.editors();
    let listed = if asked { reached(kits.commands(Caller::Agent, kit.id, None, None).await) } else { Ok(None) };
    let commands: Vec<(String, Value, Option<Value>)> = match listed {
        Ok(Some(commands)) => commands.into_iter().map(|command| (command.id, command.params, command.output)).collect(),
        Ok(None) if asked => return Ok(Timed::default()),
        unlisted => {
            let unlisted = unlisted.map(|_| Timed::default());
            let Ok(path) = kit_path(input, kit) else { return unlisted };
            let Some(document) = live(kits, kit, &path).await else { return unlisted };
            let Ok(answer) = kits.bridge().call(&document, "commands", json!({ "query": "" })).await else { return unlisted };
            answer["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|command| {
                    let id = command["id"].as_str()?.to_owned();
                    let output = command.get("output").or_else(|| command.get("outputSchema")).filter(|output| !output.is_null()).cloned();
                    Some((id, command.get("schema").or_else(|| command.get("params")).cloned().unwrap_or(Value::Null), output))
                })
                .collect()
        }
    };
    let timed: Timed = std::sync::Arc::new(
        commands
            .into_iter()
            .filter(|(_, params, output)| time::holds_time(params) || output.as_ref().is_some_and(time::holds_time))
            .map(|(id, params, output)| (id, (params, output)))
            .collect(),
    );
    if let Ok(mut known) = TIMED.lock() {
        known.insert(kit.id, std::sync::Arc::clone(&timed));
    }
    Ok(timed)
}

/// Commands by id, each with its parameters' and its answer's schema ([`timed_commands`]).
type Timed = std::sync::Arc<std::collections::HashMap<String, (Value, Option<Value>)>>;

/// A tool call with every time an agent writes and reads in seconds ([`time`]): the seconds of
/// its run steps' and batch commands' parameters, and of a batch's field values, become the
/// ticks the kit takes before anything runs (a time in any other form is refused, naming the step);
/// the ticks of the steps' answers, of the objects read and changed, and of diagnostics' targets
/// become seconds after.
async fn call_timed(kits: &KitManager, name: &str, input: &Value, options: CallOptions, agent: &str, environment: bool) -> Option<KitToolResult> {
    let (kit, action) = match route(kits, name, input)? {
        Ok(routed) => routed,
        Err(refused) => return Some(Err(refused)),
    };
    if let Err(refused) = refuse_unknown_arguments(kit, name, action, input).and_then(|()| refuse_malformed_arguments(kit, action, input)) {
        return Some(Err(refused));
    }
    if let Err(refused) = refuse_host_file(kits, kit, action, input).await {
        return Some(Err(refused));
    }
    // An export's times are in its `options`; one without options asks the kit for nothing here (a
    // copy in the kit's own format needs no kit at all).
    let export_options = action == Action::Export && input["options"].as_object().is_some_and(|options| !options.is_empty());
    let commands = if export_options || matches!(action, Action::Run | Action::Batch | Action::Inspect | Action::Check) {
        match timed_commands(kits, kit, input).await {
            Ok(commands) => commands,
            Err(failure) => return Some(Err(failure)),
        }
    } else {
        Default::default()
    };
    // A batch the kit does not offer the caller is refused as such by the call, before any of its
    // values is read.
    let offered = action != Action::Batch || kit.agent.batch || environment;
    // A batch's operations are converted by the kit's description: read it now in a process where
    // nothing has yet (the batch reads its document before anything runs anyway).
    if action == Action::Batch
        && offered
        && let Err(failure) = described_now(kits, kit, input).await
    {
        return Some(Err(failure));
    }
    let fields = kits.timed_fields(kit.id);
    let mut input = input.clone();
    if offered && let Err(refused) = timed_input(&commands, &fields, action, &mut input) {
        return Some(Err(refused));
    }
    if let Err(refused) = timed_view_input(kit, &commands, action, &mut input).and_then(|()| timed_export_input(kit, &commands, action, &mut input)) {
        return Some(Err(refused));
    }
    let answer = match call_checked(kits, (kit, action), &input, options, agent, environment).await? {
        Err(failure) if action == Action::Run => Err(also_wrong(kits, kit, &input, options, failure).await),
        answer => answer,
    };
    let fields = kits.timed_fields(kit.id);
    let details = crate::definitions::details_schema(kit.id);
    // A refusal tells its times in seconds too: what others changed (`others`), the objects it
    // names and a conflict's place in time.
    let answer = answer.map_err(|mut failure| {
        if let Some(output) = failure.output.as_mut() {
            timed_output(&commands, &fields, action, &input, output);
            if !fields.is_empty() {
                time::places_out(output);
            }
        }
        failure
    });
    Some(answer.map(|mut out| {
        timed_output(&commands, &fields, action, &input, &mut out.output);
        // What the call changed, by its length as it is answered: a time in seconds may be longer.
        if matches!(action, Action::Run | Action::Batch)
            && input["changes"] != "all"
            && let Some(changes) = out.output.get_mut("changes")
        {
            receipts::within_bytes(changes);
        }
        // What a preview shows (`preview`), by the render command's output schema.
        if let (Some((_, Some(schema))), Some(shows)) = (kit.agent.render.and_then(|render| commands.get(render)), out.output.get_mut("preview")) {
            time::seconds_out(schema, shows);
        }
        // A conflict's place in time, for a kit whose object model keeps ticks.
        if !fields.is_empty() {
            time::places_out(&mut out.output);
        }
        // The document's details (`view.describe` `state`) as the kit declares them
        // (`agent.details`): its times in seconds.
        // The details sit in the answer's `document`, or at its top (an inspect answer's own).
        if let Some(schema) = &details {
            if let Some(state) = out.output.get_mut("document").and_then(|document| document.get_mut("details")) {
                time::seconds_out(schema, state);
            }
            if let Some(state) = out.output.get_mut("details") {
                time::seconds_out(schema, state);
            }
        }
        out
    }))
}

/// A run's failure with what else is wrong in its steps ([`later::with_later_errors`]): of a file the
/// headless kit edits. An open editor and a draft say the first error only.
async fn also_wrong(kits: &KitManager, kit: &KitDefinition, input: &Value, options: CallOptions, failure: KitToolError) -> KitToolError {
    let draft = kit.agent.drafts && input["draft"].as_bool().unwrap_or(options.draft);
    let (Ok(path), Some(steps)) = (kit_path(input, kit), input["steps"].as_array()) else { return failure };
    if draft || options.system.is_some() || live(kits, kit, &path).await.is_some() {
        return failure;
    }
    let (Some(view), Ok(target)) = (kits.held(Caller::Agent, &path).await, context::run_part(input, kit.agent.parts)) else { return failure };
    Box::pin(later::with_later_errors(kits, kit, &view, &path, &in_agent_scope(steps), target.as_ref(), failure)).await
}

/// The kit's description (`model.describe`), read from the call's headless document when no call
/// has read it yet in this process, so a batch's seconds are converted on a cold process's first
/// call as on a warm one's. A document open in its editor is the editor's to describe; one that
/// cannot be read is left to the call, which says why, and a kit that could not be reached
/// ([`reached`]) fails the call, whose times would go to it unconverted.
async fn described_now(kits: &KitManager, kit: &'static KitDefinition, input: &Value) -> Result<(), KitToolError> {
    if kits.described(kit.id).is_some() || kit.executable.is_none() {
        return Ok(());
    }
    let Ok(path) = kit_path(input, kit) else { return Ok(()) };
    if live(kits, kit, &path).await.is_some() {
        return Ok(());
    }
    let Some(view) = reached(kits.open(Caller::Agent, &path).await)? else { return Ok(()) };
    let described = reached(kits.model(Caller::Agent, view.kit_id, &view.document_id, "model.describe", Map::new()).await)?;
    if let Some(described) = described.filter(|described| described["types"].is_object()) {
        kits.remember_described(kit.id, &described);
    }
    Ok(())
}

/// The seconds of `input` as ticks ([`call_timed`]).
fn timed_input(
    commands: &std::collections::HashMap<String, (Value, Option<Value>)>,
    fields: &std::collections::HashMap<String, Map<String, Value>>,
    action: Action,
    input: &mut Value,
) -> Result<(), KitToolError> {
    let (list, what) = match action {
        Action::Run => ("steps", "step"),
        Action::Batch => ("ops", "op"),
        _ => return Ok(()),
    };
    for (index, step) in input.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
        let command = if action == Action::Run { step["command"].as_str() } else { step["id"].as_str().filter(|_| step["op"] == "command") };
        let Some((schema, _)) = command.and_then(|command| commands.get(command)) else { continue };
        let Some(params) = step.get_mut("params") else { continue };
        time::ticks_in(schema, params, &format!("/{list}/{index}/params"), "params")
            .map_err(|why| KitToolError::invalid(format!("{what} {index}: {why}. Nothing was run.")).at(Some(index)))?;
    }
    if action == Action::Batch
        && let Some(ops) = input.get_mut("ops")
    {
        time::ops_in(fields, ops, "/ops").map_err(|why| KitToolError::invalid(format!("{why}. Nothing was run.")))?;
    }
    Ok(())
}

/// The ticks of an answer as seconds ([`call_timed`]).
fn timed_output(
    commands: &std::collections::HashMap<String, (Value, Option<Value>)>,
    fields: &std::collections::HashMap<String, Map<String, Value>>,
    action: Action,
    input: &Value,
    output: &mut Value,
) {
    if action == Action::Run {
        let steps: Vec<Option<&str>> = input["steps"].as_array().into_iter().flatten().map(|step| step["command"].as_str()).collect();
        // The steps that stay, and those a failed run took back: either starts at the first step.
        for list in ["completed", "rolledBack"] {
            for (index, done) in output.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
                let command = done["command"].as_str().map(str::to_owned).or_else(|| steps.get(index).copied().flatten().map(str::to_owned));
                if let (Some((_, Some(schema))), Some(result)) = (command.and_then(|command| commands.get(&command)), done.get_mut("result")) {
                    time::seconds_out(schema, result);
                }
            }
        }
    }
    time::objects_out(fields, output);
    time::diagnostics_out(output, commands);
}

/// The view a preview draws (an inspect's `target`, a run's `view`), its seconds as ticks where
/// the kit's render command (`agent.render`) marks its `target`'s times.
fn timed_view_input(
    kit: &KitDefinition,
    commands: &std::collections::HashMap<String, (Value, Option<Value>)>,
    action: Action,
    input: &mut Value,
) -> Result<(), KitToolError> {
    let member = match action {
        Action::Inspect if input["preview"] == true => "target",
        Action::Run => "view",
        _ => return Ok(()),
    };
    let Some((schema, _)) = kit.agent.render.and_then(|render| commands.get(render)) else { return Ok(()) };
    let Some(target_schema) = schema.pointer("/properties/target") else { return Ok(()) };
    let Some(view) = input.get_mut(member).filter(|view| view.is_object()) else { return Ok(()) };
    time::ticks_in(target_schema, view, &format!("/{member}"), member).map_err(|why| KitToolError::invalid(format!("{why}. Nothing was drawn.")))
}

/// An export's `options`, their seconds as ticks where the kit's export command (`agent.export`)
/// marks a time: the tool gives them to that command as its parameters.
fn timed_export_input(
    kit: &KitDefinition,
    commands: &std::collections::HashMap<String, (Value, Option<Value>)>,
    action: Action,
    input: &mut Value,
) -> Result<(), KitToolError> {
    if action != Action::Export {
        return Ok(());
    }
    let Some((schema, _)) = kit.agent.export.as_ref().and_then(|export| commands.get(export.command)) else { return Ok(()) };
    let Some(options) = input.get_mut("options").filter(|options| options.is_object()) else { return Ok(()) };
    time::ticks_in(schema, options, "/options", "options").map_err(|why| KitToolError::invalid(format!("{why}. Nothing was exported.")))
}

/// How often a call is checked again because someone changed its document meanwhile, before it is refused.
const CHECKS: usize = 3;

/// The call, checked and run on one state of its document: when someone else changes the document between
/// the check and the run, nothing was run, and the call starts again on the document as it is then.
async fn call_checked(
    kits: &KitManager,
    routed: (&'static KitDefinition, Action),
    input: &Value,
    options: CallOptions,
    agent: &str,
    environment: bool,
) -> Option<KitToolResult> {
    let mut checks = 0;
    loop {
        checks += 1;
        let overtaken = Overtaken::default();
        let answer = Box::pin(call_as_inner(kits, routed, input, options, agent, environment, &overtaken)).await;
        if checks == CHECKS || !overtaken.is_set() {
            return answer;
        }
    }
}

async fn call_as_inner(
    kits: &KitManager,
    (kit, action): (&'static KitDefinition, Action),
    input: &Value,
    options: CallOptions,
    agent: &str,
    environment: bool,
    overtaken: &Overtaken,
) -> Option<KitToolResult> {
    if let Err(refused) = refuse_too_many_steps(action, input) {
        return Some(Err(refused));
    }
    if let Err(refused) = refuse_editor_only(kit, action, input) {
        // An earlier step's own refusal comes first (C7).
        let earlier = match (action, refused.index) {
            (Action::Run, Some(index)) => {
                let given = given::given(kit, input);
                let steps = given["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
                context::refusal_before(kit, steps, given.get("target"), index)
            }
            _ => None,
        };
        return Some(Err(earlier.unwrap_or(refused)));
    }
    // The call a model meant that filled in every optional parameter (`basis: ""`, every kit's
    // `target` members): `given.rs`.
    let input = &given::arguments(kits, kit, input).await;
    // A kit that supports drafts says so in its manifest (`agent.drafts`, KHP A12), and only such
    // a kit offers the draft tools (A35) that hand a draft to the person. A call that asks another
    // kit for a draft is refused; so is an edit of it while the server makes the agent's edits
    // drafts (`--drafts`), which chose not to edit files directly: unless the call says
    // `draft: false`, nothing is changed, rather than an edit stranded in a draft no tool hands
    // over, or a file edited against the server's mode.
    let asked = input.get("draft").and_then(Value::as_bool);
    if !kit.agent.drafts && (asked == Some(true) || (asked.is_none() && options.draft && matches!(action, Action::Run | Action::Batch))) {
        let path = text_field(input, "path");
        let why =
            if asked == Some(true) { "so it has no draft to edit or read" } else { "and this server makes the agent's edits drafts (`--drafts`)" };
        return Some(Err(KitToolError::new(
            ErrorCode::Unsupported,
            format!(
                "{} keeps no drafts (its kit.json does not declare `agent.drafts`), {why}: nothing was changed. To edit `{path}` itself, when the person wants that, call again with `draft: false`.",
                kit.name
            ),
        )));
    }
    let draft = kit.agent.drafts && asked.unwrap_or(options.draft);
    if let Err(refused) = refuse_without_executable(kits, kit, action, input, draft).await {
        return Some(Err(refused));
    }
    if options.system.is_some()
        && let Err(refused) = refuse_system(action, input, draft)
    {
        return Some(Err(refused));
    }
    // A tool the kit does not offer is refused, whoever names it: an agent writes through
    // `<prefix>_run`. Only the environment replays object-model operations (`call_as_environment`).
    if action == Action::Batch && !kit.agent.batch && !environment {
        return Some(Err(KitToolError::new(
            ErrorCode::Unsupported,
            format!(
                "{} does not offer `{}` (its kit.json does not declare `agent.batch`): write through {} steps, commands such as those {} finds. Nothing was run.",
                kit.name,
                tool_name(kit, Action::Batch),
                tool_name(kit, Action::Run),
                tool_name(kit, Action::Commands)
            ),
        )));
    }
    if let Err(refused) = refuse_undo_in_batch(kit, action, input) {
        return Some(Err(refused));
    }
    // A kit that takes no run context and has no parts refuses a run's `target` in its own
    // words, naming the command's parameter, whatever shape the target has: before the shape is
    // checked (a step's `on` and `at` are refused later, with the command's declarations).
    if action == Action::Run
        && kit.takes_no_run_context()
        && kit.agent.parts.is_none()
        && input.get("target").is_some_and(|target| !target.is_null())
        && let Err(error) = context::refuse_run_context(
            kit,
            input["steps"].as_array().map(|steps| &steps[..steps.len().min(1)]).unwrap_or_default(),
            input.get("target"),
            &Default::default(),
        )
    {
        return Some(Err(error));
    }
    if matches!(action, Action::Inspect | Action::Run)
        && let Err(error) = check_target_part(input, kit.agent.parts)
    {
        return Some(Err(error));
    }
    let mut basis = match input.get("basis") {
        None | Some(Value::Null) => None,
        Some(Value::String(basis)) if !basis.trim().is_empty() => Some(basis.trim().to_owned()),
        Some(other) => {
            return Some(Err(KitToolError::invalid(format!(
                "`basis` is {other}: the `revision` of the last answer you were given for this file (a string, for example \"qx7\")"
            ))));
        }
    };
    let writes = matches!(action, Action::Run | Action::Batch);
    let tracked = matches!(action, Action::Inspect | Action::Run | Action::Check | Action::Query | Action::Batch);
    let path = if tracked { kit_path(input, kit).ok() } else { None };
    // An agent's draft on a server that keeps headless drafts is never the open editor's (R9).
    let editor = match &path {
        Some(path) if !(draft && kits.headless_drafts()) => live(kits, kit, path).await,
        _ => None,
    };
    let in_editor = editor.is_some();
    // The document's journal: the file the headless kit edits, or the agent's headless draft
    // of it; or, for a file open in an editor that says what changed (capability `changes`, C3b),
    // the editor's document, whose edits are followed from its KDM state (`follow_editor`).
    let journaled = match &path {
        Some(path) if !in_editor && (!draft || kits.headless_drafts()) => kits.resolve(path).ok().map(|file| (path.clone(), file)),
        _ => None,
    };
    // An open editor that does not say what changed (no `changes`, or the agent's draft in it)
    // cannot check a write's `basis`: the write runs unchecked and its answer says so
    // (`guardUnavailable`), as every read of that editor does.
    let followed = editor.as_ref().filter(|document| !draft && document.can("changes"));
    let key = match (followed, &path) {
        (Some(_), Some(path)) => kits.resolve(path).ok().map(|file| format!("{}{}", file.display(), journal::EDITOR)),
        _ => journaled.as_ref().map(|(_, file)| format!("{}{}", file.display(), if draft { journal::DRAFT } else { "" })),
    };
    if writes && options.require_basis && basis.is_none() && key.is_some() {
        return Some(Err(KitToolError::invalid(format!(
            "this server takes a write only with `basis` (`--require-basis`): pass the `revision` of the last answer you were given for `{}` (every inspect, query, run and batch answers one; call {} for one now). Nothing was run.",
            path.as_deref().unwrap_or_default(),
            tool_name(kit, Action::Inspect)
        ))));
    }
    // A file the agent edits headless (no draft, no open editor): changes made outside its calls.
    let watched = if draft { None } else { journaled.clone() };
    // What the call checks is the file at this version or a later one; a write runs on no other.
    let looked = match &watched {
        Some((path, _)) => kits.file_version(path).await,
        None => None,
    };
    if let Some((path, file)) = &watched
        && outside::known(file)
        && (moved(kits, path, file, looked.as_deref()).await || served(kits, path).await.is_some_and(|now| Some(now) != outside::last_served(file)))
    {
        // A kit that could not be reached ends the call with the change still to be found by the next one.
        if let Err(failure) = outside_change(kits, path, file, key.as_deref(), looked.clone()).await {
            return Some(Err(failure));
        }
    }
    let mut notice = None;
    if let Some((_, file)) = &watched {
        if options.system.is_some() {
            // The host is told for itself (or by `others`), and the agents' notice stays theirs.
            notice = outside::take_for_host(file).filter(|_| basis.is_none());
        } else if basis.is_some() {
            // Told what others changed (`others`) instead.
            outside::clear(file);
        } else if writes && !refuses_outside(options) {
            // `--guard off` is told, not refused.
            notice = outside::take_refusal(file);
        } else if writes {
            if let Some(found) = outside::take_refusal(file) {
                let what = if action == Action::Run { "run" } else { "batch" };
                let mut refused =
                    KitToolError::new(ErrorCode::Failed, format!("{} Nothing was run; {what} it again with the right target.", found.summary));
                refused.retryable = true;
                refused.output = Some(json!({ "changedOutside": found.detail }));
                return Some(Err(refused));
            }
        } else {
            notice = outside::take_report(file);
        }
    }
    let revision_before = key.as_ref().map(|key| kits.inner.journals.revision(key));
    let version_before = match (followed, &key) {
        (Some(document), Some(key)) => follow_editor(kits, document, key).await,
        _ => None,
    };
    if followed.is_some()
        && let Some(key) = &key
    {
        let notice_key = std::path::Path::new(key);
        if revision_before.as_deref() != Some(&kits.inner.journals.revision(key)) {
            outside::note(
                notice_key,
                &outside::Outside {
                    summary: "the editor changed outside your calls; inspect again before editing".into(),
                    detail: json!({"path":path,"now":"editor changed"}),
                },
            );
        }
        if options.system.is_some() {
            notice = outside::take_for_host(notice_key).filter(|_| basis.is_none());
        } else if basis.is_some() {
            outside::clear(notice_key);
        } else if writes && !refuses_outside(options) {
            notice = outside::take_refusal(notice_key);
        } else if writes {
            if let Some(found) = outside::take_refusal(notice_key) {
                let mut error = KitToolError::new(ErrorCode::Failed, found.summary);
                error.retryable = true;
                error.output = Some(json!({"changedOutside":found.detail}));
                return Some(Err(error));
            }
        } else {
            notice = outside::take_report(notice_key);
        }
    }
    if let (Some(document), Some(key)) = (followed.filter(|document| document.can("premises")), &key) {
        let state = guard::Reader::Editor(document)
            .context(kits, "state", Map::new())
            .await
            .ok()
            .flatten()
            .and_then(|answer| answer.get("state").cloned())
            .unwrap_or(Value::Null);
        kits.inner.journals.observe_state(key, state);
        inputs::observe_from(kits, key, guard::Reader::Editor(document)).await;
        derived::capture_from(kits, key, guard::Reader::Editor(document)).await;
        history::capture_from(kits, key, guard::Reader::Editor(document)).await;
    }
    if let (Some(key), Some(path)) = (&key, &path)
        && !in_editor
    {
        let view = if draft {
            match drafts::document(kits, kit, path, writes).await {
                Ok(id) => kits.document(Caller::Agent, kit.id, &id).await,
                Err(error) => return Some(Err(error)),
            }
        } else {
            kits.open(Caller::Agent, path).await
        };
        let view = match reached(view) {
            Ok(view) => view,
            Err(failure) => return Some(Err(failure)),
        };
        // The kit may just have read a newer file, whose change the journal does not have.
        if watched.is_some() && kits.file_version(path).await != looked {
            return Some(Err(overtaken.refusal(path)));
        }
        if let Some(view) = view {
            let state = match context::save(kits, view.kit_id, &view.document_id).await {
                Ok(context::Saved::State(state)) => state,
                _ => Value::Null,
            };
            kits.inner.journals.observe_state(key, state);
            inputs::observe(kits, key, &view).await;
            history::capture(kits, key, &view).await;
            derived::capture(kits, key, &view).await;
        }
    }
    // The file's editor opened after the agent was given `basis` by the headless kit (the live
    // window opens it for the agent's first edit): `basis` is the editor journal's beginning
    // when the editor opened the file as that revision left it (`editor_took_over`).
    if let (Some(document), Some(key), Some(path), Some(given)) = (followed, &key, &path, &basis)
        && let Some(start) = editor_took_over(kits, document, key, path, given).await
    {
        basis = Some(start);
    }
    // What others changed since `basis`, and the guard on a write.
    let since = match (&basis, &key) {
        (Some(basis), Some(key)) => Some(kits.inner.journals.since(key, basis)),
        _ => None,
    };
    let others: Vec<journal::Entry> = match &since {
        Some(journal::Since::Covered(entries)) => entries.iter().filter(|entry| entry.author != agent).cloned().collect(),
        _ => Vec::new(),
    };
    let resolved_input;
    let input = if action == Action::Batch
        && let Some(key) = &key
    {
        resolved_input = guard::remap_batch(input, &kits.inner.journals.references(key));
        &resolved_input
    } else {
        input
    };
    let mut told = match (others.is_empty(), &path) {
        (false, Some(path)) => Some(told(kits, kit, path, draft, followed, &others, input).await),
        _ => None,
    };
    if writes && let (Some(key), Some(path)) = (&key, &path) {
        let grant = kits.inner.history.grant(kit.id, key, basis.as_deref().unwrap_or_default());
        let check = async {
            let refused =
                guarded(kits, kit, action, input, path, key, draft, followed, since.as_ref(), &others, options.guard, journal::Own::Agent(agent))
                    .await?;
            if refused.is_some() {
                return Ok(refused);
            }
            changed_on_this_connection(kits, kit, action, input, path, key, draft, followed, since.as_ref(), options.guard, agent).await
        };
        let refusal = match history::TOKEN.scope(grant.token.clone(), Box::pin(check)).await {
            Ok(None) if action == Action::Run && options.system.is_none() => undo_refusal(kits, key, input, agent, in_editor),
            Ok(other) => other,
            Err(error) => return Some(Err(error)),
        };
        if let Some((message, conflicts)) = refusal {
            // A target whose id another program renumbered (`unknown` with an id): the revision
            // handed back is the agent's own basis, so a retry is refused again until a read gives
            // the agent the ids as they are now. Any later revision would make the stale id current.
            let revision = match &basis {
                Some(basis) if conflicts.iter().any(guard::Conflict::is_renumbered) => basis.clone(),
                _ => kits.inner.journals.revision(key),
            };
            let form = receipts::IdForm::of(kits.described(kit.id).as_ref());
            let conflicts: Vec<Value> = conflicts
                .iter()
                .map(|shown| {
                    let mut json = shown.to_json();
                    form.conflict(&mut json, shown.ty.as_deref());
                    json
                })
                .collect();
            let mut output = json!({ "conflicts": conflicts, "revision": revision });
            if let Some(told) = &told {
                output["others"] = told.clone();
            }
            let mut refused = KitToolError::new(ErrorCode::Conflict, message);
            refused.retryable = true;
            return Some(Err(refused.with_output(output)));
        }
    }
    // A check's answer keeps to its size with what the call adds to it.
    let mut room = None;
    if action == Action::Check && !environment {
        told = told.map(found::others);
        notice = notice.map(found::outside);
        let of_others = told.as_ref().map_or(0, |told| others_summary(told).chars().count() + time::to_string(told).chars().count());
        let of_outside = notice.as_ref().map_or(0, |found| found.summary.chars().count() + time::to_string(&found.detail).chars().count());
        room = Some(found::ANSWER_CHARS.saturating_sub(of_others + of_outside));
    }
    let call = std::sync::Arc::new(CallContext {
        agent: agent.to_owned(),
        system: options.system,
        recorded: std::sync::Mutex::new(None),
        version: std::sync::Mutex::new(None),
        version_before,
        saved: std::sync::Mutex::default(),
        checked: Checked { file: watched.as_ref().map(|_| looked.clone()), editor: basis.is_some(), overtaken: overtaken.clone() },
        turns: std::sync::Mutex::new(key.as_ref().filter(|_| options.system.is_none()).map(|key| kits.inner.journals.turns(key))),
    });
    let answer = CALL
        .scope(std::sync::Arc::clone(&call), async {
            match action {
                Action::Inspect => inspect(kits, kit, input, draft).await,
                Action::Commands => commands(kits, kit, input).await,
                Action::Run if draft => Box::pin(run_on_draft(kits, kit, input)).await,
                Action::Run => Box::pin(run_steps(kits, kit, input)).await,
                Action::DraftReady | Action::DraftReopen => draft_state(kits, kit, input, action).await,
                Action::Query => Box::pin(model::query(kits, kit, input, draft)).await,
                Action::Batch => Box::pin(model::batch(kits, kit, input, draft)).await,
                Action::Check => check(kits, kit, input, draft, room).await,
                Action::Export => export::export(kits, kit, input, draft).await,
                Action::Create => create(kits, kit, input).await,
            }
        })
        .await;
    let closed = answer.as_ref().is_ok_and(|out| out.output["closed"] == true);
    if !closed && let Some((path, file)) = &watched {
        let summary =
            answer.as_ref().ok().and_then(|out| out.output.get("summary").or_else(|| out.output["document"].get("summary"))).and_then(Value::as_str);
        // The file as this call leaves it to its agent: as the call saved it, else as it looked at it. A
        // change someone else made since is for the next call to find.
        let saved = call.saved.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(file);
        let of_left = saved.is_some();
        let left = saved.or(looked);
        let as_left = kits.file_version(path).await == left;
        outside::remember(file, left, summary.filter(|_| of_left || as_left));
        if as_left {
            outside::served(file, served(kits, path).await);
        }
        outside::called(file, options.system.is_some());
    }
    if let (Some(document), Some(key)) = (followed, &key) {
        outside::called(std::path::Path::new(key), options.system.is_some());
        kits.inner.journals.undo_in(key, format!("editor/{}", document.session));
    }
    if !closed
        && let (Some((path, _)), Some(key)) = (&watched, &key)
        && let Some(session) = kits.session_of(path).await
    {
        kits.inner.journals.undo_in(key, session);
    }
    let recorded = call.recorded.lock().ok().and_then(|mut recorded| recorded.take());
    let version_after = call.version.lock().ok().and_then(|mut version| version.take());
    Some(match answer {
        Ok(mut out) => {
            if let Some(key) = &key {
                if !closed
                    && !in_editor
                    && let Some(path) = &path
                    && let Some(view) = kits.held(Caller::Agent, path).await
                {
                    inputs::observe(kits, key, &view).await;
                }
                let revision = if writes {
                    journal_write(kits, kit, key, action, input, &out.output, recorded, agent, options.system.is_none())
                } else {
                    Some(kits.inner.journals.revision(key))
                };
                if !closed
                    && writes
                    && !in_editor
                    && let Some(path) = &path
                    && let Some(view) = kits.held(Caller::Agent, path).await
                {
                    history::capture(kits, key, &view).await;
                    derived::capture(kits, key, &view).await;
                }
                if !closed
                    && writes
                    && !in_editor
                    && let Some(path) = &path
                {
                    settle_state(kits, kit, key, path, draft).await;
                }
                // The agent's write is in the journal: the editor's KDM state is followed from after it.
                if !closed
                    && writes
                    && let Some(document) = followed
                {
                    let after = match version_after {
                        Some(version) => Some(version),
                        None => editor_version(kits, document).await,
                    };
                    kits.inner.journals.set_seen(key, after);
                    if let Some(objects) = derived::editor_snapshot(kits, document).await {
                        kits.inner.history.remember_snapshot(key, &kits.inner.journals.revision(key), objects);
                    }
                    if document.can("premises") {
                        // The editor state the run left is the agent's doing, not the person's.
                        if let Some(state) = guard::Reader::Editor(document)
                            .context(kits, "state", Map::new())
                            .await
                            .ok()
                            .flatten()
                            .and_then(|answer| answer.get("state").cloned())
                        {
                            kits.inner.journals.settle_state(key, state);
                        }
                        derived::capture_from(kits, key, guard::Reader::Editor(document)).await;
                        inputs::observe_from(kits, key, guard::Reader::Editor(document)).await;
                        history::capture_from(kits, key, guard::Reader::Editor(document)).await;
                    }
                }
                if let Some(revision) = revision.filter(|_| action != Action::Check) {
                    out.output["revision"] = json!(revision);
                }
                say_whose_undo(kits, key, agent, options.system.is_some(), &mut out.output);
            } else if basis.is_some() && in_editor {
                let unchecked = format!(
                    "the file is open in its {} editor, whose edits this server does not journal yet: what others changed is not known and the write was not checked against it",
                    short(kit)
                );
                if writes {
                    out.summary = format!("`basis` was not checked ({unchecked}).\n{}", out.summary);
                }
                out.output["guardUnavailable"] = json!(unchecked);
            }
            if let Some(told) = told {
                out.summary.push_str(&others_summary(&told));
                out.output["others"] = told;
            }
            if action == Action::Inspect {
                out.output["interface"] = json!(interface(kit));
            }
            if let Some(found) = notice {
                out.summary = format!("{}\n{}", found.summary, out.summary);
                out.output["changedOutside"] = found.detail;
            }
            if action == Action::Run
                && compact_design_run(kit, input)
                && !matches!(&input["changes"], Value::String(word) if word != "none")
                && let Some(document) = out.output.get_mut("document").and_then(Value::as_object_mut)
            {
                document.remove("details");
            }
            Ok(out)
        }
        Err(mut failure) => {
            if let (Some(key), Some(output)) = (&key, &mut failure.output) {
                say_whose_undo(kits, key, agent, options.system.is_some(), output);
            }
            // Steps that stay in the document after a failed run (a save whose follow-up read
            // failed, steps that could not be rolled back) are the agent's writes all the same:
            // the journal records them, their changes not known.
            if writes
                && let Some(key) = &key
                && let Some(output) = &failure.output
                && (output["completed"].as_array().is_some_and(|completed| !completed.is_empty()) || output["saved"] == true)
            {
                journal_write(kits, kit, key, action, input, output, Some(receipts::Recorded::Unknown), agent, options.system.is_none());
                if !closed
                    && !in_editor
                    && let Some(path) = &path
                {
                    settle_state(kits, kit, key, path, draft).await;
                }
            }
            if let Some(told) = told {
                let mut output = match failure.output.take() {
                    Some(Value::Object(fields)) => Value::Object(fields),
                    Some(other) => json!({ "output": other }),
                    None => json!({}),
                };
                output["others"] = told;
                failure.output = Some(output);
            }
            Err(failure)
        }
    })
}

/// Notes the editor state the agent's write left in the headless kit as its own doing. A run puts the
/// state back, but the caret in a paragraph the run deleted cannot be where it was: the next call
/// would take the difference for the person's change, and refuse what reads the caret.
async fn settle_state(kits: &KitManager, kit: &'static KitDefinition, key: &str, path: &str, draft: bool) {
    let document =
        if draft { drafts::document(kits, kit, path, false).await.ok() } else { kits.held_id(Caller::Agent, path).await.map(|(_, id)| id) };
    let Some(document) = document else { return };
    let state = match context::save(kits, kit.id, &document).await {
        Ok(context::Saved::State(state)) => state,
        _ => Value::Null,
    };
    kits.inner.journals.settle_state(key, state);
}

/// What others changed since the call's `basis` (`others`): their entries merged, a shift of
/// many objects stated once with the lists the document holds now, capped, integer tool ids as
/// numbers ([`guard::merged`]).
async fn told(
    kits: &KitManager,
    kit: &'static KitDefinition,
    path: &str,
    draft: bool,
    editor: Option<&LiveDocument>,
    others: &[journal::Entry],
    input: &Value,
) -> Value {
    let first = guard::Told::new(kit.agent.parts, input);
    let others: Vec<&journal::Entry> = others.iter().collect();
    let view = match (editor, draft) {
        (None, false) => kits.open(Caller::Agent, path).await.ok(),
        _ => None,
    };
    let source = match (editor, &view) {
        (Some(document), _) => Some(receipts::Source::Editor(document)),
        (None, Some(view)) => Some(receipts::Source::Kit { kit_id: view.kit_id, document_id: &view.document_id }),
        _ => None,
    };
    let described = match source {
        Some(source) => source.described(kits).await,
        None => kits.described(kit.id),
    };
    // `changes: "all"` tells every value of what others created too.
    let full = input.get("changes").and_then(Value::as_str) == Some("all");
    guard::merged(kits, source, described.as_ref(), &others, &first, full).await
}

/// The document of `path` the kit holds, as it is: what this server served at the end of a call,
/// so the next one can tell whether the kit still holds that state.
async fn served(kits: &KitManager, path: &str) -> Option<outside::Served> {
    let (kit_id, document_id) = kits.held_id(Caller::Agent, path).await?;
    served_as(kits, kit_id, &document_id).await
}

/// [`served`] of a document the caller holds.
async fn served_as(kits: &KitManager, kit_id: &str, document_id: &str) -> Option<outside::Served> {
    Some(outside::Served { document: document_id.to_owned(), state: reads::State::of(kits, kit_id, document_id).await? })
}

/// Whether the document `view`, whose file was just read again, still holds the changes since the state
/// last served, and with them the undo history: a kit that read the file anew has no such state.
async fn history_goes_on(kits: &KitManager, view: &DocumentView, last: Option<&outside::Served>) -> bool {
    let Some(last) = last.filter(|last| last.document == view.document_id) else { return false };
    let since = Map::from_iter([("since".into(), json!(last.state.version))]);
    kits.model(Caller::Agent, view.kit_id, &view.document_id, "model.changes", since).await.is_ok_and(|found| found["changes"].is_object())
}

/// Whether the file `file` (the agent's `path`), whose version is `now`, is no longer as it was when the
/// agent's last call on it ended. A kit gives a file that changed with its time and size kept a version
/// that names its content; the kit's process after that one knows of no change and gives it the version
/// its time and size say. It is the same file when it still holds that content.
async fn moved(kits: &KitManager, path: &str, file: &std::path::Path, now: Option<&str>) -> bool {
    if !outside::moved(file, now) {
        return false;
    }
    let (Some(stamp), Some(left)) = (now, outside::version(file)) else { return true };
    if !left.starts_with(stamp.trim_end_matches('"')) {
        return true;
    }
    let holds = kits.file_sha256(path).await.map(|sha256| kition_kit_host::content::version_of_content(stamp, &sha256));
    if holds.as_ref() != Some(&left) {
        return true;
    }
    outside::remember(file, Some(stamp.to_owned()), None);
    false
}

/// The object model's version of a kit session's document (`model.version`), if it has one.
async fn model_version(kits: &KitManager, kit_id: &str, document_id: &str) -> Option<String> {
    let answer = kits.model(Caller::Agent, kit_id, document_id, "model.version", Map::new()).await.ok()?;
    answer["version"].as_str().map(str::to_owned)
}

/// The file `file` (the agent's `path`) changed since the agent's last call on it ended: the kit
/// reads it again, once, and what changed goes into the document's journal (`key`), by `outside`.
///
/// What changed is the difference between the document as this server last served it and as the
/// kit reads the file now. The kit still holds the first until it reads the file again, so it is
/// read from the document the kit holds, before anything asks the kit to open the file (a kit may
/// read a clean document again when it is opened and its file changed, as kition-headless does,
/// and the two reads would then be of the new file). It is that state only when the kit holds the
/// same document, not read again since, at the same object-model version as at the end of the
/// server's last call; otherwise the model checkpoint of the journal's latest revision stands for it
/// ([`history::Cache::snapshot`]), and with none what changed is unknown.
/// The two reads are compared by pairing their objects, not by object id (`kition_kdm::reread`):
/// a kit that builds its KDM state from its file gives new object ids on every read.
///
/// A document with unsaved edits keeps them (saving it is then a conflict) and what changed is
/// unknown. A read that finds nothing changed (a file saved again as it was) is no change: no
/// entry, nothing reported or refused. A kit that could not be reached to read the file ([`reached`])
/// is the call's failure.
async fn outside_change(
    kits: &KitManager,
    path: &str,
    file: &std::path::Path,
    key: Option<&str>,
    version: Option<String>,
) -> Result<(), KitToolError> {
    let held = kits.held(Caller::Agent, path).await;
    let last = outside::last_served(file);
    // A local editor transaction can advance the KDM state while the saved file stays put.
    // Preserve its undo history and use that KDM state's change stream before considering a reread.
    if !outside::moved(file, version.as_deref())
        && let (Some(view), Some(last), Some(key)) = (&held, &last, key)
        && last.document == view.document_id
        && reads::State::of(kits, view.kit_id, &view.document_id).await.is_some_and(|now| now.continues(&last.state))
        && let Ok(found) = kits
            .model(Caller::Agent, view.kit_id, &view.document_id, "model.changes", Map::from_iter([("since".into(), json!(last.state.version))]))
            .await
        && let Some(mut changes) = found.get("changes").filter(|changes| changes.is_object()).cloned()
    {
        derived::privatize(&mut changes, kits.described(view.kit_id).as_ref());
        carried::mark(kits, view.kit_id, &view.document_id, &mut changes).await;
        if !guard::is_nothing(&changes) {
            kits.inner.journals.append(key, journal::PERSON, Some(changes));
        }
        outside::served(file, served(kits, path).await);
        return Ok(());
    }
    let (view, before) = match held {
        Some(view) if view.dirty => (Some(view), None),
        Some(view) => {
            let current = served_as(kits, view.kit_id, &view.document_id).await;
            let snapshot = key.and_then(|key| kits.inner.history.snapshot(&kits.inner.journals, key));
            let before = if current.is_some() && current == last {
                if let Some(key) = key {
                    history::capture(kits, key, &view).await;
                }
                let read = guard::objects(kits, &view).await;
                // The kit may read the file again on its own while these reads run (it handles
                // `file.didChangeOnDisk` on the host's connection, these come on the agent's):
                // what they read is the state last served only if the document did not move.
                if served_as(kits, view.kit_id, &view.document_id).await == current {
                    read
                } else {
                    if let Some(key) = key {
                        kits.inner.history.restore_snapshot(&kits.inner.journals, key, snapshot.clone());
                    }
                    snapshot
                }
            } else {
                snapshot
            };
            match kits.reload(view.kit_id, &view.document_id).await {
                Ok(read) => {
                    if let Some(key) = key
                        && !history_goes_on(kits, &read, last.as_ref()).await
                    {
                        kits.inner.journals.undo_lost(key);
                    }
                    (Some(read), before)
                }
                Err(_) => (Some(view), None),
            }
        }
        None => {
            let before = key.and_then(|key| kits.inner.history.snapshot(&kits.inner.journals, key));
            (reached(kits.open(Caller::Agent, path).await)?, before)
        }
    };
    let Some(view) = view else { return Ok(()) };
    let found = outside::changed(file, version.as_deref(), path, &view.summary).unwrap_or_else(|| outside::Outside {
        summary: format!("`{path}` was reloaded outside your calls. Inspect it again before editing."),
        detail: json!({"path":path,"now":view.summary,"reloaded":true}),
    });
    let after = match &before {
        Some(_) => guard::objects(kits, &view).await,
        None => None,
    };
    let changes = match before.zip(after) {
        Some((mut before, mut after)) => {
            // The change set tells the derived values (`~<name>` fields) when both reads carry them.
            let told = derived::alike(&mut before, &mut after);
            // The root's object id in each read: entries before this one name the parts' list by
            // the first (`guard::conflicts`).
            let roots: Vec<String> = [&before, &after].iter().filter_map(|objects| guard::root_of(kits, &view, objects)).collect();
            let objects: Vec<Value> = after.keys().cloned().map(Value::String).collect();
            let mut changes = guard::compared(kits, &view, before, after).await;
            if let Some(pairs) = changes.as_object_mut().and_then(|changes| changes.remove("$references"))
                && let Some(key) = key
            {
                kits.inner.journals.remember_references(key, &pairs);
            }
            // What the changes carry.
            carried::mark(kits, view.kit_id, &view.document_id, &mut changes).await;
            if guard::is_nothing(&changes) {
                let unproven = guard::unproven_identities(kits, &view, &objects).await;
                if !unproven.is_empty() {
                    changes["$identity"] = json!(unproven);
                }
            }
            if !guard::is_nothing(&changes) {
                changes["roots"] = json!(roots);
                if told {
                    changes["derived"] = json!(true);
                }
            }
            Some(changes)
        }
        None => None,
    };
    // What the kit holds now is what this call starts from, whether it then runs or is refused.
    outside::remember(file, version, Some(&view.summary));
    outside::served(file, served(kits, path).await);
    if let Some(key) = key {
        // Whose each step of the agents' undo history is stays noted: a kit that reconciles its session
        // with the file keeps that history (`KitDocument::reconcile_reread`). The steps of one that ended
        // it lie below every later one: they let nobody take back another agent's.
        if changes.as_ref().is_some_and(guard::is_nothing) {
            return Ok(());
        }
        kits.inner.journals.append(key, journal::OUTSIDE, changes);
    }
    outside::note(file, &found);
    Ok(())
}

/// What a tool call carries down to the code that answers it: the agent, the change set a
/// write recorded for the document's journal, and the open editor's KDM state version after it
/// (C3b).
pub(crate) struct CallContext {
    pub(crate) agent: String,
    /// A host's system write ([`CallOptions::system`]).
    pub(crate) system: Option<SystemOrigin>,
    pub(crate) recorded: std::sync::Mutex<Option<receipts::Recorded>>,
    pub(crate) version: std::sync::Mutex<Option<String>>,
    /// The open editor's KDM state version the journal was brought up to before the call (C3b).
    pub(crate) version_before: Option<String>,
    /// The files the headless kit saved for the call, each with the version it then had.
    saved: std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, String>>,
    /// What a write was checked against.
    checked: Checked,
    /// Whose the steps of the agents' undo history are, as the call's own steps on the headless kit
    /// leave it ([`takes_own`]); none for a host's system write, which has no undo.
    turns: std::sync::Mutex<Option<journal::Turns>>,
}

/// What the running call's write was checked against, so it runs on that and on nothing newer.
struct Checked {
    /// The version of the file the headless kit edits, when the call started ([`KitManager::file_version`]).
    file: Option<Option<String>>,
    /// Whether the write named a `basis`, which the editor's changes were checked against.
    editor: bool,
    overtaken: Overtaken,
}

/// Whether someone else changed the document after the call looked at it and before it ran anything.
#[derive(Clone, Default)]
struct Overtaken(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Overtaken {
    fn is_set(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The call's refusal, once it was checked often enough ([`CHECKS`]).
    fn refusal(&self, path: &str) -> KitToolError {
        self.refused(format!(
            "`{path}` is being changed by someone else, again each time this call was checked against it. Nothing was run. Call again when it has settled."
        ))
    }

    fn refused(&self, why: String) -> KitToolError {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut refused = KitToolError::new(ErrorCode::Failed, why);
        refused.retryable = true;
        refused
    }
}

tokio::task_local! {
    pub(crate) static CALL: std::sync::Arc<CallContext>;
}

/// Records what the running call's write changed ([`receipts::add`]).
pub(crate) fn record(recorded: receipts::Recorded) {
    let _ = CALL.try_with(|call| {
        if let Ok(mut slot) = call.recorded.lock() {
            *slot = Some(recorded);
        }
    });
}

/// Records that the headless kit saved `file` for the running call, which has `version` since.
pub(crate) fn saved(file: std::path::PathBuf, version: String) {
    let _ = CALL.try_with(|call| call.saved.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(file, version));
}

/// Records the open editor's KDM state version after the running call's write (C3b), as the change
/// set's answer gave it.
pub(crate) fn saw_version(version: String) {
    let _ = CALL.try_with(|call| {
        if let Ok(mut slot) = call.version.lock() {
            *slot = Some(version);
        }
    });
}

/// Before the running call's step `command` runs on the headless kit: refused when it is an undo or a
/// redo that would take back another agent's step, now that what the steps before it changed is known
/// ([`undo_refusal`] looks before the call, when it is not).
fn takes_own(command: &str, params: &Map<String, Value>) -> Result<(), KitToolError> {
    let Some(redo) = history_move(command, Some(params)) else { return Ok(()) };
    let taken = CALL.try_with(|call| {
        let mut turns = call.turns.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        turns.as_mut().map_or(Ok(()), |turns| turns.take(&call.agent, redo, history_steps(Some(params))))
    });
    match taken {
        Ok(Err(other)) => Err(KitToolError::new(ErrorCode::Conflict, not_own(&other, redo))),
        _ => Ok(()),
    }
}

/// After the running call's step `command` ran on the headless kit: an edit is this agent's step.
fn stepped(command: &str, params: &Map<String, Value>, changed: bool) {
    if !changed || history_move(command, Some(params)).is_some() {
        return;
    }
    let _ = CALL.try_with(|call| {
        if let Some(turns) = call.turns.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
            turns.edited(&call.agent, 1);
        }
    });
}

/// Whether the running call may take its next step: one that was cancelled ends there, its steps taken
/// back. Only a call that goes on after its cancellation comes to this
/// ([`kition_kit_host::client::RequestControl::go_on`]); any other is stopped with its kit's process.
pub(crate) fn not_cancelled() -> Result<(), KitToolError> {
    if kition_kit_host::client::RequestControl::is_cancelled() {
        return Err(KitToolError::new(ErrorCode::Cancelled, "the call was cancelled"));
    }
    Ok(())
}

/// Refuses the running call's write ([`call_checked`] starts it again) when the file `path`, which the kit
/// has just opened for it, is not the one it was checked against: the kit then read the new file. A
/// change after this is one the save finds, since the kit holds the version it opened.
pub(crate) async fn file_as_checked(kits: &KitManager, path: &str) -> Result<(), KitToolError> {
    let checked = CALL.try_with(|call| call.checked.file.clone().map(|file| (file, call.checked.overtaken.clone()))).ok().flatten();
    let Some((checked, overtaken)) = checked else { return Ok(()) };
    if kits.file_version(path).await == checked { Ok(()) } else { Err(overtaken.refusal(path)) }
}

/// [`file_as_checked`] for a document open in its editor, asked before the write is sent: refused when
/// the editor's KDM state is not at the version the `basis` was checked against, or does not say any more
/// at which it is. What the person changes while the message is on its way is still not seen.
pub(crate) async fn editor_as_checked(kits: &KitManager, document: &LiveDocument) -> Result<(), KitToolError> {
    let checked = CALL.try_with(|call| {
        let version = call.version_before.clone().filter(|_| call.checked.editor)?;
        Some((version, call.checked.overtaken.clone()))
    });
    let Some((checked, overtaken)) = checked.ok().flatten() else { return Ok(()) };
    match editor_version(kits, document).await {
        Some(now) if now == checked => Ok(()),
        Some(_) => Err(overtaken.refusal(&document.path)),
        None => Err(overtaken.refused(format!(
            "the editor `{}` is open in no longer says at which version its document is, so what the person changed since this call was checked is not known. Nothing was run. Call again.",
            document.path
        ))),
    }
}

/// The open editor's KDM state version the running call's journal was brought up to before it (C3b):
/// what its receipt compares against, read once.
pub(crate) fn version_before() -> Option<String> {
    CALL.try_with(|call| call.version_before.clone()).ok().flatten()
}

/// The open editor's KDM state version now (the bridge's `version`), if it answers one.
async fn editor_version(kits: &KitManager, document: &LiveDocument) -> Option<String> {
    kits.bridge().call(document, "version", json!({})).await.ok()?["version"].as_str().map(str::to_owned)
}

/// Brings the journal `key` of a file open in its editor up to the editor's KDM state (C3b). What
/// changed since the version it is up to was made by no call of this server (each write moves it
/// past its own change), so it is someone else's: an entry by `person` when the editor reported
/// the document's last change as the person's (`kit.changed`), else by `other`, with the change
/// set the editor answers, or unknown when it answers none. A journal that cannot follow the
/// editor (no version now, or none before though it has entries) records an unknown change, so a
/// basis from before it is refused rather than trusted. Answers the version it is up to now.
async fn follow_editor(kits: &KitManager, document: &LiveDocument, key: &str) -> Option<String> {
    let journals = &kits.inner.journals;
    let was = journals.seen(key);
    let before = kits.inner.history.snapshot(journals, key);
    let Some(now) = editor_version(kits, document).await else {
        journals.append(key, journal::OTHER, None);
        journals.set_seen(key, None);
        return None;
    };
    let author = match kits.bridge().last_change(&document.path) {
        Some((_, by)) if by == journal::PERSON => journal::PERSON,
        _ => journal::OTHER,
    };
    let after = derived::editor_snapshot(kits, document).await;
    match was {
        Some(was) if was == now => {}
        Some(was) => {
            let found = kits.bridge().call(document, "changes", json!({ "since": was })).await.ok();
            let author = if found.as_ref().is_some_and(|found| found["by"] == journal::OUTSIDE) { journal::OUTSIDE } else { author };
            let mut changes = found.and_then(|found| found.get("changes").filter(|changes| changes.is_object()).cloned());
            if author == journal::OUTSIDE
                && let (Some(before), Some(after)) = (&before, &after)
            {
                let mut compared = guard::compared_from(kits, guard::Reader::Editor(document), before.clone(), after.clone()).await;
                let described = kits.described(&document.kit);
                let roots: Vec<_> = [before, after]
                    .into_iter()
                    .filter_map(|objects| {
                        let root = described.as_ref()?["root"].as_str()?;
                        objects.iter().find(|(_, object)| object["$type"] == root).map(|(id, _)| id.clone())
                    })
                    .collect();
                compared["roots"] = json!(roots);
                if guard::is_nothing(&compared) {
                    let objects: Vec<_> = after.keys().map(|id| json!(id)).collect();
                    let answer =
                        guard::Reader::Editor(document).context(kits, "identity", Map::from_iter([("objects".into(), json!(objects))])).await;
                    let unproven = answer.ok().flatten().and_then(|answer| answer["unproven"].as_array().cloned()).unwrap_or(objects);
                    if !unproven.is_empty() {
                        compared["$identity"] = json!(unproven);
                    }
                }
                changes = Some(compared);
            }
            if changes.as_mut().is_some_and(|changes| {
                receipts::projected_changes(kits.described(&document.kit).as_ref(), before.as_ref(), after.as_ref(), changes).is_err()
            }) {
                changes = None;
            }
            if let Some(changes) = &mut changes {
                derived::editor_changes(before.as_ref(), after.as_ref(), changes);
                derived::privatize(changes, kits.described(&document.kit).as_ref());
                carried::mark_from(kits, receipts::Source::Editor(document), changes).await;
                if let Some(pairs) = changes.as_object_mut().and_then(|changes| changes.remove("$references")) {
                    journals.remember_references(key, &pairs);
                }
            }
            let nothing = changes.as_ref().is_some_and(guard::is_nothing);
            if !nothing {
                journals.append(key, author, changes);
            }
        }
        None if journals.has_entries(key) => {
            journals.append(key, author, None);
        }
        None => {}
    }
    journals.set_seen(key, Some(now.clone()));
    if let Some(after) = after {
        kits.inner.history.remember_snapshot(key, &journals.revision(key), after);
    }
    Some(now)
}

/// The revision of the editor journal `key` that a `basis` the headless kit gave for `path` stands
/// for, when the file's editor opened since (C3b keeps the editor's revisions apart from the
/// headless kit's): the editor journal's first revision, when that is all it has (no change seen
/// in the editor yet), the basis is the headless journal's latest revision, the headless kit holds
/// no unsaved edit of the file, the file is as the headless kit last left it, and the editor holds
/// no unsaved edit. Else `None`, and the basis is unknown to the editor journal as before.
async fn editor_took_over(kits: &KitManager, document: &LiveDocument, key: &str, path: &str, basis: &str) -> Option<String> {
    let journals = &kits.inner.journals;
    if document.dirty || journals.has_entries(key) || matches!(journals.since(key, basis), journal::Since::Covered(_)) {
        return None;
    }
    let file = kits.resolve(path).ok()?;
    let headless = file.display().to_string();
    if journals.revision(&headless) != basis || !outside::known(&file) || moved(kits, path, &file, kits.file_version(path).await.as_deref()).await {
        return None;
    }
    if kits.held(Caller::Agent, path).await.is_some_and(|view| view.dirty) {
        return None;
    }
    journals.revision_at(key, 0)
}

/// The agent the running call is made for, if a tool call is running.
/// Whether a write is refused once after its file changed outside the caller's calls: not with
/// `--guard off`.
fn refuses_outside(options: CallOptions) -> bool {
    options.guard != Guard::Off && options.system.is_none()
}

/// What a host's system write (`origin: "system"`) cannot be: a draft (drafts are an agent's), a
/// `<prefix>_batch` (an object-model batch takes no system origin), or an undo or redo step
/// (a system write is in no undo history, so it undoes nobody's).
fn refuse_system(action: Action, input: &Value, draft: bool) -> Result<(), KitToolError> {
    if draft {
        return Err(KitToolError::invalid(
            "a system write (`origin: \"system\"`) edits the file itself: drafts are an agent's. Call with `draft: false`.",
        ));
    }
    if action == Action::Batch {
        return Err(KitToolError::new(
            ErrorCode::Unsupported,
            "a system write (`origin: \"system\"`) runs commands: use `<prefix>_run`; `<prefix>_batch` takes no system origin",
        ));
    }
    let undoes = input["steps"].as_array().into_iter().flatten().any(|step| matches!(step["command"].as_str(), Some("edit.undo" | "edit.redo")));
    if action == Action::Run && undoes {
        return Err(KitToolError::invalid("a system write (`origin: \"system\"`) is in no undo history, so it cannot undo or redo: nothing was run"));
    }
    Ok(())
}

/// `canUndo` and `canRedo` of an answer, as the caller's own `edit.undo` and `edit.redo` would find
/// them: true when the agents' last step is this agent's. The kit answers its editor's, the
/// person's, which says nothing of an agent's steps; an undo of another agent's step is refused
/// ([`undo_refusal`]), and a host's system call has none.
fn say_whose_undo(kits: &KitManager, key: &str, agent: &str, system: bool, output: &mut Value) {
    let may = |redo: bool| !system && kits.inner.journals.may_undo(key, agent, redo);
    let (undo, redo) = (may(false), may(true));
    let say = |document: &mut Value| {
        for (member, may) in [("canUndo", undo), ("canRedo", redo)] {
            if let Some(told) = document.get_mut(member).filter(|told| told.is_boolean()) {
                *told = Value::Bool(may);
            }
        }
    };
    say(output);
    if let Some(document) = output.get_mut("document") {
        say(document);
    }
}

/// The running call's system origin, when it is a host's system write.
pub(crate) fn current_system() -> Option<SystemOrigin> {
    CALL.try_with(|call| call.system).ok().flatten()
}

pub(crate) fn current_agent() -> Option<String> {
    CALL.try_with(|call| call.agent.clone()).ok()
}

/// One line on the protocol and the kit an inspect answers (`khp/1 kit.slide@1.4.0`): the
/// interface the tools' ids and commands are of, as `serverInfo` reports its version.
fn interface(kit: &KitDefinition) -> String {
    format!("khp/{} {}@{}", kition_kit_process_protocol::PROTOCOL_VERSION, kit.id, kit.version)
}

/// ` Others changed 3 objects since your basis (by outside).`, and the renumbering line.
fn others_summary(told: &Value) -> String {
    let count = |list: &str| told[list].as_array().map_or(0, Vec::len) as u64 + told["truncated"][list].as_u64().unwrap_or(0);
    let total: u64 = ["created", "changed", "moved", "deleted"].iter().map(|list| count(list)).sum();
    let by: Vec<&str> = told["by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let renumbered = told["renumbered"].as_str().map(|line| format!(" Beware: {line}.")).unwrap_or_default();
    format!(" Others changed {total} object(s) since your basis (by {}): see `others`.{renumbered}", by.join(", "))
}

/// Adds a successful write to the document's journal by `agent`, with the agents' undo
/// history; answers the revision the result carries (none for a kit without an object model).
/// `steps_undo`: whether the write is a step in the agents' undo history (a host's system write is not).
#[allow(clippy::too_many_arguments)]
fn journal_write(
    kits: &KitManager,
    kit: &KitDefinition,
    key: &str,
    action: Action,
    input: &Value,
    output: &Value,
    recorded: Option<receipts::Recorded>,
    agent: &str,
    steps_undo: bool,
) -> Option<String> {
    let journals = &kits.inner.journals;
    // Of each completed step: whether it is an undo (`true`) or a redo, whether it changed anything,
    // and how many steps of the history it took.
    let steps: Vec<(Option<bool>, bool, usize)> = if action == Action::Run {
        output["completed"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, step)| {
                let undo = match step["command"].as_str() {
                    Some("edit.undo") => Some(true),
                    Some("edit.redo") => Some(false),
                    _ => None,
                };
                let taken = if undo.is_some() { history_steps(input["steps"][index]["params"].as_object()) } else { 1 };
                (undo, step["changed"] != false, taken)
            })
            .collect()
    } else {
        vec![(None, true, batch_steps(kits, kit, input))]
    };
    let changed_any = steps.iter().any(|(_, changed, _)| *changed);
    // What a run changed in all can be nothing while its steps moved the history: an edit and its undo.
    let moved = recorded.is_some() && steps.iter().any(|(undo, ..)| undo.is_some());
    let (changes, revision) = match recorded {
        Some(receipts::Recorded::Changes(changes)) => {
            let empty = ["created", "changed", "moved", "deleted"].iter().all(|list| changes[*list].as_array().is_none_or(Vec::is_empty));
            (if empty { None } else { Some(Some(changes)) }, true)
        }
        Some(receipts::Recorded::Unknown) => (changed_any.then_some(None), true),
        Some(receipts::Recorded::NoModel) => (changed_any.then_some(None), false),
        None => (None, true),
    };
    let changed = changes.is_some();
    if let Some(changes) = changes {
        journals.append(key, agent, changes);
    }
    if steps_undo && (changed || moved) {
        for (undo, changed, taken) in steps {
            if undo.is_some() || changed {
                journals.note_step(key, agent, undo, taken);
            }
        }
    }
    revision.then(|| journals.revision(key))
}

/// A refusal: what to tell the agent, and the conflicts.
type Refusal = (String, Vec<guard::Conflict>);

/// The guard on a write that passes `basis`: `Ok(None)` when it may run.
///
/// A check whose requests failed permits nothing: where it refuses nothing and there is a change it
/// was to look at, the failure is the call's.
#[allow(clippy::too_many_arguments)]
async fn guarded(
    kits: &KitManager,
    kit: &'static KitDefinition,
    action: Action,
    input: &Value,
    path: &str,
    key: &str,
    draft: bool,
    editor: Option<&LiveDocument>,
    since: Option<&journal::Since>,
    others: &[journal::Entry],
    mode: Guard,
    own: journal::Own<'_>,
) -> Result<Option<Refusal>, KitToolError> {
    let check = guarded_once(kits, kit, action, input, path, key, draft, editor, since, others, mode, own);
    let (found, failed) = guard::answered(check).await;
    let found = found?;
    let refuses = match own {
        journal::Own::ThisCall => found.as_ref().is_some_and(|(_, conflicts)| conflicts.iter().any(guard::Conflict::is_proven)),
        journal::Own::Agent(_) => found.is_some(),
    };
    match failed {
        Some(mut failed) if !refuses && !others.is_empty() && mode != Guard::Off => {
            failed.retryable |= failed.code != ErrorCode::MemoryLimit;
            Err(failed.context("What this write acts on could not be checked against the changes since your `basis`, so nothing was run: "))
        }
        _ => Ok(found),
    }
}

/// [`guarded`], whatever its requests came to.
#[allow(clippy::too_many_arguments)]
async fn guarded_once(
    kits: &KitManager,
    kit: &'static KitDefinition,
    action: Action,
    input: &Value,
    path: &str,
    key: &str,
    draft: bool,
    editor: Option<&LiveDocument>,
    since: Option<&journal::Since>,
    others: &[journal::Entry],
    mode: Guard,
    own: journal::Own<'_>,
) -> Result<Option<Refusal>, KitToolError> {
    // A `set` of an agent name (`frame`, KitObjectModel OM10) holds the stored members it writes.
    let stored_ops = names::AgentNames::of(kits.described(kit.id).as_ref())
        .ops_in(input.get("ops").and_then(Value::as_array).map_or(&[][..], Vec::as_slice))
        .map_err(KitToolError::invalid)?
        .0;
    let batch_ops = stored_ops.as_slice();
    if action == Action::Batch
        && batch_ops.iter().any(|op| op["op"] != "command")
        && (editor.is_none() || kit.agent.object_model || kits.described(kit.id).is_some())
    {
        let owned;
        let reader = match editor {
            Some(document) => guard::Reader::Editor(document),
            None => {
                owned = if draft {
                    kits.document(Caller::Agent, kit.id, &drafts::document(kits, kit, path, false).await?).await?
                } else {
                    kits.open(Caller::Agent, path).await?
                };
                guard::Reader::Kit(&owned)
            }
        };
        match guard::batch_contract(kits, reader, batch_ops).await {
            Ok(_) => {}
            Err(guard::ContractError::Invalid(error)) => return Err(error),
            Err(guard::ContractError::Missing) => {
                return Ok(Some((
                    "the kit declares no premise contract for this raw batch operation; nothing was run".into(),
                    vec![guard::Conflict::unknown()],
                )));
            }
        }
    }
    let Some(since) = since else { return Ok(None) };
    let ops = batch_ops;
    let needs_acts = action == Action::Run || action == Action::Batch;
    // A step or operation whose parameters the command's schema refuses is never a conflict: a
    // parameter it does not take, or a top-level value of the wrong type, is refused here
    // (`invalid-params`), as the kit would; a value that breaks what the schema states inside a
    // parameter (a malformed id, a member's type, `Ok(false)`) gets no conflict either: the guard
    // stands aside, and the kit's premise plan or the run says why; a run that fails is rolled
    // back whole.
    let refuse_unknown = |acts: &std::collections::HashMap<String, context::Acts>| -> Result<bool, KitToolError> {
        let steps = input.get("steps").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let named = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let calls: Vec<(String, Option<&Value>)> = match action {
            Action::Run => steps.iter().map(|step| (named(step, "command"), step.get("params"))).collect(),
            _ => ops
                .iter()
                .filter(|op| op.get("op").and_then(Value::as_str) == Some("command"))
                .map(|op| (named(op, "id"), op.get("params")))
                .collect(),
        };
        // A step's `"$name"` stands for an id only the run makes: its type is the kit's to check.
        let named = action == Action::Run && context::names_steps(steps);
        let mut valid = true;
        // A run's refusals are all made, and the earliest step's answered (C7).
        let mut refused = Vec::new();
        for (index, (command, params)) in calls.iter().enumerate() {
            if let Some(declared) = acts.get(command) {
                let unnamed = params.filter(|_| named).and_then(|params| params.as_object()).map(|params| {
                    Value::Object(
                        params
                            .iter()
                            .map(|(key, value)| (key.clone(), if context::reference(value).is_some() { Value::Null } else { value.clone() }))
                            .collect(),
                    )
                });
                let withheld: Vec<&str> = editor_only_params(kit, command).into_iter().map(|(param, _)| param).collect();
                match declared.refuse_unknown(command, unnamed.as_ref().or(*params), &withheld, written_form(kit, command)) {
                    Err(error) if action == Action::Run => refused.push(error.at(Some(index)).context(&format!("step {index}: "))),
                    Err(error) => return Err(error),
                    Ok(()) => {}
                }
                if declared.schema_break(command, unnamed.as_ref().or(*params)).is_some() {
                    valid = false;
                }
            }
        }
        if action == Action::Run {
            if let Err(error) = context::plan_for(kit, steps, input.get("target"), acts, true) {
                refused.push(error);
            }
            if let Some(error) = context::earliest(refused) {
                return Err(error);
            }
        }
        Ok(valid)
    };
    let owned;
    let reader = match editor {
        Some(document) => guard::Reader::Editor(document),
        None => {
            owned = if draft {
                kits.document(Caller::Agent, kit.id, &drafts::document(kits, kit, path, false).await?).await?
            } else {
                kits.open(Caller::Agent, path).await?
            };
            guard::Reader::Kit(&owned)
        }
    };
    let acts = if needs_acts {
        let acts = match editor {
            Some(document) => live_acts(kits, document).await?,
            None => match reader {
                guard::Reader::Kit(view) => context::acts_by_id(&kits.commands(Caller::Agent, view.kit_id, Some(&view.document_id), None).await?),
                _ => unreachable!("headless guard reader"),
            },
        };
        context::with_id_forms(acts, kits.described(kit.id).as_ref())
    } else {
        Default::default()
    };
    let valid = refuse_unknown(&acts)?;
    // The plan reads the files the write will read, named as the write names them.
    let document = match &reader {
        guard::Reader::Kit(view) => view.path.as_deref().unwrap_or(path),
        _ => path,
    };
    let (mut input, mut ops) = (input.clone(), ops.to_vec());
    let mut placed = files::Placed::default();
    if let Some(steps) = input.get_mut("steps").and_then(Value::as_array_mut) {
        placed.calls(kits, &acts, document, "command", steps);
    }
    placed.calls(kits, &acts, document, "id", &mut ops);
    let (input, ops) = (&input, ops.as_slice());
    let inspect = tool_name(kit, Action::Inspect);
    if !valid && !matches!(since, journal::Since::Covered(_)) {
        return Ok(None);
    }
    let entries = match since {
        journal::Since::Unknown(why) => {
            if mode == Guard::Off {
                return Ok(None);
            }
            return Ok(Some((
                format!("{why}. Nothing was run: call {inspect} to see `{path}` as it is now, then pass its `revision` as `basis`."),
                vec![guard::Conflict::unknown()],
            )));
        }
        journal::Since::Covered(entries) => entries,
    };
    if mode == Guard::Off {
        return Ok(None);
    }
    let by: Vec<&str> = others.iter().map(|entry| entry.author.as_str()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    if others.iter().any(|entry| entry.changes.is_none()) {
        return Ok(Some((
            format!(
                "`{path}` changed since your basis (by {}) in a way this server cannot describe object by object. Nothing was run: call {inspect} to see it as it is now, then decide again and pass its `revision` as `basis`.",
                by.join(", ")
            ),
            vec![guard::Conflict::unknown()],
        )));
    }
    if mode == Guard::Epoch && !others.is_empty() {
        return Ok(Some((
            format!(
                "`{path}` changed since your basis (by {}): this server refuses any write after another's (`--guard epoch`). Nothing was run: look at `others`, then decide again and pass the `revision` this answer gives as `basis`.",
                by.join(", ")
            ),
            vec![guard::Conflict::of(None, "changed", None)],
        )));
    }
    let remapped_entries = guard::remap_entries(entries, &kits.inner.journals.references(key));
    let entries = remapped_entries.as_slice();
    let premises_of = |acts: &std::collections::HashMap<String, context::Acts>| {
        if action == Action::Run {
            let steps = input.get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
            guard::Premises::of_run(&steps, input.get("target"), acts, kit.agent.parts)
        } else {
            guard::Premises::of_batch(ops, acts)
        }
    };
    let premises = premises_of(&acts);
    let conflicts = if let Some(field) = premises.first_state_read()
        && kits.inner.journals.state(key).is_none()
    {
        vec![premises.state_conflict(field)]
    } else {
        let basis = input["basis"].as_str().and_then(|basis| kits.inner.derived.history(kits, key, basis, own));
        if action == Action::Batch {
            guard::batch_conflicts(kits, reader, (ops, &acts), entries, own, kits.inner.journals.inputs(key).as_ref(), basis.as_ref()).await
        } else {
            guard::conflicts(kits, reader, &premises, entries, own, kits.inner.journals.inputs(key).as_ref(), basis.as_ref()).await
        }
        .map_err(|error| placed.told(error))?
    };
    if conflicts.is_empty() || !valid {
        return Ok(None);
    }
    let listed = listed_conflicts(&conflicts);
    let message = if conflicts.iter().any(|conflict| conflict.reason == "unknown") {
        let explanations = conflicts
            .iter()
            .filter(|conflict| conflict.reason == "unknown")
            .map(|conflict| {
                let detail = conflict.explanation();
                conflict.id.as_ref().map_or(detail.clone(), |id| format!("`{id}`: {detail}"))
            })
            .collect::<Vec<_>>()
            .join("; ");
        let retry = if conflicts.iter().any(guard::Conflict::is_renumbered) {
            " The revision in this refusal preserves your basis; inspect to obtain a fresh revision."
        } else {
            ""
        };
        format!(
            "Cannot establish this write's premises in `{path}`: {explanations}. Nothing was run: call {inspect} to see it as it is now, then pass its `revision` as `basis`.{retry}"
        )
    } else {
        format!(
            "Others ({}) changed what this write acts on since your basis: {}. Nothing was run. Look at `others` and `conflicts` (`now` says where an object is now), decide again, and pass the `revision` this answer gives as `basis`.",
            by.join(", "),
            listed.join(", ")
        )
    };
    Ok(Some((message, conflicts)))
}

/// Each of `conflicts` in words, for a refusal.
fn listed_conflicts(conflicts: &[guard::Conflict]) -> Vec<String> {
    conflicts
        .iter()
        .map(|conflict| {
            let said = match &conflict.id {
                Some(id) if conflict.place.as_ref().is_some_and(|place| place["content"] == "deleted") => format!("held content of `{id}` deleted"),
                Some(id) => format!("`{id}` {}", conflict.reason),
                None => conflict.reason.to_owned(),
            };
            match &conflict.place {
                Some(place) if place["selector"].is_string() => format!(
                    "entry `{}` in `{}` {}",
                    place["selector"].as_str().unwrap_or_default(),
                    conflict.id.as_deref().unwrap_or("document"),
                    conflict.reason
                ),
                Some(place) => {
                    let mut named = place.clone();
                    let under = named.as_object_mut().and_then(|named| named.remove("under")).unwrap_or(Value::Null);
                    if let Some(named) = named.as_object_mut() {
                        named.remove("unknown");
                    }
                    match under {
                        Value::Null => {
                            format!("{said} (a step names what it acts on by its place {named}, and the kit cannot say what is there now)")
                        }
                        under => format!("{said} (a step names what it acts on by its place {named}, where {under} is now)"),
                    }
                }
                None => said,
            }
        })
        .collect()
}

/// The guard once more on a write [`guarded`] let run, when `basis` is older than an earlier write of
/// this same connection: a connection cannot tell which of the agents that share it (a main agent and
/// its sub-agents) wrote before, so the place that write changed is refused as another's would be, and
/// any other place is not. Every change since `basis` is read as another's ([`journal::Own::ThisCall`]).
///
/// The first check stays as it is, never replaced by this one: a kit tells what the agent added itself
/// from what others added since `basis`, and a check that calls everything another's loses that.
///
/// Only a change it can tell is refused (`changed`, `deleted`, `relocated`). An earlier write whose
/// changes the kit could not say is left out, and hides none of those it could; a premise it cannot
/// establish refuses nothing here, and ends no check of the premises after it: the agent may be alone,
/// and its own write is then no reason to stop it. A check that could not be made is an error of the
/// call, never a permission.
#[allow(clippy::too_many_arguments)]
async fn changed_on_this_connection(
    kits: &KitManager,
    kit: &'static KitDefinition,
    action: Action,
    input: &Value,
    path: &str,
    key: &str,
    draft: bool,
    editor: Option<&LiveDocument>,
    since: Option<&journal::Since>,
    mode: Guard,
    agent: &str,
) -> Result<Option<Refusal>, KitToolError> {
    let Some(journal::Since::Covered(entries)) = since else { return Ok(None) };
    let known: Vec<journal::Entry> = entries.iter().filter(|entry| entry.changes.is_some()).cloned().collect();
    if mode != Guard::Premise || !known.iter().any(|entry| entry.author == agent) {
        return Ok(None);
    }
    let since = journal::Since::Covered(known.clone());
    let found = guarded(kits, kit, action, input, path, key, draft, editor, Some(&since), &known, mode, journal::Own::ThisCall).await?;
    let conflicts: Vec<guard::Conflict> = found.into_iter().flat_map(|(_, conflicts)| conflicts).filter(guard::Conflict::is_proven).collect();
    if conflicts.is_empty() {
        return Ok(None);
    }
    let message = format!(
        "What this write acts on changed after your `basis`, by an earlier call on this same connection: {}. Nothing was run. Read it again with {} (`conflicts` says where an object is now), decide again, then write with the `revision` that answer gives as `basis`.",
        listed_conflicts(&conflicts).join(", "),
        tool_name(kit, Action::Inspect)
    );
    Ok(Some((message, conflicts)))
}

/// Whether a step is an undo (`Some(false)`) or a redo (`Some(true)`) in the agents' undo scope.
fn history_move(command: &str, params: Option<&Map<String, Value>>) -> Option<bool> {
    let scoped = params.and_then(|params| params.get("scope")).and_then(Value::as_str).is_none_or(|scope| scope == "agent");
    match command {
        "edit.undo" if scoped => Some(false),
        "edit.redo" if scoped => Some(true),
        _ => None,
    }
}

/// How many steps of the history a step `edit.undo` or `edit.redo` takes: its parameter `steps`, for
/// a kit that has one, else one.
fn history_steps(params: Option<&Map<String, Value>>) -> usize {
    let steps = params.and_then(|params| params.get("steps")).and_then(Value::as_u64);
    steps.map_or(1, |steps| usize::try_from(steps).unwrap_or(usize::MAX)).max(1)
}

/// At most how many undo steps a batch makes: each command in it is a change of its own beside its
/// runs of operations (KitObjectModel OM4), and so is an operation a kit runs as a command (a type
/// its object model shows and does not store).
fn batch_steps(kits: &KitManager, kit: &KitDefinition, input: &Value) -> usize {
    let ops = input["ops"].as_array().map(Vec::as_slice).unwrap_or_default();
    let commands = ops.iter().any(|op| op["op"] == "command");
    let shown =
        || kits.described(kit.id).is_some_and(|model| model["types"].as_object().into_iter().flatten().any(|(_, def)| def["projected"] == true));
    if ops.len() > 1 && (commands || shown()) { ops.len() } else { 1 }
}

/// Why an undo or a redo is refused.
fn not_own(other: &journal::NotOwn, redo: bool) -> String {
    let what = if redo { "a redo" } else { "an undo" };
    let whose = match other.taken {
        0 => format!("The agents' last step is `{}`'s, not yours: {what} now", other.author),
        taken => format!("The step {taken} before the agents' last is `{}`'s, not yours: {what} of so many `steps`", other.author),
    };
    format!("{whose} would take back another agent's edit. Undo your own edit with a command that changes it back.")
}

/// An agent's undo or redo in the agents' undo scope takes back the agents' last step whoever
/// made it (the scope is the agents', not one agent's): refused when that step is another
/// agent's, so an agent never takes back another's edit. This is looked at before the run, as if
/// every other step made one: a step that changed nothing makes none, so the headless kit's steps
/// are looked at again as they run ([`takes_own`]). An open editor takes the run's steps in one
/// request (`together`): there the others are looked at as if they changed nothing.
fn undo_refusal(kits: &KitManager, key: &str, input: &Value, agent: &str, together: bool) -> Option<Refusal> {
    let steps = input.get("steps").and_then(Value::as_array)?;
    let mut turns = kits.inner.journals.turns(key);
    let mut others = 0;
    for step in steps {
        let params = step["params"].as_object();
        let Some(redo) = history_move(step["command"].as_str().unwrap_or_default(), params) else {
            others += 1;
            if !together {
                turns.edited(agent, 1);
            }
            continue;
        };
        if let Err(other) = turns.take(agent, redo, history_steps(params)) {
            let mut message = not_own(&other, redo);
            if together && others > 0 {
                message.push_str(" Whether the steps before it in this call change anything is known only once they ran, so give it in a call of its own after them.");
            }
            message.push_str(" Nothing was run.");
            return Some((message, vec![guard::Conflict::of(None, "changed", None)]));
        }
    }
    None
}

/// Refuses an undo or a redo among a batch's operations: whose step it would take back is looked at
/// as a run's steps go ([`takes_own`]), which a batch, one request to the kit, does not let.
fn refuse_undo_in_batch(kit: &KitDefinition, action: Action, input: &Value) -> Result<(), KitToolError> {
    if action != Action::Batch {
        return Ok(());
    }
    let undoes = |op: &&Value| op["op"] == "command" && matches!(op["id"].as_str(), Some("edit.undo" | "edit.redo"));
    let ops = input["ops"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some((index, op)) = ops.iter().enumerate().find(|(_, op)| undoes(op)) else { return Ok(()) };
    let command = op["id"].as_str().unwrap_or_default();
    Err(KitToolError::invalid(format!(
        "op {index}: `{command}` is no operation of a batch: run it as a step of {}. Nothing was run.",
        tool_name(kit, Action::Run)
    ))
    .at(Some(index)))
}

/// The open editor of `path`, which a draft needs: drafts live in the person's editor (standard
/// 2.0 A15), so a file no editor has open has none.
pub(crate) async fn draft_editor(kits: &KitManager, kit: &KitDefinition, path: &str) -> Result<LiveDocument, KitToolError> {
    live(kits, kit, path).await.ok_or_else(|| {
        KitToolError::new(ErrorCode::NotOpen, format!(
            "`{path}` is not open in its {} editor, so it has no draft: drafts live in the person's open editor. Ask the person to open it, or edit the file live (`draft: false`).",
            short(kit)
        ))
    })
}

/// Where the agent's draft of `path` is: when the server keeps headless drafts (`kition mcp`,
/// `kition gateway`), always in the headless kit (`drafts.rs`), even when an editor has the file
/// open (decision R9: a draft in an editor's page would die with its tab, and the person's review
/// would never see it); else in the file's open editor. With `create`, a file without a headless
/// draft forks one.
pub(crate) enum DraftAt {
    Editor(LiveDocument),
    Headless(String),
}

pub(crate) async fn draft_at(kits: &KitManager, kit: &'static KitDefinition, path: &str, create: bool) -> Result<DraftAt, KitToolError> {
    if kits.headless_drafts() {
        return drafts::document(kits, kit, path, create).await.map(DraftAt::Headless);
    }
    draft_editor(kits, kit, path).await.map(DraftAt::Editor)
}

/// Whether a read in draft mode goes to a headless draft: the server keeps headless drafts, and
/// the call asks for the draft or one exists (an open editor of the file changes nothing, R9).
async fn reads_headless_draft(kits: &KitManager, _kit: &KitDefinition, path: &str, draft: bool, explicit: bool) -> bool {
    draft && kits.headless_drafts() && (explicit || drafts::exists(kits, path))
}

async fn headless_draft_preview(
    kits: &KitManager,
    kit: &KitDefinition,
    path: &str,
    id: &str,
    request: &PreviewRequest,
) -> Result<Vec<Preview>, KitToolError> {
    match kits.preview_of(kit.id, id, request).await {
        Ok(png) => Ok(vec![Preview { caption: format!("Preview of your draft of `{path}` from {}.", kit.name), png }]),
        Err(error) if asks_more(request) => Err(preview_failed(kit, path, request, error)),
        Err(error) => {
            tracing::warn!(error = %error, kit = kit.id, "draft preview failed");
            Ok(Vec::new())
        }
    }
}

/// The draft document as the tools answer it: with the file's `path`.
fn draft_json(view: &DocumentView, path: &str) -> Value {
    let mut answer = document_json(view);
    answer["path"] = Value::String(path.to_owned());
    if !view.warnings.is_empty() {
        answer["warnings"] = json!(view.warnings);
    }
    answer
}

/// Adds the draft's `{ state, version }` to the answer of a call that worked on it (KHP A12): what
/// `draft` is in every answer. Nothing for `None`, a draft whose state could not be read: what the
/// call did stands without it.
pub(crate) fn say_draft(answer: &mut Value, draft: Option<Value>) {
    if let Some(draft) = draft {
        answer["draft"] = draft;
    }
}

/// [`drafts::held_state`] for a call that did its work already, which a state that does not read
/// does not fail.
pub(crate) async fn headless_draft_state(kits: &KitManager, path: &str, id: &str) -> Option<Value> {
    drafts::held_state(kits, path, id).await.inspect_err(|error| tracing::warn!(%path, error = %error.message, "the draft's state was not read")).ok()
}

/// The state and version an open editor says of its draft (Kit UI protocol `DraftInfo`): `None`
/// from one that names no version.
fn editor_draft(info: &Value) -> Option<Value> {
    (info["state"].is_string() && info["version"].is_string()).then(|| json!({ "state": info["state"], "version": info["version"] }))
}

/// Takes what the editor's `document` says of its draft out of it: the answer says it once.
fn take_editor_draft(answer: &mut Value) -> Option<Value> {
    editor_draft(&answer.get_mut("document")?.as_object_mut()?.remove("draft")?)
}

/// [`editor_draft`] of the draft in `document`'s open editor, read with its `inspect`.
pub(crate) async fn live_draft_state(kits: &KitManager, document: &LiveDocument) -> Option<Value> {
    take_editor_draft(&mut kits.bridge().call(document, "inspect", json!({ "draft": true })).await.ok()?)
}

async fn draft_preview(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    request: &PreviewRequest,
) -> Result<Vec<Preview>, KitToolError> {
    editor_draws(kit, &document.path, request)?;
    Ok(match kits.bridge().preview_draft(document, request.max_size).await {
        Ok(png) => vec![Preview { caption: format!("Preview of your draft of `{}` from {}.", document.path, kit.name), png }],
        Err(error) => {
            tracing::warn!(error = %error, kit = kit.id, "draft preview failed");
            Vec::new()
        }
    })
}

/// Refuses a step that runs the kit's export command ([`KitExport`]): it answers the whole file
/// as base64, which `_run` would hand the agent (megabytes for a movie). `_export` writes it.
fn refuse_export_command(kit: &KitDefinition, steps: &[Value]) -> Result<(), KitToolError> {
    let Some(export) = kit.agent.export.as_ref() else {
        return Ok(());
    };
    if let Some(index) = steps.iter().position(|step| step["command"] == export.command) {
        return Err(KitToolError::invalid(format!(
            "step {index}: `{}` answers the file's bytes; use {} (path, to) to write a new {} file",
            export.command,
            tool_name(kit, Action::Export),
            export::listed(export)
        ))
        .at(Some(index)));
    }
    Ok(())
}

/// The refusals a run's steps get before anything is read (C7): an export step's path or command,
/// a step's `params` that are not an object, and the steps' names; of these, the earliest step's.
fn refuse_early(kits: &KitManager, kit: &KitDefinition, steps: &[Value]) -> Result<(), KitToolError> {
    let refused: Vec<KitToolError> = [
        refuse_export_path(kits, kit, steps),
        refuse_export_command(kit, steps),
        context::refuse_params(steps),
        context::step_names(steps).map(|_| ()),
    ]
    .into_iter()
    .filter_map(Result::err)
    .collect();
    match context::earliest(refused) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// A run step of the kit's export command whose `path` the workspace refuses (KHP A29): the path
/// is `not-allowed` before the command is refused for the run, so a path out of the workspace
/// is answered as such whichever command names it.
fn refuse_export_path(kits: &KitManager, kit: &KitDefinition, steps: &[Value]) -> Result<(), KitToolError> {
    let Some(export) = kit.agent.export.as_ref() else { return Ok(()) };
    for (index, step) in steps.iter().enumerate().filter(|(_, step)| step["command"] == export.command) {
        if let Some(path) = step["params"]["path"].as_str()
            && let Err(KitError::NotAllowed(why)) = kits.resolve(path)
        {
            return Err(KitToolError::new(
                ErrorCode::NotAllowed,
                format!(
                    "step {index} (`{}`): `path` is `{path}`: {why}. Nothing was run; write files with {} and a `to` inside the workspace.",
                    export.command,
                    tool_name(kit, Action::Export)
                ),
            )
            .at(Some(index)));
        }
    }
    Ok(())
}

/// The agent's steps with every `edit.undo` and `edit.redo` in the agent's undo scope
/// (`{"scope":"agent"}`, engine contract 2 E14a, KitModel 1.1 M12a), so an agent's undo or
/// revert takes back only its own steps and never the person's. An agent does not give `scope`
/// (`edit.undo#scope` and `edit.redo#scope` are closed to agents by default, refused before the
/// run); one reaches here only in a kit that opens it (`false`), and then it stays. Omitted
/// `params` are `{}`; `params` that are not an object (`null` included: the step's `params` is an
/// object, S3) are left as given, refused as for any other command.
fn in_agent_scope(steps: &[Value]) -> Vec<Value> {
    steps
        .iter()
        .map(|step| {
            let command = step.get("command").and_then(Value::as_str).unwrap_or_default();
            if command != "edit.undo" && command != "edit.redo" {
                return step.clone();
            }
            let mut step = step.clone();
            if let Some(object) = step.as_object_mut() {
                let params = object.entry("params").or_insert_with(|| Value::Object(Map::new()));
                if let Some(params) = params.as_object_mut() {
                    params.entry("scope").or_insert_with(|| Value::String("agent".to_owned()));
                }
            }
            step
        })
        .collect()
}

fn compact_design_run(kit: &KitDefinition, input: &Value) -> bool {
    input["steps"].as_array().is_some_and(|steps| {
        steps.iter().any(|step| {
            matches!(
                (kit.id, step["command"].as_str()),
                ("kit.motion", Some("video.montage" | "video.storyboard" | "layer.setText" | "text.edit" | "text.insert" | "text.delete"))
                    | ("kit.photo", Some("file.placeEmbedded" | "image.reframe" | "image.applyLook" | "text.posterLayout"))
            )
        })
    })
}

fn run_receipt(kit: &KitDefinition, input: &Value) -> Result<receipts::Wanted, KitToolError> {
    let mut wanted = receipts::wanted(input)?;
    if input["changes"].is_null() && compact_design_run(kit, input) {
        wanted.changes = None;
    }
    Ok(wanted)
}

// Any Motion composition, including one edited with an ordinary text command, can show source footage.
fn editor_run_preview(kit: &KitDefinition, input: &Value) -> bool {
    input["preview"].as_bool().unwrap_or(kit.id != "kit.motion" && !compact_design_run(kit, input))
}

async fn run_on_draft(kits: &KitManager, kit: &'static KitDefinition, input: &Value) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let steps = input
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty())
        .ok_or_else(|| KitToolError::invalid("`steps` must be a non-empty array"))?;
    refuse_early(kits, kit, steps)?;
    let steps = &in_agent_scope(steps);
    let target = context::run_part(input, kit.agent.parts)?;
    let wanted = run_receipt(kit, input)?;
    if input.get("view").is_some_and(|view| !view.is_null()) {
        return Err(KitToolError::new(
            ErrorCode::Unsupported,
            format!(
                "`view` cannot be drawn for a draft run: its preview is the whole draft. Nothing was run; leave `view` out, or call {} with `draft`, `target` and `preview` after the run.",
                tool_name(kit, Action::Inspect)
            ),
        ));
    }
    let document = match draft_at(kits, kit, &path, true).await? {
        DraftAt::Editor(document) => document,
        DraftAt::Headless(id) => {
            let mut out = run_on_headless_draft(kits, kit, &path, &id, steps, target.as_ref(), wanted).await?;
            if editor_run_preview(kit, input) && out.output["closed"] != true {
                out.previews = headless_draft_preview(kits, kit, &path, &id, &PreviewRequest::within(PREVIEW_SIZE)).await?;
            }
            return Ok(out);
        }
    };
    let steps = &editor_steps(kits, kit, &document, input, steps, &path).await?;
    refuse_names_in_editor(kit, &document, steps, target.as_ref(), &path)?;
    let (steps, placed) = &files_in_editor(kits, &document, steps).await?;
    let mut answer = run_in_editor(kits, kit, &document, steps, false, true).await.map_err(|error| placed.told(error))?;
    if answer["closed"] == true || answer["completed"].as_array().is_some_and(|done| done.last().is_some_and(|step| step["result"]["closed"] == true))
    {
        return Ok(closed_editor_run(&path, answer));
    }
    let previews =
        if editor_run_preview(kit, input) { draft_preview(kits, kit, &document, &PreviewRequest::within(PREVIEW_SIZE)).await? } else { Vec::new() };
    lean_completed(&mut answer);
    let ran = answer["completed"].as_array().map_or(0, Vec::len);
    answer["live"] = Value::Bool(true);
    let state = take_editor_draft(&mut answer);
    say_draft(&mut answer, state);
    receipts::in_editor(&mut answer, wanted, short(kit));
    Ok(KitToolOutput {
        previews,
        ..KitToolOutput::new(
            format!(
                "Ran {ran} commands on your draft of `{path}`; the document is unchanged until the person merges the draft. Call {} when it is done.",
                tool_name(kit, Action::DraftReady)
            ),
            answer,
        )
    })
}

/// Runs `steps` on the headless draft `id` of `path` and stores the draft, with the context of a
/// headless run: each step's part (`at.part`, else `target`) and `on`, and the kit's editor state
/// put back afterwards.
async fn run_on_headless_draft(
    kits: &KitManager,
    kit: &'static KitDefinition,
    path: &str,
    id: &str,
    steps: &[Value],
    target: Option<&Value>,
    wanted: receipts::Wanted,
) -> KitToolResult {
    let mut view = kits.document(Caller::Agent, kit.id, id).await?;
    let saved = context::save(kits, kit.id, id).await?;
    let acts = if context::any_on(steps) || context::any_path(steps) {
        context::with_id_forms(context::acts_by_id(&kits.commands(Caller::Agent, kit.id, Some(id), None).await?), kits.described(kit.id).as_ref())
    } else {
        Default::default()
    };
    let mut planned = context::plan_for(kit, steps, target, &acts, saved.hooks())?;
    refuse_files(kits, &acts, &planned)?;
    let mut placed = files::Placed::default();
    placed.planned(kits, &acts, view.path.as_deref().unwrap_or(path), &mut planned);
    let receipt = receipts::before(kits, kit.name, receipts::Source::Kit { kit_id: kit.id, document_id: id }, wanted).await;
    let mut done = Vec::new();
    let mut failure = None;
    let mut bound = context::Bound::default();
    for (index, step) in planned.iter().enumerate() {
        let step = &match not_cancelled().and_then(|()| bound.resolve(index, step)) {
            Ok(step) => step,
            Err(error) => {
                failure = Some(error);
                break;
            }
        };
        let ready = match takes_own(&step.command, &step.params) {
            Ok(()) => prepare(kits, &view, step, path).await,
            Err(refused) => Err(refused),
        };
        if let Err(error) = ready {
            failure = Some(error.at(Some(index)).context(&format!("step {index} (`{}`): ", step.command)));
            break;
        }
        let since = named_version(kits, kit.id, id, step).await;
        let executed = match kits.execute_checked(Caller::Agent, Origin::Agent, None, kit.id, id, &step.command, step.params.clone()).await {
            Ok(executed) => Ok(executed),
            Err(ExecuteFailure::NotExecuted(error)) => Err(error),
            // The step ran, and the draft could not be read after it: it is one of the steps done,
            // and the draft is put back with the others.
            Err(ExecuteFailure::Unread { changed, result, error }) => {
                done.push(named_entry(step_entry(&step.command, changed, result), step, &bound));
                let error =
                    KitToolError::from(error).context(&format!("step {index} (`{}`) ran, but the draft could not be read after it: ", step.command));
                failure = Some(error.at(Some(index)));
                break;
            }
        };
        match executed {
            Ok(executed) => {
                stepped(&step.command, &step.params, executed.changed);
                let created = named_created(kits, kit.id, id, step, executed.result.as_ref(), since.as_deref()).await;
                bound.bind(index, step, executed.result.as_ref(), created);
                done.push(named_entry(step_entry(&step.command, executed.changed, executed.result), step, &bound));
                let Some(document) = executed.document else {
                    let mut closed = closed_run(path, done, planned.len());
                    // The draft is what was stored last; only the document of it closed.
                    say_draft(&mut closed.output, drafts::stored_state(kits, path).ok());
                    return Ok(closed);
                };
                view = document;
            }
            Err(error) => {
                failure = Some(placed.told(step_failed(index, &step.command, step_error(error))));
                break;
            }
        }
    }
    // Nothing of a cancelled run is stored.
    if let Some(mut failure) = failure.or_else(|| not_cancelled().err()) {
        // A failed run is atomic (KHP A53): the draft goes back to what was stored before the call.
        if done.is_empty() {
            failure.message.push_str(&context::restore_noted(kits, kit.id, id, &saved).await.unwrap_or_default());
            let mut output = json!({ "completed": [], "document": draft_json(&view, path) });
            say_draft(&mut output, headless_draft_state(kits, path, id).await);
            return Err(failure.with_output(output));
        }
        return Err(match drafts::reload(kits, kit, path, id).await {
            Ok(reloaded) => {
                let restored = kits.document(Caller::Agent, kit.id, &reloaded).await.unwrap_or(view);
                failure.message.push_str(&format!(
                    " The {} step(s) before it were rolled back: your draft of `{path}` is as it was before the call.",
                    done.len()
                ));
                failure.message.push_str(&context::restore_noted(kits, kit.id, &reloaded, &saved).await.unwrap_or_default());
                let mut output = json!({ "completed": [], "rolledBack": done, "document": draft_json(&restored, path) });
                say_draft(&mut output, headless_draft_state(kits, path, &reloaded).await);
                failure.with_output(output)
            }
            Err(error) => {
                let mut failure = not_undone(failure);
                failure.message.push_str(&format!(
                    " The {} step(s) before it could not be rolled back ({}): they stay in your draft of `{path}`.",
                    done.len(),
                    error.message
                ));
                failure.message.push_str(&context::restore_noted(kits, kit.id, id, &saved).await.unwrap_or_default());
                view.warnings.extend(drafts::persist(kits, kit, path, id).await?);
                let mut output = json!({ "completed": done, "document": draft_json(&view, path) });
                say_draft(&mut output, headless_draft_state(kits, path, id).await);
                failure.with_output(output)
            }
        });
    }
    let unrestored = context::restore_noted(kits, kit.id, id, &saved).await.unwrap_or_default();
    if !done.is_empty() {
        view.warnings.extend(drafts::persist(kits, kit, path, id).await?);
    }
    let mut answer = json!({ "completed": done, "saved": false, "document": draft_json(&view, path) });
    say_draft(&mut answer, headless_draft_state(kits, path, id).await);
    receipts::add(kits, kit.name, receipts::Source::Kit { kit_id: kit.id, document_id: id }, receipt, wanted, &mut answer).await;
    Ok(KitToolOutput::new(
        format!(
            "Ran {} commands on your draft of `{path}`; the file is unchanged until the person merges the draft. Call {} when it is done.{unrestored}{}",
            done.len(),
            tool_name(kit, Action::DraftReady),
            receipts::summary(&answer)
        ),
        answer,
    ))
}

async fn draft_state(kits: &KitManager, kit: &'static KitDefinition, input: &Value, action: Action) -> KitToolResult {
    let path = kit_path(input, kit)?;
    if kits.headless_drafts() {
        let state = if action == Action::DraftReady { DraftState::Ready } else { DraftState::Open };
        let mut answer = drafts::set_state(kits, &path, state)?;
        answer["path"] = Value::String(path.clone());
        let summary = if state == DraftState::Ready {
            format!("Your draft of `{path}` is ready for review; the person will merge or discard it.")
        } else {
            format!("Your draft of `{path}` is back with you to keep editing.")
        };
        return Ok(KitToolOutput::new(summary, answer));
    }
    let document = draft_editor(kits, kit, &path).await?;
    let answer = kits.bridge().call(&document, action.suffix(), json!({})).await.map_err(|error| {
        let failure = KitToolError::from(error);
        // A draft that does not exist cannot be made ready: edit with `draft: true` first.
        let failure = if failure.message.contains("no draft") { KitToolError { code: ErrorCode::DraftRequired, ..failure } } else { failure };
        failure.context(&format!("in the open {} editor: ", short(kit)))
    })?;
    let summary = if action == Action::DraftReady {
        format!("Your draft of `{path}` is ready for review; the person will merge or discard it.")
    } else {
        format!("Your draft of `{path}` is back with you to keep editing.")
    };
    let mut answer = json!({ "path": path, "state": answer["state"], "version": answer["version"] });
    if answer["version"].is_null() {
        // An editor built before its drafts had a version.
        answer.as_object_mut().unwrap().remove("version");
    }
    Ok(KitToolOutput::new(summary, answer))
}

async fn inspect(kits: &KitManager, kit: &'static KitDefinition, input: &Value, draft: bool) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let input = &settled(kits, kit, &path, input).await;
    let wants_preview = input.get("preview").and_then(Value::as_bool) == Some(true); // A55: previews on request
    // An explicit `draft: true` needs the editor; the run's default falls back to the file.
    let explicit = input.get("draft").and_then(Value::as_bool) == Some(true);
    if reads_headless_draft(kits, kit, &path, draft, explicit).await {
        // The draft answers as the file does (target, content, the part's objects), on the draft.
        let id = drafts::document(kits, kit, &path, false).await?;
        let state = drafts::held_state(kits, &path, &id).await?;
        let view = kits.document(Caller::Agent, kit.id, &id).await?;
        let mut answer = inspect_view(kits, kit, input, &path, view, true).await?;
        answer.output["draft"] = state;
        return Ok(answer);
    }
    let open = live(kits, kit, &path).await;
    let mut inspection = json!({});
    if let Some(target) = input.get("target") {
        inspection["target"] = target.clone();
        // The editor sets the part as the kit's `context.set` takes it: one part member, never the
        // target's other members (`objectId`, a timeline's `time`), which a kit that declares no
        // part nouns refuses there.
        let part = match kit.agent.parts {
            // Which cells or paragraphs to read, of the part the document is on.
            Some(_) if target.as_object().is_some_and(|target| target.keys().all(|key| CONTENT_MEMBERS.contains(&key.as_str()))) => None,
            Some(_) => Some(inspected_part(kit, target).unwrap_or_else(|| target.clone())),
            None => declared_part(target, &PART_MEMBERS),
        };
        if let Some(part) = part {
            inspection["context"] = json!({"part":part});
        }
        if let Some(part) = target_part(kit, input) {
            inspection["part"] = json!(part);
        }
    }
    // An editor of a kit that names its parts by id and keeps no current part (it lists no
    // `context`) is not sent to the `target` of a picture: the render command takes it as it is.
    let unkept = crate::definitions::part_id_type(kit.agent.parts).filter(|_| open.as_ref().is_some_and(|document| !document.can("context")));
    if unkept.is_some()
        && draws_target(kit, input)
        && let Some(inspection) = inspection.as_object_mut()
    {
        inspection.remove("context");
    }
    if draft && !kits.headless_drafts() && (open.is_some() || explicit) {
        let document = draft_editor(kits, kit, &path).await?;
        inspection["draft"] = json!(true);
        if let Ok(mut answer) = kits.bridge().call(&document, "inspect", inspection.clone()).await {
            let previews = if wants_preview { draft_preview(kits, kit, &document, &screenshot_request(input, false)?).await? } else { Vec::new() };
            let summary = answer["document"]["summary"].as_str().unwrap_or_default().to_owned();
            answer["live"] = Value::Bool(true);
            if let Some(content) = live_content(kits, &document, &inspection, &answer, input).await {
                with_content(&mut answer, content);
            }
            lift_diagnostics(&mut answer);
            let state = take_editor_draft(&mut answer);
            say_draft(&mut answer, state);
            return Ok(KitToolOutput { previews, ..KitToolOutput::new(format!("Opened your draft of `{path}`: {summary}"), answer) });
        }
        if explicit {
            return Err(KitToolError::new(ErrorCode::DraftRequired, format!("`{path}` has no draft yet: edit it with `draft: true` first.")));
        }
        // No draft yet: the live document is what a draft would start from.
    }
    if let Some(document) = open {
        inspection.as_object_mut().unwrap().remove("draft");
        let mut answer = match (kits.bridge().call(&document, "inspect", inspection.clone()).await, unkept) {
            // There it has no part to read, and says so in words for its own caller.
            (Err(refused), Some(ty)) if inspection.get("context").is_some() && is_unsupported(&refused) => return Err(no_part_to_read(kit, ty)),
            (answer, _) => answer?,
        };
        let content = live_content(kits, &document, &inspection, &answer, input).await;
        let shown = &drawn_as_read(input, content.as_ref());
        if let Some(content) = content {
            with_content(&mut answer, content);
        }
        lift_diagnostics(&mut answer);
        let rendered = if wants_preview { live_rendered_preview(kits, kit, &document, shown, target_part(kit, input)).await? } else { None };
        let previews = match rendered {
            Some((previews, shows)) => {
                answer["preview"] = shows;
                previews
            }
            None if wants_preview => live_preview(kits, kit, &document, &screenshot_request(input, false)?).await?,
            None => Vec::new(),
        };
        let summary = answer["document"]["summary"].as_str().unwrap_or_default().to_owned();
        answer["live"] = Value::Bool(true);
        return Ok(KitToolOutput { previews, ..KitToolOutput::new(format!("Opened `{path}` in its open {} editor: {summary}", short(kit)), answer) });
    }
    let view = kits.open(Caller::Agent, &path).await?;
    inspect_view(kits, kit, input, &path, view, false).await
}

/// Whether an editor refused a request as one its kit cannot do.
fn is_unsupported(refused: &BridgeFailure) -> bool {
    refused.data.as_ref().is_some_and(|data| data["reason"] == "unsupported")
}

/// The stored values the schema does not allow (A21a), which an open editor answers with the
/// document, where a headless inspect answers them: beside it.
fn lift_diagnostics(answer: &mut Value) {
    if let Some(found) = answer.get_mut("document").and_then(Value::as_object_mut).and_then(|document| document.remove("diagnostics")) {
        answer["diagnostics"] = found;
    }
}

/// `<prefix>_inspect` on a document the headless kit holds: the file, or the agent's headless
/// draft of it (`draft`). Both go to the `target` part, render, and answer content the same way,
/// and the kit's editor state (its current part, its selection) is put back afterwards.
async fn inspect_view(
    kits: &KitManager,
    kit: &'static KitDefinition,
    input: &Value,
    path: &str,
    mut view: DocumentView,
    draft: bool,
) -> KitToolResult {
    // A part one of the kit's declared nouns names (`agent.parts`), by its id: set for the inspect
    // through `context.set`, as a run's `target` is.
    let declared = input.get("target").and_then(|target| inspected_part(kit, target));
    // A diagnostic may name its object alone: that is a place in the document too.
    let names_a_place = declared.is_some() || ["objectId", "path"].iter().any(|member| input["target"].get(member).is_some());
    let goes = target_part(kit, input).is_some() || target_part_id(kit, input).is_some() || names_a_place;
    let saved = if goes { context::save(kits, view.kit_id, &view.document_id).await? } else { context::Saved::Unsupported };
    let (kit_id, document_id) = (view.kit_id, view.document_id.clone());
    // A kit that names its parts by id but keeps no current part names the part in each command.
    if let Some(ty) = crate::definitions::part_id_type(kit.agent.parts)
        && names_a_place
        && !saved.hooks()
    {
        // Its render command draws the `target` as it is, a part or a diagnostic's; what is read
        // beside the picture is the document's overview.
        if !draws_target(kit, input) {
            let _ = context::restore(kits, kit_id, &document_id, &saved).await;
            return Err(no_part_to_read(kit, ty));
        }
    }
    let mut gone_to = None;
    if let Some(part) = declared
        && saved.hooks()
    {
        gone_to = part["id"].as_str().map(str::to_owned);
        let mut members = Map::new();
        members.insert("part".into(), part);
        if let Err(error) = kits.context(Caller::Agent, kit_id, &document_id, "context.set", members).await {
            let _ = context::restore(kits, kit_id, &document_id, &saved).await;
            return Err(KitToolError::from(error).context("the kit could not go to the `target` part: "));
        }
        view = kits.document(Caller::Agent, kit_id, &document_id).await?;
    }
    let answer = inspect_part(kits, kit, input, path, view, draft, gone_to.as_deref()).await;
    let unrestored = context::restore_noted(kits, kit_id, &document_id, &saved).await;
    answer.map(|mut answer| {
        answer.summary.push_str(&unrestored.unwrap_or_default());
        answer
    })
}

/// The refusal of an inspect that names a part of a kit that keeps no current one, whose type is
/// `ty`: how a command names it, and that a picture takes the target.
fn no_part_to_read(kit: &KitDefinition, ty: &str) -> KitToolError {
    let picture = if kit.agent.render.is_some() {
        format!(" For a picture of the {ty}, inspect with this `target` and `preview: true`.")
    } else {
        String::new()
    };
    KitToolError::new(ErrorCode::Unsupported, format!("{}{picture}", context::no_current_part(ty)))
}

/// An inspect's `input` for the picture beside the `content` it answers: cells named without their
/// sheet are drawn of the sheet they were read of, which the content names by its `id`.
fn drawn_as_read(input: &Value, content: Option<&Value>) -> Value {
    let mut input = input.clone();
    if let Some(target) = input.get_mut("target").and_then(Value::as_object_mut)
        && target.keys().all(|member| matches!(member.as_str(), "range" | "cell"))
        && target.values().any(Value::is_string)
        && let Some(id) = content.map(|content| &content["id"]).filter(|id| id.is_string())
    {
        target.insert("id".into(), id.clone());
    }
    input
}

/// Whether an inspect's `target` is drawn by the kit's own render command: a call for a preview.
fn draws_target(kit: &KitDefinition, input: &Value) -> bool {
    kit.agent.render.is_some() && input["preview"] == true
}

/// [`inspect_view`]'s answer; `gone_to` is the id of the part the kit was sent to for it.
async fn inspect_part(
    kits: &KitManager,
    kit: &'static KitDefinition,
    input: &Value,
    path: &str,
    mut view: DocumentView,
    draft: bool,
    gone_to: Option<&str>,
) -> KitToolResult {
    let wants_preview = input.get("preview").and_then(Value::as_bool) == Some(true); // A55: previews on request
    // A kit with a render command draws the call's view itself, and lists a numbered part's objects
    // by index: it is not sent to the part. A part by id is gone to (inside the editor-state
    // bracket of `inspect_view`) only to learn its number.
    let part = match target_part(kit, input) {
        Some(part) if kit.agent.render.is_some() => Some(part),
        _ if kit.agent.parts.is_some() => None,
        _ => match resolve_part(kits, &view, input).await? {
            Some((part, moved)) => {
                view = moved;
                Some(part)
            }
            None => None,
        },
    };
    let content = part_content(kits, &view, input).await;
    let shown = &drawn_as_read(input, content.as_ref());
    let rendered = if wants_preview { rendered_preview(kits, kit, &view, shown, part.or_else(|| target_part(kit, input))).await? } else { None };
    let (previews, shows) = match rendered {
        Some((previews, shows)) => (previews, Some(shows)),
        None if !wants_preview => (Vec::new(), None),
        None => {
            let request = screenshot_request(input, part.is_some())?;
            let previews = if draft {
                headless_draft_preview(kits, kit, path, &view.document_id, &request).await?
            } else {
                preview(kits, kit, &view, &request).await?
            };
            (previews, None)
        }
    };
    let mut answer = if draft { draft_json(&view, path) } else { document_json(&view) };
    if let Some(content) = content {
        with_content(&mut answer, content);
    }
    if let Some(part) = part
        && let Some(objects) = part_objects(kits, &view, part).await?
    {
        // The part, not the whole document's outline again.
        answer = document_summary_json(&view);
        if draft {
            answer["path"] = Value::String(path.to_owned());
        }
        let back = come_back(input, &objects);
        answer["part"] = objects;
        lean_objects(&mut answer["part"]);
        answer["edit"] = json!(format!(
            "Edit these objects by their `id` with {} and a command (find commands with {}{}); commands keep formatting. \
                 {back} \
                 Commands count slides and pages from 0: this part ({part}, counted from 1) is `index` {}. The {} these ids too.",
            tool_name(kit, Action::Run),
            tool_name(kit, Action::Commands),
            edit_example(kit).map(|command| format!(", for example `{command}`")).unwrap_or_default(),
            part - 1,
            if kit.agent.batch { "query and batch tools take" } else { "query tool takes" }
        ));
    }
    // A kit that names parts by id alone (`agent.partIds`): the inspect went to the part through
    // `context.set`; its objects are the kit's part listing there, named for coming back by that id.
    if crate::definitions::part_id_type(kit.agent.parts).is_some()
        && let Some(id) = gone_to
        && let Some(objects) = part_command(kits, &view, ["slide.inspect", "page.inspect"], Map::new(), &format!("part `{id}`: "))
            .await?
            .and_then(|executed| executed.result)
    {
        answer = document_summary_json(&view);
        if draft {
            answer["path"] = Value::String(path.to_owned());
        }
        answer["part"] = objects;
        lean_objects(&mut answer["part"]);
        answer["edit"] = json!(format!(
            "Edit these objects by their `id` with {} and a command (find commands with {}{}); commands keep formatting. \
                 To come back to this part later, pass `target: {{\"id\": \"{id}\"}}` to the run tool: it names this part even after parts are added, deleted or moved. The {} these ids too.",
            tool_name(kit, Action::Run),
            tool_name(kit, Action::Commands),
            edit_example(kit).map(|command| format!(", for example `{command}`")).unwrap_or_default(),
            if kit.agent.batch { "query and batch tools take" } else { "query tool takes" }
        ));
    }
    if let Some(shows) = shows {
        answer["preview"] = shows;
    }
    // What the file stores and its schema does not allow (A21a): an inspection shows such a value
    // as the kit read it, absent or its default.
    let stored = kits.stored_diagnostics(Caller::Agent, view.kit_id, &view.document_id).await;
    if !stored.is_empty() {
        answer["diagnostics"] = Value::Array(stored);
    }
    let opened = if draft { format!("Opened your draft of `{path}`: {}", view.summary) } else { format!("Opened `{path}`: {}", view.summary) };
    Ok(KitToolOutput { previews, ..KitToolOutput::new(opened, answer) })
}

/// The command an edit hint names as its example: the one the kit declares
/// (`agent.describe.example`), unless it is a person's (`agent.editorOnly`); none otherwise, so a
/// hint never names a command the kit withholds from an agent.
fn edit_example(kit: &KitDefinition) -> Option<&'static str> {
    Some(kit.agent.command).filter(|command| !command.is_empty() && editor_only(kit, command).is_none())
}

/// `<prefix>_check` (standard 2.0 A22): the diagnostics of the agent's draft, of the open editor's
/// document, or of the file through the headless kit, as `<prefix>_inspect` chooses among them.
/// Cut for an agent to an answer of `room` characters ([`found`]); without a `room` it is all there, what
/// an environment that scores a file compares.
async fn check(kits: &KitManager, kit: &'static KitDefinition, input: &Value, draft: bool, room: Option<usize>) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let code = text_field(input, "code");
    let place = match input.get("cursor") {
        None | Some(Value::Null) => found::Place::default(),
        Some(Value::String(cursor)) if cursor.is_empty() => found::Place::default(),
        Some(Value::String(cursor)) => found::Place::of(cursor)
            .ok_or_else(|| KitToolError::invalid(format!("`cursor` `{}` is not a `next` this tool gave", found::short(cursor, 80))))?,
        Some(_) => return Err(KitToolError::invalid("`cursor` must be the string `next` gave")),
    };
    let explicit = input.get("draft").and_then(Value::as_bool) == Some(true);
    let headless_draft = reads_headless_draft(kits, kit, &path, draft, explicit).await;
    let open = live(kits, kit, &path).await;
    let mut state = None;
    let (answer, what) = if headless_draft {
        let id = drafts::document(kits, kit, &path, false).await?;
        state = Some(drafts::held_state(kits, &path, &id).await?);
        let answer = kits.check(Caller::Agent, kit.id, &id).await?.ok_or_else(|| {
            KitToolError::new(
                ErrorCode::Unsupported,
                format!("this version of {} cannot check documents yet; inspect the preview instead", short(kit)),
            )
        })?;
        (answer, format!("your draft of `{path}`"))
    } else if draft && !kits.headless_drafts() && (open.is_some() || explicit) {
        let document = draft_editor(kits, kit, &path).await?;
        let answer = kits
            .bridge()
            .call(&document, "check", json!({ "draft": true }))
            .await
            .map_err(|error| KitToolError::from(error).context(&format!("on the draft in the open {} editor: ", short(kit))))?;
        state = live_draft_state(kits, &document).await;
        (answer, format!("your draft of `{path}`"))
    } else if let Some(document) = open {
        let answer = kits
            .bridge()
            .call(&document, "check", json!({}))
            .await
            .map_err(|error| KitToolError::from(error).context(&format!("in the open {} editor: ", short(kit))))?;
        (answer, format!("`{path}`"))
    } else {
        let view = kits.open(Caller::Agent, &path).await?;
        let answer = kits.check(Caller::Agent, view.kit_id, &view.document_id).await?.ok_or_else(|| {
            KitToolError::new(
                ErrorCode::Unsupported,
                format!("this version of {} cannot check documents yet; inspect the preview instead", short(kit)),
            )
        })?;
        (answer, format!("`{path}`"))
    };
    let diagnostics = answer["diagnostics"].as_array().map(Vec::as_slice).unwrap_or_default();
    let what = found::short(&what, 500);
    let found = found::Found::new(diagnostics);
    if !code.is_empty() {
        let commands = timed_commands(kits, kit, input).await?;
        // The text of a part says its times as every diagnostic of the answer does.
        let text = |diagnostic: &Value| {
            let mut diagnostic = diagnostic.clone();
            time::diagnostics_out(&mut diagnostic, &commands);
            time::to_string(&diagnostic)
        };
        return Ok(checked_code(&what, &found, &code, place, room.unwrap_or(usize::MAX), state.as_ref(), text));
    }
    let Some(room) = room else {
        let mut output = json!({ "diagnostics": diagnostics });
        say_draft(&mut output, state);
        return Ok(KitToolOutput::new(diagnostics_summary(&what, diagnostics), output));
    };
    if place.from > 0 || (place.at > 0 && place.at >= found.codes()) {
        return Err(KitToolError::invalid(format!(
            "`cursor` `{place}` names no code: the kit found {} of them. To go on with the list of one `code`, pass the `code` too",
            found.codes()
        )));
    }
    Ok(checked(&what, &found, place.at, room, state.as_ref()))
}

/// What a check found, from the `start`th code on: the first of each code and how many more there are,
/// as much as an answer of `room` characters holds as it is sent. Codes it does not name are read from
/// `next` on.
fn checked(what: &str, found: &found::Found, start: usize, room: usize, draft: Option<&Value>) -> KitToolOutput {
    let counted = diagnostics_summary(what, found.all);
    let answer = |listed: found::Listed| {
        let more: u64 = listed.left_out.values().filter_map(Value::as_u64).sum();
        let mut summary = counted.clone();
        let mut output = json!({ "diagnostics": listed.diagnostics });
        if start > 0 || listed.next.is_some() {
            let end = listed.next.unwrap_or(found.codes());
            summary.push_str(&format!(" Codes {} to {end} of {}.", start + 1, found.codes()));
        }
        if more > 0 {
            output["truncated"] = Value::Object(listed.left_out);
            summary.push_str(&format!(" {more} more are only counted (`truncated`, by code): pass a `code` to list all of it."));
        }
        if listed.shortened {
            summary.push_str(" Some are shortened (`\u{2026}`): pass the `code` of one to read it whole, with its `fix`.");
        }
        if let Some(next) = listed.next {
            output["next"] = json!(next.to_string());
            summary.push_str(&format!(" Pass `cursor: \"{next}\"` for the next codes."));
        }
        say_draft(&mut output, draft.cloned());
        KitToolOutput::new(summary, output)
    };
    found.fitting(start, answer, |answer| answer.text().chars().count() <= room)
}

/// What a check found of one `code`, whole: a page of it from `place` on, as many as an answer of `room`
/// characters holds as it is sent. One longer than that is read in parts, as the `text` of its JSON.
fn checked_code(
    what: &str,
    found: &found::Found,
    code: &str,
    place: found::Place,
    room: usize,
    draft: Option<&Value>,
    text: impl Fn(&Value) -> String,
) -> KitToolOutput {
    let all = found.of(code);
    let total = all.len();
    let rest = all.get(place.at..).unwrap_or_default();
    let name = found::short(code, 200);
    let answer = |mut summary: String, mut output: Value, next: Option<found::Place>| {
        output["total"] = json!(total);
        if let Some(next) = next {
            output["next"] = json!(next.to_string());
            summary.push_str(&format!(" Pass `cursor: \"{next}\"` for the next page."));
        }
        say_draft(&mut output, draft.cloned());
        KitToolOutput::new(summary, output)
    };
    let fits = |answer: &KitToolOutput| answer.text().chars().count() <= room;
    if rest.is_empty() {
        let none = |named: usize| {
            let summary = match total {
                0 if found.all.is_empty() => format!("Checked {what}: the kit found nothing wrong."),
                0 => format!("Checked {what}: no `{name}`; the kit found {}.", found.names(named)),
                _ => format!("Checked {what}: no `{name}` after the first {total}."),
            };
            answer(summary, json!({ "diagnostics": [] }), None)
        };
        return none(found::most(found.codes(), |named| fits(&none(named))));
    }
    let after = |at: usize| (at < total).then_some(found::Place { at, from: 0 });
    let page = |count: usize| {
        let end = place.at + count;
        let summary = format!("Checked {what}: `{name}` {} to {end} of {total}.", place.at + 1);
        answer(summary, json!({ "diagnostics": &rest[..count] }), after(end))
    };
    let whole = if place.from > 0 { 0 } else { found::most(found::first_page(rest, room), |count| fits(&page(count))) };
    if whole > 0 {
        return page(whole);
    }
    let text: Vec<char> = text(rest[0]).chars().collect();
    let from = place.from.min(text.len());
    let part = |count: usize| {
        let (nth, end) = (place.at + 1, from + count);
        let next = if end < text.len() { Some(found::Place { at: place.at, from: end }) } else { after(nth) };
        let summary = format!(
            "Checked {what}: `{name}` {nth} of {total} is longer than an answer; `part` is the text of its JSON, characters {} to {end} of {}.",
            from + 1,
            text.len()
        );
        answer(summary, json!({ "diagnostics": [], "part": text[from..end].iter().collect::<String>() }), next)
    };
    let left = text.len() - from;
    part(found::most(left, |count| fits(&part(count))).max(left.min(1)))
}

/// `Checked `a.pptx`: 1 error, 2 warnings, no notes.`
fn diagnostics_summary(what: &str, diagnostics: &[Value]) -> String {
    let count = |severity: &str| diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == severity).count();
    let plural = |n: usize, one: &str, many: &str| match n {
        0 => format!("no {many}"),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    if diagnostics.is_empty() {
        return format!("Checked {what}: the kit found nothing wrong.");
    }
    format!(
        "Checked {what}: {}, {}, {}.",
        plural(count("error"), "error", "errors"),
        plural(count("warning"), "warning", "warnings"),
        plural(count("info"), "note", "notes")
    )
}

async fn commands(kits: &KitManager, kit: &KitDefinition, input: &Value) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let query = text_field(input, "query");
    let detail = input.get("detail").and_then(Value::as_bool) == Some(true);
    let page = if query.is_empty() { Some(Page::from_input(input)?) } else { None };
    if let Some(document) = live(kits, kit, &path).await {
        // All of the editor's commands, searched here: its own search finds only a command with every
        // word of the query, and takes several ids or phrases for one.
        let answer = kits.bridge().call(&document, "commands", json!({ "query": "" })).await?;
        let listed: Vec<CommandInfo> = answer["commands"].as_array().into_iter().flatten().filter_map(editors_command).collect();
        let refused: std::collections::HashMap<&str, &Value> = answer["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|command| Some((command["id"].as_str()?, command.get("refused")?)))
            .collect();
        let found: Vec<Value> = crate::manager::found(&listed, &query)
            .into_iter()
            .map(|command| {
                let why = refused.get(command.id.as_str());
                let mut entry = found_command(command);
                why.into_iter().for_each(|why| entry["refused"] = (*why).clone());
                entry
            })
            .collect();
        let persons = person_commands(kits, kit, None, &query, &found).await;
        let hint = if page.is_none() { file_tool_hint(kit, &query) } else { None };
        // A host whose kits are its editors makes a new file by a tool of its own.
        let creates = !kits.editors() || kits.has_executable(kit.id);
        let hint = hint.filter(|hint| creates || !hint.contains(&tool_name(kit, Action::Create)));
        return Ok(answer_commands_with(kit, &query, page, found, &persons, detail, hint));
    }
    // A file that is not there yet has the kit's commands all the same: what the agent will use once
    // it made the file.
    let document = if kits.resolve(&path)?.exists() { Some(kits.open(Caller::Agent, &path).await?.document_id) } else { None };
    let found = kits.commands(Caller::Agent, kit.id, document.as_deref(), Some(&query)).await?;
    let found: Vec<Value> = found.into_iter().map(found_command).collect();
    let persons = person_commands(kits, kit, document.as_deref(), &query, &found).await;
    Ok(answer_commands(kit, &query, page, found, &persons, detail))
}

/// A command a search found, as [`answer_commands`] takes it.
fn found_command(command: CommandView) -> Value {
    let mut entry = json!({
        "id": command.id,
        "title": command.title,
        "description": command.description,
        "params": command.params,
        "enabled": command.enabled,
        "mutates": command.mutates,
        "closest": command.closest,
        "allWords": command.all_words,
        "matched": command.matched,
    });
    // What a read command answers (KHP A1), so the agent knows the result's shape before it runs.
    if let Some(output) = command.output {
        entry["output"] = output;
    }
    entry
}

/// A command as an open editor lists it (`ai/commands`: its parameters are `schema`), as a kit's
/// program lists it. One the editor does not call disabled is enabled.
fn editors_command(command: &Value) -> Option<CommandInfo> {
    let text = |name: &str| command[name].as_str().map(str::to_owned);
    Some(CommandInfo {
        id: text("id")?,
        title: text("title").unwrap_or_default(),
        description: text("description"),
        group: String::new(),
        params: command["schema"].clone(),
        output: Some(command["output"].clone()).filter(Value::is_object),
        mutates: command["mutates"] == true,
        enabled: command["enabled"] != false,
        menu: Vec::new(),
        shortcut: None,
        keywords: Vec::new(),
    })
}

/// A command the kit keeps for a person (`agent.editorOnly`), as a search finds it.
#[derive(Clone, Debug, PartialEq)]
struct PersonCommand {
    id: String,
    /// `None` when only the manifest names it here.
    title: Option<String>,
    /// It has every word of the query.
    every_word: bool,
}

/// What the search `query` finds among the commands the kit keeps for a person, best first, when
/// `found`, what an agent may run, does not answer it ([`persons_found`]). They are never listed,
/// so a search for one answered commands that have nothing to do with it, as if the kit could not
/// do the thing at all. Their titles and descriptions are the headless kit's, asked as the person;
/// where it cannot be asked, the ids the manifest names are searched.
async fn person_commands(kits: &KitManager, kit: &KitDefinition, document_id: Option<&str>, query: &str, found: &[Value]) -> Vec<PersonCommand> {
    if query.trim().is_empty() || kit.agent.editor_only.is_empty() || answers_search(kit, query, found) {
        return Vec::new();
    }
    let listed = if kits.has_executable(kit.id) {
        kits.commands(Caller::User, kit.id, document_id, Some(query)).await.unwrap_or_default()
    } else {
        Vec::new()
    };
    let listed = listed
        .into_iter()
        .map(|command| (PersonCommand { id: command.id, title: Some(command.title), every_word: command.all_words }, command.closest))
        .collect();
    persons_found(kit, query, found, listed)
}

/// Whether `found` holds a command an agent may run with every word of `query`, and `query` is not
/// the id of one it may not.
fn answers_search(kit: &KitDefinition, query: &str, found: &[Value]) -> bool {
    editor_only(kit, query.trim()).is_none()
        && found.iter().any(|command| {
            command["id"].as_str().is_some_and(|id| editor_only(kit, id).is_none()) && command["closest"] != true && command["allWords"] == true
        })
}

/// The commands of `listed` (each with whether it is only one of the closest by spelling) and of the
/// manifest that the kit keeps for a person and `query` finds: the one it names by its id; else
/// those with every word of it; else, when no command an agent may run has a word of it either,
/// those with some.
fn persons_found(kit: &KitDefinition, query: &str, found: &[Value], listed: Vec<(PersonCommand, bool)>) -> Vec<PersonCommand> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let mut kept: Vec<PersonCommand> =
        listed.into_iter().filter(|(command, closest)| !closest && editor_only(kit, &command.id).is_some()).map(|(command, _)| command).collect();
    for (id, instead) in kit.agent.editor_only {
        let names_a_command = !id.contains(['#', '*']) && instead.is_some();
        if names_a_command && !kept.iter().any(|command| command.id == *id) {
            let lower = id.to_lowercase();
            if words.iter().all(|word| lower.contains(word.as_str())) {
                kept.push(PersonCommand { id: (*id).to_owned(), title: None, every_word: true });
            }
        }
    }
    if let Some(named) = kept.iter().find(|command| command.id == query.trim()) {
        return vec![named.clone()];
    }
    if kept.iter().any(|command| command.every_word) {
        kept.retain(|command| command.every_word);
    } else if found.iter().any(|command| command["closest"] != true && command["id"].as_str().is_some_and(|id| editor_only(kit, id).is_none())) {
        kept.clear();
    }
    kept
}

/// The most commands of a person a search names.
const MAX_PERSON_COMMANDS: usize = 8;

/// What a search says of the commands it found that an agent does not run, and their rows
/// (`editorOnly`): each with what an agent uses instead.
fn tell_person_commands(kit: &KitDefinition, query: &str, persons: &[PersonCommand]) -> Option<(String, Value)> {
    let instead = |command: &PersonCommand| editor_only(kit, &command.id).unwrap_or_default();
    let first = persons.first()?;
    let shown = persons.iter().take(MAX_PERSON_COMMANDS);
    let rows: Vec<Value> = shown
        .clone()
        .map(|command| {
            let mut row = json!({ "id": command.id, "instead": instead(command) });
            if let Some(title) = &command.title {
                row["title"] = json!(title);
            }
            row
        })
        .collect();
    let told = if persons.len() == 1 {
        format!("`{}` is the editor's, not an agent's command{}.", first.id, editor_only_instead(instead(first)))
    } else {
        let names = shown.map(|command| format!("`{}`", command.id)).collect::<Vec<_>>().join(", ");
        let more = if persons.len() > MAX_PERSON_COMMANDS { ", ..." } else { "" };
        let same = persons.iter().all(|command| instead(command) == instead(first));
        let goes_on = if same { editor_only_instead(instead(first)) } else { "; `editorOnly` says what an agent uses instead of each".to_owned() };
        format!("{} commands that match `{query}` are the editor's, not an agent's ({names}{more}){goes_on}.", persons.len())
    };
    Some((told, json!(rows)))
}

/// `<prefix>_commands`' answer from the commands `found`, of the open editor or the headless kit: a
/// page of all of them, or what the search `query` matched. A search for exporting or creating files
/// names the tool that does it, and an export's `options` as that tool takes them; one that finds
/// only what the kit keeps for a person (`persons`) names it, with what an agent uses instead.
fn answer_commands(
    kit: &KitDefinition,
    query: &str,
    page: Option<Page>,
    found: Vec<Value>,
    persons: &[PersonCommand],
    detail: bool,
) -> KitToolOutput {
    let hint = if page.is_none() { file_tool_hint(kit, query) } else { None };
    answer_commands_with(kit, query, page, found, persons, detail, hint)
}

/// [`answer_commands`] with the `hint` of the tool that does what `query` asks for ([`file_tool_hint`]).
fn answer_commands_with(
    kit: &KitDefinition,
    query: &str,
    page: Option<Page>,
    found: Vec<Value>,
    persons: &[PersonCommand],
    detail: bool,
    hint: Option<String>,
) -> KitToolOutput {
    let options = hint.as_ref().and_then(|_| export_options(kit, query, &found));
    let (found, used) = with_shared_types(found, kit);
    let mut answer = match page {
        Some(page) => paged_commands(found, page, detail),
        None => listed_commands_with(query, found, detail),
    };
    if let Some(options) = options {
        answer.output["export"] = json!({ "tool": tool_name(kit, Action::Export), "options": options });
    }
    add_types(&mut answer, kit, &used);
    if let Some(hint) = hint {
        answer.summary = format!("{hint}\n{}", answer.summary);
        answer.output["hint"] = json!(hint);
    } else if let Some((told, rows)) = tell_person_commands(kit, query, persons) {
        answer.summary = format!("{told}\n{}", answer.summary);
        answer.output["editorOnly"] = rows;
    }
    answer
}

/// What `<prefix>_export` takes in `options`, for a search that asks for exporting: the parameters of
/// the export command among the commands `found`, which is never listed itself (the tool runs it),
/// without those the tool gives (`format`) or never passes on (`path`). `None` when the command was
/// not found or takes nothing more.
fn export_options(kit: &KitDefinition, query: &str, found: &[Value]) -> Option<Value> {
    let export = kit.agent.export.as_ref().filter(|export| asks_to_export(export, &words_of(query)))?;
    let command = found.iter().find(|command| command["id"] == export.command)?;
    let params = &typed_command(kit, command.clone()).0["params"];
    let mut options = params.get("properties")?.as_object()?.clone();
    options.retain(|name, _| !matches!(name.as_str(), "format" | "path"));
    (!options.is_empty()).then_some(Value::Object(options))
}

/// The commands with the shared values of their parameters typed ([`shared::typed`]), and the
/// types each command's parameters reference, by command id.
fn with_shared_types(found: Vec<Value>, kit: &KitDefinition) -> (Vec<Value>, std::collections::HashMap<String, std::collections::BTreeSet<String>>) {
    // A person's commands are never listed to an agent (`agent.editorOnly`).
    let found: Vec<Value> = found.into_iter().filter(|command| command["id"].as_str().is_none_or(|id| editor_only(kit, id).is_none())).collect();
    let mut used = std::collections::HashMap::new();
    let found = found
        .into_iter()
        .map(|command| {
            let (command, names) = typed_command(kit, command);
            if !names.is_empty() {
                used.insert(command["id"].as_str().unwrap_or_default().to_owned(), names);
            }
            command
        })
        .collect();
    (found, used)
}

/// `command` as an agent is told of it: without the parameters the kit keeps for a person, its times
/// in seconds, the shared values of its parameters typed; and the types those name.
fn typed_command(kit: &KitDefinition, mut command: Value) -> (Value, std::collections::BTreeSet<String>) {
    let text_forms = kit.agent.values.iter().find(|(name, _)| *name == "office.TextBody").map(|(_, forms)| *forms);
    let mut used = std::collections::BTreeSet::new();
    // A parameter the kit keeps for a person is not listed to an agent.
    let withheld = command["id"].as_str().map(|id| editor_only_params(kit, id)).unwrap_or_default();
    for (param, _) in &withheld {
        if let Some(properties) = command["params"].get_mut("properties").and_then(Value::as_object_mut) {
            properties.remove(*param);
        }
        if let Some(required) = command["params"].get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|name| name != *param);
        }
    }
    // A time is listed as an agent writes and reads it: a number of seconds.
    for side in ["params", "output", "outputSchema"] {
        if let Some(schema) = command.get_mut(side) {
            time::as_seconds(schema);
        }
    }
    if command["params"].is_object() {
        let (mut params, names) = shared::typed(&command["params"]);
        if !shared::takes_plain_text(text_forms) {
            shared::without_plain_text(&mut params);
        }
        // A parameter that holds only with one object says so beside its type.
        let id = command["id"].as_str().unwrap_or_default();
        for (_, param, limit) in kition_office_core::ops::PARAMETER_LIMITS.iter().filter(|(command, _, _)| *command == id) {
            if let Some(property) = params.get_mut("properties").and_then(|properties| properties.get_mut(*param)).and_then(Value::as_object_mut) {
                property.insert("x-khp-limit".into(), json!(limit));
                let description = match property.get("description").and_then(Value::as_str) {
                    Some(description) if !description.contains(limit) => format!("{description} ({limit})"),
                    Some(description) => description.to_owned(),
                    None => (*limit).to_owned(),
                };
                property.insert("description".into(), json!(description));
            }
        }
        command["params"] = params;
        used = names;
    }
    (command, used)
}

/// The shared value types the listed commands' parameters name, once for the answer (`types`):
/// each in one line of notation with its canonical example, the types it names not expanded,
/// and of a type's variants those the kit declares it takes (`agent.values`). A parameter's
/// `$ref` (`#/types/office.Fill`) points into it; a type's whole JSON Schema is
/// `<prefix>_query {describe: "<type>"}`'s answer.
fn add_types(answer: &mut KitToolOutput, kit: &KitDefinition, used: &std::collections::HashMap<String, std::collections::BTreeSet<String>>) {
    let mut names = std::collections::BTreeSet::new();
    for command in answer.output["commands"].as_array().into_iter().flatten() {
        let Some(listed) = command["id"].as_str().and_then(|id| used.get(id)) else { continue };
        match command["params"].as_str() {
            // A one-line row: the types the line names (a nested object's members are named
            // without their types there).
            Some(line) => names.extend(
                listed
                    .iter()
                    .filter(|name| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.')).any(|word| word == name.as_str()))
                    .cloned(),
            ),
            None => names.extend(listed.iter().cloned()),
        }
    }
    if names.is_empty() {
        return;
    }
    let declared = |name: &str| kit.agent.values.iter().find(|(named, _)| *named == name).map(|(_, variants)| *variants);
    // Every type a listed command or type line names is stated in the answer too: its own line,
    // added until none is only named.
    let stated = |full: bool| {
        let mut types = shared::compact(&names, &declared, full);
        loop {
            let named: std::collections::BTreeSet<String> =
                types.values().filter_map(|line| line["is"].as_str()).flat_map(shared::names_in).filter(|name| !types.contains_key(name)).collect();
            if named.is_empty() {
                break;
            }
            types.extend(shared::compact(&named, &declared, full));
            if named.iter().all(|name| types.contains_key(name)) {
                continue;
            }
            break;
        }
        types
    };
    let query = tool_name(kit, Action::Query);
    let commands = tool_name(kit, Action::Commands);
    // One command's answer (12,000 characters) is where an agent writes from: every type it
    // names is stated in a full line (every member, word and alternative). A search (6,000)
    // states in full the types its rows use most, `office.Fill` and `office.TextBody` always,
    // and names the others in `typesMore`; when even those two do not fit, its lines are short.
    let one = answer.output["commands"].as_array().is_some_and(|commands| commands.len() == 1);
    let budget = if one { COMMAND_BUDGET } else { SEARCH_BUDGET };
    // What `typesMore` says: the types named and not stated, with where each is stated in full;
    // else how to ask for a whole schema. Only what the answer itself names counts: the command
    // rows and the lines it states (a type named only by a line left out is not named here).
    let rows = shared::names_in(&answer.output.to_string());
    let more_of = |types: &Map<String, Value>| -> String {
        let named_only: std::collections::BTreeSet<String> = types
            .values()
            .filter_map(|line| line["is"].as_str())
            .flat_map(shared::names_in)
            .chain(rows.iter().cloned())
            .filter(|name| !types.contains_key(name))
            .collect();
        if named_only.is_empty() {
            format!("whole schema: {query} {{describe: \"<type>\"}}")
        } else if one {
            format!("unstated: {}; describe each: {query}", named_only.into_iter().collect::<Vec<_>>().join(", "))
        } else {
            format!(
                "named here, stated in full by the answer for one command ({commands} {{query: \"<command id>\"}}): {}; or describe each: {query}",
                named_only.into_iter().collect::<Vec<_>>().join(", ")
            )
        }
    };
    let size =
        |types: &Map<String, Value>| answer.output.to_string().len() + Value::Object(types.clone()).to_string().len() + more_of(types).len() + 32;
    let mut types = stated(true);
    // Past the budget the examples go first, the largest first; a line is never cut.
    while size(&types) > budget {
        let Some(name) = types
            .iter()
            .filter(|(_, line)| line.get("example").is_some())
            .max_by_key(|(_, line)| line["example"].to_string().len())
            .map(|(name, _)| name.clone())
        else {
            break;
        };
        if let Some(line) = types.get_mut(&name).and_then(Value::as_object_mut) {
            line.remove("example");
        }
    }
    // Then whole lines go, named in `typesMore`: the types the fewest command rows name first,
    // the largest among equals; one command keeps the types agents write most, a search
    // `office.Fill` and `office.TextBody`.
    let listed: Vec<String> = answer.output["commands"].as_array().into_iter().flatten().map(Value::to_string).collect();
    let uses = |name: &str| listed.iter().filter(|row| shared::names_in(row).contains(name)).count();
    while size(&types) > budget {
        let Some(name) = types
            .iter()
            .filter(|(name, _)| !if one { COMMAND_KEEPS.as_slice() } else { SEARCH_KEEPS.as_slice() }.contains(&name.as_str()))
            .min_by_key(|(name, line)| (uses(name), std::cmp::Reverse(line.to_string().len())))
            .map(|(name, _)| name.clone())
        else {
            break;
        };
        types.remove(&name);
    }
    if !one && size(&types) > budget {
        // Not even `office.Fill` and `office.TextBody` in full fit: short lines, the largest that
        // no command row names left out first.
        types = stated(false);
        while size(&types) > budget {
            let Some(largest) =
                types.iter().filter(|(name, _)| !names.contains(*name)).max_by_key(|(_, line)| line.to_string().len()).map(|(name, _)| name.clone())
            else {
                break;
            };
            types.remove(&largest);
        }
    }
    let more = more_of(&types);
    answer.output["types"] = Value::Object(types);
    answer.output["typesMore"] = json!(more);
}

/// The types a search of `<prefix>_commands` always states in full: those agents write most.
const SEARCH_KEEPS: [&str; 2] = ["office.Fill", "office.TextBody"];

/// The types one command's answer always states in full when it names them: those agents write
/// most, and whose hidden members were written wrong (a boolean `wrap` written as a word).
const COMMAND_KEEPS: [&str; 10] = [
    "office.TextBody",
    "office.Paragraph",
    "office.Run",
    "office.Stroke",
    "office.Fill",
    "office.Frame",
    "kdm.Color",
    "office.Chart.Described",
    "office.Chart.Described.Series",
    "office.Chart.TextMarks",
];

/// The most characters one command's answer of `<prefix>_commands` holds with its types.
const COMMAND_BUDGET: usize = 12_000;

/// The most characters a search of `<prefix>_commands` answers with the types it names.
const SEARCH_BUDGET: usize = 6_000;

/// The words of a search, in lower case.
fn words_of(query: &str) -> Vec<String> {
    query.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_owned).collect()
}

/// Whether a search of `words` asks how to write the document to a file of another format.
fn asks_to_export(export: &KitExport, words: &[String]) -> bool {
    const ASKS: [&str; 7] = ["export", "render", "encode", "output", "movie", "video", "write"];
    words.iter().any(|word| ASKS.contains(&word.as_str()) || export.formats.contains(&word.as_str()))
}

/// Points a search for exporting or creating files at `<prefix>_export` and `<prefix>_create`:
/// those are tools, not commands, and commands that name files are not available to the agent.
fn file_tool_hint(kit: &KitDefinition, query: &str) -> Option<String> {
    let words = words_of(query);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    if let Some(export) = kit.agent.export.as_ref()
        && asks_to_export(export, &words)
    {
        return Some(format!(
            "To write the document to a new {} file, use {} (path, to) instead of a command.",
            export::listed(export),
            tool_name(kit, Action::Export)
        ));
    }
    if !kit.creates.is_empty() && has(&["new", "create", "blank", "empty"]) && has(&["file", "project", "document", "deck", "presentation"]) {
        return Some(format!("To make a new file, use {} (path).", tool_name(kit, Action::Create)));
    }
    None
}

/// The `size` given to `<prefix>_create`, as the options of the new document. One that is not whole
/// numbers of `width` and `height` is refused, and so is any given for a kit whose new documents
/// have none (`agent.createSize: false`): never dropped, or passed on as a size nothing reads back.
fn create_size(kit: &KitDefinition, input: &Value) -> Result<Map<String, Value>, KitToolError> {
    let Some(size) = input.get("size").filter(|size| !size.is_null()) else { return Ok(Map::new()) };
    if !kit.agent.create_size {
        return Err(KitToolError::invalid(format!("{}'s new documents have no size of their own: leave `size` out. Nothing was created.", kit.name)));
    }
    // A whole number may be written `960.0`.
    let side = |value: &Value| {
        value.as_f64().filter(|side| side.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(side)).map(|side| json!(side as u32))
    };
    let sides = |sides: &Map<String, Value>| {
        sides.iter().map(|(key, value)| ["width", "height"].contains(&key.as_str()).then(|| Some((key.clone(), side(value)?)))?).collect()
    };
    size.as_object().and_then(sides).ok_or_else(|| {
        KitToolError::invalid(format!(
            "`size` is {size}: give the whole numbers `width` and `height`, for example {{\"width\": 1920, \"height\": 1080}}, or leave `size` out. Nothing was created."
        ))
    })
}

/// Why no document was made at `path` from `from`. A refusal of what `from` makes
/// (`template_unsupported`) is told in the call's own words (agent interface R11): the kit names the
/// file it was to write, which is another than `path` when that name was taken, and not what the call
/// may give instead.
fn refuse_from(kit: &KitDefinition, path: &str, from: &str, error: KitError) -> KitToolError {
    let unsupported = matches!(&error, KitError::Kit { reason: Some(ErrorReason::TemplateUnsupported), .. });
    let refused = KitToolError::from(error);
    if !unsupported {
        return refused;
    }
    let extension_of = |name: &str| name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    let listed = |extensions: &[String]| extensions.iter().map(|extension| format!(".{extension}")).collect::<Vec<_>>().join(", ");
    let formats = template_formats(kit);
    let wanted = extension_of(path);
    let source = extension_of(from);
    let made = formats.iter().find(|(own, _)| own.contains(&source)).map(|(_, written)| written).filter(|written| !written.contains(&wanted));
    let created: Vec<String> = made.into_iter().flatten().filter(|written| kit.creates.iter().any(|(known, _)| known == written)).cloned().collect();
    let sources: Vec<String> = formats.iter().filter(|(_, written)| written.contains(&wanted)).flat_map(|(own, _)| own.clone()).collect();
    let (path, from) = (json!(path), json!(from));
    let mut said = match made {
        None => format!("`from` is {from}: {}.", refused.message.trim_end_matches('.')),
        Some(written) if created.is_empty() => format!(
            "`path` is {path}: a new document made from {from} is a {} file, which {} does not make.",
            listed(written),
            tool_name(kit, Action::Create)
        ),
        Some(_) => {
            format!("`path` is {path}: a new document made from {from} is a {0} file. Give a `path` that ends in {0}.", listed(&created))
        }
    };
    if !sources.is_empty() && !sources.contains(&source) {
        said.push_str(&format!(" For a .{wanted} file, give `from` one of these: {}.", listed(&sources)));
    }
    said.push_str(" Nothing was created.");
    KitToolError { message: said, ..refused }
}

/// The kit's manifest formats as a new document is made from them: a format's own extensions, and
/// those of the format the document is written in (`instantiatesAs`, else the same).
fn template_formats(kit: &KitDefinition) -> Vec<(Vec<String>, Vec<String>)> {
    let manifest: Value = serde_json::from_str(kit.manifest).unwrap_or_default();
    let extensions =
        |format: &Value| format["extensions"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect();
    let formats = manifest["formats"].as_array().cloned().unwrap_or_default();
    formats
        .iter()
        .map(|format| {
            let written = format["instantiatesAs"].as_str().and_then(|id| formats.iter().find(|other| other["id"] == id)).unwrap_or(format);
            (extensions(format), extensions(written))
        })
        .collect()
}

/// `<prefix>_create`: a new file through the kit (KHP A41); the result lists it (A30).
async fn create(kits: &KitManager, kit: &'static KitDefinition, input: &Value) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if !kit.creates.iter().any(|(known, _)| *known == extension) {
        return Err(KitToolError::invalid(format!(
            "{} creates {}, not .{extension}",
            kit.name,
            kit.creates.iter().map(|(e, _)| format!(".{e}")).collect::<Vec<_>>().join(", ")
        )));
    }
    // `kind` never says more than the extension: it must be an entry that has it.
    if let Some(kind) = input.get("kind").filter(|kind| !kind.is_null())
        && !kit.creates.iter().any(|(known, id)| *known == extension && kind.as_str() == Some(id))
    {
        return Err(KitToolError::invalid(format!(
            "`kind` is {kind}: a .{extension} file of {} is {}. Leave `kind` out, or give that. Nothing was created.",
            kit.name,
            kit.creates.iter().filter(|(known, _)| *known == extension).map(|(_, id)| format!("\"{id}\"")).collect::<Vec<_>>().join(" or ")
        )));
    }
    let from = match input.get("from").filter(|from| !from.is_null()) {
        None => None,
        Some(Value::String(from)) => Some(from.as_str()),
        Some(other) => return Err(KitToolError::invalid(format!("`from` is {other}: it is the workspace-relative path of a template file"))),
    };
    if from.is_some()
        && let Some(beside) = ["size", "source"].into_iter().find(|key| input.get(*key).is_some_and(|given| !given.is_null()))
    {
        return Err(KitToolError::invalid(format!(
            "`{beside}` and `from` are not given together: a new file made from a template has the template's own size and content. Nothing was created."
        )));
    }
    let mut options = create_size(kit, input)?;
    if let Some(source) = input.get("source") {
        if kit.id != "kit.photo" {
            return Err(KitToolError::invalid("Only Photo can create from a source image"));
        }
        options.insert("source".into(), source.clone());
    }
    let view = match from {
        Some(from) => kits.create_from(Caller::Agent, kit, &path, from).await.map_err(|error| refuse_from(kit, &path, from, error))?,
        None => kits.create_at(Caller::Agent, &path, options).await?,
    };
    let written = view.path.clone().unwrap_or(path);
    let mut output = json!({ "files": [{ "path": written, "version": kits.file_sha256(&written).await, "created": true }], "document": document_summary_json(&view) });
    // The first edit can use the newly created file as its basis. Track the actual name chosen
    // by create_at, including a collision suffix, so the editor can take over this journal.
    let file = kits.resolve(&written)?;
    outside::remember(&file, kits.file_version(&written).await, Some(&view.summary));
    outside::served(&file, served(kits, &written).await);
    // What the new document draws on outside itself (its fonts) is read before its revision is
    // given: the first call that uses this basis would otherwise take it for a change by others.
    let key = file.display().to_string();
    inputs::observe(kits, &key, &view).await;
    output["revision"] = json!(kits.inner.journals.revision(&key));
    Ok(KitToolOutput::new(format!("Created `{written}`: {}", view.summary), output))
}

/// A command as the search answers it: its id, title, and parameter schema (KHP A5: a
/// ParameterSchemaSpec in its JSON Schema form, as the kit lists it), and `enabled: false` when it
/// cannot run now.
#[cfg(test)]
fn compact_command(command: Value) -> Value {
    detailed_command(command)
}

/// A command in full: its parameter schema (KHP A5), what it does, and what it answers. What
/// `<prefix>_commands` gives for `detail: true` or a query that is the command's id.
fn detailed_command(command: Value) -> Value {
    let mut out = json!({ "id": command["id"], "title": command["title"], "params": lean_params(&command["params"]) });
    // What a run step's `on` fills, and the editor state the server sets for the command (its
    // schema's `x-khp-role` and `x-khp-reads`), said once beside the schema.
    let acts = context::Acts::of(&command["params"]);
    if let Some((name, many)) = &acts.targets {
        out["targets"] = json!({ "param": name, "takes": if *many { "a list of ids" } else { "one id" } });
    }
    if !acts.reads.is_empty() {
        out["reads"] = json!(acts.reads);
    }
    if let Some(needs) = acts.depends_on() {
        out["dependsOn"] = json!(needs);
    }
    if let Some(params) = out["params"].as_object_mut() {
        params.remove("x-khp-reads");
        if let Some(properties) = params.get_mut("properties").and_then(Value::as_object_mut) {
            for property in properties.values_mut().filter_map(Value::as_object_mut) {
                property.remove("x-khp-role");
            }
        }
    }
    // What it does and when to choose it (KitCommand.description), and what a read command answers.
    if command["description"].as_str().is_some_and(|description| !description.is_empty()) {
        out["description"] = command["description"].clone();
    }
    if command["output"].is_object() {
        out["output"] = command["output"].clone();
    }
    flags(&command, &mut out);
    out
}

/// A command as a search lists it: its id and title, the first sentence of what it does, and its
/// parameters as one line written from its schema (`{blank?: boolean, size?: number[]}`, enums as
/// `a|b`), with what it answers. The schema in full is one call away (`detail: true`, or the id as
/// the query).
fn brief_command(command: Value) -> Value {
    brief_command_noting(command, &mut std::collections::HashSet::new())
}

/// [`brief_command`] with the parameter notes the answer gave already (`seen`, [`signature_noting`]).
fn brief_command_noting(command: Value, seen: &mut std::collections::HashSet<(String, String)>) -> Value {
    let mut out = json!({ "id": command["id"], "title": command["title"], "params": signature_noting(&command["params"], seen) });
    if let Some(description) = command["description"].as_str().filter(|text| !text.is_empty()) {
        out["description"] = Value::String(first_sentence(description, 140));
    }
    if let Some(returns) = lean_params(&command["params"]).get("returns").cloned() {
        out["returns"] = returns;
    } else if command["output"].is_object() {
        out["returns"] = Value::String(signature(&command["output"]));
    }
    // Editor state no call context sets, said in the one-line form too: a model that does not ask
    // for the detail must still learn to set it in the run.
    if let Some(needs) = context::Acts::of(&command["params"]).depends_on() {
        out["dependsOn"] = json!(needs);
    }
    flags(&command, &mut out);
    out
}

fn flags(command: &Value, out: &mut Value) {
    if command["matched"].as_array().is_some_and(|matched| !matched.is_empty()) {
        out["matched"] = command["matched"].clone();
    }
    // A command this editor runs for nobody (`refused`: a file open read-only, one the host disabled)
    // is marked whatever a step names, with why.
    if let Some(why) = command.get("refused").filter(|why| why.is_string()) {
        out["enabled"] = Value::Bool(false);
        out["refused"] = why.clone();
    } else if command["enabled"] == Value::Bool(false) && !acts_on_what_a_step_names(command) {
        out["enabled"] = Value::Bool(false);
    }
}

/// Whether `command` acts on what the step that runs it names: an id parameter, or the selection or
/// part the server sets for the step. Its `enabled` is the editor's, whose menu is grey while nothing
/// is selected, and says nothing about a step. Undo and redo mark the selection too, which they put
/// back, and have nothing to do with it: theirs says whether there is a step to take back.
fn acts_on_what_a_step_names(command: &Value) -> bool {
    let acts = context::Acts::of(&command["params"]);
    !matches!(command["id"].as_str(), Some("edit.undo" | "edit.redo"))
        && (acts.targets.is_some() || acts.reads.iter().any(|read| read == "selection" || read == "part"))
}

/// The first sentence of `text`, at most `max` characters (cut at a word, with `…`).
fn first_sentence(text: &str, max: usize) -> String {
    let sentence = text.split_inclusive(". ").next().unwrap_or(text).trim();
    if sentence.chars().count() <= max {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(max).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head))
}

/// An object schema as one line: `{name: type, optional?: type (short note)}`.
fn signature(schema: &Value) -> String {
    signature_noting(schema, &mut std::collections::HashSet::new())
}

/// [`signature`] that gives a parameter's note only the first time the answer shows that
/// parameter with that note (`seen`): `onSlide?: integer (the slide the ids are on, from 1)` once
/// for a search of twelve commands that all take it.
fn signature_noting(schema: &Value, seen: &mut std::collections::HashSet<(String, String)>) -> String {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return "{}".to_owned();
    };
    let required: Vec<&str> =
        schema.get("required").and_then(Value::as_array).map(|keys| keys.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    // By name, whatever order the map keeps (serde_json's `preserve_order` differs between builds),
    // so the line is the same in every host and a cached prompt prefix stays the same.
    let mut named: Vec<(&String, &Value)> = properties.iter().collect();
    named.sort_by(|a, b| a.0.cmp(b.0));
    let fields: Vec<String> = named
        .into_iter()
        .map(|(name, property)| {
            let mut field = format!("{name}{}: {}", if required.contains(&name.as_str()) { "" } else { "?" }, type_text(property));
            // A limit of the shared drawing set (`with exactly one id`) is said beside the type.
            if let Some(limit) = property.get("x-khp-limit").and_then(Value::as_str) {
                field.push_str(&format!(" ({limit})"));
                return field;
            }
            // A member list or a named type says its shape itself: a note restating it is left out.
            let shaped = property.get("properties").is_some() || property.get("$ref").is_some();
            if let Some(note) = property.get("description").and_then(Value::as_str).filter(|note| note.chars().count() <= 48 && !shaped)
                && seen.insert((name.clone(), note.to_owned()))
            {
                field.push_str(&format!(" ({note})"));
            }
            field
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

/// An object parameter's members in a one-line listing: their names, `?` after an optional one;
/// their types are in the command's full form (`detail`).
fn member_names(schema: &Value) -> String {
    let required: Vec<&str> =
        schema.get("required").and_then(Value::as_array).map(|keys| keys.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let mut names: Vec<&String> = schema["properties"].as_object().map(|properties| properties.keys().collect()).unwrap_or_default();
    names.sort();
    let names: Vec<String> = names.into_iter().map(|name| format!("{name}{}", if required.contains(&name.as_str()) { "" } else { "?" })).collect();
    format!("{{{}}}", names.join(", "))
}

fn type_text(property: &Value) -> String {
    if let Some(name) = property.get("$ref").and_then(Value::as_str).and_then(|text| text.strip_prefix("#/types/")) {
        return name.to_owned();
    }
    if let Some(branches) = property.get("anyOf").and_then(Value::as_array) {
        return branches
            .iter()
            .map(|branch| match branch.get("description").and_then(Value::as_str) {
                Some(note @ "plain text only") => format!("{} ({note})", type_text(branch)),
                _ => type_text(branch),
            })
            .collect::<Vec<_>>()
            .join("|");
    }
    if let Some(values) = property.get("enum").and_then(Value::as_array) {
        let names: Vec<String> = values.iter().take(10).map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned)).collect();
        return format!("{}{}", names.join("|"), if values.len() > 10 { "|…" } else { "" });
    }
    if let Some(branches) = property.get("oneOf").and_then(Value::as_array) {
        return branches.iter().map(type_text).collect::<Vec<_>>().join("|");
    }
    match property.get("type").and_then(Value::as_str) {
        Some("array") => format!("{}[]", property.get("items").map_or_else(|| "any".to_owned(), type_text)),
        Some("object") if property.get("properties").is_some() => member_names(property),
        Some(kind) => kind.to_owned(),
        None => "any".to_owned(),
    }
}

/// An inspect answer's objects without what the agent does not need: object-model `ref`s (the
/// server translates numeric ids itself) and zero rotations.
fn lean_objects(value: &mut Value) {
    if let Some(shapes) = value.get_mut("shapes").and_then(Value::as_array_mut) {
        for shape in shapes {
            lean_shape(shape);
        }
    }
}

fn lean_shape(shape: &mut Value) {
    if let Some(object) = shape.as_object_mut() {
        object.remove("ref");
        if object.get("rotation").and_then(Value::as_f64) == Some(0.0) {
            object.remove("rotation");
        }
        if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
            for child in children {
                lean_shape(child);
            }
        }
    }
}

/// Where a listing of every command starts and how much of it a page holds (KHP A5b): `cursor` is
/// the position after the previous page, as `next` gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Page {
    start: usize,
    limit: usize,
}

impl Page {
    fn from_input(input: &Value) -> Result<Self, KitToolError> {
        let start = match input.get("cursor") {
            None | Some(Value::Null) => 0,
            Some(Value::String(cursor)) if cursor.is_empty() => 0,
            Some(Value::String(cursor)) => {
                cursor.parse().map_err(|_| KitToolError::invalid(format!("`cursor` `{cursor}` is not a `next` this tool gave")))?
            }
            Some(_) => return Err(KitToolError::invalid("`cursor` must be the string `next` gave")),
        };
        let limit = match input.get("limit") {
            None | Some(Value::Null) => DEFAULT_LISTED,
            Some(value) => value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=MAX_LISTED).contains(n))
                .ok_or_else(|| KitToolError::invalid(format!("`limit` must be a whole number from 1 to {MAX_LISTED}")))?,
        };
        Ok(Self { start, limit })
    }
}

/// Every command, by id, one page of them (KHP A5b): brief rows, or in full with `detail`; `next`
/// while more follow, `total` always.
fn paged_commands(mut found: Vec<Value>, page: Page, detail: bool) -> KitToolOutput {
    found.sort_by(|a, b| a["id"].as_str().unwrap_or_default().cmp(b["id"].as_str().unwrap_or_default()));
    let total = found.len();
    let mut size = 0;
    let listed: Vec<Value> = found
        .into_iter()
        .skip(page.start)
        .take(page.limit)
        .map(|command| if detail { detailed_command(command) } else { listed_row(command) })
        .take_while(|row| {
            let first = size == 0;
            size += row.to_string().len();
            first || size <= PAGE_BUDGET
        })
        .collect();
    let end = page.start.saturating_add(listed.len()).min(total);
    let mut output = json!({ "commands": listed, "total": total });
    let summary = if page.start >= total {
        format!("No commands after the first {total}.")
    } else if end < total {
        output["next"] = json!(end.to_string());
        format!("Commands {}–{end} of {total}, by id; {} more: pass `cursor: \"{end}\"` for the next page.", page.start + 1, total - end)
    } else {
        format!("Commands {}–{end} of {total}, by id.", page.start + 1)
    };
    KitToolOutput::new(summary, output)
}

/// A command as the whole listing (no query) gives it: its id, title and one-line parameters; a
/// search or the command's id as the query says more.
fn listed_row(command: Value) -> Value {
    let brief = brief_command(command);
    let mut row = json!({ "id": brief["id"], "title": brief["title"], "params": brief["params"] });
    for flag in ["enabled", "refused", "dependsOn"] {
        if let Some(value) = brief.get(flag) {
            row[flag] = value.clone();
        }
    }
    row
}

/// The commands that matched, at most [`MAX_COMMANDS`] of them, as the tool answers them.
#[cfg(test)]
fn listed_commands(query: &str, found: Vec<Value>) -> KitToolOutput {
    listed_commands_with(query, found, false)
}

/// The commands that matched as the tool answers them: brief rows ([`brief_command`]), or in full
/// with `detail`; a command whose id is the query is always in full.
fn listed_commands_with(query: &str, found: Vec<Value>, detail: bool) -> KitToolOutput {
    // A command's id as the query answers that command alone, in full; so do several ids.
    let wanted = crate::manager::searches(query);
    let named: Vec<Value> =
        wanted.iter().map_while(|id| found.iter().find(|command| command["id"] == id.as_str() && command["closest"] != true).cloned()).collect();
    if !named.is_empty() && named.len() == wanted.len() && named.len() <= MAX_COMMANDS {
        let total = named.len();
        let commands: Vec<Value> = named.into_iter().map(detailed_command).collect();
        return KitToolOutput::new(format!("`{}`, in full.", wanted.join("`, `")), json!({ "commands": commands, "total": total }));
    }
    let mut seen = std::collections::HashSet::new();
    let mut shown = |command: Value| if detail { detailed_command(command) } else { brief_command_noting(command, &mut seen) };
    if found.first().is_some_and(|command| command["closest"] == true) {
        // Marked as not matching (KHP A49): the answer and each command it lists.
        let listed: Vec<Value> = found
            .into_iter()
            .take(MAX_COMMANDS)
            .map(|command| {
                let mut row = shown(command);
                row["closest"] = Value::Bool(true);
                row
            })
            .collect();
        return KitToolOutput::new(
            format!("No command matches `{query}`; these are the closest by spelling. Try other words, for example what the command does."),
            json!({ "commands": listed, "total": 0, "closest": true }),
        );
    }
    let total = found.len();
    let every = found.iter().filter(|command| command["allWords"] == true || command["all_words"] == true).count();
    let listed: Vec<Value> = found.into_iter().take(MAX_COMMANDS).map(shown).collect();
    let words = query.split_whitespace().count();
    let mut summary = if words <= 1 || every == total {
        format!("{total} commands match `{query}`")
    } else if every > 0 {
        format!("{every} commands have every word of `{query}`, {} more some of them", total - every)
    } else {
        format!("No command has every word of `{query}`; {total} have some of them")
    };
    if wanted.len() > 1 {
        summary = format!("{total} commands match the {} searches of `{query}`, the best of each first", wanted.len());
    }
    if total > listed.len() {
        summary.push_str(&format!("; showing the best {}. Use more specific keywords.", listed.len()));
    }
    KitToolOutput::new(summary, json!({ "commands": listed, "total": total, "allWords": every }))
}

/// Precompute expensive measurements for explicit movie paths. The editor still executes the
/// original step in order and checks the source digest against its own footage interpretation.
fn native_analysis_path(step: &Value) -> Option<&str> {
    let params = &step["params"];
    if !matches!(step["command"].as_str(), Some("video.montage" | "footage.analyze")) || params.get("analysis").is_some() {
        return None;
    }
    params.get("footage").or_else(|| params.get("file"))?.as_str()
}

async fn with_native_analyses(kits: &KitManager, kit: &KitDefinition, path: &str, steps: &[Value]) -> Vec<Value> {
    let mut out = steps.to_vec();
    if kit.id != "kit.motion" {
        return out;
    }
    for step in &mut out {
        let Some(footage) = native_analysis_path(step) else { continue };
        let Ok(view) = kits.open(Caller::Agent, path).await else { continue };
        let mut request = Map::from_iter([("footage".to_owned(), json!(footage)), ("full".to_owned(), Value::Bool(true))]);
        if step["command"] == "video.montage" && step["params"].get("ranges").is_none() && step["params"].get("avoid").is_none() {
            request.insert("montageDuration".to_owned(), step["params"].get("duration").cloned().unwrap_or(json!(15)));
            if let Some(comp) = step["params"].get("comp") {
                request.insert("comp".to_owned(), comp.clone());
            }
        }
        let executed = match kits.execute(Caller::Agent, view.kit_id, &view.document_id, "footage.analyze", request).await {
            Ok(executed) => executed,
            Err(error) => {
                // The editor then measures the footage itself, which can outlast the bridge timeout.
                tracing::warn!(%footage, ?error, "native footage analysis failed; the editor will analyze the footage");
                continue;
            }
        };
        if let Some(analysis) = executed.result.as_ref().and_then(|answer| answer.get("analysis")).cloned()
            && let Some(params) = step.get_mut("params").and_then(Value::as_object_mut)
        {
            params.insert("analysis".to_owned(), analysis);
        }
    }
    out
}

/// File-only media operations are independent of the live composition. Motion's native kit runs
/// them on the file before the project edits go to the editor together, which keeps the editor's
/// rollback boundary: so a native step runs before the editor's steps whatever its place in the
/// call, and the answer says so when that changed the order. A native step writes files only and is
/// never rolled back: a failure, the editor's or a native step's, lists the native steps that ran
/// as `completed` (they stay), beside what the editor says of its own.
async fn run_in_editor(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    steps: &[Value],
    save: bool,
    draft: bool,
) -> Result<Value, KitToolError> {
    let steps = with_native_analyses(kits, kit, &document.path, steps).await;
    let is_native = |step: &Value| kit.id == "kit.motion" && media::native(step["command"].as_str().unwrap_or_default());
    // Every native step's parameters are checked before any of them runs.
    for (index, step) in steps.iter().enumerate() {
        if is_native(step) && step.get("params").is_some_and(|params| !params.is_object()) {
            return Err(KitToolError::invalid(format!("step {index}: `params` must be an object. Nothing was run.")).at(Some(index)));
        }
    }
    if !draft {
        editor_as_checked(kits, document).await?;
    }
    let mut editor = Vec::new();
    let mut positions = Vec::new();
    let mut native = Vec::new();
    let mut view = None;
    for (index, step) in steps.iter().enumerate() {
        let command = step["command"].as_str().unwrap_or_default();
        if is_native(step) {
            if view.is_none() {
                view = Some(kits.open(Caller::Agent, &document.path).await.map_err(|error| native_failed(KitToolError::from(error), &native))?);
            }
            if let Some(view) = &view {
                let params = step.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                let executed = match kits.execute_checked(Caller::Agent, Origin::Agent, None, view.kit_id, &view.document_id, command, params).await {
                    Ok(executed) => executed,
                    Err(ExecuteFailure::NotExecuted(error)) => {
                        return Err(native_failed(
                            KitToolError::from(error).at(Some(index)).context(&format!("step {index} (`{command}`): ")),
                            &native,
                        ));
                    }
                    // It ran on the file: it stays with the ones before it.
                    Err(ExecuteFailure::Unread { result, error, .. }) => {
                        native.push((index, json!({ "command": command, "changed": false, "result": result })));
                        let error = KitToolError::from(error)
                            .at(Some(index))
                            .context(&format!("step {index} (`{command}`) ran, but the document could not be read after it: "));
                        return Err(native_failed(error, &native));
                    }
                };
                native.push((index, json!({"command":command,"changed":false,"result":executed.result})));
            }
        } else {
            positions.push(index);
            editor.push(step);
        }
    }
    let mut args = json!({"steps":editor,"save":save});
    if draft {
        args["draft"] = Value::Bool(true);
    }
    if let Some(system) = current_system() {
        args["origin"] = json!("system");
        args["originLabel"] = json!(system.label());
        // The steps are in the form the tools list, which the headless kit takes from the host too;
        // without it the editor reads a host's steps in the form of its own person's calls.
        args["form"] = json!("published");
    }
    let mut answer = kits.bridge().call(document, "run", args).await.map_err(|failure| {
        let mut err = live_run_failure(kit, editor.len(), failure);
        err.index = err.index.and_then(|index| positions.get(index).copied());
        with_native_failure(err, &native, &positions)
    })?;
    with_native_answer(&mut answer, native, &positions);
    Ok(answer)
}

/// The native steps that ran, by their place in the call: `` step 0 (`media.probe`) ``.
fn native_steps(native: &[(usize, Value)]) -> String {
    let listed: Vec<String> =
        native.iter().map(|(index, entry)| format!("step {index} (`{}`)", entry["command"].as_str().unwrap_or_default())).collect();
    listed.join(", ")
}

/// A native step that failed, or could not start: the native steps before it ran, on the file, and
/// stay; no editor step ran.
fn native_failed(mut error: KitToolError, native: &[(usize, Value)]) -> KitToolError {
    if native.is_empty() {
        error.message.push_str(" Nothing was run.");
        return error;
    }
    error.message.push_str(&format!(
        " The native file operation(s) {} ran before it and stay (they are not rolled back); none of the editor's steps ran, and nothing was saved.",
        native_steps(native)
    ));
    let completed: Vec<Value> = native.iter().map(|(_, entry)| entry.clone()).collect();
    error.with_output(json!({ "completed": completed, "saved": false }))
}

/// The editor's failure with the native steps that ran before the editor's steps: they stay, so
/// they join `completed`, in the call's order with the editor's steps that stay.
fn with_native_failure(mut error: KitToolError, native: &[(usize, Value)], positions: &[usize]) -> KitToolError {
    if native.is_empty() {
        return error;
    }
    error.message.push_str(&format!(
        " The native file operation(s) {} ran before the editor's steps, on the file, and stay (they are not rolled back).",
        native_steps(native)
    ));
    match error.output.as_mut().and_then(|output| output.get_mut("completed")).and_then(Value::as_array_mut) {
        Some(done) => *done = merged(std::mem::take(done), positions, native),
        // The editor said nothing of its own steps: the native ones that ran are known all the same.
        None => {
            let completed: Vec<Value> = native.iter().map(|(_, entry)| entry.clone()).collect();
            let mut output = match error.output.take() {
                Some(Value::Object(fields)) => Value::Object(fields),
                _ => json!({}),
            };
            output["completed"] = json!(completed);
            // Whether the editor saved is not known: it said nothing.
            error.output = Some(output);
        }
    }
    error
}

/// The editor's `completed` (the steps at `positions`, in order) with the native steps put in at
/// their places in the call.
fn merged(editor: Vec<Value>, positions: &[usize], native: &[(usize, Value)]) -> Vec<Value> {
    let mut placed: Vec<(usize, Value)> =
        editor.into_iter().enumerate().map(|(at, entry)| (positions.get(at).copied().unwrap_or(usize::MAX), entry)).collect();
    placed.extend(native.iter().cloned());
    placed.sort_by_key(|(index, _)| *index);
    placed.into_iter().map(|(_, entry)| entry).collect()
}

/// A run's answer with the native steps in `completed` at their places in the call; when a native
/// step came after an editor step, the answer's `note` says that it ran first. After a terminal
/// close, `notRun` counts the editor's steps that did not run (the native steps all ran).
fn with_native_answer(answer: &mut Value, native: Vec<(usize, Value)>, positions: &[usize]) {
    if native.is_empty() {
        return;
    }
    let Some(done) = answer["completed"].as_array_mut() else { return };
    let ran = done.len();
    let last = done.last().filter(|step| step["result"]["closed"] == true).and_then(|_| positions.get(ran - 1)).copied();
    let moved: Vec<(usize, Value)> = native.iter().filter(|(index, _)| positions.first().is_some_and(|first| first < index)).cloned().collect();
    *done = merged(std::mem::take(done), positions, &native);
    if last.is_some() {
        answer["notRun"] = json!(positions.len() - ran);
    }
    if !moved.is_empty() {
        let note = format!(
            "Motion runs its native file operations before the editor's steps: {} ran before the steps given ahead of it, on the file.",
            native_steps(&moved)
        );
        answer["note"] = json!(match answer["note"].as_str() {
            Some(before) => format!("{before} {note}"),
            None => note,
        });
    }
}

async fn run_steps(kits: &KitManager, kit: &KitDefinition, input: &Value) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let input = &settled(kits, kit, &path, input).await;
    let steps = input
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty())
        .ok_or_else(|| KitToolError::invalid("`steps` must be a non-empty array"))?;
    refuse_early(kits, kit, steps)?;
    let steps = &in_agent_scope(steps);
    let save = input.get("save").and_then(Value::as_bool) != Some(false);
    let target = context::run_part(input, kit.agent.parts)?;
    let shown = run_view(kit, input)?;
    let wanted = run_receipt(kit, input)?;
    if let Some(document) = live(kits, kit, &path).await {
        // An editor that runs each step in an editor state of the agent's own takes the run's
        // call context, planned as headless (C3b); another refuses it, never ignores it.
        refuse_names_in_editor(kit, &document, steps, target.as_ref(), &path)?;
        let (steps, placed) = &files_in_editor(kits, &document, steps).await?;
        let steps = if document.can("context") {
            &live_steps(kits, kit, &document, steps, target.as_ref()).await?
        } else {
            &editor_steps(kits, kit, &document, input, steps, &path).await?
        };
        if let (Some(command), Some(request)) = (kit.agent.render, &shown) {
            checked_render_params(kit, command, request, target_part(kit, request), live_render_view(kits, &document, command)).await?;
        }
        // An editor that keeps a KDM state says what the run changed, as headless (C3b).
        let receipt =
            if document.can("changes") { Some(receipts::before(kits, kit.name, receipts::Source::Editor(&document), wanted).await) } else { None };
        let mut answer = run_in_editor(kits, kit, &document, steps, save, false).await.map_err(|error| placed.told(error))?;
        if answer["closed"] == true
            || answer["completed"].as_array().is_some_and(|done| done.last().is_some_and(|step| step["result"]["closed"] == true))
        {
            return Ok(closed_editor_run(&path, answer));
        }
        let previews = if editor_run_preview(kit, input) {
            let request = shown.unwrap_or_else(|| json!({}));
            match live_rendered_preview(kits, kit, &document, &request, target_part(kit, &request)).await {
                Ok(Some((previews, shows))) => {
                    answer["preview"] = shows;
                    previews
                }
                Ok(None) => live_preview(kits, kit, &document, &PreviewRequest::within(PREVIEW_SIZE)).await?,
                Err(failure) => {
                    answer["previewError"] = failure.to_json();
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        lean_completed(&mut answer);
        let ran = answer["completed"].as_array().map_or(0, Vec::len);
        let saved = if answer["saved"] == true { "saved" } else { "not saved" };
        let summary = answer["document"]["summary"].as_str().unwrap_or_default().to_owned();
        answer["live"] = Value::Bool(true);
        match receipt {
            Some(receipt) => receipts::add(kits, kit.name, receipts::Source::Editor(&document), receipt, wanted, &mut answer).await,
            None => receipts::in_editor(&mut answer, wanted, short(kit)),
        }
        let told = receipts::summary(&answer);
        return Ok(KitToolOutput {
            previews,
            ..KitToolOutput::new(format!("Ran {ran} commands on `{path}` in its open {} editor ({saved}): {summary}{told}", short(kit)), answer)
        });
    }
    let mut view = kits.open(Caller::Agent, &path).await?;
    file_as_checked(kits, &path).await?;
    let wants_preview = input.get("preview").and_then(Value::as_bool) == Some(true);
    // The after-picture's view is checked before anything runs: a member the render command does
    // not take is refused, not found out after the run.
    if wants_preview && let (Some(command), Some(request)) = (kit.agent.render, &shown) {
        checked_render_params(kit, command, request, target_part(kit, request), render_view(kits, &view, command)).await?;
    }
    let was = Was::of(kits, &path, &view).await;
    // The kit's selection and current part before the call, put back after it.
    let saved = context::save(kits, view.kit_id, &view.document_id).await?;
    let acts = if context::any_on(steps) || context::any_path(steps) {
        context::with_id_forms(
            context::acts_by_id(&kits.commands(Caller::Agent, view.kit_id, Some(&view.document_id), None).await?),
            kits.described(view.kit_id).as_ref(),
        )
    } else {
        Default::default()
    };
    let mut planned = context::plan_for(kit, steps, target.as_ref(), &acts, saved.hooks())?;
    refuse_files(kits, &acts, &planned)?;
    let mut placed = files::Placed::default();
    placed.planned(kits, &acts, &path, &mut planned);
    // What the receipt compares against: the version and the diagnostics before the first step.
    let receipt = receipts::before(kits, kit.name, receipts::Source::Kit { kit_id: view.kit_id, document_id: &view.document_id }, wanted).await;
    let mut done = Vec::new();
    let mut bound = context::Bound::default();
    for (index, step) in planned.iter().enumerate() {
        let step = &match not_cancelled().and_then(|()| bound.resolve(index, step)) {
            Ok(step) => step,
            Err(failure) => return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await),
        };
        let ready = match takes_own(&step.command, &step.params) {
            Ok(()) => prepare(kits, &view, step, &path).await,
            Err(refused) => Err(refused),
        };
        if let Err(failure) = ready {
            let failure = failure.at(Some(index)).context(&format!("step {index} (`{}`): ", step.command));
            return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await);
        }
        let since = named_version(kits, view.kit_id, &view.document_id, step).await;
        let executed = match current_system() {
            // The host's own write: on the host connection, as the app the label names.
            Some(system) => {
                kits.execute_checked(
                    Caller::User,
                    Origin::System,
                    Some(system.label()),
                    view.kit_id,
                    &view.document_id,
                    &step.command,
                    step.params.clone(),
                )
                .await
            }
            None => {
                kits.execute_checked(Caller::Agent, Origin::Agent, None, view.kit_id, &view.document_id, &step.command, step.params.clone()).await
            }
        };
        // A step that ran is one of the steps done, also when the document could not be read after
        // it: its edit is taken back with the others.
        let executed = match executed {
            Ok(executed) => Ok(executed),
            Err(ExecuteFailure::NotExecuted(error)) => Err(error),
            Err(ExecuteFailure::Unread { changed, result, error }) => {
                done.push(named_entry(step_entry(&step.command, changed, result), step, &bound));
                let failure = KitToolError::from(error)
                    .context(&format!("step {index} (`{}`) ran, but the document could not be read after it: ", step.command));
                return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure.at(Some(index))).await);
            }
        };
        match executed {
            Ok(executed) => {
                stepped(&step.command, &step.params, executed.changed);
                let created = named_created(kits, view.kit_id, &view.document_id, step, executed.result.as_ref(), since.as_deref()).await;
                bound.bind(index, step, executed.result.as_ref(), created);
                done.push(named_entry(step_entry(&step.command, executed.changed, executed.result), step, &bound));
                let Some(document) = executed.document else { return Ok(closed_run(&path, done, planned.len())) };
                view = document;
            }
            Err(error) => {
                let mut failure = step_error(error);
                if matches!(failure.code, ErrorCode::UnknownCommand) {
                    failure.message.push_str(&nearest_commands(kits, &view, &step.command).await);
                }
                let failure = placed.told(step_failed(index, &step.command, failure));
                return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await);
            }
        }
    }
    // The editor state goes back before the save: a kit that writes some of it into its file (an
    // open sequence, a viewport) must save the person's, never the run's navigation. A failed save
    // rolls back and restores again.
    let unrestored = context::restore_noted(kits, view.kit_id, &view.document_id, &saved).await.unwrap_or_default();
    if let Err(failure) = not_cancelled() {
        return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await);
    }
    // A kit that stopped after a step opens the file again under the same id: its steps are gone, and
    // saving that document would report them saved.
    if !was.is_still(kits, &view).await {
        let failure = KitToolError::new(ErrorCode::Failed, format!("the kit stopped during the run on `{path}`, before it was saved."));
        return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await);
    }
    if save && view.dirty {
        // The file as the call began on it when that was read (a clean document): read once. A file
        // that changed since reads as changed after a failed save, which is reported as not known.
        let before_save = if was.dirty { kits.file_sha256(&path).await } else { was.file.clone() };
        match kits.save_checked(Caller::Agent, view.kit_id, &view.document_id).await {
            Ok(saved_view) if was.is_still(kits, &saved_view).await => view = saved_view,
            // The kit stopped around the save, and the document that answers now is the file opened
            // again: whether that file holds the steps is not known.
            Ok(now) => {
                let failure = KitToolError::new(
                    ErrorCode::Failed,
                    format!(
                        "the kit stopped while `{path}` was saved, and whether its file was written with the {} step(s) is not known. Inspect the document before going on.",
                        done.len()
                    ),
                );
                return Err(
                    failure.with_output(json!({ "completed": done, "saved": null, "savedUnknown": true, "document": document_summary_json(&now) }))
                );
            }
            // The save failed, and the file is not the one it was before the save (or cannot be
            // read): the write may have happened. Nothing is rolled back (the steps may be in the
            // file), whether it was saved is not known, and the call is not to be retried (the steps
            // would run twice).
            Err(SaveFailure::NotSaved(error)) if before_save.is_none() || kits.file_sha256(&path).await != before_save => {
                let ran = done.len();
                let mut failure = KitToolError::from(error).context(&format!(
                    "saving `{path}` failed, and whether its file was written with the {ran} step(s) is not known (the file is not as it was before the save): "
                ));
                failure.retryable = false;
                failure.message.push_str(" The steps stay in the document: inspect the document and its file before going on.");
                return Err(
                    failure.with_output(json!({ "completed": done, "saved": null, "savedUnknown": true, "document": document_summary_json(&view) }))
                );
            }
            Err(SaveFailure::NotSaved(error)) => {
                let failure = KitToolError::from(error).context("saving failed: ");
                return Err(rolled_back(kits, &path, &view, &was, done, &saved, failure).await);
            }
            // The file holds the steps now: nothing is rolled back, the error says so, keeps the
            // read's own kind (a timeout stays one) and is not to be retried (the steps would run
            // twice); the call's journal records the steps with changes not known.
            Err(SaveFailure::Unread(error)) => {
                let ran = done.len();
                return Err(KitToolError::from(KitError::Saved(Box::new(error)))
                    .context(&format!("`{path}` was saved with the {ran} step(s), and the document's comments were not kept beside it with this save: "))
                    .with_output(json!({ "completed": done, "saved": true, "changes": null, "changesUnavailable": "the document could not be read after the save" })));
            }
        }
    }
    let saved = if save { "saved" } else { "not saved" };
    let mut answer = json!({ "completed": done, "saved": save, "document": document_summary_json(&view) });
    if !save && view.dirty {
        answer["note"] = json!(UNSAVED_NOTE);
    }
    receipts::add(kits, kit.name, receipts::Source::Kit { kit_id: view.kit_id, document_id: &view.document_id }, receipt, wanted, &mut answer).await;
    let mut summary = format!("Ran {} commands on `{path}` ({saved}): {}{unrestored}{}", done.len(), view.summary, receipts::summary(&answer));
    // The after-picture: the kit's render command draws the run's `view` (the whole document
    // without one); a kit without one previews the whole document with its screenshot. `_run`'s
    // `target` is the part the steps act on, not what to draw. A preview that fails leaves the
    // run as it went, and says why.
    let previews = if !wants_preview {
        Vec::new()
    } else {
        let request = shown.unwrap_or_else(|| json!({}));
        match rendered_preview(kits, kit, &view, &request, target_part(kit, &request)).await {
            Ok(Some((previews, shows))) => {
                answer["preview"] = shows;
                previews
            }
            Ok(None) => preview(kits, kit, &view, &PreviewRequest::within(PREVIEW_SIZE)).await?,
            Err(failure) => {
                summary.push_str(&format!(" The preview could not be drawn: {}", failure.message));
                answer["previewError"] = failure.to_json();
                Vec::new()
            }
        }
    };
    Ok(KitToolOutput { previews, ..KitToolOutput::new(summary, answer) })
}

fn closed_editor_run(path: &str, mut answer: Value) -> KitToolOutput {
    answer["closed"] = json!(true);
    answer["saved"] = json!(false);
    answer["live"] = json!(true);
    answer.as_object_mut().unwrap().remove("document");
    KitToolOutput::new(format!("Closed `{path}`."), answer)
}

fn closed_run(path: &str, completed: Vec<Value>, planned: usize) -> KitToolOutput {
    let remaining = planned - completed.len();
    let mut output = json!({"completed":completed,"closed":true,"saved":false,"changes":null,"changesUnavailable":"the document was closed"});
    if remaining > 0 {
        output["notRun"] = json!(remaining);
    }
    KitToolOutput::new(format!("Closed `{path}`; {remaining} remaining commands were not run."), output)
}

/// Refuses a run whose step gives a file parameter (`x-khp-file`, KHP A29) a path that leaves the
/// workspace (`..`, an absolute path elsewhere, a symbolic link out), has a hidden segment, or has
/// an extension the parameter does not accept: `not-allowed` at the step, before anything runs,
/// the same whether the file exists or not.
fn refuse_files(
    kits: &KitManager,
    acts: &std::collections::HashMap<String, context::Acts>,
    planned: &[context::Planned],
) -> Result<(), KitToolError> {
    refuse_files_of(kits, acts, planned, "step")
}

/// [`refuse_files`] for the calls of a run (`called` is `step`) or of a batch (`op`).
fn refuse_files_of(
    kits: &KitManager,
    acts: &std::collections::HashMap<String, context::Acts>,
    planned: &[context::Planned],
    called: &str,
) -> Result<(), KitToolError> {
    for (index, step) in planned.iter().enumerate() {
        let Some(declared) = acts.get(&step.command) else { continue };
        for (name, path, accept) in declared.files(&step.params) {
            let refused = |why: String| {
                KitToolError::new(
                    ErrorCode::NotAllowed,
                    format!("{called} {index} (`{}`): `{name}` is `{path}`: {why}. Nothing was run.", step.command),
                )
                .at(Some(index))
            };
            match kits.resolve(&path) {
                Ok(_) => {}
                Err(KitError::NotAllowed(why)) => {
                    return Err(refused(format!(
                        "{why}; give a path inside the workspace, relative to it, not through `..`, a symbolic link or a hidden folder"
                    )));
                }
                Err(error) => return Err(KitToolError::invalid(format!("{called} {index} (`{}`): `{name}`: {error}", step.command)).at(Some(index))),
            }
            let extension = path.rsplit('/').next().and_then(|file| file.rsplit_once('.')).map(|(_, extension)| extension.to_ascii_lowercase());
            if !accept.is_empty() && !extension.as_ref().is_some_and(|extension| accept.contains(extension)) {
                let taken: Vec<String> = accept.iter().map(|extension| format!(".{extension}")).collect();
                return Err(refused(format!("it takes {} files", taken.join(", "))));
            }
        }
    }
    Ok(())
}

/// What an agent uses instead of `command`, when the kit declares `command` a person's, the
/// editor's (`agent.editorOnly`).
pub(crate) fn editor_only(kit: &KitDefinition, command: &str) -> Option<&'static str> {
    kition_kit::schema::editor_only_text(kit.agent.editor_only.iter().copied(), command)
}

/// The parameters of `command` the kit keeps for a person (`agent.editorOnly` keys
/// `<command>#<parameter>`), each with what an agent uses instead.
pub(crate) fn editor_only_params<'a>(kit: &'a KitDefinition, command: &str) -> Vec<(&'a str, &'a str)> {
    kit.agent
        .editor_only
        .iter()
        .filter_map(|(key, instead)| {
            let (owner, param) = key.split_once('#')?;
            (owner == command && param != "*").then_some((param, (*instead)?))
        })
        .collect()
}

/// The one written form of `command` the kit declares for the refusal of a member an agent is not
/// offered (`agent.editorOnly` `<command>#*`, `kition_kit::schema::form_key`).
pub(crate) fn written_form(kit: &KitDefinition, command: &str) -> Option<&'static str> {
    editor_only(kit, &kition_kit::schema::form_key(command))
}

/// Refuses a run of more steps than its schema takes, before anything runs: a client that checks a
/// call against the schema never sends one, and the others are told the same.
fn refuse_too_many_steps(action: Action, input: &Value) -> Result<(), KitToolError> {
    let given = input["steps"].as_array().map_or(0, Vec::len);
    if action != Action::Run || given <= MAX_STEPS {
        return Ok(());
    }
    Err(KitToolError::invalid(format!(
        "`steps` holds {given} steps and a run takes at most {MAX_STEPS}. Nothing was run. Send them in {} runs, in order: a step uses a `$name` only of its own run, so a later run gives the id the earlier one answered.",
        given.div_ceil(MAX_STEPS)
    )))
}

/// Refuses a run step or a batch `command` operation that names a command the kit keeps for a
/// person (`agent.editorOnly`): `unknown-command` at the step, saying what an agent uses
/// instead, before anything runs. The kit and Kition's tools still run the command themselves.
fn refuse_editor_only(kit: &KitDefinition, action: Action, input: &Value) -> Result<(), KitToolError> {
    if kit.agent.editor_only.is_empty() {
        return Ok(());
    }
    let named: Vec<&str> = match action {
        Action::Run => input["steps"].as_array().into_iter().flatten().map(|step| step["command"].as_str().unwrap_or_default()).collect(),
        Action::Batch => input["ops"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|op| if op["op"] == "command" { op["id"].as_str().unwrap_or_default() } else { "" })
            .collect(),
        _ => return Ok(()),
    };
    let params: Vec<Option<&Value>> = match action {
        Action::Run => input["steps"].as_array().into_iter().flatten().map(|step| step.get("params")).collect(),
        _ => input["ops"].as_array().into_iter().flatten().map(|op| op.get("params")).collect(),
    };
    for (index, command) in named.iter().enumerate() {
        // A parameter the kit keeps for a person: refused, naming what an agent gives instead.
        for (param, instead) in editor_only_params(kit, command) {
            if params.get(index).copied().flatten().and_then(|params| params.get(param)).is_some() {
                let what = if action == Action::Run { "step" } else { "op" };
                return Err(KitToolError::invalid(format!(
                    "{what} {index}: `{param}` of `{command}` is the editor's, not an agent's parameter{}. Nothing was run.",
                    editor_only_instead(instead)
                ))
                .at(Some(index)));
            }
        }
        if let Some(instead) = editor_only(kit, command) {
            let what = if action == Action::Run { "step" } else { "op" };
            return Err(KitToolError::new(
                ErrorCode::UnknownCommand,
                format!("{what} {index}: `{command}` is the editor's, not an agent's command{}. Nothing was run.", editor_only_instead(instead)),
            )
            .at(Some(index)));
        }
    }
    Ok(())
}

/// The arguments a call refuses itself, saying what to give instead, when the kit's tool does not list them:
/// a run's `target` of a kit that takes no run context, a new file's `size` of a kit whose documents have
/// none, and its `source` of a kit other than Photo (the unified tool lists it).
const REFUSED_IN_OWN_WORDS: &[(Action, &str)] = &[(Action::Run, "target"), (Action::Create, "size"), (Action::Create, "source")];

/// Refuses an argument the tool does not take before anything runs (KitAgent A1a): left out without a
/// word, a misspelt `objects` read the whole document and a misspelt `draft` wrote the file. The refusal
/// names the argument and the ones the tool takes, as its published `inputSchema` lists them. A member
/// a run's step does not have is refused where the steps are read ([`context`]).
fn refuse_unknown_arguments(kit: &'static KitDefinition, name: &str, action: Action, input: &Value) -> Result<(), KitToolError> {
    let Some(given) = input.as_object() else { return Ok(()) };
    let Some(spec) = specs_of(kit).into_iter().find(|spec| spec.name == tool_name(kit, action)) else { return Ok(()) };
    let Some(taken) = spec.input_schema["properties"].as_object() else { return Ok(()) };
    let Some(unknown) = given.keys().find(|key| !taken.contains_key(*key) && !REFUSED_IN_OWN_WORDS.contains(&(action, key.as_str()))) else {
        return Ok(());
    };
    let required = |name: &str| spec.input_schema["required"].as_array().is_some_and(|names| names.iter().any(|required| required == name));
    let taken: Vec<(&str, bool)> = taken.keys().map(|name| (name.as_str(), required(name))).collect();
    Err(KitToolError::invalid(format!("{}. Nothing was run.", kition_kit::schema::unoffered_member(name, unknown, &taken, None))))
}

/// Whether the `..` parts of `path`, a path from the workspace folder, lead above that folder.
fn leads_out(path: &str) -> bool {
    let mut depth = 0_usize;
    path.split(['/', '\\']).any(|part| {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return true,
            ".." => depth -= 1,
            _ => depth += 1,
        }
        false
    })
}

/// Refuses, before anything runs, a value the call would read as left out or as another document:
/// a yes or no that is neither (`"draft": "true"` edited the file itself, `"save": "false"` saved it),
/// and a path with a `.` or `..` part, which the open editor's document was found by though the
/// document's queue, its required `basis` and its undo owners are kept by its workspace path.
fn refuse_malformed_arguments(kit: &'static KitDefinition, action: Action, input: &Value) -> Result<(), KitToolError> {
    let path = text_field(input, "path");
    // One that leads out of the workspace is refused as every file outside it is (KHP A29).
    if leads_out(&path) {
        return Err(KitError::NotAllowed(format!("`{path}` is outside the workspace")).into());
    }
    if path.split(['/', '\\']).any(|part| matches!(part, "." | "..")) {
        return Err(KitToolError::invalid(format!(
            "`path` is the file's path from the workspace folder, with no `.` or `..` part, not `{path}`. Nothing was run."
        )));
    }
    let Some(spec) = specs_of(kit).into_iter().find(|spec| spec.name == tool_name(kit, action)) else { return Ok(()) };
    let wrong = input
        .as_object()
        .into_iter()
        .flatten()
        .find(|(name, value)| spec.input_schema["properties"][name.as_str()]["type"] == "boolean" && !value.is_boolean() && !given::empty(value));
    match wrong {
        Some((name, value)) => Err(KitToolError::invalid(format!("`{name}` is `true` or `false` (a JSON boolean), not {value}. Nothing was run."))),
        None => Ok(()),
    }
}

/// The capability of an editor whose `ai/run` honours a step's `as` and a later step's `$name` as
/// the headless run does (Kit UI protocol, `@kition/sdk/editor`).
const STEP_NAMES: &str = "step-names";

/// A run that names its steps (`as`) on a document open in its editor: the steps' names are checked
/// as on the headless path, and the editor that lists `step-names` puts each named step's id into
/// the later steps itself. Another editor runs every step in one request, so the server cannot put
/// an earlier step's id into a later one: refused, never run with `$name` left in. So is a Motion
/// run that also has a step the server runs natively, which the editor never sees.
fn refuse_names_in_editor(
    kit: &KitDefinition,
    document: &LiveDocument,
    steps: &[Value],
    target: Option<&Value>,
    path: &str,
) -> Result<(), KitToolError> {
    // A name's refusal, or an earlier step's own one (C7).
    if let Err(named) = context::step_names(steps) {
        let earlier = named.index.and_then(|index| context::refusal_before(kit, steps, target, index));
        return Err(earlier.unwrap_or(named));
    }
    if !context::names_steps(steps) {
        return Ok(());
    }
    let native = kit.id == "kit.motion" && steps.iter().any(|step| media::native(step["command"].as_str().unwrap_or_default()));
    if document.can(STEP_NAMES) && !native {
        return Ok(());
    }
    let editor = short(kit);
    Err(KitToolError::new(
        ErrorCode::Unsupported,
        format!(
            "a step's `as` (and `$name` in a later step) cannot be honoured while `{path}` is open in its {editor} editor: the editor runs all steps at once. Nothing was run. Run the steps that create objects first and use the ids their answer gives in the next call."
        ),
    ))
}

/// The steps of a run in an editor that takes a call context (capability `context`, C3b), planned
/// as on the headless path ([`context::plan_for`]): `on` written into the command's targets or
/// made the selection, the part from `at.part` or the run's `target` (a step's `at.time` is
/// refused: a time is the command's own parameter, in seconds). Each goes to the editor as
/// `{command, params, context?}`; the editor sets `context` in the agent's own editor state, so
/// the person's selection and part do not move. What the commands act on
/// comes from the editor's command list (their schemas' `x-khp-role` and `x-khp-reads`).
async fn live_steps(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    steps: &[Value],
    target: Option<&Value>,
) -> Result<Vec<Value>, KitToolError> {
    let acts = if context::any_on(steps) {
        context::with_id_forms(live_acts(kits, document).await?, kits.described(kit.id).as_ref())
    } else {
        Default::default()
    };
    let planned = context::plan_for(kit, steps, target, &acts, true)?;
    Ok(planned
        .into_iter()
        .map(|step| {
            let mut sent = json!({ "command": step.command, "params": step.params });
            if let Some(set) = step.set {
                sent["context"] = Value::Object(set);
            }
            // The editor that names steps (`step-names`) binds the name itself.
            if let Some(name) = step.name {
                sent["as"] = Value::String(name);
            }
            sent
        })
        .collect())
}

/// What each command of the open editor acts on ([`context::Acts`]), from its command list: the
/// Kit UI protocol's `ai/commands` gives each command's parameter schema as `schema`.
/// The steps of a run on `document`, open in an editor that takes no call context: the context
/// they name that needs none taken in (`context::in_editor`), any other refused. The editor's
/// commands are read only for a run that names a context; an editor that does not list them
/// gets the refusal.
async fn editor_steps(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    input: &Value,
    steps: &[Value],
    path: &str,
) -> Result<Vec<Value>, KitToolError> {
    // Each step's `params` is an object when given (S3), checked here as the planned paths check it:
    // this editor gets the steps as given.
    let own = context::refuse_params(steps);
    let taken = match context::refuse_in_editor(input, steps, path, short(kit)) {
        Ok(()) => Ok(steps.to_vec()),
        Err(refused) => match live_acts(kits, document).await {
            Ok(acts) if !acts.is_empty() => context::in_editor(input, steps, &acts, path, short(kit)),
            _ => Err(refused),
        },
    };
    match (own, taken) {
        (Err(own), Err(refused)) => Err(context::earliest(vec![own, refused]).unwrap_or_else(|| KitToolError::invalid("refused"))),
        (Err(own), Ok(_)) => Err(own),
        (Ok(()), taken) => taken,
    }
}

/// The steps of a run on the open `document`, the files they read checked ([`refuse_files`]) and
/// named as the document names them ([`files`]). The editor's commands are read only for a run that
/// may name a file.
async fn files_in_editor(kits: &KitManager, document: &LiveDocument, steps: &[Value]) -> Result<(Vec<Value>, files::Placed), KitToolError> {
    let (mut steps, mut placed) = (steps.to_vec(), files::Placed::default());
    if context::any_path(&steps) {
        let acts = live_acts(kits, document).await?;
        refuse_files(kits, &acts, &files::named(&steps, "command"))?;
        placed.calls(kits, &acts, &document.path, "command", &mut steps);
    }
    Ok((steps, placed))
}

async fn live_acts(kits: &KitManager, document: &LiveDocument) -> Result<std::collections::HashMap<String, context::Acts>, KitToolError> {
    let answer = kits.bridge().call(document, "commands", json!({ "query": "" })).await?;
    Ok(answer["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|command| Some((command["id"].as_str()?.to_owned(), context::Acts::of(command.get("schema").unwrap_or(&Value::Null)))))
        .collect())
}

/// A failed run in the file's open editor, answered as a headless one (KHP A53, C3b): the editor
/// undid the steps before the failing one in the agent's undo scope and says so in its error's
/// `data` (`completed`, `rolledBack`, `editedMeanwhile`), which become the error's output with
/// `saved: false` (`saved: null` with `savedUnknown` when the save failed and the file may hold the
/// steps), and the failing step (`step`) its `index`. A step another session's lease
/// refused keeps the steps before it (Kit UI protocol section 7b), and an editor that says nothing
/// of them (one of `steps` steps) is said to have said nothing: the answer never claims a rollback
/// it was not told of.
fn live_run_failure(kit: &KitDefinition, steps: usize, failure: BridgeFailure) -> KitToolError {
    let data = failure.data.clone().unwrap_or(Value::Null);
    let step = data.get("step").and_then(Value::as_u64).and_then(|step| usize::try_from(step).ok());
    let mut error = KitToolError::from(failure).context(&format!("in the open {} editor: ", short(kit)));
    if error.index.is_none() {
        error = error.at(step);
    }
    let told = |key: &str| data.get(key).filter(|value| value.is_array()).cloned();
    match (told("completed"), told("rolledBack")) {
        (None, None) => {
            match step {
                Some(0) => {}
                None if steps < 2 => {}
                None => error.message.push_str(
                    " The editor did not say whether the step(s) before it were rolled back: they may stay in the document; inspect it before going on.",
                ),
                Some(before) if data["reason"] == "held" => error.message.push_str(&format!(
                    " A step refused for another session's lease runs nothing, and the {before} step(s) before it stay in the document (not rolled back): undo them (`edit.undo`) or keep them."
                )),
                Some(before) => error.message.push_str(&format!(
                    " The editor did not say whether the step(s) before it ({before}) were rolled back: they may stay in the document; inspect it before going on."
                )),
            }
            error
        }
        (completed, rolled_back) => {
            let mut output = json!({ "completed": completed.unwrap_or_else(|| json!([])) });
            lean_completed(&mut output);
            if let Some(mut rolled_back) = rolled_back {
                let mut lean = json!({ "completed": rolled_back.take() });
                lean_completed(&mut lean);
                output["rolledBack"] = lean["completed"].take();
            }
            if data["editedMeanwhile"] == true {
                output["editedMeanwhile"] = Value::Bool(true);
            }
            // The steps ran and the save failed after it may have written the file: whether the file
            // holds them is not known, and calling again would run them twice.
            if data["savedUnknown"] == true {
                output["saved"] = Value::Null;
                output["savedUnknown"] = Value::Bool(true);
                error.retryable = false;
            } else {
                output["saved"] = Value::Bool(false);
            }
            error.with_output(output)
        }
    }
}

/// A run's `view` (what its after-picture shows, as the inspect tool's `target` names it), as the
/// render command's request; `None` without one. Only a kit with a render command draws a view:
/// another kit's after-picture is the whole document, and a `view` for it is `unsupported`, as is
/// one for a draft (its preview is the whole draft).
fn run_view(kit: &KitDefinition, input: &Value) -> Result<Option<Value>, KitToolError> {
    let Some(view) = input.get("view").filter(|view| !view.is_null()) else { return Ok(None) };
    if !view.is_object() {
        return Err(KitToolError::invalid(format!(
            "`view` is {view}: what the preview shows, an object as the inspect tool's `target` (for example {{\"time\": 3}})"
        )));
    }
    let inspect = tool_name(kit, Action::Inspect);
    if kit.agent.render.is_none() {
        return Err(KitToolError::new(
            ErrorCode::Unsupported,
            format!(
                "{} has no render command (`agent.render` in its kit.json), so a run's preview is the whole document: nothing was run. Leave `view` out, or call {inspect} with `target` and `preview` after the run.",
                short(kit)
            ),
        ));
    }
    Ok(Some(json!({ "target": view })))
}

/// Sets what a planned step acts in and on before it runs ([`context::set`]), or goes to its
/// part through the kit's `slide.go` or `page.go` when the kit has no editor-state hooks.
async fn prepare(kits: &KitManager, view: &DocumentView, step: &context::Planned, path: &str) -> Result<(), KitToolError> {
    if let Some(part) = &step.go {
        let input = json!({ "target": part });
        resolve_part(kits, view, &input)
            .await?
            .ok_or_else(|| KitToolError::invalid(format!("cannot go to that part of `{path}` (the kit has no slide.go or page.go)")))?;
    }
    context::set(kits, view.kit_id, &view.document_id, step).await
}

/// The document a run or a batch starts from: whether it held unsaved edits (or comments a save did not
/// keep), and then its version (`model.version`; none when the kit has no object model); when it held
/// none, its file's SHA-256 (`None`: it did not read, or the document held unsaved edits), and the
/// document as the kit held it (`None`: unknown).
///
/// A failed run puts the document back as it was (KHP A53) by undoing the run's steps. One that had no
/// unsaved edits and is not clean after that is reopened from its file. One with unsaved edits is put
/// back by undo alone, which its version checks; so is one whose comments a save did not keep, since
/// its file and what is stored do not hold them.
struct Was {
    dirty: bool,
    version: Option<String>,
    file: Option<String>,
    incarnation: Option<crate::document_data::Incarnation>,
}

impl Was {
    /// The document `view` of the file `path`, as it is now.
    async fn of(kits: &KitManager, path: &str, view: &DocumentView) -> Self {
        let dirty = view.dirty || kits.held_data().pending(&view.document_id);
        Self {
            dirty,
            version: if dirty { document_version(kits, view).await } else { None },
            file: if dirty { None } else { kits.file_sha256(path).await },
            incarnation: kits.current_incarnation(&view.document_id).await,
        }
    }

    /// Whether `view` is still that document, in the same kit process: a kit that stopped opens the
    /// file again under the same id.
    async fn is_still(&self, kits: &KitManager, view: &DocumentView) -> bool {
        self.incarnation.is_some() && kits.current_incarnation(&view.document_id).await == self.incarnation
    }
}

/// The document's version (`model.version`), when the kit can say it.
async fn document_version(kits: &KitManager, view: &DocumentView) -> Option<String> {
    let answer = kits.model(Caller::Agent, view.kit_id, &view.document_id, "model.version", Map::new()).await.ok()?;
    answer["version"].as_str().map(str::to_owned)
}

/// How far a failed run's document was put back.
enum Restored {
    /// As it was before the call, as verified.
    Back(DocumentView),
    /// Closed without saving (so its file and nothing else is the document), then not opened again.
    Discarded(String),
    /// Not put back at all: every step stays.
    Kept(String),
    /// Put back in part, or not to the state before the call, as verified: which steps stay is
    /// not known.
    NotBack(String, DocumentView),
    /// Undone, but whether it is as before the call could not be verified.
    Unknown(String, DocumentView),
    /// Whether the steps stay is not known, and the document could not be read (or was replaced
    /// since the call began).
    Lost(String),
}

/// A failed `<prefix>_run` is atomic (KHP A53): the session's document is put back as it was before
/// the call and nothing is saved. The error lists the steps that ran before the failure as
/// `rolledBack`, with `completed` empty, only when that was verified. When the document cannot be
/// put back at all it says so, and the steps that stay are `completed`; when it was put back only in
/// part, or not to the state before the call, or that could not be verified, it says which and
/// lists none of them as either. Either way the kit's editor state is then put back as `saved` (on
/// the reopened document when the document was reopened).
async fn rolled_back(
    kits: &KitManager,
    path: &str,
    view: &DocumentView,
    was: &Was,
    done: Vec<Value>,
    saved: &context::Saved,
    failure: KitToolError,
) -> KitToolError {
    let restored = restore(kits, path, view, was, &done).await;
    let noted = match &restored {
        Restored::Back(now) | Restored::NotBack(_, now) | Restored::Unknown(_, now) => {
            context::restore_noted(kits, now.kit_id, &now.document_id, saved).await.unwrap_or_default()
        }
        Restored::Kept(_) => context::restore_noted(kits, view.kit_id, &view.document_id, saved).await.unwrap_or_default(),
        Restored::Discarded(_) | Restored::Lost(_) => String::new(),
    };
    let mut failure = with_rollback(failure, path, done, &restored, view);
    failure.message.push_str(&noted);
    failure
}

/// `failure` with what [`rollback_report`] says. Steps that ran and were not verified taken back may
/// still be in the document, so the call is not to be made again (they would run twice), and one that
/// was cancelled answers as failed: `cancelled` says that nothing of the call is left.
fn with_rollback(mut failure: KitToolError, path: &str, done: Vec<Value>, restored: &Restored, view: &DocumentView) -> KitToolError {
    let gone = done.is_empty() || matches!(restored, Restored::Back(_) | Restored::Discarded(_));
    failure.retryable &= gone;
    if !gone {
        failure = not_undone(failure);
    }
    let (told, output) = rollback_report(path, done, restored, view);
    failure.message.push_str(&told);
    failure.with_output(output)
}

/// `failure` of a call that left something in the document.
fn not_undone(failure: KitToolError) -> KitToolError {
    if failure.code == ErrorCode::Cancelled { KitToolError { code: ErrorCode::Failed, ..failure } } else { failure }
}

/// Takes a batch that ran back from the document of `view`, now `now`, as its call was cancelled
/// (`failure`): the kit made one undo step of it, which goes as a failed run's steps do.
async fn batch_back(kits: &KitManager, path: &str, view: &DocumentView, was: &Was, now: &DocumentView, failure: KitToolError) -> KitToolError {
    // A batch that changed nothing left no step: an undo would take an earlier one.
    let changed = if was.dirty { unchanged_since(kits, now, was.version.as_deref()).await != Verified::Back } else { now.dirty };
    let done = if changed { vec![step_entry("batch", true, None)] } else { Vec::new() };
    let restored = restore(kits, path, view, was, &done).await;
    with_rollback(failure, path, done, &restored, view)
}

/// What a failed run's error says of the steps before the failing one, and its output: `rolledBack`
/// when the document was verified to be put back (or was discarded), `completed` when none of them
/// was taken back, neither when which of them stay is not known.
fn rollback_report(path: &str, done: Vec<Value>, restored: &Restored, view: &DocumentView) -> (String, Value) {
    let ran = done.len();
    match restored {
        Restored::Back(now) => {
            let told = if done.is_empty() {
                String::new()
            } else {
                format!(" The {ran} step(s) before it were rolled back: `{path}` is as it was before the call, and nothing was saved.")
            };
            (told, json!({ "completed": [], "rolledBack": done, "saved": false, "document": document_summary_json(now) }))
        }
        Restored::Discarded(reason) => (
            format!(
                " The {ran} step(s) before it were rolled back: the document was closed without saving, so `{path}` is its file as it was before the call, but opening it again failed ({reason}): open it again before going on."
            ),
            json!({ "completed": [], "rolledBack": done, "saved": false, "closed": true }),
        ),
        Restored::Kept(reason) => (
            format!(
                " The {ran} step(s) before it could not be rolled back ({reason}): they stay in `{path}`, unsaved; undo them (`edit.undo`) or save to keep them."
            ),
            json!({ "completed": done, "saved": false, "document": document_summary_json(view) }),
        ),
        Restored::NotBack(reason, now) => (
            format!(
                " The {ran} step(s) before it were not all rolled back ({reason}): `{path}` is not as it was before the call, which of them stay is not known, and nothing was saved. Inspect the document before going on."
            ),
            json!({ "saved": false, "document": document_summary_json(now) }),
        ),
        Restored::Unknown(reason, now) => (
            format!(
                " Whether the {ran} step(s) before it were rolled back is not known ({reason}): which of them stay in `{path}` is not known, and nothing was saved. Inspect the document before going on."
            ),
            json!({ "saved": false, "document": document_summary_json(now) }),
        ),
        Restored::Lost(reason) => (
            format!(
                " Whether the {ran} step(s) before it stay in `{path}` is not known ({reason}), and nothing was saved. Open and inspect the document before going on."
            ),
            json!({ "saved": false }),
        ),
    }
}

/// The steps stay in the document (no undo was made): only while the document is the one the call
/// began on (the kit's process and its document unchanged); otherwise whether they stay is not
/// known.
async fn kept_or_lost(kits: &KitManager, view: &DocumentView, was: &Was, reason: String) -> Restored {
    let same = was.is_still(kits, view).await;
    no_undo_outcome(Some(reason), view.clone(), same)
}

/// A run on a document with unsaved edits after which no undo was made (`stopped` says why; `None`:
/// no step changed it): nothing to take back, or every step stays when the document is still the
/// one the call began on (`same_document`), or whether they stay is not known.
fn no_undo_outcome(stopped: Option<String>, now: DocumentView, same_document: bool) -> Restored {
    match stopped {
        None => Restored::Back(now),
        Some(reason) if same_document => Restored::Kept(reason),
        Some(reason) => Restored::Lost(format!("{reason}; the document is not the one the call began on (its kit stopped or opened it again)")),
    }
}

/// A document that was clean is back when it is clean again and its file is the one the call began
/// on; when the file changed (or does not read), whether the steps are gone is not known.
async fn clean_back(kits: &KitManager, path: &str, was: &Was, latest: DocumentView) -> Restored {
    if was.file.is_some() && kits.file_sha256(path).await == was.file {
        Restored::Back(latest)
    } else {
        Restored::Unknown(format!("`{path}` is not the file the call began on"), latest)
    }
}

/// Puts the headless document of a failed run back as it was before the call by undoing each
/// step that changed it, in the agent's undo scope, so the undo history of earlier calls stays
/// (KHP A53: the session's document is as it was). A document that had no unsaved edits and is
/// not clean after the undo (or cannot be undone) is closed without saving and opened again from
/// its file, which loses its undo history but never its file. One that had unsaved edits is put
/// back only as far as its version before the call shows (`model.changes` since it): after every
/// undo, or after some of them, the state the undo left is checked, and without a version to check
/// it by, whether it is back is not known.
async fn restore(kits: &KitManager, path: &str, view: &DocumentView, was: &Was, done: &[Value]) -> Restored {
    let now = match kits.document(Caller::Agent, view.kit_id, &view.document_id).await {
        Ok(now) => now,
        // Not read: a failure (a timeout that ended the kit) may have taken the steps with it.
        Err(error) => return Restored::Lost(format!("the document could not be read: {error}")),
    };
    let changed = done.iter().filter(|step| step.get("changed") != Some(&Value::Bool(false))).count();
    if !was.dirty && !now.dirty && changed == 0 {
        return clean_back(kits, path, was, now).await;
    }
    // A host's system steps are in no undo history: a document that was clean is read again from
    // its file; one with unsaved edits keeps the steps (undoing the agents' scope would take
    // another's edit).
    let undone = if current_system().is_some() {
        Undone { made: 0, stopped: Some("a system write is in no undo history".to_owned()), now: Some(now.clone()) }
    } else {
        undo_steps(kits, view, was, now.clone(), done, changed).await
    };
    if was.dirty {
        if undone.made == 0 {
            let same = was.is_still(kits, view).await;
            return no_undo_outcome(undone.stopped, undone.now.unwrap_or(now), same);
        }
        return verified_outcome(kits, view, was, changed, undone).await;
    }
    // Every undo made: back when the document is clean (read again when the last undo's read
    // failed).
    if undone.stopped.is_none() {
        let latest = match &undone.now {
            Some(latest) => Some(latest.clone()),
            None => kits.document(Caller::Agent, view.kit_id, &view.document_id).await.ok(),
        };
        if let Some(latest) = latest.filter(|latest| !latest.dirty) {
            return clean_back(kits, path, was, latest).await;
        }
    }
    if let Err(error) = kits.close(view.kit_id, &view.document_id, true).await {
        if undone.made == 0 {
            return kept_or_lost(kits, view, was, error.to_string()).await;
        }
        let latest = undone.now.unwrap_or_else(|| now.clone());
        return Restored::Unknown(format!("{} of the {changed} undo(s) were made, then closing the document failed: {error}", undone.made), latest);
    }
    match kits.open(Caller::Agent, path).await {
        Ok(now) => clean_back(kits, path, was, now).await,
        Err(error) => Restored::Discarded(error.to_string()),
    }
}

/// The outcome of undoing some or all of a run's `changed` steps on a document with unsaved edits:
/// the state the undos left (read again when the last undo's read failed) checked against the
/// document's version before the call.
async fn verified_outcome(kits: &KitManager, view: &DocumentView, was: &Was, changed: usize, undone: Undone) -> Restored {
    let latest = match undone.now {
        Some(latest) => Some(latest),
        None => kits.document(Caller::Agent, view.kit_id, &view.document_id).await.ok(),
    };
    let verified = match &latest {
        Some(latest) => unchanged_since(kits, latest, was.version.as_deref()).await,
        None => Verified::Unknown("the document could not be read after the undo".to_owned()),
    };
    undone_outcome(view, changed, undone.made, undone.stopped, latest, verified)
}

/// What verifying a document against its version before the call found.
#[derive(Debug, PartialEq)]
enum Verified {
    /// `model.changes` since that version answered a valid, empty change set.
    Back,
    /// It answered changes: the document differs.
    Differs,
    /// No version, the kit could not say, or its answer was not a change set: why.
    Unknown(String),
}

/// What undoing the `changed` steps of a run on a document with unsaved edits did, `made` undos
/// made (one at least; `stopped` says why the rest were not) leaving `latest`: put it back only when
/// that state was verified to be the one before the call; not back when it differs; otherwise not
/// known.
fn undone_outcome(
    view: &DocumentView,
    changed: usize,
    made: usize,
    stopped: Option<String>,
    latest: Option<DocumentView>,
    verified: Verified,
) -> Restored {
    let latest = latest.unwrap_or_else(|| view.clone());
    let undid = match &stopped {
        Some(reason) => format!("{made} of the {changed} undo(s) were made, then {reason}"),
        None => format!("undoing {changed} step(s)"),
    };
    match verified {
        Verified::Back => Restored::Back(latest),
        Verified::Differs => Restored::NotBack(format!("{undid} did not return the document to its state before the call"), latest),
        Verified::Unknown(why) => Restored::Unknown(format!("{undid}; {why}"), latest),
    }
}

/// Whether the document `now` is as it was at `version`: `model.changes` since it answers a change
/// set whose lists are all there and empty. Anything else that is a change set differs; no version,
/// a failed request, history that does not reach back (`changes: null`) or an answer that is not a
/// change set cannot say.
async fn unchanged_since(kits: &KitManager, now: &DocumentView, version: Option<&str>) -> Verified {
    let Some(version) = version else {
        return Verified::Unknown("the kit gave no version of the document before the call to check it by".to_owned());
    };
    let params = Map::from_iter([("since".to_owned(), json!(version))]);
    let answer = match kits.model(Caller::Agent, now.kit_id, &now.document_id, "model.changes", params).await {
        Ok(answer) => answer,
        Err(error) => return Verified::Unknown(format!("its changes since the call could not be read: {error}")),
    };
    change_set_verdict(&answer)
}

/// [`unchanged_since`] for `model.changes`' answer.
fn change_set_verdict(answer: &Value) -> Verified {
    let Some(changes) = answer.get("changes").and_then(Value::as_object) else {
        let why = answer.get("unavailable").and_then(Value::as_str).unwrap_or("the kit answered no change set");
        return Verified::Unknown(format!("its changes since the call could not be read: {why}"));
    };
    let lists = ["created", "changed", "moved", "deleted"];
    let Some(lengths) = lists.iter().map(|list| changes.get(*list).and_then(Value::as_array).map(Vec::len)).collect::<Option<Vec<usize>>>() else {
        return Verified::Unknown("its changes since the call were not a change set".to_owned());
    };
    // Another member of a change set is a list or a map (`texts`, `unnamed`, `renumbered`); one that
    // is neither is not a change set this host reads, so it cannot say the document is back.
    if changes.iter().any(|(member, value)| !lists.contains(&member.as_str()) && !value.is_array() && !value.is_object()) {
        return Verified::Unknown("its changes since the call were not a change set".to_owned());
    }
    let more = changes.iter().any(|(member, value)| {
        !lists.contains(&member.as_str())
            && match value {
                Value::Array(items) => !items.is_empty(),
                Value::Object(members) => !members.is_empty(),
                _ => false,
            }
    });
    if lengths.iter().all(|length| *length == 0) && !more { Verified::Back } else { Verified::Differs }
}

/// How far [`undo_steps`] went: the undos made (an undo that ran counts, also when the document
/// could not be read after it), why it stopped before all of them (`None`: it made all), and the
/// document after the last undo when it was read.
struct Undone {
    made: usize,
    stopped: Option<String>,
    now: Option<DocumentView>,
}

/// Undoes the `changed` steps of `done` that changed the document, in the agent's undo scope. After
/// each undo it stops as soon as the document is as it was before the call (clean again when it was
/// clean; its changes since the version before the call verified empty when it had unsaved edits): a
/// kit that groups edits takes back more than one step in an undo, and one undo more would take back
/// an edit of an earlier call.
async fn undo_steps(kits: &KitManager, view: &DocumentView, was: &Was, now: DocumentView, done: &[Value], changed: usize) -> Undone {
    if done.iter().any(|step| matches!(step["command"].as_str(), Some("edit.undo" | "edit.redo"))) {
        return Undone { made: 0, stopped: Some("the steps undid or redid edits themselves".into()), now: Some(now) };
    }
    // The document after the last undo, `None` when it could not be read after it.
    let mut now = Some(now);
    for made in 0..changed {
        let mut params = Map::new();
        params.insert("scope".into(), Value::String("agent".into()));
        let document = match kits.execute_checked(Caller::Agent, Origin::Agent, None, view.kit_id, &view.document_id, "edit.undo", params).await {
            Err(ExecuteFailure::NotExecuted(error)) => return Undone { made, stopped: Some(error.to_string()), now },
            Err(ExecuteFailure::Unread { changed: false, error, .. }) => {
                return Undone { made, stopped: Some(format!("the kit had nothing more to undo ({error})")), now: None };
            }
            // The undo ran and counts. The document is read again before another one: this one may
            // have taken every step back.
            Err(ExecuteFailure::Unread { error, .. }) => match kits.document(Caller::Agent, view.kit_id, &view.document_id).await {
                Ok(document) => Some(document),
                Err(_) => return Undone { made: made + 1, stopped: Some(format!("the document could not be read ({error})")), now: None },
            },
            Ok(undone) if !undone.changed => {
                return Undone { made, stopped: Some("the kit had nothing more to undo".into()), now };
            }
            Ok(undone) => undone.document,
        };
        let Some(document) = document else {
            return Undone { made: made + 1, stopped: Some("the document was closed while undoing".into()), now: None };
        };
        let restored = if was.dirty {
            made + 1 < changed && was.version.is_some() && unchanged_since(kits, &document, was.version.as_deref()).await == Verified::Back
        } else {
            !document.dirty
        };
        now = Some(document);
        if restored {
            return Undone { made: made + 1, stopped: None, now };
        }
    }
    Undone { made: changed, stopped: None, now }
}

/// A command's parameter schema as `<prefix>_commands` lists it: the schema itself (KHP A5), without
/// what repeats it. The top-level `description` is the kit's notation of the same parameters, kept
/// only for what the schema cannot say, the result after `→` (`returns`); a property description
/// that names nothing beyond its type (`an id`, `[shape id]`, the key's own name) goes.
fn lean_params(params: &Value) -> Value {
    let mut schema = params.clone();
    let Some(object) = schema.as_object_mut() else {
        return schema;
    };
    let has_properties = object.get("properties").and_then(Value::as_object).is_some_and(|properties| !properties.is_empty());
    if has_properties
        && let Some(Value::String(notation)) = object.remove("description")
        && let Some((_, returns)) = notation.split_once('→')
    {
        object.insert("returns".into(), Value::String(returns.trim().to_owned()));
    }
    if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
        for (key, property) in properties.iter_mut() {
            if let Some(property) = property.as_object_mut() {
                let generic = property.get("description").and_then(Value::as_str).is_some_and(|text| {
                    let text = text.trim().to_ascii_lowercase();
                    text == "an id"
                        || text == "[shape id]"
                        || text == "[..]"
                        || text == key.to_ascii_lowercase()
                        || text == format!("{} (no type given)", key.to_ascii_lowercase())
                });
                if generic {
                    property.remove("description");
                }
            }
        }
    }
    schema
}

/// What a call with `save: false` that left edits in the open document says: they are not lost,
/// and they are not kept out of the file either.
pub(crate) const UNSAVED_NOTE: &str = "Not saved yet: the changes stay in the open document, and are written to the file by the next call that saves (any run or batch without `save: false`), with its own, or when this session ends or the kit closes after a while unused. To drop them, undo them (`edit.undo`).";

/// The error of a step that did not run. It keeps the code it came with when that says what the
/// caller corrects (a command that does not exist, one it may not run, parameters the kit refused
/// and names in `data.errors`), or that the kit is not there. Any other is the command's own
/// failure, `command-failed` (KHP A18; [`KitToolError::of_command`]).
fn step_error(error: KitError) -> KitToolError {
    let mut failure = KitToolError::from(error).of_command();
    if !matches!(failure.code, ErrorCode::UnknownCommand | ErrorCode::NotAllowed | ErrorCode::InvalidParams | ErrorCode::Unavailable) {
        failure.code = ErrorCode::COMMAND_FAILED;
    }
    failure
}

/// A kit's refusal of step `index` (`command`) as one statement: `step 2 (`x`) failed: …`, or
/// for a refusal of its parameters `step 2 (`x`) has invalid parameters: …` without the prefixes
/// each layer adds (the protocol's `invalid command parameters: `, the engine's `invalid parameters
/// for `x`: `), ending in a full stop so what the run did next reads as its own sentence.
fn step_failed(index: usize, command: &str, mut failure: KitToolError) -> KitToolError {
    let own = format!("invalid parameters for `{command}`: ");
    let mut message = failure.message.trim();
    let mut parameters = false;
    for prefix in ["invalid command parameters: ", own.as_str(), "invalid: "] {
        if let Some(rest) = message.strip_prefix(prefix) {
            message = rest.trim_start();
            parameters = true;
        }
    }
    let stop = if message.ends_with(['.', '!', '?']) { "" } else { "." };
    failure.message = if parameters {
        format!("step {index} (`{command}`) has invalid parameters: {message}{stop}")
    } else {
        format!("step {index} (`{command}`) failed: {message}{stop}")
    };
    failure.at(Some(index))
}

/// The document's version before a named step (`as`) runs, for the objects it creates when its
/// result names none ([`named_created`]); `None` for a step without a name.
async fn named_version(kits: &KitManager, kit_id: &str, document_id: &str, step: &context::Planned) -> Option<String> {
    step.name.as_ref()?;
    let answer = kits.model(Caller::Agent, kit_id, document_id, "model.version", Map::new()).await.ok()?;
    answer["version"].as_str().map(str::to_owned)
}

/// The top-level objects a named step created (`model.changes` since `since`), read only when its
/// result names no id (`id`, or one of `ids`): `None` otherwise, or when the kit cannot say.
async fn named_created(
    kits: &KitManager,
    kit_id: &str,
    document_id: &str,
    step: &context::Planned,
    result: Option<&Value>,
    since: Option<&str>,
) -> Option<Vec<Value>> {
    step.name.as_ref()?;
    if result.is_some_and(|result| result.get("id").is_some_and(|id| !id.is_null()) || result["ids"].as_array().is_some_and(|ids| ids.len() == 1)) {
        return None;
    }
    let params = Map::from_iter([("since".to_owned(), json!(since?))]);
    let answer = kits.model(Caller::Agent, kit_id, document_id, "model.changes", params).await.ok()?;
    let created = answer["changes"]["created"].as_array()?;
    let ids: std::collections::BTreeSet<&str> = created.iter().filter_map(|item| item["id"].as_str()).collect();
    Some(
        created
            .iter()
            .filter(|item| item["at"]["parent"].as_str().is_none_or(|parent| !ids.contains(parent)))
            .filter_map(|item| item.get("id").cloned())
            .collect(),
    )
}

/// A step's entry with the name it was given (`as`), when it has one, and the id that name stands
/// for (`id`), when it stands for one object.
fn named_entry(mut entry: Value, step: &context::Planned, bound: &context::Bound) -> Value {
    if let Some(name) = &step.name {
        entry["as"] = json!(name);
        if let Some(id) = bound.id(name) {
            entry["id"] = id.clone();
        }
    }
    entry
}

/// One step of a `<prefix>_run` answer: its command, `changed: false` only when it changed nothing,
/// and its `result` only when it answered one. A step that changed the document and answered
/// nothing (most formatting) is `{command}`; a named step's entry adds `as` and, when the name
/// stands for one object, its `id` ([`named_entry`]).
fn step_entry(command: &str, changed: bool, result: Option<Value>) -> Value {
    let mut entry = json!({ "command": command });
    if !changed {
        entry["changed"] = Value::Bool(false);
    }
    if let Some(mut result) = result.filter(|result| !result.is_null()) {
        if let Some(mut cut) = shorten(&mut result, STEP_RESULT_LIMIT) {
            if forget_page_end(&mut result, &cut) {
                cut["hint"] = json!(format!(
                    "the answer was cut to fit: the first {shown} of the {total} items of this page. Where to read on is left out, as it would skip the others: ask again for at most that many (`limit`: {shown})",
                    shown = cut["shown"],
                    total = cut["total"]
                ));
            }
            entry["truncated"] = cut;
        }
        entry["result"] = result;
    }
    entry
}

/// Takes out of a page that was cut (`cut`, as [`shorten`] answers it) what it says of its end, which
/// holds only for the whole page: the place to read on (`next`, `nextOffset`) would skip the items cut
/// off, and `to` and `returned` count them as given. Answers whether there was any. A kit that sizes
/// its pages itself ([`kition_kit::paging`]) is never cut here.
fn forget_page_end(result: &mut Value, cut: &Value) -> bool {
    let Some(fields) = result.as_object_mut() else { return false };
    let whole = cut["total"].as_u64();
    let counted = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let ends = [
        ("next", fields.get("next").is_some_and(|next| next.is_u64() || next.as_str().is_some_and(counted) || next["params"]["cursor"].is_string())),
        ("nextOffset", fields.get("nextOffset").is_some_and(Value::is_u64)),
        ("returned", fields.get("returned").and_then(Value::as_u64).is_some_and(|returned| Some(returned) == whole)),
        (
            "to",
            fields
                .get("from")
                .and_then(Value::as_u64)
                .zip(fields.get("to").and_then(Value::as_u64))
                .is_some_and(|(from, to)| (to + 1).checked_sub(from) == whole),
        ),
    ];
    let mut any = false;
    for (name, _) in ends.iter().filter(|(_, found)| *found) {
        any |= fields.remove(*name).is_some();
    }
    any
}

/// Cuts the longest array in `value` (the value itself, or one of its fields) to the items that fit
/// in `limit` characters, and answers what was cut: `{field?, shown, total, hint}`. None when the
/// value fits, or holds no array to cut.
fn shorten(value: &mut Value, limit: usize) -> Option<Value> {
    if value.to_string().len() <= limit {
        return None;
    }
    let (field, items) = match value {
        Value::Array(items) => (None, items),
        Value::Object(fields) => {
            let key = fields.iter().filter(|(_, v)| v.is_array()).max_by_key(|(_, v)| v.to_string().len()).map(|(k, _)| k.clone())?;
            (Some(key.clone()), fields.get_mut(&key)?.as_array_mut()?)
        }
        _ => return None,
    };
    let total = items.len();
    let mut kept = 0;
    let mut used = 0;
    for item in items.iter() {
        let size = item.to_string().len() + 1;
        if used + size > limit && kept > 0 {
            break;
        }
        used += size;
        kept += 1;
    }
    if kept >= total {
        return None;
    }
    items.truncate(kept);
    let mut cut = json!({ "shown": kept, "total": total, "hint": "the answer was cut to fit; narrow it with the command's own parameters (a query, filter, or range)" });
    if let Some(field) = field {
        cut["field"] = Value::String(field);
    }
    Some(cut)
}

/// [`step_entry`] for the steps an open editor answered.
fn lean_completed(answer: &mut Value) {
    if let Some(steps) = answer.get_mut("completed").and_then(Value::as_array_mut) {
        for step in steps.iter_mut() {
            let command = step["command"].as_str().unwrap_or_default().to_owned();
            let changed = step["changed"].as_bool() != Some(false);
            let mut entry = step_entry(&command, changed, step.get("result").cloned());
            // A named step's name and the id it stands for, as the editor answered them.
            for key in ["as", "id"] {
                if let Some(value) = step.get(key).filter(|value| !value.is_null()) {
                    entry[key] = value.clone();
                }
            }
            *step = entry;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unified tools of kits that are all installed.
    fn unified_specs(on: &[&'static KitDefinition]) -> Vec<KitToolSpec> {
        super::unified_specs(on, offers_action)
    }

    /// A kit that answers its own `content` has it passed on: whole and with the formats named, cut
    /// where it is long and saying so, and one table or paragraph alone when the target names it.
    #[test]
    fn a_kit_s_own_content_is_listed_with_its_formats_and_cut_where_it_is_long() {
        let paragraph = |id: &str, text: &str, format: &str| json!({ "id": id, "kind": "paragraph", "text": text, "format": format });
        let row = |n: usize| json!({ "cells": [{ "paragraphs": [paragraph(&format!("para:c{n}"), "cell", "f2"), paragraph(&format!("para:d{n}"), "second", "f1")] }] });
        let mut blocks: Vec<Value> = (0..100).map(|n| paragraph(&format!("para:{n}"), "text", "f1")).collect();
        blocks[1] = paragraph("para:1", &"x".repeat(300), "f1");
        blocks[2] = json!({ "id": "table:1", "kind": "table", "rows": (0..50).map(row).collect::<Vec<_>>() });
        blocks[99]["format"] = json!("f9");
        let read = json!({
            "blocks": [],
            "content": {
                "paragraphs": blocks,
                "headers": [{ "paragraphs": [paragraph("para:h", "Head", "f3")] }],
                "page": { "margins": 1 },
                "pages": [[0, 2], [], [2, 89]],
                "formats": { "f1": 1, "f2": 2, "f3": 3, "f9": 9 },
            },
        });
        let content = |target: Value| read_content(read.clone(), Some(&target)).unwrap_or_default();

        let whole = content(Value::Null);
        assert_eq!((whole["paragraphs"].as_array().map(Vec::len), &whole["total"]), (Some(80), &json!(100)));
        assert_eq!(whole["more"], "paragraphs 0–79 of 100 shown; pass target {\"paragraphs\": [80, 99]} for the rest");
        assert_eq!((whole["paragraphs"][1]["text"].as_str().map(|t| t.chars().count()), &whole["paragraphs"][1]["length"]), (Some(201), &json!(300)));
        assert_eq!(whole["paragraphs"][2]["rows"].as_array().map(Vec::len), Some(40));
        assert_eq!(whole["paragraphs"][2]["more"], "rows 0–39 of 50 shown; pass target {\"id\": \"table:1\"} for the whole table");
        assert_eq!(whole["formats"], json!({ "f1": 1, "f2": 2, "f3": 3 }), "only the formats listed here");
        assert_eq!(whole["page"], json!({ "margins": 1 }));

        // However much there is, an answer stays a size a model reads in one go, and says where to
        // go on.
        let wide = |t: usize| {
            let cell = |r: usize, c: usize| json!({ "paragraphs": [paragraph(&format!("para:{t}-{r}-{c}"), &"y".repeat(150), "f1")] });
            json!({ "id": format!("table:{t}"), "kind": "table", "rows": (0..60).map(|r| json!({ "cells": (0..8).map(|c| cell(r, c)).collect::<Vec<_>>() })).collect::<Vec<_>>() })
        };
        let tables = json!({ "content": { "paragraphs": (0..30).map(wide).collect::<Vec<_>>(), "formats": { "f1": 1 } } });
        let many = read_content(tables, None).unwrap_or_default();
        let shown = many["paragraphs"].as_array().map_or(0, Vec::len);
        assert!((1..30).contains(&shown) && size_of(&many) < CONTENT_SIZE + 1_000, "{shown} tables in {} bytes", size_of(&many));
        assert_eq!(many["more"], format!("paragraphs 0–{} of 30 shown; pass target {{\"paragraphs\": [{shown}, 29]}} for the rest", shown - 1));
        assert!(many["paragraphs"][0]["more"].as_str().is_some_and(|more| more.contains("of 60 shown")), "{}", many["paragraphs"][0]["more"]);

        // Its headers and its formats count too, and what is not the document's is not sent with it.
        let look = |n: usize| json!({ "text": { "fontFamily": "F".repeat(400), "fontSize": n } });
        let chinese = json!({ "content": {
            "paragraphs": (0..60).map(|n| paragraph(&format!("para:{n}"), &"字".repeat(150), &format!("f{n}"))).collect::<Vec<_>>(),
            "headers": [{ "paragraphs": (0..60).map(|n| paragraph(&format!("para:h{n}"), &"h".repeat(150), "f0")).collect::<Vec<_>>() }],
            "formats": (0..60).map(|n| (format!("f{n}"), look(n))).collect::<Map<_, _>>(),
        } });
        let chinese = read_content(chinese, None).unwrap_or_default();
        let shown = chinese["paragraphs"].as_array().map_or(0, Vec::len);
        assert!((20..60).contains(&shown) && size_of(&chinese) < CONTENT_SIZE + 1_000, "{shown} paragraphs in {} bytes", size_of(&chinese));
        assert_eq!(chinese["formats"].as_object().map(Map::len), Some(shown));
        let mut answer = json!({ "details": { "blocks": [1], "pages": [{ "index": 0 }], "words": 3 } });
        with_content(&mut answer, chinese);
        assert_eq!(answer["details"], json!({ "words": 3 }));

        let rest = content(json!({ "paragraphs": [98, 99] }));
        assert_eq!(rest["paragraphs"].as_array().map(Vec::len), Some(2));
        assert_eq!(rest["formats"], json!({ "f1": 1, "f9": 9 }));
        assert!(rest.get("page").is_none() && rest.get("headers").is_none(), "{rest}");

        // A page alone: what is on it, a table that began on the page before too, and nothing of a
        // blank one.
        let page = content(json!({ "id": "page:1" }));
        assert_eq!(page["paragraphs"].as_array().map(Vec::len), Some(3));
        assert!(page.get("more").is_none() && page.get("page").is_none() && page.get("headers").is_none(), "{page}");
        let last = content(json!({ "id": "page:3" }));
        assert_eq!(
            (&last["paragraphs"][0]["id"], last["paragraphs"].as_array().map(Vec::len), last.get("more")),
            (&json!("table:1"), Some(88), None)
        );
        // One too long for an answer says how to read the rest of it, up to where the page ends.
        let long = json!({ "content": {
            "paragraphs": (0..200).map(|n| paragraph(&format!("para:{n}"), &"字".repeat(150), "f1")).collect::<Vec<_>>(),
            "pages": [[0, 9], [10, 180], [181, 199]],
            "formats": { "f1": 1 },
        } });
        let long = read_content(long, Some(&json!({ "id": "page:2" }))).unwrap_or_default();
        let next = 10 + long["paragraphs"].as_array().map_or(0, Vec::len);
        assert!((50..150).contains(&next), "{next}");
        assert_eq!(long["more"], format!("paragraphs 10–{} of 200 shown; pass target {{\"paragraphs\": [{next}, 180]}} for the rest", next - 1));
        let blank = content(json!({ "id": "page:2" }));
        assert_eq!((&blank["paragraphs"], blank.get("more")), (&json!([]), None));

        let table = content(json!({ "id": "table:1" }));
        assert_eq!(table["paragraphs"].as_array().map(Vec::len), Some(1));
        assert_eq!(table["paragraphs"][0]["rows"].as_array().map(Vec::len), Some(50), "named alone, a table is whole");
        for (id, text) in [("para:1", "x".repeat(300)), ("para:d7", "second".into()), ("para:h", "Head".into())] {
            let one = content(json!({ "id": id }));
            assert_eq!((one["paragraphs"].as_array().map(Vec::len), &one["paragraphs"][0]["text"]), (Some(1), &json!(text)), "{id}");
        }
    }

    #[test]
    fn inspect_continuations_respect_the_requested_end() {
        let blocks: Vec<_> = (0..202).map(|i| json!({"index": i, "text": "字".repeat(160)})).collect();
        let read = json!({"content": {"paragraphs": blocks, "pages": [[0, 0], [1, 200], [201, 201]], "formats": {}}});
        let mut target = json!({"id": "page:2"});
        let mut from = 1;
        while from <= 200 {
            let part = read_content(read.clone(), Some(&target)).unwrap_or_default();
            assert_eq!(part["total"], 202);
            let shown = part["paragraphs"].as_array().map_or(0, Vec::len);
            assert!(shown > 0);
            assert_eq!(part["paragraphs"][0]["index"], from);
            let next = from + shown;
            if next <= 200 {
                assert_eq!(part["more"], more_paragraphs(from, next, 201, 202));
                target = json!({"paragraphs": [next, 200]});
            } else {
                assert_eq!(next, 201);
                assert!(part.get("more").is_none());
            }
            from = next;
        }

        let plain = json!({"blocks": blocks});
        for doc in [plain, read] {
            let bounded = read_content(doc.clone(), Some(&json!({"paragraphs": [5, 5]}))).unwrap_or_default();
            assert_eq!(bounded["paragraphs"][0]["index"], 5);
            assert!(bounded.get("more").is_none());
            let open = read_content(doc, Some(&json!({"paragraphs": [5]}))).unwrap_or_default();
            assert!(open["more"].as_str().is_some_and(|hint| hint.ends_with(", 201]} for the rest")));
        }
    }

    /// Exercise the defaults using the same drawing commands as Slide, without its declarations
    /// of object-only text, colour variants and typed part ids.
    fn slide_with_defaults() -> &'static KitDefinition {
        let manifest = json!({
            "id": "kit.slide", "name": "Slide", "agent": {"prefix": "slide"},
            "formats": [{"id": "slide", "extensions": ["kslide"], "role": "edit"}]
        });
        KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
    }

    /// The Slide kit's catalogue (`tests/fixtures/catalogues/slide.json`) as the commands tool reads
    /// a kit's command list, with the shared values typed.
    fn slide_catalogue(slide: &KitDefinition) -> (Vec<Value>, std::collections::HashMap<String, std::collections::BTreeSet<String>>) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalogues/slide.json");
        let catalogue: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        let found = catalogue["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|command| {
                let mut entry = command.clone();
                entry["enabled"] = json!(true);
                entry["mutates"] = json!(true);
                entry["closest"] = json!(false);
                entry
            })
            .collect();
        with_shared_types(found, slide)
    }

    /// What a search answers stays small enough to read on every later request: 12 commands in the
    /// one-line notation with the types they name, in one line each, at most 6,000 characters;
    /// a command's id as the query (with `detail`) that command alone, its types one level deep,
    /// at most 12,000. A type is never a JSON Schema here, and nested types are named, not expanded.
    #[test]
    fn a_command_search_and_a_command_in_full_stay_within_their_budgets() {
        crate::definitions::fixture_kits();
        check_drawing_budget(slide_with_defaults());
        check_drawing_budget(kit("kit.slide"));
    }

    fn check_drawing_budget(slide: &KitDefinition) {
        let (found, used) = slide_catalogue(slide);
        let drawing = [
            "drawing.insert",
            "drawing.describe",
            "drawing.delete",
            "drawing.transform",
            "drawing.format",
            "drawing.text",
            "drawing.arrange",
            "drawing.reconnect",
            "drawing.connect",
            "drawing.group",
            "drawing.ungroup",
            "drawing.chart",
        ];
        let searched: Vec<Value> = drawing.iter().filter_map(|id| found.iter().find(|command| command["id"] == *id).cloned()).collect();
        assert_eq!(searched.len(), 12);
        let mut brief = listed_commands_with("drawing", searched, false);
        add_types(&mut brief, slide, &used);
        let size = brief.output.to_string().len();
        let parts: Vec<String> = brief.output["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|command| format!("{} {}", command["id"], command.to_string().len()))
            .chain(brief.output["types"].as_object().into_iter().flatten().map(|(name, line)| format!("{name} {}", line.to_string().len())))
            .collect();
        assert!(size <= 6_000, "a search of 12 commands answers {size} characters ({}): {}", parts.join(", "), brief.output);
        let line = brief.output["commands"][0]["params"].as_str().unwrap_or_default();
        if slide.agent.values.is_empty() {
            assert!(line.contains("fill?: office.Fill") && line.contains("text?: office.TextBody|string (plain text only)"), "{line}");
        } else {
            assert!(line.contains("fill?: office.Fill") && line.contains("text?: office.TextBody,") && !line.contains("plain text only"), "{line}");
        }
        let types = brief.output["types"].as_object().cloned().unwrap_or_default();
        let more = brief.output["typesMore"].as_str().unwrap_or_default();
        assert!(
            types.contains_key("office.Fill")
                && types.contains_key("office.TextBody")
                && (types.contains_key("kdm.Color") || more.contains("kdm.Color")),
            "the types the lines name, and those their lines name, stated or named in `typesMore`: {types:?}"
        );
        assert!(types.values().all(|entry| entry["is"].is_string() && entry.get("anyOf").is_none()), "{types:?}");
        assert!(!types.contains_key("office.Run.Marks"), "a type no line names is not listed: {types:?}");
        assert!(brief.output["typesMore"].as_str().is_some_and(|more| more.contains("slide_query")), "{}", brief.output);

        let mut full = listed_commands_with("drawing.insert", found, true);
        add_types(&mut full, slide, &used);
        let size = full.output.to_string().len();
        assert_eq!(full.output["commands"].as_array().map(Vec::len), Some(1), "the command alone");
        assert!(size <= 12_000, "drawing.insert in full answers {size} characters");
        assert_eq!(full.output["commands"][0]["params"]["properties"]["fill"]["$ref"], "#/types/office.Fill");
        let types = full.output["types"].as_object().cloned().unwrap_or_default();
        assert!(
            types.contains_key("office.Paragraph") && types.contains_key("office.Run"),
            "one command's answer lists the paragraph and run one level deeper: {:?}",
            types.keys().collect::<Vec<_>>()
        );
        assert!(
            brief.output["typesMore"].as_str().is_some_and(|more| more.contains("office.Paragraph"))
                || brief.output["types"].get("office.Paragraph").is_some(),
            "{}",
            brief.output
        );
    }

    /// Every shared type an answer of `<prefix>_commands` names, in a command row or in a type
    /// line, is stated in that answer (its line under `types`) or named in `typesMore`, for one
    /// `drawing.*` command and for a search alike, within the budgets.
    #[test]
    fn every_type_an_answer_names_is_stated_or_named_in_types_more() {
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        let (found, used) = slide_catalogue(slide);
        let mut queries: Vec<String> =
            found.iter().filter_map(|command| command["id"].as_str()).filter(|id| id.starts_with("drawing.")).map(str::to_owned).collect();
        queries.extend(["chart", "table", "text"].map(str::to_owned));
        for query in queries {
            let mut answer = listed_commands_with(&query, found.clone(), false);
            add_types(&mut answer, slide, &used);
            let types = answer.output["types"].as_object().cloned().unwrap_or_default();
            let more = answer.output["typesMore"].as_str().unwrap_or_default().to_owned();
            let unstated: Vec<String> = shared::names_in(&answer.output.to_string())
                .into_iter()
                .filter(|name| !types.contains_key(name) && !more.contains(name.as_str()))
                .collect();
            assert!(unstated.is_empty(), "{query}: named and not stated: {unstated:?}");
            let one = answer.output["commands"].as_array().is_some_and(|commands| commands.len() == 1);
            let size = answer.output.to_string().len();
            assert!(size <= if one { COMMAND_BUDGET } else { SEARCH_BUDGET }, "{query}: {size} characters");
        }
        // A line spacing's every form is said where it is named, with what its number counts.
        let mut answer = listed_commands_with("drawing.text", found.clone(), false);
        add_types(&mut answer, slide, &used);
        let spacing = answer.output["types"]["office.Paragraph.Spacing"]["is"].as_str().unwrap_or_default().to_owned();
        assert!(spacing.contains("points") && spacing.contains("atLeast") && spacing.contains("Lines"), "{spacing}");
    }

    /// A chart's `text` is listed for writing as `office.Chart.TextMarks`, the four marks the
    /// operation takes, in `drawing.insert`'s `chart` and in `drawing.chart` alike, never as the
    /// stored `office.Chart.Text` (every run mark).
    #[test]
    fn a_charts_text_is_listed_with_the_four_marks_the_operation_takes() {
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalogues/slide.json");
        let catalogue: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        let mut commands: Vec<Value> = catalogue["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|command| command["id"] == "drawing.insert" || command["id"] == "drawing.chart")
            .cloned()
            .collect();
        assert_eq!(commands.len(), 2);
        // As Slide declares them: the chart's members, its `text` among them, and `drawing.chart`'s
        // `text`, each named `office.Chart.TextMarks` by `x-khp-type`.
        for command in &mut commands {
            command["enabled"] = json!(true);
            command["mutates"] = json!(true);
            command["closest"] = json!(false);
            if command["id"] == "drawing.insert" {
                command["params"]["properties"]["chart"] = json!({ "type": "object", "properties": { "kind": { "type": "string" }, "title": { "type": "string" }, "text": { "description": "all of its text", "x-khp-type": "office.Chart.TextMarks" } } });
            } else {
                command["params"]["properties"]["text"] = json!({ "description": "all of its text", "x-khp-type": "office.Chart.TextMarks" });
            }
        }
        let (found, used) = with_shared_types(commands, slide);
        let operation: std::collections::BTreeSet<&str> = kition_office_core::chart::CHART_TEXT_MEMBERS.into_iter().collect();
        for (id, at) in [("drawing.insert", "/params/properties/chart/properties/text"), ("drawing.chart", "/params/properties/text")] {
            let command = found.iter().find(|command| command["id"] == id).cloned().unwrap_or_default();
            let mut answer = listed_commands_with(id, found.clone(), true);
            add_types(&mut answer, slide, &used);
            // The member typed in place, or the chart typed whole and its line naming the type.
            let in_place = command.pointer(at).and_then(|text| text.get("$ref")) == Some(&json!("#/types/office.Chart.TextMarks"));
            let chart_line = answer.output["types"]["office.Chart.Described"]["is"].as_str().unwrap_or_default().to_owned();
            assert!(in_place || chart_line.contains("text?: office.Chart.TextMarks"), "{id}: {command} {chart_line}");
            let line = answer.output["types"]["office.Chart.TextMarks"]["is"].as_str().unwrap_or_default().to_owned();
            let listed: std::collections::BTreeSet<&str> =
                line.trim_matches(|c| c == '{' || c == '}').split(", ").filter_map(|member| member.split('?').next()).collect();
            assert_eq!(listed, operation, "{id}: {line}");
        }
        // A chart listed whole (`drawing.insert`'s `chart` as `office.Chart`) names the same type.
        let mut whole = std::collections::BTreeSet::new();
        whole.insert("office.Chart.Described".to_owned());
        let lines = shared::compact(&whole, &|_| None, true);
        let chart = lines["office.Chart.Described"]["is"].as_str().unwrap_or_default();
        assert!(chart.contains("text?: office.Chart.TextMarks"), "{chart}");
    }

    /// A chart listed for writing (`drawing.insert`'s `chart`, `drawing.chart`) is the written
    /// chart, `office.Chart.Described`: every member its lines list is one the operation takes, and
    /// the stored chart's further members (`titleFormat`, `chartArea`, `view3D`, `kept`) and the
    /// types they reach are not listed.
    #[test]
    fn a_chart_is_listed_for_writing_in_the_members_the_operation_takes() {
        use kition_office_core::chart::{AXIS_MEMBERS, CHART_MEMBERS, SERIES_MEMBERS};
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalogues/slide.json");
        let catalogue: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        let commands: Vec<Value> = catalogue["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|command| command["id"] == "drawing.insert" || command["id"] == "drawing.chart")
            .map(|command| {
                let mut command = command.clone();
                command["enabled"] = json!(true);
                command["mutates"] = json!(true);
                command["closest"] = json!(false);
                // As Slide declares them now: the chart's members by name, untyped.
                if command["id"] == "drawing.chart" {
                    command["params"]["properties"]["axes"] = json!({ "type": "array", "description": "the axes by id" });
                } else {
                    let members: serde_json::Map<String, Value> =
                        ["kind", "grouping", "title", "categories", "series", "legend", "labels", "axes", "text"]
                            .into_iter()
                            .map(|member| (member.to_owned(), json!({})))
                            .collect();
                    command["params"]["properties"]["chart"] = json!({ "type": "object", "properties": members });
                }
                command
            })
            .collect();
        let (found, used) = with_shared_types(commands, slide);
        // The top-level member names of a line of notation (`{a?: T, b: {c: U}}` → a, b).
        let members = |line: &str| -> std::collections::BTreeSet<String> {
            let inner = line.trim().strip_prefix('{').and_then(|rest| rest.strip_suffix('}')).unwrap_or_default();
            let (mut depth, mut start, mut names) = (0i32, 0usize, std::collections::BTreeSet::new());
            for (at, c) in inner.char_indices().chain(std::iter::once((inner.len(), ','))) {
                match c {
                    '{' | '[' | '(' => depth += 1,
                    '}' | ']' | ')' => depth -= 1,
                    ',' if depth == 0 => {
                        let name = inner[start..at].trim().split([':', '?']).next().unwrap_or_default().to_owned();
                        if !name.is_empty() {
                            names.insert(name);
                        }
                        start = at + 1;
                    }
                    _ => {}
                }
            }
            names
        };
        let set = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect::<std::collections::BTreeSet<String>>();
        for id in ["drawing.insert", "drawing.chart"] {
            let mut answer = listed_commands_with(id, found.clone(), true);
            add_types(&mut answer, slide, &used);
            let types = answer.output["types"].as_object().cloned().unwrap_or_default();
            let line = |name: &str| types.get(name).and_then(|entry| entry["is"].as_str()).map(str::to_owned);
            for stored in [
                "office.Chart",
                "office.Chart.Series",
                "office.Chart.Axis",
                "office.Chart.Text",
                "office.Chart.ElementFormat",
                "office.Chart.Area",
                "office.Chart.View3D",
                "office.Chart.Kept",
            ] {
                assert!(!types.contains_key(stored), "{id}: the stored `{stored}` is listed: {:?}", types.keys().collect::<Vec<_>>());
            }
            let written: [(&str, Vec<&str>); 3] = [
                ("office.Chart.Described", CHART_MEMBERS.into_iter().filter(|member| *member != "seriesFormat").collect()),
                ("office.Chart.Described.Series", SERIES_MEMBERS.to_vec()),
                ("office.Chart.Described.Axis", AXIS_MEMBERS.to_vec()),
            ];
            for (name, taken) in written {
                // `drawing.chart` lists its members as the kit declares them; a written type it
                // names is stated whole.
                let Some(line) = line(name) else {
                    assert!(id == "drawing.chart", "{id}: `{name}` is not stated: {:?}", types.keys().collect::<Vec<_>>());
                    continue;
                };
                assert_eq!(members(&line), set(&taken), "{id}: `{name}` lists what the operation takes: {line}");
            }
        }
        // What the written chart lists is taken: its example goes through `drawing.insert`, and
        // describe → insert gives the same chart.
        let example: Value = shared::example("office.Chart.Described").unwrap_or_default();
        let op = kition_office_core::ops::DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": example }));
        let Ok(kition_office_core::ops::DrawingOp::Insert(inserted)) = op else { panic!("the example is taken: {op:?}") };
        let described = serde_json::to_value(inserted.chart.unwrap_or_default()).unwrap_or_default();
        assert!(members(&described.to_string().replace('"', "")).iter().all(|member| CHART_MEMBERS.contains(&member.as_str())), "{described}");
        let again = kition_office_core::ops::DrawingOp::parse("drawing.insert", &json!({ "kind": "chart", "chart": described }));
        assert!(again.is_ok(), "describe → insert: {again:?}");
    }

    /// A parameter of the shared drawing set that holds only with one object says so where an
    /// agent reads it: in the one-line form beside its type, and in the full form's description.
    #[test]
    fn a_frame_for_one_object_says_so_beside_its_type() {
        crate::definitions::fixture_kits();
        let (found, _) = slide_catalogue(kit("kit.slide"));
        let transform = found.iter().find(|command| command["id"] == "drawing.transform").cloned().unwrap_or_default();
        let others = found
            .iter()
            .filter(|command| ["drawing.transform", "drawing.format"].contains(&command["id"].as_str().unwrap_or_default()))
            .cloned()
            .collect();
        let brief = listed_commands_with("drawing", others, false);
        let row = brief.output["commands"].as_array().into_iter().flatten().find(|row| row["id"] == "drawing.transform").cloned().unwrap_or_default();
        let line = row["params"].as_str().unwrap_or_default();
        assert!(line.contains("frame?: office.Frame (with exactly one id)"), "{line}");
        let full = listed_commands_with("drawing.transform", vec![transform], true);
        let description = full.output["commands"][0]["params"]["properties"]["frame"]["description"].as_str().unwrap_or_default();
        assert!(description.contains("with exactly one id"), "{description}");
    }

    /// The answer for one command states each type it names in a full line: no member, word or
    /// alternative is hidden behind an elision (`…+13`, `{…}`); a type is stated whole or named.
    #[test]
    fn no_type_line_of_one_commands_answer_hides_a_member() {
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        let (found, used) = slide_catalogue(slide);
        let ids: Vec<String> =
            found.iter().filter_map(|command| command["id"].as_str()).filter(|id| used.contains_key(*id)).map(str::to_owned).collect();
        assert!(ids.iter().any(|id| id == "drawing.insert"), "{ids:?}");
        for id in ids {
            let mut answer = listed_commands_with(&id, found.clone(), true);
            add_types(&mut answer, slide, &used);
            assert_eq!(answer.output["commands"].as_array().map(Vec::len), Some(1), "{id}");
            let types = answer.output["types"].as_object().cloned().unwrap_or_default();
            for (name, line) in &types {
                let is = line["is"].as_str().unwrap_or_default();
                assert!(!is.contains('…'), "{id}: `{name}` hides members: {is}");
            }
            let size = answer.output.to_string().len();
            assert!(size <= COMMAND_BUDGET, "{id}: {size} characters");
        }
    }

    /// A command the kit declares a person's (`agent.editorOnly`) is never listed to an agent, and
    /// a run step or batch operation that names it is refused before anything runs, saying what an
    /// agent uses instead; other commands and other tools are untouched.
    #[test]
    fn a_persons_command_is_neither_listed_nor_run_for_an_agent() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kits/slide.json");
        let mut manifest: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        manifest["agent"]["editorOnly"] = json!({ "shape.insert": "drawing.insert {kind: \"shape\", frame}", "file.inspect": "slide_inspect" });
        let slide = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(editor_only(slide, "file.inspect"), Some("slide_inspect"));
        let commands = vec![
            json!({ "id": "shape.insert", "params": {} }),
            json!({ "id": "drawing.insert", "params": {} }),
            json!({ "id": "file.inspect", "params": {} }),
        ];
        let (listed, _) = with_shared_types(commands, slide);
        assert_eq!(listed.iter().map(|command| command["id"].clone()).collect::<Vec<_>>(), [json!("drawing.insert")]);
        let run = json!({ "steps": [{ "command": "drawing.insert" }, { "command": "shape.insert", "params": {} }] });
        let refused = refuse_editor_only(slide, Action::Run, &run).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!((refused.code, refused.index), (ErrorCode::UnknownCommand, Some(1)));
        assert!(
            refused.message.contains("`shape.insert` is the editor's") && refused.message.contains("drawing.insert {kind"),
            "{}",
            refused.message
        );
        let batch = json!({ "ops": [{ "op": "set", "target": "x" }, { "op": "command", "id": "file.inspect" }] });
        assert_eq!(refuse_editor_only(slide, Action::Batch, &batch).err().map(|error| error.index), Some(Some(1)));
        assert!(refuse_editor_only(slide, Action::Inspect, &json!({})).is_ok());
        assert!(refuse_editor_only(slide, Action::Run, &json!({ "steps": [{ "command": "drawing.insert" }] })).is_ok());
        // A parameter the kit keeps for a person (`<command>#<parameter>`) is not listed, and a step
        // that gives it is refused saying what to use.
        let mut parametered = manifest.clone();
        parametered["agent"]["editorOnly"]["drawing.insert#index"] = json!("`at`");
        let parametered = KitDefinition::from_manifest(&parametered).unwrap_or_else(|error| panic!("{error}"));
        let commands = vec![
            json!({ "id": "drawing.insert", "params": { "type": "object", "properties": { "index": { "type": "integer" }, "kind": { "type": "string" } }, "required": ["index"] } }),
        ];
        let (listed, _) = with_shared_types(commands, parametered);
        assert!(listed[0]["params"]["properties"].get("index").is_none() && listed[0]["params"]["required"] == json!([]), "{}", listed[0]);
        let refused = refuse_editor_only(parametered, Action::Run, &json!({ "steps": [{ "command": "drawing.insert", "params": { "index": 2 } }] }))
            .err()
            .unwrap_or_else(|| panic!("refused"));
        assert!(refused.message.contains("`index` of `drawing.insert`") && refused.message.contains("use `at`"), "{}", refused.message);
        // A family key closes a whole namespace with one text; an exact key still wins.
        let mut family = manifest.clone();
        family["agent"]["editorOnly"]["effect.*"] = json!("effect.apply {ids, effect}");
        family["agent"]["editorOnly"]["effect.apply"] = json!("the one effect command is not offered here");
        let family = KitDefinition::from_manifest(&family).unwrap_or_else(|error| panic!("{error}"));
        let refused = refuse_editor_only(family, Action::Run, &json!({ "steps": [{ "command": "effect.color.curves" }] }))
            .err()
            .unwrap_or_else(|| panic!("a command of a closed family is refused"));
        assert_eq!(refused.code, ErrorCode::UnknownCommand);
        assert!(
            refused.message.contains("`effect.color.curves` is the editor's") && refused.message.contains("use effect.apply {ids, effect}"),
            "{}",
            refused.message
        );
        assert_eq!(editor_only(family, "effect.apply"), Some("the one effect command is not offered here"));
        assert_eq!(editor_only(family, "effects.list"), None);
        assert!(refuse_editor_only(family, Action::Run, &json!({ "steps": [{ "command": "drawing.insert" }] })).is_ok());
        // The inspect tool's edit hint names the kit's own example, never a person's command.
        assert_eq!(edit_example(slide), Some(slide.agent.command).filter(|command| editor_only(slide, command).is_none()));
        let mut withheld = manifest.clone();
        let example = slide.agent.command.to_owned();
        withheld["agent"]["editorOnly"][&example] = json!("drawing.text");
        let withheld = KitDefinition::from_manifest(&withheld).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(edit_example(withheld), None, "`{example}` is a person's: the hint names no example");
        let bad = json!({ "agent": { "prefix": "x", "editorOnly": { "a.b": "" } } });
        assert!(KitDefinition::from_manifest(&json!({ "id": "kit.x", "name": "X", "formats": [], "agent": bad["agent"] })).is_err());
    }

    /// The reads the tools do (`file.inspect`, `file.render`, `file.export`) are closed to agents in
    /// every kit, each refusal naming the tool that does it; a kit's own wording wins, and `false`
    /// opens one for the kit's agents. `file.properties`, which also writes a document's metadata,
    /// stays open, and `false` opens nothing else.
    #[test]
    fn the_reads_the_tools_do_are_closed_to_agents_by_default() {
        let manifest = |agent: Value| json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "exports": [{ "extension": "pdf" }], "agent": agent });
        let plain = KitDefinition::from_manifest(&manifest(json!({ "prefix": "x" }))).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(editor_only(plain, "file.inspect"), Some("the x_inspect tool"));
        assert_eq!(editor_only(plain, "file.properties"), None, "it writes a document's metadata too");
        assert_eq!(editor_only(plain, "file.render"), Some("the x_inspect tool with {preview: true} (and `target` for the view it draws)"));
        assert_eq!(editor_only(plain, "file.export"), Some("nothing: the kit exports no files for an agent; x_run saves the file"));
        let steps = |command: &str| json!({ "steps": [{ "command": "text.append" }, { "command": command, "params": {} }] });
        for command in ["file.inspect", "file.render", "file.export"] {
            let refused = refuse_editor_only(plain, Action::Run, &steps(command)).err().unwrap_or_else(|| panic!("{command} refused"));
            assert_eq!((refused.code, refused.index), (ErrorCode::UnknownCommand, Some(1)), "{command}");
            assert!(refused.message.contains("x_inspect") || refused.message.contains("x_run"), "{}", refused.message);
        }
        let (listed, _) = with_shared_types(vec![json!({ "id": "file.inspect", "params": {} }), json!({ "id": "text.append", "params": {} })], plain);
        assert_eq!(listed.iter().map(|command| command["id"].clone()).collect::<Vec<_>>(), [json!("text.append")]);
        // A kit that exports for agents is pointed at its export tool.
        let exporting = manifest(json!({ "prefix": "x", "export": { "command": "file.export", "data": "data" } }));
        let exporting = KitDefinition::from_manifest(&exporting).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(editor_only(exporting, "file.export"), Some("the x_export tool {path, to}"));
        // The kit's wording wins; `false` opens a command for its agents.
        let declared = manifest(json!({ "prefix": "x", "editorOnly": { "file.inspect": "x_inspect {path}", "file.render": false } }));
        let declared = KitDefinition::from_manifest(&declared).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(editor_only(declared, "file.inspect"), Some("x_inspect {path}"));
        assert_eq!(declared.agent.editor_only.iter().filter(|(command, _)| *command == "file.inspect").count(), 1);
        assert_eq!(editor_only(declared, "file.render"), None);
        assert!(refuse_editor_only(declared, Action::Run, &steps("file.render")).is_ok());
        assert!(refuse_editor_only(plain, Action::Run, &steps("file.properties")).is_ok());
        assert!(editor_only(declared, "file.export").is_some());
        // An exact `false` beats a family key that would close the command, as check-manifest reads it.
        let family = manifest(json!({ "prefix": "x", "editorOnly": { "file.*": "x_run saves the file", "file.render": false } }));
        let family = KitDefinition::from_manifest(&family).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(editor_only(family, "file.render"), None);
        assert!(refuse_editor_only(family, Action::Run, &steps("file.render")).is_ok());
        assert_eq!(editor_only(family, "file.properties"), Some("x_run saves the file"));
        assert_eq!(editor_only(family, "file.inspect"), Some("the x_inspect tool"), "its own default text, an exact key");
        // `false` is only for a command Kition closes by default.
        let error =
            KitDefinition::from_manifest(&manifest(json!({ "prefix": "x", "editorOnly": { "shape.insert": false } }))).err().unwrap_or_default();
        assert!(error.contains("`agent.editorOnly.shape.insert` is `false`") && error.contains("`file.inspect`"), "{error}");
        let error =
            KitDefinition::from_manifest(&manifest(json!({ "prefix": "x", "editorOnly": { "file.properties": false } }))).err().unwrap_or_default();
        assert!(error.contains("`agent.editorOnly.file.properties` is `false`"), "{error}");
    }

    /// An agent's comment is written as its caller, when it is written: `author` and `created` of
    /// `comment.add` and `comment.reply`, and `author` of `comment.edit`, are closed to agents in
    /// every kit (refused when given, left out of the listed schema); the comment commands run
    /// without them, and a kit's own wording wins.
    #[test]
    fn a_comments_author_and_time_are_closed_to_agents_by_default() {
        let manifest =
            |agent: Value| json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "agent": agent });
        let plain = KitDefinition::from_manifest(&manifest(json!({ "prefix": "x" }))).unwrap_or_else(|error| panic!("{error}"));
        let step = |command: &str, params: Value| json!({ "steps": [{ "command": "text.append" }, { "command": command, "params": params }] });
        for (command, param, says) in [
            ("comment.add", "author", "comment.add without it: a comment is written as you"),
            ("comment.add", "created", "comment.add without it: a comment is dated when it is written"),
            ("comment.add", "name", "comment.add without it: a comment carries your own name"),
            ("comment.reply", "author", "comment.reply without it: a comment is written as you"),
            ("comment.reply", "created", "comment.reply without it: a comment is dated when it is written"),
            ("comment.reply", "name", "comment.reply without it: a comment carries your own name"),
            ("comment.edit", "author", "comment.edit without it: a comment is changed as you, and only by its author"),
            ("comment.move", "author", "comment.move without it: a thread is moved as you"),
            ("comment.delete", "author", "comment.delete without it: a comment is deleted as you"),
        ] {
            let refused = refuse_editor_only(plain, Action::Run, &step(command, json!({ "body": "x", param: "y" })))
                .err()
                .unwrap_or_else(|| panic!("{command}#{param} refused"));
            assert_eq!((refused.code, refused.index), (ErrorCode::InvalidParams, Some(1)), "{command}#{param}");
            assert!(refused.message.contains(&format!("`{param}` of `{command}`")) && refused.message.contains(says), "{}", refused.message);
            assert!(refuse_editor_only(plain, Action::Run, &step(command, json!({ "body": "x" }))).is_ok(), "{command} without {param}");
        }
        assert!(
            refuse_editor_only(plain, Action::Run, &step("comment.edit", json!({ "body": "x", "created": "y" }))).is_ok(),
            "edit has no closed time"
        );
        let schema = json!({ "type": "object", "properties": { "body": { "type": "string" }, "author": { "type": "string" }, "created": { "type": "string" } } });
        let (listed, _) = with_shared_types(vec![json!({ "id": "comment.add", "params": schema })], plain);
        let shown: Vec<&String> = listed[0]["params"]["properties"].as_object().map(|properties| properties.keys().collect()).unwrap_or_default();
        assert_eq!(shown, ["body"], "{}", listed[0]);
        let worded = manifest(json!({ "prefix": "x", "editorOnly": { "comment.add#author": "leave it out", "comment.reply#created": false } }));
        let worded = KitDefinition::from_manifest(&worded).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            editor_only_params(worded, "comment.add"),
            [
                ("author", "leave it out"),
                ("created", "comment.add without it: a comment is dated when it is written"),
                ("name", "comment.add without it: a comment carries your own name")
            ]
        );
        assert!(editor_only_params(worded, "comment.reply").iter().all(|(param, _)| *param != "created"));
    }

    /// Who a comment is by is closed on every comment command, on those that set a thread's state
    /// too, and no kit opens it: a manifest that says `false` is refused, naming the key.
    #[test]
    fn no_kit_opens_a_comments_author_or_name_to_agents() {
        let manifest =
            |agent: Value| json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "agent": agent });
        let plain = KitDefinition::from_manifest(&manifest(json!({ "prefix": "x" }))).unwrap_or_else(|error| panic!("{error}"));
        for command in ["comment.resolve", "comment.mark", "comment.setReviewState"] {
            for (param, says) in [("author", "a state is set as you"), ("name", "a state carries your own name")] {
                let steps = |params: Value| json!({ "steps": [{ "command": command, "params": params }] });
                let refused = refuse_editor_only(plain, Action::Run, &steps(json!({ "id": "thread:1", param: "Bob" })))
                    .err()
                    .unwrap_or_else(|| panic!("{command}#{param} refused"));
                assert_eq!(refused.code, ErrorCode::InvalidParams, "{command}#{param}");
                assert!(refused.message.contains(&format!("{command} without it: {says}")), "{}", refused.message);
                assert!(refuse_editor_only(plain, Action::Run, &steps(json!({ "id": "thread:1" }))).is_ok(), "{command} without {param}");
            }
        }
        for key in
            ["comment.add#author", "comment.add#name", "comment.reply#name", "comment.edit#author", "comment.resolve#name", "comment.delete#author"]
        {
            let refused = KitDefinition::from_manifest(&manifest(json!({ "prefix": "x", "editorOnly": { key: false } }))).err().unwrap_or_default();
            assert!(refused.contains(&format!("`agent.editorOnly.{key}` is `false`, and no kit opens it")), "{key}: {refused}");
            assert!(KitDefinition::from_manifest(&manifest(json!({ "prefix": "x", "editorOnly": { key: "leave it out" } }))).is_ok(), "{key} worded");
        }
    }

    /// A kit's manifest says which forms of a shared value its commands take (`agent.values`): a
    /// kit that takes the text object only lists `text?: office.TextBody`, and its colours in the
    /// variants it names.
    #[test]
    fn a_kits_declared_values_narrow_what_its_commands_answer() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kits/slide.json");
        let mut manifest: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        manifest["agent"]["values"] = json!({ "office.TextBody": ["object"], "kdm.Color": ["rgb", "theme"] });
        let declared = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(declared.agent.values.len(), 2);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalogues/slide.json");
        let catalogue: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or_default();
        let insert =
            catalogue["commands"].as_array().into_iter().flatten().find(|command| command["id"] == "drawing.insert").cloned().unwrap_or_default();
        let (typed, used) = with_shared_types(vec![insert.clone()], declared);
        let mut answer = listed_commands_with("drawing", typed, false);
        add_types(&mut answer, declared, &used);
        let line = answer.output["commands"][0]["params"].as_str().unwrap_or_default();
        assert!(line.contains("text?: office.TextBody,") && !line.contains("plain text only"), "{line}");
        let (plain, _) = with_shared_types(vec![insert], slide_with_defaults());
        assert!(plain[0]["params"]["properties"]["text"]["anyOf"].is_array(), "a kit that declares nothing keeps both forms");
    }

    /// A type shows the variants the kit declares it takes (`agent.values`), else those of its
    /// canonical example, and counts the others with the call that answers them.
    #[test]
    fn a_type_shows_the_variants_the_kit_takes() {
        let names = std::collections::BTreeSet::from(["kdm.Color".to_owned()]);
        let default = shared::compact(&names, &|_| None, false);
        let line = default["kdm.Color"]["is"].as_str().unwrap_or_default();
        assert!(line.contains("rgb") && !line.contains("cmyk") && line.contains("(describe `kdm.Color`)"), "{line}");
        let declared: &'static [&'static str] = &["rgb", "theme"];
        for full in [false, true] {
            let slide = shared::compact(&names, &|name| (name == "kdm.Color").then_some(declared), full);
            let line = slide["kdm.Color"]["is"].as_str().unwrap_or_default();
            assert!(line.contains("{rgb: \"#RRGGBB\"") && line.contains("theme: ") && line.contains("accent1") && !line.contains("lab"), "{line}");
            assert!(!line.contains("describe `kdm.Color`"), "{line}");
        }
    }

    /// A step's parameter error is one statement that keeps the step, the command, the parameter,
    /// the value and what it takes, without the prefix each layer adds.
    #[test]
    fn a_steps_parameter_error_is_said_once() {
        let failed = |message: &str| step_failed(1, "text.set", KitToolError::new(ErrorCode::COMMAND_FAILED, message));
        let doubled = failed(
            "invalid command parameters: invalid parameters for `text.set`: `id` is \"shape:nope\": a shape id is a number, as slide.inspect lists it",
        );
        assert_eq!(
            doubled.message,
            "step 1 (`text.set`) has invalid parameters: `id` is \"shape:nope\": a shape id is a number, as slide.inspect lists it."
        );
        assert_eq!((doubled.code, doubled.index), (ErrorCode::COMMAND_FAILED, Some(1)));
        let bare = failed("invalid command parameters: invalid parameters for `text.set`: invalid: give `text`");
        assert_eq!(bare.message, "step 1 (`text.set`) has invalid parameters: give `text`.");
        assert_eq!(failed("nothing to undo.").message, "step 1 (`text.set`) failed: nothing to undo.");
    }

    /// A step the kit refused for its parameters, which it names (`data.errors`), is
    /// `invalid-params`; one whose command ran and failed is `command-failed`, also where the kit
    /// answers `invalid_params` for want of another reason (KHP A18).
    #[test]
    fn a_step_that_failed_is_not_a_refusal_of_its_parameters() {
        let code = |reason, errors: Vec<Value>| {
            step_error(KitError::Kit { reason: Some(reason), message: "invalid command parameters: no".into(), errors, step: None }).code
        };
        let named = vec![json!({ "path": "/ids/0", "message": "no" })];
        assert_eq!(code(ErrorReason::InvalidParams, named), ErrorCode::InvalidParams);
        assert_eq!(code(ErrorReason::InvalidParams, Vec::new()), ErrorCode::COMMAND_FAILED);
        assert_eq!(code(ErrorReason::CommandNotFound, Vec::new()), ErrorCode::UnknownCommand);
        assert_eq!(code(ErrorReason::RoleForbidden, Vec::new()), ErrorCode::NotAllowed);
        assert_eq!(code(ErrorReason::CommandDisabled, Vec::new()), ErrorCode::COMMAND_FAILED);
        assert_eq!(step_error(KitError::Unavailable("away".into())).code, ErrorCode::Unavailable);
        let missing = KitError::Kit {
            reason: Some(ErrorReason::InvalidParams),
            message: "invalid command parameters: the text recognition models are not installed".into(),
            errors: Vec::new(),
            step: None,
        };
        let told = step_failed(1, "ocr.recognize", step_error(missing)).message;
        assert_eq!(told, "step 1 (`ocr.recognize`) failed: the text recognition models are not installed.", "its parameters are fine");
    }

    /// A path a step gives a file parameter (`x-khp-file`) is checked before anything runs
    /// (KHP A29): out of the workspace, through `..`, through a symbolic link out or with a hidden
    /// segment, and with an extension the parameter does not take, it is `not-allowed` at the step,
    /// whether the file exists or not.
    /// The symbolic link is made the Unix way, so this test runs on Unix.
    #[cfg(unix)]
    #[test]
    fn a_file_parameter_outside_the_workspace_is_not_allowed() {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let workspace = root.path().join("work");
        let outside = root.path().join("outside");
        for dir in [workspace.join("pics"), workspace.join(".hidden"), outside.clone()] {
            std::fs::create_dir_all(dir).unwrap_or_else(|error| panic!("{error}"));
        }
        std::fs::write(outside.join("o.png"), b"x").unwrap_or_else(|error| panic!("{error}"));
        std::os::unix::fs::symlink(&outside, workspace.join("link")).unwrap_or_else(|error| panic!("{error}"));
        let workspace = std::fs::canonicalize(&workspace).unwrap_or_else(|error| panic!("{error}"));
        let kits = KitManager::new(Some(workspace.clone()), Vec::new());
        let picture = context::Acts::of(
            &json!({ "properties": { "picture": { "type": "object", "properties": { "path": { "type": "string", "x-khp-file": { "access": "read", "accept": ["png"] } } } } } }),
        );
        let nested = context::Planned {
            command: "drawing.insert".into(),
            params: Map::from_iter([("picture".to_owned(), json!({ "path": "../outside/o.png" }))]),
            set: None,
            go: None,
            name: None,
        };
        let refused = refuse_files(&kits, &std::collections::HashMap::from([("drawing.insert".to_owned(), picture)]), &[nested])
            .err()
            .unwrap_or_else(|| panic!("a file member of an object parameter is checked too"));
        assert!(refused.message.contains("`picture.path`"), "{}", refused.message);
        let acts = std::collections::HashMap::from([(
            "image.insert".to_owned(),
            context::Acts::of(
                &json!({ "properties": { "path": { "type": "string", "x-khp-file": { "access": "read", "accept": ["png", "jpg"] } }, "id": { "type": "string" } } }),
            ),
        )]);
        let step = |path: &str| context::Planned {
            command: "image.insert".into(),
            params: Map::from_iter([("path".to_owned(), json!(path)), ("id".to_owned(), json!("../not-a-file"))]),
            set: None,
            go: None,
            name: None,
        };
        let fine = step("text.append");
        let checked = |path: &str| refuse_files(&kits, &acts, &[context::Planned { command: "other".into(), ..fine.clone() }, step(path)]);
        for allowed in ["pics/a.png", "pics/new.PNG", workspace.join("pics/b.jpg").to_str().unwrap_or_default()] {
            assert!(checked(allowed).is_ok(), "{allowed}");
        }
        let outside_file = outside.join("o.png");
        for refused in [
            "../outside/o.png",
            "../outside/missing.png",
            outside_file.to_str().unwrap_or_default(),
            "link/o.png",
            "link/missing.png",
            ".hidden/a.png",
            "pics/a.gif",
        ] {
            let error = checked(refused).err().unwrap_or_else(|| panic!("{refused} is refused"));
            assert_eq!((error.code, error.index), (ErrorCode::NotAllowed, Some(1)), "{refused}: {}", error.message);
            assert!(error.message.contains("step 1 (`image.insert`): `path`"), "{}", error.message);
        }
    }

    fn kit(id: &str) -> &'static KitDefinition {
        crate::definitions::fixture_kit(id)
    }

    #[test]
    fn native_measurements_are_for_explicit_paths_only() {
        for command in ["video.montage", "footage.analyze"] {
            for key in ["file", "footage"] {
                let step = json!({"command":command,"params":{(key):"sample.mp4"}});
                assert_eq!(native_analysis_path(&step), Some("sample.mp4"));
            }
            for params in [json!({}), json!({"footage":5}), json!({"file":"a.mp4","analysis":{}})] {
                assert!(native_analysis_path(&json!({"command":command,"params":params})).is_none());
            }
        }
        assert!(native_analysis_path(&json!({"command":"layer.setText","params":{"file":"a.mp4"}})).is_none());
    }

    /// A kit that declares its inspect details (`agent.details`) has their times shown in
    /// seconds; a details value that is no JSON Schema object is refused.
    #[test]
    fn declared_inspect_details_read_their_times_in_seconds() {
        let manifest = json!({ "id": "kit.detailtimes", "name": "Kition Details", "version": "0.1.0",
            "formats": [{ "role": "edit", "extensions": ["detailtimes"] }],
            "agent": { "prefix": "detailtimes", "details": { "type": "object", "properties": {
                "playhead": { "type": "integer", "unit": "tick" },
                "comps": { "type": "array", "items": { "type": "object", "properties": { "duration": { "type": "integer", "unit": "tick" } } } }
            } } } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let schema = crate::definitions::details_schema(kit.id).unwrap_or_else(|| panic!("declared"));
        let second = 254_016_000_000_i64;
        let mut details = json!({ "playhead": second * 5 / 2, "comps": [{ "duration": second * 10, "name": "Main" }] });
        time::seconds_out(&schema, &mut details);
        assert_eq!(details, json!({ "playhead": 2.5, "comps": [{ "duration": 10, "name": "Main" }] }));
        let mut wrong = manifest.clone();
        wrong["id"] = json!("kit.detailtimes2");
        wrong["agent"]["details"] = json!("playhead");
        assert!(KitDefinition::from_manifest(&wrong).is_err());
    }

    #[test]
    fn filled_motion_views_use_the_requested_frame_count() {
        let motion = kit("kit.motion");
        for (frames, time, sheet) in [(1, 0., false), (6, 0., true), (6, 0.8, true)] {
            let input = json!({"target":{"id":"comp:1","frames":frames,"time":time,"range":{"start":0.8,"duration":13.7},"slide":1,"page":1,"paragraphs":[]}});
            let args = given::given(motion, &input);
            assert_eq!(args["target"].get("time").is_some(), !sheet);
            assert_eq!(args["target"].get("range").is_some(), sheet);
            assert_eq!(args["target"].get("frames").is_some(), sheet);
        }
    }

    #[test]
    fn poster_receipts_keep_checks_and_honor_preview_requests() {
        let photo = kit("kit.photo");
        let mut input = json!({"steps":[{"command":"text.posterLayout"}]});
        let receipt = run_receipt(photo, &input).unwrap();
        assert!(receipt.check && receipt.changes.is_none());
        assert!(!editor_run_preview(photo, &input));
        input["preview"] = json!(true);
        input["changes"] = json!("all");
        assert!(editor_run_preview(photo, &input));
        assert!(run_receipt(photo, &input).unwrap().changes.is_some());
    }

    #[test]
    fn montage_receipts_keep_checks_and_allow_explicit_changes_and_previews() {
        let motion = kit("kit.motion");
        let mut input = json!({"steps":[{"command":"video.montage"}]});
        let compact = run_receipt(motion, &input).unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(compact.changes, None);
        assert!(compact.check);
        assert!(!editor_run_preview(motion, &input));
        input["preview"] = json!(true);
        input["changes"] = json!("all");
        assert!(editor_run_preview(motion, &input));
        assert_eq!(run_receipt(motion, &input).ok().and_then(|wanted| wanted.changes), Some(None));
        let edit = json!({"steps":[{"command":"layer.setText"}]});
        assert!(run_receipt(motion, &edit).is_ok_and(|wanted| wanted.changes.is_none()));
        let storyboard = json!({"steps":[{"command":"comp.settings"},{"command":"video.storyboard"}]});
        assert!(run_receipt(motion, &storyboard).is_ok_and(|wanted| wanted.changes.is_none()));
        assert!(!editor_run_preview(motion, &edit));
    }

    /// An agent's undo and redo run in its own undo scope, which the SDK sets; an agent's step
    /// that gives `scope` is refused before anything runs, naming the one form (P7, 2026-12-11).
    #[test]
    fn the_agents_undo_and_redo_steps_run_in_its_undo_scope() {
        crate::definitions::fixture_kits();
        let steps = vec![
            json!({ "command": "text.append", "params": { "text": "a" } }),
            json!({ "command": "edit.undo" }),
            json!({ "command": "edit.redo", "params": { "steps": 2 } }),
            json!({ "command": "edit.undo", "params": { "scope": "person" } }),
        ];
        let scoped = in_agent_scope(&steps[..3]);
        assert_eq!(scoped[0], steps[0]);
        assert_eq!(scoped[1], json!({ "command": "edit.undo", "params": { "scope": "agent" } }));
        assert_eq!(scoped[2], json!({ "command": "edit.redo", "params": { "steps": 2, "scope": "agent" } }));
        let manifest =
            json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "agent": { "prefix": "x" } });
        let plain = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        assert!(refuse_editor_only(plain, Action::Run, &json!({ "steps": steps[..3] })).is_ok());
        let refused = refuse_editor_only(plain, Action::Run, &json!({ "steps": steps })).err().unwrap_or_else(|| panic!("a given scope is refused"));
        assert_eq!((refused.code, refused.index), (ErrorCode::InvalidParams, Some(3)));
        assert!(
            refused.message.contains("`scope` of `edit.undo`")
                && refused.message.contains("edit.undo without it: an agent's undo takes back its own steps"),
            "{}",
            refused.message
        );
        let redo = json!({ "steps": [{ "command": "edit.redo", "params": { "scope": "agent" } }] });
        let refused = refuse_editor_only(plain, Action::Run, &redo).err().unwrap_or_else(|| panic!("a given redo scope is refused"));
        assert!(refused.message.contains("edit.redo without it: an agent's redo brings back its own steps"), "{}", refused.message);
        let batch = json!({ "ops": [{ "op": "command", "id": "edit.undo", "params": { "scope": "agent" } }] });
        assert_eq!(refuse_editor_only(plain, Action::Batch, &batch).err().map(|error| error.index), Some(Some(0)));
        // The listed schemas leave `scope` out.
        let schema = json!({ "type": "object", "properties": { "steps": { "type": "integer" }, "scope": { "type": "string" } } });
        let (listed, _) = with_shared_types(vec![json!({ "id": "edit.undo", "params": schema })], plain);
        let shown: Vec<&String> = listed[0]["params"]["properties"].as_object().map(|properties| properties.keys().collect()).unwrap_or_default();
        assert_eq!(shown, ["steps"], "{}", listed[0]);
    }

    /// Every tool this crate publishes says it takes no other argument, the unified ones and the
    /// media tool too, and an argument a kit's tool does not list keeps the refusal that says what
    /// to give instead.
    #[test]
    fn every_published_tool_is_closed_to_other_arguments() {
        let kits = crate::definitions::fixture_kits();
        let mut specs = specs();
        specs.extend(unified_specs(&kits));
        specs.push(media::spec());
        for spec in &specs {
            assert_eq!(spec.input_schema["additionalProperties"], false, "{}", spec.name);
        }
        let manifest = json!({ "id": "kit.closedargs", "name": "X", "formats": [{ "id": "closedargs", "extensions": ["closedargs"], "role": "edit" }], "creates": [{ "id": "x", "extension": "closedargs", "baseName": "Untitled" }], "agent": { "prefix": "closedargs", "createSize": false, "on": "none" } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        for (action, input) in [
            (Action::Run, json!({ "path": "a.closedargs", "target": { "page": 1 }, "steps": [] })),
            (Action::Create, json!({ "path": "a.closedargs", "size": { "width": 1 }, "source": "a.png" })),
        ] {
            assert!(refuse_unknown_arguments(kit, &tool_name(kit, action), action, &input).is_ok(), "{input}");
        }
        assert!(refuse_unknown_arguments(kit, "closedargs_check", Action::Check, &json!({ "path": "a.closedargs", "target": {} })).is_err());
    }

    /// `<prefix>_create` takes `size` unless the kit says its new documents have none
    /// (`agent.createSize: false`): then the tool lists no `size` and refuses one.
    #[test]
    fn a_kit_whose_new_documents_have_no_size_is_offered_and_takes_none() {
        let manifest = |agent: Value| json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "creates": [{ "id": "x", "extension": "x", "baseName": "Untitled", "size": { "width": 640, "height": 480 } }], "agent": agent });
        let sized = KitDefinition::from_manifest(&manifest(json!({ "prefix": "x" }))).unwrap_or_else(|error| panic!("{error}"));
        assert!(sized.agent.create_size);
        assert!(create_schema(sized)["properties"].get("size").is_some());
        let given = json!({ "path": "a.x", "size": { "width": 1920, "height": 1080 } });
        assert!(create_size(sized, &given).is_ok());
        let sizeless =
            KitDefinition::from_manifest(&manifest(json!({ "prefix": "x", "createSize": false }))).unwrap_or_else(|error| panic!("{error}"));
        assert!(!sizeless.agent.create_size);
        let schema = create_schema(sizeless);
        assert!(schema["properties"].get("size").is_none() && schema["properties"].get("path").is_some(), "{schema}");
        let refused = create_size(sizeless, &given).err().unwrap_or_else(|| panic!("a size is refused"));
        assert_eq!(refused.code, ErrorCode::InvalidParams);
        assert!(refused.message.contains("leave `size` out"), "{}", refused.message);
        assert!(create_size(sizeless, &json!({ "path": "a.x" })).is_ok());
        assert!(create_size(sizeless, &json!({ "path": "a.x", "size": null })).is_ok());
    }

    /// regressions/issue-size-of-a-new-file: a `size` that is no size was dropped, and the file had
    /// the size new files have.
    #[test]
    fn a_size_that_is_no_size_is_refused_and_never_dropped() {
        let manifest = json!({ "id": "kit.x", "name": "X", "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }], "creates": [{ "id": "x", "extension": "x", "baseName": "Untitled" }], "agent": { "prefix": "x" } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let size = |size: Value| create_size(kit, &json!({ "path": "a.x", "size": size })).map(Value::Object);
        let given = |value: Value| size(value).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(given(json!({ "width": 400, "height": 300 })), json!({ "width": 400, "height": 300 }));
        assert_eq!(given(json!({ "width": 400.0 })), json!({ "width": 400 }), "the other side is the kit's");
        assert_eq!(given(Value::Null), json!({}));
        for wrong in [
            json!([400, 300]),
            json!("400x300"),
            json!({ "width": "400", "height": 300 }),
            json!({ "width": 400.5, "height": 300 }),
            json!({ "width": 0, "height": 300 }),
            json!({ "width": -400, "height": 300 }),
            json!({ "w": 400, "h": 300 }),
            json!({ "width": 400, "height": 300, "unit": "px" }),
        ] {
            let refused = size(wrong.clone()).err().unwrap_or_else(|| panic!("{wrong} is refused"));
            assert_eq!(refused.code, ErrorCode::InvalidParams);
            assert!(
                refused.message.contains("whole numbers `width` and `height`") && refused.message.contains("Nothing was created"),
                "{}",
                refused.message
            );
        }
    }

    #[test]
    fn summarizes_diagnostics_by_severity() {
        crate::definitions::fixture_kits();
        let found = |severity: &str| json!({ "code": "slide.x", "severity": severity, "target": {}, "message": "x" });
        assert_eq!(diagnostics_summary("`a.pptx`", &[]), "Checked `a.pptx`: the kit found nothing wrong.");
        assert_eq!(
            diagnostics_summary("`a.pptx`", &[found("error"), found("warning"), found("warning")]),
            "Checked `a.pptx`: 1 error, 2 warnings, no notes."
        );
    }

    #[test]
    fn a_slide_or_page_target_counts_from_1() {
        crate::definitions::fixture_kits();
        for bad in [json!({"slide": 0}), json!({"page": 0}), json!({"slide": "2"}), json!({"slide": 1.5})] {
            let Err(error) = check_target_part(&json!({ "target": bad }), None) else {
                panic!("{bad} is refused");
            };
            assert!(error.message.contains("counted from 1"), "{}", error.message);
        }
        for good in [json!({}), json!({"target": {"slide": 1}}), json!({"target": {"path": "layer:12"}})] {
            assert!(check_target_part(&good, None).is_ok());
        }
    }

    #[test]
    fn a_part_id_is_a_whole_number_and_inspect_says_to_come_back_by_it() {
        crate::definitions::fixture_kits();
        for bad in [json!({"slideId": "260"}), json!({"pageId": -1}), json!({"slideId": 2.5})] {
            let Err(error) = check_target_part(&json!({ "target": bad }), None) else {
                panic!("{bad} is refused");
            };
            assert!(error.message.contains("whole number"), "{}", error.message);
        }
        assert!(check_target_part(&json!({"target": {"slideId": 260}}), None).is_ok());
        assert_eq!(target_part_id(slide_with_defaults(), &json!({"target": {"slideId": 260}})), Some(260));
        let slide = kit("kit.slide");
        assert_eq!(target_part_id(slide, &json!({"target": {"slideId": 260}})), None);
        assert!(check_target_part(&json!({"target": {"slideId": 260}}), slide.agent.parts).is_err());
        assert!(check_target_part(&json!({"target": {"id": "slide:260"}}), slide.agent.parts).is_ok());
        assert_eq!(target_part(kit("kit.slide"), &json!({"target": {"slideId": 260}})), None);
        let by_number = json!({"target": {"slide": 3}});
        let back = come_back(&by_number, &json!({"id": 260, "shapes": []}));
        assert!(back.contains(r#"`target: {"slideId": 260}`"#) && back.contains("deleted"), "{back}");
        let back = come_back(&json!({"target": {"page": 2}}), &json!({"id": 7}));
        assert!(back.contains(r#"{"pageId": 7}"#), "{back}");
        assert!(come_back(&by_number, &json!({"shapes": []})).contains("the same `target`"));
    }

    /// An inspect's `target` naming a sheet by its integer id reaches the kit's reader: dropped, it
    /// showed the active sheet instead (regressions/issue-inspect-part-id).
    #[test]
    fn a_sheet_named_by_its_integer_id_is_passed_to_the_reader() {
        let (params, asked) = content_params(Some(&json!({ "sheet": 3 })));
        assert_eq!(params.get("sheet"), Some(&json!(3)));
        assert!(!asked);
        let (params, asked) = content_params(Some(&json!({ "sheet": "Data", "range": "A1:B2" })));
        assert_eq!((params.get("sheet"), params.get("range"), asked), (Some(&json!("Data")), Some(&json!("A1:B2")), true));
    }

    /// A workbook's kit gives its own content, cut by its rows: the whole of it is the inspect's, for
    /// the sheet and the range the `target` names, a sheet by its id too.
    #[test]
    fn a_workbooks_own_content_is_the_inspects() {
        let target = json!({ "id": "sheet:2", "range": "A101:F180" });
        assert_eq!(Value::Object(text_params(Some(&target))), json!({ "text": true, "sheet": "sheet:2", "range": "A101:F180" }));
        assert_eq!(Value::Object(text_params(Some(&json!({ "id": "para:1" })))), json!({ "text": true }));
        let content = json!({
            "id": "sheet:2", "name": "Data", "rows": [[1, "Region", "2027-04-18"]], "formulas": { "C2:C9": "=A2*B2" },
            "ranges": [{ "range": "A1:C1", "format": "f1" }], "otherSheets": [{ "id": "sheet:1", "name": "Notes", "rows": [] }],
            "formats": { "f1": { "font": { "bold": true } } }
        });
        assert_eq!(read_content(json!({ "content": content }), Some(&target)), Some(content.clone()));
        let mut answer = json!({ "details": { "workbook": { "sheets": [] } } });
        with_content(&mut answer, content.clone());
        assert_eq!(answer, json!({ "details": { "workbook": { "sheets": [] } }, "content": content }));
        assert_eq!(read_content(json!({ "content": { "rows": [] } }), None), None, "no content without its formats");
    }

    #[test]
    fn unified_movie_export_routes_by_source_and_keeps_the_destination_in_the_host() {
        crate::definitions::fixture_kits();
        for (ext, id) in [("kfilm", "kit.film"), ("kmotion", "kit.motion"), ("kslide", "kit.slide"), ("pptx", "kit.slide")] {
            let input = json!({"path": format!("Edit.{ext}"), "to": "Cut.mp4", "options": {"path":"Other.mp4"}});
            let Some((owner, Action::Export)) = unified_route("kit_export", &input) else {
                panic!("no movie export for {ext}");
            };
            assert_eq!(owner.id, id);
            let Some(spec) = &owner.agent.export else { panic!("missing export for {id}") };
            assert_eq!((spec.command, spec.data), ("file.export", "data"));
            let (format, to) = export::target(&input, spec).unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!((format.as_str(), to.as_str()), ("mp4", "Cut.mp4"));
            let params = export::params(spec, &format, input.get("options")).unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(Value::Object(params), json!({"format":"mp4"}));
        }
    }

    #[test]
    fn run_refuses_the_export_command() {
        crate::definitions::fixture_kits();
        let motion = kit("kit.motion");
        let steps = [json!({ "command": "file.export", "params": {} })];
        let Err(error) = refuse_export_command(motion, &steps) else {
            panic!("_run refuses the export command");
        };
        assert!(error.message.contains("motion_export"), "{}", error.message);
        assert!(refuse_export_command(motion, &[json!({ "command": "layer.newText" })]).is_ok());
        let kits = KitManager::new(Some(std::env::temp_dir()), Vec::new());
        let outside = [json!({ "command": "text.append" }), json!({ "command": "file.export", "params": { "path": "../outside.mp4" } })];
        let refused = refuse_export_path(&kits, motion, &outside).err().unwrap_or_else(|| panic!("a path out of the workspace is refused"));
        assert_eq!((refused.code, refused.index), (ErrorCode::NotAllowed, Some(1)), "{}", refused.message);
        assert!(refuse_export_path(&kits, motion, &steps).is_ok(), "no path: refused as the export command");
    }

    #[test]
    fn a_search_that_matches_nothing_says_so_and_points_at_export() {
        crate::definitions::fixture_kits();
        let closest = vec![json!({ "id": "renderQueue.add", "title": "Add to Render Queue", "params": {}, "closest": true })];
        let answer = listed_commands("mp4", closest);
        assert!(answer.summary.starts_with("No command matches `mp4`"), "{}", answer.summary);
        assert_eq!(answer.output["total"], 0);
        assert_eq!(answer.output["closest"], true, "the nearest commands are marked as not matching (KHP A49)");
        assert_eq!(answer.output["commands"][0]["closest"], true);
        assert!(listed_commands("render", vec![json!({ "id": "renderQueue.add", "title": "Add", "params": {} })]).output.get("closest").is_none());
        let motion = kit("kit.motion");
        let sheet = kit("kit.sheet");
        assert!(file_tool_hint(motion, "render mp4").is_some_and(|hint| hint.contains("motion_export")));
        assert!(file_tool_hint(motion, "new project file").is_some_and(|hint| hint.contains("motion_create")));
        assert!(file_tool_hint(motion, "text layer").is_none());
        assert!(
            file_tool_hint(sheet, "export csv").is_some_and(|hint| hint.contains("sheet_export")),
            "sheet exports PDF, CSV and HTML for the agent"
        );
    }

    /// regressions/issue-export-answer-says-more: the export command is never listed, so a search that
    /// asks for exporting says what `<prefix>_export` takes in `options`: the command's parameters
    /// without the tool's own and a person's. A search for something else does not.
    #[test]
    fn a_search_for_exporting_lists_the_options_of_the_export_tool() {
        let kit = |export: Value| {
            let manifest = json!({
                "id": "kit.x", "name": "Kition X", "version": "1.0.0",
                "formats": [{ "id": "x", "extensions": ["x"], "role": "edit" }],
                "exports": [{ "extension": "csv" }],
                "agent": { "prefix": "x", "tools": "document", "export": export, "editorOnly": { "file.export#printer": "nothing: a person prints" } },
                "headless": { "executable": "kition-x-kit", "protocol": "kition-kit/1" }
            });
            KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
        };
        let x = kit(json!({ "command": "file.export", "data": "data" }));
        let sheet = json!({ "type": "string", "description": "The one sheet to write, by its id." });
        let found = |params: Value| {
            vec![
                json!({ "id": "file.export", "title": "Export", "params": { "type": "object", "properties": params, "required": ["format"] } }),
                json!({ "id": "chart.export", "title": "Export the chart", "params": { "type": "object", "properties": {} } }),
            ]
        };
        let every = json!({ "format": { "type": "string" }, "path": { "type": "string" }, "printer": { "type": "string" }, "sheet": sheet });
        for query in ["export", "write csv", "file.export"] {
            let answer = answer_commands(x, query, None, found(every.clone()), &[], false);
            assert_eq!(answer.output["export"], json!({ "tool": "x_export", "options": { "sheet": sheet } }), "{query}");
            assert!(answer.output["hint"].as_str().is_some_and(|hint| hint.contains("x_export")), "{query}");
            let listed = answer.output["commands"].as_array().cloned().unwrap_or_default();
            assert_eq!(listed.iter().map(|command| command["id"].clone()).collect::<Vec<_>>(), [json!("chart.export")], "{query}");
        }
        assert!(answer_commands(x, "sheet", None, found(every.clone()), &[], false).output.get("export").is_none(), "not asked");
        let nothing_more = answer_commands(x, "export", None, found(json!({ "format": { "type": "string" } })), &[], false);
        assert!(nothing_more.output.get("export").is_none(), "the tool's own parameters say it all");
        let all = answer_commands(x, "", Page::from_input(&json!({})).ok(), found(every), &[], false);
        assert!(all.output.get("export").is_none(), "a page of every command asks for nothing");
    }

    #[test]
    fn kits_that_create_offer_create() {
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        assert!(offers(slide, "slide_create"), "slide creates .kslide");
        assert!(slide.creates.contains(&("kslide", "slide")));
        let motion = kit("kit.motion");
        assert!(offers(motion, "motion_create") && offers(motion, "motion_export"));
        let Some(create) = specs().into_iter().find(|spec| spec.name == "motion_create") else {
            panic!("motion_create is a tool");
        };
        assert!(create.writes && create.description.contains(".kmotion"));
        assert_eq!(parse("motion_create").map(|(kit, action)| (kit.id, action)), Some(("kit.motion", Action::Create)));
    }

    #[test]
    fn only_kits_that_declare_drafts_or_an_object_model_offer_their_tools() {
        crate::definitions::fixture_kits();
        let mockup = kit("kit.mockup");
        let film = kit("kit.film");
        let manifest_of = |file: &str| -> Value {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kits").join(file);
            let text = std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{err}"));
            serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"))
        };
        // html has an object model since 2026-12-22: the kit without one is its manifest with
        // `agent.objectModel` false and its own prefix.
        let mut manifest = manifest_of("html.json");
        manifest["id"] = json!("kit.flat");
        manifest["agent"]["prefix"] = json!("flat");
        manifest["agent"]["objectModel"] = json!(false);
        let html = KitDefinition::from_manifest(&manifest).unwrap_or_else(|err| panic!("{err}"));
        // Every published kit keeps drafts since mockup, scene and html declared them (2026-11-29):
        // the kit without them is mockup's manifest with `agent.drafts` false and its own prefix.
        let mut manifest = manifest_of("mockup.json");
        manifest["id"] = json!("kit.plain");
        manifest["agent"]["prefix"] = json!("plain");
        manifest["agent"]["drafts"] = json!(false);
        // It offers `<prefix>_batch` too, which a kit declares (`agent.batch`, default false).
        manifest["agent"]["batch"] = json!(true);
        let no_drafts = KitDefinition::from_manifest(&manifest).unwrap_or_else(|err| panic!("{err}"));
        assert!(no_drafts.agent.batch && !mockup.agent.batch && !html.agent.batch);
        assert!(!no_drafts.agent.drafts && no_drafts.agent.object_model && mockup.agent.drafts && mockup.agent.object_model);
        assert!(film.agent.drafts && html.agent.drafts && !html.agent.object_model);
        for (kit, action, offered) in [
            (no_drafts, Action::DraftReady, false),
            (no_drafts, Action::DraftReopen, false),
            (no_drafts, Action::Query, true),
            (no_drafts, Action::Batch, true),
            (mockup, Action::DraftReady, true),
            (mockup, Action::DraftReopen, true),
            (mockup, Action::Query, true),
            (mockup, Action::Batch, false),
            (film, Action::DraftReady, true),
            (film, Action::DraftReopen, true),
            (html, Action::DraftReady, true),
            (html, Action::DraftReopen, true),
            (html, Action::Query, false),
            (html, Action::Batch, false),
        ] {
            assert_eq!(offers(kit, &tool_name(kit, action)), offered, "{} {action:?} (KHP A35)", kit.id);
        }
    }

    /// A kit that does not offer `<prefix>_batch` (`agent.batch` off) is never told about it: no
    /// served tool description names it.
    #[test]
    fn a_kit_without_batch_names_it_in_no_tool() {
        crate::definitions::fixture_kits();
        let slide = kit("kit.slide");
        assert!(!slide.agent.batch);
        let batch = tool_name(slide, Action::Batch);
        for spec in specs_of(slide).iter().filter(|spec| offers(slide, &spec.name)) {
            let said = format!("{} {}", spec.description, spec.input_schema);
            assert!(!said.contains(&batch), "{} names {batch}", spec.name);
        }
    }

    /// regressions/issue-inspect-diagnostic-target: every member of a diagnostic's `target` that a kit
    /// naming its parts by their place gives is one the inspect tool's `target` lists, and a
    /// diagnostic's cell is the range read.
    #[test]
    fn the_inspect_target_lists_what_a_diagnostic_s_target_names() {
        crate::definitions::fixture_kits();
        let inspect = specs_of(kit("kit.photo")).into_iter().find(|spec| spec.name == "photo_inspect").unwrap_or_else(|| panic!("inspect"));
        let listed = &inspect.input_schema["properties"]["target"]["properties"];
        let diagnostic =
            schemas::tool_schemas()["$defs"]["diagnostic"]["properties"]["target"]["properties"].as_object().cloned().unwrap_or_default();
        assert!(diagnostic.contains_key("objectId"), "{diagnostic:?}");
        // `part` is the id of a kit that declares `agent.partIds`, whose inspect takes it as it is.
        for (member, _) in diagnostic.iter().filter(|(member, _)| *member != "part") {
            assert!(listed[member].is_object(), "`target.{member}` of a diagnostic is not listed: {listed}");
        }
        let (params, asked) = content_params(Some(&json!({ "sheet": "Data", "cell": "B7" })));
        assert_eq!((params["range"].as_str(), asked), (Some("B7"), true));
        // Beside the part it is on, an object the render command does not draw alone is left out.
        let view = RenderView::of(&json!({ "properties": { "slide": {}, "target": { "properties": { "time": {} } } } }));
        let params = render_params(&json!({ "target": { "slide": 2, "objectId": "shape:1" } }), Some(2), &view, &[]).unwrap_or_default();
        assert_eq!((&params["slide"], params.get("target")), (&json!(1), None));
    }

    /// regressions/issue-run-step-limit
    #[test]
    fn a_run_of_more_steps_than_its_schema_takes_is_refused() {
        let steps = |count: usize| json!({ "path": "a.kslide", "steps": vec![json!({ "command": "text.append" }); count] });
        let run = specs_of(kit("kit.slide")).into_iter().find(|spec| spec.name == "slide_run").unwrap_or_else(|| panic!("slide_run is offered"));
        assert_eq!(run.input_schema["properties"]["steps"]["maxItems"], 50);
        for count in [0, 1, 50] {
            assert!(refuse_too_many_steps(Action::Run, &steps(count)).is_ok(), "{count}");
        }
        for (count, runs) in [(51, "in 2 runs"), (101, "in 3 runs")] {
            let refused = refuse_too_many_steps(Action::Run, &steps(count)).err().unwrap_or_else(|| panic!("{count} steps are refused"));
            assert_eq!(refused.code, ErrorCode::InvalidParams);
            for said in [format!("holds {count} steps"), "at most 50".into(), "Nothing was run".into(), runs.into()] {
                assert!(refused.message.contains(&said), "{said}: {}", refused.message);
            }
        }
    }

    /// regressions/issue-enabled-of-an-editor
    #[test]
    fn enabled_false_is_said_only_of_what_no_step_can_change() {
        let command = |id: &str, params: Value| json!({ "id": id, "title": id, "params": params, "enabled": false });
        let typed = |more: Value| {
            let mut schema = json!({ "type": "object", "properties": {} });
            schema.as_object_mut().into_iter().for_each(|schema| schema.extend(more.as_object().cloned().unwrap_or_default()));
            schema
        };
        // The editor's menu is grey while nothing is selected; a step names its objects.
        let by_id = typed(json!({ "properties": { "ids": { "type": "array", "items": { "type": "string" }, "x-khp-role": "targets" } } }));
        let runs = [
            command("shape.lock", by_id.clone()),
            command("table.split", typed(json!({ "x-khp-reads": ["selection"] }))),
            command("slide.hide", typed(json!({ "x-khp-reads": ["part"] }))),
        ];
        for command in runs {
            for listed in [detailed_command(command.clone()), brief_command(command.clone()), listed_row(command.clone())] {
                assert!(listed.get("enabled").is_none(), "{listed}");
            }
        }
        // Nothing to take back, no password, no data to merge: no step changes that.
        let cannot = [
            command("edit.undo", typed(json!({ "x-khp-reads": ["selection", "part"] }))),
            command("edit.redo", typed(json!({ "x-khp-reads": ["selection"] }))),
            command("file.unprotect", typed(json!({}))),
            command("mailMerge.next", typed(json!({ "x-khp-reads": ["time"] }))),
        ];
        for command in cannot {
            for listed in [detailed_command(command.clone()), brief_command(command.clone()), listed_row(command.clone())] {
                assert_eq!(listed["enabled"], false, "{listed}");
            }
        }
        // The editor refuses it for everybody, whatever a step names.
        for why in ["read-only", "not-allowed"] {
            let mut command = command("shape.lock", by_id.clone());
            command["refused"] = json!(why);
            for listed in [detailed_command(command.clone()), brief_command(command.clone()), listed_row(command.clone())] {
                assert_eq!((&listed["enabled"], &listed["refused"]), (&json!(false), &json!(why)), "{listed}");
            }
        }
        let commands = specs_of(kit("kit.slide")).into_iter().find(|spec| spec.name == "slide_commands").unwrap_or_else(|| panic!("offered"));
        assert!(commands.description.contains("`enabled: false` marks"), "{}", commands.description);
    }

    /// regressions/issue-create-kind-from: `kind` is one of the manifest's `creates` ids, each once.
    #[test]
    fn create_offers_the_kinds_of_the_kits_that_create_files() {
        let kits = crate::definitions::fixture_kits();
        let slide = create_schema(kit("kit.slide"));
        assert_eq!(slide["properties"]["kind"]["enum"], json!(["slide"]), "{slide}");
        assert_eq!(slide["properties"]["from"]["type"], "string");
        let create = unified_offered(&kits).into_iter().find(|spec| spec.name == "kit_create").unwrap_or_else(|| panic!("kit_create is offered"));
        let kinds = create.input_schema["properties"]["kind"]["enum"].as_array().cloned().unwrap_or_default();
        for kit in kits.iter().filter(|kit| !kit.creates.is_empty()) {
            assert_eq!(kinds.iter().filter(|kind| *kind == kit.creates[0].1).count(), 1, "{}: {kinds:?}", kit.id);
        }
    }

    /// A kit that names its parts by id alone is offered only that in every tool's schema: the
    /// inspect `target`, the run `target` and a step's `at` take `id` with the kit's pattern.
    #[test]
    fn a_kit_that_names_parts_by_id_is_offered_only_the_id() {
        let manifest = json!({ "id": "kit.pidschema", "name": "Kition PidSchema", "version": "0.1.0",
            "formats": [{ "role": "edit", "extensions": ["pidschema"] }], "agent": { "prefix": "pidschema", "partIds": "slide" } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let specs = specs_of(kit);
        let inspect = specs.iter().find(|spec| spec.name == "pidschema_inspect").unwrap_or_else(|| panic!("inspect"));
        let properties = inspect.input_schema["properties"]["target"]["properties"].as_object().cloned().unwrap_or_default();
        assert_eq!(properties.keys().collect::<Vec<_>>(), ["id"], "{properties:?}");
        assert_eq!(properties["id"]["pattern"], "^slide:.+$");
        let run = specs.iter().find(|spec| spec.name == "pidschema_run").unwrap_or_else(|| panic!("run"));
        assert_eq!(
            run.input_schema["properties"]["target"]["properties"].as_object().map(|p| p.keys().cloned().collect::<Vec<_>>()),
            Some(vec!["id".to_owned()])
        );
        let at = &run.input_schema["properties"]["steps"]["items"]["properties"]["at"]["properties"];
        assert!(at.get("time").is_none() && at["part"]["properties"]["id"].is_object(), "{at}");
    }

    /// Text and picture of cells named without their sheet are of one sheet, and cells that cannot be
    /// drawn are refused, not drawn as the whole sheet.
    #[test]
    fn cells_are_drawn_of_the_sheet_they_were_read_of() {
        let drawn = |target: Value, content: Value| drawn_as_read(&json!({ "target": target, "preview": true }), Some(&content))["target"].take();
        let read = json!({ "id": "sheet:2", "rows": [] });
        assert_eq!(drawn(json!({ "range": "A1:B2" }), read.clone()), json!({ "id": "sheet:2", "range": "A1:B2" }));
        assert_eq!(drawn(json!({ "cell": "B2" }), read.clone()), json!({ "id": "sheet:2", "cell": "B2" }));
        // A sheet the call names, no target, and a kit whose content has no part's id: as they are.
        for (target, content) in [
            (json!({ "id": "sheet:1", "range": "A1" }), read.clone()),
            (json!({ "part": "sheet:1", "cell": "A1" }), read.clone()),
            (json!({}), read.clone()),
            (Value::Null, read),
            (json!({ "range": "A1" }), json!({ "rows": [] })),
        ] {
            assert_eq!(drawn(target.clone(), content), target);
        }
        assert_eq!(drawn_as_read(&json!({ "preview": true }), None), json!({ "preview": true }));

        let of = |part: &str| {
            let manifest = json!({ "id": format!("kit.drawn{part}"), "name": "Kition Drawn", "version": "0.1.0",
                "formats": [{ "role": "edit", "extensions": [format!("drawn{part}")] }],
                "agent": { "prefix": format!("drawn{part}"), "partIds": part, "render": "file.render" } });
            KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
        };
        let params = |part: &str| Map::from_iter([("target".to_owned(), json!({ "id": format!("{part}:2"), "range": "A1:O400" }))]);
        let refusal = "`target.range` is `A1:O400`, 6000 cells: a picture has 5000 at most";
        assert_eq!(part_alone(of("sheet"), &params("sheet"), refusal), None);
        assert_eq!(part_alone(of("slide"), &params("slide"), refusal).map(|params| params["target"].clone()), Some(json!({ "id": "slide:2" })));
    }

    /// A kit whose parts are sheets is offered the cells beside the sheet, and one that takes no
    /// run context is told that a picture takes its `target`. What each kit takes, a diagnostic's
    /// `target` as the check tool gives it included, is taken by the schema of its own tool and by
    /// the unified one, in either order.
    #[test]
    fn a_kits_inspect_target_lists_what_it_takes() {
        let kit = |agent: Value| {
            let prefix = agent["prefix"].as_str().unwrap_or_default().to_owned();
            let manifest = json!({ "id": format!("kit.{prefix}"), "name": format!("Kition {prefix}"), "version": "0.1.0",
                "formats": [{ "role": "edit", "extensions": [prefix] }], "agent": agent });
            KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
        };
        let sheet = kit(json!({ "prefix": "partsheet", "partIds": "sheet", "render": "file.render" }));
        let page = kit(json!({ "prefix": "partpage", "partIds": "page", "render": "file.render", "on": "none" }));
        let slide = kit(json!({ "prefix": "partslide", "partIds": "slide", "render": "file.render" }));
        let (of_sheet, of_page, of_slide) = (inspect_target_schema(sheet), inspect_target_schema(page), inspect_target_schema(slide));
        assert_eq!(of_sheet["properties"]["range"]["type"], "string", "{of_sheet}");
        assert_eq!(of_sheet["properties"]["cell"]["type"], "string", "{of_sheet}");
        assert!(of_page["properties"].get("range").is_none(), "{of_page}");
        assert!(of_page["description"].as_str().is_some_and(|words| words.contains("`preview: true`")), "{of_page}");
        assert!(!of_slide["description"].as_str().unwrap_or_default().contains("`preview: true`"), "{of_slide}");

        let taken = [
            (sheet, vec![json!({ "id": "sheet:1", "range": "A1:J20" }), json!({ "part": "sheet:1", "cell": "B7" }), json!({ "range": "A1:B2" })]),
            (page, vec![json!({ "id": "page:p2" }), json!({ "id": "link:a6" }), json!({ "id": "field:name" }), json!({ "objectId": "field:name" })]),
            (slide, vec![json!({ "id": "slide:257" }), json!({ "part": "slide:257", "objectId": "shape:257/4" })]),
        ];
        let takes =
            |schema: &Value, target: &Value| jsonschema::validator_for(schema).unwrap_or_else(|error| panic!("{error}: {schema}")).is_valid(target);
        for order in [[sheet, page, slide], [slide, page, sheet]] {
            let unified = unified_specs(&order);
            let unified = unified.iter().find(|spec| spec.name == "kit_inspect").unwrap_or_else(|| panic!("kit_inspect"));
            for (kit, targets) in &taken {
                let own = inspect_target_schema(kit);
                for target in targets {
                    assert!(takes(&own, target), "{}: {target}: {own}", kit.name);
                    let every = &unified.input_schema["properties"]["target"];
                    assert!(takes(every, target), "{}: {target}: {every}", kit.name);
                }
                assert!(!takes(&own, &json!({ "id": "2" })), "{own}");
            }
        }
    }

    /// A kit that takes no run context (`agent.on: "none"`) is offered no `on`, `at` or run
    /// `target`, and a call that gives one is refused in one sentence naming the command's own
    /// parameter; with parts declared, `at.part` and `target` stay and `at.time` goes.
    /// A kit that takes no run context refuses a run's `target` in its own words whatever shape
    /// the target has (a string, another kit's part): before the target's shape is checked.
    #[tokio::test]
    async fn a_no_context_kit_refuses_any_target_in_its_own_words() {
        let manifest = json!({ "id": "kit.nonetgt", "name": "Kition None", "version": "0.1.0", "formats": [{ "role": "edit", "extensions": ["nonetgt"] }], "agent": { "prefix": "nonetgt", "on": "none" } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        crate::definitions::register([&kit]);
        let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
        for target in [json!("page:1"), json!({ "slide": 2 }), json!({ "sheet": "Data" })] {
            let input = json!({ "path": "a.nonetgt", "target": target, "steps": [{ "command": "shape.set", "params": {} }] });
            let refused =
                call(&kits, "nonetgt_run", &input).await.unwrap_or_else(|| panic!("a tool")).err().unwrap_or_else(|| panic!("refused: {target}"));
            assert!(
                refused.message.contains("`target` is not taken: the kit has no parts and takes no run context"),
                "{target}: {}",
                refused.message
            );
        }
    }

    #[test]
    fn a_kit_that_takes_no_run_context_refuses_on_at_and_target() {
        let manifest = |agent: Value| {
            let prefix = agent["prefix"].as_str().unwrap_or_default().to_owned();
            json!({ "id": format!("kit.{prefix}"), "name": "Kition None", "version": "0.1.0", "formats": [{ "role": "edit", "extensions": [prefix] }], "agent": agent })
        };
        let kit = KitDefinition::from_manifest(&manifest(json!({ "prefix": "nonectx", "on": "none" }))).unwrap_or_else(|error| panic!("{error}"));
        let specs = specs_of(kit);
        let run = specs.iter().find(|spec| spec.name == "nonectx_run").unwrap_or_else(|| panic!("run"));
        let step = &run.input_schema["properties"]["steps"]["items"]["properties"];
        assert!(step.get("on").is_none() && step.get("at").is_none(), "{step}");
        assert!(run.input_schema["properties"].get("target").is_none(), "{}", run.input_schema);
        let acts = std::collections::HashMap::from([(
            "shape.set".to_owned(),
            context::Acts::of(&json!({ "properties": { "ids": { "type": "array", "x-khp-role": "targets" }, "fill": {} } })),
        )]);
        let refused = |steps: Value, target: Option<Value>| {
            context::plan_for(kit, steps.as_array().map_or(&[][..], Vec::as_slice), target.as_ref(), &acts, true)
                .err()
                .unwrap_or_else(|| panic!("refused: {steps}"))
        };
        let on = refused(json!([{ "command": "shape.set", "on": ["shape:1"], "params": { "fill": "red" } }]), None);
        assert_eq!(on.code, ErrorCode::InvalidParams);
        assert!(
            on.message.contains(
                "step 0: `on` is not taken: the kit takes no run context, and `shape.set` takes what it acts on in `params.ids`: [<id>, ...]"
            ),
            "{}",
            on.message
        );
        let time = refused(json!([{ "command": "shape.set", "at": { "time": 2 }, "params": { "ids": ["shape:1"] } }]), None);
        assert!(time.message.contains("`at.time` is not taken"), "{}", time.message);
        let part = refused(json!([{ "command": "shape.set", "at": { "part": { "page": 1 } }, "params": { "ids": ["shape:1"] } }]), None);
        assert!(part.message.contains("`at.part` is not taken"), "{}", part.message);
        let target = refused(json!([{ "command": "shape.set", "params": { "ids": ["shape:1"] } }]), Some(json!({ "page": 1 })));
        assert!(target.message.contains("`target` is not taken: the kit has no parts and takes no run context"), "{}", target.message);
        assert!(context::plan_for(kit, &[json!({ "command": "shape.set", "params": { "ids": ["shape:1"] } })], None, &acts, true).is_ok());
        // With parts declared, a part is still named; a time is not.
        let parted = KitDefinition::from_manifest(&manifest(json!({ "prefix": "nonepart", "on": "none", "partIds": "page" })))
            .unwrap_or_else(|error| panic!("{error}"));
        let specs = specs_of(parted);
        let run = specs.iter().find(|spec| spec.name == "nonepart_run").unwrap_or_else(|| panic!("run"));
        let step = &run.input_schema["properties"]["steps"]["items"]["properties"];
        assert!(step.get("on").is_none() && step["at"]["properties"].get("time").is_none() && step["at"]["properties"]["part"].is_object(), "{step}");
        assert!(run.input_schema["properties"]["target"].is_object());
        let time =
            context::plan_for(parted, &[json!({ "command": "shape.set", "at": { "time": 1 }, "params": { "ids": ["shape:1"] } })], None, &acts, true)
                .err()
                .unwrap_or_else(|| panic!("a time is refused"));
        assert!(time.message.contains("`at.time` is not taken"), "{}", time.message);
    }

    /// Motion's native file operations run before the editor's steps (R2): the answer lists them at
    /// their places in the call and says when one ran ahead of a step given before it; a failure
    /// lists the ones that ran as `completed` (they stay), beside what the editor rolled back.
    #[test]
    fn native_steps_that_ran_are_reported_where_they_stand() {
        let native = vec![(1, json!({ "command": "media.probe", "changed": false })), (3, json!({ "command": "media.trim", "changed": false }))];
        let positions = [0, 2];
        // The editor rolled its two steps back: the native ones stay, in the call's order.
        let told = json!({ "step": 1, "completed": [], "rolledBack": [{ "command": "layer.add" }] });
        let failure =
            KitToolError::new(ErrorCode::COMMAND_FAILED, "failed").with_output(json!({ "completed": [], "rolledBack": told["rolledBack"] }));
        let failure = with_native_failure(failure, &native, &positions);
        let output = failure.output.clone().unwrap_or_default();
        assert_eq!(commands_of(&output["completed"]), ["media.probe", "media.trim"], "{output}");
        assert_eq!(commands_of(&output["rolledBack"]), ["layer.add"], "{output}");
        assert!(
            failure.message.contains("step 1 (`media.probe`), step 3 (`media.trim`) ran before the editor's steps")
                && failure.message.contains("stay"),
            "{}",
            failure.message
        );
        // An editor that said nothing of its own steps (no completion arrays): the native steps
        // that ran are listed all the same.
        let silent = with_native_failure(KitToolError::new(ErrorCode::NotAllowed, "held").at(Some(2)), &native[..1], &positions);
        let output = silent.output.clone().unwrap_or_default();
        assert_eq!(commands_of(&output["completed"]), ["media.probe"], "{output}");
        assert!(output.get("saved").is_none(), "the editor said nothing of its save: {output}");
        // A native step that fails after another ran: that one stays, no editor step ran.
        let failed = native_failed(KitToolError::new(ErrorCode::Failed, "step 3 (`media.trim`): no such file.").at(Some(3)), &native[..1]);
        assert_eq!(commands_of(&failed.output.clone().unwrap_or_default()["completed"]), ["media.probe"]);
        assert!(failed.message.contains("none of the editor's steps ran"), "{}", failed.message);
        // Success: in the call's order, and the answer says a native step ran ahead.
        let mut answer = json!({ "completed": [{ "command": "layer.add" }, { "command": "layer.set" }], "saved": true });
        with_native_answer(&mut answer, native.clone(), &positions);
        assert_eq!(commands_of(&answer["completed"]), ["layer.add", "media.probe", "layer.set", "media.trim"], "{answer}");
        assert!(answer["note"].as_str().is_some_and(|note| note.contains("before the editor's steps")), "{answer}");
        // Native steps given first ran in order: nothing to say.
        let mut answer = json!({ "completed": [{ "command": "layer.add" }] });
        with_native_answer(&mut answer, vec![(0, json!({ "command": "media.probe" }))], &[1]);
        assert!(answer.get("note").is_none(), "{answer}");
        // A terminal close: every native step ran; `notRun` counts the editor's steps that did not.
        let mut answer = json!({ "completed": [{ "command": "file.close", "result": { "closed": true } }] });
        with_native_answer(&mut answer, native, &[0, 2]);
        assert_eq!((answer["completed"].as_array().map(Vec::len), answer["notRun"].clone()), (Some(3), json!(1)), "{answer}");
    }

    fn commands_of(list: &Value) -> Vec<String> {
        list.as_array().into_iter().flatten().filter_map(|entry| entry["command"].as_str().map(str::to_owned)).collect()
    }

    fn view_with(summary: &str) -> DocumentView {
        DocumentView {
            kit_id: "kit.x",
            document_id: "d1".to_owned(),
            path: Some("a.x".to_owned()),
            title: "a.x".to_owned(),
            format: "x".to_owned(),
            read_only: false,
            dirty: true,
            can_undo: true,
            can_redo: false,
            conflict: false,
            encrypted: false,
            version: 1,
            summary: summary.to_owned(),
            details: Map::new(),
            warnings: Vec::new(),
        }
    }

    /// A failed run on a document with unsaved edits (R2): `completed` lists only steps whose edits
    /// stay, `rolledBack` only steps taken back as verified. The state an undo left is verified
    /// against the version before the call: a valid empty change set is back; a change set with
    /// changes is not back; no change set (history that does not reach back, a malformed answer)
    /// cannot say, and neither list is answered. No undo made keeps every step as `completed`; a
    /// document closed without saving whose reopening failed is rolled back and says it is closed.
    /// (The same outcomes through a kit: `tests/headless_runs.rs`, `rollback_*`.)
    #[test]
    fn a_rollback_reports_only_what_it_verified() {
        let empty = json!({ "changes": { "created": [], "changed": [], "moved": [], "deleted": [] }, "version": "AQ==" });
        assert_eq!(change_set_verdict(&empty), Verified::Back);
        let residual = json!({ "changes": { "created": [], "changed": [{ "id": "n1" }], "moved": [], "deleted": [] } });
        assert_eq!(change_set_verdict(&residual), Verified::Differs);
        let counted = json!({ "changes": { "created": [], "changed": [], "moved": [], "deleted": [], "unnamed": { "Media": { "changed": 1 } } } });
        assert_eq!(change_set_verdict(&counted), Verified::Differs, "changes counted, not listed, are changes");
        for unknown in
            [json!({ "changes": null, "unavailable": "too old" }), json!({ "changes": {} }), json!({ "changes": { "created": [] } }), json!({})]
        {
            assert!(matches!(change_set_verdict(&unknown), Verified::Unknown(_)), "{unknown}");
        }
        let view = view_with("before");
        let done = vec![json!({ "command": "text.append" }), json!({ "command": "text.append" }), json!({ "command": "text.append" })];
        let report = |restored: Restored| rollback_report("a.x", done.clone(), &restored, &view);
        // Every undo made and verified back.
        let (told, output) = report(undone_outcome(&view, 3, 3, None, Some(view_with("before")), Verified::Back));
        assert_eq!((output["completed"].clone(), output["rolledBack"].as_array().map(Vec::len)), (json!([]), Some(3)), "{output}");
        assert!(told.contains("were rolled back"), "{told}");
        // Some undos made, the state they left verified back (one undo took two steps back).
        let (_, output) = report(undone_outcome(&view, 3, 2, Some("the kit had nothing more to undo".into()), Some(view_with("b")), Verified::Back));
        assert_eq!(output["rolledBack"].as_array().map(Vec::len), Some(3), "{output}");
        // Every undo made, the document differs from before the call.
        let (told, output) = report(undone_outcome(&view, 3, 3, None, Some(view_with("after")), Verified::Differs));
        assert!(output.get("completed").is_none() && output.get("rolledBack").is_none(), "{output}");
        assert!(told.contains("did not return the document to its state before the call") && told.contains("not all rolled back"), "{told}");
        // Every undo made, nothing to verify by: not known, never rolled back.
        let (told, output) = report(undone_outcome(&view, 3, 3, None, Some(view_with("after")), Verified::Unknown("no version".into())));
        assert!(output.get("completed").is_none() && output.get("rolledBack").is_none(), "{output}");
        assert!(told.contains("is not known") && told.contains("no version"), "{told}");
        // Two of three undos made, then the state cannot be verified.
        let (told, output) = report(undone_outcome(&view, 3, 2, Some("x".into()), Some(view_with("partly")), Verified::Unknown("no version".into())));
        assert!(output.get("completed").is_none() && output.get("rolledBack").is_none(), "{output}");
        assert!(told.contains("is not known") && told.contains("2 of the 3 undo(s)"), "{told}");
        assert_eq!(output["document"]["summary"], "partly", "the document as it is now: {output}");
        // No undo made on the document the call began on: every step stays.
        let (told, output) = report(no_undo_outcome(Some("a system write is in no undo history".to_owned()), view_with("after"), true));
        assert_eq!(output["completed"].as_array().map(Vec::len), Some(3), "{output}");
        assert!(output.get("rolledBack").is_none() && told.contains("could not be rolled back"), "{told}");
        // No undo made, and the document is not the one the call began on (its kit stopped): which
        // steps stay is not known, and none is listed.
        let (told, output) = report(no_undo_outcome(Some("the kit stopped".to_owned()), view_with("after"), false));
        assert!(output.get("completed").is_none() && output.get("rolledBack").is_none(), "{output}");
        assert!(told.contains("is not known"), "{told}");
        // No step changed it: nothing to take back.
        let (_, output) = report(no_undo_outcome(None, view_with("before"), true));
        assert_eq!(output["rolledBack"].as_array().map(Vec::len), Some(3), "{output}");
        // A change set whose extra member is neither a list nor a map is no change set.
        let malformed = json!({ "changes": { "created": [], "changed": [], "moved": [], "deleted": [], "unnamed": 1 } });
        assert!(matches!(change_set_verdict(&malformed), Verified::Unknown(_)), "{malformed}");
        // Closed without saving, not opened again.
        let (told, output) = report(Restored::Discarded("the kit stopped".to_owned()));
        assert_eq!((output["rolledBack"].as_array().map(Vec::len), output["closed"].clone()), (Some(3), json!(true)), "{output}");
        assert!(told.contains("opening it again failed"), "{told}");
    }

    /// A failure that may pass later (a busy or restarted kit) is retryable only when the steps
    /// before it were taken back, or none ran: otherwise the same call would run them twice.
    #[test]
    fn a_failure_whose_steps_may_stay_is_not_retryable() {
        let view = view_with("now");
        let retryable = |restored: Restored, ran: usize| {
            let busy = KitToolError::new(ErrorCode::Unavailable, "busy.");
            with_rollback(busy, "a.x", vec![json!({ "command": "text.append" }); ran], &restored, &view).retryable
        };
        assert!(retryable(Restored::Back(view_with("before")), 2));
        assert!(retryable(Restored::Discarded("x".to_owned()), 2));
        assert!(!retryable(Restored::Kept("x".to_owned()), 2));
        assert!(!retryable(Restored::NotBack("x".to_owned(), view_with("after")), 2));
        assert!(!retryable(Restored::Unknown("x".to_owned(), view_with("after")), 2));
        assert!(!retryable(Restored::Lost("x".to_owned()), 2));
        assert!(retryable(Restored::Lost("x".to_owned()), 0), "no step ran before it");
    }

    /// Every refusal is checked before anything runs, and the earliest step's is answered (C7):
    /// a later step's `at.time`, run-context or editor-only refusal never hides an earlier step's
    /// own error, and for one step its own error comes first.
    #[tokio::test]
    async fn the_earliest_steps_refusal_is_answered() {
        let manifest = json!({ "id": "kit.earliest", "name": "Earliest", "version": "0.1.0", "formats": [{ "role": "edit", "extensions": ["earliest"] }],
            "agent": { "prefix": "earliest", "on": "none", "editorOnly": { "shape.insert": "shape.add" } } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        crate::definitions::register([&kit]);
        let acts = std::collections::HashMap::new();
        let index = |steps: Value| {
            context::plan_for(kit, steps.as_array().map_or(&[][..], Vec::as_slice), None, &acts, true)
                .err()
                .map(|error| (error.index, error.message))
                .unwrap_or_else(|| panic!("refused: {steps}"))
        };
        let bad = json!({ "command": "shape.set", "params": 5 });
        let (at, message) = index(json!([bad, { "command": "shape.set", "at": { "time": 2 } }]));
        assert_eq!(at, Some(0), "{message}");
        assert!(message.contains("`params` is 5"), "{message}");
        let (at, message) = index(json!([bad, { "command": "shape.set", "on": ["shape:1"] }]));
        assert_eq!(at, Some(0), "{message}");
        let (at, message) = index(json!([{ "command": "shape.set", "as": "a" }, { "command": "shape.set", "params": { "id": "$b" } }, bad]));
        assert_eq!(at, Some(1), "{message}");
        // One step: its own error, then its context's, then its time's.
        let (at, message) = index(json!([{ "command": "shape.set", "params": 5, "on": ["shape:1"], "at": { "time": 2 } }]));
        assert_eq!(at, Some(0));
        assert!(message.contains("`params` is 5"), "{message}");
        let (_, message) = index(json!([{ "command": "shape.set", "on": ["shape:1"], "at": { "time": 2 } }]));
        assert!(message.contains("`on` is not taken"), "{message}");
        // An editor-only command is refused before the kit is asked anything, after an earlier
        // step's own refusal.
        let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
        let kits = &kits;
        let refused = |steps: Value| async move {
            let input = json!({ "path": "a.earliest", "steps": steps });
            let refused = call(kits, "earliest_run", &input).await.unwrap_or_else(|| panic!("a tool")).err().unwrap_or_else(|| panic!("refused"));
            (refused.index, refused.message)
        };
        let (at, message) = refused(json!([bad, { "command": "shape.insert" }])).await;
        assert_eq!(at, Some(0), "{message}");
        let (at, message) = refused(json!([{ "command": "shape.set", "at": { "time": 1 } }, { "command": "shape.insert" }])).await;
        assert_eq!(at, Some(0), "{message}");
        assert!(message.contains("`at.time` is not taken"), "{message}");
        let (at, message) = refused(json!([{ "command": "shape.set" }, { "command": "shape.insert", "at": { "time": 1 } }])).await;
        assert_eq!(at, Some(1), "{message}");
        assert!(message.contains("`shape.insert` is the editor's"), "{message}");
        // A `$name` of a later step is checked against the whole run: step 0's forward reference
        // comes before step 1's editor-only command.
        let forward =
            json!([{ "command": "shape.set", "params": { "id": "$p" } }, { "command": "shape.insert" }, { "command": "shape.set", "as": "p" }]);
        let (at, message) = refused(forward).await;
        assert_eq!(at, Some(0), "{message}");
        assert!(message.contains("runs later"), "{message}");
        // A refusal of a time names the time received (R11).
        let (_, message) = index(json!([{ "command": "shape.set", "at": { "time": 2.5 } }]));
        assert!(message.contains("(given 2.5)"), "{message}");
    }

    /// The refusals made before anything is read, and an editor's refusal of a call context, carry
    /// their step's index, so an earlier step's own refusal comes first (C7): step 0's `params` that
    /// are not an object before step 1's export command (its path out of the workspace, or the
    /// command itself) or its name, and before step 1's `on` in an editor that takes no context; an
    /// editor's refusal of `at` names the time it was given.
    #[test]
    fn earlier_steps_come_before_export_name_and_editor_context_refusals() {
        let manifest = json!({ "id": "kit.earlyexport", "name": "Early", "version": "0.1.0", "formats": [{ "role": "edit", "extensions": ["early"] }], "exports": [{ "extension": "pdf" }],
            "agent": { "prefix": "earlyexport", "export": { "command": "file.export", "data": "data" } } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
        let bad = json!({ "command": "text.append", "params": 5 });
        for later in [
            json!({ "command": "file.export", "params": { "path": "../outside" } }),
            json!({ "command": "file.export", "params": {} }),
            json!({ "command": "text.append", "params": {}, "as": "1bad" }),
        ] {
            let refused = refuse_early(&kits, kit, &[bad.clone(), later.clone()]).err().unwrap_or_else(|| panic!("refused: {later}"));
            assert_eq!(refused.index, Some(0), "{later}: {}", refused.message);
        }
        let refused = refuse_early(&kits, kit, &[json!({ "command": "text.append" }), json!({ "command": "file.export", "params": {} })]).err();
        assert_eq!(refused.map(|error| error.index), Some(Some(1)), "the export step's own index");
        // An editor that takes no call context: step 1's `on` is refused at step 1.
        let steps = [bad, json!({ "command": "shape.set", "on": ["shape:1"] })];
        let context = context::refuse_in_editor(&json!({}), &steps, "a.early", "Early").err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(context.index, Some(1), "{}", context.message);
        let own = context::refuse_params(&steps).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(context::earliest(vec![context, own]).and_then(|error| error.index), Some(0));
        let timed = context::refuse_in_editor(&json!({}), &[json!({ "command": "shape.set", "at": { "time": 2.5 } })], "a.early", "Early")
            .err()
            .unwrap_or_else(|| panic!("refused"));
        assert!(timed.message.contains("2.5"), "{}", timed.message);
    }

    /// An agent's `edit.undo` or `edit.redo` whose `params` is not an object is refused at its
    /// step as any other command's (S3), not run with the value replaced: `null` too, as the run
    /// tool's schema gives `params` as an object. Only omitted `params` are defaulted.
    #[test]
    fn an_undo_whose_params_are_not_an_object_is_refused() {
        crate::definitions::fixture_kits();
        let manifest = json!({ "id": "kit.undoparams", "name": "X", "formats": [{ "id": "x", "extensions": ["undoparams"], "role": "edit" }], "agent": { "prefix": "undoparams" } });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        for params in [json!("agent"), json!(3), json!([]), Value::Null] {
            let steps = in_agent_scope(&[json!({ "command": "text.append" }), json!({ "command": "edit.undo", "params": params })]);
            assert_eq!(steps[1]["params"], params, "left as given");
            let refused = context::plan_for(kit, &steps, None, &Default::default(), true).err().unwrap_or_else(|| panic!("refused: {params}"));
            assert_eq!((refused.code, refused.index), (ErrorCode::InvalidParams, Some(1)), "{}", refused.message);
        }
        let steps = in_agent_scope(&[json!({ "command": "edit.redo" })]);
        assert_eq!(steps[0]["params"], json!({ "scope": "agent" }));
        let refused = context::plan_for(kit, &[json!({ "command": "text.append", "params": null })], None, &Default::default(), true).err();
        assert_eq!(refused.map(|refused| (refused.code, refused.index)), Some((ErrorCode::InvalidParams, Some(0))), "any command's null params");
        // The paths that send the steps as given check the same.
        let refused = context::refuse_params(&[json!({ "command": "text.append" }), json!({ "command": "edit.undo", "params": null })]).err();
        assert_eq!(refused.map(|refused| (refused.code, refused.index)), Some((ErrorCode::InvalidParams, Some(1))));
        assert!(context::refuse_params(&[json!({ "command": "edit.undo" }), json!({ "command": "text.append", "params": {} })]).is_ok());
    }

    /// A parameter that names objects of a type whose tool ids carry a prefix says that id form
    /// when its value has the wrong type, and so does a refusal of a step's `on`; the run tool's
    /// `on` lists the kit's id forms.
    #[test]
    fn refusals_of_ids_state_the_typed_id_form() {
        let described = json!({ "types": {
            "Layer": { "toolId": { "field": "number", "prefix": "layer:" } },
            "Shape": { "toolId": { "field": "number", "prefix": "shape:" } },
            "Plain": {}
        } });
        let acts = context::with_id_forms(
            std::collections::HashMap::from([(
                "layer.set".to_owned(),
                context::Acts::of(&json!({ "properties": {
                    "id": { "type": "string", "x-khp-role": "targets", "x-khp-types": ["Layer"], "x-khp-index": "#" },
                    "under": { "type": "string", "x-khp-role": "object", "x-khp-types": ["Layer", "Shape"] },
                    "name": { "type": "string" }
                } })),
            )]),
            Some(&described),
        );
        let declared = &acts["layer.set"];
        let refused = declared.refuse_unknown("layer.set", Some(&json!({ "id": true })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(refused.message, "`layer.set`: `id` is true: expected a string; it takes a `layer:…` id, as the inspect tool lists it");
        let refused = declared.refuse_unknown("layer.set", Some(&json!({ "under": [1] })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert!(refused.message.ends_with("it takes a `layer:…` or `shape:…` id, as the inspect tool lists it"), "{}", refused.message);
        let refused = declared.refuse_unknown("layer.set", Some(&json!({ "name": 3 })), &[], None).err().unwrap_or_else(|| panic!("refused"));
        assert_eq!(refused.message, "`layer.set`: `name` is 3: expected a string", "no id form for a value that names nothing");
        let kit = KitDefinition::from_manifest(&json!({ "id": "kit.idforms", "name": "Kition IdForms", "version": "0.1.0",
            "formats": [{ "role": "edit", "extensions": ["idforms"] }], "agent": { "prefix": "idforms" } }))
        .unwrap_or_else(|error| panic!("{error}"));
        let place = context::plan_for(kit, &[json!({ "command": "layer.set", "on": ["#2"], "params": { "name": "A" } })], None, &acts, true)
            .err()
            .unwrap_or_else(|| panic!("a place in `on` is refused"));
        assert!(place.message.contains("give the object's id as the inspect tool lists it (a `layer:…` id)"), "{}", place.message);
        let empty = context::plan_for(kit, &[json!({ "command": "layer.set", "on": [], "params": { "name": "A" } })], None, &acts, true)
            .err()
            .unwrap_or_else(|| panic!("an empty `on` is refused"));
        assert!(empty.message.contains("(`layer:…` ids for `layer.set`)"), "{}", empty.message);
        let specs = specs_described(kit, Some(&described));
        let run = specs.iter().find(|spec| spec.name == "idforms_run").unwrap_or_else(|| panic!("run"));
        let on = run.input_schema["properties"]["steps"]["items"]["properties"]["on"]["description"].as_str().unwrap_or_default();
        assert!(on.contains("(`layer:…` or `shape:…`)"), "{on}");
    }

    #[test]
    fn a_long_step_result_is_cut_to_fit_and_says_so() {
        let families: Vec<Value> = (0..2000).map(|i| json!({ "family": format!("Font {i}"), "styles": ["Regular", "Bold"] })).collect();
        let entry = step_entry("text.fonts", false, Some(json!({ "count": 2000, "families": families })));
        assert!(entry["result"].to_string().len() <= STEP_RESULT_LIMIT + 200, "{}", entry["result"].to_string().len());
        assert_eq!(entry["truncated"]["field"], "families");
        assert_eq!(entry["truncated"]["total"], 2000);
        assert_eq!(entry["result"]["count"], 2000, "the kit's own count stays");
        let small = step_entry("shape.insert", true, Some(json!({ "id": 24 })));
        assert!(small.get("truncated").is_none());
    }

    /// regressions/issue-cut-page-skips-items: what a page said of its end no longer holds once
    /// the list is cut, and a `next` of the whole page would skip what was not given.
    #[test]
    fn a_page_cut_to_fit_does_not_say_it_was_given_whole() {
        let item = |i: usize| json!({ "id": format!("record:{i}"), "text": "x".repeat(1500) });
        let page = |from: usize, len: usize| (from..from + len).map(item).collect::<Vec<_>>();
        for ends in [
            json!({ "from": 1, "to": 50, "next": { "command": "file.read", "params": { "cursor": "50" } } }),
            json!({ "from": 1, "to": 50 }),
            json!({ "next": "50" }),
            json!({ "offset": 0, "returned": 50, "nextOffset": 50 }),
        ] {
            let mut answer = ends.clone();
            answer["records"] = json!(page(0, 50));
            answer["total"] = json!(70);
            let entry = step_entry("file.read", false, Some(answer));
            let shown = entry["truncated"]["shown"].as_u64().unwrap_or_default();
            assert!(shown > 0 && shown < 50, "{ends}: {}", entry["truncated"]);
            assert_eq!(entry["result"]["records"].as_array().map(Vec::len), usize::try_from(shown).ok());
            for told in ["to", "next", "nextOffset", "returned"] {
                assert!(entry["result"].get(told).is_none(), "{ends}: `{told}` speaks of the whole page: {}", entry["result"][told]);
            }
            assert_eq!(entry["result"]["total"], 70, "how many there are stays");
            let hint = entry["truncated"]["hint"].as_str().unwrap_or_default();
            assert!(hint.contains(&format!("`limit`: {shown}")), "it says how to read on: {hint}");
        }
        // A page that fits keeps all it says.
        let fits = json!({ "records": page(0, 2), "from": 1, "to": 2, "total": 70, "next": "2" });
        assert_eq!(step_entry("file.read", false, Some(fits.clone()))["result"], fits);
    }

    #[test]
    fn a_search_lists_one_line_per_command_and_the_schema_on_request() {
        let command = json!({
            "id": "file.new", "title": "New slide", "enabled": true,
            "description": "Starts a new presentation, from a theme and slide size or blank, replacing the open one in this session. More words.",
            "params": { "type": "object", "required": ["theme"], "properties": {
                "blank": { "type": "boolean" },
                "size": { "type": "array", "items": { "type": "number" }, "description": "[w, h] in points" },
                "theme": { "type": "string" },
                "fit": { "enum": ["fill", "fit"] }
            } }
        });
        let brief = brief_command(command.clone());
        assert_eq!(brief["params"], "{blank?: boolean, fit?: fill|fit, size?: number[] ([w, h] in points), theme: string}");
        assert_eq!(brief["description"], "Starts a new presentation, from a theme and slide size or blank, replacing the open one in this session.");
        let listed = listed_commands_with("new", vec![command.clone()], false);
        assert!(listed.output["commands"][0]["params"].is_string(), "a search lists one line");
        let detailed = listed_commands_with("new", vec![command.clone()], true);
        assert!(detailed.output["commands"][0]["params"]["properties"].is_object(), "detail lists the schema (KHP A5)");
        let by_id = listed_commands_with("file.new", vec![command], false);
        assert!(by_id.output["commands"][0]["params"]["properties"].is_object(), "a command named by its id is listed in full");
    }

    #[test]
    fn a_listed_schema_drops_what_repeats_it() {
        let params = json!({
            "type": "object",
            "description": "{text, id?: shape, slide?: index} → {index, thread}",
            "properties": {
                "text": { "type": "string" },
                "id": { "description": "an id", "oneOf": [{ "type": "integer" }, { "type": "string" }] },
                "slide": { "type": "integer", "description": "a position counted from 0 (the first is 0)" },
                "created": { "description": "created (no type given)" }
            }
        });
        let lean = lean_params(&params);
        assert!(lean.get("description").is_none(), "{lean}");
        assert_eq!(lean["returns"], "{index, thread}");
        assert!(lean["properties"]["id"].get("description").is_none() && lean["properties"]["created"].get("description").is_none());
        assert_eq!(lean["properties"]["slide"]["description"], "a position counted from 0 (the first is 0)", "what the type does not say stays");
        let notes_only = json!({ "type": "object", "description": "{} — delete selected items" });
        assert_eq!(lean_params(&notes_only), notes_only, "a schema without properties keeps its notes");
    }

    #[test]
    fn a_run_step_says_only_what_is_news() {
        assert_eq!(step_entry("format.bold", true, Some(Value::Null)), json!({ "command": "format.bold" }));
        assert_eq!(step_entry("shape.insert", true, Some(json!({ "id": 24 }))), json!({ "command": "shape.insert", "result": { "id": 24 } }));
        assert_eq!(step_entry("time.set", false, None), json!({ "command": "time.set", "changed": false }));
        let mut answer =
            json!({ "completed": [{ "command": "a", "changed": true, "result": null }, { "command": "b", "changed": false, "result": 3 }] });
        lean_completed(&mut answer);
        assert_eq!(answer["completed"], json!([{ "command": "a" }, { "command": "b", "changed": false, "result": 3 }]));
    }

    #[test]
    fn a_search_counts_the_commands_with_every_word_apart() {
        let command = |id: &str, all: bool| json!({ "id": id, "title": id, "params": {}, "allWords": all, "closest": false });
        let out = listed_commands("layer timing", vec![command("layer.timing", true), command("layer.newText", false), command("time.set", false)]);
        assert_eq!(out.summary, "1 commands have every word of `layer timing`, 2 more some of them");
        let out = listed_commands("layer zebra", vec![command("layer.newText", false)]);
        assert!(out.summary.starts_with("No command has every word of `layer zebra`; 1 have some of them"), "{}", out.summary);
    }

    #[test]
    fn listed_commands_carry_their_parameter_schemas() {
        crate::definitions::fixture_kits();
        let schema = json!({ "type": "object", "properties": { "x": { "type": "integer", "description": "Column, from 0." } }, "required": ["x"] });
        let listed = compact_command(json!({ "id": "cell.set", "title": "Set Cell", "params": schema, "enabled": true }));
        assert_eq!(listed["params"], schema, "a schema, never the notation text (KHP A5)");
        assert!(listed.get("enabled").is_none());
        let disabled = compact_command(json!({ "id": "edit.undo", "title": "Undo", "params": { "type": "object" }, "enabled": false }));
        assert_eq!(disabled["enabled"], false);
        assert!(listed.get("description").is_none() && listed.get("output").is_none(), "nothing the kit did not say");
    }

    #[test]
    fn listed_commands_say_what_they_do_and_what_they_answer() {
        let output = json!({ "type": "object", "properties": { "value": {} } });
        let listed = compact_command(json!({
            "id": "cell.get",
            "title": "Get Cell",
            "description": "Reads one cell's value and formula without changing the sheet; use it before cell.set.",
            "params": { "type": "object" },
            "output": output,
            "enabled": true,
        }));
        assert_eq!(listed["description"], "Reads one cell's value and formula without changing the sheet; use it before cell.set.");
        assert_eq!(listed["output"], output, "a read command's answer shape (KHP A1)");
    }

    #[test]
    fn a_commands_detail_says_what_it_acts_on_and_what_editor_state_it_reads() {
        let command = |params: Value| json!({ "id": "shape.upper", "title": "Upper-case", "params": params, "enabled": true });
        let declared = json!({
            "type": "object",
            "x-khp-reads": ["selection", "part"],
            "properties": { "ids": { "type": "array", "items": { "type": "string" }, "x-khp-role": "targets" } }
        });
        let detail = detailed_command(command(declared.clone()));
        assert_eq!(detail["targets"], json!({ "param": "ids", "takes": "a list of ids" }));
        assert_eq!(detail["reads"], json!(["selection", "part"]));
        assert_eq!(
            detail["params"],
            json!({ "type": "object", "properties": { "ids": { "type": "array", "items": { "type": "string" } } } }),
            "said once, beside the schema"
        );
        let one = detailed_command(command(json!({ "properties": { "id": { "type": "string", "x-khp-role": "targets" } } })));
        assert_eq!(one["targets"]["takes"], "one id");
        let plain = detailed_command(command(json!({ "type": "object" })));
        assert!(plain.get("targets").is_none() && plain.get("reads").is_none(), "{plain}");
        let brief = brief_command(command(declared));
        assert_eq!(brief["params"], "{ids?: string[]}", "the one-line form stays one line");
    }

    /// A command that reads the editor's mode or active object, which no call context
    /// sets, says so in both forms the commands tool answers, so the model sets them in the run.
    #[test]
    fn a_command_that_reads_the_mode_or_the_active_object_says_to_set_it_in_the_run() {
        let command =
            |reads: Value| json!({ "id": "mesh.extrude", "title": "Extrude", "params": { "type": "object", "x-khp-reads": reads }, "enabled": true });
        for form in [detailed_command(command(json!(["mode", "selection"]))), brief_command(command(json!(["mode", "selection"])))] {
            let needs = form["dependsOn"].as_str().unwrap_or_default();
            assert!(needs.contains("mode") && needs.contains("same run") && !needs.contains("active"), "{form}");
        }
        let active = detailed_command(command(json!(["active"])));
        assert!(active["dependsOn"].as_str().is_some_and(|needs| needs.contains("active")), "{active}");
        assert_eq!(active["reads"], json!(["active"]));
        let set_by_context = brief_command(command(json!(["selection", "part", "time"])));
        assert!(set_by_context.get("dependsOn").is_none(), "the call context sets those: {set_by_context}");
    }

    /// a command that reads the selected area (`area`, a photo kit's marquee),
    /// which no call context sets, says so as it does for the mode and the active object.
    #[test]
    fn a_command_that_reads_the_selected_area_says_to_set_it_in_the_run() {
        let command = json!({ "id": "selection.fill", "title": "Fill", "params": { "type": "object", "x-khp-reads": ["area"] }, "enabled": true });
        let detailed = detailed_command(command.clone());
        assert!(detailed["dependsOn"].as_str().is_some_and(|needs| needs.contains("`area`") && needs.contains("same run")), "{detailed}");
        assert_eq!(detailed["reads"], json!(["area"]));
        assert!(brief_command(command)["dependsOn"].as_str().is_some_and(|needs| needs.contains("`area`")));
    }

    /// The unified tools' texts hold for every kit, whichever comes first: they were the first
    /// kit's with its words replaced, so Doc's `doc` made `.docx` read `.filex`.
    #[test]
    fn unified_texts_name_every_kits_files_whichever_kit_is_first() {
        let mut kits = crate::definitions::fixture_kits();
        assert!(kits.len() > 1);
        assert!(unified_specs(&[]).is_empty() && unified_offered(&[]).is_empty());
        let described = |specs: &[KitToolSpec]| specs.iter().map(|spec| (spec.name.clone(), spec.description.clone())).collect::<Vec<_>>();
        for _ in 0..kits.len() {
            let first = kits[0];
            let specs = unified_specs(&kits);
            assert_eq!(specs.len(), Action::ALL.len());
            for spec in &specs {
                assert!(parse_unified(&spec.name).is_some(), "{}", spec.name);
                let path = spec.input_schema["properties"]["path"]["description"].as_str().unwrap_or_default();
                if spec.name != "kit_create" {
                    for kit in &kits {
                        assert!(path.contains(&format!("{}: {}", kit.name, kit.agent.formats)), "{} first, {}: {path}", first.name, spec.name);
                    }
                }
                // No tool of one kit is named: the server has the unified ones alone.
                let text = format!("{} {}", spec.description, spec.input_schema);
                for action in Action::ALL {
                    let own = format!("{}_{}", first.agent.prefix, action.suffix());
                    assert!(!text.contains(&own), "{} names {own}", spec.name);
                }
                if spec.name == "kit_export" {
                    for kit in &kits {
                        let Some(export) = &kit.agent.export else { continue };
                        assert!(spec.description.contains(&format!("{} {}", kit.name, export::listed(export))), "{}", spec.description);
                    }
                }
            }
            // One kit alone keeps its own words, under the unified names.
            let alone = unified_specs(&[first]);
            let inspect = alone.iter().find(|spec| spec.name == "kit_inspect").unwrap_or_else(|| panic!("kit_inspect is offered"));
            assert_eq!(inspect.input_schema["properties"]["path"], path_property(first));
            assert!(inspect.description.starts_with(&format!("Inspect a {} in {}.", first.agent.noun, first.name)), "{}", inspect.description);

            // Which kit is first changes the order of the lists and nothing else in the descriptions, and
            // nothing at all in the arguments.
            kits.rotate_left(1);
            let rotated = unified_specs(&kits);
            for ((name, one), (_, other)) in described(&specs).into_iter().zip(described(&rotated)) {
                if name != "kit_create" && name != "kit_export" {
                    assert_eq!(one, other, "{name}");
                }
            }
            for (one, other) in specs.iter().zip(&rotated) {
                assert_eq!(one.input_schema, other.input_schema, "{}", one.name);
            }
        }
    }

    /// A unified tool takes every argument that a kit's own tool takes: they were the first kit's alone, so
    /// Board, which takes no `on`, hid it from the agent for every file.
    #[test]
    fn a_unified_tool_takes_what_every_kits_own_tool_takes() {
        /// The names of the arguments in `schema`, those inside them after a dot.
        fn arguments(schema: &Value, within: &str, all: &mut std::collections::BTreeSet<String>) {
            for (name, argument) in schema["properties"].as_object().into_iter().flatten() {
                let name = format!("{within}{name}");
                arguments(argument, &format!("{name}."), all);
                arguments(&argument["items"], &format!("{name}."), all);
                all.insert(name);
            }
        }
        let listed = |schema: &Value| {
            let mut all = std::collections::BTreeSet::new();
            arguments(schema, "", &mut all);
            all
        };
        let kits = crate::definitions::fixture_kits();
        let unified = unified_specs(&kits);
        let mut every = vec![std::collections::BTreeSet::new(); unified.len()];
        for kit in &kits {
            for ((own, unified), every) in specs_of(kit).iter().zip(&unified).zip(&mut every) {
                let (own, all) = (listed(&own.input_schema), listed(&unified.input_schema));
                assert!(own.is_subset(&all), "{} of {}: {:?}", unified.name, kit.id, own.difference(&all));
                every.extend(own);
            }
        }
        for (unified, every) in unified.iter().zip(every) {
            assert_eq!(listed(&unified.input_schema), every, "{}", unified.name);
            assert_eq!(unified.input_schema["required"][0], "path", "{}", unified.name);
        }
        let kinds = kits.iter().map(|kit| kit.takes_no_run_context()).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(kinds.len(), 2, "the kits differ in what a run takes, or this says nothing");
    }

    #[test]
    fn a_union_takes_both_ways_to_give_a_value_and_says_which_kit_each_is_for() {
        let ids = json!({ "type": "array", "items": { "type": ["string", "integer"] }, "minItems": 1, "description": "Ids." });
        let ranges = json!({ "type": "array", "items": { "type": "object" }, "minItems": 1, "description": "Ranges." });
        let schema = |on: &Value, id: &str, required: Value| json!({ "type": "object", "properties": { "on": on, "id": { "type": "string", "pattern": id } }, "required": required, "additionalProperties": false });
        let (one, two) = (schema(&ids, "^a:", json!(["on", "id"])), schema(&ranges, "^b:", json!(["id"])));
        assert_eq!(
            union_of(&[("One", &one), ("Two", &two), ("Three", &one)]),
            json!({
                "type": "object",
                "properties": {
                    "on": { "type": "array", "items": { "type": ["string", "integer", "object"] }, "minItems": 1, "description": "One, Three: Ids. Two: Ranges." },
                    "id": { "type": "string", "pattern": "(?:^a:)|(?:^b:)" }
                },
                "required": ["id"],
                "additionalProperties": false
            })
        );
        // What only some have says whose it is, whatever text it has.
        let object = |properties: Value| json!({ "type": "object", "properties": properties });
        let (one, two, three) = (
            object(json!({ "all": { "type": "string", "description": "All." }, "on": ids, "bare": { "type": "boolean" } })),
            object(json!({ "all": { "type": "string", "description": "All." }, "on": ranges })),
            object(json!({ "all": { "type": "string", "description": "All." } })),
        );
        let union = union_of(&[("One", &one), ("Two", &two), ("Three", &three)]);
        assert_eq!(union["properties"]["all"]["description"], "All.");
        assert_eq!(union["properties"]["on"]["description"], "For One, Two only: One: Ids. Two: Ranges.");
        assert_eq!(union["properties"]["bare"], json!({ "type": "boolean", "description": "For One only." }));
        // What only some limit is not limited for all.
        let (free, listed) = (json!({ "type": "string" }), json!({ "type": "string", "enum": ["a"], "maxLength": 2 }));
        assert_eq!(union_of(&[("One", &free), ("Two", &listed)]), json!({ "type": "string" }));
    }

    #[test]
    fn the_unified_create_tool_names_what_each_kit_creates_its_usual_format_first() {
        let kits = crate::definitions::fixture_kits();
        let create = unified_offered(&kits).into_iter().find(|spec| spec.name == "kit_create").unwrap_or_else(|| panic!("kit_create is offered"));
        for kit in kits.iter().filter(|kit| !kit.creates.is_empty()) {
            let listed = kit.creates.iter().map(|(extension, _)| format!(".{extension}")).collect::<Vec<_>>().join(" or ");
            assert!(create.description.contains(&format!("{} {listed}", kit.name)), "{}: {}", kit.name, create.description);
        }
        assert!(create.description.contains("A kit's first extension is its usual format"), "{}", create.description);
        let first = kits.iter().find(|kit| !kit.creates.is_empty()).unwrap_or_else(|| panic!("a kit creates files"));
        assert_eq!(
            create.input_schema["properties"]["path"]["description"],
            json!(format!("Workspace-relative path of the new file, for example `{}.{}`.", first.base_name, first.creates[0].0))
        );
    }

    #[test]
    fn the_default_preview_is_the_kit_s_render_framed_to_the_content() {
        crate::definitions::fixture_kits();
        let params = render_params(&json!({ "path": "a.kmockup", "preview": true }), None, &RenderView::Unknown, &[]).unwrap_or_default();
        assert_eq!(Value::Object(params), json!({ "scale": 1 }), "the document at scale 1 (KHP A39)");
        let doubled = render_params(&json!({ "path": "a.kmockup", "scale": 2 }), None, &RenderView::Unknown, &[]).unwrap_or_default();
        assert_eq!(doubled.get("scale"), Some(&json!(2)));
    }

    #[test]
    fn every_kit_gets_inspect_commands_and_run() {
        crate::definitions::fixture_kits();
        let kits = crate::definitions::fixture_kits();
        let mut prefixes: Vec<&str> = kits.iter().map(|kit| kit.agent.prefix).collect();
        prefixes.sort_unstable();
        prefixes.dedup();
        assert_eq!(prefixes.len(), kits.len(), "prefixes are unique");
        for kit in &kits {
            assert_eq!(specs_of(kit).len(), Action::ALL.len(), "{}", kit.id);
        }
        for kit in kits {
            for action in Action::ALL {
                let name = tool_name(kit, action);
                let spec = specs().into_iter().find(|spec| spec.name == name).unwrap_or_else(|| panic!("{name}"));
                assert_eq!(parse(&name).map(|(found, action)| (found.id, action)), Some((kit.id, action)));
                assert!(spec.description.contains(kit.name), "{}", spec.description);
                assert_eq!(spec.writes, action.writes(), "{name}");
                assert_eq!(spec.input_schema["required"][0], "path");
                assert!(label(&name).is_some_and(|label| label.contains(short(kit))));
            }
        }
        for name in ["photo_inspect", "photo_commands", "photo_run"] {
            assert!(specs().iter().any(|spec| spec.name == name), "{name}");
        }
        assert!(parse("document_read").is_none() && parse("photo_paint").is_none());
        assert_eq!(parse("slide_check").map(|(kit, action)| (kit.id, action)), Some(("kit.slide", Action::Check)));
        assert!(!Action::Check.writes());
        // Draft tools: asking for review and reopening; merging and discarding are never tools.
        let slide = |name: &str| parse(name).map(|(kit, action)| (kit.id, action));
        assert_eq!(slide("slide_draft_ready"), Some(("kit.slide", Action::DraftReady)));
        assert_eq!(slide("slide_draft_reopen"), Some(("kit.slide", Action::DraftReopen)));
        assert!(parse("slide_draft_merge").is_none() && parse("slide_draft_discard").is_none());
        assert!(parse("slide_draft").is_none() && parse("_draft_ready").is_none());
        let run = specs().into_iter().find(|spec| spec.name == "slide_run").unwrap_or_else(|| panic!("slide_run"));
        assert_eq!(run.input_schema["properties"]["draft"]["type"], "boolean");
        assert!(run.description.contains("slide_draft_ready"), "{}", run.description);
    }

    #[test]
    fn a_kit_file_is_edited_through_its_own_kit() {
        crate::definitions::fixture_kits();
        // Every kit's tools offered.
        let every: Vec<String> = specs().into_iter().map(|spec| spec.name).collect();
        let prompt = |path: &str| linked_file_prompt(path, &every).unwrap_or_else(|| panic!("{path} opens in a kit"));
        let design = prompt("art/Poster.kdesign");
        assert!(design.contains("design_inspect") && design.contains("design_run") && design.contains("in Design"), "{design}");
        assert!(prompt("motion/Intro.kmotion").contains("motion_commands"));
        assert!(prompt("songs/Theme.kmusic").contains("music_run"));
        assert!(prompt("plans/Floor.dxf").contains("cad_run"));
        assert!(prompt("talks/Launch.pptx").contains("slide_run"));
        assert!(prompt("talks/Launch.pptx").contains("document_read extracts its text"), "PowerPoint text stays readable");
        assert!(prompt("talks/Launch.kslide").contains("it is binary data"));
        assert!(prompt("letters/Hello.docx").contains("doc_run"));
        assert!(prompt("money/Budget.xlsx").contains("sheet_run"));
        assert!(prompt("papers/Report.pdf").contains("pdf_run") && prompt("papers/Report.pdf").contains("document_read extracts its text"));
        let note = prompt("notes/plan.md");
        assert!(
            note.contains("note_inspect")
                && note.contains("note_run")
                && note.contains("in Note")
                && note.contains("document_read reads its text as it is")
                && !note.contains("binary data"),
            "a note is text the agent may read: {note}"
        );
        assert!(linked_file_prompt("notes/plan.txt", &every).is_none());
        let design_kit = kit("kit.design");
        let wrong = kit_path(&json!({ "path": "art/Cover.psd" }), design_kit)
            .err()
            .map(|error| (error.code, error.message))
            .unwrap_or((ErrorCode::Failed, String::new()));
        assert_eq!(wrong.0, ErrorCode::InvalidParams);
        let wrong = wrong.1;
        assert!(wrong.contains("photo_*"), "{wrong}");
        assert_eq!(
            kit_path(&json!({ "path": "art/Poster.kdesign" }), design_kit).unwrap_or_else(|err| panic!("{}", err.message)),
            "art/Poster.kdesign"
        );
    }

    /// The linked file's instructions name only the tools the turn offers (issue-editor-only-kit-tools).
    #[test]
    fn a_linked_file_names_only_the_offered_kit_tools() {
        crate::definitions::fixture_kits();
        let deck = linked_file_prompt("talks/Launch.pptx", &[]).unwrap_or_else(|| panic!("a .pptx opens in Slide"));
        assert!(!deck.contains("slide_"), "{deck}");
        assert!(deck.contains("open in") && deck.contains("never edit it with document_write"), "{deck}");
        assert!(!deck.contains("through the kit tools"), "{deck}");
        assert!(linked_file_prompt("notes/plan.md", &[]).is_none(), "a note without its tools is a text file");
        let inspect_only = ["slide_inspect".to_owned()];
        let deck = linked_file_prompt("talks/Launch.pptx", &inspect_only).unwrap_or_default();
        assert!(deck.contains("slide_inspect") && !deck.contains("slide_run") && !deck.contains("slide_commands"), "{deck}");
        let offered: Vec<String> = ["inspect", "commands", "run", "check"].iter().map(|action| format!("slide_{action}")).collect();
        let deck = linked_file_prompt("talks/Launch.pptx", &offered).unwrap_or_default();
        assert!(deck.contains("slide_run") && deck.contains("slide_check") && deck.contains("through the kit tools"), "{deck}");
    }

    #[test]
    fn without_a_query_every_command_is_listed_a_page_at_a_time_by_id() {
        let command = |id: &str| json!({ "id": id, "title": id, "description": "Does one thing to the document.", "params": { "type": "object", "properties": { "n": { "type": "integer" } } }, "enabled": true, "mutates": true });
        let found: Vec<Value> = ["c.three", "a.one", "b.two"].into_iter().map(command).collect();
        let first = paged_commands(found.clone(), Page { start: 0, limit: 2 }, false);
        let ids: Vec<&str> = first.output["commands"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).collect();
        assert_eq!(ids, ["a.one", "b.two"]);
        assert_eq!(first.output["total"], 3);
        assert_eq!(first.output["next"], "2");
        assert!(first.output["commands"][0]["params"].is_string(), "a page lists the compact signature");
        let last = paged_commands(found.clone(), Page { start: 2, limit: 2 }, true);
        assert_eq!(last.output["commands"][0]["id"], "c.three");
        assert!(last.output.get("next").is_none());
        assert!(last.output["commands"][0]["params"]["properties"].is_object(), "detail lists the schema");
        assert_eq!(Page::from_input(&json!({})).unwrap(), Page { start: 0, limit: DEFAULT_LISTED });
        assert_eq!(Page::from_input(&json!({ "cursor": "2", "limit": 7 })).unwrap(), Page { start: 2, limit: 7 });
        assert!(Page::from_input(&json!({ "cursor": "x" })).is_err());
        assert!(Page::from_input(&json!({ "limit": 0 })).is_err());
        assert!(Page::from_input(&json!({ "limit": MAX_LISTED + 1 })).is_err());
        // A catalogue the size of Doc's is listed whole in a few pages within the budget.
        let many: Vec<Value> = (0..485).map(|at| command(&format!("cmd.number{at:03}"))).collect();
        let (mut start, mut pages, mut seen) = (0, 0, 0);
        loop {
            let page = paged_commands(many.clone(), Page { start, limit: DEFAULT_LISTED }, false);
            assert!(page.output["commands"].to_string().len() <= PAGE_BUDGET, "page {pages}");
            seen += page.output["commands"].as_array().map_or(0, Vec::len);
            pages += 1;
            match page.output["next"].as_str() {
                Some(next) => start = next.parse().unwrap_or_default(),
                None => break,
            }
        }
        assert_eq!(seen, 485);
        assert!(pages <= 4, "{pages} pages");
    }
}
