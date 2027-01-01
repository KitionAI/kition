// Copied from kition-sdk crates/kition-kits/src/tools/guard.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The premise guard: a write that passes `basis` is checked, before anything runs, against
//! what others changed since (the journal's entries after `basis` by another author), and then
//! against what this connection's own earlier calls changed since (`changed_on_this_connection`).
//!
//! A write's premises are what it acts on as the agent was told about them: its targets (every id
//! in a step's `on` and in the parameter a command declares as its `targets`, every object a batch
//! operation names, and the declared targets of a batch's `command` operations), every object any
//! other parameter names (below), the part a step addresses (`at.part`, the run's `target`), and
//! the fields a batch replaces (`set`, `text.set`).
//!
//! An object a parameter names: in a step's or a batch `command` operation's parameters other than
//! the declared target, a `set` operation's `value` and a `create` operation's `fields`, each string
//! that is a parameter's whole value, an item of a list, or a member of an object or of a list's
//! objects (one level deep, nothing deeper) is a premise on any field when the WHOLE string names
//! an object of the document as it was at `basis`: one others' changes name (and did not create),
//! or one the document has now, by tool id or object id. A string that names none (free text) is
//! nothing; a part of a string never counts.
//! The write is refused as a whole (`conflict`) when others:
//!
//! - deleted a target, or the part it names by id (`deleted`);
//! - relocated a target: moved it, moved an object holding it, or created, deleted or moved
//!   objects before it in its list so that its index changed; or changed which part a part number
//!   names (`relocated`, with `now`). The parts are the objects of the type whose tool id carries
//!   the part's noun (`slide:` for `{"slide": 3}` and `{"slideId": 260}`; a kit's declared nouns,
//!   `agent.parts`, by id only), in the root's list of that type;
//! - changed a field a batch replaces, or any field of a command's target, whose written fields
//!   are not known (`changed`). A change inside the target counts: change sets name a change of
//!   an object without a tool id under the nearest object holding it that has one, at a path
//!   (`body.paragraphs.0.text`, which a batch replacing `body` conflicts with), and a change of an
//!   object with a tool id the target holds (a text body inside a shape) is a change of the
//!   target. Holding is the schema's ownership: list and tree fields, and refs declared `owns`.
//!
//! A step that names what it acts on by a place (`at.time`, a place parameter, or a target value in
//! the command's index spelling, `"#3"`) has the premise that the place names what it named at
//! `basis`. A step that names no object (no `on`, no target, no place, no parameter naming an
//! object) and addresses a part acts on the part: others' changes of the part's own fields refuse
//! it (`changed`); with object targets the part is a premise of existence (and position) only.
//!
//! An index is followed through every entry after `basis`, the caller's own included (they moved
//! nothing it did not see), by where each entry put and took objects in that list: objects that
//! stayed keep their order. When an entry by others cannot say what it changed, or the journal no
//! longer covers `basis`, the answer is `unknown`.
//!
//! Every read is a batch of no operations sent as the agent (origin `{ kind: agent }`), as a kit
//! process requires on the agent's connection; it makes no edit and no undo step.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use kition_kdm::comment;
use serde_json::{Map, Value, json};

use super::context::Acts;
use super::journal::{Entry, Own};
use super::model::agent_origin;
use super::receipts;
use crate::bridge::LiveDocument;
use crate::manager::{Caller, DocumentView, KitManager};

/// What a step needs of one object it names: the fields or paths it reads or replaces, and the
/// positions it depends on (fields the schema marks `position`, and the list holding it by the
/// field a change set names, for its index there). `None`: every one.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Need {
    fields: Option<BTreeSet<String>>,
    positions: Option<BTreeSet<String>>,
    identities: BTreeMap<String, BTreeSet<String>>,
}

impl Need {
    /// Every field and every position: what a step needs of an object it names when neither the
    /// kit nor the command's declarations say less.
    fn all() -> Self {
        Self::default()
    }

    /// Every field; no position when `independent` (`x-khp-position: independent`).
    fn of_command(independent: bool) -> Self {
        Self { positions: independent.then(BTreeSet::new), ..Self::default() }
    }

    /// These fields, every position (a batch's `set` of a field).
    fn fields(fields: BTreeSet<String>) -> Self {
        Self { fields: Some(fields), ..Self::default() }
    }

    /// What two steps need together: every field either needs (every one when one needs every
    /// one), and every position.
    fn merge(&mut self, other: &Need) {
        fn union(into: &mut Option<BTreeSet<String>>, more: &Option<BTreeSet<String>>) {
            match (into.as_mut(), more) {
                (Some(known), Some(more)) => known.extend(more.iter().cloned()),
                _ => *into = None,
            }
        }
        union(&mut self.fields, &other.fields);
        union(&mut self.positions, &other.positions);
        for (selector, members) in &other.identities {
            self.identities.entry(selector.clone()).or_default().extend(members.iter().cloned());
        }
    }

    /// What a kit's premise (`context.under`'s `premises`) says one call needs.
    fn of_premise(premise: &Value) -> Self {
        let set =
            |key: &str| premise.get(key).and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect());
        let identities = premise["identities"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(selector, member)| Some((selector.clone(), BTreeSet::from([member.as_str()?.to_owned()]))))
            .collect();
        Self { fields: set("fields"), positions: set("positions"), identities }
    }

    /// Whether the position `name` (a field marked `position` or a path inside one, `location.0`,
    /// or a list's field) matters.
    fn position(&self, name: &str) -> bool {
        self.positions.as_ref().is_none_or(|positions| positions.iter().any(|wanted| overlaps(name, wanted)))
    }

    /// Whether any position matters.
    fn any_position(&self) -> bool {
        self.positions.as_ref().is_none_or(|positions| !positions.is_empty())
    }
}

/// The field a path starts at (`location` of `location.0`).
fn root_field(path: &str) -> &str {
    if let Some(pointer) = path.strip_prefix('/') { pointer.split('/').next().unwrap_or(pointer) } else { path.split('.').next().unwrap_or(path) }
}

/// The members of `now` that say where an object is in a list: a position field of the same name
/// goes in `now.fields`.
const LIST_PLACE: [&str; 3] = ["parent", "field", "index"];

fn add_need(into: &mut BTreeMap<String, Need>, id: String, need: Need) {
    match into.get_mut(&id) {
        Some(known) => known.merge(&need),
        None => {
            into.insert(id, need);
        }
    }
}

/// One call as the kit is asked about it (`context.under`): its command and parameters, with the
/// part and time the step sets.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ask {
    step: usize,
    command: String,
    /// The step's `on` when the command takes it through the selection (no target parameter):
    /// set as the selection for the question, as for the step.
    on: Vec<Value>,
    /// The step's parameters, as the kit gets them.
    params: Value,
    part: Option<Value>,
    time: Option<f64>,
}

/// One step of a run: what it asks the kit, and the objects it names itself (`on`, its declared
/// targets) with what it needs of each by its command's declarations.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    state: BTreeSet<String>,
    ask: Ask,
    under: Option<Value>,
    ids: BTreeMap<String, Need>,
    /// A step with no time of its own (no `at.time`) whose command reads the time, after an
    /// earlier step of the same run that may have moved it: the time it reads is not known before
    /// the run.
    later_time: Option<Value>,
    /// The target values that may be names (the command declares `x-khp-name`): each
    /// with the field holding names.
    names: Vec<(String, String, Option<Vec<String>>)>,
    /// The step's own name (`as`): later steps of the run write `"$name"` for the object it
    /// creates.
    called: Option<String>,
    /// The values its parameters hold where an id may be, but for its target and place
    /// parameters ([`Premises::mentions`]): whether the step names an object that way.
    mentioned: BTreeSet<String>,
}

/// What a write acts on, as the agent was told about it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Premises {
    /// A batch's targets, and what it needs of each: the fields `set` and `text.set` replace, any
    /// field for a command.
    targets: BTreeMap<String, Need>,
    /// A run's steps: each asks the kit what it depends on.
    steps: Vec<Step>,
    /// The parts addressed by number: the part's noun (`slide`) and the number, from 1.
    numbered: BTreeSet<(String, u64)>,
    /// The parts addressed by their stable id: the part's noun and the id (`slide`, `260`).
    named: BTreeSet<(String, String)>,
    /// Every other string a step's or operation's parameters hold where an id may be (module
    /// docs), and every whole number a parameter that names objects holds (`"x-khp-role":
    /// "object"` or an index spelling): a premise, on any
    /// field, when it names an object of the document as it was at `basis` ([`conflicts`] reads
    /// which do).
    mentioned: BTreeSet<String>,
    /// The mentioned values of a parameter that names objects of given types (`x-khp-types`,
    /// ): such a value is a premise only when it names an object of one of them.
    typed: BTreeMap<String, Vec<String>>,
    /// The steps that name what they act on by a place (module docs).
    places: Vec<PlaceStep>,
    /// The steps that name no object (no `on`, no target, not by a place) and address a part:
    /// unless a parameter names an object, the part is what they act on (module docs).
    part_steps: Vec<PartStep>,
    state: BTreeSet<String>,
    batch: Vec<Value>,
    text_ranges: Vec<TextRange>,
    raw_values: Option<(Vec<Value>, BTreeSet<String>)>,
}

#[derive(Clone, Debug)]
struct TextRange {
    owner: String,
    paths: Vec<Place>,
    from: usize,
    to: usize,
}

/// A part as a step addresses it: by the id of a declared noun or `slideId`/`pageId`, or by
/// number (`{"slide": 3}`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PartRef {
    Named(String, String),
    Numbered(String, u64),
}

/// A step that names no object and addresses a part: the strings its parameters hold that may be
/// ids. When none names an object, the part is its target: others' changes of the part's own
/// fields refuse it (`changed`), not those of the objects with tool ids it holds nor of its lists.
#[derive(Clone, Debug, PartialEq)]
struct PartStep {
    part: PartRef,
    mentioned: BTreeSet<String>,
}

/// A step that names what it acts on by a place: a command given a parameter it marks
/// `x-khp-role: place` (a track, a time, an index), also beside its declared targets (where a
/// placed clip lands), a value in its index spelling in any parameter, a command that reads the
/// time given `at.time` (also beside `on` or its declared targets), or, with neither,
/// one that reads the current time. Its
/// premise: the objects under that place (`context.under`) are those that were there at `basis`,
/// and their content as the step needs it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlaceStep {
    /// The step's index in [`Premises::steps`].
    step: usize,
    /// The place as the agent named it: `time`, `part` and the place parameters.
    named: Value,
    /// The places in a list a parameter names by the command's index spelling (`"#3"`, counted
    /// from 0 here): the premise is that each still names the object it named at `basis`.
    indexes: Vec<usize>,
    /// Whole numbers in the target parameter of a command that reads one naming no object as a
    /// place (`x-khp-index-numbers`): each an index (counted from 0) when it names no object at
    /// `basis` or now, else an id.
    numbers: Vec<(usize, String)>,
    /// The types the target parameter names (`x-khp-types`): a number naming an object
    /// of another type names none of these, and is a place.
    types: Option<Vec<String>>,
    /// Whether the step names a place besides `numbers`.
    placed: bool,
    /// The command's index spelling (`"#"`), and whether it counts from the other end of the list
    /// (`x-khp-index-order: "reversed"`: `"#1"` the last item stored).
    spelling: Option<String>,
    reversed: bool,
}

/// The values of a parameter that may be ids: the value itself, the items of a list, and the
/// members of an object or of a list's objects, one level deep; nothing deeper, and never a part
/// of a string. Strings always; whole numbers when `integers` (a parameter that names objects,
///; any that took integers in ).
fn mentioned_in(value: &Value, integers: bool, out: &mut BTreeSet<String>) {
    let mut one = |value: &Value| {
        if let Some(text) = value.as_str().filter(|text| !text.is_empty() && !text.starts_with('$') && *text != "root") {
            out.insert(text.to_owned());
        } else if let Some(number) = value.as_u64().filter(|_| integers) {
            out.insert(number.to_string());
        }
    };
    let members = |object: &Map<String, Value>, one: &mut dyn FnMut(&Value)| object.values().for_each(one);
    match value {
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::Object(object) => members(object, &mut one),
                    other => one(other),
                }
            }
        }
        Value::Object(object) => members(object, &mut one),
        other => one(other),
    }
}

/// The values of a parameter in the command's index spelling (`"#2"`), one level deep as
/// [`mentioned_in`] reads: each an index counted from 0.
fn indexes_in(value: &Value, acts: &Acts, out: &mut Vec<usize>) {
    let mut one = |value: &Value| out.extend(acts.index_of(value));
    match value {
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::Object(object) => object.values().for_each(&mut one),
                    other => one(other),
                }
            }
        }
        Value::Object(object) => object.values().for_each(&mut one),
        other => one(other),
    }
}

/// One conflict: the object or part, why, and where it is now when it still exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unavailable {
    History,
    Place,
    State,
    Plan,
    Input,
    ContentBasis,
    Content,
    FactBasis,
    Fact,
    Identity,
    Renumbered,
    Type,
    Selector,
}

impl Unavailable {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::History => "Change history unavailable: the server cannot reconstruct the changes since the basis",
            Self::Place => "Place basis unavailable: the objects, order or content at the held place cannot be compared",
            Self::State => "Editor state unavailable: the state this command reads cannot be compared with its basis",
            Self::Plan => "Premise plan unavailable: the kit could not establish the document after an earlier step",
            Self::Input => "External input basis unavailable: a consumed input has no comparable observed fingerprint",
            Self::ContentBasis => "Content basis unavailable: the complete prior field value was not retained or cannot be reconstructed",
            Self::Content => "Content comparison unavailable: the kit cannot compare the held region, or its historical blob bytes are unavailable",
            Self::FactBasis => "Fact basis unavailable or evicted: the retained model checkpoint does not cover this basis",
            Self::Fact => "Derived fact comparison unavailable: the kit or its recorded fact history cannot establish equality",
            Self::Identity => "Identity unprovable: the kit cannot establish that this id still names the basis object",
            Self::Renumbered => "Objects renumbered: another program reassigned tool ids, which may now name other objects",
            Self::Type => "Object type changed: the id no longer has its basis object type",
            Self::Selector => "Selector identity unprovable: the selected entry or its identity history cannot be reconstructed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Conflict {
    pub(crate) id: Option<String>,
    pub(crate) reason: &'static str,
    pub(crate) now: Option<Value>,
    /// For a step that names what it acts on by a place: that place as the step named it, and
    /// `under`, the objects it names now.
    pub(crate) place: Option<Value>,
    /// The object's type, when a change set or a read says it: its id is answered in the form its
    /// type's tool ids take, not by the "all digits" rule.
    pub(crate) ty: Option<String>,
    pub(crate) cause: Option<Unavailable>,
}

impl Conflict {
    pub(crate) fn unknown() -> Self {
        Self::of(None, "unknown", None).because(Unavailable::History)
    }

    pub(crate) fn of(id: Option<String>, reason: &'static str, now: Option<Value>) -> Self {
        Self { id, reason, now, place: None, ty: None, cause: None }
    }

    pub(crate) fn because(mut self, cause: Unavailable) -> Self {
        if self.reason == "unknown" {
            self.cause = Some(cause);
        }
        self
    }

    pub(crate) fn explanation(&self) -> String {
        let message = self.cause.unwrap_or(Unavailable::Place).message();
        match self.place.as_ref().and_then(|place| place["unknown"].as_str()) {
            Some(detail) => format!("{message} ({detail})"),
            None => message.into(),
        }
    }

    /// Whether the check found this change, and did not only fail to rule one out (`unknown`).
    pub(crate) fn is_proven(&self) -> bool {
        matches!(self.reason, "changed" | "deleted" | "relocated")
    }

    pub(crate) fn is_renumbered(&self) -> bool {
        self.reason == "unknown" && self.cause == Some(Unavailable::Renumbered)
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut conflict = json!({ "reason": self.reason });
        if let Some(id) = &self.id {
            conflict["id"] = json!(id);
        }
        if let Some(now) = &self.now {
            conflict["now"] = now.clone();
        }
        if let Some(place) = &self.place {
            conflict["place"] = place.clone();
        }
        conflict
    }
}

fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The part nouns a kit takes when it declares none (`agent.parts`): a slide or a page, by number
/// from 1 (`{"slide": 3}`) or by id (`{"slideId": 260}`).
const DEFAULT_NOUNS: [&str; 2] = ["slide", "page"];

impl Premises {
    pub(crate) fn first_state_read(&self) -> Option<&str> {
        self.state.first().map(String::as_str)
    }

    pub(crate) fn state_conflict(&self, field: &str) -> Conflict {
        let mut conflict = Conflict::unknown().because(Unavailable::State);
        let Some(step) = self.steps.iter().find(|step| step.state.contains(field)) else { return conflict };

        let index = step.ask.step;
        let command = &step.ask.command;
        let detail = format!(
            "step {index} `{command}` reads `{field}` without a comparable editor state. Name the target or context explicitly when supported. To use the current editor state, split this step into its own call without a basis"
        );
        conflict.place = Some(json!({"step":index,"command":command,"state":field,"unknown":detail}));
        conflict
    }

    /// A command's parameters: the declared target parameter's ids are targets (into `ids`, with
    /// what the command needs of them). Other parameters hold ids only at schema-declared
    /// reference positions; ordinary values never infer a reference from their spelling.
    fn params(&mut self, params: Option<&Value>, acts: Option<&Acts>, ids: &mut BTreeMap<String, Need>) {
        let declared = acts.and_then(|acts| acts.targets.as_ref()).map(|(param, _)| param.as_str());
        let independent = acts.is_some_and(|acts| acts.independent);
        for (name, given) in params.and_then(Value::as_object).into_iter().flatten() {
            if Some(name.as_str()) == declared {
                // A value in the command's index spelling (`"#3"`) is a place, not an id.
                let values: Vec<&Value> = match given {
                    Value::Array(items) => items.iter().collect(),
                    other => vec![other],
                };
                for id in values.into_iter().filter(|id| acts.is_none_or(|acts| acts.index_of(id).is_none())).filter_map(id_text) {
                    if !id.starts_with('$') && id != "root" {
                        add_need(ids, id, Need::of_command(independent));
                    }
                }
            } else if !acts.is_some_and(|acts| acts.places.contains(name)) {
                let mut found = BTreeSet::new();
                if let Some(acts) = acts {
                    acts.nested_ids(name, given, &mut found);
                } else {
                    // Raw creation fields are resolved against the model schema before use.
                    mentioned_in(given, false, &mut found);
                }
                found.retain(|text| acts.is_none_or(|acts| acts.index_of(&Value::String(text.clone())).is_none()));
                if let Some(types) = acts.and_then(|acts| acts.types_of(name)) {
                    for text in &found {
                        self.typed.entry(text.clone()).or_default().extend(types.iter().cloned());
                    }
                }
                self.mentioned.extend(found);
            }
        }
    }

    /// The values a step's parameters hold that may be ids, but for its target and place
    /// parameters ([`Premises::params`]).
    fn mentions(params: Option<&Value>, acts: Option<&Acts>) -> BTreeSet<String> {
        let mut one = Self::default();
        one.params(params, acts, &mut BTreeMap::new());
        one.mentioned
    }

    /// The part a step addresses, as a [`PartRef`]: a declared noun's id, else a slide or page by
    /// id or number.
    fn part_ref(part: &Value, nouns: Option<&[&str]>) -> Option<PartRef> {
        match nouns {
            Some(nouns) => nouns.iter().find_map(|noun| part.get(*noun).and_then(id_text).map(|id| PartRef::Named((*noun).to_owned(), id))),
            None => DEFAULT_NOUNS.iter().find_map(|noun| {
                part.get(*noun)
                    .and_then(Value::as_u64)
                    .map(|number| PartRef::Numbered((*noun).to_owned(), number))
                    .or_else(|| part.get(format!("{noun}Id")).and_then(id_text).map(|id| PartRef::Named((*noun).to_owned(), id)))
            }),
        }
    }

    /// A part as a call gives it: one of the kit's declared nouns (`nouns`, by the part's id), or
    /// else a slide or page by number or id.
    fn part(&mut self, part: &Value, nouns: Option<&[&str]>) {
        match nouns {
            Some(nouns) => {
                for noun in nouns {
                    if let Some(id) = part.get(*noun).and_then(id_text) {
                        self.named.insert(((*noun).to_owned(), id));
                    }
                }
            }
            None => {
                for noun in DEFAULT_NOUNS {
                    if let Some(number) = part.get(noun).and_then(Value::as_u64) {
                        self.numbered.insert((noun.to_owned(), number));
                    }
                    if let Some(id) = part.get(format!("{noun}Id")).and_then(id_text) {
                        self.named.insert((noun.to_owned(), id));
                    }
                }
            }
        }
    }

    /// The premises of a run's `steps` (in the agent's undo scope already), with the run's
    /// `target`, what each command acts on (`acts`) and the kit's part nouns (`agent.parts`).
    pub(crate) fn of_run(steps: &[Value], target: Option<&Value>, acts: &HashMap<String, Acts>, nouns: Option<&[&str]>) -> Self {
        let mut premises = Self::default();
        for (number, step) in steps.iter().enumerate() {
            let mut state = BTreeSet::new();
            let command = step.get("command").and_then(Value::as_str).unwrap_or_default();
            let declared = acts.get(command);
            let independent = declared.is_some_and(|acts| acts.independent);
            let mut ids: BTreeMap<String, Need> = BTreeMap::new();
            // `"$name"`: an object an earlier step of the run creates, which no one else changed.
            for id in step.get("on").and_then(Value::as_array).into_iter().flatten().filter_map(id_text).filter(|id| !id.starts_with('$')) {
                add_need(&mut ids, id, Need::of_command(independent));
            }
            premises.params(step.get("params"), declared, &mut ids);
            let part = step.get("at").and_then(|at| at.get("part")).filter(|part| !part.is_null()).or(target);
            if let Some(part) = part {
                premises.part(part, nouns);
            }
            let params = step.get("params").cloned().unwrap_or_else(|| json!({}));
            let given_targets =
                declared.and_then(|acts| acts.targets.as_ref()).and_then(|(param, _)| step.get("params")?.get(param)).filter(|ids| !ids.is_null());
            if let Some(acts) = declared {
                // The part is named by the step's `at.part` or the run's `target`, by a parameter
                // that names it (`"x-khp-part": "value"`, Slide's `onSlide`), or by target ids
                // that name their own part (`"x-khp-part": "ids"`, Slide's `shape:<guid>`).
                let part_param = acts.parts.iter().any(|name| params.get(name).is_some_and(|value| !value.is_null()));
                let part_ids = acts.targets_name_part && {
                    let ids: Vec<&Value> = match given_targets.or_else(|| step.get("on")) {
                        Some(Value::Array(items)) => items.iter().collect(),
                        Some(other) => vec![other],
                        None => Vec::new(),
                    };
                    !ids.is_empty() && ids.iter().all(|id| id.as_str().is_some_and(|text| !text.is_empty() && text.parse::<i64>().is_err()))
                };
                for read in &acts.reads {
                    let explicit = match read.as_str() {
                        "selection" => step.get("on").is_some() || given_targets.is_some(),
                        "part" => part.is_some() || part_param || part_ids,
                        "time" => step.get("at").and_then(|at| at.get("time")).is_some(),
                        _ => false,
                    };
                    if !explicit {
                        premises.state.insert(read.clone());
                        state.insert(read.clone());
                    }
                }
            }
            let target_values: Vec<Value> = match given_targets {
                Some(Value::Array(items)) => items.clone(),
                Some(other) => vec![other.clone()],
                None => Vec::new(),
            };
            // The target parameter's values in the command's index spelling (`"#3"`), and those in
            // any other parameter (`parent: "#2"`): places.
            let mut indexes: Vec<usize> = target_values.iter().filter_map(|value| declared.and_then(|acts| acts.index_of(value))).collect();
            let mut spelled: Map<String, Value> = Map::new();
            if let Some(acts) = declared {
                let target = acts.targets.as_ref().map(|(param, _)| param.as_str());
                for (name, value) in params.as_object().into_iter().flatten().filter(|(name, _)| Some(name.as_str()) != target) {
                    let count = indexes.len();
                    if !acts.places.contains(name) && acts.names_objects_at(name, value) {
                        indexes_in(value, acts, &mut indexes);
                    }
                    if indexes.len() > count {
                        spelled.insert(name.clone(), value.clone());
                    }
                }
            }
            // Whole numbers a command reads as a place when they name no object.
            let numbers: Vec<(usize, String)> = target_values
                .iter()
                .filter(|_| declared.is_some_and(|acts| acts.index_numbers))
                .filter_map(|value| Some((usize::try_from(value.as_u64()?.checked_sub(1)?).ok()?, value.as_u64()?.to_string())))
                .collect();
            let by_id = step.get("on").is_some() || target_values.iter().any(|value| declared.is_none_or(|acts| acts.index_of(value).is_none()));
            let reads_time = declared.is_some_and(|acts| acts.reads("time"));
            let at_time = step.get("at").and_then(|at| at.get("time")).and_then(Value::as_f64);
            let time = at_time.filter(|_| reads_time);
            let mut given: Map<String, Value> = declared
                .into_iter()
                .flat_map(|acts| acts.places.iter())
                .filter_map(|name| params.get(name).filter(|value| !value.is_null()).map(|value| (name.clone(), value.clone())))
                .collect();
            // A step that names no object and addresses a part acts on the part, unless a
            // parameter names an object ([`conflicts`] reads which do).
            let named_by_place = !indexes.is_empty() || !given.is_empty() || (reads_time && at_time.is_some());
            if step.get("on").is_none()
                && given_targets.is_none()
                && !named_by_place
                && let Some(part) = part.and_then(|part| Self::part_ref(part, nouns))
            {
                premises.part_steps.push(PartStep { part, mentioned: Self::mentions(step.get("params"), declared) });
            }
            // No time of its own, and an earlier step of the run that may have moved it: what it
            // reads is not known before the run.
            let current_time = reads_time && at_time.is_none() && !by_id && indexes.is_empty() && given.is_empty() && step.get("on").is_none();
            let later_time = (current_time && number > 0).then(|| json!({ "command": command, "time": "set by an earlier step of the run" }));
            // The kit is asked with `on` in the target parameter, as the command gets it.
            let mut asked = params.clone();
            let selected: Vec<Value> = match declared.and_then(|acts| acts.targets.as_ref()) {
                Some(_) => Vec::new(),
                None => step.get("on").and_then(Value::as_array).cloned().unwrap_or_default(),
            };
            if let (Some(acts), Some(on)) = (declared, step.get("on").and_then(Value::as_array))
                && let Some((param, many)) = &acts.targets
                && let Some(asked) = asked.as_object_mut()
            {
                let ids: Vec<Value> = on.iter().map(|id| acts.id_as_declared(id)).collect();
                match (many, ids.as_slice()) {
                    (true, _) => {
                        asked.insert(param.clone(), Value::Array(ids));
                    }
                    (false, [one]) => {
                        asked.insert(param.clone(), one.clone());
                    }
                    _ => {}
                }
            }
            let ask = Ask { step: number, command: command.to_owned(), on: selected, params: asked, part: part.cloned(), time };
            // Target strings that may be names: told apart from ids when the document is read.
            let names = declared.map(|acts| acts.named_values(&params)).unwrap_or_default();
            let called = step.get("as").and_then(Value::as_str).map(str::to_owned);
            let mentioned = Self::mentions(step.get("params"), declared);
            premises.steps.push(Step { state, ask, under: None, ids, later_time, names, called, mentioned });
            // A place: a place parameter (also beside the declared targets: where a placed clip
            // lands), an index spelling, or the time the command reads, also for a step that
            // names objects by id; the kit's
            // `under` decides what the time names (nothing, for a time that selects no object).
            let placed = !indexes.is_empty() || !given.is_empty() || time.is_some() || (current_time && number == 0);
            if !placed && numbers.is_empty() {
                continue;
            }
            if let Some((param, _)) = declared.and_then(|acts| acts.targets.as_ref()).filter(|(param, _)| {
                target_values.iter().any(|value| declared.is_some_and(|acts| acts.index_of(value).is_some()))
                    || (!numbers.is_empty() && params.get(param).is_some())
            }) {
                given.insert(param.clone(), params[param].clone());
            }
            given.extend(spelled);
            let mut named = Value::Object(given);
            if let Some(time) = time {
                named["time"] = json!(time);
            }
            if let Some(part) = part {
                named["part"] = part.clone();
            }
            let types = declared.and_then(|acts| acts.targets.as_ref().and_then(|(param, _)| acts.types_of(param)));
            let spelling = declared.and_then(|acts| acts.index.clone());
            let reversed = declared.is_some_and(|acts| acts.index_reversed);
            premises.places.push(PlaceStep { step: number, named, indexes, numbers, types, placed, spelling, reversed });
        }
        premises
    }

    /// The premises of a batch's `ops`: the objects each names, the fields `set` and `text.set`
    /// replace, and the targets a `command` operation's command declares (`acts`), on any field.
    pub(crate) fn of_batch(ops: &[Value], acts: &HashMap<String, Acts>) -> Self {
        let commands: Vec<_> = ops
            .iter()
            .filter(|op| op["op"] == "command")
            .map(|op| {
                let mut step = json!({"command":op["id"],"params":op.get("params").cloned().unwrap_or_else(||json!({}))});
                for key in ["on", "at"] {
                    if let Some(value) = op.get(key) {
                        step[key] = value.clone();
                    }
                }
                step
            })
            .collect();
        let mut premises = Self::of_run(&commands, None, acts, None);
        for (step, (index, _)) in premises.steps.iter_mut().zip(ops.iter().enumerate().filter(|(_, op)| op["op"] == "command")) {
            step.ask.step = index;
        }
        premises.raw_values = Some((ops.to_vec(), premises.mentioned.clone()));
        let named = |text: &str| !text.is_empty() && !text.starts_with('$') && text != "root";
        let mut targets: BTreeMap<String, Need> = BTreeMap::new();
        for op in ops {
            let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
            let positional =
                matches!(name, "list.insert" | "list.move" | "list.remove" | "tree.insert" | "tree.move") || name == "create" && op["in"].is_string();
            if positional {
                premises.batch.push(op.clone());
            }
            if matches!(name, "text.insert" | "text.delete" | "text.set")
                && op["field"].as_str().is_some_and(|field| field.contains('.') && !field.contains('/'))
            {
                premises.batch.push(op.clone());
            }
            // The objects a value set or given to a new object names (a ref, a list of them).
            if let Some(value) = op.get("value") {
                mentioned_in(value, false, &mut premises.mentioned);
            }
            if let Some(fields) = op.get("fields").filter(|_| name == "create") {
                premises.params(Some(fields), None, &mut targets);
            }
            if let Some(target) = op.get("target").and_then(id_text).filter(|id| named(id)) {
                let fields = match (name, op.get("field").and_then(Value::as_str)) {
                    ("set" | "text.set", Some(field)) => BTreeSet::from([field.to_owned()]),
                    // One key of a map: a change of that key conflicts, not one of another
                    // (changes of a map are told by key, `attrs.label`).
                    ("map.set" | "map.delete", Some(field)) => {
                        op.get("key").and_then(Value::as_str).map(|key| BTreeSet::from([format!("{field}.{key}")])).unwrap_or_default()
                    }
                    _ => BTreeSet::new(),
                };
                add_need(&mut targets, target, Need::fields(fields));
            }
            if let Some((owner, _)) = op.get("in").and_then(Value::as_str).and_then(|place| place.rsplit_once('.'))
                && named(owner)
                && (!positional || !owner.contains('.'))
            {
                let mut need = Need::fields(BTreeSet::new());
                if positional {
                    need.positions = Some(BTreeSet::new());
                }
                add_need(&mut targets, owner.to_owned(), need);
            }
            for key in ["node", "parent"] {
                if let Some(id) = op.get(key).and_then(id_text).filter(|id| named(id)) {
                    add_need(&mut targets, id, Need::fields(BTreeSet::new()));
                }
            }
        }
        for (id, need) in targets {
            add_need(&mut premises.targets, id, need);
        }
        premises
    }

    fn window(&mut self, place: &Place, from: usize, to: usize, listed: &[String], indexed: bool) {
        let objects: Vec<_> = listed.iter().skip(from).take(to - from).cloned().collect();
        let under = json!({"objects":objects,"premises":objects.iter().map(|id|json!({"id":id,"fields":[],"positions":[]})).collect::<Vec<_>>(),"within":[{"parent":place.0,"field":place.1,"from":from,"to":to}]});
        let named = json!({"target":place.0,"field":place.1,"from":from,"to":to});
        self.places.push(PlaceStep {
            step: self.steps.len(),
            named,
            indexes: if indexed { vec![from] } else { vec![] },
            numbers: vec![],
            types: None,
            placed: true,
            spelling: None,
            reversed: false,
        });
        self.steps.push(Step {
            state: BTreeSet::new(),
            ask: Ask { step: self.steps.len(), command: String::new(), on: vec![], params: Value::Null, part: None, time: None },
            under: Some(under),
            ids: BTreeMap::new(),
            later_time: None,
            names: vec![],
            called: None,
            mentioned: BTreeSet::new(),
        });
    }

    /// What the write needs of each object it names itself, before the kit is asked: a batch's
    /// targets and every step's.
    #[cfg(test)]
    fn named_targets(&self) -> BTreeMap<String, Need> {
        let mut all = self.targets.clone();
        for step in &self.steps {
            for (id, need) in &step.ids {
                add_need(&mut all, id.clone(), need.clone());
            }
        }
        all
    }
}

/// How many of the ids a step mentions are read one by one, at most, to find a fault to tell: a
/// step that holds nothing ([`holds_nothing`]), a kit's answer with another form of an id
/// ([`check_kit_premises`]).
const MENTIONED_READS: usize = 64;

/// The lists of a change set, in order.
const LISTS: [&str; 4] = ["created", "changed", "moved", "deleted"];

/// A place in a list: its owner and field.
type Place = (String, String);

fn place_of_position(position: &Value) -> Option<(Place, usize)> {
    let parent = position.get("parent")?.as_str()?.to_owned();
    let field = position.get("field")?.as_str()?.to_owned();
    Some(((parent, field), usize::try_from(position.get("index")?.as_u64()?).ok()?))
}

/// What one entry did to one list: the indexes, before it, of the items it took out (deleted, or
/// moved away or within), and the indexes, after it, of those it put in (created, or moved there
/// or within); the items it kept keep their order.
#[derive(Debug, Default)]
struct ListEdit {
    removed: BTreeSet<usize>,
    added: BTreeSet<usize>,
}

impl ListEdit {
    /// The index after the entry of the item that was at `index` before it, unless it was taken out.
    fn forward(&self, index: usize) -> Option<usize> {
        if self.removed.contains(&index) {
            return None;
        }
        let rank = index - self.removed.range(..index).count();
        Some(nth_free(&self.added, rank))
    }

    /// The index before the entry of the item at `index` after it, unless it was put in.
    fn backward(&self, index: usize) -> Option<usize> {
        if self.added.contains(&index) {
            return None;
        }
        let rank = index - self.added.range(..index).count();
        Some(nth_free(&self.removed, rank))
    }
}

/// The `rank`-th index (from 0) not in `taken`.
fn nth_free(taken: &BTreeSet<usize>, rank: usize) -> usize {
    let mut seen = 0;
    let mut index = 0;
    loop {
        if !taken.contains(&index) {
            if seen == rank {
                return index;
            }
            seen += 1;
        }
        index += 1;
    }
}

/// Whether a change set of others lists `id` in `list` (`deleted`).
fn in_others(others: &[&Entry], list: &str, id: &str) -> bool {
    others.iter().any(|entry| entry.changes.as_ref().and_then(|changes| listed(changes, list, id)).is_some())
}

/// Whether a change set says an object's type changed.
fn retyped(changes: &Value) -> bool {
    changes["changed"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|change| change["fields"].as_array().is_some_and(|fields| fields.iter().any(|field| field == "$type")))
}

/// Whether one of `others` changed `id` so that it is no longer shown on its own: its kit marked
/// the change `gone` (`model.carried`), as for a paragraph merged into another, whose record stays.
fn made_gone(others: &[&Entry], id: &str) -> bool {
    others.iter().any(|entry| entry.changes.as_ref().and_then(|changes| listed(changes, "changed", id)).is_some_and(|item| item["gone"] == true))
}

/// Every list an entry's change set changed, with what it did there.
fn list_edits(changes: &Value) -> HashMap<Place, ListEdit> {
    let mut edits: HashMap<Place, ListEdit> = HashMap::new();
    for created in changes["created"].as_array().into_iter().flatten() {
        if let Some((place, index)) = created.get("at").and_then(place_of_position) {
            edits.entry(place).or_default().added.insert(index);
        }
    }
    for deleted in changes["deleted"].as_array().into_iter().flatten() {
        if let Some((place, index)) = deleted.get("at").and_then(place_of_position) {
            edits.entry(place).or_default().removed.insert(index);
        }
    }
    for moved in changes["moved"].as_array().into_iter().flatten() {
        if let Some((place, index)) = moved.get("from").and_then(place_of_position) {
            edits.entry(place).or_default().removed.insert(index);
        }
        if let Some((place, index)) = moved.get("to").and_then(place_of_position) {
            edits.entry(place).or_default().added.insert(index);
        }
    }
    edits
}

fn listed<'a>(changes: &'a Value, list: &str, id: &str) -> Option<&'a Value> {
    changes[list].as_array()?.iter().find(|item| item["id"] == id)
}

/// Rebuild a list before one entry, undoing additions before restoring removals in index order.
fn previous_list(now: &[String], place: &Place, changes: &Value) -> Option<Vec<String>> {
    let mut before = now.to_vec();
    for (list, side) in [("created", "at"), ("moved", "to")] {
        for item in changes[list].as_array().into_iter().flatten() {
            if item.get(side).and_then(place_of_position).is_some_and(|(at, _)| at == *place) {
                let id = id_text(&item["id"])?;
                let index = before.iter().position(|item| *item == id)?;
                before.remove(index);
            }
        }
    }
    let mut removed = BTreeMap::new();
    for (list, side) in [("deleted", "at"), ("moved", "from")] {
        for item in changes[list].as_array().into_iter().flatten() {
            if let Some((_, index)) = item.get(side).and_then(place_of_position).filter(|(at, _)| at == place)
                && removed.insert(index, id_text(&item["id"])?).is_some()
            {
                return None;
            }
        }
    }
    for (index, id) in removed {
        if index > before.len() || before.contains(&id) {
            return None;
        }
        before.insert(index, id);
    }
    Some(before)
}

