// Copied from kition-sdk crates/kition-kit/src/session/web.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The contract 2 members of the JavaScript class, as plain functions the export macro wraps.

use kition_kdm::tool_ids::ToolIds;
use kition_kdm::{Origin, OriginKind, UndoScope, Version};
use serde_json::{Value, json};

use super::{Damage, KitModel, KitSession};
use crate::KitDocument;

/// The validation a hand-written port provides for changes authored through its KDM state.
#[doc(hidden)]
pub fn __live_receive<D: KitDocument>(doc: &D, seq: u64, bytes: &[u8]) -> kition_kdm::live_port::LiveRequest {
    let repair = doc
        .batch_settler()
        .map(|settle| -> kition_kdm::live_port::LiveRepair { Box::new(move |tx| settle(tx).map_err(kition_kdm::KdmError::Engine)) });
    kition_kdm::live_port::LiveRequest::Receive(seq, bytes.to_vec(), repair)
}

/// What a live port answered to `LiveRequest::InvalidValues`, as the diagnostics a check reports.
#[doc(hidden)]
pub fn __invalid_values(found: &[u8]) -> Result<String, String> {
    let found: kition_kdm::InvalidValues = serde_json::from_slice(found).map_err(|error| error.to_string())?;
    Ok(crate::diagnostics::report(&crate::diagnostics::invalid_values(&found)).to_string())
}

#[doc(hidden)]
pub fn __remote_axis_moves<D: KitDocument>(doc: &mut D, json: &str) -> Result<(), String> {
    let moves: Vec<crate::axis::AxisMove> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    for movement in &moves {
        movement.validate()?;
    }
    doc.remote_axis_moves(&moves);
    Ok(())
}

/// Contract-one documents can use the same export macro without a KDM state. In a contract-two
/// class its inherent import_changes and export_changes methods take precedence.
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub trait NoKdmStatePort {
    fn import_changes(&mut self, _: &[u8]) -> Result<String, wasm_bindgen::JsError> {
        Err(wasm_bindgen::JsError::new("the kit has no KDM state import"))
    }
    // A mutable fallback on WebDocument would win method lookup before the session
    // macro's shared export. A shared fallback lets either kind of inherent export win.
    fn export_changes(&self, _: &[u8]) -> Result<Vec<u8>, wasm_bindgen::JsError> {
        Err(wasm_bindgen::JsError::new("the kit has no KDM state export"))
    }
}

/// A contract 1 document whose state lives in a [`KitSession`]. Export it with
/// [`export_kit_session!`](crate::export_kit_session) after
/// [`export_kit_document!`](crate::export_kit_document); contract 1 members stay as they are.
///
/// The provided methods go through the session; override them to keep a kit's own state (a
/// revision counter) current.
pub trait KitSessionDocument: KitDocument {
    type Model: KitModel;

    fn session(&self) -> &KitSession<Self::Model>;

    fn session_mut(&mut self) -> &mut KitSession<Self::Model>;

    /// Runs a command as `origin`; contract 1's `execute` is this with the host's person.
    fn execute_as(&mut self, command: &str, params: Value, origin: &Origin) -> Result<Value, String>;

    /// Applies one remote envelope through this document's import hooks, then follows its axes.
    fn receive_live_batch(&mut self, seq: u64, batch: &super::LiveExport) -> Result<Damage, String> {
        for movement in &batch.axis_moves {
            movement.validate()?;
        }
        let request = __live_receive(self, seq, &batch.changes);
        let damage = request.through(|key| self.import_changes(key), str::to_owned)?;
        if !batch.axis_moves.is_empty() {
            self.remote_axis_moves(&batch.axis_moves);
        }
        Ok(damage)
    }

    fn import_changes(&mut self, bytes: &[u8]) -> Result<Damage, String> {
        Ok(self.session_mut().import_changes(bytes)?)
    }

    /// Takes a draft's changes into the document as one undo step of the person
    /// ([`KitSession::merge_changes`]): answers the scope the step was recorded in (the person's,
    /// also for an agent's `origin`; `None` for no step) and the damage.
    fn merge_changes(&mut self, bytes: &[u8], origin: &Origin) -> Result<(Option<UndoScope>, Damage), String> {
        Ok(self.session_mut().merge_changes(bytes, origin)?)
    }

