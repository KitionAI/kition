// Copied from kition-sdk crates/kition-kits/src/tools/given.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The arguments a kit tool takes as given: a model that fills in every optional parameter of a
//! tool's schema (seen with an OpenAI Responses model on 2026-11-29: `basis: ""`, `target` with
//! every member the schema lists, `slideId: 0` beside `slide: 1`) is read as the call it means,
//! before anything else looks at the call. The tools' schemas are one for every kit (the unified
//! `kit_<action>` tools, and each kit's own, list the part and view members of all kits), so a
//! model that fills them all in sends members that belong to another kind of file.
//!
//! - **Empty is not given.** An argument, or a member of `target`, `view`, `size` or a step's
//!   `at` and `at.part`, that is `null`, a blank string, an empty list or an empty object is not
//!   given: no tool argument means anything when it is empty (`basis: ""` is no revision,
//!   `fields: []` no field list, `target: {}` no part). A step's `params` are the command's, and
//!   stay as they are, and so does its `on`: `on: []` names no object and is refused.
//! - **A part named more than one way.** A `target` (inspect, run), a run's `view` and a step's
//!   `at.part` name one part. Of a kit that declares its part nouns (`agent.parts`), the members
//!   that name parts of other kits (`slide`, `page`, `slideId`, `pageId`) are not its own and go
//!   when one of its nouns is there. Of a kit that declares none, a member at its schema's least
//!   value (`slideId: 0`, `pageId: 0`, `slide: 1`, `page: 1`) beside one that is not goes, and an
//!   id 0 goes beside a number: a filled-in default, where the other member is what the call
//!   asks for. An id beside a number (`{slide: 3, slideId: 275}`, as such a model copies both
//!   from an inspect answer, or guesses the id) stays a pair, which the tools settle with the
//!   document before they use it ([`crate::tools`] `settled`): the id when the document has a
//!   part with it (it names the same part after parts are added or moved), else the number.
//!   `slide` and `page` with the same number name the same part, and only the kit's own noun stays
//!   ([`part_noun`]). What still names two parts (two numbers, `{slide: 2, page: 3}`, or two ids)
//!   is refused as before.
//!
//! A wrong value that is not empty stays wrong: `basis: "initial"` is no revision of the
//! document (a read answers that what others did is unknown; a write is a `conflict`), and
//! `target: {slide: 9}` of a deck of 8 is refused by the kit.

use serde_json::{Map, Value};

use crate::manager::{Caller, KitDefinition, KitManager};

/// The part members of a kit that declares none: a slide or page counted from 1, or its id.
const NUMBERS: [&str; 2] = ["slide", "page"];
const IDS: [&str; 2] = ["slideId", "pageId"];

/// Whether `value` is empty: `null`, a blank string, an empty list or an empty object.
pub(crate) fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        _ => false,
    }
}

/// `members` without its empty members.
fn without_empty(members: &Map<String, Value>) -> Map<String, Value> {
    members.iter().filter(|(_, value)| !empty(value)).map(|(key, value)| (key.clone(), value.clone())).collect()
}

/// A part (`target`, `view`, `at.part`) of `kit` named one way where it was named several.
fn one_part(kit: &KitDefinition, part: &mut Map<String, Value>) {
    if let Some(nouns) = kit.agent.parts {
        if part.keys().any(|key| nouns.contains(&key.as_str())) {
            for key in NUMBERS.iter().chain(IDS.iter()).filter(|key| !nouns.contains(key)) {
                part.remove(*key);
            }
        }
        return;
    }
    let number = |part: &Map<String, Value>, key: &str| part.get(key).and_then(Value::as_u64);
    let any_number = NUMBERS.iter().any(|key| number(part, key).is_some());
    let real_id = IDS.iter().any(|key| number(part, key).is_some_and(|id| id != 0));
    let real_number = NUMBERS.iter().any(|key| number(part, key).is_some_and(|n| n > 1));
    // An id 0 beside a number, or beside an id that is not 0.
    if any_number || real_id {
        for key in IDS {
            if number(part, key) == Some(0) {
                part.remove(key);
            }
        }
    }
    // A number 1 beside a number that is not 1. A number beside an id stays: the pair is settled
    // with the document, the number being what names the part when the id names none.
    if real_number {
        for key in NUMBERS {
            if number(part, key) == Some(1) {
                part.remove(key);
            }
        }
    }
}