/// What others did to the membership of the ordinal window `[from, to)` of `place`, the list
/// `now` holds (`None`: it cannot be read). A window's indexes name the same positions in every
/// version of the list, so each entry by others is read in the list as it was just before it and
/// just after it: the objects it created or deleted inside the window, moved or shifted across
/// one of its ends (in or out), or whose position field it changed while inside. An object that
/// stays inside (a reorder among the members) and edits that leave the window's positions alone
/// apply. Each found object is named when the list it was in can be rebuilt. `None` when others
/// changed the list and it cannot be read now.
#[allow(clippy::too_many_arguments)]
fn window_membership(
    place: &Place,
    from: usize,
    to: usize,
    now: Option<&[String]>,
    entries: &[Entry],
    edits: &[HashMap<Place, ListEdit>],
    by_others: impl Fn(&Entry) -> bool,
    positional: impl Fn(&Value) -> bool,
) -> Option<Vec<(Option<String>, &'static str)>> {
    let inside = |index: usize| (from..to).contains(&index);
    let others_here = entries.iter().enumerate().any(|(at, entry)| by_others(entry) && edits[at].contains_key(place));
    if now.is_none() && others_here {
        return None;
    }
    let mut found = Vec::new();
    let mut after: Option<Vec<String>> = now.map(<[String]>::to_vec);
    let mut length_after = now.map_or(0, <[String]>::len);
    for (at, entry) in entries.iter().enumerate().rev() {
        let edit = edits[at].get(place);
        let before = match edit {
            Some(_) => after.as_ref().zip(entry.changes.as_ref()).and_then(|(list, changes)| previous_list(list, place, changes)),
            None => after.clone(),
        };
        let length_before = edit.map_or(length_after, |edit| (length_after + edit.removed.len()).saturating_sub(edit.added.len()));
        if let (true, Some(changes)) = (by_others(entry), &entry.changes) {
            let here = |item: &Value, side: &str| item.get(side).and_then(place_of_position).filter(|(was, _)| was == place).map(|(_, index)| index);
            if edit.is_some() {
                for item in changes["created"].as_array().into_iter().flatten() {
                    if here(item, "at").is_some_and(inside) {
                        found.push((id_text(&item["id"]), "relocated"));
                    }
                }
                for item in changes["deleted"].as_array().into_iter().flatten() {
                    if here(item, "at").is_some_and(inside) {
                        found.push((id_text(&item["id"]), "deleted"));
                    }
                }
                for item in changes["moved"].as_array().into_iter().flatten() {
                    let (was, is) = (here(item, "from").map(inside), here(item, "to").map(inside));
                    if was.unwrap_or(false) != is.unwrap_or(false) {
                        found.push((id_text(&item["id"]), "relocated"));
                    }
                }
            }
            // The objects it kept, shifted across an end of the window by what it put in or
            // took out before them.
            if let Some(edit) = edit {
                for index in (0..length_before).filter(|index| !edit.removed.contains(index)) {
                    if edit.forward(index).is_some_and(|moved| inside(moved) != inside(index)) {
                        found.push((before.as_ref().and_then(|list| list.get(index).cloned()), "relocated"));
                    }
                }
            }
            // A member whose position field it changed: where it is, not only which list holds it.
            for item in changes["changed"].as_array().into_iter().flatten().filter(|item| positional(item)) {
                let Some(id) = id_text(&item["id"]) else { continue };
                let index_in = |list: &Option<Vec<String>>| list.as_ref().and_then(|list| list.iter().position(|listed| *listed == id));
                if index_in(&before).is_some_and(inside) || index_in(&after).is_some_and(inside) {
                    found.push((Some(id), "relocated"));
                }
            }
        }
        after = before;
        length_after = length_before;
    }
    Some(found)
}

async fn relative_order(kits: &KitManager, view: Reader<'_>, order: &Value, entries: &[Entry], own: Own<'_>) -> Vec<Conflict> {
    let unknown = || vec![Conflict::unknown().because(Unavailable::Place)];
    let (Some(parent), Some(field), Some(objects)) = (id_text(&order["parent"]), order["field"].as_str(), order["objects"].as_array()) else {
        return unknown();
    };
    let Some(held) = objects.iter().map(id_text).collect::<Option<BTreeSet<_>>>().filter(|held| !held.is_empty() && held.len() == objects.len())
    else {
        return unknown();
    };
    let place = (parent, field.to_owned());
    let Some((_, mut now)) = lists_now(kits, view, std::iter::once(&place)).await.0.into_iter().next() else { return unknown() };
    let project = |items: &[String]| items.iter().filter(|id| held.contains(*id)).cloned().collect::<Vec<_>>();
    let mut found = Vec::new();
    for entry in entries.iter().rev() {
        let Some(before) = entry.changes.as_ref().and_then(|changes| previous_list(&now, &place, changes)) else {
            // What the entries after it moved is proven, for the check that refuses that alone.
            if !matches!(own, Own::ThisCall) {
                found.clear();
            }
            found.extend(unknown());
            return found;
        };
        if !own.wrote(entry) && project(&before) != project(&now) {
            for id in &held {
                let reason =
                    if entry.changes.as_ref().and_then(|changes| listed(changes, "deleted", id)).is_some() { "deleted" } else { "relocated" };
                found.push(Conflict::of(Some(id.clone()), reason, None));
            }
        }
        now = before;
    }
    if project(&now).len() != held.len() && found.is_empty() {
        return unknown();
    }
    found
}

tokio::task_local! {
    /// The first request of the running check ([`answered`]) that failed.
    static FAILED: std::cell::RefCell<Option<super::KitToolError>>;
}

/// Runs `check`, and tells the first of its requests that failed. Its readers take one as a premise
/// that cannot be established, which is no answer of the kit: whoever asked for the check decides
/// whether it may stand.
pub(crate) async fn answered<T>(check: impl Future<Output = T>) -> (T, Option<super::KitToolError>) {
    let check = async {
        let found = check.await;
        (found, FAILED.with(std::cell::RefCell::take))
    };
    FAILED.scope(std::cell::RefCell::new(None), check).await
}

/// Notes, while a check runs, that a request of it failed with `error`.
pub(crate) fn request_failed(error: impl FnOnce() -> super::KitToolError) {
    let _ = FAILED.try_with(|failed| _ = failed.borrow_mut().get_or_insert_with(error));
}

/// Whether a request of the running check failed.
fn has_failed() -> bool {
    FAILED.try_with(|failed| failed.borrow().is_some()).unwrap_or(false)
}

/// Whether an editor's failure is of the request (its window went, or ran out of time) and not its
/// kit's answer.
fn is_unanswered(error: &super::KitToolError) -> bool {
    use super::ErrorCode;
    matches!(error.code, ErrorCode::Timeout | ErrorCode::Unavailable | ErrorCode::MemoryLimit | ErrorCode::Cancelled)
}

/// An editor's failure of a request, noted when it is no answer of its kit ([`request_failed`]; a kit
/// session's is noted where its request is sent, `KitManager::model` and `KitManager::context`).
fn editor_failed(failure: crate::bridge::BridgeFailure) -> super::KitToolError {
    let unread = failure.data.as_ref().is_some_and(|data| data["reason"] == "io_error");
    let error = super::KitToolError::from(failure);
    if unread || is_unanswered(&error) || error.code == super::ErrorCode::NotOpen {
        request_failed(|| error.clone());
    }
    error
}

/// Where the guard reads the document as it is now: a kit session's document (`model.batch`), or
/// the document in its open editor (the bridge's `batch`, C3b). Every read is a batch of no
/// operations sent as the agent (origin `{ kind: agent }`): a kit process refuses any other batch
/// on the agent's connection, and a batch without operations makes no edit and no undo step.
#[derive(Clone, Copy)]
pub(crate) enum Reader<'a> {
    Kit(&'a DocumentView),
    Editor(&'a LiveDocument),
    Plan { source: &'a Reader<'a>, token: &'a str },
}

impl Reader<'_> {
    fn source(&self) -> Self {
        match self {
            Self::Plan { source, .. } => source.source(),
            _ => *self,
        }
    }

    pub(crate) async fn model(&self, kits: &KitManager, method: &str, params: Value) -> Option<Value> {
        self.asked(kits, method, params).await.ok().flatten()
    }

    /// [`Reader::model`], telling what the kit refused (`Ok(None)`: a load of an object that is not
    /// there) from what it did not answer (`Err`: it stopped, or ran out of time).
    async fn asked(&self, kits: &KitManager, method: &str, params: Value) -> Result<Option<Value>, Unread> {
        let answer: Result<Option<Value>, super::KitToolError> = match self {
            Self::Plan { source, token } => {
                Box::pin(source.context(
                    kits,
                    "plan",
                    Map::from_iter([
                        ("action".into(), json!("read")),
                        ("token".into(), json!(token)),
                        ("method".into(), json!(method)),
                        ("params".into(), params),
                    ]),
                ))
                .await
            }
            Self::Kit(view) => kits
                .model(Caller::Agent, view.kit_id, &view.document_id, method, params.as_object().cloned().unwrap_or_default())
                .await
                .map(Some)
                .map_err(Into::into),
            Self::Editor(document) => {
                let (tool, params) = match method.strip_prefix("model.") {
                    Some("readBlob") => ("premise", json!({"method":"blob","params":params})),
                    Some(tool) => (tool, params),
                    None => return Ok(None),
                };
                kits.bridge().call(document, tool, params).await.map(Some).map_err(editor_failed)
            }
        };
        match answer {
            Ok(answer) => Ok(answer),
            Err(error) if is_unanswered(&error) => Err(Unread::Unanswered),
            Err(_) => Ok(None),
        }
    }
    pub(crate) async fn context(&self, kits: &KitManager, method: &str, params: Map<String, Value>) -> Result<Option<Value>, super::KitToolError> {
        match self {
            Self::Plan { source, token } => {
                Box::pin(source.context(
                    kits,
                    "plan",
                    Map::from_iter([
                        ("action".into(), json!("read")),
                        ("token".into(), json!(token)),
                        ("method".into(), json!(method)),
                        ("params".into(), json!(params)),
                    ]),
                ))
                .await
            }
            Self::Kit(view) => {
                kits.context(Caller::Agent, view.kit_id, &view.document_id, &format!("context.{method}"), params).await.map_err(Into::into)
            }
            Self::Editor(document) => {
                let mut params = params;
                if method == "plan"
                    && let Some(given) = params.get_mut("params").and_then(Value::as_object_mut)
                    && let Some(token) = given.remove("history").and_then(|token| token.as_str().map(str::to_owned))
                {
                    given.insert("history".into(), kits.inner.history.editor_history(&kits.inner.journals, &document.kit, &token, &json!(given)));
                }
                if let Some(token) = params.remove("history").and_then(|token| token.as_str().map(str::to_owned)) {
                    params.insert("history".into(), kits.inner.history.editor_history(&kits.inner.journals, &document.kit, &token, &json!(params)));
                }
                kits.bridge()
                    .call(document, "premise", json!({"method":method,"params":params}))
                    .await
                    .map(|value| (!value.is_null()).then_some(value))
                    .map_err(editor_failed)
            }
        }
    }

    /// A batch that only loads `load`: its answer.
    async fn load(&self, kits: &KitManager, load: Value) -> Option<Value> {
        self.loaded(kits, load).await.ok().flatten()
    }

    /// [`Reader::load`], telling a load the kit refused (`Ok(None)`) from one it did not answer.
    async fn loaded(&self, kits: &KitManager, load: Value) -> Result<Option<Value>, Unread> {
        self.asked(kits, "model.batch", json!({"origin":agent_origin(),"ops":[],"load":load})).await
    }

    /// One object as a load answers it (`{ id, type, fields }`).
    async fn object(&self, kits: &KitManager, id: &str) -> Option<Value> {
        let answer = self.load(kits, json!([{ "target": id }])).await?;
        answer["loaded"].get(0).cloned()
    }

    /// What one step depends on (`context.under`): `{ objects, within?, premises? }`; `None` when
    /// the kit declares no additional premises. An unavailable editor request fails closed.
    async fn under(&self, kits: &KitManager, ask: &Ask) -> Option<Value> {
        let mut params = Map::new();
        params.insert("command".into(), json!(ask.command));
        params.insert("step".into(), json!(ask.step));
        params.insert("params".into(), ask.params.clone());
        if !ask.on.is_empty() {
            params.insert("on".into(), json!(ask.on));
        }
        if let Some(part) = &ask.part {
            params.insert("part".into(), part.clone());
        }
        if let Some(time) = ask.time {
            params.insert("time".into(), json!(time));
        }
        match self.context(kits, "under", params).await {
            Ok(Some(answer)) if answer.is_null() => None,
            Ok(Some(answer)) if answer["objects"].is_array() => Some(answer),
            Ok(Some(_)) if matches!(self, Self::Editor(_) | Self::Plan { .. }) => Some(json!({"objects":[],"$unavailable":true})),
            Ok(_) => None,
            Err(_) if matches!(self, Self::Editor(_) | Self::Plan { .. }) => Some(json!({"objects":[],"$unavailable":true})),
            Err(_) => None,
        }
    }

    /// Whether each of `objects` (`{ id, before, deleted?, unknown? }`) was under the place `ask`
    /// names at `basis` (`context.covered`): `{ covered: [{ id, covered }] }`; `None`
    /// when the kit cannot say.
    async fn covered(&self, kits: &KitManager, ask: &Ask, objects: Vec<Value>) -> Option<Value> {
        let mut params = Map::new();
        params.insert("command".into(), json!(ask.command));
        params.insert("step".into(), json!(ask.step));
        params.insert("params".into(), ask.params.clone());
        if !ask.on.is_empty() {
            params.insert("on".into(), json!(ask.on));
        }
        if let Some(part) = &ask.part {
            params.insert("part".into(), part.clone());
        }
        if let Some(time) = ask.time {
            params.insert("time".into(), json!(time));
        }
        params.insert("objects".into(), Value::Array(objects));
        if let Self::Kit(view) = self.source()
            && kits.described(view.kit_id).is_some_and(|model| model["blobBytes"] == true)
            && let Ok(token) = super::history::TOKEN.try_with(Clone::clone)
        {
            params.insert("history".into(), json!(token));
        }
        if matches!(self.source(), Self::Editor(_))
            && let Ok(token) = super::history::TOKEN.try_with(Clone::clone)
        {
            params.insert("history".into(), json!(token));
        }
        self.context(kits, "covered", params).await.ok().flatten().filter(|answer| answer["covered"].is_array())
    }

    /// What the kit's object model describes (`model.describe`): its types, their fields and
    /// tool ids.
    pub(crate) async fn described(&self, kits: &KitManager) -> Option<Value> {
        match self {
            Self::Plan { source, .. } => Box::pin(source.described(kits)).await,
            Self::Kit(view) => match kits.described(view.kit_id) {
                Some(described) => Some(described),
                None => kits.model(Caller::Agent, view.kit_id, &view.document_id, "model.describe", Map::new()).await.ok(),
            },
            Self::Editor(document) => match kits.described(&document.kit) {
                Some(described) => Some(described),
                None => {
                    let described = kits.bridge().call(document, "describe", json!({})).await;
                    let mut described = described.map_err(editor_failed).ok()?;
                    if described.get("blobBytes").is_none() {
                        let support = kits.bridge().call(document, "premise", json!({"method":"blob-support","params":{}})).await.ok();
                        described["blobBytes"] = json!(support.is_some_and(|answer| answer["available"] == true));
                    }
                    kits.remember_described(&document.kit, &described);
                    Some(described)
                }
            },
        }
    }
}

/// What the guard reads from a kit's description: which fields own their objects, and which type
/// a part's noun names.
struct Described(Option<Value>);

impl Described {
    fn is_known(&self) -> bool {
        self.0.is_some()
    }

    fn field<'a>(&'a self, ty: &str, field: &str) -> Option<&'a Value> {
        self.0.as_ref()?.get("types")?.get(ty)?.get("fields")?.get(field)
    }

    /// Whether `path` from an object of `ty` says where its object is, not what it is: a field the
    /// schema marks `position`, or a path inside one (`location.0`, one coordinate of a json
    /// position, which a change set tells at its leaf). A path into a held object
    /// (`body.paragraphs.0.text`) is content. Every test of "is this a position" goes through
    /// here.
    fn position(&self, ty: &str, path: &str) -> bool {
        self.field(ty, root_field(path)).is_some_and(|def| def["position"] == true)
    }

    /// Whether `path` from an object of `ty` (`clips`, `comp.layers`) ends at a list or tree field,
    /// or at a map that owns its objects (`cells`, `"owns": true`) or one entry of it
    /// (`cells.<key>`, which a change set tells as the entry's new object id): a change there is
    /// told by the objects created, deleted or moved in it, not as content of the object. A path
    /// into a value (`comp.attrs`) or to a list item (`body.paragraphs.2`) does not.
    fn holds_objects(&self, ty: &str, path: &str) -> bool {
        let mut ty = ty.to_owned();
        let segments: Vec<&str> = path.split('.').collect();
        let mut at = 0;
        while let Some(segment) = segments.get(at) {
            if segment.parse::<usize>().is_ok() {
                at += 1;
                continue;
            }
            let Some(def) = self.field(&ty, segment) else { return false };
            let kind = def["kind"].as_str().unwrap_or_default();
            let owning_map = kind == "map" && def["owns"] == true;
            // An owning map's entry (its key) names one of its objects.
            let last = if owning_map { at + 2 >= segments.len() } else { at + 1 == segments.len() };
            if last {
                return matches!(kind, "list" | "tree") || owning_map;
            }
            match (kind, def["of"].as_str()) {
                ("ref" | "list" | "tree", Some(of)) => ty = of.to_owned(),
                ("map", Some(of)) if owning_map => {
                    ty = of.to_owned();
                    at += 1;
                }
                _ => return false,
            }
            at += 1;
        }
        false
    }

    /// Whether `path` is one entry of a map of `ty` declared `perWriter` (`keys.192089`): one
    /// writer's own entry, which no other writer writes, so a change there loses no update.
    fn writers_own_entry(&self, ty: &str, path: &str) -> bool {
        path.split_once('.')
            .is_some_and(|(field, key)| !key.is_empty() && self.field(ty, field).is_some_and(|def| def["kind"] == "map" && def["perWriter"] == true))
    }

    /// Whether `field` of the changed object `item` (of `ty`) is the type's tool-id field filled
    /// in where it held none (`key`: null -> 1655177217): the object's own identity, issued once
    /// by the kit, never a value another writer set. `item` tells it by its `edits`.
    fn issued_identity(&self, ty: &str, field: &str, item: &Value) -> bool {
        let Some(tool) = self.0.as_ref().and_then(|described| described["types"][ty]["toolId"]["field"].as_str()) else { return false };
        tool == field
            && item["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|edit| edit["field"] == field)
                .is_some_and(|edit| edit["before"].is_null() && !edit["after"].is_null())
    }

    /// Whether `edit` of `path` from an object of `ty` says the new value whole, so that an equal edit
    /// is of the same value. An [`abridged`] value does not, and the characters of a text that takes
    /// marks do not say its marks: only the edit of a text whose characters stayed does (`marks`, fewer
    /// than the most it lists).
    fn told_whole(&self, ty: &str, path: &str, edit: &Value) -> bool {
        let Some(after) = edit.get("after") else { return false };
        match edit.get("marks").and_then(Value::as_array) {
            Some(marks) => marks.len() < kition_kdm::diff::MARK_RANGES && !marks.iter().any(abridged),
            None => !abridged(after) && !self.may_leave_out_marks(ty, path, after),
        }
    }

    /// Whether `value`, shown for `path` from an object of `ty`, may be or hold the plain text of a field
    /// that takes marks. A path the schema does not describe may.
    fn may_leave_out_marks(&self, ty: &str, path: &str, value: &Value) -> bool {
        let takes = |def: &Value| def["marks"].as_array().is_some_and(|marks| !marks.is_empty());
        let mut ty = ty.to_owned();
        let mut segments = path.split('.');
        while let Some(segment) = segments.next() {
            if segment.parse::<usize>().is_ok() {
                continue;
            }
            let Some(def) = self.field(&ty, segment) else { return true };
            let owning_map = def["kind"] == "map" && def["owns"] == true;
            match (def["kind"].as_str().unwrap_or_default(), def["of"].as_str()) {
                ("ref" | "list" | "tree", Some(of)) => ty = of.to_owned(),
                ("ref" | "list" | "tree", None) => return true,
                ("map", Some(of)) if owning_map => {
                    ty = of.to_owned();
                    segments.next();
                }
                _ => return owning_map || takes(def),
            }
        }
        // The path ends at an object: a reference names it, else `value` is what it holds.
        value.is_object()
            && self.0.as_ref().and_then(|described| described["types"][&ty]["fields"].as_object()).is_none_or(|fields| fields.values().any(takes))
    }

    /// Whether a step that names no object, acting on its part (of `ty`), holds the part's field
    /// `path`: a stored field of its own, not a position field, not a list, tree or owning map of
    /// objects (their objects are held on their own), and not a derived value (`~hiddenCount`),
    /// which a step holds only where its kit declares it in the step's premises.
    fn part_holds(&self, ty: &str, path: &str) -> bool {
        !path.starts_with(super::derived::MARK) && !self.position(ty, path) && !self.holds_objects(ty, path)
    }

    /// Whether objects of `ty` have tool ids (`toolId`).
    fn has_tool_id(&self, ty: &str) -> bool {
        self.0.as_ref().and_then(|described| described["types"].get(ty)).is_some_and(|def| def.get("toolId").is_some_and(Value::is_object))
    }

    /// Whether an object of `ty` may hold, through owning fields at any depth (list and tree
    /// fields, refs and maps declared `owns`), an object of a type with tool ids. Without a
    /// description, yes. A layer that holds only its property nodes holds none: a change of
    /// another layer is never inside it.
    fn may_hold_tool_ids(&self, ty: &str) -> bool {
        let Some(types) = self.0.as_ref().and_then(|described| described["types"].as_object()) else { return true };
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut frontier = vec![ty.to_owned()];
        while let Some(ty) = frontier.pop() {
            for def in types.get(&ty).and_then(|def| def["fields"].as_object()).into_iter().flat_map(|fields| fields.values()) {
                let owns = match def["kind"].as_str() {
                    Some("list" | "tree") => true,
                    Some("ref" | "map") => def["owns"] == true,
                    _ => false,
                };
                let Some(of) = def["of"].as_str().filter(|_| owns) else {
                    // An owning map without a declared type may hold anything.
                    if owns {
                        return true;
                    }
                    continue;
                };
                if self.has_tool_id(of) {
                    return true;
                }
                if seen.insert(of.to_owned()) {
                    frontier.push(of.to_owned());
                }
            }
        }
        false
    }

    /// Whether the kit marks any field as a position: then a place is followed by those fields,
    /// not by indexes.
    fn has_positions(&self) -> bool {
        self.0.as_ref().and_then(|described| described["types"].as_object()).is_some_and(|types| {
            types.values().any(|def| def["fields"].as_object().is_some_and(|fields| fields.values().any(|field| field["position"] == true)))
        })
    }

    /// The types whose objects hold, through owning fields at any depth, a field `wanted` says yes
    /// to (its name and definition); a map that owns and declares no type may hold anything. `None`
    /// without a description: any object may.
    fn leading(&self, wanted: impl Fn(&str, &Value) -> bool) -> Option<BTreeSet<String>> {
        let types = self.0.as_ref()?["types"].as_object()?;
        let mut leading: BTreeSet<String> = BTreeSet::new();
        loop {
            let more: Vec<String> = types
                .iter()
                .filter(|(ty, _)| !leading.contains(*ty))
                .filter(|(_, def)| {
                    def["fields"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .any(|(field, def)| wanted(field, def) || owns_objects(def) && def["of"].as_str().is_none_or(|of| leading.contains(of)))
                })
                .map(|(ty, _)| ty.clone())
                .collect();
            if more.is_empty() {
                return Some(leading);
            }
            leading.extend(more);
        }
    }

    /// Whether `path` from an object of `ty` starts at a field holding objects (a list or tree
    /// field, a ref or map declared `owns`), so that it may lead to objects named in the kit's
    /// words (`pathName`); without a description, or a field it does not describe, yes.
    fn leads_into_held(&self, ty: &str, path: &str) -> bool {
        match self.field(ty, root_field(path)) {
            Some(def) => owns_objects(def),
            None => true,
        }
    }

    /// Whether the objects `ty.field` holds may lead to what `leading` ([`Described::leading`]) was
    /// asked for: they are of one of those types, or of a type not known.
    fn leads(&self, ty: &str, field: &str, leading: Option<&BTreeSet<String>>) -> bool {
        leading.is_none_or(|leading| self.field(ty, field).and_then(|def| def["of"].as_str()).is_none_or(|of| leading.contains(of)))
    }

    /// Whether `ty.field` holds parts of its object: a list or tree field, or a ref or map
    /// declared `owns`. Without a description, a field holding a list.
    fn owning(&self, ty: &str, field: &str, value: &Value) -> bool {
        match self.field(ty, field) {
            Some(def) => owns_objects(def),
            None => self.0.is_none() && value.is_array(),
        }
    }

    /// The type whose tool id carries `noun` (`slide` → the type with prefix `slide:` and no
    /// parent), and that prefix; else, for a kit's declared noun whose parts' tool ids have no
    /// such prefix (a sheet listed by its id `3`), the type named as the noun (`Sheet`) with its
    /// tool id as it is (prefix empty).
    /// The tool id of the part a call names by `noun` and `part`: for a kit that names its parts by
    /// id alone (`agent.partIds`, the noun `id`), the part is its tool id already (`slide:272`);
    /// otherwise the tool id of the part type the noun names, with that value.
    fn part_id(&self, noun: &str, part: &str) -> Option<String> {
        if noun == "id" {
            return crate::tools::context::is_typed_id(part).then(|| part.to_owned());
        }
        self.part_type(noun).map(|(_, prefix)| format!("{prefix}{part}"))
    }

    fn part_type(&self, noun: &str) -> Option<(String, String)> {
        let prefix = format!("{noun}:");
        let types = self.0.as_ref()?["types"].as_object()?;
        let prefixed = types.iter().find_map(|(ty, def)| {
            let tool = def.get("toolId")?;
            (tool["prefix"].as_str() == Some(prefix.as_str()) && tool.get("parent").is_none_or(Value::is_null)).then(|| (ty.clone(), prefix.clone()))
        });
        prefixed.or_else(|| {
            types.iter().find_map(|(ty, def)| {
                let unprefixed = def
                    .get("toolId")
                    .is_none_or(|tool| tool["prefix"].as_str().is_none_or(str::is_empty) && tool.get("parent").is_none_or(Value::is_null));
                (ty.eq_ignore_ascii_case(noun) && unprefixed).then(|| (ty.clone(), String::new()))
            })
        })
    }

    /// The root's list field holding objects of `ty`: where the parts are.
    fn parts_field(&self, ty: &str) -> Option<String> {
        let described = self.0.as_ref()?;
        let root = described["root"].as_str()?;
        described["types"][root]["fields"].as_object()?.iter().find(|(_, def)| def["kind"] == "list" && def["of"] == ty).map(|(name, _)| name.clone())
    }
}

/// Whether a field defined as `def` holds parts of its object: a list or tree field, or a ref or map
/// declared `owns`.
fn owns_objects(def: &Value) -> bool {
    match def["kind"].as_str() {
        Some("list" | "tree") => true,
        Some("ref" | "map") => def["owns"] == true,
        _ => false,
    }
}

/// The ids a loaded field's value names: a list's items, a tree's objects, a ref, and the values
/// of a map that owns (each a string, or a member of an object value: candidates, which a read
/// confirms).
fn held_ids(value: &Value) -> Vec<String> {
    match value {
        Value::String(id) if !id.is_empty() => vec![id.clone()],
        Value::Array(items) => items.iter().filter_map(|item| item.as_str().or_else(|| item["object"].as_str()).map(str::to_owned)).collect(),
        Value::Object(_) => kition_kdm::FieldDef::map_held(value, |_| true).into_iter().map(|(id, _)| id).collect(),
        _ => Vec::new(),
    }
}

/// Adds whom a comment mentions to what its edit or its delete holds, beside its words, which Kition states of its
/// `id` alone (`kition_kit::comments::premise`): only the document's schema tells whether the shared type `Comment`
/// keeps that. An object of another type that a kit names by a comment's id has no field of that name to hold.
fn hold_mentions(described: &Described, command: &str, declared: &mut BTreeMap<String, Need>) {
    if !matches!(command, "comment.edit" | "comment.delete") || described.field("Comment", "mentions").is_none() {
        return;
    }
    for (_, need) in declared.iter_mut().filter(|(id, _)| id.starts_with("comment:")) {
        if let Some(fields) = need.fields.as_mut().filter(|fields| fields.contains("body")) {
            fields.insert("mentions".to_owned());
        }
    }
}

/// The ids each field [`follow`] read names (`None`: it cannot be read), and how many more fields it
/// may read.
struct Followed {
    read: HashMap<(String, String), Option<Vec<String>>>,
    budget: usize,
}

impl Followed {
    fn new(budget: usize) -> Self {
        Self { read: HashMap::new(), budget }
    }
}

/// The ids `path` (`body.paragraphs`: field names, and positions) ends at from `start`; `Ok(None)`
/// when it leads nowhere, `Err` when that was not read.
async fn follow(kits: &KitManager, view: Reader<'_>, start: &str, path: &str, followed: &mut Followed) -> Result<Option<Vec<String>>, Unread> {
    let mut current = vec![start.to_owned()];
    for segment in path.split('.').filter(|segment| !segment.is_empty()) {
        if let Ok(position) = segment.parse::<usize>() {
            let Some(item) = current.get(position) else { return Ok(None) };
            current = vec![item.clone()];
            continue;
        }
        let [object] = current.as_slice() else { return Ok(None) };
        let field = (object.clone(), segment.to_owned());
        if !followed.read.contains_key(&field) {
            followed.budget = followed.budget.checked_sub(1).ok_or(Unread::TooMany)?;
            let answer = view.loaded(kits, json!([{ "target": object, "fields": [segment] }])).await?;
            followed.read.insert(field.clone(), answer.map(|answer| held_ids(&answer["loaded"][0]["fields"][segment])));
        }
        let Some(ids) = followed.read.get(&field).cloned().flatten() else { return Ok(None) };
        current = ids;
    }
    Ok(Some(current))
}

/// Resolve held container paths while retaining every intermediate ordinal dependency.
async fn batch_place(kits: &KitManager, view: Reader<'_>, premises: &mut Premises, target: &str, path: &str) -> Option<(Place, Value)> {
    let mut target = target.to_owned();
    let mut segments = path.split('.').peekable();
    while let Some(field) = segments.next() {
        let answer = view.load(kits, json!([{"target":target,"fields":[field]}])).await?;
        let object = &answer["loaded"][0];
        let owner = id_text(&object["id"])?;
        let value = object["fields"].get(field)?.clone();
        if segments.peek().is_none() {
            return Some(((owner, field.to_owned()), value));
        }
        if let Some(id) = value.as_str() {
            target = id.to_owned();
        } else if let Some(members) = value.as_object() {
            target = members.get(segments.next()?)?.as_str()?.to_owned();
        } else {
            let at = segments.next()?.parse::<usize>().ok()?;
            let listed = strings(&value)?;
            premises.window(&(owner, field.to_owned()), at, at + 1, &listed, true);
            target = listed.get(at)?.clone();
        }
    }
    None
}

/// The object a nested field path (`comp.layers`, `layers.2.props.children`) of `target` (of type
/// `ty`) ends in, its type, and the rest of the path from that object: followed through owned
/// refs, lists (by index) and maps of objects (by key), as the object model resolves a held
/// path. `None` when the path names no held object first (a plain field, a JSON member, the
/// kit's own words) or cannot be read.
async fn nested_holder(
    kits: &KitManager,
    view: Reader<'_>,
    described: &Value,
    target: &str,
    ty: &str,
    path: &str,
) -> Option<(String, String, String)> {
    let segments: Vec<&str> = path.split('.').collect();
    if segments.first().is_none_or(|first| first.contains(['/', '#'])) {
        return None;
    }
    let (mut holder, mut ty, mut position) = (target.to_owned(), ty.to_owned(), 0);
    while position + 1 < segments.len() {
        let name = segments[position];
        let def = &described["types"][&ty]["fields"][name];
        let followed = match def["kind"].as_str() {
            Some("ref") if def["owns"] == true => 0,
            Some("list" | "map") if position + 2 < segments.len() => 1,
            _ => break,
        };
        let of = def["of"].as_str()?.to_owned();
        let loaded = view.load(kits, json!([{"target":holder,"fields":[name]}])).await?;
        let value = &loaded["loaded"][0]["fields"][name];
        let next = match followed {
            0 => id_text(value),
            _ => {
                let key = segments[position + 1];
                match value {
                    Value::Array(items) => key.parse::<usize>().ok().and_then(|index| items.get(index)).and_then(id_text),
                    Value::Object(members) => members.get(key).and_then(id_text),
                    _ => None,
                }
            }
        }?;
        holder = next;
        ty = of;
        position += 1 + followed;
    }
    (position > 0).then(|| (holder, ty, segments[position..].join(".")))
}

async fn batch_windows(kits: &KitManager, view: Reader<'_>, premises: &mut Premises, entries: &[Entry]) -> bool {
    for op in std::mem::take(&mut premises.batch) {
        let name = op["op"].as_str().unwrap_or_default();
        let (target, path) = if name == "create" {
            let Some((target, path)) = op["in"].as_str().and_then(|s| s.split_once('.')) else { continue };
            (target.to_owned(), path.to_owned())
        } else {
            let (Some(target), Some(path)) = (id_text(&op["target"]), op["field"].as_str()) else { continue };
            (target, path.to_owned())
        };
        if target.starts_with('$') {
            continue;
        }
        let Some(((owner, field), value)) = batch_place(kits, view, premises, &target, &path).await else {
            // A deleted container has no current list window. Keep its identity hold so the
            // object guard reports the deletion instead of an unavailable place.
            if entries.iter().any(|entry| entry.changes.as_ref().is_some_and(|changes| listed(changes, "deleted", &target).is_some())) {
                continue;
            }
            return false;
        };
        if matches!(name, "text.insert" | "text.delete" | "text.set") {
            // The numeric path holds each ordinal on the way, while content is held by
            // the resolved object's identity. A later sibling edit changes neither.
            if let Some(fields) = premises.targets.get_mut(&target).and_then(|need| need.fields.as_mut()) {
                fields.remove(&path);
            }
            let fields = if name == "text.set" {
                BTreeSet::from([field.clone()])
            } else {
                let Some(from) = op["index"].as_u64().and_then(|at| usize::try_from(at).ok()) else { return false };
                let count = if name == "text.delete" {
                    let Some(count) = op["count"].as_u64().and_then(|count| usize::try_from(count).ok()) else { return false };
                    count
                } else {
                    0
                };
                let Some(to) = from.checked_add(count) else { return false };
                premises.text_ranges.push(TextRange { owner: owner.clone(), paths: vec![(owner.clone(), field), (target, path)], from, to });
                BTreeSet::new()
            };
            add_need(&mut premises.targets, owner, Need::fields(fields));
            continue;
        }
        let tree = is_flat_tree(&value);
        let place = (if tree { id_text(&op["parent"]).unwrap_or(owner.clone()) } else { owner.clone() }, field.clone());
        let listed = if tree {
            tree_children(&value, id_text(&op["parent"]).as_deref())
        } else {
            let Some(listed) = strings(&value) else { return false };
            listed
        };
        // An omitted/end index names the gap at basis, even after the current length changed.
        let basis_len = entries
            .iter()
            .filter_map(|entry| entry.changes.as_ref())
            .map(list_edits)
            .filter_map(|mut edits| edits.remove(&place))
            .fold(listed.len() as isize, |len, edit| len + edit.removed.len() as isize - edit.added.len() as isize)
            .max(0) as usize;
        let index = if tree {
            None
        } else {
            op[if name == "create" {
                "at"
            } else if name == "list.move" {
                "to"
            } else {
                "index"
            }]
            .as_u64()
            .and_then(|at| usize::try_from(at).ok())
        };
        let at = index.unwrap_or(basis_len);
        if (name == "list.move" || name == "list.remove")
            && let Some(from) = op[if name == "list.move" { "from" } else { "index" }].as_u64().and_then(|at| usize::try_from(at).ok())
        {
            premises.window(&place, from, from + 1, &listed, true);
        }
        if name != "list.remove" {
            premises.window(&place, at, at, &listed, false);
        }
        let need = Need { fields: Some(BTreeSet::new()), positions: Some(BTreeSet::new()), identities: BTreeMap::new() };
        add_need(&mut premises.targets, owner, need.clone());
        if tree
            && name == "tree.move"
            && let Some(item) = id_text(&op["item"]).filter(|s| !s.starts_with('$'))
        {
            add_need(&mut premises.targets, item, need);
        }
    }
    true
}

/// Compare a numeric text gap/range against each recorded replacement in scalar offsets.
fn text_range_reason<'a>(range: &TextRange, entries: &[Entry], own: impl Into<Own<'a>>) -> Option<&'static str> {
    let own = own.into();
    let mut reason = None;
    let (mut from, mut to) = (range.from, range.to);
    // A planned prefix can shift the range past an earlier outside edit.
    for entry in entries.iter().rev() {
        let Some(changes) = entry.changes.as_ref() else { return Some("unknown") };
        let relevant = range.paths.iter().enumerate().find_map(|(index, (id, field))| {
            if index > 0 && changes["$objects"]["changed"].is_array() {
                return None;
            }
            let change = listed(changes, "changed", id)?;
            change["fields"].as_array()?.iter().any(|changed| changed == field).then_some((change, field))
        });
        let Some((change, field)) = relevant else { continue };
        let mut known = false;
        for edit in change["edits"].as_array().into_iter().flatten().rev().filter(|edit| edit["field"] == *field) {
            known = true;
            if edit["spansTruncated"] == true {
                return Some("unknown");
            }
            let spans = edit["spans"].as_array().cloned().unwrap_or_else(|| edit.get("span").cloned().into_iter().collect());
            let replacements: Option<Vec<(usize, usize, usize)>> = if spans.is_empty() {
                match (edit["before"].as_str(), edit["after"].as_str()) {
                    (Some(before), Some(after)) => {
                        let (before, after) = (before.chars().collect::<Vec<_>>(), after.chars().collect::<Vec<_>>());
                        let offset = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
                        let suffix = before[offset..].iter().rev().zip(after[offset..].iter().rev()).take_while(|(a, b)| a == b).count();
                        Some(vec![(offset, before.len() - offset - suffix, after.len() - offset - suffix)])
                    }
                    _ => None,
                }
            } else {
                spans
                    .iter()
                    .map(|span| {
                        Some((
                            usize::try_from(span["offset"].as_u64()?).ok()?,
                            usize::try_from(span["removedLength"].as_u64()?).ok()?,
                            usize::try_from(span["insertedLength"].as_u64()?).ok()?,
                        ))
                    })
                    .collect()
            };
            let Some(replacements) = replacements else { return Some("unknown") };
            for (at, removed, inserted) in replacements.into_iter().rev() {
                let end = at.saturating_add(inserted);
                if !own.wrote(entry) {
                    if (removed == 0 && inserted > 0 && at == from) || (at < from && (end > from || removed != inserted)) {
                        reason = Some("relocated");
                    } else if from < to && at < to && (end > from || removed > 0 && at >= from) && reason.is_none() {
                        reason = Some("changed");
                    }
                }
                let back = |index: usize| {
                    if index <= at {
                        Some(index)
                    } else if index >= end {
                        Some(index.saturating_sub(inserted).saturating_add(removed))
                    } else {
                        None
                    }
                };
                let (Some(before_from), Some(before_to)) = (back(from), back(to)) else { return reason.or(Some("unknown")) };
                (from, to) = (before_from, before_to);
            }
        }
        if !known {
            return Some("unknown");
        }
    }
    reason
}