    /// Writes the state a snapshot holds over the document as one transaction of `origin`
    /// ([`KitSession::restore_state`]).
    fn restore_state(&mut self, snapshot: &[u8], origin: &Origin) -> Result<Damage, String> {
        Ok(self.session_mut().restore_state(snapshot, origin)?)
    }

    /// Brings the comment threads in line with the comments part the host stored
    /// ([`KitSession::reconcile_comments`]).
    fn reconcile_comments(&mut self, part: &kition_kdm::comments_part::KitionComments) -> Result<Damage, String> {
        Ok(self.session_mut().reconcile_comments(part)?)
    }

    fn undo(&mut self) -> Result<(bool, Damage), String> {
        Ok(self.session_mut().undo()?)
    }

    fn redo(&mut self) -> Result<(bool, Damage), String> {
        Ok(self.session_mut().redo()?)
    }

    /// `edit.undo` in `scope` (KitModel M12a; [`super::history_scope`] reads it from the command):
    /// the person's is [`KitSessionDocument::undo`]. A kit that keeps its own state current in
    /// `undo` overrides this too.
    fn undo_in(&mut self, scope: UndoScope) -> Result<(bool, Damage), String> {
        match scope {
            UndoScope::Person => self.undo(),
            UndoScope::Agent => Ok(self.session_mut().undo_in(scope)?),
        }
    }

    /// `edit.redo` in `scope`, like [`KitSessionDocument::undo_in`].
    fn redo_in(&mut self, scope: UndoScope) -> Result<(bool, Damage), String> {
        match scope {
            UndoScope::Person => self.redo(),
            UndoScope::Agent => Ok(self.session_mut().redo_in(scope)?),
        }
    }
}

#[doc(hidden)]
pub fn __version<D: KitSessionDocument>(document: &D) -> Vec<u8> {
    document.session().version().encode()
}

/// Empty `since` bytes ask for every change.
#[doc(hidden)]
pub fn __export_changes<D: KitSessionDocument>(document: &D, since: &[u8]) -> Result<Vec<u8>, String> {
    let since = if since.is_empty() { Version::empty() } else { Version::decode(since).map_err(|error| error.to_string())? };
    Ok(document.session().export_changes(&since)?)
}

#[doc(hidden)]
pub fn __import_changes<D: KitSessionDocument>(document: &mut D, bytes: &[u8]) -> Result<String, String> {
    KitSessionDocument::import_changes(document, bytes).map(|damage| super::json(&damage))
}

#[doc(hidden)]
pub fn __snapshot<D: KitSessionDocument>(document: &D) -> Result<Vec<u8>, String> {
    Ok(document.session().snapshot()?)
}

/// `{"done": bool, "damage": Damage}`.
#[doc(hidden)]
pub fn __undo<D: KitSessionDocument>(document: &mut D) -> Result<String, String> {
    KitSessionDocument::undo(document).map(|(done, damage)| json!({ "done": done, "damage": damage }).to_string())
}

#[doc(hidden)]
pub fn __redo<D: KitSessionDocument>(document: &mut D) -> Result<String, String> {
    KitSessionDocument::redo(document).map(|(done, damage)| json!({ "done": done, "damage": damage }).to_string())
}

#[doc(hidden)]
pub fn __can_undo<D: KitSessionDocument>(document: &D) -> bool {
    document.session().can_undo()
}

#[doc(hidden)]
pub fn __can_redo<D: KitSessionDocument>(document: &D) -> bool {
    document.session().can_redo()
}

/// The schema version the KDM state reads (its kit's `model.schemaVersion`).
#[doc(hidden)]
pub fn __schema_version<D: KitSessionDocument>(document: &D) -> u32 {
    document.session().kdm_state().schema().schema_version
}

/// The newest schema version any of the KDM state's changes was written under (standard 2.0 rule
/// M5a), or `None` when none records one.
#[doc(hidden)]
pub fn __author_schema_version<D: KitSessionDocument>(document: &D) -> Option<u32> {
    document.session().kdm_state().author_schema_version()
}

