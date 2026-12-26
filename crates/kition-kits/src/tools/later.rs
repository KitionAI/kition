// Copied from kition-sdk crates/kition-kits/src/tools/later.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What else is wrong in a run that failed at one of its steps.
//!
//! A run stops at its first failing step and the document is put back, so the steps after it are
//! never tried: an agent that wrote one mistake in three of them found them one call at a time.
//! The kit tries the call's steps again on a copy (`context.plan`), without the one that failed,
//! and the errors of later steps are told with the first (`alsoWrong`).
//!
//! Only an error that is the later step's own is told. A step left out (the one that failed, one
//! that names an object by `"$name"`) may be what a later step needs: one that names an object the
//! step left out names too is not judged, and nothing is once a step that names no object is left out.
use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value, json};

use super::context::{self, Acts, Planned};
use super::errors::{ErrorCode, KitToolError};
use super::guard::{self, Reader};
use super::{files, refuse_files, step_failed};
use crate::manager::{Caller, DocumentView, KitDefinition, KitManager};

/// The most errors told beside the first, each found by one more try.
const TOLD: usize = 8;
/// The most tries: each runs the steps from the start.
const TRIES: usize = 16;

/// `error`, a run's failure, with what is wrong in the steps after the failing one. `view` is the
/// document the kit holds, as it was before the call.
pub(super) async fn with_later_errors(
    kits: &KitManager,
    kit: &KitDefinition,
    view: &DocumentView,
    path: &str,
    steps: &[Value],
    target: Option<&Value>,
    mut error: KitToolError,
) -> KitToolError {
    let Some(first) = error.index.filter(|index| index + 1 < steps.len() && own(error.code)) else { return error };
    let kept = error.output.as_ref().is_some_and(|output| output["completed"].as_array().is_some_and(|done| !done.is_empty()));
    if kept {
        return error;
    }
    let acts = kits.commands(Caller::Agent, view.kit_id, Some(&view.document_id), None).await;
    let Ok(acts) = acts.map(|list| context::with_id_forms(context::acts_by_id(&list), kits.described(view.kit_id).as_ref())) else { return error };
    let found = later_errors(kits, kit, view, path, steps, target, &acts, first).await;
    if found.is_empty() {
        return error;
    }
    let told: Vec<String> = found.iter().map(|(_, message)| message.trim_end_matches('.').to_owned()).collect();
    error.message.push_str(&format!(" Also wrong in this call: {}. Correct them all before you run it again.", told.join("; ")));
    let output = error.output.get_or_insert_with(|| json!({}));
    if let Some(output) = output.as_object_mut() {
        output.insert("alsoWrong".into(), found.into_iter().map(|(index, message)| json!({ "index": index, "message": message })).collect());
    }
    error
}

/// Whether an error is of the step itself, not of the kit, the file or what others did.
fn own(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::InvalidParams | ErrorCode::UnknownCommand | ErrorCode::Unsupported) || code == ErrorCode::COMMAND_FAILED
}

/// The objects a step names, in `on` or anywhere in its parameters (`para:1A2B3C4D`).
fn named(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            let id = text.split_once(':').is_some_and(|(kind, rest)| {
                !kind.is_empty()
                    && kind.chars().all(|c| c.is_ascii_alphabetic())
                    && !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
            });
            if id {
                found.insert(text.clone());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| named(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| named(field, found)),
        _ => {}
    }
}

fn names_of(step: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    named(&step["on"], &mut found);
    named(&step["params"], &mut found);
    found
}

/// What the steps left out of the try may have changed.
#[derive(Default)]
struct LeftOut {
    objects: BTreeSet<String>,
    anything: bool,
}

impl LeftOut {
    fn add(&mut self, step: &Value) {
        let names = names_of(step);
        self.anything |= names.is_empty();
        self.objects.extend(names);
    }

    /// Whether an error of `step` cannot come from a step left out.
    fn spares(&self, step: &Value) -> bool {
        let names = names_of(step);
        !self.anything && !names.is_empty() && names.is_disjoint(&self.objects)
    }
}

#[allow(clippy::too_many_arguments)]
async fn later_errors(
    kits: &KitManager,
    kit: &KitDefinition,
    view: &DocumentView,
    path: &str,
    steps: &[Value],
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
    first: usize,
) -> Vec<(usize, String)> {
    let mut out = LeftOut::default();
    let mut found = Vec::new();
    let mut tried: Vec<(usize, Value)> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        if index == first || context::names_steps(std::slice::from_ref(step)) {
            out.add(step);
            continue;
        }
        match planned(kits, kit, path, step, target, acts) {
            Ok(planned) => tried.push((index, planned)),
            Err(error) => {
                if index > first && out.spares(step) && own(error.code) {
                    found.push((index, said(index, step, error)));
                }
                out.add(step);
            }
        }
    }
    // Each try runs the steps from the start, without those that failed before.
    let mut tries = 0;
    while !out.anything && tries < TRIES && found.len() < TOLD && tried.last().is_some_and(|(index, _)| *index > first) {
        tries += 1;
        let sent: Vec<&Value> = tried.iter().map(|(_, step)| step).collect();
        let params = Map::from_iter([("action".into(), json!("begin")), ("step".into(), json!(sent.len())), ("steps".into(), json!(sent))]);
        let error = match Reader::Kit(view).context(kits, "plan", params).await {
            Ok(plan) => {
                let token = plan.as_ref().and_then(|plan| plan["token"].as_str()).map(str::to_owned);
                guard::end_plan(kits, Reader::Kit(view), token).await;
                break;
            }
            Err(error) => error,
        };
        let Some(at) = error.step.filter(|at| *at < tried.len()) else { break };
        let (index, _) = tried.remove(at);
        let step = &steps[index];
        // A step before the one that failed ran in the call: this copy is not that document.
        if index < first {
            break;
        }
        if out.spares(step) && own(error.code) {
            found.push((index, said(index, step, error)));
        }
        out.add(step);
    }
    found.sort_by_key(|(index, _)| *index);
    found
}

/// A step as a plan runs it, or its own refusal.
fn planned(
    kits: &KitManager,
    kit: &KitDefinition,
    path: &str,
    step: &Value,
    target: Option<&Value>,
    acts: &HashMap<String, Acts>,
) -> Result<Value, KitToolError> {
    let mut planned = context::plan_for(kit, std::slice::from_ref(step), target, acts, true)?;
    refuse_files(kits, acts, &planned)?;
    files::Placed::default().planned(kits, acts, path, &mut planned);
    let Some(Planned { command, params, set, .. }) = planned.pop() else { return Err(KitToolError::invalid("no step")) };
    Ok(json!({ "command": command, "params": params, "context": set.unwrap_or_default() }))
}

fn said(index: usize, step: &Value, error: KitToolError) -> String {
    let error = error.of_command();
    let message = error.message.strip_prefix("step 0: ").map(str::to_owned).unwrap_or(error.message.clone());
    step_failed(index, step["command"].as_str().unwrap_or_default(), KitToolError { message, ..error }).message
}