/// The items of `owner.field` now (a field may be a path from the owner, `body.paragraphs`), by
/// the ids the tools use; a tree's children of `owner` ([`tree_items`]); `Ok(None)` for a field that
/// is no list or tree, `Err` when that was not read.
async fn items(kits: &KitManager, view: Reader<'_>, place: &Place) -> Result<Option<Vec<String>>, Unread> {
    if place.1.contains('.') {
        return follow(kits, view, &place.0, &place.1, &mut Followed::new(FOLLOW_BUDGET)).await;
    }
    let answer = view.loaded(kits, json!([{ "target": place.0, "fields": [place.1] }])).await?;
    match answer.as_ref().map(|answer| &answer["loaded"][0]["fields"][&place.1]) {
        Some(value) if strings(value).is_some() => Ok(strings(value)),
        Some(value) if is_flat_tree(value) => Ok(Some(tree_children(value, None))),
        _ => {
            let mut budget = HELD_BUDGET;
            tree_items(&Loads { kits, view }, &Described(view.described(kits).await), place, &mut budget).await
        }
    }
}

/// A list's items as a load answers them: ids.
fn strings(value: &Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(|item| item.as_str().map(str::to_owned)).collect()
}

/// Whether a loaded value is a tree as a load answers it: `[{ object, parent }]`.
fn is_flat_tree(value: &Value) -> bool {
    value.as_array().is_some_and(|nodes| {
        nodes.iter().all(|node| node.get("object").is_some_and(|object| id_text(object).is_some()) && node.get("parent").is_some())
    })
}

/// The objects of a tree (as a load answers it, nodes in pre-order) whose parent is `parent`
/// (`None`: the top level), in order.
fn tree_children(value: &Value, parent: Option<&str>) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| id_text(&node["parent"]).as_deref() == parent)
        .filter_map(|node| id_text(&node["object"]))
        .collect()
}

/// The children of a tree node: a place in a tree is named, as change sets name it,
/// by the parent's id and the tree field (`{ parent: 2, field: "layers" }`, the top level by the
/// tree's owner), and the owner of a node's tree is not in it. Read as the children of the node
/// in the tree of that field that holds it, looked for from the root through every object that may
/// hold one; `Ok(None)` when none does, `Err` when not every such object was read.
async fn tree_items(objects: &impl Objects, described: &Described, place: &Place, budget: &mut usize) -> Result<Option<Vec<String>>, Unread> {
    let leading = described.leading(|field, def| field == place.1 && def["kind"] == "tree");
    let mut frontier = VecDeque::from(["root".to_owned()]);
    let mut seen: HashSet<String> = HashSet::new();
    while !frontier.is_empty() {
        let level = next_level(&mut frontier, budget)?;
        for loaded in objects.read(&level.iter().map(String::as_str).collect::<Vec<_>>()).await?.into_iter().flatten() {
            let tree = &loaded["fields"][&place.1];
            if is_flat_tree(tree) {
                if id_text(&loaded["id"]).as_deref() == Some(place.0.as_str()) {
                    return Ok(Some(tree_children(tree, None)));
                }
                if tree.as_array().into_iter().flatten().any(|node| id_text(&node["object"]).as_deref() == Some(place.0.as_str())) {
                    return Ok(Some(tree_children(tree, Some(&place.0))));
                }
            }
            let ty = loaded["type"].as_str().unwrap_or_default();
            for (field, value) in loaded["fields"].as_object().into_iter().flatten() {
                if described.owning(ty, field, value) && described.leads(ty, field, leading.as_ref()) {
                    frontier.extend(held_ids(value).into_iter().filter(|id| seen.insert(id.clone())));
                }
            }
        }
    }
    Ok(None)
}

/// The ids a loaded field's value names, each with its place in the field: a list's items at
/// their index (`3`), a tree's objects at theirs in its order, a ref as the field itself (empty),
/// an owning map's values at their keys (`<key>`, `<key>.<member>`).
fn held_places(value: &Value) -> Vec<(String, String)> {
    match value {
        Value::String(id) if !id.is_empty() => vec![(id.clone(), String::new())],
        Value::Array(items) => items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| item.as_str().or_else(|| item["object"].as_str()).map(|id| (id.to_owned(), index.to_string())))
            .collect(),
        Value::Object(_) => kition_kdm::FieldDef::map_held(value, |_| true),
        _ => Vec::new(),
    }
}

/// How many objects one guarded write reads at most to learn whether what others changed is inside
/// what it holds ([`held_by`]), and how many to find the tree a place names a node of
/// ([`tree_items`]). Only objects that may hold it, by the kit's schema, are read. Beyond, the write
/// is refused as `unknown`: what was not read may be what others changed.
const HELD_BUDGET: usize = 100_000;

/// How many fields one guarded write reads at most to follow the paths others' changes name, one
/// request each ([`follow`]); beyond, it is refused as [`HELD_BUDGET`] says.
const FOLLOW_BUDGET: usize = 4_096;

/// How many objects one load of a walk names at most.
const LEVEL: usize = 512;

/// Why the guard did not read every object it needed. What it did not find then says nothing, and a
/// write that rests on it is refused (`unknown`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    TooMany,
    Unanswered,
}

impl Unread {
    /// The refusal of the write of `id` (at `place`, as the step names it).
    fn conflict(self, id: Option<String>, place: Option<Value>) -> Conflict {
        let mut conflict = Conflict::of(id, "unknown", None).because(Unavailable::Place);
        let mut place = place.unwrap_or_else(|| json!({}));
        place["unknown"] = json!(match self {
            Self::TooMany =>
                "the document holds more objects than the guard reads to tell whether others changed something inside: inspect again and write with the new revision",
            Self::Unanswered => "the kit did not answer when the guard read what is inside: inspect again and write with the new revision",
        });
        conflict.place = Some(place);
        conflict
    }
}

/// Where a walk through what objects hold reads them: the document ([`Loads`]), or a test's.
trait Objects: Sync {
    /// Each of `ids` as a load answers it (`{ id, type, fields }`); `None` for an id that names no
    /// object (a map's value that is no id, an object gone since).
    fn read(&self, ids: &[&str]) -> impl Future<Output = Result<Vec<Option<Value>>, Unread>> + Send;
}

/// The document's objects, by loads.
struct Loads<'a> {
    kits: &'a KitManager,
    view: Reader<'a>,
}

impl Objects for Loads<'_> {
    async fn read(&self, ids: &[&str]) -> Result<Vec<Option<Value>>, Unread> {
        self.each(ids, None).await
    }
}

impl Loads<'_> {
    /// Each of `ids` as a load answers it, with `fields` alone when given; `None` for an id that names
    /// no object.
    async fn each(&self, ids: &[&str], fields: Option<&Value>) -> Result<Vec<Option<Value>>, Unread> {
        let one = |id: &&str| match fields {
            Some(fields) => json!({ "target": id, "fields": fields }),
            None => json!({ "target": id }),
        };
        let mut read = vec![None; ids.len()];
        // A load fails as a whole for one id that names no object: its halves are read then, down to
        // that id alone.
        let mut parts: Vec<(usize, usize)> = (0..ids.len()).step_by(LEVEL).map(|from| (from, ids.len().min(from + LEVEL))).collect();
        while let Some((from, to)) = parts.pop() {
            let load = Value::Array(ids[from..to].iter().map(one).collect());
            match self.view.loaded(self.kits, load).await? {
                Some(mut answer) => {
                    for (at, loaded) in answer["loaded"].as_array_mut().into_iter().flatten().enumerate().take(to - from) {
                        read[from + at] = Some(loaded.take());
                    }
                }
                None if to - from > 1 => {
                    let middle = from.midpoint(to);
                    parts.extend([(from, middle), (middle, to)]);
                }
                None => {}
            }
        }
        Ok(read)
    }
}

/// The next objects of a walk to read together, taken from the front of `frontier` and from `budget`.
fn next_level<T>(frontier: &mut VecDeque<T>, budget: &mut usize) -> Result<Vec<T>, Unread> {
    let count = frontier.len().min(LEVEL);
    *budget = budget.checked_sub(count).ok_or(Unread::TooMany)?;
    Ok(frontier.drain(..count).collect())
}

/// The objects a guarded write looks for inside others: those it holds and those others changed.
struct Sought {
    ids: HashSet<String>,
    /// The types that may hold one of them ([`Described::leading`]); `None` when a type is not
    /// known: any may.
    leading: Option<BTreeSet<String>>,
}

impl Sought {
    /// `types`: the types of `ids`, `None` when one is not known.
    fn new(described: &Described, ids: HashSet<String>, types: Option<&BTreeSet<String>>) -> Self {
        let leading =
            types.and_then(|types| described.leading(|_, def| owns_objects(def) && def["of"].as_str().is_some_and(|of| types.contains(of))));
        Self { ids, leading }
    }
}

/// What [`held_by`] found: each sought object at its path, and why it did not read everything, when
/// it did not (then an object it did not find may be inside all the same).
#[derive(Default)]
struct Held {
    at: HashMap<String, String>,
    unread: Option<Unread>,
}

/// The `sought` objects `under` holds now, at any depth, through owning fields (list and tree
/// fields, refs declared `owns`), each at its path from `under` (`sequence.videoTracks.0.items.3`:
/// the fields and indexes on the way, as receipts name a held object's place, where every object
/// held through a ref read as held at the ref's field and overlapped every path under it); no
/// more than `budget` reads.
async fn held_by(objects: &impl Objects, described: &Described, under: &str, sought: &Sought, budget: &mut usize) -> Held {
    let mut held = Held::default();
    let mut seen: HashSet<String> = HashSet::from([under.to_owned()]);
    let mut frontier: VecDeque<(String, String)> = VecDeque::from([(under.to_owned(), String::new())]);
    // Level by level, the objects of a level in loads of up to [`LEVEL`].
    while !frontier.is_empty() {
        let level = match next_level(&mut frontier, budget) {
            Ok(level) => level,
            Err(unread) => {
                held.unread = Some(unread);
                break;
            }
        };
        let read = match objects.read(&level.iter().map(|(object, _)| object.as_str()).collect::<Vec<_>>()).await {
            Ok(read) => read,
            Err(unread) => {
                held.unread = Some(unread);
                break;
            }
        };
        for ((_, path), loaded) in level.iter().zip(read) {
            let Some(loaded) = loaded else { continue };
            let ty = loaded["type"].as_str().unwrap_or_default();
            for (field, value) in loaded["fields"].as_object().into_iter().flatten() {
                if !described.owning(ty, field, value) {
                    continue;
                }
                let leads = described.leads(ty, field, sought.leading.as_ref());
                let at = if path.is_empty() { field.clone() } else { format!("{path}.{field}") };
                for (item, place) in held_places(value) {
                    let found = sought.ids.contains(&item) && item != under && !held.at.contains_key(&item);
                    let walk = leads && !seen.contains(&item);
                    if !found && !walk {
                        continue;
                    }
                    let item_path = if place.is_empty() { at.clone() } else { format!("{at}.{place}") };
                    if found {
                        held.at.insert(item.clone(), item_path.clone());
                    }
                    if walk {
                        seen.insert(item.clone());
                        frontier.push_back((item, item_path));
                    }
                }
            }
        }
    }
    held
}

/// The members `member` of the items of the list at `path` from object `id` now (an object list's
/// items read in one load, or a json array's items), for a selector premise ([`super::selector`]);
/// `None` when the path does not lead to a list.
async fn list_members(
    kits: &KitManager,
    view: Reader<'_>,
    described: &Described,
    id: &str,
    path: &str,
    member: &str,
) -> Option<super::selector::Items> {
    enum At {
        Object(String),
        Objects(Vec<String>),
        Json(Value),
    }
    let mut at = At::Object(id.to_owned());
    for segment in path.split('.').filter(|segment| !segment.is_empty()) {
        at = match at {
            At::Object(object) => {
                let answer = view.load(kits, json!([{ "target": object, "fields": [segment] }])).await?;
                let loaded = &answer["loaded"][0];
                let value = loaded["fields"].get(segment)?.clone();
                let kind =
                    described.field(loaded["type"].as_str().unwrap_or_default(), segment).and_then(|def| def["kind"].as_str()).unwrap_or("json");
                match kind {
                    "ref" => At::Object(value.as_str()?.to_owned()),
                    "list" => At::Objects(value.as_array()?.iter().map(|item| item.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()?),
                    "tree" => return None,
                    _ => At::Json(value),
                }
            }
            At::Objects(items) => At::Object(items.get(segment.parse::<usize>().ok()?)?.clone()),
            At::Json(value) => At::Json(match segment.parse::<usize>() {
                Ok(index) => value.get(index)?.clone(),
                Err(_) => value.get(segment)?.clone(),
            }),
        };
    }
    match at {
        At::Objects(items) => {
            if items.is_empty() {
                return Some(Vec::new());
            }
            let load = Value::Array(items.iter().map(|item| json!({ "target": item, "fields": [root_field(member)] })).collect());
            let answer = view.load(kits, load).await?;
            let loaded = answer["loaded"].as_array()?;
            Some(
                items
                    .iter()
                    .enumerate()
                    .map(|(at, _)| loaded.get(at).and_then(|item| super::selector::value_at(&item["fields"], member)).cloned())
                    .collect(),
            )
        }
        At::Json(Value::Array(items)) => Some(items.iter().map(|item| super::selector::value_at(item, member).cloned()).collect()),
        _ => None,
    }
}

/// The conflicts a check found: the first for each object.
///
/// The check against this connection's own earlier writes ([`Own::ThisCall`]) refuses only what is
/// proven. There a premise that could not be established ends nothing and hides nothing: the check
/// goes on, and a proven conflict takes the place of an `unknown` of the same object.
struct Found {
    conflicts: BTreeMap<String, Conflict>,
    proven_only: bool,
}

impl Found {
    fn new(own: Own<'_>) -> Self {
        Self { conflicts: BTreeMap::new(), proven_only: matches!(own, Own::ThisCall) }
    }

    /// Records `conflict`, and says whether that ends the check of its object.
    fn add(&mut self, conflict: Conflict) -> bool {
        let key = conflict.id.clone().unwrap_or_default();
        let ends = self.ends(&conflict);
        let settles = self.proven_only && ends && !self.ended(&key);
        if settles || !self.conflicts.contains_key(&key) {
            self.conflicts.insert(key, conflict);
        }
        ends
    }

    /// Records `conflict` under `key` in place of one found before.
    fn put(&mut self, key: String, conflict: Conflict) {
        if self.ends(&conflict) || !self.conflicts.contains_key(&key) {
            self.conflicts.insert(key, conflict);
        }
    }

    fn ends(&self, conflict: &Conflict) -> bool {
        !self.proven_only || conflict.is_proven()
    }

    /// Whether the check of the object `id` has ended.
    fn ended(&self, id: &str) -> bool {
        self.conflicts.get(id).is_some_and(|conflict| self.ends(conflict))
    }

    /// Whether the later steps of the call need no check: one before them is refused, or the kit
    /// does not answer.
    fn refuses(&self) -> bool {
        self.conflicts.values().any(|conflict| self.ends(conflict)) || (self.proven_only && has_failed())
    }

    fn is_empty(&self) -> bool {
        self.conflicts.is_empty()
    }

    fn into_vec(self) -> Vec<Conflict> {
        self.conflicts.into_values().collect()
    }
}

/// Records `conflict` ([`Found::add`]).
fn add_to(found: &mut Found, conflict: Conflict) -> bool {
    found.add(conflict)
}

/// The items of each list `places` names now, by the ids the tools use: the lists that are fields
/// of their owner in one load, those at a path from it (`body.paragraphs`) followed, a tree's
/// children of a node ([`tree_items`]); a list that cannot be read is left out, and why when that
/// says nothing of the document.
async fn lists_now<'a>(kits: &KitManager, view: Reader<'_>, places: impl Iterator<Item = &'a Place>) -> (Vec<(Place, Vec<String>)>, Option<Unread>) {
    let places: Vec<Place> = places.cloned().collect();
    let (direct, mut alone): (Vec<Place>, Vec<Place>) = places.into_iter().partition(|place| !place.1.contains('.'));
    let mut found = Vec::new();
    let mut unread = None;
    if !direct.is_empty() {
        let load: Vec<Value> = direct.iter().map(|place| json!({ "target": place.0, "fields": [place.1] })).collect();
        match view.load(kits, Value::Array(load)).await {
            Some(answer) => {
                for (place, loaded) in direct.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
                    let value = &loaded["fields"][&place.1];
                    if let Some(listed) = strings(value) {
                        found.push((place.clone(), listed));
                    } else if is_flat_tree(value) {
                        // A tree's top level, held by the place's owner.
                        found.push((place.clone(), tree_children(value, None)));
                    }
                }
            }
            // One of them is gone: each alone.
            None => alone.extend(direct),
        }
    }
    for place in alone {
        match items(kits, view, &place).await {
            Ok(Some(listed)) => found.push((place, listed)),
            Ok(None) => {}
            Err(why) => unread = Some(why),
        }
    }
    (found, unread)
}

/// Whether a changed path (`text`, `body.paragraphs.0.text`) and a wanted one are the same, or one
/// is inside the other (a change of `body` touches `body.paragraphs.0.text`, and the reverse).
pub(crate) fn overlaps(changed: &str, wanted: &str) -> bool {
    let literal = |path: &str| {
        path.strip_prefix('/').map(|path| path.split('/').map(|part| part.replace("~1", "/").replace("~0", "~")).collect::<Vec<_>>().join("."))
    };
    let changed_literal = literal(changed);
    let wanted_literal = literal(wanted);
    let changed = changed_literal.as_deref().unwrap_or(changed);
    let wanted = wanted_literal.as_deref().unwrap_or(wanted);
    let inside = |long: &str, short: &str| long.strip_prefix(short).is_some_and(|rest| rest.starts_with('.'));
    changed == wanted || inside(changed, wanted) || inside(wanted, changed)
}

/// Whether a change (`{ fields, edits }`) touches one of `wanted` (paths as receipts give them, or
/// in the kit's words, `named`); `skip` leaves out fields that are no content (positions);
/// `held` says whether a path leads into objects the object holds, which alone the kit's words
/// name.
fn touches_any(change: &Value, wanted: &BTreeSet<String>, skip: &dyn Fn(&str) -> bool, held: &dyn Fn(&str) -> bool) -> bool {
    let edits: Vec<&Value> = change["edits"].as_array().into_iter().flatten().collect();
    for field in change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|field| !skip(field)) {
        if wanted.iter().any(|wanted| overlaps(field, wanted)) {
            return true;
        }
        // The same change in the kit's words: the edits at or inside this field that give one.
        let mut named = edits
            .iter()
            .filter(|edit| edit["field"].as_str().is_some_and(|edit| overlaps(edit, field)))
            .filter_map(|edit| edit["named"].as_str())
            .peekable();
        if named.peek().is_none() {
            // No word of the kit's for it: a path the kit gave in its own words may name it, when
            // it leads into what the object holds.
            if field.contains('.') && held(field) && wanted.iter().any(|wanted| !wanted.starts_with('/') && wanted.contains(['/', '#'])) {
                return true;
            }
            continue;
        }
        if named.any(|named| wanted.iter().any(|wanted| overlaps(named, wanted))) {
            return true;
        }
    }
    false
}

/// A value of a field that says when an item is (a number, or a numeric string such as a tick
/// count).
fn time_of(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str().and_then(|text| text.trim().parse::<f64>().ok())).filter(|number| number.is_finite())
}

/// A place in time in a list (`within.time`, [`kition_kit::TimeSpan`]).
#[derive(Clone, Debug)]
struct Span {
    from: f64,
    to: f64,
    start: String,
    end: Option<String>,
    duration: Option<String>,
    identity: Option<String>,
}

impl Span {
    fn of(time: &Value) -> Option<Self> {
        let span = Self {
            from: time_of(&time["from"])?,
            to: time_of(&time["to"]).or_else(|| time_of(&time["from"]))?,
            start: time["start"].as_str()?.to_owned(),
            end: time["end"].as_str().map(str::to_owned),
            duration: time["duration"].as_str().map(str::to_owned),
            identity: time["identity"].as_str().map(str::to_owned),
        };
        (span.from <= span.to).then_some(span)
    }

    /// The fields an item's time is read from.
    fn fields(&self) -> Vec<String> {
        std::iter::once(self.start.clone()).chain(self.end.clone()).chain(self.duration.clone()).collect()
    }

    /// Whether an item with these field values covers the place; `None` when a value is missing.
    fn covers(&self, values: &Map<String, Value>) -> Option<bool> {
        let start = time_of(values.get(&self.start)?)?;
        if self.end.is_none() && self.duration.is_none() {
            return Some(if self.to > self.from { self.from <= start && start < self.to } else { start == self.from });
        }
        let end = match (&self.end, &self.duration) {
            (Some(end), _) => time_of(values.get(end)?)?,
            (None, Some(duration)) => start + time_of(values.get(duration)?)?,
            (None, None) => return None,
        };
        Some(if self.to > self.from { start < self.to && end > self.from } else { start <= self.from && self.from < end })
    }
}

/// JSON windows replay the complete JSON field, so deletions and selector parents that have
/// disappeared from the current answer remain visible in history.
async fn json_window(
    kits: &KitManager,
    view: Reader<'_>,
    described: &Described,
    place: &Place,
    span: &Span,
    entries: &[Entry],
    own: Own<'_>,
) -> Option<Option<&'static str>> {
    let mut owner = place.0.clone();
    let mut path = place.1.as_str();
    loop {
        let (field, rest) = path.split_once('.').unwrap_or((path, ""));
        let object = view.object(kits, &owner).await?;
        let kind = described.field(object["type"].as_str()?, field)?["kind"].as_str()?;
        let value = object["fields"].get(field)?;
        if kind == "ref" {
            owner = value.as_str()?.to_owned();
            path = rest;
            continue;
        }
        if kind != "json" {
            return None;
        }
        owner = id_text(&object["id"])?;
        let project = |value: &Value| -> Option<BTreeMap<String, Vec<Value>>> {
            let mut selected = BTreeMap::new();
            let entries: Vec<_> = match super::selector::value_at(value, rest)? {
                Value::Array(items) => items.iter().map(|item| (None, item)).collect(),
                Value::Object(items) => items.iter().map(|(key, item)| (Some(key), item)).collect(),
                _ => return None,
            };
            for (map_key, item) in entries {
                let fields = item.as_object()?;
                if !span.covers(fields)? {
                    continue;
                }
                let ordering: Vec<Value> = span.fields().iter().map(|field| fields.get(field).cloned()).collect::<Option<_>>()?;
                let identity = match &span.identity {
                    Some(key) => super::selector::value_at(item, key)?.clone(),
                    None => map_key.map_or_else(|| json!(ordering), |key| json!(key)),
                };
                if !(identity.is_string() || identity.is_number() || span.identity.is_none())
                    || selected.insert(identity.to_string(), ordering).is_some()
                {
                    return None;
                }
            }
            Some(selected)
        };
        let mut after = value.clone();
        for entry in entries.iter().rev() {
            let Some(change) = entry.changes.as_ref().and_then(|changes| listed(changes, "changed", &owner)) else { continue };
            let Some(before) = super::selector::before_value(field, &after, change) else { return Some(Some("unknown")) };
            if !own.wrote(entry) {
                let (Some(was), Some(now)) = (project(&before), project(&after)) else { return Some(Some("unknown")) };
                if was != now {
                    return Some(Some("relocated"));
                }
            }
            after = before;
        }
        return Some(None);
    }
}