/// An agent's reply (`ai/inspect`, `document/check`, `ai/run`) as JSON text, with every object id
/// it holds as a value or a key named as the tool interface names it (its tool id, KitObjectModel
/// OM9); unchanged when the schema declares no tool ids. Text that merely contains an id stays as
/// it is. Only the reply changes: the document keeps its own ids.
#[doc(hidden)]
pub fn __model_reply<D: KitSessionDocument>(document: &D, value: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(value).map_err(|error| format!("the reply is not JSON: {error}"))?;
    Ok(ToolIds::show_reply(document.session().kdm_state(), &value).to_string())
}

/// An origin in the KDM's commit form, the JSON array `[kind, principal, label]`.
fn origin_of(origin: &str) -> Result<Origin, String> {
    Origin::decode(origin).ok_or_else(|| format!("origin is not [kind, principal, label]: {origin}"))
}

/// `origin` is the KDM's commit form, the JSON array `[kind, principal, label]`.
#[doc(hidden)]
pub fn __execute_as<D: KitSessionDocument>(document: &mut D, command: &str, params: &str, origin: &str) -> Result<String, String> {
    let params = crate::parse_params(params)?;
    let origin = origin_of(origin)?;
    KitSessionDocument::execute_as(document, command, params, &origin).map(|value| value.to_string())
}

/// [`__execute_as`] for a step in the form the tools publish ([`crate::dispatch::in_published_form`]):
/// a host's step that reached the editor from the tools, read as the headless kit reads it.
#[doc(hidden)]
pub fn __execute_published<D: KitSessionDocument>(document: &mut D, command: &str, params: &str, origin: &str) -> Result<String, String> {
    use crate::dispatch::Role;
    let role = match origin_of(origin)?.kind {
        OriginKind::Agent => Role::Agent,
        OriginKind::System => Role::System,
        _ => Role::Person,
    };
    crate::dispatch::in_published_form(role, || __execute_as(document, command, params, origin))
}

/// A draft's changes taken into the document as one undo step of the person, recorded with
/// `origin` (`[kind, principal, label]`): `{"damage": Damage, "summary": StateDiff, "scope":
/// "person" | null}`, the summary the comparison of the document's states before and after, the
/// scope the undo step the merge recorded (the person's, also for an agent's origin; `null` for
/// none). A refusal fails with the KDM's message.
#[doc(hidden)]
pub fn __merge_changes<D: KitSessionDocument>(document: &mut D, changes: &[u8], origin: &str) -> Result<String, String> {
    let origin = origin_of(origin)?;
    let since = document.session().kdm_state().version();
    let (scope, damage) = KitSessionDocument::merge_changes(document, changes, &origin)?;
    // What the merge and the kit's repair after it changed, read only at the objects they wrote,
    // not two whole states (the log holds `since`: it keeps at least the merge).
    let summary = document.session().kdm_state().diff_since(&since).map_err(|error| error.to_string())?;
    Ok(json!({ "damage": damage, "summary": summary.to_json(), "scope": scope.map(UndoScope::as_str) }).to_string())
}

/// What merging a draft's changes would change in the document now, the kit's repair included
/// ([`KitSession::compare_changes`]), as `StateDiff` JSON; nothing changes. Refuses what the merge
/// refuses.
#[doc(hidden)]
pub fn __compare_changes<D: KitSessionDocument>(document: &D, changes: &[u8]) -> Result<String, String> {
    Ok(document.session().compare_changes(changes)?.to_json().to_string())
}

/// Writes the state `snapshot` holds (a snapshot or the content of this document, as a checkpoint
/// keeps it) over the document as one change of `origin` (`[kind, principal, label]`); answers the
/// damage JSON. Refuses a snapshot of another document.
#[doc(hidden)]
pub fn __restore_state<D: KitSessionDocument>(document: &mut D, snapshot: &[u8], origin: &str) -> Result<String, String> {
    let origin = origin_of(origin)?;
    KitSessionDocument::restore_state(document, snapshot, &origin).map(|damage| super::json(&damage))
}