/// Whether a part of a kit that declares no part nouns (after [`one_part`]) gives `slide` and
/// `page` with the same number: the case [`part_noun`] settles.
fn same_number(part: &Map<String, Value>) -> bool {
    matches!((part.get("slide").and_then(Value::as_u64), part.get("page").and_then(Value::as_u64)), (Some(slide), Some(page)) if slide == page)
}

/// A `target`, `view` or `at.part` without its empty members and named one way: `None` when
/// nothing is left.
fn part_object(kit: &KitDefinition, value: &Value) -> Option<Value> {
    let Value::Object(members) = value else { return (!empty(value)).then(|| value.clone()) };
    let mut members = without_empty(members);
    one_part(kit, &mut members);
    (!members.is_empty()).then_some(Value::Object(members))
}

/// A run step with its `at` without empty members and its `at.part` named one way. Its `command`,
/// `params` and `on` stay as given: `on: []` names no object and is refused.
fn step(kit: &KitDefinition, value: &Value) -> Value {
    let Value::Object(members) = value else { return value.clone() };
    let mut members = members.clone();
    if let Some(Value::Object(at)) = members.get("at") {
        let mut at = without_empty(at);
        match at.get("part").and_then(|part| part_object(kit, part)) {
            Some(part) => {
                at.insert("part".into(), part);
            }
            None => {
                at.remove("part");
            }
        }
        if at.is_empty() {
            members.remove("at");
        } else {
            members.insert("at".into(), Value::Object(at));
        }
    }
    Value::Object(members)
}

/// The call's arguments as given (the rules above), but for `slide` and `page` both with the same
/// number, which [`arguments`] settles with the kit.
pub(crate) fn given(kit: &KitDefinition, input: &Value) -> Value {
    let Value::Object(members) = input else { return input.clone() };
    let mut out = Map::new();
    for (key, value) in members {
        let value = match key.as_str() {
            "target" | "view" => {
                let mut view = part_object(kit, value);
                // Some clients fill every optional timeline member. A valid interval and a
                // multi-frame count specify a sheet. A single-frame count specifies the time.
                if kit.id == "kit.motion"
                    && let Some(target) = view.as_mut().and_then(Value::as_object_mut)
                    && target.get("time").is_some_and(Value::is_number)
                    && target.get("range").and_then(Value::as_array).is_some_and(|bounds| bounds.len() == 2 && bounds.iter().all(Value::is_number))
                    && let Some(frames) = target.get("frames").and_then(Value::as_u64)
                    && frames > 0
                {
                    if frames == 1 {
                        target.remove("range");
                        target.remove("frames");
                    } else {
                        target.remove("time");
                    }
                }
                view
            }
            "size" => value.as_object().map(without_empty).filter(|size| !size.is_empty()).map(Value::Object),
            "steps" => value.as_array().filter(|steps| !steps.is_empty()).map(|steps| Value::Array(steps.iter().map(|one| step(kit, one)).collect())),
            _ => (!empty(value)).then(|| value.clone()),
        };
        if let Some(value) = value {
            out.insert(key.clone(), value);
        }
    }
    Value::Object(out)
}

/// The part noun the kit takes of `slide` and `page`: `page` when it goes to a page with `page.go`
/// and has no `slide.go`, else `slide`. Asked of the kit only for a part named both ways.
pub(crate) async fn part_noun(kits: &KitManager, kit: &KitDefinition) -> &'static str {
    let Ok(listed) = kits.commands(Caller::Agent, kit.id, None, None).await else { return "slide" };
    let has = |id: &str| listed.iter().any(|command| command.id == id);
    if has("page.go") && !has("slide.go") { "page" } else { "slide" }
}