/// Which items of the list `place` covered the place in time `span` after each entry since
/// `basis`, replayed back from now (the items `listed` now, their times read in one load) through
/// every entry's change set (created, deleted with `$was`, moved in and out, the edits of the
/// time fields): for each entry by others, the items it put under the place (`relocated`) and
/// those it took from there (`deleted` or `relocated`). An item whose time an entry does not tell
/// (a deletion without `$was`, a time field changed without its edit) counts as changed there
/// when that entry is by others.
async fn covering(
    kits: &KitManager,
    view: Reader<'_>,
    place: &Place,
    span: &Span,
    listed: &[String],
    entries: &[Entry],
    own: Own<'_>,
) -> Vec<(String, &'static str)> {
    let fields = span.fields();
    let at_place = |position: &Value| place_of_position(position).is_some_and(|(was, _)| was == *place);
    // Every item the replay meets: those listed now, and those moved out of the list since.
    let mut ids: Vec<String> = listed.to_vec();
    for entry in entries {
        for moved in entry.changes.as_ref().and_then(|changes| changes["moved"].as_array()).into_iter().flatten() {
            if moved.get("from").is_some_and(at_place)
                && !moved.get("to").is_some_and(at_place)
                && let Some(id) = moved["id"].as_str()
                && !ids.iter().any(|known| known == id)
            {
                ids.push(id.to_owned());
            }
        }
    }
    let mut values: HashMap<String, Map<String, Value>> = HashMap::new();
    if !ids.is_empty() {
        let load: Vec<Value> = ids.iter().map(|id| json!({ "target": id, "fields": fields })).collect();
        if let Some(answer) = view.load(kits, Value::Array(load)).await {
            for (id, loaded) in ids.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
                values.insert(id.clone(), loaded["fields"].as_object().cloned().unwrap_or_default());
            }
        }
    }
    let mut members: BTreeSet<String> = listed.iter().cloned().collect();
    let created_since: BTreeSet<&str> = entries
        .iter()
        .filter_map(|entry| entry.changes.as_ref())
        .flat_map(|changes| changes["created"].as_array().into_iter().flatten())
        .filter_map(|item| item["id"].as_str())
        .collect();
    let mut found: Vec<(String, &'static str)> = Vec::new();
    for entry in entries.iter().rev() {
        let Some(changes) = &entry.changes else { continue };
        let after = members.clone();
        let after_values = values.clone();
        let mut unsure: BTreeSet<String> = BTreeSet::new();
        let mut gone: BTreeSet<String> = BTreeSet::new();
        // The time fields as they were before the entry.
        for change in changes["changed"].as_array().into_iter().flatten() {
            let Some(id) = change["id"].as_str() else { continue };
            let told: Vec<&str> = change["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|field| fields.iter().any(|wanted| wanted == field))
                .collect();
            if told.is_empty() {
                continue;
            }
            let item = values.entry(id.to_owned()).or_default();
            for field in told {
                match change["edits"].as_array().into_iter().flatten().find(|edit| edit["field"] == field) {
                    Some(edit) => {
                        item.insert(field.to_owned(), edit["before"].clone());
                    }
                    None => {
                        unsure.insert(id.to_owned());
                    }
                }
            }
        }
        for created in changes["created"].as_array().into_iter().flatten().filter(|item| item.get("at").is_some_and(at_place)) {
            if let Some(id) = created["id"].as_str() {
                members.remove(id);
            }
        }
        for deleted in changes["deleted"].as_array().into_iter().flatten().filter(|item| item.get("at").is_some_and(at_place)) {
            let Some(id) = deleted["id"].as_str() else { continue };
            members.insert(id.to_owned());
            gone.insert(id.to_owned());
            match deleted["$was"].as_object() {
                Some(was) => {
                    values.insert(id.to_owned(), was.clone());
                }
                None => {
                    unsure.insert(id.to_owned());
                }
            }
        }
        for moved in changes["moved"].as_array().into_iter().flatten() {
            let Some(id) = moved["id"].as_str() else { continue };
            let (from, to) = (moved.get("from").is_some_and(at_place), moved.get("to").is_some_and(at_place));
            if from && !to {
                members.insert(id.to_owned());
            } else if to && !from {
                members.remove(id);
            }
        }
        if own.wrote(entry) {
            continue;
        }
        let state = |members: &BTreeSet<String>, values: &HashMap<String, Map<String, Value>>, id: &str| {
            if members.contains(id) { values.get(id).and_then(|item| span.covers(item)) } else { Some(false) }
        };
        let mut touched: BTreeSet<&String> = after.iter().chain(members.iter()).collect();
        touched.retain(|id| unsure.contains(*id) || after.contains(*id) != members.contains(*id) || after_values.get(*id) != values.get(*id));
        for id in touched {
            let (was, now) = (state(&members, &values, id), state(&after, &after_values, id));
            let reason = if gone.contains(id) && !created_since.contains(id.as_str()) { "deleted" } else { "relocated" };
            match (was, now) {
                (Some(was), Some(now)) if !unsure.contains(id) => {
                    if was != now {
                        found.push((id.clone(), if was { reason } else { "relocated" }));
                    }
                }
                // What it was is not told: it may have been under the place.
                _ => found.push((id.clone(), reason)),
            }
        }
    }
    found
}

/// How many objects one `context.covered` request carries at most; beyond, the guard refuses a
/// write by such a place without asking. One request, not
/// chunks: the kit answers what the place named with every object put back at once (a parent and
/// its child in two chunks would each be answered with the other where it is now).
pub(crate) const COVERED_BUDGET: usize = 4096;

/// What others did to one object since `basis`, as a place the kit tells by being asked reads it.
#[derive(Default)]
struct Touched {
    created: bool,
    deleted: Option<Map<String, Value>>,
    moved: bool,
}

/// The objects others put under, or took from, a place the kit tells by being asked
/// ([`kition_kit::Covers`]), with the reason; `Err` with why when it cannot be told.
///
/// Every object others created, deleted, moved in a list, or changed in a field that is a position
/// (or a path inside one) or one of `covers` since `basis` is asked about in one request, with its
/// values at `basis` (each field rebuilt from now back through every entry's edits, the earliest
/// `before` winning; a deleted object's from the `$was` the journal kept; a created one as not
/// there). The kit answers what the place named at `basis`: an object under it now and not then
/// was put there, one under it then and not now was taken away (`deleted` when others deleted
/// it), and an object others moved that held what was there (a parent) and is not there now
/// carried it away.
#[allow(clippy::too_many_arguments)]
async fn covered_by(
    kits: &KitManager,
    view: Reader<'_>,
    described: &Described,
    ask: &Ask,
    now_under: &[String],
    covers: &[String],
    entries: &[Entry],
    own: Own<'_>,
) -> Result<Vec<(String, &'static str)>, String> {
    let relevant = |ty: &str, field: &str| described.position(ty, field) || covers.iter().any(|wanted| overlaps(field, wanted));
    let mut touched: BTreeMap<String, Touched> = BTreeMap::new();
    let mut types: BTreeMap<String, String> = BTreeMap::new();
    // Created since `basis` by anyone: not there at `basis`.
    let mut new: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let Some(changes) = &entry.changes else { return Err("a change since your basis is not known".to_owned()) };
        let others = !own.wrote(entry);
        for item in changes["created"].as_array().into_iter().flatten() {
            let Some(id) = id_text(&item["id"]) else { continue };
            new.insert(id.clone());
            if others {
                touched.entry(id).or_default().created = true;
            }
        }
        for item in changes["deleted"].as_array().into_iter().flatten() {
            let Some(id) = id_text(&item["id"]) else { continue };
            types.insert(id.clone(), item["type"].as_str().unwrap_or_default().to_owned());
            if new.contains(&id) {
                touched.remove(&id);
                continue;
            }
            if others {
                touched.entry(id).or_default().deleted = Some(item["$was"].as_object().cloned().unwrap_or_default());
            }
        }
        for item in changes["moved"].as_array().into_iter().flatten().filter(|_| others) {
            if let Some(id) = id_text(&item["id"]) {
                touched.entry(id).or_default().moved = true;
            }
        }
        for item in changes["changed"].as_array().into_iter().flatten() {
            let Some(id) = id_text(&item["id"]) else { continue };
            let ty = item["type"].as_str().unwrap_or_default();
            types.insert(id.clone(), ty.to_owned());
            // A change that carries others with it, when the place says so.
            let carries = item.get("carries").is_some() && covers.iter().any(|field| field == "carries");
            if others && (carries || item["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|field| relevant(ty, field))) {
                touched.entry(id).or_default().moved = true;
            }
        }
    }
    let mut found: Vec<(String, &'static str)> = Vec::new();
    // Every object others touched: those they created since are asked as not there at `basis`.
    let asked: Vec<String> = touched.keys().cloned().collect();
    if asked.is_empty() {
        return Ok(found);
    }
    if asked.len() > COVERED_BUDGET {
        return Err(format!(
            "others changed {} objects since your basis that may have moved into or out of this place, more than the guard asks the kit about at once ({COVERED_BUDGET}): inspect again and name the objects by id",
            asked.len()
        ));
    }
    // The relevant fields each asked object changed since `basis` (by anyone), by the field they
    // start at.
    let mut roots: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for entry in entries {
        for item in entry.changes.as_ref().and_then(|changes| changes["changed"].as_array()).into_iter().flatten() {
            let Some(id) = item["id"].as_str().and_then(|id| asked.iter().find(|asked| *asked == id)) else { continue };
            let ty = item["type"].as_str().unwrap_or_default();
            for field in item["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|field| relevant(ty, field)) {
                roots.entry(id.as_str()).or_default().insert(root_field(field).to_owned());
            }
        }
    }
    // The values now of the stored fields to rebuild, in one load (a deleted object's are its `$was`).
    let live: Vec<(&String, Vec<String>)> = asked
        .iter()
        .filter(|id| touched.get(*id).is_some_and(|touched| touched.deleted.is_none() && !touched.created))
        .map(|id| (id, roots.get(id.as_str()).map(|roots| roots.iter().filter(|root| !root.starts_with('~')).cloned().collect()).unwrap_or_default()))
        .filter(|(_, fields): &(&String, Vec<String>)| !fields.is_empty())
        .collect();
    let mut current: HashMap<String, Map<String, Value>> = HashMap::new();
    if !live.is_empty() {
        let load = Value::Array(live.iter().map(|(id, fields)| json!({ "target": id, "fields": fields })).collect());
        if let Some(answer) = view.load(kits, load).await {
            for ((id, _), loaded) in live.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
                current.insert((*id).clone(), loaded["fields"].as_object().cloned().unwrap_or_default());
            }
        }
    }
    let mut objects = Vec::with_capacity(asked.len());
    for id in &asked {
        if touched.get(id).is_some_and(|touched| touched.created) {
            objects.push(json!({ "id": id, "before": {}, "created": true }));
            continue;
        }
        let deleted = touched.get(id).and_then(|touched| touched.deleted.clone());
        let mut before: Map<String, Value> = match &deleted {
            Some(was) => was.clone(),
            None => current.get(id).cloned().unwrap_or_default(),
        };
        let mut unknown: BTreeSet<String> = BTreeSet::new();
        // A deletion the journal kept nothing of (no `$was`): where it was is not known.
        if deleted.as_ref().is_some_and(Map::is_empty) {
            unknown.insert("$was".to_owned());
        }
        // Back from now through every entry, newest first: each edit's `before` replaces the
        // value at its path, so the earliest wins.
        for entry in entries.iter().rev() {
            let Some(change) = entry.changes.as_ref().and_then(|changes| listed(changes, "changed", id)) else { continue };
            let ty = change["type"].as_str().unwrap_or_default();
            for field in change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|field| relevant(ty, field)) {
                let edits: Vec<&Value> = change["edits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|edit| edit["field"].as_str().is_some_and(|edit| overlaps(edit, field)))
                    .collect();
                if edits.is_empty() || edits.iter().any(|edit| edit.get("before").is_none()) {
                    unknown.insert(root_field(field).to_owned());
                    continue;
                }
                for edit in edits {
                    let path = edit["field"].as_str().unwrap_or_default();
                    set_path(&mut before, path, edit["before"].clone());
                }
            }
            if let Some(fields) = entry.changes.as_ref().and_then(|changes| changes["$text"][id].as_object()) {
                for (path, value) in fields {
                    if relevant(ty, path) {
                        set_path(&mut before, path, value.clone());
                        unknown.remove(root_field(path));
                    }
                }
            }
        }
        // Only what changed since `basis` is told: the kit takes the rest as it is now.
        let told: BTreeSet<String> = roots.get(id.as_str()).cloned().unwrap_or_default();
        if deleted.is_none() {
            before.retain(|field, _| told.contains(field));
        }
        // List order is part of a kit's hit test too. This reserved metadata is not a model field.
        if let Some(at) = entries.iter().find_map(|entry| {
            entry.changes.as_ref().and_then(|changes| {
                listed(changes, "moved", id)
                    .and_then(|item| item.get("from"))
                    .or_else(|| listed(changes, "deleted", id).and_then(|item| item.get("at")))
            })
        }) {
            before.insert("$at".into(), at.clone());
        }
        let mut object = json!({ "id": id, "before": before });
        if deleted.is_some() {
            object["deleted"] = json!(true);
        }
        if !unknown.is_empty() {
            object["unknown"] = json!(unknown);
        }
        objects.push(object);
    }
    let cannot = "the kit cannot say what was at this place at your basis: inspect again and name the objects by id";
    let Some(answer) = view.covered(kits, ask, objects).await else { return Err(cannot.to_owned()) };
    let Some(then) = answer["under"].as_array() else { return Err(cannot.to_owned()) };
    let then: Vec<String> = then.iter().filter_map(id_text).collect();
    let said: HashMap<String, Option<bool>> =
        answer["covered"].as_array().into_iter().flatten().filter_map(|item| Some((id_text(&item["id"])?, item["covered"].as_bool()))).collect();
    if let Some(id) =
        asked.iter().filter(|id| touched.get(*id).is_some_and(|touched| !touched.created)).find(|id| said.get(*id).copied().flatten().is_none())
    {
        return Err(format!("the kit cannot say whether `{id}` was at this place at your basis: inspect again and name the objects by id"));
    }
    for item in answer["covered"].as_array().into_iter().flatten() {
        if item.get("gone").is_some_and(|value| !value.is_boolean()) {
            return Err("the kit cannot say whether a covered object still exists".into());
        }
    }
    let gone = |id: &str| {
        touched.get(id).is_some_and(|touched| touched.deleted.is_some())
            || answer["covered"].as_array().into_iter().flatten().any(|item| id_text(&item["id"]).as_deref() == Some(id) && item["gone"] == true)
    };
    for item in answer["covered"].as_array().into_iter().flatten() {
        let Some(id) = id_text(&item["id"]).filter(|id| asked.contains(id) && then.contains(id)) else { continue };
        if item["content"] == "deleted" || (gone(&id) && now_under.contains(&id)) {
            found.push((id, "deleted"));
            continue;
        }
        if !now_under.contains(&id) {
            continue;
        }
        match item.get("content") {
            Some(Value::String(value)) if value == "changed" => found.push((id, "changed")),
            None => {}
            Some(Value::String(value)) if value == "same" => {}
            _ => return Err(format!("the kit cannot compare covered content of `{id}` at your basis")),
        }
    }
    // Put there: under the place now, not at `basis`.
    for id in now_under.iter().filter(|id| !then.contains(id)) {
        found.push((id.clone(), "relocated"));
    }
    // Taken away: under the place at `basis`, not now; and what carried it away (a parent others
    // moved, covered at `basis` and not under the place now).
    for id in then.iter().filter(|id| !now_under.contains(id)) {
        found.push((id.clone(), if gone(id) { "deleted" } else { "relocated" }));
    }
    // Only when what the place names changed: a parent moved that left what it holds
    // under the place carried nothing away.
    let same = then.iter().collect::<BTreeSet<_>>() == now_under.iter().collect::<BTreeSet<_>>();
    for id in asked.iter().filter(|id| !same && said.get(*id).copied().flatten() == Some(true) && !now_under.contains(id) && !then.contains(id)) {
        found.push((id.clone(), if gone(id) { "deleted" } else { "relocated" }));
    }
    Ok(found)
}

/// Sets the value at `path` (`location`, `location.0`) in `fields`, making the containers on the
/// way.
fn set_path(fields: &mut Map<String, Value>, path: &str, value: Value) {
    let mut segments = path.split('.');
    let Some(first) = segments.next() else { return };
    let rest: Vec<&str> = segments.collect();
    if rest.is_empty() {
        fields.insert(first.to_owned(), value);
        return;
    }
    let mut at = fields.entry(first.to_owned()).or_insert(Value::Null);
    for segment in rest {
        at = match segment.parse::<usize>() {
            Ok(index) => {
                if !at.is_array() {
                    *at = Value::Array(Vec::new());
                }
                let Some(items) = at.as_array_mut() else { return };
                while items.len() <= index {
                    items.push(Value::Null);
                }
                &mut items[index]
            }
            Err(_) => {
                if !at.is_object() {
                    *at = Value::Object(Map::new());
                }
                let Some(members) = at.as_object_mut() else { return };
                members.entry(segment.to_owned()).or_insert(Value::Null)
            }
        };
    }
    *at = value;
}

/// The conflicts of `premises` with the entries after `basis` (`entries`, oldest first) by
/// authors that are not its `own`, on the document `view` reads. Empty: the write may run.
/// A missing contract stays a conflict; an invalid input keeps the model's error.
pub(crate) enum ContractError {
    Missing,
    Invalid(super::KitToolError),
}

impl From<()> for ContractError {
    fn from((): ()) -> Self {
        Self::Missing
    }
}

/// What of a document's comments the raw operation `op` writes, on an object of the type `ty` (a new
/// one, for `create`), as its refusal names it. `None`: no comment, and no list of them.
fn comments_written(name: &str, ty: &str, def: &Value, op: &Value) -> Option<String> {
    if comment::is_comment_type(ty) {
        return Some(if name == "create" {
            format!("no new `{ty}` is made here")
        } else {
            format!("`{}` is a `{ty}`", id_text(&op["target"]).unwrap_or_default())
        });
    }
    let field = op["field"].as_str()?;
    def["fields"][field]["of"].as_str().filter(|of| comment::is_comment_type(of))?;
    Some(format!("`{ty}.{field}` holds comments"))
}

/// Resolve the kit's declared premise contract without writing to the source document.
pub(crate) async fn batch_contract(kits: &KitManager, view: Reader<'_>, ops: &[Value]) -> Result<Vec<Value>, ContractError> {
    let described = view.described(kits).await.ok_or(())?;
    let schema = crate::drafts::schema_of(&described).ok();
    let targets: Vec<_> = ops
        .iter()
        .filter(|op| op["op"] != "command" && op["op"] != "create")
        .filter_map(|op| id_text(&op["target"]))
        .filter(|target| target != "root" && !target.starts_with('$'))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut types = BTreeMap::new();
    for targets in targets.chunks(256) {
        let loads: Vec<_> = targets.iter().map(|target| json!({"target":target,"fields":[]})).collect();
        if let Some(answer) = view.load(kits, json!(loads)).await
            && let Some(loaded) = answer["loaded"].as_array().filter(|loaded| loaded.len() == targets.len())
        {
            for (target, object) in targets.iter().zip(loaded) {
                if let Some(ty) = object["type"].as_str() {
                    types.insert(target.clone(), ty.to_owned());
                }
            }
        }
    }
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    let mut guarded = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        if op["op"] == "command" {
            guarded.push(op.clone());
            continue;
        }
        let mut name = op["op"].as_str().ok_or(())?;
        let ty = if name == "create" {
            op["type"].as_str().map(str::to_owned)
        } else {
            let target = op["target"].as_str().map(str::to_owned).or_else(|| id_text(&op["target"])).unwrap_or_default();
            if target == "root" {
                described["root"].as_str().map(str::to_owned)
            } else if let Some(ty) = aliases.get(&target) {
                Some(ty.clone())
            } else if let Some(ty) = types.get(&target) {
                Some(ty.clone())
            } else {
                view.load(kits, json!([{"target":target,"fields":[]}]))
                    .await
                    .and_then(|answer| answer["loaded"][0]["type"].as_str().map(str::to_owned))
            }
        };
        // A gone target must reach the identity guard, which can report `deleted` precisely.
        let Some(mut ty) = ty else {
            if op["target"].as_str().is_some_and(|target| target.starts_with('$')) {
                let prefix: Vec<_> = ops.iter().take(index).cloned().collect();
                let plan = view
                    .context(
                        kits,
                        "plan",
                        Map::from_iter([
                            ("action".into(), json!("begin")),
                            ("steps".into(), json!([])),
                            ("ops".into(), json!(prefix)),
                            ("step".into(), json!(index)),
                        ]),
                    )
                    .await
                    .map_err(|_| ())?
                    .ok_or(())?;
                let token = plan["token"].as_str().ok_or(())?;
                let references = plan["refs"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(key, value)| id_text(value).map(|value| (key.clone(), value)))
                    .collect();
                let current = remap_batch(&json!({"ops":[op]}), &references);
                let resolved = id_text(&current["ops"][0]["target"]).is_some_and(|target| !target.starts_with('$'));
                let result = if resolved {
                    Box::pin(batch_contract(kits, Reader::Plan { source: &view, token }, current["ops"].as_array().ok_or(())?)).await
                } else {
                    Err(ContractError::Missing)
                };
                let _ = view.context(kits, "plan", Map::from_iter([("action".into(), json!("end")), ("token".into(), json!(token))])).await;
                // The operation was looked at alone: its refusal names its place in the batch.
                guarded.extend(result.map_err(|refused| match refused {
                    ContractError::Invalid(error) => ContractError::Invalid(error.at(Some(index))),
                    ContractError::Missing => ContractError::Missing,
                })?);
                continue;
            }
            guarded.push(op.clone());
            continue;
        };
        if name == "create"
            && let Some(alias) = op["ref"].as_str()
        {
            aliases.insert(alias.to_owned(), ty.clone());
        }
        let mut mapped_op = op.clone();
        let (written_on, mut nested) = (ty.clone(), false);
        // A nested holder path (`target: 1, field: "comp.layers"`, the place a receipt's move
        // names) is checked with the contract of the object holding its last field, on that
        // object (`list.move.layers` of the comp), as the object model applies it: no new
        // declaration (data-model.md, "Positional Batches And Replay").
        if name != "create"
            && let Some(path) = op["field"].as_str().filter(|path| path.contains('.'))
            && let Some(target) = id_text(&op["target"])
            && let Some((holder, holder_type, field)) = nested_holder(kits, view, &described, &target, &ty, path).await
        {
            mapped_op["target"] = json!(holder);
            mapped_op["field"] = json!(field);
            ty = holder_type;
            nested = true;
        }
        let mut def = &described["types"][&ty];
        if def["readOnly"] == true || mapped_op["field"].as_str().is_some_and(|field| def["fields"][field]["readOnly"] == true) {
            // Comments: said at once. That another changed one is no reason to read it and try again.
            if let Some(what) = comments_written(name, &ty, def, &mapped_op) {
                let error =
                    super::KitToolError::new(super::ErrorCode::Batch(kition_kdm::batch::BatchErrorCode::ReadOnly), comment::batch_refusal(&what));
                return Err(ContractError::Invalid(error.at(Some(index))));
            }
            guarded.push(op.clone());
            continue;
        }
        // Validate literal register values before contract admission. This reads only the
        // schema: neither the kit nor a scratch command can write through a stale premise.
        if name == "set"
            && let (Some(schema), Some(field)) = (&schema, mapped_op["field"].as_str())
            && schema.field(&ty, field).is_ok_and(|field| field.kind != kition_kdm::FieldKind::Ref)
            && let Err(error @ kition_kdm::KdmError::InvalidValue { .. }) = schema.check_set_value(&ty, field, &op["value"])
        {
            return Err(ContractError::Invalid(
                super::KitToolError::new(super::ErrorCode::Batch(kition_kdm::batch::BatchErrorCode::InvalidValue), error.to_string()).at(Some(index)),
            ));
        }
        if let Some(field) = mapped_op["field"].as_str().map(str::to_owned) {
            let field = field.as_str();
            let field_def = &def["fields"][field];
            if let Some(child) = field_def["of"].as_str().filter(|child| described["types"][*child]["projected"] == true)
                && (name.starts_with("list.")
                    || name.starts_with("tree.")
                    || name == "set" && field_def["kind"] == "ref" && field_def["owns"] == true)
            {
                // Container edits use the projected child's contract, just as projection routing does.
                let holder = mapped_op["target"].clone();
                let mut item = op.get("item").or_else(|| op.get("node")).cloned();
                if field_def["kind"] == "ref" {
                    item = item.or_else(|| op.get("value").cloned());
                    name = "ref.set";
                    mapped_op.as_object_mut().ok_or(())?.remove("field");
                }
                if item.is_none()
                    && let Some(index) = op[if name == "list.move" { "from" } else { "index" }].as_u64()
                {
                    item = view
                        .load(kits, json!([{"target":holder,"fields":[field]}]))
                        .await
                        .and_then(|loaded| loaded["loaded"][0]["fields"][field].get(index as usize).cloned());
                }
                if let Some(item) = item {
                    mapped_op["target"] = item;
                    mapped_op["in"] = json!(format!("{}.{field}", id_text(&holder).ok_or(())?));
                }
                ty = child.to_owned();
                def = &described["types"][&ty];
            }
        }
        let keyed = mapped_op["field"].as_str().map(|field| format!("{name}.{field}"));
        let mappings = if def["projected"] == true { &def["projectedOps"] } else { &def["batchOps"] };
        let mut mapping = keyed.as_ref().and_then(|key| mappings.get(key)).or_else(|| mappings.get(name)).or_else(|| mappings.get("*"));
        // A nested path the holder declares nothing for keeps a contract its owner declares for
        // the whole path (`list.move.comp.layers`, `list.move` or `*` on the item).
        if mapping.is_none() && nested {
            let owner = &described["types"][&written_on];
            let mappings = if owner["projected"] == true { &owner["projectedOps"] } else { &owner["batchOps"] };
            let keyed = op["field"].as_str().map(|field| format!("{name}.{field}"));
            mapping = keyed.as_ref().and_then(|key| mappings.get(key)).or_else(|| mappings.get(name)).or_else(|| mappings.get("*"));
            if mapping.is_some() {
                mapped_op = op.clone();
            }
        }
        let Some(mapping) = mapping else {
            // Ask the actual model to validate a rejected raw prefix in an isolated fork.
            // Its literal-field rules may differ from KDM's held paths. Never execute a
            // command here: a missing contract must not trigger a command's side effects.
            if ops[..=index].iter().all(|op| op["op"] != "command") {
                let plan = view
                    .context(
                        kits,
                        "plan",
                        Map::from_iter([
                            ("action".into(), json!("begin")),
                            ("steps".into(), json!([])),
                            ("ops".into(), json!(&ops[..=index])),
                            ("step".into(), json!(index + 1)),
                        ]),
                    )
                    .await;
                match plan {
                    Err(error) if matches!(error.code, super::ErrorCode::Batch(_)) => return Err(ContractError::Invalid(error)),
                    Ok(Some(plan)) => {
                        if let Some(token) = plan["token"].as_str() {
                            let _ =
                                view.context(kits, "plan", Map::from_iter([("action".into(), json!("end")), ("token".into(), json!(token))])).await;
                        }
                    }
                    _ => {}
                }
            }
            return Err(ContractError::Missing);
        };
        if mapping["direct"] == true {
            guarded.push(op.clone());
        } else {
            let command = mapping["command"].as_str().filter(|command| !command.is_empty()).ok_or(())?;
            let mut params = Map::new();
            for (parameter, path) in mapping["params"].as_object().into_iter().flatten() {
                let value = path.as_str().ok_or(())?.split('.').try_fold(&mapped_op, |value, key| match value {
                    Value::Array(items) => key.parse::<usize>().ok().and_then(|index| items.get(index)),
                    _ => value.get(key),
                });
                if let Some(value) = value {
                    params.insert(parameter.clone(), value.clone());
                }
            }
            guarded.push(json!({"op":"command","id":command,"params":params,"on":op.get("on"),"at":op.get("at")}));
        }
    }
    Ok(guarded)
}

/// Why a later step's premises could not be checked after an earlier step.
enum StepFailure {
    /// The kit could not establish the document after the earlier step: a premise conflict.
    Conflict(Box<Conflict>),
    /// The earlier step itself failed (its parameters, its command, its operation's value): the
    /// earlier step's own error, which the call answers instead of a premise conflict.
    Failed(super::KitToolError),
}

/// Whether an error is about the step itself, whatever document it runs on: its parameters, its
/// operation or value, its command. A step that fails for what it finds in the document (an
/// object gone, a command disabled there) is not: the document may have changed under it.
fn about_the_step_itself(code: super::ErrorCode) -> bool {
    use kition_kdm::batch::BatchErrorCode;
    matches!(
        code,
        super::ErrorCode::InvalidParams
            | super::ErrorCode::UnknownCommand
            | super::ErrorCode::Batch(BatchErrorCode::InvalidValue | BatchErrorCode::InvalidOp)
    )
}

/// A kit's refusal to plan past the earlier step `index`, `what` (`step` or `operation`) `prior`:
/// that step's own error when the kit names the step (`data.step`, [`super::KitToolError::step`])
/// and the error is about the step itself ([`about_the_step_itself`]), answered at the step's
/// index; the error back (`Err`), a premise conflict, when the plan itself failed (a limit, an
/// expired token) or the step failed on what it found in the document.
fn earlier_step_failed(error: super::KitToolError, what: &str, index: usize, prior: &str) -> Result<super::KitToolError, super::KitToolError> {
    match error.step {
        Some(_) if about_the_step_itself(error.code) => {
            Ok(error.of_command().context(&format!("{what} {index} (`{prior}`) failed, so nothing was run: ")).at(Some(index)))
        }
        _ => Err(error),
    }
}

/// Read the document after the preceding step, preserving both the replay error and
/// the command whose premises would have been checked on that document. When the preceding
/// step itself fails, its own error (with its index), not a premise conflict.
async fn after_step(
    kits: &KitManager,
    view: Reader<'_>,
    active: Option<&str>,
    index: usize,
    previous: &Value,
    command: &str,
) -> Result<Value, StepFailure> {
    let mut params = Map::from_iter([
        ("action".into(), json!(if active.is_some() { "advance" } else { "begin" })),
        ("token".into(), json!(active)),
        ("step".into(), json!(index)),
        ("steps".into(), json!([])),
    ]);
    let batch = previous.get("op").is_some();
    params.insert(if batch { "ops" } else { "steps" }.into(), json!([previous]));
    let answer = view.context(kits, "plan", params).await;
    let prior = step_name(previous);
    let why = match answer {
        Ok(Some(plan)) if plan["token"].is_string() || (!batch && plan["closed"] == true) => return Ok(plan),
        Ok(_) => "the kit returned no plan token".into(),
        Err(error) => match earlier_step_failed(error, if batch { "operation" } else { "step" }, index - 1, prior) {
            Ok(own) => return Err(StepFailure::Failed(own)),
            Err(planning) => planning.message,
        },
    };
    let detail = format!(
        "checking step {index} `{command}` after step {} `{prior}`: {why}. To retry, split the plan into smaller guarded calls and use the ids returned by earlier calls",
        index - 1
    );
    let mut conflict = Conflict::unknown().because(Unavailable::Plan);
    conflict.place = Some(json!({"step":index,"command":command,"unknown":detail}));
    Err(StepFailure::Conflict(Box::new(conflict)))
}

fn step_name(step: &Value) -> &str {
    let key = if step["op"] == "command" {
        "id"
    } else if step.get("op").is_some() {
        "op"
    } else {
        "command"
    };
    step[key].as_str().unwrap_or_default()
}

pub(crate) async fn batch_conflicts(
    kits: &KitManager,
    view: Reader<'_>,
    batch: (&[Value], &HashMap<String, Acts>),
    entries: &[Entry],
    own: Own<'_>,
    inputs: Option<&Value>,
    basis_model: Option<&Value>,
) -> Result<Vec<Conflict>, super::KitToolError> {
    let (ops, acts) = batch;
    if entries.is_empty()
        && let Ok(contract) = batch_contract(kits, view, ops).await
        && contract.iter().all(|op| op["op"] != "command")
    {
        return checked_at(kits, view, &Premises::of_batch(&contract, acts), entries, own, inputs, basis_model).await.map(|(found, _)| found);
    }
    let mut found = Found::new(own);
    let mut active: Option<String> = None;
    for index in 0..ops.len() {
        let plan = if index == 0 {
            None
        } else {
            match after_step(kits, view, active.as_deref(), index, &ops[index - 1], step_name(&ops[index])).await {
                Ok(plan) => Some(plan),
                Err(StepFailure::Conflict(conflict)) => {
                    add_to(&mut found, *conflict);
                    break;
                }
                Err(StepFailure::Failed(error)) => {
                    end_plan(kits, view, active).await;
                    return Err(error);
                }
            }
        };
        let token = plan.as_ref().and_then(|plan| plan["token"].as_str());
        if let Some(token) = token {
            active = Some(token.to_owned());
        }
        let reader = token.map(|token| Reader::Plan { source: &view, token }).unwrap_or(view);
        let mut history = entries.to_vec();
        if let Some(plan) = &plan {
            history.push(Entry::planned(plan["changes"].clone()));
        }
        let references = plan
            .as_ref()
            .and_then(|plan| plan["refs"].as_object())
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| id_text(value).map(|value| (key.clone(), value)))
            .collect();
        let current = remap_batch(&json!({"ops":[ops[index]]}), &references);
        let contract = batch_contract(kits, reader, current["ops"].as_array().expect("batch operations")).await;
        if let Ok(contract) = contract {
            let mut one = Premises::of_batch(&contract, acts);
            if let Some(plan) = &plan {
                one.state.retain(|field| plan["beforeState"].get(field) == plan["state"].get(field));
            }
            for step in &mut one.steps {
                step.ask.step = index;
            }
            let here = match checked_at(kits, reader, &one, &history, own, inputs, basis_model).await {
                Ok((here, _)) => here,
                Err(error) => {
                    end_plan(kits, view, active).await;
                    return Err(error);
                }
            };
            for conflict in here {
                add_to(&mut found, conflict);
            }
        } else {
            add_to(&mut found, Conflict::unknown());
        }
        if found.refuses() {
            break;
        }
    }
    end_plan(kits, view, active).await;
    Ok(found.into_vec())
}

/// Ends the premise plan `active`, when one was begun.
pub(super) async fn end_plan(kits: &KitManager, view: Reader<'_>, active: Option<String>) {
    if let Some(token) = active {
        let _ = view.context(kits, "plan", Map::from_iter([("action".into(), json!("end")), ("token".into(), json!(token))])).await;
    }
}

pub(crate) async fn conflicts(
    kits: &KitManager,
    view: Reader<'_>,
    premises: &Premises,
    entries: &[Entry],
    own: Own<'_>,
    inputs: Option<&Value>,
    basis_model: Option<&Value>,
) -> Result<Vec<Conflict>, super::KitToolError> {
    if premises.steps.len() < 2 || premises.raw_values.is_some() {
        let (found, unheld) = checked_at(kits, view, premises, entries, own, inputs, basis_model).await?;
        if found.is_empty()
            && premises.raw_values.is_none()
            && unheld.contains(&0)
            && let Some(changes) = changes_of_step(kits, view, None, 1, &planned_step(&premises.steps[0])).await
        {
            let touched = unheld_changes(&Described(view.described(kits).await), &Value::Null, &changes);
            if !touched.is_empty() {
                return Err(unheld_fault(&premises.steps[0].ask, &touched));
            }
        }
        return Ok(found);
    }
    let mut found = Found::new(own);
    let mut previous = None;
    let mut active: Option<String> = None;
    // The run's step names (`as`), bound to the object each named step created in the plan.
    let mut bound = NamedInPlan::default();
    let mut previous_name: Option<String> = None;
    // The step before, when it held nothing ([`holds_nothing`]), and the plan's change set before it.
    let mut unheld_before: Option<(Ask, Value)> = None;
    for (index, step) in premises.steps.iter().enumerate() {
        let mut step = step.clone();
        let mut one = premises.clone();
        one.state = step.state.clone();
        one.places.retain(|place| place.step == index);
        for place in &mut one.places {
            place.step = 0;
        }
        let plan = if let Some(previous) = &previous {
            match after_step(kits, view, active.as_deref(), index, previous, &step.ask.command).await {
                Ok(plan) if plan["closed"] == true => break,
                Ok(plan) => Some(plan),
                Err(StepFailure::Conflict(conflict)) => {
                    add_to(&mut found, *conflict);
                    break;
                }
                Err(StepFailure::Failed(error)) => {
                    end_plan(kits, view, active).await;
                    return Err(error);
                }
            }
        } else {
            None
        };
        let token = plan.as_ref().and_then(|plan| plan["token"].as_str());
        if let Some(token) = token {
            active = Some(token.to_owned());
        }
        if let Some(plan) = &plan {
            bound.after(plan, previous_name.take());
        }
        if let Err(conflict) = bound.resolve(&mut step) {
            add_to(&mut found, *conflict);
            break;
        }
        one.steps = vec![step.clone()];
        let planned = token.map(|token| Reader::Plan { source: &view, token }).unwrap_or(view);
        let mut history = entries.to_vec();
        if let Some(plan) = &plan {
            one.steps[0].later_time = None;
            one.state.retain(|field| plan["beforeState"].get(field) == plan["state"].get(field));
            history.push(Entry::planned(plan["changes"].clone()));
        }
        // The step before held nothing: what it changed of existing objects, from the plan.
        if let (Some(before), Some(plan)) = (&unheld_before, &plan) {
            let touched = unheld_changes(&Described(view.described(kits).await), &before.1, &plan["changes"]);
            if !touched.is_empty() {
                end_plan(kits, view, active).await;
                return Err(unheld_fault(&before.0, &touched));
            }
        }
        let (here, unheld) = match checked_at(kits, planned, &one, &history, own, inputs, basis_model).await {
            Ok(checked) => checked,
            Err(error) => {
                end_plan(kits, view, active).await;
                return Err(error);
            }
        };
        for conflict in here {
            add_to(&mut found, conflict);
        }
        unheld_before = unheld.contains(&0).then(|| (step.ask.clone(), plan.as_ref().map_or(Value::Null, |plan| plan["changes"].clone())));
        previous = Some(planned_step(&step));
        previous_name.clone_from(&step.called);
        if found.refuses() {
            break;
        }
    }
    if found.is_empty()
        && let (Some((ask, before)), Some(last)) = (&unheld_before, &previous)
        && let Some(changes) = changes_of_step(kits, view, active.as_deref(), premises.steps.len(), last).await
    {
        let touched = unheld_changes(&Described(view.described(kits).await), before, &changes);
        if !touched.is_empty() {
            end_plan(kits, view, active).await;
            return Err(unheld_fault(ask, &touched));
        }
    }
    end_plan(kits, view, active).await;
    Ok(found.into_vec())
}

/// A step as a premise plan runs it: its command, parameters and call context.
fn planned_step(step: &Step) -> Value {
    let mut context = Map::new();
    if !step.ask.on.is_empty() {
        context.insert("on".into(), json!(step.ask.on));
    }
    if let Some(part) = &step.ask.part {
        context.insert("part".into(), part.clone());
    }
    if let Some(time) = step.ask.time {
        context.insert("time".into(), json!(time));
    }
    json!({"command":step.ask.command,"params":step.ask.params,"context":context})
}

/// A run's step names (`as`) in a premise plan: each bound, as the run binds it
/// (`context::Bound`), to the object its step answered (`{id}`, or the one id of `ids`), else to
/// the one top-level object its step created in the plan (what the plan's `changes` list as
/// created after it and not before). The answer comes first: an object the kit projects from its
/// stored content (a note's table) is in no KDM state's list of created objects.
#[derive(Default)]
struct NamedInPlan {
    names: HashMap<String, Option<Value>>,
    created: BTreeSet<String>,
}

impl NamedInPlan {
    /// Reads the plan after a step ran: its answer (`result`) and what it created, and binds the
    /// step's `name`.
    fn after(&mut self, plan: &Value, name: Option<String>) {
        let id = |value: &Value| (value.is_string() || value.is_u64() || value.is_i64()).then(|| value.clone());
        let answered = id(&plan["result"]["id"]).or_else(|| match plan["result"]["ids"].as_array().map(Vec::as_slice) {
            Some([one]) => id(one),
            _ => None,
        });
        let created = plan["changes"]["created"].as_array().map(Vec::as_slice).unwrap_or_default();
        let ids: BTreeSet<String> = created.iter().filter_map(|item| item["id"].as_str().map(str::to_owned)).collect();
        let new: Vec<String> = created
            .iter()
            .filter(|item| item["at"]["parent"].as_str().is_none_or(|parent| !ids.contains(parent)))
            .filter_map(|item| item["id"].as_str())
            .filter(|id| !self.created.contains(*id))
            .map(str::to_owned)
            .collect();
        if let Some(name) = name {
            let one = answered.or_else(|| match new.as_slice() {
                [one] => Some(json!(one)),
                _ => None,
            });
            self.names.insert(name, one);
        }
        self.created = ids;
    }

    /// Puts the bound ids into `step`'s parameters and selection; a name that stands for no
    /// object in the plan is a premise that cannot be established.
    fn resolve(&self, step: &mut Step) -> Result<(), Box<Conflict>> {
        if self.names.is_empty() {
            return Ok(());
        }
        let mut unbound = None;
        let mut replace = |value: &mut Value| {
            fn walk(value: &mut Value, names: &HashMap<String, Option<Value>>, unbound: &mut Option<String>) {
                match value {
                    Value::Array(items) => items.iter_mut().for_each(|item| walk(item, names, unbound)),
                    Value::Object(fields) => {
                        // A key that names a step's object (`"$field"`), as a value does.
                        let keys: Vec<String> =
                            fields.keys().filter(|key| super::context::reference(&Value::String((*key).clone())).is_some()).cloned().collect();
                        for key in keys {
                            match names.get(&key[1..]) {
                                Some(Some(id)) => {
                                    let id = id.as_str().map(str::to_owned).unwrap_or_else(|| id.to_string());
                                    if let Some(member) = fields.remove(&key) {
                                        fields.insert(id, member);
                                    }
                                }
                                Some(None) => {
                                    unbound.get_or_insert(key[1..].to_owned());
                                }
                                None => {}
                            }
                        }
                        fields.values_mut().for_each(|field| walk(field, names, unbound));
                    }
                    other => {
                        if let Some(name) = super::context::reference(other).map(str::to_owned)
                            && let Some(bound) = names.get(&name)
                        {
                            match bound {
                                Some(id) => *other = id.clone(),
                                None => {
                                    unbound.get_or_insert(name);
                                }
                            }
                        }
                    }
                }
            }
            walk(value, &self.names, &mut unbound);
        };
        replace(&mut step.ask.params);
        for id in &mut step.ask.on {
            replace(id);
        }
        match unbound {
            None => Ok(()),
            Some(name) => {
                let mut conflict = Conflict::unknown().because(Unavailable::Plan);
                let detail = format!(
                    "checking step {} `{}`: the step named `{name}` did not create one object in the premise plan, so `${name}` names none. To retry, split the plan into smaller guarded calls and use the ids returned by earlier calls",
                    step.ask.step, step.ask.command
                );
                conflict.place = Some(json!({"step":step.ask.step,"command":step.ask.command,"unknown":detail}));
                Err(Box::new(conflict))
            }
        }
    }
}

/// What the kit says each step depends on (`context.under`), asked once per step (a step whose
/// answer is already known keeps it).
async fn under_answers(kits: &KitManager, view: Reader<'_>, premises: &Premises) -> Vec<Option<Value>> {
    let mut answers = Vec::with_capacity(premises.steps.len());
    for step in &premises.steps {
        answers.push(match &step.under {
            Some(under) => Some(under.clone()),
            None => view.under(kits, &step.ask).await,
        });
    }
    // A premise on an agent name (`frame`, KitObjectModel OM10) holds the stored members it
    // stands for, which others' change sets name.
    if answers.iter().flatten().any(|answer| answer["premises"].as_array().is_some_and(|premises| !premises.is_empty())) {
        let names = super::names::AgentNames::of(view.described(kits).await.as_ref());
        if !names.is_empty() {
            for premise in answers.iter_mut().flatten().filter_map(|answer| answer.get_mut("premises")).filter_map(Value::as_array_mut).flatten() {
                if let Some(fields) = premise.get("fields").and_then(Value::as_array) {
                    let given: Vec<String> = fields.iter().filter_map(Value::as_str).map(str::to_owned).collect();
                    premise["fields"] = json!(names.fields_in_any(&given, true));
                }
            }
        }
    }
    answers
}

/// The objects a kit's `context.under` answer names by id, each with the member naming it:
/// `objects`, `premises`, `content`, `orders`.
fn kit_named(answer: &Value) -> Vec<(&'static str, String)> {
    let mut named = Vec::new();
    for id in answer["objects"].as_array().into_iter().flatten().filter_map(id_text) {
        named.push(("objects", id));
    }
    for key in ["premises", "content"] {
        for id in answer[key].as_array().into_iter().flatten().filter_map(|item| id_text(&item["id"])) {
            named.push((key, id));
        }
    }
    for order in answer["orders"].as_array().into_iter().flatten() {
        for id in order["objects"].as_array().into_iter().flatten().filter_map(id_text) {
            named.push(("orders", id));
        }
    }
    named
}

/// A kit's premise names an object by a form the guard never sees: the bare id `3` of an object
/// whose type gives its tool ids the prefix `layer:`, so others' changes name it `layer:3`. The
/// premise would hold nothing, so the guarded write is refused as an internal error, a fault of the
/// kit (`failed`), never as a `conflict` and never run as if the premise held nothing.
/// `typed` holds every tool id the bare one could be: a name (`Standard`) can be that of objects of
/// several types, and then which one the kit meant is not known.
fn kit_premise_fault(step: usize, command: &str, member: &str, id: &str, typed: &[String]) -> super::KitToolError {
    let typed = typed.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(" or ");
    super::KitToolError::new(
        super::ErrorCode::Failed,
        format!(
            "Internal error, a fault of the kit, not of the call: step {step} (`{command}`) states its premise in `context.under` `{member}` as `{id}`, while the guard reads that object in others' changes as {typed} (the tool id the kit's schema gives its type). The premise would hold nothing, so another writer's change there would be overwritten without a conflict; nothing was run. The kit names objects in its premise answers by the ids its inspect lists ({typed})."
        ),
    )
}

/// The ids every object others' change sets name, public and private (`$objects`, `$unnamed`,
/// `$premises`): what a premise may name without a read.
fn changed_ids(entries: &[Entry]) -> BTreeSet<String> {
    let mut known = BTreeSet::new();
    for changes in entries.iter().filter_map(|entry| entry.changes.as_ref()) {
        for sets in [changes, &changes["$objects"], &changes["$unnamed"]] {
            for list in LISTS {
                known.extend(sets[list].as_array().into_iter().flatten().filter_map(|item| id_text(&item["id"])));
            }
        }
        known.extend(changes["$premises"].as_array().into_iter().flatten().filter_map(|item| id_text(&item["id"])));
    }
    known
}

/// Every object the kit's answers name must be named as the guard matches it with others'
/// changes. A premise that names an object the document has (by tool id or by object id), or one
/// others' changes name, or nothing at all (an absence, an object deleted since `basis`) stands.
/// One that names nothing while the same text with a type's tool-id prefix (`layer:` + `3`), or
/// with a prefix no type has replaced by one (`layer:3` where the type's tool ids are `shape:3`),
/// names an object the document has or others changed is the silent loss of protection: refused
/// ([`kit_premise_fault`]). At most [`MENTIONED_READS`] ids that name nothing are looked into.
async fn check_kit_premises(
    kits: &KitManager,
    view: Reader<'_>,
    premises: &Premises,
    answers: &[Option<Value>],
    entries: &[Entry],
) -> Result<(), super::KitToolError> {
    let known = changed_ids(entries);
    let mut asked: Vec<(usize, &'static str, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (number, answer) in answers.iter().enumerate() {
        let Some(answer) = answer.as_ref().filter(|answer| answer["$unavailable"] != true) else { continue };
        for (member, id) in kit_named(answer) {
            if !known.contains(id.as_str()) && seen.insert(id.clone()) {
                asked.push((number, member, id));
            }
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let described = Described(view.described(kits).await);
    let prefixes: BTreeSet<String> = described
        .0
        .as_ref()
        .and_then(|model| model["types"].as_object())
        .into_iter()
        .flatten()
        .flat_map(|(_, def)| super::context::described_prefixes(&def["toolId"]))
        .collect();
    if prefixes.is_empty() {
        return Ok(());
    }
    let load = |id: &str| json!([{ "target": id, "fields": [] }]);
    let loads = |id: String| async move { view.load(kits, load(&id)).await.and_then(|answer| answer["loaded"][0]["id"].as_str().map(str::to_owned)) };
    let ids: Vec<&str> = asked.iter().map(|(_, _, id)| id.as_str()).collect();
    let Ok(read) = (Loads { kits, view }).each(&ids, Some(&json!([]))).await else { return Ok(()) };
    let unnamed = asked.iter().zip(read).filter(|(_, loaded)| loaded.is_none()).map(|(asked, _)| asked);
    for (number, member, id) in unnamed.filter(|(_, _, id)| !prefixes.iter().any(|prefix| id.starts_with(prefix.as_str()))).take(MENTIONED_READS) {
        // A bare id (`3`), or one under a prefix no type of the schema has (`layer:3` where the
        // type's tool ids are `shape:3`): the guard never reads either in others' changes.
        let bare = id.split_once(':').filter(|(head, rest)| !head.is_empty() && !rest.is_empty()).map_or(id.as_str(), |(_, rest)| rest);
        let mut found = Vec::new();
        for prefix in &prefixes {
            let typed = format!("{prefix}{bare}");
            found.extend(if known.contains(&typed) { Some(typed) } else { loads(typed).await });
        }
        if !found.is_empty() {
            let step = &premises.steps[*number].ask;
            return Err(kit_premise_fault(step.step, &step.command, member, id, &found));
        }
    }
    Ok(())
}

/// Whether a step holds nothing: it names no object (no `on`, no target, no part, no time, no
/// place, no editor state it reads, no parameter value naming an object of the document) and the
/// kit's answer states no premise (no objects, premises, windows, orders, content or inputs).
/// Such a step's changes of existing objects would be guarded by nothing ([`unheld_changes`]).
/// The agents' undo and redo are checked by their own refusal (the step they take back must be
/// the agent's).
async fn holds_nothing(kits: &KitManager, view: Reader<'_>, premises: &Premises, number: usize, answer: Option<&Value>) -> bool {
    let step = &premises.steps[number];
    if matches!(step.ask.command.as_str(), "edit.undo" | "edit.redo") || step.ask.command.is_empty() {
        return false;
    }
    let names = !step.ids.is_empty()
        || !step.ask.on.is_empty()
        || step.ask.part.is_some()
        || step.ask.time.is_some()
        || !step.state.is_empty()
        || !step.names.is_empty()
        || step.later_time.is_some()
        || premises.places.iter().any(|place| place.step == number);
    if names {
        return false;
    }
    if let Some(answer) = answer {
        let listed = |key: &str| answer[key].as_array().is_some_and(|items| !items.is_empty());
        if ["objects", "within", "orders", "premises", "content", "inputs"].iter().any(|key| listed(key))
            || answer["covers"].is_object()
            || answer["$unavailable"] == true
        {
            return false;
        }
    }
    for text in step.mentioned.iter().take(MENTIONED_READS) {
        if view.load(kits, json!([{ "target": text, "fields": [] }])).await.is_some() {
            return false;
        }
    }
    true
}

/// Whether `value`, as a change set shows it, or a value inside it says less than the document holds: an
/// excerpt of a long text, a blob's size, or only the type of an object no tool id names. Equal ones
/// may stand for different values.
fn abridged(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(abridged),
        Value::Object(members) => {
            let only = |key: &str| members.len() == 1 && members.contains_key(key);
            only("size") || only("unnamed") || (members.contains_key("excerpt") && members.contains_key("length")) || members.values().any(abridged)
        }
        _ => false,
    }
}

/// The edits of an existing object's content in a plan's change set, by field; `None` where they do not
/// say the whole content, so equal ones do not establish that it stayed the same. An object put in a list
/// or an owning map is no edit of its holder, and issuing an identity touches no content; an object that
/// was there before and is told as an edit from its place (it has no tool id of its own) is one.
fn content_edits<'a>(described: &Described, item: &'a Value) -> Option<BTreeMap<&'a str, Vec<&'a Value>>> {
    let ty = item["type"].as_str().unwrap_or_default();
    let mut told: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for edit in item["edits"].as_array().into_iter().flatten() {
        told.entry(edit["field"].as_str()?).or_default().push(edit);
    }
    let mut content = BTreeMap::new();
    for field in item["fields"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if described.writers_own_entry(ty, field) || described.issued_identity(ty, field, item) {
            continue;
        }
        let mut edits = told.remove(field).unwrap_or_default();
        if described.holds_objects(ty, field) {
            edits.retain(|edit| !edit["before"].is_null());
            if !edits.is_empty() {
                content.insert(field, edits);
            }
            continue;
        }
        let [edit] = edits.as_slice() else { return None };
        if edit.get("before").is_none() || !described.told_whole(ty, field, edit) {
            return None;
        }
        content.insert(field, edits);
    }
    Some(content)
}