/// The comments part `part` (`comments.json`'s JSON text, checked as
/// [`kition_kdm::comments_part::parse`] checks it) reconciled into the document
/// ([`KitSessionDocument::reconcile_comments`]); answers the damage JSON.
#[doc(hidden)]
pub fn __reconcile_comments<D: KitSessionDocument>(document: &mut D, part: &str) -> Result<String, String> {
    let part = kition_kdm::comments_part::parse(part.as_bytes())?;
    KitSessionDocument::reconcile_comments(document, &part).map(|damage| super::json(&damage))
}

/// `setCommentRole(role)`: what the person the editor serves may do with comments, `edit`, `comment`
/// or `view` ([`crate::comments::Role`], from the Kit UI protocol's `document.readOnly` and
/// `document.comments.canComment`), for the shared comment commands' one permission rule
/// ([`super::KitSession::comment_caller`]).
#[doc(hidden)]
pub fn __set_comment_role<D: KitSessionDocument>(document: &mut D, role: &str) -> Result<(), String> {
    document.session_mut().set_comment_role(crate::comments::Role::named(role)?);
    Ok(())
}

/// `setCommentName(name)`: the display name of the person the editor serves
/// (`document.comments.name`), by which a comment whose author is only a name is theirs
/// ([`super::KitSession::set_comment_name`]).
#[doc(hidden)]
pub fn __set_comment_name<D: KitSessionDocument>(document: &mut D, name: &str) {
    document.session_mut().set_comment_name(name);
}

/// What changed since the version `since` (a receipt, `KdmState::changes_since`):
/// `{"changes": StateDiff}`, or `{"changes": null, "unavailable": "<why>"}` when the KDM state's log
/// does not hold `since` (never an empty change set in its place).
#[doc(hidden)]
pub fn __changes_since<D: KitSessionDocument>(document: &D, since: &[u8]) -> String {
    let kdm_state = document.session().kdm_state();
    let since = if since.is_empty() { Ok(Version::empty()) } else { Version::decode(since) };
    let answer = match since.and_then(|since| kdm_state.changes_since(&since)) {
        Ok(changes) => json!({ "changes": changes.to_recorded_json(kdm_state.schema()) }),
        Err(error) => json!({ "changes": null, "unavailable": error.to_string() }),
    };
    answer.to_string()
}

/// `model/describe` as JSON text.
#[doc(hidden)]
pub fn __model_describe<D: KitSessionDocument>(document: &D) -> String {
    super::model::session_describe(document).to_string()
}

/// `model/batch`: the request and the answer as JSON text; a failure's message is the error's JSON
/// (`{"code", "index", "message"}`).
#[doc(hidden)]
pub fn __model_batch<D: KitSessionDocument>(document: &mut D, request: &str) -> Result<String, String> {
    let request: Value = serde_json::from_str(request)
        .map_err(|error| json!({ "code": "invalid-op", "index": null, "message": format!("the batch is not JSON: {error}") }).to_string())?;
    super::model::session_batch(document, &request, false).map(|answer| answer.to_string()).map_err(|error| error.to_json().to_string())
}

/// Adds the contract 2 members to the class [`export_kit_document!`](crate::export_kit_document)
/// made, for a [`KitSessionDocument`]: `version()`, `exportChanges(since)`, and `snapshot()` as
/// bytes; `importChanges(bytes)` answering damage JSON; `undo()` and `redo()` answering
/// `{"done", "damage"}`; `canUndo()`, `canRedo()`; `executeAs(command, params, origin, published?)`; the
/// object model, `modelDescribe()` and `modelBatch(request)` (JSON text in and out); a draft's
/// `mergeChanges(changes, origin)` and `compareChanges(changes)`; `restoreState(snapshot, origin)`;
/// the receipt `changesSince(since)`; `modelReply(value)`, an agent's reply in tool ids;
/// `reconcileComments(part)`, the comments part the host stored brought into the document;
/// `setCommentRole(role)`, what the person may do with comments (`edit`, `comment`, `view`); and
/// `setCommentName(name)`, the person's display name, by which name-only authors are theirs.
#[macro_export]
macro_rules! export_kit_session {
    ($document:ident as $js_name:literal) => {
        $crate::__export_kit_session_paste!($document, $js_name);
    };
}