/// [`given`], with a part named `slide` and `page` with the same number named by the kit's own
/// noun ([`part_noun`]).
pub(crate) async fn arguments(kits: &KitManager, kit: &KitDefinition, input: &Value) -> Value {
    let mut out = given(kit, input);
    if kit.agent.parts.is_some() {
        return out;
    }
    let mut parts: Vec<&mut Map<String, Value>> = Vec::new();
    let Value::Object(members) = &mut out else { return out };
    let (mut target, mut view, mut steps) = (None, None, None);
    for (key, value) in members.iter_mut() {
        match key.as_str() {
            "target" => target = value.as_object_mut(),
            "view" => view = value.as_object_mut(),
            "steps" => steps = value.as_array_mut(),
            _ => {}
        }
    }
    parts.extend(target);
    parts.extend(view);
    for one in steps.into_iter().flatten() {
        if let Some(part) = one.get_mut("at").and_then(|at| at.get_mut("part")).and_then(Value::as_object_mut) {
            parts.push(part);
        }
    }
    if parts.iter().any(|part| same_number(part)) {
        let other = if part_noun(kits, kit).await == "page" { "slide" } else { "page" };
        for part in parts.into_iter().filter(|part| same_number(part)) {
            part.remove(other);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kit(parts: Option<&[&str]>) -> &'static KitDefinition {
        let mut manifest = json!({
            "khp": "1.0", "id": "kit.giventest", "name": "Kition giventest", "version": "0.0.0",
            "formats": [{ "id": "giventest", "extensions": ["giventest"], "role": "edit" }],
            "agent": { "prefix": "giventest", "tools": "document" }
        });
        if let Some(parts) = parts {
            manifest["agent"]["parts"] = json!(parts);
        }
        KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
    }

    /// The `target` of the owner's session of 2026-11-29, calls 1 and 12 (empty placeholders).
    fn empty_target() -> Value {
        json!({"comp":1,"frames":1,"objectId":"","page":1,"pageId":0,"paragraphs":[],"path":"","range":"","sequence":1,"sheet":"","slide":1,"slideId":0,"time":0})
    }

    /// Calls 9 to 11 of that session (filled-in placeholders).
    fn filled_target() -> Value {
        json!({"comp":1,"frames":1,"objectId":"root","page":1,"pageId":0,"paragraphs":[0],"path":"root","range":"A1","sequence":1,"sheet":"Sheet1","slide":1,"slideId":0,"time":0})
    }

    #[test]
    fn recorded_inspect_with_empty_basis_and_target_reads_as_slide_one() {
        let recorded = json!({"basis":"","draft":false,"maxSize":1024,"path":"Kition简介.pptx","preview":false,"scale":1,"target":empty_target()});
        let given = given(kit(None), &recorded);
        assert!(given.get("basis").is_none(), "an empty basis is no basis: {given}");
        assert_eq!(given["draft"], false, "false is given");
        assert_eq!(given["target"], json!({"comp":1,"frames":1,"page":1,"sequence":1,"slide":1,"time":0}), "{given}");
    }

    #[test]
    fn recorded_filled_target_keeps_its_slide_and_drops_the_zero_ids() {
        let given = given(kit(None), &json!({"basis":"fpp1","path":"a.kslide","target":filled_target()}));
        assert_eq!(given["basis"], "fpp1", "a basis that is not empty stays, to be checked");
        let target = &given["target"];
        assert_eq!((target.get("slideId"), target.get("pageId")), (None, None), "{target}");
        assert_eq!((&target["slide"], &target["page"]), (&json!(1), &json!(1)), "the same number: the kit's noun is chosen with the kit");
        assert_eq!(target["sheet"], "Sheet1", "other members stay for the kit's view to take or leave");
    }

    #[test]
    fn an_id_beside_a_number_stays_a_pair_for_the_document_to_settle() {
        let given = given(kit(None), &json!({"target":{"slide":1,"page":1,"slideId":260,"pageId":0}}));
        assert_eq!(given["target"], json!({"slide":1,"page":1,"slideId":260}), "the kit's noun is chosen with the kit");
        let given = super::given(kit(None), &json!({"target":{"slide":3,"page":1,"slideId":0,"pageId":0}}));
        assert_eq!(given["target"], json!({"slide":3}));
    }

    #[test]
    fn the_pair_of_run_1_stays_and_two_numbers_or_ids_stay_to_be_refused() {
        let given = given(kit(None), &json!({"target":{"comp":1,"page":1,"pageId":0,"slide":3,"slideId":275,"time":0}}));
        assert_eq!(given["target"], json!({"comp":1,"slide":3,"slideId":275,"time":0}), "the session's preview target (run 1): a pair");
        let given = super::given(kit(None), &json!({"target":{"slide":2,"page":3}}));
        assert_eq!(given["target"], json!({"slide":2,"page":3}));
        let ids = super::given(kit(None), &json!({"target":{"slideId":260,"pageId":7}}));
        assert_eq!(ids["target"], json!({"slideId":260,"pageId":7}));
        let alone = super::given(kit(None), &json!({"target":{"slideId":0}}));
        assert_eq!(alone["target"], json!({"slideId":0}), "an id 0 given alone is asked for");
    }

    #[test]
    fn a_kit_with_part_nouns_drops_other_kits_parts_beside_its_own() {
        let sheet = kit(Some(&["sheet"]));
        let given = given(sheet, &json!({"target":filled_target()}));
        assert_eq!(
            given["target"],
            json!({"comp":1,"frames":1,"objectId":"root","paragraphs":[0],"path":"root","range":"A1","sequence":1,"sheet":"Sheet1","time":0})
        );
        let without = super::given(sheet, &json!({"target":{"slide":2}}));
        assert_eq!(without["target"], json!({"slide":2}), "without its own noun the call is refused as before");
    }

    #[test]
    fn steps_lose_empty_at_members_but_keep_their_params_and_on() {
        let given = given(
            kit(None),
            &json!({"steps":[{"command":"text.set","params":{"text":""},"on":[],"at":{"part":{"slide":2,"page":1,"slideId":0,"pageId":0},"time":null}},{"command":"x","at":{"part":{}}}]}),
        );
        assert_eq!(given["steps"], json!([{"command":"text.set","params":{"text":""},"on":[],"at":{"part":{"slide":2}}},{"command":"x"}]));
    }

    #[test]
    fn recorded_query_and_commands_arguments() {
        let query = given(
            kit(None),
            &json!({"basis":"fpp1","describe":false,"draft":false,"fields":[],"follow":"slides","limit":20,"objects":["root"],"path":"a.kslide"}),
        );
        assert_eq!(query, json!({"basis":"fpp1","describe":false,"draft":false,"follow":"slides","limit":20,"objects":["root"],"path":"a.kslide"}));
        let commands = given(kit(None), &json!({"cursor":"","detail":true,"limit":10,"path":"a.kslide","query":"background"}));
        assert_eq!(commands, json!({"detail":true,"limit":10,"path":"a.kslide","query":"background"}));
        let create = given(kit(None), &json!({"path":"a.pptx","size":{"height":540,"width":960}}));
        assert_eq!(create, json!({"path":"a.pptx","size":{"height":540,"width":960}}));
        let blank = given(kit(None), &json!({"path":"a.pptx","size":{"height":null,"width":""},"view":{},"target":{"objectId":""}}));
        assert_eq!(blank, json!({"path":"a.pptx"}));
    }
}