/// The existing objects whose content or place a step changed: `before` and `after` are the plan's change
/// sets before and after it, each of everything since the start of the run, by object. Both are
/// compared, since putting a value or an object back takes its change out of the second.
fn unheld_changes(described: &Described, before: &Value, after: &Value) -> Vec<String> {
    let created: BTreeSet<&str> = after["created"].as_array().into_iter().flatten().filter_map(|item| item["id"].as_str()).collect();
    let mut touched = BTreeSet::new();
    let mut changed = BTreeMap::new();
    for (side, plan) in [before, after].into_iter().enumerate() {
        for item in plan["changed"].as_array().into_iter().flatten() {
            let Some(id) = item["id"].as_str().filter(|id| !created.contains(id)) else { continue };
            let ty = item["type"].as_str().unwrap_or_default();
            let slot = &mut changed.entry((id, ty)).or_insert([&Value::Null; 2])[side];
            if !slot.is_null() {
                touched.insert(id.to_owned());
            }
            *slot = item;
        }
    }
    for ((id, _), [old, new]) in changed {
        if old == new {
            continue;
        }
        let same = content_edits(described, old).is_some_and(|edits| content_edits(described, new) == Some(edits));
        if !same {
            touched.insert(id.to_owned());
        }
    }
    for list in ["moved", "deleted"] {
        for item in after[list].as_array().into_iter().flatten() {
            let Some(id) = item["id"].as_str().filter(|id| !created.contains(id)) else { continue };
            if before[list].as_array().is_some_and(|earlier| earlier.contains(item)) {
                continue;
            }
            touched.insert(id.to_owned());
        }
    }
    let told = |plan: &Value, list: &str, id: &str| plan[list].as_array().is_some_and(|items| items.iter().any(|item| item["id"] == id));
    for id in before["moved"].as_array().into_iter().flatten().filter_map(|item| item["id"].as_str()) {
        if !["moved", "deleted"].into_iter().any(|list| told(after, list, id)) {
            touched.insert(id.to_owned());
        }
    }
    touched.into_iter().collect()
}

/// A step that holds nothing changed existing objects: refused as a fault of the kit.
fn unheld_fault(step: &Ask, touched: &[String]) -> super::KitToolError {
    let named: Vec<String> = touched.iter().take(5).map(|id| format!("`{id}`")).collect();
    super::KitToolError::new(
        super::ErrorCode::Failed,
        format!(
            "Internal error, a fault of the kit, not of the call: the kit states no premise for step {} (`{}`), which changes objects that exist ({}) and names none of them. The guarded write would hold nothing, so another writer's change there would be overwritten without a conflict; nothing was run. The kit's `context.under` names what the step reads (`premises`: `{{ id, fields: [<the fields it reads>] }}`, or `{{ id, fields: [] }}` for an object it writes from what it holds now).",
            step.step,
            step.command,
            named.join(", ")
        ),
    )
}

/// The kit's answers for every step of `premises`, checked ([`check_kit_premises`]), then the
/// conflicts, and the steps (by their index in `premises.steps`) that hold nothing
/// ([`holds_nothing`]).
async fn checked_at(
    kits: &KitManager,
    view: Reader<'_>,
    premises: &Premises,
    entries: &[Entry],
    own: Own<'_>,
    inputs: Option<&Value>,
    basis_model: Option<&Value>,
) -> Result<(Vec<Conflict>, Vec<usize>), super::KitToolError> {
    let answers = under_answers(kits, view, premises).await;
    check_kit_premises(kits, view, premises, &answers, entries).await?;
    let mut unheld = Vec::new();
    for (number, answer) in answers.iter().enumerate() {
        if holds_nothing(kits, view, premises, number, answer.as_ref()).await {
            unheld.push(number);
        }
    }
    let found = conflicts_at(kits, view, premises, entries, own, inputs, basis_model, answers).await;
    Ok((found, unheld))
}

/// The plan of one more step `step` after the plan `active` (or from the document): its change
/// set, beside the one before it; `None` when the kit cannot plan it (then nothing is told).
async fn changes_of_step(kits: &KitManager, view: Reader<'_>, active: Option<&str>, index: usize, step: &Value) -> Option<Value> {
    let mut params = Map::from_iter([
        ("action".into(), json!(if active.is_some() { "advance" } else { "begin" })),
        ("token".into(), json!(active)),
        ("step".into(), json!(index)),
    ]);
    params.insert("steps".into(), json!([step]));
    let plan = view.context(kits, "plan", params).await.ok().flatten()?;
    let token = plan["token"].as_str().map(str::to_owned);
    if active.is_none() {
        end_plan(kits, view, token).await;
    }
    plan.get("changes").cloned()
}