/// Exports `setCommentRole(role)`, `setCommentName(name)` and `reconcileComments(part)` (Kit UI
/// protocol UI-R8, KitCommon CM-C12) on a kit's wasm class from its document's [`CommentMembers`](crate::comments::CommentMembers),
/// for a kit that `export_kit_session!` does not serve (it exports both itself). `$web` is the
/// wasm class's Rust type as the invoking module names it (`__kition_kit_export::WebDocument` after
/// `export_kit_document!`, or the kit's own), a tuple struct over the document; `$js_name` its
/// JavaScript class:
///
/// ```ignore
/// kition_kit::export_kit_document!(CadDocument as "CadDocument");
/// kition_kit::export_comment_members!(__kition_kit_export::WebDocument as "CadDocument");
/// ```
///
/// Invoke it once per module; it expands to nothing outside `wasm32`.
#[macro_export]
macro_rules! export_comment_members {
    ($web:ty as $js_name:literal) => {
        $crate::__export_comment_members_paste!($web, $js_name);
    };
}

#[doc(hidden)]
#[macro_export]
#[cfg(not(target_arch = "wasm32"))]
macro_rules! __export_comment_members_paste {
    ($web:ty, $js_name:literal) => {};
}

#[doc(hidden)]
#[macro_export]
#[cfg(target_arch = "wasm32")]
macro_rules! __export_comment_members_paste {
    ($web:ty, $js_name:literal) => {
        #[doc(hidden)]
        pub mod __kition_comment_members {
            #[allow(unused_imports)]
            use super::*;
            // wasm-bindgen's generated code names the crate `wasm_bindgen`; the SDK's copy answers.
            use $crate::__wasm_bindgen as wasm_bindgen;

            type Web = $web;

            #[$crate::__wasm_bindgen::prelude::wasm_bindgen(js_class = $js_name, wasm_bindgen = $crate::__wasm_bindgen)]
            impl Web {
                #[wasm_bindgen(js_name = reconcileComments)]
                pub fn reconcile_comments(&mut self, part: &str) -> ::core::result::Result<::std::string::String, $crate::__wasm_bindgen::JsError> {
                    $crate::comments::__reconcile_comments_member(&mut self.0, part).map_err(|error| $crate::__wasm_bindgen::JsError::new(&error))
                }

                #[wasm_bindgen(js_name = setCommentRole)]
                pub fn set_comment_role(&mut self, role: &str) -> ::core::result::Result<(), $crate::__wasm_bindgen::JsError> {
                    $crate::comments::__set_comment_role_member(&mut self.0, role).map_err(|error| $crate::__wasm_bindgen::JsError::new(&error))
                }

                #[wasm_bindgen(js_name = setCommentName)]
                pub fn set_comment_name(&mut self, name: &str) {
                    $crate::comments::CommentMembers::set_comment_name(&mut self.0, name)
                }
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
#[cfg(not(target_arch = "wasm32"))]
macro_rules! __export_kit_session_paste {
    ($document:ident, $js_name:literal) => {};
}

#[doc(hidden)]
#[macro_export]
#[cfg(target_arch = "wasm32")]
macro_rules! __export_kit_session_paste {
    ($document:ident, $js_name:literal) => {
        #[doc(hidden)]
        pub mod __kition_kit_session_export {
            use $crate::__wasm_bindgen as wasm_bindgen;
            use $crate::__wasm_bindgen::prelude::*;
            use $crate::session;

            use super::__kition_kit_export::WebDocument;

            fn error(message: String) -> JsError {
                JsError::new(&message)
            }

            #[wasm_bindgen(js_class = $js_name, wasm_bindgen = $crate::__wasm_bindgen)]
            impl WebDocument {
                pub fn version(&self) -> Vec<u8> {
                    session::__version(&self.0)
                }

                #[wasm_bindgen(js_name = exportChanges)]
                pub fn export_changes(&self, since: &[u8]) -> Result<Vec<u8>, JsError> {
                    session::__export_changes(&self.0, since).map_err(error)
                }

                #[wasm_bindgen(js_name = importChanges)]
                pub fn import_changes(&mut self, bytes: &[u8]) -> Result<String, JsError> {
                    session::__import_changes(&mut self.0, bytes).map_err(error)
                }

                pub fn snapshot(&self) -> Result<Vec<u8>, JsError> {
                    session::__snapshot(&self.0).map_err(error)
                }

                pub fn undo(&mut self) -> Result<String, JsError> {
                    session::__undo(&mut self.0).map_err(error)
                }

                pub fn redo(&mut self) -> Result<String, JsError> {
                    session::__redo(&mut self.0).map_err(error)
                }

                #[wasm_bindgen(js_name = canUndo)]
                pub fn can_undo(&self) -> bool {
                    session::__can_undo(&self.0)
                }

                #[wasm_bindgen(js_name = canRedo)]
                pub fn can_redo(&self) -> bool {
                    session::__can_redo(&self.0)
                }

                #[wasm_bindgen(js_name = schemaVersion)]
                pub fn schema_version(&self) -> u32 {
                    session::__schema_version(&self.0)
                }

                #[wasm_bindgen(js_name = authorSchemaVersion)]
                pub fn author_schema_version(&self) -> Option<u32> {
                    session::__author_schema_version(&self.0)
                }

                #[wasm_bindgen(js_name = executeAs)]
                pub fn execute_as(&mut self, command: &str, params: &str, origin: &str, published: Option<bool>) -> Result<String, JsError> {
                    let execute = if published == Some(true) { session::__execute_published } else { session::__execute_as };
                    execute(&mut self.0, command, params, origin).map_err(error)
                }

                #[wasm_bindgen(js_name = modelDescribe)]
                pub fn model_describe(&self) -> String {
                    session::__model_describe(&self.0)
                }

                #[wasm_bindgen(js_name = modelBatch)]
                pub fn model_batch(&mut self, request: &str) -> Result<String, JsError> {
                    session::__model_batch(&mut self.0, request).map_err(error)
                }

                #[wasm_bindgen(js_name = mergeChanges)]
                pub fn merge_changes(&mut self, changes: &[u8], origin: &str) -> Result<String, JsError> {
                    session::__merge_changes(&mut self.0, changes, origin).map_err(error)
                }

                #[wasm_bindgen(js_name = compareChanges)]
                pub fn compare_changes(&self, changes: &[u8]) -> Result<String, JsError> {
                    session::__compare_changes(&self.0, changes).map_err(error)
                }

                #[wasm_bindgen(js_name = restoreState)]
                pub fn restore_state(&mut self, snapshot: &[u8], origin: &str) -> Result<String, JsError> {
                    session::__restore_state(&mut self.0, snapshot, origin).map_err(error)
                }

                #[wasm_bindgen(js_name = modelReply)]
                pub fn model_reply(&self, value: &str) -> Result<String, JsError> {
                    session::__model_reply(&self.0, value).map_err(error)
                }

                #[wasm_bindgen(js_name = reconcileComments)]
                pub fn reconcile_comments(&mut self, part: &str) -> Result<String, JsError> {
                    session::__reconcile_comments(&mut self.0, part).map_err(error)
                }

                #[wasm_bindgen(js_name = changesSince)]
                pub fn changes_since(&self, since: &[u8]) -> String {
                    session::__changes_since(&self.0, since)
                }

                #[wasm_bindgen(js_name = setCommentRole)]
                pub fn set_comment_role(&mut self, role: &str) -> Result<(), JsError> {
                    session::__set_comment_role(&mut self.0, role).map_err(error)
                }

                #[wasm_bindgen(js_name = setCommentName)]
                pub fn set_comment_name(&mut self, name: &str) {
                    session::__set_comment_name(&mut self.0, name)
                }
            }

            #[allow(unused_imports)]
            use wasm_bindgen as _;
        }
    };
}