#[allow(clippy::too_many_arguments)]
async fn conflicts_at(
    kits: &KitManager,
    view: Reader<'_>,
    premises: &Premises,
    entries: &[Entry],
    own: Own<'_>,
    inputs: Option<&Value>,
    basis_model: Option<&Value>,
    mut answers: Vec<Option<Value>>,
) -> Vec<Conflict> {
    let mut found = Found::new(own);
    for input in answers.iter().flatten().flat_map(|answer| answer["inputs"].as_array().into_iter().flatten()) {
        let Some(name) = input.as_str() else {
            add_to(&mut found, Conflict::unknown().because(Unavailable::Input));
            continue;
        };
        let mut reason = inputs.and_then(|inputs| inputs.get(name)).and_then(Value::as_str).is_none().then_some("unknown");
        for change in entries.iter().filter_map(|entry| entry.changes.as_ref().and_then(|changes| changes.get("externalInputs"))) {
            let before = change["before"].get(name).and_then(Value::as_str);
            let after = change["after"].get(name).and_then(Value::as_str);
            if before.is_none() || after.is_none() {
                reason = Some("unknown");
            } else if before != after && reason != Some("unknown") {
                reason = Some("changed");
            }
        }
        if let Some(reason) = reason {
            found.put(format!("$input.{name}"), Conflict::of(None, reason, Some(json!({"input":name}))).because(Unavailable::Input));
        }
    }
    // Public rereads count unnamed objects; the private journal retains their positional edits.
    let entries: Vec<Entry> = entries
        .iter()
        .cloned()
        .map(|mut entry| {
            if let Some(changes) = &mut entry.changes
                && let Some(raw) = changes.get("$objects").cloned()
            {
                for list in LISTS {
                    if let Some(items) = raw[list].as_array()
                        && let Some(all) = changes[list].as_array_mut()
                    {
                        // Kit-declared premises can add targets after this expansion.
                        all.extend(items.iter().cloned());
                    }
                }
            }
            if let Some(changes) = &mut entry.changes
                && let Some(hidden) = changes.as_object_mut().and_then(|changes| changes.remove("$unnamed"))
            {
                for list in LISTS {
                    if let Some(items) = hidden[list].as_array()
                        && let Some(all) = changes[list].as_array_mut()
                    {
                        all.extend(items.iter().cloned());
                    }
                }
            }
            if let Some(changes) = &mut entry.changes
                && let Some(private) =
                    changes.as_object_mut().and_then(|changes| changes.remove("$premises")).and_then(|private| private.as_array().cloned())
                && let Some(changed) = changes["changed"].as_array_mut()
            {
                for item in private {
                    if let Some(existing) = changed.iter_mut().find(|existing| existing["id"] == item["id"]) {
                        // Guard readers expect one record per object, including coverage's
                        // historical before values. Restore private edits on that same record.
                        for key in ["fields", "edits"] {
                            let mut values = existing[key].as_array().cloned().unwrap_or_default();
                            for value in item[key].as_array().into_iter().flatten() {
                                if key != "fields" || !values.contains(value) {
                                    values.push(value.clone());
                                }
                            }
                            existing[key] = json!(values);
                        }
                    } else {
                        changed.push(item);
                    }
                }
            }
            entry
        })
        .collect();
    let entries = entries.as_slice();
    let others: Vec<&Entry> = entries.iter().filter(|entry| !own.wrote(entry)).collect();
    if others.is_empty() {
        return found.into_vec();
    }
    if answers.iter().flatten().any(|answer| answer["$unavailable"] == true) {
        let mut conflict = Conflict::unknown().because(Unavailable::Place);
        conflict.place = Some(json!({"unknown":"the editor's kit cannot determine this call's premises"}));
        if !found.proven_only {
            return vec![conflict];
        }
        // What the call itself names is checked all the same.
        add_to(&mut found, conflict);
        for answer in answers.iter_mut().flatten().filter(|answer| answer["$unavailable"] == true) {
            *answer = json!({ "objects": [] });
        }
    }
    if others.iter().any(|entry| entry.changes.is_none()) {
        return vec![Conflict::unknown()];
    }
    let mut expanded = premises.clone();
    if !batch_windows(kits, view, &mut expanded, entries).await {
        let conflict = Conflict::unknown().because(Unavailable::Place);
        if !found.proven_only {
            return vec![conflict];
        }
        add_to(&mut found, conflict);
        expanded = premises.clone();
    }
    let premises = &expanded;
    let described = Described(view.described(kits).await);
    let by_others = |entry: &Entry| !own.wrote(entry);
    for range in &premises.text_ranges {
        if let Some(reason) = text_range_reason(range, entries, own) {
            add_to(&mut found, Conflict::of(Some(range.owner.clone()), reason, None));
        }
    }
    for state in &premises.state {
        for entry in &others {
            if let Some(change) = entry.changes.as_ref().and_then(|changes| changes.get("editorState")) {
                let before = change["before"].get(state);
                let after = change["after"].get(state);
                if before != after {
                    found.put(format!("$state.{state}"), Conflict::of(None, "changed", Some(json!({"state": state}))));
                } else if before.is_none() && change["before"] != change["after"] {
                    found.put(format!("$state.{state}"), premises.state_conflict(state));
                }
            }
        }
    }
    // Where each list others changed holds its items now, read once.
    let mut touched: BTreeSet<Place> = BTreeSet::new();
    for entry in &others {
        touched.extend(entry.changes.as_ref().map(list_edits).unwrap_or_default().into_keys());
    }
    let mut now: HashMap<Place, Vec<String>> = HashMap::new();
    let (lists_read, lists_unread) = lists_now(kits, view, touched.iter()).await;
    now.extend(lists_read);
    let position = |id: &str| now.iter().find_map(|(place, items)| items.iter().position(|item| item == id).map(|index| (place.clone(), index)));
    let at = |place: &Place, index: usize| json!({ "parent": place.0, "field": place.1, "index": index });
    // Every object others' change sets name, and the changes naming it, with their list.
    let mut named: BTreeMap<&str, Vec<(&str, &Value)>> = BTreeMap::new();
    for entry in &others {
        for list in LISTS {
            for item in entry.changes.as_ref().and_then(|changes| changes[list].as_array()).into_iter().flatten() {
                if let Some(id) = item["id"].as_str() {
                    named.entry(id).or_default().push((list, item));
                }
            }
        }
    }
    let renumbered: BTreeSet<String> = others.iter().filter_map(|entry| entry.changes.as_ref()).flat_map(renumbered_in).collect();
    // The objects others changed in a change set whose derived values were not read: a premise
    // on one of their derived values (`~topology`) is touched by any change.
    let untold: BTreeSet<&str> = others
        .iter()
        .filter_map(|entry| entry.changes.as_ref())
        .filter(|changes| !super::derived::told(changes))
        .flat_map(|changes| changes["changed"].as_array().into_iter().flatten().filter_map(|item| item["id"].as_str()))
        .collect();
    // Whether a change names a field the schema marks as a position (`start`) that `need` depends
    // on: a move.
    let positional_for = |change: &Value, need: &Need| {
        let ty = change["type"].as_str().unwrap_or_default();
        change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|field| described.position(ty, field) && need.position(field))
    };
    let positional = |change: &Value| positional_for(change, &Need::all());
    // Where an object is now by the position fields changed since `basis` (the agent's own
    // changes included), each by its field: a leaf's change (`location.0`) names the whole field,
    // whose value [`with_positions_now`] reads after. A field named like a list's place
    // (`parent`) is in `now.fields`.
    let placed_now = |id: &str, mut now: Value| {
        for entry in entries {
            let Some(change) = entry.changes.as_ref().and_then(|changes| listed(changes, "changed", id)) else { continue };
            let ty = change["type"].as_str().unwrap_or_default();
            for field in change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|field| described.position(ty, field)) {
                let root = root_field(field);
                let whole = change["edits"].as_array().into_iter().flatten().find(|edit| edit["field"] == root).map(|edit| edit["after"].clone());
                let slot = if LIST_PLACE.contains(&root) { &mut now["fields"][root] } else { &mut now[root] };
                *slot = whole.unwrap_or(Value::Null);
            }
        }
        now
    };
    // Others moved it, as far as `need` depends on where it is: within or out of its list (when
    // `list` matters), or a position field it needs.
    let moved_for = |id: &str, need: &Need, list: bool| {
        named.get(id).into_iter().flatten().any(|(kind, change)| (*kind == "moved" && list) || (*kind == "changed" && positional_for(change, need)))
    };
    let moved_by_others = |id: &str| moved_for(id, &Need::all(), true);
    // What the kit says each step depends on: asked for every step of a run.
    for step in premises.steps.iter().skip(answers.len()) {
        answers.push(match &step.under {
            Some(under) => Some(under.clone()),
            None => view.under(kits, &step.ask).await,
        });
    }
    // Declared places also hold absence when the command names its target by id.
    let mut windowed = premises.clone();
    for (step, answer) in answers.iter().enumerate() {
        if answer.as_ref().is_none_or(|answer| answer["within"].as_array().is_none_or(Vec::is_empty) && !answer["covers"].is_object()) {
            continue;
        }
        if let Some(place) = windowed.places.iter_mut().find(|place| place.step == step) {
            place.placed = true;
        } else {
            windowed.places.push(PlaceStep {
                step,
                named: json!({"within":answer.as_ref().unwrap()["within"],"covers":answer.as_ref().unwrap()["covers"]}),
                indexes: Vec::new(),
                numbers: Vec::new(),
                types: None,
                placed: true,
                spelling: None,
                reversed: false,
            });
        }
    }
    let premises = &windowed;
    for order in answers.iter().flatten().flat_map(|under| under["orders"].as_array().into_iter().flatten()) {
        for conflict in relative_order(kits, view, order, entries, own).await {
            add_to(&mut found, conflict);
        }
    }
    // A separate content premise never erases another step's whole-field hold.
    for content in answers.iter().flatten().flat_map(|under| under["content"].as_array().into_iter().flatten()) {
        let (Some(id), Some(field)) = (content.get("id").and_then(id_text), content["field"].as_str().filter(|field| !field.is_empty())) else {
            add_to(&mut found, Conflict::unknown().because(Unavailable::ContentBasis));
            continue;
        };
        let relevant = |item: &Value| {
            item["id"].as_str() == Some(&id)
                && item["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|changed| overlaps(changed, field))
        };
        if !others.iter().any(|entry| {
            entry.changes.as_ref().is_some_and(|changes| {
                changes["changed"].as_array().into_iter().flatten().any(relevant)
                    || ["created", "deleted"].iter().any(|list| listed(changes, list, &id).is_some())
            })
        }) {
            continue;
        }
        let current = view.object(kits, &id).await;
        let mut before = current.as_ref().and_then(|object| object["fields"].as_object()).cloned().unwrap_or_default();
        let mut known = current.is_some();
        for entry in entries.iter().rev() {
            let Some(changes) = &entry.changes else {
                known = false;
                continue;
            };
            if ["created", "deleted"].iter().any(|list| listed(changes, list, &id).is_some()) {
                known = false;
            }
            if let Some(item) = listed(changes, "changed", &id).filter(|item| relevant(item)) {
                let edits: Vec<&Value> = item["edits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|edit| edit["field"].as_str().is_some_and(|path| overlaps(path, field)))
                    .collect();
                if edits.is_empty() {
                    known = false;
                }
                for edit in edits {
                    if let Some(path) = edit["field"].as_str()
                        && let Some(value) = changes["$text"][&id].get(path).or_else(|| edit.get("before"))
                    {
                        set_path(&mut before, path, value.clone());
                    } else {
                        known = false;
                    }
                }
            }
        }
        let mut value = json!(before);
        for segment in field.split('.') {
            value = value.get(segment).cloned().unwrap_or(Value::Null);
        }
        // Eager derived edits may omit large values from the journal's public diff.
        // Their complete private checkpoints share the on-demand facts' retention bound.
        if field.starts_with(super::derived::MARK)
            && let Some(complete) = basis_model.and_then(|basis| basis["derived"].get(&id)).and_then(|object| object.get(field))
        {
            value = complete.clone();
            known = true;
        }
        // Public excerpts cannot establish a content basis after private history was bounded out.
        if value.get("excerpt").is_some() && value.get("length").is_some() {
            known = false;
        }
        let changed = if known {
            let mut params = content.as_object().cloned().unwrap_or_default();
            params.insert("before".into(), value);
            if let Ok(token) = super::history::TOKEN.try_with(Clone::clone) {
                params.insert("history".into(), json!(token));
            }
            view.context(kits, "content", params).await.ok().flatten().and_then(|answer| answer["changed"].as_bool())
        } else {
            None
        };
        if changed != Some(false) {
            add_to(
                &mut found,
                Conflict::of(Some(id), if changed == Some(true) { "changed" } else { "unknown" }, Some(content.clone())).because(if known {
                    Unavailable::Content
                } else {
                    Unavailable::ContentBasis
                }),
            );
        }
    }
    // A whole number the command reads as a place when it names no object: an id when others'
    // changes name it (and did not create it) or the document has it now, else a place.
    // With the types the parameter names (`x-khp-types`), a number naming an object of
    // another type (a comp item `1` for a layer parameter) names none, and is a place.
    let mut is_object: BTreeMap<String, bool> = BTreeMap::new();
    for place in &premises.places {
        for (_, text) in &place.numbers {
            if is_object.contains_key(text) {
                continue;
            }
            let of_type = |ty: Option<&str>| place.types.as_ref().is_none_or(|types| ty.is_some_and(|ty| types.iter().any(|wanted| wanted == ty)));
            let known = match named.get(text.as_str()) {
                Some(changes) => {
                    !changes.iter().any(|(list, _)| *list == "created") && of_type(changes.iter().find_map(|(_, change)| change["type"].as_str()))
                }
                None => view.load(kits, json!([{ "target": text, "fields": [] }])).await.is_some_and(|answer| {
                    answer["loaded"][0]["id"].as_str().is_some_and(|id| !id.is_empty()) && of_type(answer["loaded"][0]["type"].as_str())
                }),
            };
            is_object.insert(text.clone(), known);
        }
    }
    // What the write needs of each object: what its steps and operations name, narrowed or widened
    // by what the kit says each step needs (its `premises`); the objects a place names now are
    // named as if by id.
    let mut targets: BTreeMap<String, Need> = premises.targets.clone();
    if let Some((ops, _)) = &premises.raw_values {
        for (id, need) in &mut targets {
            let writes: Vec<_> = ops.iter().filter(|op| id_text(&op["target"]).as_ref() == Some(id)).collect();
            if writes.is_empty() || !writes.iter().all(|op| matches!(op["op"].as_str(), Some("set" | "text.set" | "map.set" | "map.delete"))) {
                continue;
            }
            if let Some(object) = view.object(kits, id).await
                && described.0.as_ref().is_some_and(|model| model["types"][object["type"].as_str().unwrap_or_default()]["batchIndependent"] == true)
            {
                need.positions = need.fields.clone();
            }
        }
    }
    // The objects each place step names now, with the step: their conflicts carry the place.
    let mut placed: BTreeMap<String, usize> = BTreeMap::new();
    for (number, step) in premises.steps.iter().enumerate() {
        let mut ids = step.ids.clone();
        let place = premises.places.iter().position(|place| place.step == number);
        if let Some(place) = place.map(|place| &premises.places[place]) {
            for (_, text) in &place.numbers {
                if is_object.get(text) == Some(&false) {
                    ids.remove(text);
                }
            }
        }
        let answer = answers[number].as_ref();
        let place = place.filter(|place| {
            premises.places[*place].placed || premises.places[*place].numbers.iter().any(|(_, text)| is_object.get(text) == Some(&false))
        });
        let reversed = place.is_some_and(|place| premises.places[place].reversed);
        for id in answer.map(|answer| &answer["objects"]).and_then(Value::as_array).into_iter().flatten().filter_map(id_text) {
            if let Some(place) = place {
                placed.entry(id.clone()).or_insert(place);
            }
            ids.entry(id).or_insert_with(|| if reversed { Need::of_command(true) } else { Need::all() });
        }
        let mut declared = BTreeMap::new();
        for premise in answer.map(|answer| &answer["premises"]).and_then(Value::as_array).into_iter().flatten() {
            if let Some(id) = premise.get("id").and_then(id_text) {
                add_need(&mut declared, id, Need::of_premise(premise));
            }
        }
        hold_mentions(&described, &step.ask.command, &mut declared);
        ids.extend(declared);
        for (id, need) in ids {
            add_need(&mut targets, id, need);
        }
    }
    // The strings the parameters mention that name an object of the document at `basis`: one
    // others' changes name (unless others created it since), or one the document has now, by the
    // id a load answers for it (its tool id when it has one).
    // The mentioned strings that name an object: a step whose parameters name one acts on it,
    // not on its part.
    let mut resolved: BTreeSet<String> = BTreeSet::new();
    let mut mentioned = premises.mentioned.clone();
    if let Some((ops, command_mentions)) = &premises.raw_values {
        mentioned = command_mentions.clone();
        for op in ops {
            let object = match op["target"].as_str() {
                Some(id) => view.object(kits, id).await,
                None => None,
            };
            let ty = op["type"].as_str().or_else(|| object.as_ref().and_then(|object| object["type"].as_str()));
            let Some(ty) = ty else { continue };
            let values: Vec<(&str, &Value)> = if op["op"] == "create" {
                op["fields"].as_object().into_iter().flatten().map(|(field, value)| (field.as_str(), value)).collect()
            } else {
                op["field"].as_str().zip(op.get("value")).into_iter().collect()
            };
            for (field, value) in values {
                let Some(def) = described.field(ty, root_field(field)) else { continue };
                if matches!(def["kind"].as_str(), Some("ref" | "list" | "tree")) || def["kind"] == "map" && def["owns"] == true {
                    mentioned_in(value, false, &mut mentioned);
                }
            }
        }
    }
    // An object named by its own object id (`toolId.field` `$id`) may be given by that id
    // (`<id>`) where others' changes name it by its typed id (`record:<id>`): the target and the
    // mentioned id are that typed id, so another writer's deletion or change of it is found.
    let own_prefixes: Vec<String> = described
        .0
        .as_ref()
        .and_then(|described| described["types"].as_object())
        .into_iter()
        .flatten()
        .filter(|(_, def)| def["toolId"]["field"] == kition_kdm::OWN_ID)
        .flat_map(|(_, def)| super::context::described_prefixes(&def["toolId"]))
        .collect();
    let typed_own = |id: &str| -> Option<String> {
        if named.contains_key(id) || own_prefixes.iter().any(|prefix| id.starts_with(prefix.as_str())) {
            return None;
        }
        own_prefixes.iter().map(|prefix| format!("{prefix}{id}")).find(|typed| named.contains_key(typed.as_str()))
    };
    if !own_prefixes.is_empty() {
        for (id, need) in std::mem::take(&mut targets) {
            let id = typed_own(&id).unwrap_or(id);
            add_need(&mut targets, id, need);
        }
        mentioned = mentioned.into_iter().map(|text| typed_own(&text).unwrap_or(text)).collect();
    }
    let of_type =
        |text: &str, ty: Option<&str>| premises.typed.get(text).is_none_or(|types| ty.is_some_and(|ty| types.iter().any(|wanted| wanted == ty)));
    let loads = Loads { kits, view };
    let mut asked: Vec<&str> = Vec::new();
    for text in &mentioned {
        if targets.contains_key(text) {
            resolved.insert(text.clone());
            continue;
        }
        if let Some(changes) = named.get(text.as_str()) {
            if !changes.iter().any(|(list, _)| *list == "created") && of_type(text, changes.iter().find_map(|(_, change)| change["type"].as_str())) {
                targets.entry(text.clone()).or_insert_with(Need::all);
                resolved.insert(text.clone());
            }
            continue;
        }
        if renumbered.contains(text) {
            targets.entry(text.clone()).or_insert_with(Need::all);
            resolved.insert(text.clone());
            continue;
        }
        asked.push(text);
    }
    match loads.each(&asked, Some(&json!([]))).await {
        Ok(read) => {
            for (text, loaded) in asked.iter().zip(read) {
                let Some(loaded) = loaded.filter(|loaded| of_type(text, loaded["type"].as_str())) else { continue };
                if let Some(id) = loaded["id"].as_str().filter(|id| !id.is_empty()) {
                    targets.entry(id.to_owned()).or_insert_with(Need::all);
                    resolved.insert((*text).to_owned());
                }
            }
        }
        Err(unread) => {
            add_to(&mut found, unread.conflict(None, None));
        }
    }
    // The steps that name what they act on by a place: the objects under it now are those that
    // were there at `basis`, told exactly for a place in time.
    let others_changed = others.iter().filter_map(|entry| entry.changes.as_ref()).any(|changes| !is_nothing(changes));
    for (number, step) in premises.steps.iter().enumerate().filter(|(_, step)| step.later_time.is_some()) {
        let names_nothing = answers[number]
            .as_ref()
            .is_some_and(|answer| answer["objects"].as_array().is_some_and(Vec::is_empty) && answer["within"].as_array().is_none_or(Vec::is_empty));
        if others_changed && !names_nothing {
            let mut place = step.later_time.clone().unwrap_or_default();
            place["unknown"] = json!(
                "the step reads the time an earlier step of the run sets, which is not known before the run: give the step `at.time`, or name its objects by id"
            );
            add_to(&mut found, Conflict { id: None, reason: "relocated", now: None, place: Some(place), ty: None, cause: None });
        }
    }
    if !premises.places.is_empty() {
        let edits: Vec<HashMap<Place, ListEdit>> = entries.iter().map(|entry| entry.changes.as_ref().map(list_edits).unwrap_or_default()).collect();
        // The index at `basis` of the item at `index` of `place` after the first `upto` entries;
        // `None` for one an entry put there.
        let to_basis = |place: &Place, index: usize, upto: usize| {
            let mut index = index;
            for edit in edits[..upto].iter().rev() {
                if let Some(edit) = edit.get(place) {
                    index = edit.backward(index)?;
                }
            }
            Some(index)
        };
        let by_positions = described.has_positions();
        let structural = others.iter().filter_map(|entry| entry.changes.as_ref()).any(|changes| {
            ["created", "deleted", "moved"].iter().any(|list| changes[*list].as_array().is_some_and(|items| !items.is_empty()))
                || changes["changed"].as_array().into_iter().flatten().any(positional)
        });
        let mut lists: HashMap<Place, Vec<String>> = HashMap::new();
        for step in &premises.places {
            // A number that names an object is an id, and no place.
            let indexes: Vec<usize> = step
                .indexes
                .iter()
                .copied()
                .chain(step.numbers.iter().filter(|(_, text)| is_object.get(text) == Some(&false)).map(|(index, _)| *index))
                .collect();
            if !step.placed && indexes.is_empty() {
                continue;
            }
            let Some(under) = answers[step.step].as_ref() else {
                // The kit cannot say what the place names: any move by others may have changed it.
                if structural {
                    let mut place = step.named.clone();
                    place["unknown"] = json!("the kit cannot say what this place names: inspect again and name the objects by id");
                    add_to(&mut found, Conflict { id: None, reason: "relocated", now: None, place: Some(place), ty: None, cause: None });
                }
                continue;
            };
            let objects: Vec<String> = under["objects"].as_array().into_iter().flatten().filter_map(id_text).collect();
            let mut place_of = step.named.clone();
            place_of["under"] = under["objects"].clone();
            // A place the kit tells by being asked: which objects others moved were
            // under it at `basis`, from their values then.
            if let Some(covers) = under.get("covers").filter(|covers| covers.is_object()) {
                let fields: Vec<String> = covers["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
                match covered_by(kits, view, &described, &premises.steps[step.step].ask, &objects, &fields, entries, own).await {
                    Ok(found_here) => {
                        for (id, reason) in found_here {
                            let now = Some(placed_now(&id, json!({}))).filter(|now| now.as_object().is_some_and(|now| !now.is_empty()));
                            let mut place = place_of.clone();
                            if reason == "deleted"
                                && !others.iter().any(|entry| entry.changes.as_ref().and_then(|changes| listed(changes, "deleted", &id)).is_some())
                            {
                                place["content"] = json!("deleted");
                            }
                            add_to(&mut found, Conflict { id: Some(id), reason, now, place: Some(place), ty: None, cause: None });
                        }
                    }
                    Err(why) => {
                        let mut place = place_of.clone();
                        place["unknown"] = json!(why);
                        add_to(
                            &mut found,
                            Conflict { id: None, reason: "unknown", now: None, place: Some(place), ty: None, cause: Some(Unavailable::Place) },
                        );
                    }
                }
                if under["within"].as_array().is_none_or(Vec::is_empty) {
                    continue;
                }
            }
            let mut windows: Vec<(Place, usize, usize, Option<Span>)> = under["within"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|window| {
                    let place = (id_text(&window["parent"])?, window["field"].as_str()?.to_owned());
                    let from = usize::try_from(window["from"].as_u64().unwrap_or(0)).ok()?;
                    let to = usize::try_from(window["to"].as_u64().unwrap_or(0)).ok()?;
                    Some((place, from, to, window.get("time").and_then(Span::of)))
                })
                .collect();
            // Windows the kit told (`within`) hold membership; without one, each object's place.
            let told = !windows.is_empty();
            if windows.is_empty() {
                // The kit names no window: each object's place in a list others changed.
                windows = objects.iter().filter_map(|id| position(id)).map(|(place, index)| (place, index, index + 1, None)).collect();
            }
            let wanted: Vec<Place> = windows.iter().map(|(place, ..)| place.clone()).filter(|place| !lists.contains_key(place)).collect();
            for (place, listed) in lists_now(kits, view, wanted.iter()).await.0 {
                lists.insert(place, listed);
            }
            // Each index (counted from 0 in the command's order) as the stored index the kit's
            // window gives it now (`now`) and the stored index it named at `basis` (`basis`;
            // `None` past the list's end then). From the other end, both are read from
            // the list's length now and at `basis`, followed back through every entry.
            let stored: Vec<(Option<usize>, Option<usize>)> = indexes
                .iter()
                .map(|&index| {
                    if !step.reversed {
                        return (Some(index), Some(index));
                    }
                    let place = windows
                        .iter()
                        .find(|(place, from, ..)| lists.get(place).is_some_and(|listed| listed.len().checked_sub(index + 1) == Some(*from)))
                        .or(windows.first())
                        .map(|(place, ..)| place.clone());
                    let Some(length) = place.as_ref().and_then(|place| lists.get(place)).map(Vec::len) else { return (None, None) };
                    let place = place.unwrap_or_default();
                    let at_basis = edits
                        .iter()
                        .filter_map(|edit| edit.get(&place))
                        .fold(length as isize, |length, edit| length - edit.added.len() as isize + edit.removed.len() as isize);
                    (length.checked_sub(index + 1), usize::try_from(at_basis).ok().and_then(|length| length.checked_sub(index + 1)))
                })
                .collect();
            let where_now = |id: &str| {
                let found = lists.iter().find_map(|(place, items)| items.iter().position(|item| item == id).map(|index| at(place, index)));
                Some(placed_now(id, found.unwrap_or_else(|| json!({})))).filter(|now| now.as_object().is_some_and(|now| !now.is_empty()))
            };
            let conflict = |id: &str, reason: &'static str| Conflict {
                id: Some(id.to_owned()),
                reason,
                now: where_now(id),
                place: Some(place_of.clone()),
                ty: None,
                cause: None,
            };
            let gap = |window: &(Place, usize, usize, Option<Span>)| window.3.is_none() && window.1 == window.2 && stored.is_empty();
            for (place, from, _, _) in windows.iter().filter(|window| gap(window)) {
                let others_here = entries.iter().enumerate().any(|(at, entry)| by_others(entry) && edits[at].contains_key(place));
                if !lists.contains_key(place) && others_here {
                    let mut place = place_of.clone();
                    place["unknown"] = json!("the list holding this insertion gap cannot be read");
                    add_to(
                        &mut found,
                        Conflict { id: None, reason: "unknown", now: None, place: Some(place), ty: None, cause: Some(Unavailable::Place) },
                    );
                    continue;
                }
                let mut index = *from;
                let mut length = lists.get(place).map_or(0, Vec::len) as isize;
                for edit in edits.iter().filter_map(|edits| edits.get(place)) {
                    length += edit.removed.len() as isize - edit.added.len() as isize;
                }
                for (at, entry) in entries.iter().enumerate() {
                    let Some(edit) = edits[at].get(place) else { continue };
                    // The gap holds the item to its left and right (or the boundary), not an
                    // empty set of items. Follow our own edits too, without refusing them.
                    let left_changed = index.checked_sub(1).is_some_and(|left| edit.forward(left) != Some(left));
                    let right_changed = (index as isize) < length && edit.forward(index) != Some(index);
                    let end_changed = index as isize == length && edit.added.contains(&index);
                    let rank = index - edit.removed.range(..index).count();
                    index = nth_free(&edit.added, rank);
                    length += edit.added.len() as isize - edit.removed.len() as isize;
                    if by_others(entry) && (left_changed || right_changed || end_changed) {
                        add_to(
                            &mut found,
                            Conflict { id: None, reason: "relocated", now: None, place: Some(place_of.clone()), ty: None, cause: None },
                        );
                        break;
                    }
                }
            }
            // Exactly told: time, an index spelling, or an insertion gap.
            let exact = |window: &(Place, usize, usize, Option<Span>)| {
                gap(window) || window.3.is_some() || stored.iter().any(|(now, _)| *now == Some(window.1))
            };
            for (place, _, _, span) in &windows {
                let Some(span) = span else { continue };
                if let Some(reason) = json_window(kits, view, &described, place, span, entries, own).await {
                    if let Some(reason) = reason {
                        add_to(&mut found, conflict(&place.0, reason));
                    }
                    continue;
                }
                let listed = lists.get(place).cloned().unwrap_or_default();
                for (id, reason) in covering(kits, view, place, span, &listed, entries, own).await {
                    add_to(&mut found, conflict(&id, reason));
                }
            }
            if told {
                // A told window told by indexes alone (not by time, not an index spelling, not
                // an insertion gap) holds which objects are at its positions: an object others
                // put in or took out (created, deleted, moved or shifted across an end), or whose
                // position field they changed while inside, refuses; a reorder among the
                // members and edits that leave its positions alone apply.
                for (place, from, to, _) in windows.iter().filter(|window| !exact(window)) {
                    match window_membership(place, *from, *to, lists.get(place).map(Vec::as_slice), entries, &edits, by_others, positional) {
                        Some(changed) => {
                            for (id, reason) in changed {
                                let changed = match id {
                                    Some(id) => conflict(&id, reason),
                                    None => Conflict { id: None, reason, now: None, place: Some(place_of.clone()), ty: None, cause: None },
                                };
                                add_to(&mut found, changed);
                            }
                        }
                        None => {
                            let mut place = place_of.clone();
                            place["unknown"] = json!("the list holding this window cannot be read");
                            add_to(
                                &mut found,
                                Conflict { id: None, reason: "unknown", now: None, place: Some(place), ty: None, cause: Some(Unavailable::Place) },
                            );
                        }
                    }
                }
            } else if !windows.iter().all(exact) {
                // An object under the place now that others put there: created, moved, its
                // position changed, or (for a kit that marks no position) its index shifted.
                let mut selected = Vec::new();
                for (place, from, to, _) in windows.iter().filter(|w| !exact(w)) {
                    selected.extend(lists.get(place).into_iter().flatten().skip(*from).take(to - from).cloned());
                }
                selected.sort();
                selected.dedup();
                for id in &selected {
                    let created = named.get(id.as_str()).into_iter().flatten().any(|(list, _)| *list == "created");
                    let shifted = (!by_positions || under["within"].as_array().is_some_and(|windows| !windows.is_empty()))
                        && lists.iter().find_map(|(place, items)| items.iter().position(|item| item == id).map(|index| (place, index))).is_some_and(
                            |(place, index)| {
                                let mut index = index;
                                let mut shifted = false;
                                for (at, entry) in entries.iter().enumerate().rev() {
                                    let Some(edit) = edits[at].get(place) else { continue };
                                    match edit.backward(index) {
                                        Some(before) => {
                                            shifted |= by_others(entry) && before != index;
                                            index = before;
                                        }
                                        None => break,
                                    }
                                }
                                shifted
                            },
                        );
                    if created || moved_by_others(id) || shifted {
                        add_to(&mut found, conflict(id, "relocated"));
                    }
                }
            }
            // An object's own place (no window told): an object that was there at `basis` and
            // that others deleted, moved away or moved along its list.
            for window in windows.iter().filter(|window| !told && !exact(window)) {
                let (place, from, to, _) = window;
                let listed = lists.get(place).cloned().unwrap_or_default();
                let near = |index: Option<usize>| index.is_some_and(|index| (*from..*to).contains(&index));
                for (at, entry) in entries.iter().enumerate().filter(|(_, entry)| by_others(entry)) {
                    let Some(changes) = &entry.changes else { continue };
                    for (list, side, reason) in [("deleted", "at", "deleted"), ("moved", "from", "relocated")] {
                        for item in changes[list].as_array().into_iter().flatten() {
                            let Some((was, index)) = item.get(side).and_then(place_of_position) else { continue };
                            if was == *place
                                && near(to_basis(place, index, at))
                                && let Some(id) = item["id"].as_str()
                            {
                                add_to(&mut found, conflict(id, reason));
                            }
                        }
                    }
                    for item in changes["changed"].as_array().into_iter().flatten().filter(|item| positional(item)) {
                        let Some(id) = item["id"].as_str() else { continue };
                        if near(listed.iter().position(|listed| listed == id).and_then(|index| to_basis(place, index, entries.len()))) {
                            add_to(&mut found, conflict(id, "relocated"));
                        }
                    }
                }
            }
            // A place in a list named by the index spelling (`"#3"`): the object at that index at
            // `basis`, followed through every entry since, must be there still.
            // Where an object is now in the command's spelling (`"#2"`), when it is in `place`.
            let spelled = |place: &Place, id: &str| {
                let listed = lists.get(place)?;
                let at = listed.iter().position(|item| item == id)?;
                let number = if step.reversed { listed.len() - at } else { at + 1 };
                Some(format!("{}{number}", step.spelling.as_deref()?))
            };
            for (now_index, basis_index) in &stored {
                let Some(place) =
                    windows.iter().find(|(_, from, _, _)| Some(*from) == *now_index).or(windows.first()).map(|(place, ..)| place.clone())
                else {
                    continue;
                };
                let Some(basis_index) = basis_index else {
                    // It named nothing at `basis` (past the list's end, counted from its other
                    // end): refused when it names an object now that others' changes put in reach.
                    let others_here = entries.iter().enumerate().any(|(at, entry)| by_others(entry) && edits[at].contains_key(&place));
                    if let (true, Some(id)) = (others_here, now_index.and_then(|now| lists.get(&place)?.get(now).cloned())) {
                        add_to(&mut found, conflict(&id, "relocated"));
                    }
                    continue;
                };
                let mut now_at = *basis_index;
                let mut verdict: Option<(&'static str, Option<String>)> = None;
                let mut ended = false;
                for (at, entry) in entries.iter().enumerate() {
                    let Some(edit) = edits[at].get(&place) else { continue };
                    if let Some(after) = edit.forward(now_at) {
                        // Counted from the other end, a shift of its stored index is no move:
                        // where it ends is compared below.
                        if by_others(entry) && after != now_at && !step.reversed {
                            verdict.get_or_insert(("relocated", None));
                        }
                        now_at = after;
                        continue;
                    }
                    let item_at = |list: &str, side: &str| {
                        entry
                            .changes
                            .as_ref()
                            .and_then(|changes| changes[list].as_array())
                            .into_iter()
                            .flatten()
                            .find(|item| item.get(side).and_then(place_of_position).is_some_and(|(was, index)| was == place && index == now_at))
                    };
                    let gone = |item: &Value| item["id"].as_str().map(str::to_owned);
                    if let Some(item) = item_at("deleted", "at") {
                        if by_others(entry) {
                            verdict = Some(("deleted", gone(item)));
                        }
                        ended = true;
                        break;
                    }
                    match item_at("moved", "from") {
                        Some(item) => match item.get("to").and_then(place_of_position) {
                            Some((to_place, to)) if to_place == place => {
                                if by_others(entry) && !step.reversed {
                                    verdict.get_or_insert(("relocated", None));
                                }
                                now_at = to;
                            }
                            _ => {
                                if by_others(entry) {
                                    verdict = Some(("relocated", gone(item)));
                                }
                                ended = true;
                                break;
                            }
                        },
                        None => {
                            ended = true;
                            break;
                        }
                    }
                }
                // Counted from the other end: the object it named must be where the
                // index names now, after others' changes of the list.
                let others_here = || entries.iter().enumerate().any(|(at, entry)| by_others(entry) && edits[at].contains_key(&place));
                if step.reversed && verdict.is_none() && !ended && Some(now_at) != *now_index && others_here() {
                    verdict = Some(("relocated", None));
                }
                let Some((reason, gone)) = verdict else { continue };
                let id = gone.or_else(|| if ended { None } else { lists.get(&place).and_then(|listed| listed.get(now_at)).cloned() });
                match id {
                    Some(id) => {
                        let mut named = conflict(&id, reason);
                        if let (Some(now), Some(spelled)) = (named.now.as_mut(), spelled(&place, &id)) {
                            now["spelled"] = json!(spelled);
                        }
                        add_to(&mut found, named);
                    }
                    // The list cannot be read now: the place changed, and what it
                    // names cannot be said; refused, never dropped.
                    None if !ended && !lists.contains_key(&place) => {
                        let mut place = place_of.clone();
                        place["unknown"] = json!("the list this index counts in cannot be read: inspect again and name the object by id");
                        add_to(
                            &mut found,
                            Conflict { id: None, reason: "unknown", now: None, place: Some(place), ty: None, cause: Some(Unavailable::Place) },
                        );
                    }
                    None => {}
                }
            }
        }
    }
    // A target given by its name (`x-khp-name`): the name must name the object it named
    // at `basis`. Others' renames away from it, renames to it and objects created with it refuse
    // the write as `relocated`, naming the object and its name now.
    for (number, step) in premises.steps.iter().enumerate() {
        for (text, field, types) in &step.names {
            let of_type =
                |item: &Value| types.as_ref().is_none_or(|types| item["type"].as_str().is_some_and(|ty| types.iter().any(|wanted| wanted == ty)));
            let by_id = others.iter().any(|entry| entry.changes.as_ref().is_some_and(|changes| changes["$renamed"].get(text).is_some()))
                || match named.get(text.as_str()) {
                    Some(changes) => {
                        (changes.iter().any(|(list, _)| *list == "deleted") || !changes.iter().any(|(list, _)| *list == "created"))
                            && changes.iter().any(|(_, item)| of_type(item))
                    }
                    None => view
                        .load(kits, json!([{ "target": text, "fields": [] }]))
                        .await
                        .is_some_and(|answer| answer["loaded"][0]["id"].as_str().is_some_and(|id| !id.is_empty()) && of_type(&answer["loaded"][0])),
                };
            if by_id {
                continue;
            }
            targets.remove(text);
            let wanted = Value::String(text.clone());
            let mut place = json!({ "name": text, "command": step.ask.command });
            if let Some(answer) = answers[number].as_ref() {
                place["under"] = answer["objects"].clone();
            }
            for entry in &others {
                let Some(changes) = &entry.changes else { continue };
                for item in changes["changed"].as_array().into_iter().flatten().filter(|item| of_type(item)) {
                    let Some(id) = id_text(&item["id"]) else { continue };
                    for edit in item["edits"].as_array().into_iter().flatten().filter(|edit| edit["field"] == field.as_str()) {
                        if (edit["before"] == wanted) != (edit["after"] == wanted) {
                            let now = json!({ field.as_str(): edit["after"].clone() });
                            add_to(
                                &mut found,
                                Conflict {
                                    id: Some(id.clone()),
                                    reason: "relocated",
                                    now: Some(now),
                                    place: Some(place.clone()),
                                    ty: None,
                                    cause: None,
                                },
                            );
                        }
                    }
                    if !item["edits"].as_array().into_iter().flatten().any(|edit| edit["field"] == field.as_str())
                        && view.object(kits, &id).await.is_some_and(|object| object["fields"][field] == wanted)
                    {
                        targets.entry(id).or_insert_with(Need::all);
                    }
                }
                for item in
                    changes["created"].as_array().into_iter().flatten().filter(|item| of_type(item) && item["values"][field.as_str()] == wanted)
                {
                    if let Some(id) = id_text(&item["id"]) {
                        add_to(
                            &mut found,
                            Conflict { id: Some(id), reason: "relocated", now: None, place: Some(place.clone()), ty: None, cause: None },
                        );
                    }
                }
                for item in changes["deleted"].as_array().into_iter().flatten().filter(|item| of_type(item) && item["$was"][field.as_str()] == wanted)
                {
                    if let Some(id) = id_text(&item["id"]) {
                        add_to(
                            &mut found,
                            Conflict { id: Some(id), reason: "deleted", now: None, place: Some(place.clone()), ty: None, cause: None },
                        );
                    }
                }
            }
        }
    }
    // The type of each target, read in one load: a target of a type with tool ids is named by its
    // tool id (no path leads to it), and one whose type holds no object with a tool id has no
    // such object's change inside it.
    let mut type_of: HashMap<String, String> = HashMap::new();
    if described.is_known() && !targets.is_empty() {
        let ids: Vec<&String> =
            targets.keys().filter(|id| !named.get(id.as_str()).is_some_and(|changes| changes.iter().any(|(list, _)| *list == "deleted"))).collect();
        let load = Value::Array(ids.iter().map(|id| json!({ "target": id, "fields": [] })).collect());
        if let Some(answer) = view.load(kits, load).await {
            for (id, loaded) in ids.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
                if let Some(ty) = loaded["type"].as_str() {
                    type_of.insert((*id).clone(), ty.to_owned());
                }
            }
        }
    }
    let tool_named = |id: &str| type_of.get(id).is_some_and(|ty| described.has_tool_id(ty));
    let may_hold = |id: &str| type_of.get(id).is_none_or(|ty| described.may_hold_tool_ids(ty));
    // What the walks through what objects hold look for: the targets, and what others changed.
    let mut types: Option<BTreeSet<String>> = named.values().flatten().map(|(_, change)| change["type"].as_str().map(str::to_owned)).collect();
    for id in targets.keys().filter(|id| !in_others(&others, "deleted", id)) {
        match (type_of.get(id), &mut types) {
            (Some(ty), Some(types)) => _ = types.insert(ty.clone()),
            _ => types = None,
        }
    }
    // An object whose type was changed since is told with the type it had.
    if entries.iter().filter_map(|entry| entry.changes.as_ref()).any(retyped) {
        types = None;
    }
    let sought = Sought::new(&described, targets.keys().cloned().chain(named.keys().map(|id| (*id).to_owned())).collect(), types.as_ref());
    let mut held_budget = HELD_BUDGET;
    let mut held_cache: HashMap<String, Held> = HashMap::new();
    let mut followed = Followed::new(FOLLOW_BUDGET);
    for (id, need) in &targets {
        if let Some(now) = others.iter().find_map(|entry| entry.changes.as_ref()?.get("$renamed")?.get(id)?.as_str()) {
            add_to(
                &mut found,
                Conflict { id: Some(id.clone()), reason: "relocated", now: Some(json!({"id":now})), place: None, ty: None, cause: None },
            );
            continue;
        }
        let mut need = need.clone();
        let facts = type_of.get(id).and_then(|ty| described.0.as_ref()?.get("types")?.get(ty)?.get("derived")?.as_object());
        for (name, _) in facts
            .into_iter()
            .flatten()
            .filter(|(name, fact)| {
                fact["onDemand"] == true && need.fields.as_ref().is_none_or(|fields| fields.iter().any(|field| overlaps(field, &format!("~{name}"))))
            })
            .collect::<Vec<_>>()
        {
            let field = format!("~{name}");
            if let Some(fields) = &mut need.fields {
                fields.retain(|held| !overlaps(held, &field));
            }
            if named.get(id.as_str()).is_some_and(|changes| changes.iter().any(|(list, _)| *list == "deleted")) {
                continue;
            }
            let changed = if let Some(before) = basis_model {
                let mut params = Map::from_iter([
                    ("id".into(), json!(id)),
                    ("field".into(), json!(field)),
                    ("region".into(), Value::Null),
                    ("before".into(), before.clone()),
                ]);
                if let Ok(token) = super::history::TOKEN.try_with(Clone::clone) {
                    params.insert("history".into(), json!(token));
                }
                view.context(kits, "content", params).await.ok().flatten().and_then(|answer| answer["changed"].as_bool())
            } else {
                None
            };
            if changed != Some(false) {
                add_to(
                    &mut found,
                    Conflict::of(Some(id.clone()), if changed == Some(true) { "changed" } else { "unknown" }, None)
                        .because(if basis_model.is_none() { Unavailable::FactBasis } else { Unavailable::Fact }),
                );
            }
        }
        let need = &need;
        if need.fields.as_ref().is_some_and(|fields| fields.iter().any(|field| field.starts_with(super::derived::MARK)))
            && others.iter().any(|entry| entry.changes.as_ref().is_some_and(|changes| !super::derived::told(changes) && !is_nothing(changes)))
            && add_to(&mut found, Conflict::of(Some(id.clone()), "unknown", None).because(Unavailable::Fact))
        {
            continue;
        }
        // A conflict found for it by its place already says it, with the place.
        if found.ended(id) {
            continue;
        }
        let place_of = placed.get(id).map(|place| {
            let mut named = premises.places[*place].named.clone();
            named["under"] = answers[premises.places[*place].step].as_ref().map_or(Value::Null, |answer| answer["objects"].clone());
            named
        });
        let with_place = |mut conflict: Conflict| {
            conflict.place = place_of.clone();
            conflict
        };
        // Its tool id was moved between objects by another program: it may name another object
        // now, and what changed in it is not known.
        if renumbered.contains(id) {
            add_to(&mut found, Conflict::of(Some(id.clone()), "unknown", None).because(Unavailable::Renumbered));
            continue;
        }
        if named
            .get(id.as_str())
            .into_iter()
            .flatten()
            .any(|(kind, change)| *kind == "changed" && change["fields"].as_array().is_some_and(|fields| fields.iter().any(|field| field == "$type")))
            && add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "unknown", None).because(Unavailable::Type)))
        {
            continue;
        }
        let in_list = |list: &str| in_others(&others, list, id);
        // Changed so that it is no longer shown on its own (its kit says `gone`: a paragraph merged
        // into another keeps its record): for a write that holds it by id, deleted.
        if in_list("deleted") || made_gone(&others, id) {
            add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "deleted", None)));
            continue;
        }
        if in_list("created") {
            add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "relocated", None)));
            continue;
        }
        let here = position(id);
        let now_at = here.as_ref().map(|(place, index)| at(place, *index));
        let now_at = match now_at {
            Some(now) => Some(placed_now(id, now)),
            None => Some(placed_now(id, json!({}))).filter(|now| now.as_object().is_some_and(|now| !now.is_empty())),
        };
        // Its index in its list matters when the step depends on every position, or names that
        // list (`clips`, `comp.layers`) among them.
        let list_field = here.as_ref().map(|(place, _)| place.1.clone()).or_else(|| {
            named
                .get(id.as_str())
                .into_iter()
                .flatten()
                .find(|(list, _)| *list == "moved")
                .and_then(|(_, moved)| moved.get("from").and_then(place_of_position))
                .map(|(place, _)| place.1)
        });
        let list_matters = list_field.as_deref().map_or(need.positions.is_none(), |field| need.position(field));
        // A place that slid because something beside it, or what holds it, was moved, created or
        // deleted. For another's change it counts unless the step says it needs no position; for an
        // earlier call of the same connection only when the step says it needs one or names the
        // object by its place: an object named by its id is where the agent left it.
        let slides = matches!(own, Own::Agent(_)) || need.positions.is_some() || placed.contains_key(id);
        if moved_for(id, need, list_matters) {
            add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "relocated", now_at)));
            continue;
        }
        // The list it is in may be one others changed that was not read.
        if let Some(unread) = lists_unread.filter(|_| list_matters && here.is_none())
            && add_to(&mut found, unread.conflict(Some(id.clone()), place_of.clone()))
        {
            continue;
        }
        // An index others shifted, followed back from now through every entry since `basis`.
        if let Some((place, index)) = here.as_ref().filter(|_| list_matters && slides) {
            let mut index = *index;
            let mut shifted = false;
            for entry in entries.iter().rev() {
                let Some(changes) = &entry.changes else { break };
                if listed(changes, "created", id).is_some() {
                    break;
                }
                let edits = list_edits(changes);
                let Some(edit) = edits.get(place) else { continue };
                match edit.backward(index) {
                    Some(before) => {
                        shifted |= by_others(entry) && before != index;
                        index = before;
                    }
                    None => break,
                }
            }
            if shifted {
                add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "relocated", now_at)));
                continue;
            }
        }
        // An object holding it moved (through the schema's ownership): where it is changed, as
        // far as the step depends on any position.
        // Only an object whose type may hold objects with tool ids can hold a target named by its
        // tool id.
        let holders: Vec<&str> = others
            .iter()
            .filter_map(|entry| entry.changes.as_ref())
            .flat_map(|changes| changes["moved"].as_array().into_iter().flatten())
            .filter(|moved| !tool_named(id) || moved["type"].as_str().is_none_or(|ty| described.may_hold_tool_ids(ty)))
            .filter_map(|moved| moved["id"].as_str())
            .filter(|holder| *holder != id)
            .collect();
        if slides && need.any_position() && !holders.is_empty() {
            let mut moved_holder = false;
            let mut unread = None;
            for holder in holders {
                if !held_cache.contains_key(holder) {
                    let held = held_by(&loads, &described, holder, &sought, &mut held_budget).await;
                    held_cache.insert(holder.to_owned(), held);
                }
                let Some(held) = held_cache.get(holder) else { continue };
                if held.at.contains_key(id) {
                    moved_holder = true;
                    break;
                }
                unread = unread.or(held.unread);
            }
            if moved_holder {
                add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "relocated", now_at)));
                continue;
            }
            if let Some(unread) = unread
                && add_to(&mut found, unread.conflict(Some(id.clone()), place_of.clone()))
            {
                continue;
            }
        }
        // A premise naming list items by a member (`keys[time=2]`): replayed through
        // every entry since `basis` from the list as it is now ([`super::selector`]).
        let (selectors, plain): (Vec<super::selector::Selector>, Option<BTreeSet<String>>) = match &need.fields {
            Some(fields) => {
                let selectors: Vec<super::selector::Selector> = fields.iter().filter_map(|field| super::selector::Selector::parse(field)).collect();
                (selectors, Some(fields.iter().filter(|field| super::selector::Selector::parse(field).is_none()).cloned().collect()))
            }
            None => (Vec::new(), None),
        };
        let mut by_selector = None;
        for selector in &selectors {
            let normalized;
            let mut all: Vec<&Entry> = entries.iter().collect();
            let list = super::selector::positional(selector, &all, id);
            let wanted = list.clone().unwrap_or_else(|| selector.list.clone());
            if let Some(list) = &list {
                let root = root_field(list);
                if let Some(object) = view.object(kits, id).await
                    && described
                        .field(object["type"].as_str().unwrap_or_default(), root)
                        .is_some_and(|def| matches!(def["kind"].as_str(), Some("json" | "map")))
                    && let Some(value) = list.split('.').try_fold(&object["fields"], |at, key| match key.parse::<usize>() {
                        Ok(i) => at.get(i),
                        Err(_) => at.get(key),
                    })
                    && value.is_array()
                {
                    normalized = super::selector::whole_entries(list, value, entries, id);
                    all = normalized.iter().collect();
                }
            }
            if !super::selector::others_touch(&all, id, &wanted, own) {
                // The kit's words, not followed to a path: an edit by others with no words of the
                // kit's under the object may be in the list.
                let unnamed = list.is_none()
                    && others.iter().filter_map(|entry| entry.changes.as_ref()).any(|changes| {
                        listed(changes, "changed", id).is_some_and(|change| {
                            let last = selector.list.rsplit(['.', '/']).next().unwrap_or_default();
                            change["edits"].as_array().into_iter().flatten().any(|edit| {
                                edit.get("named").is_none()
                                    && edit["field"].as_str().is_some_and(|field| field.split('.').any(|segment| segment == last))
                            })
                        })
                    });
                if unnamed {
                    by_selector = Some((if need.identities.contains_key(&selector.path) { "unknown" } else { "changed" }, selector));
                    break;
                }
                continue;
            }
            let now = match &list {
                Some(list) => list_members(kits, view, &described, id, list, &selector.member).await,
                None => None,
            };
            let reason = match need.identities.get(&selector.path) {
                Some(keys) if keys.len() == 1 => {
                    let key = keys.first().map(String::as_str).unwrap_or_default();
                    let identities = match &list {
                        Some(list) => list_members(kits, view, &described, id, list, key).await,
                        None => None,
                    };
                    super::selector::named_reason(selector, key, &wanted, now, identities, &all, id, own, described.0.as_ref())
                }
                Some(_) => Some("unknown"),
                None => super::selector::touched(selector, &wanted, now, &all, id, own, described.0.as_ref()).then_some("changed"),
            };
            if let Some(reason) = reason {
                by_selector = Some((reason, selector));
                break;
            }
        }
        if let Some((reason, selector)) = by_selector {
            let mut conflict = with_place(Conflict::of(Some(id.clone()), reason, None).because(Unavailable::Selector));
            if need.identities.contains_key(&selector.path) {
                conflict.place.get_or_insert_with(|| json!({}))["selector"] = json!(selector.path);
            }
            if add_to(&mut found, conflict) {
                continue;
            }
        }
        let mut plain = plain;
        let mut indexed_conflict = None;
        if let Some(fields) = &mut plain {
            for path in fields.clone() {
                let Some(keys) = need.identities.get(&path) else { continue };
                let Some(indexed) = super::selector::Indexed::parse(&path) else { continue };
                let object = view.object(kits, id).await;
                let now = object.as_ref().and_then(|object| super::selector::value_at(&object["fields"], &indexed.list)).cloned();
                let reason = if keys.len() == 1 { indexed.reason(keys.first().unwrap(), now, entries, id, own) } else { Some("unknown") };
                fields.remove(&path);
                if let Some(reason) = reason {
                    if indexed_conflict.is_none() || reason == "relocated" {
                        indexed_conflict = Some(reason);
                    }
                    if reason == "relocated" {
                        break;
                    }
                }
            }
        }
        if let Some(reason) = indexed_conflict
            && add_to(&mut found, with_place(Conflict::of(Some(id.clone()), reason, None)))
        {
            continue;
        }
        let need = &Need { fields: plain.clone(), ..need.clone() };
        // Changed: the target's own fields, or the fields of what it holds, which change sets
        // name under it (`body.paragraphs.0.text`); a position field is no content.
        let proven_only = found.proven_only;
        let hits = |change: &Value| {
            let ty = change["type"].as_str().unwrap_or_default();
            let skip = |field: &str| described.position(ty, field);
            let derived = need.fields.as_ref().is_some_and(|fields| fields.iter().any(|field| field.starts_with(super::derived::MARK)));
            // Any change may have moved a fact that was not told, which proves nothing of it.
            if derived && !proven_only && untold.contains(id.as_str()) && change["fields"].as_array().is_some_and(|fields| !fields.is_empty()) {
                return true;
            }
            match &need.fields {
                None => change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|field| !skip(field)),
                Some(fields) => touches_any(change, fields, &skip, &|field: &str| described.leads_into_held(ty, field)),
            }
        };
        if named.get(id.as_str()).into_iter().flatten().any(|(list, change)| *list == "changed" && hits(change)) {
            add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "changed", None)));
            continue;
        }
        // An object with a tool id of its own the target holds (a text body with an id inside a
        // shape): its change is the target's, through the field it is held by. What holds what is
        // the schema's to say: without the kit's description, nothing is taken as held.
        let inside: Vec<&str> = named.keys().copied().filter(|other| *other != id).collect();
        // A held object without a tool id of its own (a property node) whose change the target's
        // own change set also tells at its path (`properties.3`): the target's own check above read
        // that already, so it is not read again here, where a premise in the kit's words would
        // take any change of it as touched. One whose change is told only by its own id (a
        // picture's file, `Media.asset`, held at the root's `media.<key>`) is read here: the
        // target's own check never saw it.
        let typed = |other: &str| named[other].iter().any(|(_, change)| change["type"].as_str().is_some_and(|ty| described.has_tool_id(ty)));
        let told_at = |through: &str| {
            named.get(id.as_str()).into_iter().flatten().any(|(list, change)| {
                *list == "changed"
                    && change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|field| overlaps(field, through))
            })
        };
        if !inside.is_empty() && described.is_known() && need.fields.as_ref().is_none_or(|fields| !fields.is_empty()) && may_hold(id) {
            if !held_cache.contains_key(id) {
                let held = held_by(&loads, &described, id, &sought, &mut held_budget).await;
                held_cache.insert(id.clone(), held);
            }
            let Some(held) = held_cache.get(id) else { continue };
            // At its path under the target: a premise on another path (`sequence.markers.0` beside
            // a clip at `sequence.videoTracks.0.items.3`) is not touched; one in the kit's words
            // (`transform/opacity`) cannot be compared with a path and is.
            let changed = inside.iter().any(|other| {
                held.at.get(*other).filter(|through| typed(other) || !told_at(through)).is_some_and(|through| {
                    named[*other].iter().any(|(list, change)| match &need.fields {
                        None => true,
                        Some(fields) if *list != "changed" => fields.iter().any(|field| overlaps(through, field) || field.contains(['/', '#'])),
                        Some(fields) => {
                            let ty = change["type"].as_str().unwrap_or_default();
                            let mut under = (*change).clone();
                            under["fields"] = json!(
                                change["fields"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_str)
                                    .filter(|field| !described.position(ty, field))
                                    .map(|field| format!("{through}.{field}"))
                                    .collect::<Vec<_>>()
                            );
                            for edit in under["edits"].as_array_mut().into_iter().flatten() {
                                if let Some(field) = edit["field"].as_str() {
                                    edit["field"] = json!(format!("{through}.{field}"));
                                }
                            }
                            touches_any(&under, fields, &|_| false, &|_| true)
                        }
                    })
                })
            });
            if changed {
                add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "changed", None)));
                continue;
            }
            // Not every object inside was read: one others changed, not found, may be inside.
            if let Some(unread) = held.unread
                && inside.iter().any(|other| !held.at.contains_key(*other) && !in_others(&others, "deleted", other))
                && add_to(&mut found, unread.conflict(Some(id.clone()), place_of.clone()))
            {
                continue;
            }
        }
        // A command's journal entry can name a raw object only through its holder's path.
        // A reread retains an exhaustive id-based diff in $objects instead: absence there
        // means unchanged, and following an old numeric path in today's list is unsound.
        if !named.contains_key(id.as_str()) && described.is_known() && !tool_named(id) && need.fields.as_ref().is_none_or(|fields| !fields.is_empty())
        {
            'paths: for changes in
                others.iter().filter_map(|entry| entry.changes.as_ref()).filter(|changes| !changes["$objects"]["changed"].is_array())
            {
                for change in changes["changed"].as_array().into_iter().flatten() {
                    let Some(holder) = change["id"].as_str() else { continue };
                    for path in change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|path| path.contains('.')) {
                        let (object, field) = match path.rsplit_once('.') {
                            Some((object, last)) if last.parse::<usize>().is_err() => (object, Some(last)),
                            _ => (path, None),
                        };
                        let wanted = match (&need.fields, field) {
                            (None, _) | (_, None) => true,
                            (Some(fields), Some(field)) => fields.contains(field),
                        };
                        if !wanted {
                            continue;
                        }
                        match follow(kits, view, holder, object, &mut followed).await {
                            Ok(Some(reached)) if reached.as_slice() == [id.clone()] => {
                                add_to(&mut found, with_place(Conflict::of(Some(id.clone()), "changed", None)));
                                break 'paths;
                            }
                            Ok(_) => {}
                            Err(unread) => {
                                if add_to(&mut found, unread.conflict(Some(id.clone()), place_of.clone())) || has_failed() {
                                    break 'paths;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    for (noun, part) in &premises.named {
        let Some(id) = described.part_id(noun, part) else { continue };
        if others.iter().any(|entry| entry.changes.as_ref().and_then(|changes| listed(changes, "deleted", &id)).is_some()) {
            add_to(&mut found, Conflict::of(Some(id), "deleted", None));
        }
    }
    // The parts addressed by number, each with its tool id now when others neither relocated nor
    // deleted it.
    let mut numbered_ids: BTreeMap<(String, u64), String> = BTreeMap::new();
    if !premises.numbered.is_empty() {
        let root = view.object(kits, "root").await.and_then(|root| root["id"].as_str().map(str::to_owned));
        // The root's ids: now, and before each read of the file again (a kit may mint the root a
        // new object id on every read), so an entry from before a read finds the parts' list.
        let mut roots: BTreeSet<String> = entries
            .iter()
            .filter_map(|entry| entry.changes.as_ref())
            .flat_map(|changes| changes["roots"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned))
            .collect();
        roots.extend(root.clone());
        for (noun, number) in &premises.numbered {
            // The list holding the parts: the root's list of the type whose tool id carries the
            // noun (never a list whose items merely start like it).
            let Some((ty, _)) = described.part_type(noun) else { continue };
            let (Some(root), Some(field)) = (root.clone(), described.parts_field(&ty)) else { continue };
            let parts: Place = (root, field);
            let in_parts = |place: &Place| place.1 == parts.1 && roots.contains(&place.0);
            let at_index = |item: &Value, side: &str, index: usize| {
                item.get(side).and_then(place_of_position).is_some_and(|(place, at)| in_parts(&place) && at == index)
            };
            let Some(start) = usize::try_from(*number).ok().and_then(|number| number.checked_sub(1)) else { continue };
            let mut index = start;
            let mut verdict: Option<&'static str> = None;
            let mut gone: Option<String> = None;
            for entry in entries {
                let Some(changes) = &entry.changes else { break };
                let edits = list_edits(changes);
                let Some(edit) = edits.iter().find(|(place, _)| in_parts(place)).map(|(_, edit)| edit) else { continue };
                match edit.forward(index) {
                    Some(after) => {
                        if by_others(entry) && after != index {
                            verdict = verdict.or(Some("relocated"));
                        }
                        index = after;
                    }
                    None => {
                        let deleted = changes["deleted"].as_array().into_iter().flatten().find(|item| at_index(item, "at", index));
                        let moved = changes["moved"].as_array().into_iter().flatten().find(|item| at_index(item, "from", index));
                        match (deleted, moved) {
                            (Some(item), _) => {
                                if by_others(entry) {
                                    verdict = Some("deleted");
                                    gone = item["id"].as_str().map(str::to_owned);
                                }
                                break;
                            }
                            (None, Some(item)) => match item.get("to").and_then(place_of_position) {
                                Some((place, to)) if in_parts(&place) => {
                                    if by_others(entry) {
                                        verdict = verdict.or(Some("relocated"));
                                    }
                                    index = to;
                                }
                                _ => break,
                            },
                            (None, None) => break,
                        }
                    }
                }
            }
            let listed = match now.get(&parts) {
                Some(listed) => listed.get(index).cloned(),
                None if gone.is_some() => None,
                None => match items(kits, view, &parts).await {
                    Ok(listed) => listed.and_then(|listed| listed.get(index).cloned()),
                    Err(_) if verdict.is_some() => None,
                    Err(unread) => {
                        add_to(&mut found, unread.conflict(None, Some(json!({ noun.as_str(): number }))));
                        continue;
                    }
                },
            };
            let Some(reason) = verdict else {
                if let Some(id) = listed {
                    numbered_ids.insert((noun.clone(), *number), id);
                }
                continue;
            };
            // The part by its tool id: the one deleted, or the one the number named, now at `index`.
            let id = gone.or(listed);
            let now = (reason != "deleted").then(|| json!({ noun.as_str(): index + 1 }));
            add_to(&mut found, Conflict::of(id, reason, now));
        }
    }
    // A step that names no object acts on its part: others' changes of the part's own stored
    // fields (not its position fields, not its lists or owning maps of objects, not the objects
    // with tool ids it holds, not its derived values, which a step holds only where its kit
    // declares them in its premises) refuse it.
    for step in &premises.part_steps {
        if step.mentioned.iter().any(|text| resolved.contains(text)) {
            continue;
        }
        let id = match &step.part {
            PartRef::Named(noun, part) => described.part_id(noun, part),
            PartRef::Numbered(noun, number) => numbered_ids.get(&(noun.clone(), *number)).cloned(),
        };
        let Some(id) = id else { continue };
        let own = |change: &Value| {
            let ty = change["type"].as_str().unwrap_or_default();
            change["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|field| described.part_holds(ty, field))
        };
        if named.get(id.as_str()).into_iter().flatten().any(|(list, change)| *list == "changed" && own(change)) {
            add_to(&mut found, Conflict::of(Some(id), "changed", None));
        }
    }
    if others
        .iter()
        .any(|entry| entry.author == super::journal::OUTSIDE && entry.changes.as_ref().is_none_or(|changes| changes.get("externalInputs").is_none()))
    {
        let mut objects: BTreeSet<_> = targets.keys().cloned().collect();
        objects.extend(resolved.iter().cloned());
        objects.extend(numbered_ids.values().cloned());
        let objects: Vec<Value> = objects.into_iter().map(Value::String).collect();
        if !objects.is_empty() {
            let mut unproven = match view.context(kits, "identity", Map::from_iter([("objects".into(), json!(objects))])).await {
                Ok(None) => Vec::new(),
                Ok(Some(answer)) => answer["unproven"].as_array().cloned().unwrap_or_else(|| objects.clone()),
                Err(_) => objects.clone(),
            };
            unproven.extend(
                others
                    .iter()
                    .filter_map(|entry| entry.changes.as_ref())
                    .flat_map(|changes| changes["$identity"].as_array().into_iter().flatten())
                    .cloned(),
            );
            for id in unproven.iter().filter(|id| objects.contains(id)).filter_map(id_text) {
                found.put(id.clone(), Conflict::of(Some(id), "unknown", None).because(Unavailable::Identity));
            }
        }
    }
    let mut found = found.into_vec();
    // Each object's type, from others' change sets or the read of the targets.
    for conflict in &mut found {
        let Some(id) = conflict.id.as_deref() else { continue };
        let told = named.get(id).into_iter().flatten().find_map(|(_, change)| change["type"].as_str().map(str::to_owned));
        conflict.ty = told.or_else(|| type_of.get(id).cloned());
    }
    with_positions_now(kits, view, &mut found).await;
    found
}

pub(crate) async fn unproven_identities(kits: &KitManager, document: &DocumentView, objects: &[Value]) -> Vec<Value> {
    let params = Map::from_iter([("objects".into(), json!(objects))]);
    match kits.context(Caller::Agent, document.kit_id, &document.document_id, "context.identity", params).await {
        Ok(None) => Vec::new(),
        Ok(Some(answer)) => answer["unproven"].as_array().cloned().unwrap_or_else(|| objects.to_vec()),
        Err(_) => objects.to_vec(),
    }
}

/// Each conflict's `now` with its position fields' values as the document has them now, read in
/// one load: a change set may tell a field at a leaf (`location.0`) or without its value.
async fn with_positions_now(kits: &KitManager, view: Reader<'_>, found: &mut [Conflict]) {
    let fields_of = |now: &Value| -> Vec<String> {
        let mut fields: Vec<String> = now
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| key.clone())
            .filter(|key| !LIST_PLACE.contains(&key.as_str()) && key != "fields")
            .collect();
        fields.extend(now["fields"].as_object().into_iter().flatten().map(|(key, _)| key.clone()));
        fields
    };
    let wanted: Vec<(usize, String, Vec<String>)> = found
        .iter()
        .enumerate()
        .filter_map(|(at, conflict)| {
            let fields = fields_of(conflict.now.as_ref()?);
            Some((at, conflict.id.clone()?, fields)).filter(|(_, _, fields)| !fields.is_empty())
        })
        .collect();
    if wanted.is_empty() {
        return;
    }
    let load = Value::Array(wanted.iter().map(|(_, id, fields)| json!({ "target": id, "fields": fields })).collect());
    let Some(answer) = view.load(kits, load).await else { return };
    for ((at, _, fields), loaded) in wanted.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
        let Some(now) = found[*at].now.as_mut() else { continue };
        for field in fields {
            let Some(value) = loaded["fields"].get(field) else { continue };
            if LIST_PLACE.contains(&field.as_str()) {
                now["fields"][field] = value.clone();
            } else {
                now[field] = value.clone();
            }
        }
    }
}

/// The change set of the entries `others` (oldest first), merged as one: each object once, a
/// changed field's `before` from the first change and `after` from the last; an object others
/// created and then deleted is in neither list; the counts of objects no tool id names
/// (`unnamed`, by type and list) added up; the ids another program renumbered in one line
/// (`renumbered`). Capped as receipts are, what the agent must see first kept first (`first`,
/// [`Told`]); `by` names the authors. A shift of many objects is stated once (`footprint`), read
/// with the lists `source` holds now, and integer tool ids are numbers ([`receipts::IdForm`]).
///
/// A created object is told as a receipt's summary tells it ([`receipts::summarized`]): its other
/// values only for a call that asks for every change (`changes: "all"`, `full`).
pub(crate) async fn merged(
    kits: &KitManager,
    source: Option<receipts::Source<'_>>,
    described: Option<&Value>,
    others: &[&Entry],
    first: &Told,
    full: bool,
) -> Value {
    let mut set = merged_set(others);
    if !full {
        receipts::summarized(&mut set, described);
    }
    if let Some(source) = source {
        set = receipts::compacted(kits, source, &set).await;
    }
    set = receipts::capped_by(set, Some(receipts::DEFAULT_CAP), &|list, item| first.rank(list, item));
    receipts::IdForm::of(described).changes(&mut set);
    receipts::unrecorded(&mut set);
    set
}

/// [`merged`]'s change set, object by object and whole.
fn merged_set(others: &[&Entry]) -> Value {
    let mut created: BTreeMap<String, Value> = BTreeMap::new();
    let mut changed: BTreeMap<String, Value> = BTreeMap::new();
    let mut moved: BTreeMap<String, Value> = BTreeMap::new();
    let mut deleted: BTreeMap<String, Value> = BTreeMap::new();
    let mut by: Vec<String> = Vec::new();
    let mut unnamed: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut renumbered: BTreeSet<String> = BTreeSet::new();
    for entry in others {
        if !by.contains(&entry.author) {
            by.push(entry.author.clone());
        }
        let Some(changes) = &entry.changes else { continue };
        renumbered.extend(renumbered_in(changes));
        for (ty, counts) in changes["unnamed"].as_object().into_iter().flatten() {
            for (list, count) in counts.as_object().into_iter().flatten() {
                *unnamed.entry(ty.clone()).or_default().entry(list.clone()).or_default() += count.as_u64().unwrap_or(0);
            }
        }
        let items = |list: &str| changes[list].as_array().cloned().unwrap_or_default();
        for item in items("created") {
            let id = item["id"].as_str().unwrap_or_default().to_owned();
            deleted.remove(&id);
            created.insert(id, item);
        }
        for item in items("changed") {
            let id = item["id"].as_str().unwrap_or_default().to_owned();
            match changed.get_mut(&id) {
                Some(was) => merge_change(was, &item),
                None => {
                    changed.insert(id, item);
                }
            }
        }
        for item in items("moved") {
            let id = item["id"].as_str().unwrap_or_default().to_owned();
            match moved.get_mut(&id) {
                Some(was) => was["to"] = item["to"].clone(),
                None => {
                    moved.insert(id, item);
                }
            }
        }
        for item in items("deleted") {
            let id = item["id"].as_str().unwrap_or_default().to_owned();
            changed.remove(&id);
            moved.remove(&id);
            if created.remove(&id).is_none() {
                deleted.insert(id, item);
            }
        }
    }
    let unknown = others.iter().any(|entry| entry.changes.is_none());
    let mut set = json!({
        "created": created.into_values().collect::<Vec<_>>(),
        "changed": changed.into_values().collect::<Vec<_>>(),
        "moved": moved.into_values().collect::<Vec<_>>(),
        "deleted": deleted.into_values().collect::<Vec<_>>(),
    });
    if !unnamed.is_empty() {
        set["unnamed"] = json!(unnamed);
    }
    if !renumbered.is_empty() {
        set["renumbered"] = json!(format!(
            "another program renumbered {}: each id may now name another object, and what changed in them is not known; inspect again before using them",
            renumbered.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    set["by"] = json!(by);
    if unknown {
        set["unknown"] = Value::Bool(true);
    }
    set
}

/// What `others` lists first when it lists fewer than changed (F5): parts created, deleted or moved
/// (objects whose tool id is a part's, `<noun>:<id>` for the kit's part nouns), then the objects a
/// pending write names, then the rest.
pub(crate) struct Told {
    /// The kit's part nouns (`agent.parts`, else `slide` and `page`).
    nouns: Vec<String>,
    /// Every string the pending write's input holds: the ids it names among them.
    named: BTreeSet<String>,
}

impl Told {
    pub(crate) fn new(nouns: Option<&[&str]>, input: &Value) -> Self {
        fn strings(value: &Value, out: &mut BTreeSet<String>) {
            match value {
                Value::String(text) => {
                    out.insert(text.clone());
                }
                Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
                Value::Object(entries) => entries.values().for_each(|item| strings(item, out)),
                _ => {}
            }
        }
        let mut named = BTreeSet::new();
        for key in ["steps", "ops", "target"] {
            if let Some(value) = input.get(key) {
                strings(value, &mut named);
            }
        }
        let nouns = nouns.map_or_else(
            || DEFAULT_NOUNS.iter().map(|noun| (*noun).to_owned()).collect(),
            |nouns| nouns.iter().map(|noun| (*noun).to_owned()).collect(),
        );
        Self { nouns, named }
    }

    /// Whether `id` names a part: `<noun>:<id>`, the id holding no further `:` or `/`.
    fn is_part(&self, id: &str) -> bool {
        self.nouns.iter().any(|noun| {
            id.strip_prefix(noun.as_str()).and_then(|rest| rest.strip_prefix(':')).is_some_and(|rest| !rest.is_empty() && !rest.contains([':', '/']))
        })
    }

    fn rank(&self, list: &str, item: &Value) -> u8 {
        let id = item["id"].as_str().unwrap_or_default();
        if list != "changed" && self.is_part(id) {
            0
        } else if self.named.contains(id) {
            1
        } else {
            2
        }
    }
}

/// The tool ids an entry's change set says another program renumbered.
fn renumbered_in(changes: &Value) -> impl Iterator<Item = String> + '_ {
    changes["renumbered"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned)
}

/// Two changes of one object as one: the fields of both, each edit's `before` from the first.
fn merge_change(was: &mut Value, later: &Value) {
    let mut fields: BTreeSet<String> = was["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    fields.extend(later["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
    was["fields"] = json!(fields);
    let mut edits: Vec<Value> = was["edits"].as_array().cloned().unwrap_or_default();
    for edit in later["edits"].as_array().into_iter().flatten() {
        match edits.iter_mut().find(|known| known["field"] == edit["field"]) {
            Some(known) => {
                let spans = |edit: &Value| edit["spans"].as_array().cloned().unwrap_or_else(|| edit.get("span").cloned().into_iter().collect());
                let mut all = spans(known);
                let next = spans(edit);
                let incomplete = all.is_empty() || next.is_empty() || known["spansTruncated"] == true || edit["spansTruncated"] == true;
                all.extend(next);
                known["after"] = edit["after"].clone();
                if !all.is_empty() {
                    known.as_object_mut().unwrap().remove("span");
                    known["spans"] = json!(all);
                    if incomplete {
                        known["spansTruncated"] = json!(true);
                    }
                }
            }
            None => edits.push(edit.clone()),
        }
    }
    was["edits"] = json!(edits);
    // What the last change carries.
    if let Some(carries) = later.get("carries") {
        was["carries"] = carries.clone();
    }
}

/// The document's objects as the object model answers them (by the ids the tools use), from the
/// root through the fields that own objects (list and tree fields, refs declared `owns`): what a
/// change made outside is compared against. `None` for a kit without an object model. A document
/// of any size is read: what is kept of it afterwards is only the change set ([`compared`]).
pub(crate) async fn objects(kits: &KitManager, view: &DocumentView) -> Option<Map<String, Value>> {
    objects_from(kits, Reader::Kit(view)).await
}

/// [`objects`] through any reader.
pub(crate) async fn objects_from(kits: &KitManager, reader: Reader<'_>) -> Option<Map<String, Value>> {
    whole_from(kits, reader).await.map(|(objects, _)| objects)
}

/// [`objects_from`], and whether that is all of it: `false`, and no derived value among them, when the
/// kit declares some and did not say them all. What is kept of the document past the call is kept of a
/// whole read alone. A kit session's document is read once a version ([`super::reads`]).
pub(crate) async fn whole_from(kits: &KitManager, reader: Reader<'_>) -> Option<(Map<String, Value>, bool)> {
    let Reader::Kit(view) = reader else { return read_whole(kits, reader).await };
    let id = &view.document_id;
    let state = super::reads::State::of(kits, view.kit_id, id).await;
    if let Some(held) = state.as_ref().and_then(|state| kits.inner.reads.at(id, state)) {
        return Some((held, true));
    }
    let (objects, complete) = read_whole(kits, reader).await?;
    // A kit may read its file again on its own between two requests of one read.
    if complete
        && let Some(state) = state
        && super::reads::State::of(kits, view.kit_id, id).await.as_ref() == Some(&state)
    {
        kits.inner.reads.keep(id, state, &objects);
    }
    Some((objects, complete))
}

/// Every object of the document, and whether that is all of it ([`whole_from`]).
async fn read_whole(kits: &KitManager, reader: Reader<'_>) -> Option<(Map<String, Value>, bool)> {
    let described = Described(Some(reader.described(kits).await?));
    let mut found = Map::new();
    let inventory = reader.model(kits, "model.batch", json!({"origin":agent_origin(),"ops":[],"objects":true})).await?;
    let mut frontier: Vec<String> = inventory["objects"].as_array()?.iter().filter_map(|object| id_text(&object["id"])).collect();
    // Editor checkpoints have this bound; ordinary guard reads still use the editor's changes.
    if matches!(reader, Reader::Editor(_)) && frontier.len() > 20_000 {
        return None;
    }
    if !frontier.iter().any(|id| id == "root") {
        frontier.push("root".into());
    }
    // What owning maps name: candidates, read one by one when a read of them all fails.
    let mut candidates: Vec<String> = Vec::new();
    // Every id found or queued to be read (`frontier`, `candidates`): each is queued once.
    let mut queued: BTreeSet<String> = frontier.iter().cloned().collect();
    while !frontier.is_empty() || !candidates.is_empty() {
        let load: Vec<Value> = frontier.drain(..).map(|target| json!({ "target": target })).collect();
        let mut loaded: Vec<Value> = match load.is_empty() {
            true => Vec::new(),
            false => reader.load(kits, Value::Array(load)).await?["loaded"].as_array().cloned().unwrap_or_default(),
        };
        let maybe: Vec<Value> = candidates.drain(..).map(|target| json!({ "target": target })).collect();
        if !maybe.is_empty() {
            match reader.load(kits, Value::Array(maybe.clone())).await {
                Some(answer) => loaded.extend(answer["loaded"].as_array().cloned().unwrap_or_default()),
                None => {
                    for one in maybe {
                        if let Some(answer) = reader.load(kits, json!([one])).await {
                            loaded.extend(answer["loaded"].as_array().cloned().unwrap_or_default());
                        }
                    }
                }
            }
        }
        for object in &loaded {
            let id = object["id"].as_str()?.to_owned();
            let ty = object["type"].as_str().unwrap_or_default();
            let mut state = object["fields"].as_object().cloned().unwrap_or_default();
            for (field, value) in &state {
                if !described.owning(ty, field, value) {
                    continue;
                }
                let next = if value.is_object() { &mut candidates } else { &mut frontier };
                for held in held_ids(value) {
                    if held != id && !found.contains_key(&held) && queued.insert(held.clone()) {
                        next.push(held);
                    }
                }
            }
            // A tree as the canonical state holds it (`[{ object, children }]`), so that the
            // change set of two reads tells where a node is.
            for (field, value) in state.iter_mut() {
                if described.field(ty, field).is_some_and(|def| def["kind"] == "tree") && is_flat_tree(value) {
                    *value = nested_tree(value, None);
                }
            }
            state.insert("$type".into(), object["type"].clone());
            queued.insert(id.clone());
            found.insert(id, Value::Object(state));
        }
        frontier.retain(|id| !found.contains_key(id));
        candidates.retain(|id| !found.contains_key(id));
    }
    named_inside(kits, reader, &described, &mut found).await;
    let mut complete = true;
    // Derived values as `~<name>` fields, so two reads compare them too.
    if !super::derived::declared(described.0.as_ref()).is_empty() {
        match reader {
            Reader::Kit(view) => {
                let version = reader.model(kits, "model.version", json!({})).await;
                let version = version.as_ref().and_then(|answer| answer["version"].as_str());
                complete = super::derived::into_objects(kits, view.kit_id, &view.document_id, described.0.as_ref(), version, &mut found).await;
            }
            Reader::Editor(_) | Reader::Plan { .. } => {
                let names: BTreeSet<_> = super::derived::declared(described.0.as_ref()).into_values().flatten().collect();
                let answer = reader.context(kits, "derived", Map::from_iter([("names".into(), json!(names))])).await.ok()??;
                for object in answer["objects"].as_array()? {
                    let id = id_text(&object["id"])?;
                    let state = found.get_mut(&id)?.as_object_mut()?;
                    for (name, value) in object["values"].as_object()? {
                        state.insert(format!("~{name}"), value.clone());
                    }
                }
                let declared = super::derived::declared(described.0.as_ref());
                if !found.values().all(|object| super::derived::covers(&declared, object)) {
                    return None;
                }
            }
        }
    }
    Some((found, complete))
}

/// A tree as a load answers it (`[{ object, parent }]`, pre-order) as the canonical state holds
/// it: the nodes under `parent`, each `{ object, children }`.
fn nested_tree(flat: &Value, parent: Option<&str>) -> Value {
    Value::Array(
        tree_children(flat, parent)
            .into_iter()
            .map(|object| {
                let children = nested_tree(flat, Some(&object));
                json!({ "object": object, "children": children })
            })
            .collect(),
    )
}

/// Whether `text` has the form of an object id kition-kdm mints: the compact form of a UUID v7 or
/// v8 (22 base-62 digits, [`kition_kdm::ObjectId::is_minted_form`]).
fn minted_form(text: &str) -> bool {
    kition_kdm::ObjectId::is_minted_form(text)
}

/// The strings in `value` and in its objects' keys (and their `:`-separated segments).
fn strings_in(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            out.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| strings_in(item, out)),
        Value::Object(entries) => {
            for (key, item) in entries {
                out.insert(key.clone());
                out.extend(key.split(':').map(str::to_owned));
                strings_in(item, out);
            }
        }
        _ => {}
    }
}

/// `value` with each string, key and key segment `names` maps replaced.
fn renamed_inside(value: &Value, names: &HashMap<String, String>) -> Value {
    let key = |key: &str| match names.get(key) {
        Some(name) => name.clone(),
        // A key named already (`field:<id>`): its segments are never named again.
        None if names.values().any(|name| name == key) => key.to_owned(),
        None if key.contains(':') => key.split(':').map(|segment| names.get(segment).map_or(segment, String::as_str)).collect::<Vec<_>>().join(":"),
        None => key.to_owned(),
    };
    match value {
        Value::String(text) => Value::String(names.get(text).cloned().unwrap_or_else(|| text.clone())),
        Value::Array(items) => Value::Array(items.iter().map(|item| renamed_inside(item, names)).collect()),
        Value::Object(entries) => Value::Object(entries.iter().map(|(name, item)| (key(name), renamed_inside(item, names))).collect()),
        other => other.clone(),
    }
}

/// Loads answer the ids in refs, lists and trees by tool ids, but the ids inside json values and
/// maps as the kit stored them: an object with a tool id named there by its object id (a
/// connector's `look.kind.start`, minted again on every read of the file) would read as changed
/// across a read. Each string there of the form of a minted object id that names no object of the
/// read is asked of the kit (a load of no fields answers the object's tool id), and replaced by
/// the tool id it answers, so both reads name it alike.
async fn named_inside(kits: &KitManager, reader: Reader<'_>, described: &Described, found: &mut Map<String, Value>) {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for object in found.values() {
        let ty = object["$type"].as_str().unwrap_or_default();
        for (field, value) in object.as_object().into_iter().flatten() {
            let kind = described.field(ty, field).and_then(|def| def["kind"].as_str()).unwrap_or_default();
            if matches!(kind, "json" | "map") {
                strings_in(value, &mut wanted);
            }
        }
    }
    // An object named by its own object id (`toolId.field` `$id`) keeps that id on every read: a
    // key or value naming it by its object id stays as stored, as the kit's receipts and premises
    // name it (`values.<field id>`), never as its typed id.
    let own = own_named(described, found);
    let own_ids: HashSet<&str> = own.values().map(String::as_str).collect();
    wanted.retain(|text| minted_form(text) && !found.contains_key(text) && !own_ids.contains(text.as_str()));
    // A load names a map's key that is such an object's id by its typed id (`field:<id>`), where
    // change sets, receipts and premises name it as stored (`values.<id>`): the key as stored, so
    // another writer's change of a cell is told at the path the guard holds.
    stored_map_keys(described, &own, found);
    if wanted.is_empty() {
        return;
    }
    let mut names: HashMap<String, String> = HashMap::new();
    let mut learn = |asked: &[String], answer: &Value| {
        for (raw, loaded) in asked.iter().zip(answer["loaded"].as_array().into_iter().flatten()) {
            if let Some(id) = loaded["id"].as_str().filter(|id| *id != raw) {
                names.insert(raw.clone(), id.to_owned());
            }
        }
    };
    let asked: Vec<String> = wanted.into_iter().collect();
    let load = |ids: &[String]| Value::Array(ids.iter().map(|id| json!({ "target": id, "fields": [] })).collect());
    match reader.load(kits, load(&asked)).await {
        Some(answer) => learn(&asked, &answer),
        None => {
            for one in asked.chunks(1) {
                if let Some(answer) = reader.load(kits, load(one)).await {
                    learn(one, &answer);
                }
            }
        }
    }
    if names.is_empty() {
        return;
    }
    for object in found.values_mut() {
        let ty = object["$type"].as_str().unwrap_or_default().to_owned();
        let Some(fields) = object.as_object_mut() else { continue };
        for (field, value) in fields.iter_mut() {
            let kind = described.field(&ty, field).and_then(|def| def["kind"].as_str()).unwrap_or_default();
            if matches!(kind, "json" | "map") {
                *value = renamed_inside(value, &names);
            }
        }
    }
}

/// The objects of a read (`found`, keyed as a load names them) that a type names by its own object
/// id (`toolId.field` `$id`): each typed id (`field:<id>`) with the object id it stands for (`<id>`).
/// This is exactly the keys `kition_kdm::tool_ids::ToolIds::map_key` names by a typed id: a key
/// that is such an object's id, whatever its form (one the object model minted, or one a host chose).
fn own_named(described: &Described, found: &Map<String, Value>) -> HashMap<String, String> {
    let types = described.0.as_ref().and_then(|described| described["types"].as_object());
    let mut own = HashMap::new();
    for (key, object) in found {
        let Some(tool) = object["$type"].as_str().and_then(|ty| types?.get(ty)).map(|def| &def["toolId"]) else { continue };
        if tool["field"] != kition_kdm::OWN_ID {
            continue;
        }
        if let Some(id) = super::context::described_prefixes(tool).iter().find_map(|prefix| key.strip_prefix(prefix.as_str())) {
            own.insert(key.clone(), id.to_owned());
        }
    }
    own
}

/// Each map field's keys in `found` as stored: a key that is the typed id of an object named by its
/// own id ([`own_named`]) as that object id; any other key as it is.
fn stored_map_keys(described: &Described, own: &HashMap<String, String>, found: &mut Map<String, Value>) {
    if own.is_empty() {
        return;
    }
    for object in found.values_mut() {
        let ty = object["$type"].as_str().unwrap_or_default().to_owned();
        let Some(fields) = object.as_object_mut() else { continue };
        for (field, value) in fields.iter_mut() {
            if described.field(&ty, field).is_some_and(|def| def["kind"] == "map")
                && let Some(entries) = value.as_object_mut()
            {
                *entries = std::mem::take(entries).into_iter().map(|(key, entry)| (own.get(&key).cloned().unwrap_or(key), entry)).collect();
            }
        }
    }
}

/// The change set between two reads of the document ([`objects`]) across a read of its file, as a
/// receipt names it: a change of an object without a tool id under the nearest object holding it
/// that has one, the objects of the two reads paired rather than matched by object id, which a
/// kit may mint again on every read (`kition_kdm::reread`, read with the kit's described schema).
/// Without a schema, by object id.
pub(crate) async fn compared(kits: &KitManager, view: &DocumentView, before: Map<String, Value>, after: Map<String, Value>) -> Value {
    compared_from(kits, Reader::Kit(view), before, after).await
}

pub(crate) async fn compared_from(kits: &KitManager, reader: Reader<'_>, before: Map<String, Value>, after: Map<String, Value>) -> Value {
    let described = reader.described(kits).await;
    compared_described(described.as_ref(), before, after)
}

/// [`compared_from`] with what the kit's `model.describe` answered (`described`), the schema read
/// from it ([`crate::drafts::schema_of`], which keeps each field's flags, `bookkeeping` among them).
fn compared_described(described: Option<&Value>, before: Map<String, Value>, after: Map<String, Value>) -> Value {
    let (before, after) = (json!({ "objects": before }), json!({ "objects": after }));
    let schema = described.and_then(|described| crate::drafts::schema_of(described).ok());
    let mut changes = match &schema {
        Some(schema) => {
            let pairing = kition_kdm::reread::pair(schema, &before, &after);
            let mut changes = kition_kdm::reread::diff_read_again(schema, &before, &after).to_recorded_json(schema);
            let pairs: Map<String, Value> = before["objects"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(id, _)| minted_form(id))
                .filter_map(|(id, _)| pairing.after(id).filter(|now| *now != id).map(|now| (id.clone(), json!(now))))
                .collect();
            changes["$references"] = json!(pairs);
            changes["$renamed"] = json!(
                before["objects"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, object)| {
                        let ty = object["$type"].as_str()?;
                        schema.type_def(ty).ok()?.tool_id.as_ref()?;
                        let now = pairing.after(id).filter(|now| *now != id)?;
                        Some((id.clone(), json!(now)))
                    })
                    .collect::<Map<String, Value>>()
            );
            // Keep raw ids for history across list edits, with the same member precision
            // as the public diff. Whole-register edits would also hold untouched members.
            let raw = kition_kdm::diff::diff_states(&pairing.renamed(schema, &before), &after)
                .without_bookkeeping(schema)
                .with_leaf_edits(schema)
                .without_texts()
                .to_recorded_json(schema);
            for list in LISTS {
                changes["$objects"][list] = json!(
                    raw[list]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|object| { object["type"].as_str().is_some_and(|ty| schema.type_def(ty).is_ok_and(|def| def.tool_id.is_none())) })
                        .collect::<Vec<_>>()
                );
            }
            changes
        }
        None => kition_kdm::diff::diff_states(&before, &after).without_texts().to_json(),
    };
    super::derived::privatize(&mut changes, described);
    changes
}

/// Resolve live raw object handles, without interpreting literal field values as references.
pub(crate) fn remap_batch(input: &Value, references: &HashMap<String, String>) -> Value {
    let mut input = input.clone();
    for list in ["ops", "load"] {
        for op in input[list].as_array_mut().into_iter().flatten() {
            for key in ["target", "item", "node", "parent"] {
                // An integer tool id may be given as the number receipts and reads show (a
                // move's `parent: 1`); the object model and the kit's planning copy take ids as
                // strings (call-context.md, "Ids in receipts and `others`").
                if let Some(number) = op.get(key).filter(|value| value.is_u64()).map(Value::to_string) {
                    op[key] = json!(number);
                }
                if let Some(next) = op[key].as_str().and_then(|id| references.get(id)).cloned() {
                    op[key] = json!(next);
                }
            }
            if let Some((owner, path)) = op["in"].as_str().and_then(|path| path.split_once('.'))
                && let Some(next) = references.get(owner)
            {
                op["in"] = json!(format!("{next}.{path}"));
            }
        }
    }
    input
}

pub(crate) fn remap_entries(entries: &[Entry], references: &HashMap<String, String>) -> Vec<Entry> {
    entries
        .iter()
        .cloned()
        .map(|mut entry| {
            if let Some(changes) = &mut entry.changes {
                for group in ["$objects", "$unnamed"] {
                    for list in LISTS {
                        for object in changes[group][list].as_array_mut().into_iter().flatten() {
                            if let Some(next) = object["id"].as_str().and_then(|id| references.get(id)).cloned() {
                                object["id"] = json!(next);
                            }
                            for side in ["at", "from", "to"] {
                                if let Some(next) = object[side]["parent"].as_str().and_then(|id| references.get(id)).cloned() {
                                    object[side]["parent"] = json!(next);
                                }
                            }
                        }
                    }
                }
            }
            entry
        })
        .collect()
}

/// The id of the root object among the objects of one read ([`objects`]).
pub(crate) fn root_of(kits: &KitManager, view: &DocumentView, objects: &Map<String, Value>) -> Option<String> {
    let described = kits.described(view.kit_id)?;
    let root = described["root"].as_str()?;
    objects.iter().find(|(_, object)| object["$type"] == root).map(|(id, _)| id.clone())
}

/// Whether a change set says nothing changed.
pub(crate) fn is_nothing(changes: &Value) -> bool {
    LISTS.iter().all(|list| changes[*list].as_array().is_none_or(Vec::is_empty))
        && changes["$identity"].as_array().is_none_or(Vec::is_empty)
        && changes["$premises"].as_array().is_none_or(Vec::is_empty)
        && changes.get("renumbered").is_none_or(|renumbered| renumbered.as_array().is_none_or(Vec::is_empty))
        && changes.get("unnamed").is_none_or(|unnamed| unnamed.as_object().is_none_or(Map::is_empty))
}

#[cfg(test)]
mod tests {

    /// regressions (kition-table): a map key named by its typed id on one read (`field:<id>`) was
    /// named again segment by segment on the next (`field:field:<id>`), so another process's
    /// change of a cell matched no premise: a lost update. A key named already stays.
    #[test]
    fn a_key_named_already_is_never_named_again() {
        let names: HashMap<String, String> = HashMap::from([("0a1b".to_owned(), "field:0a1b".to_owned())]);
        let value = json!({ "0a1b": 1, "field:0a1b": 2, "row:0a1b": 3 });
        assert_eq!(renamed_inside(&value, &names), json!({ "field:0a1b": 2, "row:field:0a1b": 3 }));
    }
    use super::*;

    #[test]
    fn an_append_after_a_root_edit_only_accounts_for_the_new_step() {
        let schema = Described(Some(json!({"types": {"Scene": {"fields": {
            "objects": {"kind": "list"}, "keys": {"kind": "map", "perWriter": true}, "physics": {"kind": "json"}
        }}}})));
        let range = json!({"field": "physics.frameEnd", "before": 250, "after": 90});
        let before = json!({"changed": [{
            "id": "scene", "type": "Scene", "fields": ["physics.frameEnd"], "edits": [range]
        }]});
        // The plan reports changes since the start of the batch, grouped by object.
        let append = |edits: Value| {
            json!({"created": [{"id": "wind"}], "changed": [{
                "id": "scene", "type": "Scene", "fields": ["keys.42", "objects", "physics.frameEnd"], "edits": edits
            }]})
        };
        let key = json!({"field": "keys.42", "before": null, "after": 1});
        let after = append(json!([key, range]));
        assert!(unheld_changes(&schema, &before, &after).is_empty(), "the range belongs to the earlier step");

        let rewritten = json!({"field": "physics.frameEnd", "before": 250, "after": 120});
        for changes in [append(json!([key, rewritten])), append(json!([key])), append(json!([key, range, rewritten]))] {
            assert_eq!(unheld_changes(&schema, &before, &changes), ["scene"]);
        }
        assert_eq!(unheld_changes(&schema, &Value::Null, &after), ["scene"]);

        // A second row for the same object must not hide the first row's content.
        let list = json!({"id": "scene", "type": "Scene", "fields": ["objects"]});
        let repeated = json!({"changed": [before["changed"][0], list]});
        assert_eq!(unheld_changes(&schema, &Value::Null, &repeated), ["scene"]);

        // Restoring a value removes it from the cumulative change set.
        let mut two = before.clone();
        let steps = json!({"field": "physics.iterations", "before": 10, "after": 5});
        two["changed"][0]["fields"] = json!(["physics.frameEnd", "physics.iterations"]);
        two["changed"][0]["edits"] = json!([range, steps]);
        assert_eq!(unheld_changes(&schema, &two, &after), ["scene"]);
        assert_eq!(unheld_changes(&schema, &before, &json!({"changed": []})), ["scene"]);

        // A size or excerpt alone cannot establish that content stayed the same.
        for summary in [json!({"size": 12}), json!({"excerpt": "abc", "length": 500})] {
            let mut partial = before.clone();
            partial["changed"][0]["edits"][0]["after"] = summary;
            let appended = append(json!([key, partial["changed"][0]["edits"][0]]));
            assert_eq!(unheld_changes(&schema, &partial, &appended), ["scene"]);
        }
    }

    /// The plan after an append tells the earlier steps' edits again. They are the earlier steps' only
    /// where an equal edit says an equal value; where it may not (a reference no tool id names, a text
    /// without its marks), and where a paragraph went to another place, the append is refused.
    #[test]
    fn an_edit_that_does_not_say_the_whole_value_is_no_proof_that_an_append_left_it() {
        let schema = Described(Some(json!({"types": {
            "Shape": {"fields": {
                "name": {"kind": "string"}, "plain": {"kind": "text"}, "title": {"kind": "text", "marks": ["bold"]},
                "media": {"kind": "ref", "of": "Media"}, "data": {"kind": "json"},
                "body": {"kind": "ref", "of": "Body", "owns": true}, "children": {"kind": "list", "of": "Shape"}
            }},
            "Body": {"fields": {"paragraphs": {"kind": "list", "of": "Paragraph"}}},
            "Paragraph": {"fields": {"text": {"kind": "text", "marks": ["bold"]}, "level": {"kind": "number"}}},
            "Media": {"fields": {"name": {"kind": "string"}}}
        }})));
        let edit = |field: &str, before: Value, after: Value| json!({"field": field, "before": before, "after": after});
        let marked = |after: Value| {
            json!({"field": "title", "before": "Title", "after": "Title",
                "marks": [{"start": 0, "end": 5, "mark": "bold", "before": null, "after": after}]})
        };
        let plan = |edits: &[Value], appended: bool| {
            let mut fields: Vec<&str> = edits.iter().filter_map(|edit| edit["field"].as_str()).collect();
            if appended {
                fields.push("children");
            }
            fields.sort_unstable();
            fields.dedup();
            let created = if appended { json!([{"id": "shape:2", "type": "Shape"}]) } else { json!([]) };
            json!({"created": created, "changed": [{"id": "shape:1", "type": "Shape", "fields": fields, "edits": edits}], "moved": [], "deleted": []})
        };
        let name = edit("name", json!("Box"), json!("Card"));
        let order = |from: &str, to: &str| edit("body.paragraphs", json!(from), json!(to));
        let swapped = order("body.paragraphs.1", "body.paragraphs.0");
        for (case, earlier, later, held) in [
            ("a name", vec![name.clone()], vec![name.clone()], true),
            ("a text without marks", vec![edit("plain", json!("a"), json!("b"))], vec![edit("plain", json!("a"), json!("b"))], true),
            ("a level", vec![edit("body.paragraphs.0.level", json!(0), json!(1))], vec![edit("body.paragraphs.0.level", json!(0), json!(1))], true),
            ("the marks of a text", vec![marked(json!(true))], vec![marked(json!(true))], true),
            ("other marks of a text", vec![marked(json!(true))], vec![marked(json!(false))], false),
            ("a text that takes marks", vec![edit("title", json!("a"), json!("b"))], vec![edit("title", json!("a"), json!("b"))], false),
            ("an order", vec![swapped.clone()], vec![swapped.clone()], true),
            ("an order after a name", vec![name.clone()], vec![swapped.clone(), name.clone()], false),
            ("another order", vec![swapped.clone()], vec![order("body.paragraphs.2", "body.paragraphs.0")], false),
            ("an order put back", vec![swapped.clone(), name.clone()], vec![name.clone()], false),
            (
                "a medium",
                vec![edit("media", json!({"unnamed": "Media"}), json!({"unnamed": "Media"}))],
                vec![edit("media", json!({"unnamed": "Media"}), json!({"unnamed": "Media"}))],
                false,
            ),
            (
                "a medium inside a value",
                vec![edit("data.fill", Value::Null, json!({"image": {"unnamed": "Media"}}))],
                vec![edit("data.fill", Value::Null, json!({"image": {"unnamed": "Media"}}))],
                false,
            ),
            (
                "a new paragraph",
                vec![edit("body.paragraphs.2", Value::Null, json!({"text": "New"}))],
                vec![edit("body.paragraphs.2", Value::Null, json!({"text": "New"}))],
                false,
            ),
        ] {
            let touched = unheld_changes(&schema, &plan(&earlier, false), &plan(&later, true));
            assert_eq!(touched.is_empty(), held, "{case}: {touched:?}");
        }

        // An object with an id of its own is told as moved; one put back is told no more.
        let moved = json!({"moved": [{"id": "shape:3", "type": "Shape", "from": {"parent": "slide:1", "field": "shapes", "index": 1}, "to": {"parent": "slide:1", "field": "shapes", "index": 0}}]});
        assert!(unheld_changes(&schema, &moved, &moved).is_empty());
        assert_eq!(unheld_changes(&schema, &moved, &json!({"moved": []})), ["shape:3"]);
    }

    /// A string inside a `json` or `map` value is asked of the kit (its id may be minted again on
    /// every read) only in a form the object model mints: the compact form of a UUID v7 or v8. A
    /// UUID in hyphenated form is an id a host chose (content C12), the same on every read; a
    /// string of the compact form that is no UUID v7 or v8 is no minted id either.
    #[test]
    fn only_an_id_of_a_minted_form_is_asked_of_the_kit() {
        assert!(minted_form(&kition_kdm::ObjectId::new().to_string()));
        assert!(minted_form(&kition_kdm::ObjectId::derived("CommentThread", "1").to_string()));
        for chosen in ["0193a5c4-0000-7000-8000-0000000000b1", "0193A5C4-0000-7000-8000-0000000000B1", "page:1", "0000000000000000000001"] {
            assert!(!minted_form(chosen), "{chosen}");
        }
    }

    /// A load names a map's key that is the id of an object named by its own id (`toolId.field`
    /// `$id`) by its typed id (`field:<id>`); the guard holds premises at the key as stored
    /// (`values.<id>`), so it reads such a key back as stored for every id of such an object: one
    /// the object model minted and one a host chose (a hyphenated UUID among them, content C12).
    /// A key naming no object of the read stays as it is. A hyphenated UUID kept as `field:<uuid>`
    /// matched no premise at `values.<uuid>`: another writer's change of that cell was lost.
    #[test]
    fn a_map_key_naming_an_object_by_its_own_id_reads_as_stored_whatever_the_ids_form() {
        let described = Described(Some(json!({ "root": "Table", "types": {
            "Table": { "toolId": { "field": "$id", "prefix": "table:" }, "fields": { "fields": { "kind": "list", "of": "Field" }, "records": { "kind": "list", "of": "Record" } } },
            "Field": { "toolId": { "field": "$id", "prefix": "field:" }, "fields": { "name": { "kind": "string" } } },
            "Record": { "toolId": { "field": "$id", "prefix": "record:" }, "fields": { "values": { "kind": "map" } } }
        } })));
        let minted = kition_kdm::ObjectId::new().to_string();
        let chosen = "0193a5c4-0000-7000-8000-000000000001";
        let mut found = json!({
            "table:t": { "$type": "Table", "fields": [format!("field:{minted}"), format!("field:{chosen}"), "field:title"], "records": ["record:r"] },
            format!("field:{minted}"): { "$type": "Field", "name": "A" },
            format!("field:{chosen}"): { "$type": "Field", "name": "B" },
            "field:title": { "$type": "Field", "name": "C" },
            "record:r": { "$type": "Record", "values": {
                format!("field:{minted}"): 1, format!("field:{chosen}"): 2, "field:title": 3, "field:gone": 4, "note": 5
            } }
        })
        .as_object()
        .cloned()
        .unwrap();
        let own = own_named(&described, &found);
        assert_eq!(own.get(&format!("field:{chosen}")).map(String::as_str), Some(chosen));
        assert_eq!(own.get("record:r").map(String::as_str), Some("r"));
        stored_map_keys(&described, &own, &mut found);
        assert_eq!(found["record:r"]["values"], json!({ minted.clone(): 1, chosen: 2, "title": 3, "field:gone": 4, "note": 5 }));
    }

    /// A step on its part (no object named) holds the part's own stored fields only: a map that
    /// owns its objects (a sheet's `cells`), at the map or at one of its entries, holds objects as
    /// a list does, and a derived value (`~hiddenCount`) is held only where the kit declares it;
    /// a plain map, a map that owns nothing, a stored field and a path into an owned object's
    /// value still count.
    #[test]
    fn a_step_on_its_part_holds_its_own_stored_fields_not_owned_maps_or_derived_values() {
        let described = Described(Some(json!({ "root": "W", "types": {
            "Sheet": { "fields": {
                "cells": { "kind": "map", "owns": true, "of": "Cell" },
                "attrs": { "kind": "map" },
                "notes": { "kind": "map", "of": "Note" },
                "rows": { "kind": "list", "of": "Row" },
                "name": { "kind": "string" },
                "index": { "kind": "int", "position": true }
            } },
            "Cell": { "fields": { "value": { "kind": "string" } } }
        } })));
        assert!(described.holds_objects("Sheet", "cells") && described.holds_objects("Sheet", "cells.row:p1:column:p2"));
        assert!(!described.holds_objects("Sheet", "cells.row:p1:column:p2.value"));
        assert!(!described.holds_objects("Sheet", "attrs") && !described.holds_objects("Sheet", "notes.a"));
        for held in ["name", "attrs", "attrs.width", "notes", "notes.a"] {
            assert!(described.part_holds("Sheet", held), "{held}");
        }
        for free in ["cells", "cells.row:p1:column:p2", "rows", "index", "~hiddenCount"] {
            assert!(!described.part_holds("Sheet", free), "{free}");
        }
    }

    /// A held id another writer's change left unshown on its own (`gone`, a merged paragraph whose
    /// record stays) is gone for the guard, as a deleted one is; a plain change of it or the same
    /// mark on another object is not.
    #[test]
    fn a_change_its_kit_marks_gone_makes_a_held_id_gone() {
        let entry = |author: &str, changed: Value| Entry {
            seq: 1,
            author: author.into(),
            changes: Some(json!({ "created": [], "changed": [changed], "moved": [], "deleted": [] })),
        };
        let merged = entry("colleague", json!({ "id": "para:2", "fields": ["text"], "gone": true }));
        let edited = entry("colleague", json!({ "id": "para:2", "fields": ["text"] }));
        let unknown = Entry { seq: 2, author: "colleague".into(), changes: None };
        assert!(made_gone(&[&merged], "para:2"));
        assert!(made_gone(&[&unknown, &edited, &merged], "para:2"));
        assert!(!made_gone(&[&edited], "para:2"));
        assert!(!made_gone(&[&merged], "para:1"));
        assert!(!made_gone(&[], "para:2"));
    }

    macro_rules! unknown_message {
        ($name:ident, $cause:ident, $prefix:literal) => {
            #[test]
            fn $name() {
                let conflict = Conflict::of(Some("A".into()), "unknown", None).because(Unavailable::$cause);
                assert!(conflict.explanation().starts_with($prefix));
                assert_eq!(conflict.is_renumbered(), Unavailable::$cause == Unavailable::Renumbered);
                assert_eq!(conflict.to_json(), json!({"id":"A","reason":"unknown"}));
            }
        };
    }
    unknown_message!(unknown_cause_messages_are_specific_history, History, "Change history unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_place, Place, "Place basis unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_state, State, "Editor state unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_input, Input, "External input basis unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_content_basis, ContentBasis, "Content basis unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_content, Content, "Content comparison unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_fact_basis, FactBasis, "Fact basis unavailable or evicted:");
    unknown_message!(unknown_cause_messages_are_specific_fact, Fact, "Derived fact comparison unavailable:");
    unknown_message!(unknown_cause_messages_are_specific_identity, Identity, "Identity unprovable:");
    unknown_message!(unknown_cause_messages_are_specific_renumbered, Renumbered, "Objects renumbered:");
    unknown_message!(unknown_cause_messages_are_specific_type, Type, "Object type changed:");
    unknown_message!(unknown_cause_messages_are_specific_selector, Selector, "Selector identity unprovable:");

    /// An earlier step whose command ran and failed (the kit answers `invalid_params` and names no
    /// parameter) is still the step's own error, and is `command-failed`, as when the step runs.
    #[test]
    fn an_earlier_step_whose_command_failed_is_command_failed() {
        use super::super::{ErrorCode, KitToolError};
        use crate::manager::KitError;
        let failed = KitToolError::from(KitError::Kit {
            reason: Some(kition_kit_process_protocol::ErrorReason::InvalidParams),
            message: "invalid command parameters: the text recognition models are not installed".into(),
            errors: Vec::new(),
            step: Some(0),
        });
        let reported = earlier_step_failed(failed, "step", 0, "ocr.recognize").unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!((reported.code, reported.index), (ErrorCode::COMMAND_FAILED, Some(0)));
        assert_eq!(reported.message, "step 0 (`ocr.recognize`) failed, so nothing was run: the text recognition models are not installed");
    }

    /// A kit that cannot plan past a step because the step itself fails names the step
    /// (`data.step`): the call answers that step's error (step index, field, allowed values). An
    /// error that names no step is the plan's own failure, a premise conflict, whatever its code
    /// or words.
    #[test]
    fn an_invalid_earlier_step_is_its_own_error_not_a_premise_conflict() {
        use super::super::{ErrorCode, KitToolError};
        use kition_kdm::batch::BatchErrorCode;
        let named = |error: KitToolError| KitToolError { step: Some(0), ..error };
        let own = named(KitToolError::invalid("invalid command parameters: `kind` is one of `shape`, `textBox`, not `circle`"));
        let reported = earlier_step_failed(own, "step", 0, "drawing.insert").unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(reported.to_json()["code"], "invalid-params");
        assert_eq!(reported.to_json()["index"], 0);
        assert!(reported.message.starts_with("step 0 (`drawing.insert`) failed, so nothing was run: "), "{}", reported.message);
        assert!(reported.message.contains("`kind` is one of `shape`, `textBox`"), "{}", reported.message);
        let value = named(KitToolError::new(ErrorCode::Batch(BatchErrorCode::InvalidValue), "`fill`: not a colour"));
        let reported = earlier_step_failed(value, "operation", 3, "set").unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!((reported.code, reported.index), (ErrorCode::Batch(BatchErrorCode::InvalidValue), Some(3)));
        assert!(earlier_step_failed(named(KitToolError::new(ErrorCode::UnknownCommand, "no command `x`")), "step", 1, "x").is_ok());
        // A step that fails on what it finds in the document stays a premise conflict, even when
        // the kit names the step: the document may have changed under it.
        assert!(earlier_step_failed(named(KitToolError::new(ErrorCode::NOT_FOUND, "no object `a`")), "step", 1, "x").is_err());
        assert!(earlier_step_failed(named(KitToolError::new(ErrorCode::Failed, "the command failed")), "step", 1, "x").is_err());
        for planning in ["premise planning limit exceeded", "premise plan unavailable", "plan limit", "token required", "steps required"] {
            assert!(earlier_step_failed(KitToolError::invalid(planning), "step", 0, "x").is_err(), "{planning}");
        }
        // Words that read like a step's error do not make one: only `data.step` does.
        assert!(earlier_step_failed(KitToolError::invalid("`kind` is one of `shape`, `textBox`, not `circle`"), "step", 0, "x").is_err());
        assert!(earlier_step_failed(KitToolError::new(ErrorCode::Failed, "the kit stopped"), "step", 0, "x").is_err());
    }

    #[test]
    fn merged_located_spans_keep_each_transition_and_bound_the_answer() {
        let mut change = json!({"id":"A","fields":["body"],"edits":[{"field":"body","before":"old","after":"middle","span":{"offset":10,"removed":"a","inserted":"b"}}]});
        let next = json!({"id":"A","fields":["body"],"edits":[{"field":"body","before":"middle","after":"new","span":{"offset":50,"removed":"c","inserted":"d"}}]});
        merge_change(&mut change, &next);
        assert!(change["edits"][0].get("span").is_none());
        assert_eq!(change["edits"][0]["spans"][0]["offset"], 10);
        assert_eq!(change["edits"][0]["spans"][1]["offset"], 50);
        let mut set = json!({"changed":[change]});
        set["changed"][0]["edits"][0]["spans"] = json!([{"inserted":"x".repeat(65_537)}]);
        receipts::unrecorded(&mut set);
        assert!(set["changed"][0]["edits"][0].get("spans").is_none());
        assert_eq!(set["changed"][0]["edits"][0]["spansTruncated"], true);
    }

    fn edit(removed: &[usize], added: &[usize]) -> ListEdit {
        ListEdit { removed: removed.iter().copied().collect(), added: added.iter().copied().collect() }
    }

    #[test]
    fn an_index_is_followed_through_what_an_entry_put_in_and_took_out() {
        // [a b c d]: b deleted, x inserted at 0 → [x a c d].
        let change = edit(&[1], &[0]);
        assert_eq!(change.forward(0), Some(1), "a");
        assert_eq!(change.forward(1), None, "b is gone");
        assert_eq!(change.forward(2), Some(2), "c");
        assert_eq!(change.backward(3), Some(3), "d");
        assert_eq!(change.backward(0), None, "x is new");
        // [a b c]: c moved to the front → [c a b].
        let moved = edit(&[2], &[0]);
        assert_eq!(moved.forward(0), Some(1));
        assert_eq!(moved.backward(2), Some(1));
        // Appended at the end: nothing before it moved.
        assert_eq!(edit(&[], &[3]).forward(1), Some(1));
    }

    #[test]
    fn premises_name_targets_parts_and_replaced_fields() {
        let acts =
            HashMap::from([("shape.text".to_owned(), Acts::of(&json!({ "properties": { "id": { "type": "string", "x-khp-role": "targets" } } })))]);
        let steps = [
            json!({ "command": "shape.text", "params": { "id": "shape:2" }, "at": { "part": { "slideId": 7 } } }),
            json!({ "command": "x", "on": ["shape:1"] }),
        ];
        let run = Premises::of_run(&steps, Some(&json!({ "slide": 2 })), &acts, None);
        let targets = run.named_targets();
        assert_eq!(targets.keys().collect::<Vec<_>>(), ["shape:1", "shape:2"]);
        assert_eq!(targets["shape:1"], Need::all(), "a command may write any field");
        assert!(run.named.contains(&("slide".to_owned(), "7".to_owned())) && run.numbered.contains(&("slide".to_owned(), 2)));
        let batch = Premises::of_batch(
            &[
                json!({ "op": "set", "target": "shape:1", "field": "text", "value": "x" }),
                json!({ "op": "create", "type": "Shape", "in": "slide:2.shapes", "ref": "$new" }),
                json!({ "op": "set", "target": "$new", "field": "text", "value": "y" }),
            ],
            &HashMap::new(),
        );
        assert_eq!(batch.targets.keys().collect::<Vec<_>>(), ["shape:1", "slide:2"]);
        assert_eq!(batch.targets["shape:1"], Need::fields(BTreeSet::from(["text".to_owned()])));
    }

    /// Case `regressions/issue-part-named-by-params`: in the file's open editor a step can name
    /// its slide only by a parameter (`onSlide`) or by ids that name their slide (`at` and
    /// `target` are refused there), and such a step does not read the current part: a change of
    /// the person's editor state is not a premise of it.
    #[test]
    fn a_part_parameter_or_ids_naming_their_part_name_the_part() {
        let acts = HashMap::from([(
            "format.color".to_owned(),
            Acts::of(&json!({
                "properties": {
                    "ids": { "type": "array", "items": { "oneOf": [{ "type": "integer" }, { "type": "string" }] }, "x-khp-role": "targets", "x-khp-part": "ids" },
                    "onSlide": { "type": "integer", "x-khp-role": "place", "x-khp-part": "value" },
                    "color": { "type": "string" }
                },
                "x-khp-reads": ["selection", "part"]
            })),
        )]);
        let reads_part = |step: Value| Premises::of_run(&[step], None, &acts, None).state.contains("part");
        assert!(
            !reads_part(json!({ "command": "format.color", "params": { "ids": [272, 273], "onSlide": 1, "color": "#fff" } })),
            "onSlide names it"
        );
        assert!(
            !reads_part(json!({ "command": "format.color", "params": { "ids": ["shape:01a2307ae0cc728cba4a560795b02e2c"], "color": "#fff" } })),
            "tool ids name it"
        );
        assert!(
            !reads_part(json!({ "command": "format.color", "on": ["shape:01a2307ae0cc728cba4a560795b02e2c"], "params": { "color": "#fff" } })),
            "so in `on`"
        );
        assert!(reads_part(json!({ "command": "format.color", "params": { "ids": [272], "color": "#fff" } })), "a number is on the current slide");
        assert!(reads_part(json!({ "command": "format.color", "params": { "ids": ["272"], "color": "#fff" } })), "so is a numeric string");
        assert!(reads_part(json!({ "command": "format.color", "params": { "ids": [272, "shape:1"], "color": "#fff" } })), "one number among them");
        assert!(
            reads_part(json!({ "command": "format.color", "params": { "ids": [272], "onSlide": null, "color": "#fff" } })),
            "a null onSlide names none"
        );
        assert!(reads_part(json!({ "command": "format.color", "params": { "color": "#fff" } })), "the selection on the current slide");
        let plain = HashMap::from([(
            "format.color".to_owned(),
            Acts::of(&json!({ "properties": { "ids": { "type": "array", "x-khp-role": "targets" } }, "x-khp-reads": ["part"] })),
        )]);
        let step = json!({ "command": "format.color", "params": { "ids": ["shape:1"] } });
        assert!(Premises::of_run(&[step], None, &plain, None).state.contains("part"), "without `x-khp-part` ids say nothing of the part");
    }

    #[test]
    fn name_union_points_are_not_mentioned_ids() {
        let acts = HashMap::from([(
            "aim".into(),
            Acts::of(&json!({"properties":{"focus":{
                "oneOf":[{"type":"string"},{"type":"integer"},{"type":"array","items":{"type":"number"}}],
                "x-khp-name":"name","x-khp-role":"object","x-khp-types":["Node"]
            }}})),
        )]);
        let run = Premises::of_run(&[json!({"command":"aim","params":{"focus":[1,2,3]}})], None, &acts, None);
        assert!(run.mentioned.is_empty(), "coordinates are not ids: {run:?}");
    }

    #[test]
    fn a_kits_declared_part_nouns_and_a_batchs_command_targets_are_premises() {
        let steps = [json!({ "command": "clip.trim", "at": { "part": { "sequence": "s2" } } })];
        let run = Premises::of_run(&steps, Some(&json!({ "slide": 2 })), &HashMap::new(), Some(&["sequence"]));
        assert!(run.named.contains(&("sequence".to_owned(), "s2".to_owned())), "{run:?}");
        assert!(run.numbered.is_empty(), "a kit that declares its nouns takes no slide numbers: {run:?}");
        let acts =
            HashMap::from([("shape.color".to_owned(), Acts::of(&json!({ "properties": { "id": { "type": "string", "x-khp-role": "targets" } } })))]);
        let batch = Premises::of_batch(
            &[
                json!({ "op": "command", "id": "shape.color", "params": { "id": "shape:7/1", "color": "red" } }),
                json!({ "op": "command", "id": "shape.color", "params": { "id": "$new" } }),
                json!({ "op": "command", "id": "unlisted", "params": { "id": "shape:9/1" } }),
            ],
            &acts,
        );
        assert_eq!(batch.named_targets().keys().collect::<Vec<_>>(), ["shape:7/1"]);
        assert_eq!(batch.named_targets()["shape:7/1"], Need::all(), "a command may write any field");
    }

    /// A kit's declared part noun names a part by the id the kit lists: its type is the one whose
    /// tool id has the `<noun>:` prefix, else the type named as the noun, with the id as it is
    /// (regressions/issue-declared-part-noun).
    #[test]
    fn a_declared_part_noun_finds_its_type_without_a_prefixed_tool_id() {
        let described = Described(Some(json!({ "root": "Book", "types": {
            "Book": { "fields": { "sheets": { "kind": "list", "of": "Sheet" } } },
            "Sheet": { "fields": { "id": { "kind": "integer" } }, "toolId": { "field": "id" } }
        } })));
        assert_eq!(described.part_type("sheet"), Some(("Sheet".to_owned(), String::new())));
        let prefixed = Described(Some(json!({ "root": "Deck", "types": {
            "Slide": { "fields": {}, "toolId": { "field": "number", "prefix": "slide:" } }
        } })));
        assert_eq!(prefixed.part_type("slide"), Some(("Slide".to_owned(), "slide:".to_owned())));
    }

    /// Only declared reference positions mention ids; unmarked strings remain literal values.
    #[test]
    fn parameters_mention_whole_strings_one_level_deep() {
        let acts = HashMap::from([(
            "shapes.delete".to_owned(),
            Acts::of(&json!({ "properties": {
            "ids": { "type": "array", "x-khp-role": "targets" },
            "id": {"type":"string","x-khp-role":"object"},
            "to": {"type":"array","items":{"oneOf":[{"type":"string","x-khp-role":"object"},{"type":"object","properties":{"at":{"type":"string","x-khp-role":"object"}}}]}},
            "anchor":{"type":"object","properties":{"shape":{"type":"string","x-khp-role":"object"}}}
        } })),
        )]);
        let steps = [json!({ "command": "shapes.delete", "params": {
            "ids": ["shape:1"], "id": "shape:2", "to": ["shape:3", { "at": "shape:4", "deep": { "id": "shape:5" } }],
            "anchor": { "shape": "shape:6", "list": ["shape:7"] }, "n": 3, "text": "two words"
        } })];
        let run = Premises::of_run(&steps, None, &acts, None);
        assert_eq!(run.named_targets().keys().collect::<Vec<_>>(), ["shape:1"]);
        assert_eq!(run.mentioned.iter().collect::<Vec<_>>(), ["shape:2", "shape:3", "shape:4", "shape:6"]);
        let batch = Premises::of_batch(
            &[
                json!({ "op": "set", "target": "shape:1", "field": "start", "value": "shape:8" }),
                json!({ "op": "create", "type": "Shape", "in": "slide:2.shapes", "fields": { "end": "shape:9", "text": "$new" } }),
            ],
            &HashMap::new(),
        );
        assert_eq!(batch.mentioned.iter().collect::<Vec<_>>(), ["shape:8", "shape:9"]);
    }

    /// a step names what it acts on by a place when its command reads the time and the
    /// step gives `at.time`, or it gives a parameter the command marks as a place, and names no
    /// ids; a place parameter is no object a step mentions; a target only position-independent
    /// commands act on is independent.
    #[test]
    fn a_step_by_place_is_a_premise_and_a_place_parameter_names_no_object() {
        let acts = HashMap::from([
            (
                "timeline.razor".to_owned(),
                Acts::of(&json!({ "x-khp-reads": ["time"], "properties": { "track": { "type": "string", "x-khp-role": "place" } } })),
            ),
            (
                "clip.opacity".to_owned(),
                Acts::of(&json!({ "x-khp-position": "independent", "properties": { "clip": { "type": "integer", "x-khp-role": "targets" } } })),
            ),
            ("clip.trim".to_owned(), Acts::of(&json!({ "properties": { "clip": { "type": "integer", "x-khp-role": "targets" } } }))),
        ]);
        let steps = [
            json!({ "command": "timeline.razor", "params": { "track": "V1" }, "at": { "time": 2.5 } }),
            json!({ "command": "timeline.razor", "on": [5], "at": { "time": 2.5 } }),
            json!({ "command": "timeline.razor" }),
            json!({ "command": "clip.opacity", "on": [3] }),
            json!({ "command": "clip.opacity", "params": { "clip": 4 } }),
            json!({ "command": "clip.trim", "params": { "clip": 4 } }),
        ];
        let run = Premises::of_run(&steps, None, &acts, Some(&["sequence"]));
        // the step by id (`on: [5]`) at a time is checked at its time too.
        assert_eq!(run.places.len(), 2, "{run:?}");
        assert_eq!(run.places[0].named, json!({ "track": "V1", "time": 2.5 }));
        assert_eq!((run.places[1].step, run.places[1].named.clone()), (1, json!({ "time": 2.5 })));
        assert!(run.mentioned.is_empty(), "a track is a place, not an object: {run:?}");
        let targets = run.named_targets();
        assert!(targets["3"] == Need::of_command(true) && targets["4"] == Need::all(), "{run:?}");
    }

    /// a step naming no object addresses its part (a part step), unless it gives `on`,
    /// its targets or a place; a target in the command's index spelling is a place.
    #[test]
    fn a_step_naming_no_object_acts_on_its_part_and_an_index_spelling_is_a_place() {
        let mut acts = HashMap::new();
        acts.insert("comp.marker".to_owned(), Acts::of(&json!({ "properties": { "at": { "type": "number" }, "comment": { "type": "string" } } })));
        acts.insert(
            "prop.set".to_owned(),
            Acts::of(
                &json!({ "properties": { "layer": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "x-khp-role": "targets", "x-khp-index": "#" } } }),
            ),
        );
        let nouns: Option<&[&str]> = Some(&["comp"]);
        let steps = [
            json!({ "command": "comp.marker", "params": { "at": 2, "comment": "x" }, "at": { "part": { "comp": 5 } } }),
            json!({ "command": "prop.set", "params": { "layer": "#3" }, "at": { "part": { "comp": 5 } } }),
            json!({ "command": "prop.set", "params": { "layer": 9 }, "at": { "part": { "comp": 5 } } }),
        ];
        let premises = Premises::of_run(&steps, None, &acts, nouns);
        assert_eq!(premises.part_steps.len(), 1, "{premises:?}");
        assert_eq!(premises.part_steps[0].part, PartRef::Named("comp".into(), "5".into()));
        assert_eq!(premises.part_steps[0].mentioned, BTreeSet::new());
        assert_eq!(premises.places.len(), 1);
        assert_eq!((premises.places[0].indexes.clone(), premises.places[0].named["layer"].clone()), (vec![2], json!("#3")));
        let targets = premises.named_targets();
        assert!(targets.contains_key("9") && !targets.contains_key("#3"), "{premises:?}");
        let described = Described(Some(json!({ "root": "P", "types": {
            "Item": { "fields": { "comp": { "kind": "ref", "of": "Comp", "owns": true } } },
            "Comp": { "fields": { "attrs": { "kind": "map" }, "layers": { "kind": "list", "of": "Layer" } } }
        } })));
        assert!(described.holds_objects("Item", "comp.layers"));
        assert!(!described.holds_objects("Item", "comp.attrs") && !described.holds_objects("Item", "comp.layers.2"));
    }

    /// a layer that holds only its property nodes (no type with tool ids below
    /// it) has no other layer's change inside it, so the guard reads none of its subtree; an item
    /// that owns a comp of layers may.
    #[test]
    fn a_type_holding_no_tool_ids_needs_no_walk() {
        let described = Described(Some(json!({ "root": "Project", "types": {
            "Project": { "fields": { "items": { "kind": "list", "of": "Item" } } },
            "Item": { "fields": { "comp": { "kind": "ref", "of": "Comp", "owns": true } }, "toolId": { "field": "id" } },
            "Comp": { "fields": { "layers": { "kind": "list", "of": "Layer" } } },
            "Layer": { "fields": { "props": { "kind": "ref", "of": "Node", "owns": true }, "source": { "kind": "ref", "of": "Item" } }, "toolId": { "field": "id" } },
            "Node": { "fields": { "children": { "kind": "list", "of": "Node" }, "keys": { "kind": "list", "of": "Key" } } },
            "Key": { "fields": { "time": { "kind": "string" } } }
        } })));
        assert!(!described.may_hold_tool_ids("Layer"));
        assert!(described.may_hold_tool_ids("Item") && described.may_hold_tool_ids("Project"));
        assert!(Described(None).may_hold_tool_ids("Layer"), "without a description, anything may");
    }

    /// A document of its objects' types and fields, for the walks through what objects hold; the ids
    /// each read asked for are kept.
    struct Fake {
        objects: HashMap<String, Value>,
        reads: std::sync::Mutex<Vec<String>>,
        answers: bool,
    }

    impl Fake {
        fn new(objects: impl IntoIterator<Item = (String, Value)>) -> Self {
            Self { objects: objects.into_iter().collect(), reads: std::sync::Mutex::default(), answers: true }
        }

        fn reads(&self) -> Vec<String> {
            std::mem::take(&mut *self.reads.lock().unwrap())
        }
    }

    impl Objects for Fake {
        async fn read(&self, ids: &[&str]) -> Result<Vec<Option<Value>>, Unread> {
            if !self.answers {
                return Err(Unread::Unanswered);
            }
            self.reads.lock().unwrap().extend(ids.iter().map(|id| (*id).to_owned()));
            Ok(ids.iter().map(|id| self.objects.get(*id).cloned()).collect())
        }
    }

    /// A slide of groups of shapes with text: the type a change names decides what is read.
    fn slide_schema() -> Described {
        Described(Some(json!({ "root": "Deck", "types": {
            "Deck": { "fields": { "slides": { "kind": "list", "of": "Slide" } } },
            "Slide": { "fields": { "groups": { "kind": "list", "of": "Group" }, "note": { "kind": "ref", "of": "Text", "owns": true } }, "toolId": { "field": "id" } },
            "Group": { "fields": { "shapes": { "kind": "list", "of": "Shape" } }, "toolId": { "field": "id" } },
            "Shape": { "fields": { "body": { "kind": "ref", "of": "Text", "owns": true } }, "toolId": { "field": "id" } },
            "Text": { "fields": { "text": { "kind": "string" } } }
        } })))
    }

    /// Slide `s` with `groups` groups (`g0`…), each of three shapes (`g0s0`…) with a body (`g0s0b`).
    fn slide_of(groups: usize) -> Fake {
        let mut objects = vec![(
            "s".to_owned(),
            json!({ "id": "s", "type": "Slide", "fields": { "groups": (0..groups).map(|group| format!("g{group}")).collect::<Vec<_>>(), "note": "n" } }),
        )];
        objects.push(("n".into(), json!({ "id": "n", "type": "Text", "fields": { "text": "" } })));
        for group in 0..groups {
            let shapes: Vec<String> = (0..3).map(|shape| format!("g{group}s{shape}")).collect();
            for shape in &shapes {
                objects.push((shape.clone(), json!({ "id": shape, "type": "Shape", "fields": { "body": format!("{shape}b") } })));
                objects.push((format!("{shape}b"), json!({ "id": format!("{shape}b"), "type": "Text", "fields": { "text": "x" } })));
            }
            objects.push((format!("g{group}"), json!({ "id": format!("g{group}"), "type": "Group", "fields": { "shapes": shapes } })));
        }
        Fake::new(objects)
    }

    fn sought(described: &Described, ids: &[&str], types: Option<&[&str]>) -> Sought {
        let types = types.map(|types| types.iter().map(|ty| (*ty).to_owned()).collect::<BTreeSet<_>>());
        Sought::new(described, ids.iter().map(|id| (*id).to_owned()).collect(), types.as_ref())
    }

    /// An object held at any depth is found at its path however many objects are before it, and
    /// only objects whose type may hold one like it are read.
    #[tokio::test]
    async fn what_an_object_holds_is_read_whole_and_only_where_it_may_be() {
        let (described, slide) = (slide_schema(), slide_of(1_500));
        let mut budget = HELD_BUDGET;
        let held = held_by(&slide, &described, "s", &sought(&described, &["g1499s2", "elsewhere"], Some(&["Shape"])), &mut budget).await;
        assert_eq!(held.at, HashMap::from([("g1499s2".to_owned(), "groups.1499.shapes.2".to_owned())]));
        assert_eq!(held.unread, None);
        let reads = slide.reads();
        assert_eq!(reads.len(), 1_501, "the slide and its groups; no shape, no text");
        assert!(reads.iter().all(|id| id == "s" || id.starts_with('g') && !id.contains('s')), "{:?}", &reads[..5]);
        assert_eq!(budget, HELD_BUDGET - 1_501);

        // A text may be under every object: every shape is read, no text (it holds nothing).
        let held = held_by(&slide, &described, "s", &sought(&described, &["g7s1b", "n"], Some(&["Text"])), &mut budget).await;
        assert_eq!(held.at.get("g7s1b").map(String::as_str), Some("groups.7.shapes.1.body"));
        assert_eq!(held.at.get("n").map(String::as_str), Some("note"));
        assert_eq!(slide.reads().len(), 1 + 1_500 + 4_500);

        // A type that is not known: everything is read.
        held_by(&slide, &described, "s", &sought(&described, &["g7s1b"], None), &mut budget).await;
        assert_eq!(slide.reads().len(), slide.objects.len());
    }

    /// A walk that stops before its end says so: the reads it had are used up, or the kit did not
    /// answer. The refusal tells the agent to inspect again.
    #[tokio::test]
    async fn a_walk_cut_short_is_no_proof_that_nothing_is_inside() {
        let (described, mut slide) = (slide_schema(), slide_of(1_500));
        let shapes = sought(&described, &["g1499s2"], Some(&["Shape"]));
        let mut budget = 200;
        let held = held_by(&slide, &described, "s", &shapes, &mut budget).await;
        assert!(held.at.is_empty() && held.unread == Some(Unread::TooMany), "{:?}", held.unread);
        // The next walk of the same write has what is left: none, and it says so too.
        budget = 0;
        assert_eq!(held_by(&slide, &described, "s", &shapes, &mut budget).await.unread, Some(Unread::TooMany));
        // Exactly enough is enough.
        budget = 1_501;
        let held = held_by(&slide, &described, "s", &shapes, &mut budget).await;
        assert!(held.at.contains_key("g1499s2") && held.unread.is_none() && budget == 0);

        slide.answers = false;
        budget = HELD_BUDGET;
        assert_eq!(held_by(&slide, &described, "s", &shapes, &mut budget).await.unread, Some(Unread::Unanswered));

        for unread in [Unread::TooMany, Unread::Unanswered] {
            let conflict = unread.conflict(Some("s".into()), None);
            assert_eq!((conflict.reason, conflict.id.as_deref()), ("unknown", Some("s")));
            assert!(conflict.explanation().contains("inspect again"), "{}", conflict.explanation());
        }
    }

    /// A node's siblings are read from the tree that holds it, wherever in the document that tree
    /// is and however many objects are before it; a search cut short says so.
    #[tokio::test]
    async fn a_tree_is_found_among_any_number_of_objects() {
        let described = Described(Some(json!({ "root": "Project", "types": {
            "Project": { "fields": { "scenes": { "kind": "list", "of": "Scene" }, "files": { "kind": "list", "of": "File" } } },
            "Scene": { "fields": { "layers": { "kind": "tree", "of": "Layer" } } },
            "File": { "fields": {} },
            "Layer": { "fields": { "name": { "kind": "string" } }, "toolId": { "field": "id" } }
        } })));
        let ids = |prefix: &str| (0..900).map(|at| format!("{prefix}{at}")).collect::<Vec<_>>();
        let mut objects =
            vec![("root".to_owned(), json!({ "id": "project", "type": "Project", "fields": { "files": ids("file"), "scenes": ids("scene") } }))];
        objects.extend(ids("file").into_iter().map(|id| (id.clone(), json!({ "id": id, "type": "File", "fields": {} }))));
        for (at, id) in ids("scene").into_iter().enumerate() {
            let layers = json!([{ "object": format!("{at}a"), "parent": null }, { "object": format!("{at}b"), "parent": format!("{at}a") }, { "object": format!("{at}c"), "parent": format!("{at}a") }]);
            objects.push((id.clone(), json!({ "id": id, "type": "Scene", "fields": { "layers": layers } })));
        }
        let project = Fake::new(objects);
        let children = |of: &str| (of.to_owned(), "layers".to_owned());
        let mut budget = HELD_BUDGET;
        let read = tree_items(&project, &described, &children("899a"), &mut budget).await;
        assert_eq!(read, Ok(Some(vec!["899b".to_owned(), "899c".to_owned()])));
        assert!(project.reads().iter().all(|id| !id.starts_with("file")), "a file holds no tree");
        assert_eq!(tree_items(&project, &described, &children("scene450"), &mut budget).await, Ok(Some(vec!["450a".to_owned()])));
        assert_eq!(tree_items(&project, &described, &children("gone"), &mut budget).await, Ok(None));
        budget = 200;
        assert_eq!(tree_items(&project, &described, &children("899a"), &mut budget).await, Err(Unread::TooMany));
    }

    /// ids at members a parameter's schema marks below its top level are read at any
    /// depth (such as `rules[].target`), whole numbers too; a typed parameter's values
    /// carry their types; a target taking names keeps its strings as possible names.
    #[test]
    fn nested_marked_members_typed_values_and_names_are_premises() {
        let schema = json!({ "properties": {
            "node": { "oneOf": [{ "type": "integer" }, { "type": "string" }], "x-khp-role": "targets", "x-khp-name": "name" },
            "boids": { "type": "object", "properties": { "rules": { "type": "array", "items": { "type": "object", "properties": {
                "target": { "type": "integer", "x-khp-role": "object", "x-khp-types": ["Node"] }, "weight": { "type": "integer" }
            } } } } },
            "material": { "type": "integer", "x-khp-role": "object", "x-khp-types": ["Material"] }
        } });
        let acts = HashMap::from([("particle.set".to_owned(), Acts::of(&schema))]);
        let steps = [json!({ "command": "particle.set", "params": {
            "node": "Emitter", "material": 4, "boids": { "rules": [{ "target": 7, "weight": 3 }, { "target": 8, "weight": 9 }] }
        } })];
        let run = Premises::of_run(&steps, None, &acts, None);
        assert_eq!(run.mentioned.iter().collect::<Vec<_>>(), ["4", "7", "8"], "a weight is no id: {run:?}");
        assert_eq!(run.typed.get("4"), Some(&vec!["Material".to_owned()]));
        assert_eq!(run.steps[0].names, vec![("Emitter".to_owned(), "name".to_owned(), None)]);
    }

    /// A premise in the kit's words
    /// (`transform/rotation`) is not touched by a change of a map key of the object's own field
    /// (`attrs.stretch`, a time stretch), which no word of the kit's names; a change inside its
    /// property tree without words still is (it may be that property).
    #[test]
    fn a_premise_in_the_kits_words_is_not_touched_by_a_map_key() {
        let described = Described(Some(json!({ "root": "P", "types": {
            "Layer": { "fields": { "attrs": { "kind": "map" }, "props": { "kind": "ref", "of": "Node", "owns": true }, "outPoint": { "kind": "string", "position": true } } },
            "Node": { "fields": { "children": { "kind": "list", "of": "Node" } }, "pathName": "meta.match" }
        } })));
        let wanted = BTreeSet::from(["transform/rotation".to_owned()]);
        let held = |field: &str| described.leads_into_held("Layer", field);
        let skip = |field: &str| described.position("Layer", field);
        let stretch =
            json!({ "type": "Layer", "fields": ["attrs.stretch", "outPoint"], "edits": [{ "field": "attrs.stretch", "before": 100, "after": 200 }] });
        assert!(!touches_any(&stretch, &wanted, &skip, &held), "a stretch is no change of the rotation");
        let inside = json!({ "type": "Layer", "fields": ["props.children.2.value"], "edits": [] });
        assert!(touches_any(&inside, &wanted, &skip, &held), "a change in the tree without words may be the rotation");
    }

    #[test]
    fn nested_position_and_field_premises_match_segments_in_both_directions() {
        let need = Need::of_premise(&json!({ "positions": ["frame.transform"] }));
        for path in ["frame.transform", "frame.transform.4", "frame"] {
            assert!(need.position(path), "position {path}");
        }
        assert!(!need.position("frame.transformOrigin"));
        for wanted in ["frame.transform", "~geometry.bounds"] {
            let fields = BTreeSet::from([wanted.to_owned()]);
            for path in [wanted.to_owned(), format!("{wanted}.4"), root_field(wanted).to_owned()] {
                assert!(touches_any(&json!({ "fields": [path] }), &fields, &|_| false, &|_| false), "{wanted}: {path}");
            }
            assert!(!touches_any(&json!({ "fields": [format!("{wanted}Origin")] }), &fields, &|_| false, &|_| false));
        }
    }

    /// The comparison of two reads (the guard's `others`, `diff_read_again`) reads the schema
    /// from `model.describe` with each field's `bookkeeping` flag (KitModel M4d): a stamp alone
    /// is no change, and beside a real edit only the edit is reported.
    #[test]
    fn a_comparison_of_two_reads_leaves_bookkeeping_fields_out() {
        let described = json!({ "kit": "kit.k", "schemaVersion": 1, "root": "Doc", "types": {
            "Doc": { "fields": { "items": { "kind": "list", "of": "Item" } } },
            "Item": { "fields": {
                "name": { "kind": "string" },
                "updatedAt": { "kind": "string", "optional": true, "readOnly": true, "bookkeeping": true }
            } }
        } });
        let schema = crate::drafts::schema_of(&described).unwrap_or_else(|error| panic!("{error}"));
        assert!(schema.is_bookkeeping("Item", "updatedAt"), "the schema read from model.describe keeps the flag");
        let read = |name: &str, at: &str| -> Map<String, Value> {
            serde_json::from_value(json!({
                "d": { "$type": "Doc", "items": ["i"] },
                "i": { "$type": "Item", "name": name, "updatedAt": at }
            }))
            .unwrap_or_else(|error| panic!("{error}"))
        };
        let stamped = compared_described(Some(&described), read("a", "1"), read("a", "2"));
        for list in LISTS {
            assert!(stamped[list].as_array().is_none_or(Vec::is_empty), "a stamp alone is no change: {stamped}");
        }
        let edited = compared_described(Some(&described), read("a", "1"), read("b", "2"));
        let changed = edited["changed"].as_array().cloned().unwrap_or_default();
        assert_eq!(changed.len(), 1, "{edited}");
        assert_eq!(changed[0]["fields"], json!(["name"]), "{edited}");
        assert!(changed[0]["edits"].as_array().into_iter().flatten().all(|edit| edit["field"] == "name"), "{edited}");
    }

    #[test]
    fn a_change_inside_a_replaced_field_touches_it() {
        assert!(overlaps("body", "body") && overlaps("body.paragraphs.0.text", "body"));
        assert!(!overlaps("bodyColor", "body") && !overlaps("color", "body"));
        // a change of what holds a wanted path touches it too.
        assert!(overlaps("effects", "effects.1.params"));
    }

    #[test]
    fn nested_text_offsets_require_complete_prefix_history() {
        let range = TextRange { owner: "paragraph".into(), paths: vec![("paragraph".into(), "text".into())], from: 4, to: 4 };
        let entries = [
            Entry {
                seq: 1,
                author: "other".into(),
                changes: Some(
                    json!({"changed":[{"id":"paragraph","fields":["text"],"edits":[{"field":"text","before":"abcdefghij","after":"Xabcdefghij"}]}]}),
                ),
            },
            Entry { seq: 2, author: "me".into(), changes: None },
        ];
        assert_eq!(text_range_reason(&range, &entries, "me"), Some("unknown"));
    }

    #[test]
    fn others_changes_merge_into_one_set() {
        let entry = |author: &str, changes: Value| Entry { seq: 1, author: author.to_owned(), changes: Some(changes) };
        let first = entry(
            "b",
            json!({ "created": [{ "id": "n" }], "changed": [{ "id": "a", "fields": ["x"], "edits": [{ "field": "x", "before": 1, "after": 2 }] }], "moved": [], "deleted": [] }),
        );
        let second = entry(
            "outside",
            json!({ "created": [], "changed": [{ "id": "a", "fields": ["x", "y"], "edits": [{ "field": "x", "before": 2, "after": 3 }] }], "moved": [], "deleted": [{ "id": "n" }] }),
        );
        let merged = merged_set(&[&first, &second]);
        assert_eq!(merged["created"], json!([]), "created and deleted again: neither");
        assert_eq!(merged["deleted"], json!([]));
        assert_eq!(merged["changed"][0]["fields"], json!(["x", "y"]));
        assert_eq!(merged["changed"][0]["edits"][0], json!({ "field": "x", "before": 1, "after": 3 }));
        assert_eq!(merged["by"], json!(["b", "outside"]));
    }
}
