// Copied from kition-sdk crates/kition-kdm/src/comment.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Comments (KitModel rule M23).
//!
//! People discuss a document in **comment threads** anchored to its objects. A thread is an object
//! of the reserved type `CommentThread`: where it is anchored (`anchor`, a [`CommentAnchor`]: its
//! objects, its page, and optionally a field, a range and a point), whether it is resolved, and its comments in
//! order. Each comment is an object of the reserved type `Comment`: who wrote it (`author`, a
//! principal id; a file's own author name for comments imported from a file), their display name
//! when it was written, the text, and when (`created`, ISO 8601 UTC; left out when the time is
//! not known, as for a comment a file gives without a date, never `""`), and the people its text
//! mentions (`mentions`, a [`CommentMention`] list, optional).
//!
//! Comments live beside the content, never inside it: a thread points at its objects, and nothing
//! in the content points back. So a principal that may only comment (the `commenter` role of the
//! sync protocol, 1.6) changes only `CommentThread` and `Comment` objects, which a server checks
//! by the objects a change touches, without knowing the kit.
//!
//! A kit that keeps comments declares both types in its schema as [`COMMENT_THREAD_TYPE_JSON`] (or
//! [`COMMENT_THREAD_TYPE_DESCRIBED_JSON`], whose `anchor` is typed `kdm.CommentAnchor`) and
//! [`COMMENT_TYPE_JSON`] (it MAY add optional register fields of its own, such as an author's
//! initials a file format keeps). A kit that keeps mentions adds the field `mentions` to `Comment`
//! as [`COMMENT_MENTIONS_FIELD_JSON`], typed as the shared type `kdm.CommentMentions`, and writes
//! them with [`set_mentions`].
//!
//! Both types are read-only in a batch (rule OM8), whatever a kit's schema declares for them, and so
//! is a list of them in another type: comments are written by the comment commands alone, which
//! check who may change what (CM-C12). A batch runs them as its `command` operations.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{KdmError, KdmState, ObjectId, Result, Tx};

/// The reserved type name of comment threads.
pub const COMMENT_THREAD_TYPE: &str = "CommentThread";
/// The reserved type name of comments.
pub const COMMENT_TYPE: &str = "Comment";

/// The `CommentThread` type's definition, as a kit adds it to its `model/schema.json` `types`.
pub const COMMENT_THREAD_TYPE_JSON: &str = r#"{ "fields": { "anchor": { "kind": "json" }, "resolved": { "kind": "boolean", "optional": true }, "comments": { "kind": "list", "of": "Comment" } }, "readOnly": true }"#;

/// [`COMMENT_THREAD_TYPE_JSON`] with its `anchor` described as the shared type
/// `kdm.CommentAnchor` (M31), so a kit's schema leaves no comment value undescribed. The anchor is
/// stored as before; the conformance check then holds a thread's anchor to the type's members
/// ([`CommentAnchor`]). A kit whose anchors carry members of its own adds them as the field's
/// `members` beside the `type` (`"anchor": { "kind": "json", "type": "kdm.CommentAnchor", "members":
/// { "node": { "kind": "integer", "optional": true } } }`).
pub const COMMENT_THREAD_TYPE_DESCRIBED_JSON: &str = r#"{ "fields": { "anchor": { "kind": "json", "type": "kdm.CommentAnchor" }, "resolved": { "kind": "boolean", "optional": true }, "comments": { "kind": "list", "of": "Comment" } }, "readOnly": true }"#;

/// The `toolId` of `CommentThread` in a kit whose comment commands are the shared ones
/// (`kition_kit::comments`), which name a thread `thread:<its object id>`: with it the object model,
/// receipts, premises and queries name the thread as the commands do (rule OM9). A kit adds it to
/// the type as `"toolId"`; a kit with comment commands of its own, which name threads by their
/// object ids, adds it when it moves to the shared ones.
pub const COMMENT_THREAD_TOOL_ID_JSON: &str = r#"{ "field": "$id", "prefix": "thread:" }"#;

/// The `toolId` of `Comment` beside [`COMMENT_THREAD_TOOL_ID_JSON`]: `comment:<its object id>`.
pub const COMMENT_TOOL_ID_JSON: &str = r#"{ "field": "$id", "prefix": "comment:" }"#;

/// The `Comment` type's definition, as a kit adds it to its `model/schema.json` `types`.
pub const COMMENT_TYPE_JSON: &str = r#"{ "fields": { "author": { "kind": "string" }, "name": { "kind": "string", "optional": true }, "body": { "kind": "text" }, "created": { "kind": "string", "optional": true } }, "readOnly": true }"#;

/// The `mentions` field of `Comment`, as a kit that keeps mentions adds it to the type's `fields`
/// beside [`COMMENT_TYPE_JSON`]'s: the people the comment's text mentions, the shared type
/// `kdm.CommentMentions` ([`CommentMention`]). Optional: a comment without mentions leaves it out.
pub const COMMENT_MENTIONS_FIELD_JSON: &str = r#"{ "kind": "json", "type": "kdm.CommentMentions", "optional": true }"#;

/// The name of the shared type of a comment's mentions.
pub const COMMENT_MENTIONS_TYPE: &str = "kdm.CommentMentions";

/// Whether `ty` is one of the comment types: the only types a commenter's change may touch.
pub fn is_comment_type(ty: &str) -> bool {
    ty == COMMENT_THREAD_TYPE || ty == COMMENT_TYPE
}

/// Why a batch refuses to write `what` (a comment, a thread, a list of them), with the commands that
/// do.
pub fn batch_refusal(what: &str) -> String {
    format!(
        "{what}: a batch only reads comments. `comment.add`, `comment.reply`, `comment.edit`, `comment.resolve`, `comment.move` and `comment.delete` \
         write them, and check who may change them"
    )
}

/// Where a thread is anchored (`KitCommon 1.0` CM-C3): the same structure in every kit and in the
/// host's comment anchors (Kit UI protocol `KitCommentAnchor`). `ids` are the objects the thread is
/// on, `field` the field of the object when the anchor is inside one, `range` a range of text or
/// cells in that field (character offsets in a `text` field when the thread was made), `point` a
/// point in document units relative to the object or the page, `page` the page, slide, sheet or
/// artboard, `quote` the text the range held then (so an editor finds it again after edits around
/// it, and shows the thread when the anchor is gone), and `label` a short name of the place
/// ("B4", "Slide 3"). Three members say more of the place where a kit has it: `area` a rectangle
/// in the units of `point` (a selection's bounds in an image), `time` a time on the composition's
/// or sequence's time, in ticks, and `node` a node of the kit's own tree by its number, when no
/// object of the KDM state stands for it (a design's layer). An anchor names `ids`, a `page`, or
/// both ([`CommentAnchor::names_a_place`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CommentAnchor {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<AnchorRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<AnchorPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AnchorArea>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u64>,
}

impl CommentAnchor {
    /// The definition of `kdm.CommentAnchor` (`KitCommon` CM-C3, `KitModel` M23, M31), in the
    /// description language a schema's members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        let text = |description: &str| serde_json::json!({ "kind": "string", "optional": true, "description": description });
        serde_json::json!({
            "description": "Where a comment thread is anchored (KitCommon CM-C3): objects, a page, or both.",
            "members": {
                "ids": { "items": { "kind": "string" }, "optional": true, "description": "The commented objects, by id." },
                "field": text("The field of the first object, when the anchor is inside one."),
                "range": {
                    "optional": true,
                    "description": "A range `[start, end)` of characters in a text field when the thread was made, or of cells.",
                    "members": { "start": { "kind": "integer", "minimum": 0 }, "end": { "kind": "integer", "minimum": 0 } }
                },
                "point": {
                    "optional": true,
                    "description": "A point in document units, relative to the object or the page.",
                    "members": { "x": { "kind": "number" }, "y": { "kind": "number" } }
                },
                "area": {
                    "optional": true,
                    "description": "A rectangle the thread is about (a selection's bounds), in the units of `point` and relative to the same object or page: its left, its top, its width and its height.",
                    "members": {
                        "x": { "kind": "number" },
                        "y": { "kind": "number" },
                        "width": { "kind": "number", "minimum": 0 },
                        "height": { "kind": "number", "minimum": 0 }
                    }
                },
                "page": text("The page, slide, sheet or artboard, by id."),
                "quote": text("The text the range held when the thread was made."),
                "label": text("A short name of the place (`B4`, `Slide 3`)."),
                "time": { "type": "kdm.Tick", "optional": true, "description": "The time the thread is about (a frame), on the composition's or sequence's time." },
                "node": { "kind": "integer", "minimum": 0, "optional": true, "description": "The node of the kit's own document tree the thread is on, by its number, when no object of the KDM state stands for it (a design's layer)." }
            }
        })
    }

    /// An anchor on a whole object.
    pub fn object(id: &ObjectId) -> Self {
        Self { ids: vec![id.as_str().to_owned()], ..Self::default() }
    }

    /// Whether the anchor names a place: objects, a page, or both.
    pub fn names_a_place(&self) -> bool {
        !self.ids.is_empty() || self.page.is_some()
    }
}

/// A range of characters in a `text` field (or of cells in a field): `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorRange {
    pub start: u64,
    pub end: u64,
}

/// A rectangle in the units of [`AnchorPoint`], relative to the same object or page: its left,
/// top, width and height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnchorArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A point in document units, relative to the anchor's object or its page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnchorPoint {
    pub x: f64,
    pub y: f64,
}

/// A person a comment's text mentions, and where (`KitCommon` CM-C11): their id as the host names
/// people (`people.mention`), the name shown when the comment was written, and the `@Name` it
/// covers in the comment's `body`, from `start` for `length`, both in UTF-16 code units (JavaScript
/// string indices, as an `.xlsx` mention's `startIndex` and `length`). The body holds the text; a
/// mention only points into it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentMention {
    pub person: String,
    pub name: String,
    pub start: u64,
    pub length: u64,
}

impl CommentMention {
    /// The definition of `kdm.CommentMentions` (`KitModel` M23, M31): a list of mentions, in the
    /// description language a schema's members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        serde_json::json!({
            "description": "The people a comment's text mentions (KitModel M23, KitCommon CM-C11), in the order they appear in its body: each one's id, the name shown, and the `@Name` it covers in the body, in UTF-16 code units. The body holds the text; a mention only points into it.",
            "items": {
                "members": {
                    "person": { "kind": "string", "description": "The person's id, as the host names people (`people.mention`)." },
                    "name": { "kind": "string", "description": "The person's display name when the comment was written." },
                    "start": { "kind": "integer", "minimum": 0, "description": "Where the mention starts in the body, in UTF-16 code units." },
                    "length": { "kind": "integer", "minimum": 1, "description": "How many UTF-16 code units of the body it covers." }
                }
            }
        })
    }

    /// Why `mentions` cannot be the mentions of `body`, or `None`: each names a person, covers at
    /// least one unit of the body and lies inside it, starts and ends between characters (not
    /// inside a surrogate pair), and covers no other.
    pub fn problem(body: &str, mentions: &[CommentMention]) -> Option<String> {
        let mut bounds = vec![0_u64];
        let mut at = 0_u64;
        for c in body.chars() {
            at += c.len_utf16() as u64;
            bounds.push(at);
        }
        let mut sorted: Vec<&CommentMention> = mentions.iter().collect();
        sorted.sort_by_key(|mention| mention.start);
        let mut end = 0_u64;
        for mention in sorted {
            let label = format!("the mention of {:?} at {}", mention.person, mention.start);
            if mention.person.trim().is_empty() {
                return Some(format!("{label} names no person"));
            }
            if mention.length == 0 {
                return Some(format!("{label} covers nothing: `length` is at least 1"));
            }
            let stop = mention.start.saturating_add(mention.length);
            if stop > at {
                return Some(format!("{label} ends at {stop}, past the body's {at} UTF-16 units"));
            }
            if bounds.binary_search(&mention.start).is_err() || bounds.binary_search(&stop).is_err() {
                return Some(format!("{label} starts or ends inside a character"));
            }
            if mention.start < end {
                return Some(format!("{label} covers another mention"));
            }
            end = stop;
        }
        None
    }

    /// Why one of `mentions` does not cover `@` followed by its `name` in `body` (letter case
    /// aside, as the comments panel finds a typed mention), or names nobody, or `None` (KitCommon
    /// CM-C13). Run after [`CommentMention::problem`], which checks the ranges.
    pub fn name_problem(body: &str, mentions: &[CommentMention]) -> Option<String> {
        let units: Vec<u16> = body.encode_utf16().collect();
        for mention in mentions {
            let start = usize::try_from(mention.start).unwrap_or(usize::MAX);
            let stop = start.saturating_add(usize::try_from(mention.length).unwrap_or(usize::MAX));
            let covered = String::from_utf16_lossy(units.get(start..stop).unwrap_or_default());
            if mention.name.trim().is_empty() {
                return Some(format!("the mention of {:?} at {} has no `name`", mention.person, mention.start));
            }
            let named = format!("@{}", mention.name);
            if covered.to_lowercase() != named.to_lowercase() {
                return Some(format!("the mention of {:?} at {} covers {covered:?}, not {named:?}", mention.person, mention.start));
            }
        }
        None
    }
}

/// A comment to write: who, their display name, the text, and when (ISO 8601 UTC; `None` when
/// the time is not known, which leaves the field out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewComment {
    pub author: String,
    pub name: Option<String>,
    pub body: String,
    pub created: Option<String>,
}

/// One comment as read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub id: ObjectId,
    pub author: String,
    pub name: Option<String>,
    pub body: String,
    /// When it was written (ISO 8601 UTC), `None` when the time is not known.
    pub created: Option<String>,
    /// The people its text mentions, in the order they appear; empty when it mentions nobody or
    /// the kit keeps no mentions.
    pub mentions: Vec<CommentMention>,
}

/// One thread as read back: its comments in order (the first one opened it).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentThread {
    pub id: ObjectId,
    /// The anchor as stored (a [`CommentAnchor`] when the kit wrote one; read it with
    /// [`CommentThread::anchor`]).
    pub anchor: Value,
    pub resolved: bool,
    pub comments: Vec<Comment>,
}

impl CommentThread {
    /// The anchor, when it is a well-formed [`CommentAnchor`] that names a place.
    pub fn anchor(&self) -> Option<CommentAnchor> {
        serde_json::from_value::<CommentAnchor>(self.anchor.clone()).ok().filter(CommentAnchor::names_a_place)
    }
}

fn comment_object(tx: &mut Tx<'_>, comment: &NewComment) -> Result<ObjectId> {
    let mut fields = Map::new();
    fields.insert("author".into(), Value::String(comment.author.clone()));
    if let Some(name) = &comment.name {
        fields.insert("name".into(), Value::String(name.clone()));
    }
    if let Some(created) = &comment.created {
        fields.insert("created".into(), Value::String(created.clone()));
    }
    let id = tx.create(COMMENT_TYPE, fields)?;
    if !comment.body.is_empty() {
        tx.text_insert(&id, "body", 0, &comment.body)?;
    }
    Ok(id)
}

fn thread_of(tx: &Tx<'_>, thread: &ObjectId) -> Result<()> {
    let ty = tx.object_type(thread)?;
    if ty != COMMENT_THREAD_TYPE {
        return Err(KdmError::InvalidValue { ty, field: "$id".into(), reason: format!("{thread} is not a {COMMENT_THREAD_TYPE}") });
    }
    Ok(())
}

/// Opens a thread at `anchor` with its first comment; answers the thread's and the comment's ids.
/// Fails as [`Tx::create`] does for a schema without the comment types, and for an anchor that
/// names no place.
pub fn add_thread(tx: &mut Tx<'_>, anchor: &CommentAnchor, comment: &NewComment) -> Result<(ObjectId, ObjectId)> {
    if !anchor.names_a_place() {
        return Err(KdmError::InvalidValue {
            ty: COMMENT_THREAD_TYPE.into(),
            field: "anchor".into(),
            reason: "an anchor names ids, a page, or both".into(),
        });
    }
    let anchor = serde_json::to_value(anchor).map_err(|error| KdmError::InvalidValue {
        ty: COMMENT_THREAD_TYPE.into(),
        field: "anchor".into(),
        reason: error.to_string(),
    })?;
    let mut fields = Map::new();
    fields.insert("anchor".into(), anchor);
    fields.insert("resolved".into(), Value::Bool(false));
    let thread = tx.create(COMMENT_THREAD_TYPE, fields)?;
    let first = comment_object(tx, comment)?;
    tx.list_insert(&thread, "comments", 0, &first)?;
    Ok((thread, first))
}

/// Adds `comment` at the end of `thread`; answers its id.
pub fn reply(tx: &mut Tx<'_>, thread: &ObjectId, comment: &NewComment) -> Result<ObjectId> {
    thread_of(tx, thread)?;
    let id = comment_object(tx, comment)?;
    let len = tx.list_items(thread, "comments")?.len();
    tx.list_insert(thread, "comments", len, &id)?;
    Ok(id)
}

/// Sets the people `comment`'s text mentions ([`CommentMention`]), checked against its body as it
/// is in the transaction: write the body first. An empty list leaves the field out. Fails for a
/// schema whose `Comment` has no `mentions` field ([`COMMENT_MENTIONS_FIELD_JSON`]), for an object
/// that is not a comment, and for mentions that do not fit the body ([`CommentMention::problem`]).
pub fn set_mentions(tx: &mut Tx<'_>, comment: &ObjectId, mentions: &[CommentMention]) -> Result<()> {
    let ty = tx.object_type(comment)?;
    if ty != COMMENT_TYPE {
        return Err(KdmError::InvalidValue { ty, field: "mentions".into(), reason: format!("{comment} is not a {COMMENT_TYPE}") });
    }
    let invalid = |reason: String| KdmError::InvalidValue { ty: COMMENT_TYPE.into(), field: "mentions".into(), reason };
    if let Some(problem) = CommentMention::problem(&tx.text(comment, "body")?, mentions) {
        return Err(invalid(problem));
    }
    if mentions.is_empty() {
        return if tx.get(comment, "mentions")?.is_null() { Ok(()) } else { tx.set(comment, "mentions", Value::Null) };
    }
    let mut sorted = mentions.to_vec();
    sorted.sort_by_key(|mention| mention.start);
    tx.set(comment, "mentions", serde_json::to_value(sorted).map_err(|error| invalid(error.to_string()))?)
}

/// Resolves `thread` (or opens it again).
pub fn set_resolved(tx: &mut Tx<'_>, thread: &ObjectId, resolved: bool) -> Result<()> {
    thread_of(tx, thread)?;
    tx.set(thread, "resolved", Value::Bool(resolved))
}

/// Deletes one comment of `thread`; deleting its last comment deletes the thread.
pub fn delete_comment(tx: &mut Tx<'_>, thread: &ObjectId, comment: &ObjectId) -> Result<()> {
    thread_of(tx, thread)?;
    let items = tx.list_items(thread, "comments")?;
    let index = items.iter().position(|item| item == comment).ok_or_else(|| KdmError::NotFound(comment.to_string()))?;
    tx.list_remove(thread, "comments", index)?;
    tx.delete(comment)?;
    if items.len() == 1 {
        tx.delete(thread)?;
    }
    Ok(())
}

/// Deletes `thread` and its comments.
pub fn delete_thread(tx: &mut Tx<'_>, thread: &ObjectId) -> Result<()> {
    thread_of(tx, thread)?;
    for comment in tx.list_items(thread, "comments")? {
        if tx.exists(&comment) {
            tx.delete(&comment)?;
        }
    }
    tx.delete(thread)
}

fn read_comment(kdm_state: &KdmState, id: &ObjectId) -> Result<Comment> {
    let text = |field: &str| kdm_state.get(id, field).map(|value| value.as_str().map(str::to_owned));
    Ok(Comment {
        id: id.clone(),
        author: text("author")?.unwrap_or_default(),
        name: text("name").ok().flatten(),
        body: kdm_state.text(id, "body")?,
        created: text("created")?,
        // Read only where the schema declares them; a malformed value reads as none.
        mentions: kdm_state
            .get(id, "mentions")
            .ok()
            .filter(|value| !value.is_null())
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default(),
    })
}

/// The document's comment threads, oldest first (by their first comment's `created`, a thread
/// whose first comment has no time first, then id), with their live comments in order. A thread is
/// gone with its last comment: one that holds none (an undo took its last one back) is left out.
/// Empty for a schema without the comment types.
pub fn threads(kdm_state: &KdmState) -> Result<Vec<CommentThread>> {
    let types = &kdm_state.schema().types;
    if !types.contains_key(COMMENT_THREAD_TYPE) || !types.contains_key(COMMENT_TYPE) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for id in kdm_state.objects_of_type(COMMENT_THREAD_TYPE) {
        let mut comments = Vec::new();
        for comment in kdm_state.list(&id, "comments")? {
            // A comment a concurrent delete removed while another KDM state replied stays listed
            // but gone: skip it.
            if kdm_state.exists(&comment) && kdm_state.object_type(&comment)? == COMMENT_TYPE {
                comments.push(read_comment(kdm_state, &comment)?);
            }
        }
        if comments.is_empty() {
            continue;
        }
        let resolved = kdm_state.get(&id, "resolved").ok().and_then(|value| value.as_bool()).unwrap_or(false);
        out.push(CommentThread { id: id.clone(), anchor: kdm_state.get(&id, "anchor")?, resolved, comments });
    }
    let opened = |thread: &CommentThread| thread.comments.first().and_then(|comment| comment.created.clone());
    out.sort_by(|a, b| opened(a).cmp(&opened(b)).then_with(|| a.id.as_str().cmp(b.id.as_str())));
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{ActorId, DocId, Origin, Schema, UndoScope};

    fn schema() -> Arc<Schema> {
        let text = format!(
            r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {{ "Doc": {{ "fields": {{ "title": {{ "kind": "string" }}, "body": {{ "kind": "text" }} }} }}, "CommentThread": {COMMENT_THREAD_TYPE_JSON}, "Comment": {COMMENT_TYPE_JSON} }} }}"#
        );
        Arc::new(Schema::parse(&text).unwrap())
    }

    /// With the shared tool ids, a thread is `thread:<id>` and a comment `comment:<id>` wherever the
    /// object model names them for a tool: in a receipt, and as a target it resolves.
    #[test]
    fn the_shared_tool_ids_name_a_thread_and_a_comment_by_their_own_ids() {
        let with_ids = |ty: &str, tool: &str| {
            let mut def: serde_json::Value = serde_json::from_str(ty).unwrap();
            def["toolId"] = serde_json::from_str(tool).unwrap();
            def.to_string()
        };
        let text = format!(
            r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {{ "Doc": {{ "fields": {{ "body": {{ "kind": "text" }} }} }}, "CommentThread": {}, "Comment": {} }} }}"#,
            with_ids(COMMENT_THREAD_TYPE_JSON, COMMENT_THREAD_TOOL_ID_JSON),
            with_ids(COMMENT_TYPE_JSON, COMMENT_TOOL_ID_JSON)
        );
        let shared = Arc::new(Schema::parse(&text).unwrap());
        let mut doc = KdmState::create(shared, DocId::new(), ActorId::random()).unwrap();
        let before = doc.version();
        let anchor = CommentAnchor::object(&ObjectId::from_string("root"));
        let (thread, first) =
            doc.transact(&Origin::person("alice"), |tx| add_thread(tx, &anchor, &said("alice", "Why?", "2026-12-11T10:00:00Z"))).unwrap();
        let names = crate::tool_ids::ToolIds::of_kdm_state(&doc);
        assert_eq!(names.tool_id(&thread), Some(format!("thread:{thread}").as_str()));
        assert_eq!(names.tool_id(&first), Some(format!("comment:{first}").as_str()));
        assert_eq!(names.resolve(&format!("comment:{first}"), |id| doc.exists(id)).ok(), Some(first.clone()));
        let receipt = doc.changes_since(&before).unwrap().to_recorded_json(doc.schema()).to_string();
        assert!(receipt.contains(&format!("\"thread:{thread}\"")) && receipt.contains(&format!("\"comment:{first}\"")), "{receipt}");
        // Without them (a kit with comment commands of its own), the object ids, as before.
        assert_eq!(
            crate::tool_ids::ToolIds::of_kdm_state(&KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap()).tool_id(&thread),
            None
        );
    }

    /// While others edit, a comment that is taken away does not take a reply with it that was agreed first,
    /// though it was the thread's last one when it was deleted. The thread itself, deleted, does.
    #[test]
    fn a_reply_agreed_before_the_last_comment_is_deleted_stays() {
        for whole in [false, true] {
            let mut line = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
            let anchor = CommentAnchor::object(&ObjectId::from_string("root"));
            let (thread, first) =
                line.transact(&Origin::person("alice"), |tx| add_thread(tx, &anchor, &said("alice", "Why?", "2026-12-11T10:00:00Z"))).unwrap();
            let [mut alice, mut bob] = [2, 3].map(|id| {
                let mut editor = line.fork(ActorId::from_u64(id).unwrap()).unwrap();
                editor.start_live(0).unwrap();
                editor
            });
            let answer = bob.transact(&Origin::person("bob"), |tx| reply(tx, &thread, &said("bob", "Because.", "2026-12-11T10:01:00Z"))).unwrap();
            alice
                .transact(&Origin::person("alice"), |tx| if whole { delete_thread(tx, &thread) } else { delete_comment(tx, &thread, &first) })
                .unwrap();
            assert!(!alice.exists(&thread));
            // The server has the reply first.
            let bytes = bob.export_live().unwrap();
            bob.accept_live(1, &bytes).unwrap();
            alice.receive_live(1, &bytes).unwrap();
            let bytes = alice.export_live().unwrap();
            alice.accept_live(2, &bytes).unwrap();
            bob.receive_live(2, &bytes).unwrap();
            for editor in [&alice, &bob] {
                let left: Vec<_> = threads(editor).unwrap().into_iter().map(|thread| thread.comments).collect();
                let ids: Vec<Vec<&ObjectId>> = left.iter().map(|comments| comments.iter().map(|comment| &comment.id).collect()).collect();
                assert_eq!(ids, if whole { vec![] } else { vec![vec![&answer]] });
                assert!(!editor.exists(&first));
            }
        }
    }

    fn said(author: &str, body: &str, created: &str) -> NewComment {
        NewComment { author: author.into(), name: Some(author.to_uppercase()), body: body.into(), created: Some(created.into()) }
    }

    #[test]
    fn threads_open_reply_resolve_and_read_back() {
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let object = ObjectId::from_string("root");
        let anchor = CommentAnchor {
            range: Some(AnchorRange { start: 2, end: 5 }),
            quote: Some("llo".into()),
            field: Some("body".into()),
            page: Some("p1".into()),
            label: Some("Page 1".into()),
            ..CommentAnchor::object(&object)
        };
        let (thread, first) =
            doc.transact(&Origin::person("alice"), |tx| add_thread(tx, &anchor, &said("alice", "Is this right?", "2026-10-19T10:00:00Z"))).unwrap();
        let second = doc.transact(&Origin::person("bob"), |tx| reply(tx, &thread, &said("bob", "Yes.", "2026-10-19T10:01:00Z"))).unwrap();
        doc.transact(&Origin::person("alice"), |tx| set_resolved(tx, &thread, true)).unwrap();

        let found = threads(&doc).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, thread);
        assert!(found[0].resolved);
        assert_eq!(found[0].anchor(), Some(anchor));
        assert_eq!(
            found[0].comments.iter().map(|comment| (&comment.id, comment.body.as_str(), comment.author.as_str())).collect::<Vec<_>>(),
            vec![(&first, "Is this right?", "alice"), (&second, "Yes.", "bob")]
        );
        assert_eq!(found[0].comments[1].name.as_deref(), Some("BOB"));

        // Deleting the last comment deletes the thread.
        doc.transact(&Origin::person("bob"), |tx| delete_comment(tx, &thread, &second)).unwrap();
        assert_eq!(threads(&doc).unwrap()[0].comments.len(), 1);
        doc.transact(&Origin::person("alice"), |tx| delete_comment(tx, &thread, &first)).unwrap();
        assert!(threads(&doc).unwrap().is_empty());
        assert!(!doc.exists(&thread));
    }

    /// Who wrote each comment of each thread, as [`threads`] reads them.
    fn writers(doc: &KdmState) -> Vec<Vec<String>> {
        threads(doc).unwrap().into_iter().map(|thread| thread.comments.into_iter().map(|comment| comment.author).collect()).collect()
    }

    fn asks(doc: &mut KdmState, origin: &Origin, who: &str) -> ObjectId {
        let anchor = CommentAnchor::object(&ObjectId::from_string("root"));
        doc.transact(origin, |tx| add_thread(tx, &anchor, &said(who, "Why?", "2026-12-26T10:00:00Z"))).unwrap().0
    }

    /// Case regressions/issue-undo-of-a-comment-took-the-replies: an undo takes back its own
    /// comment, and the thread stays with what somebody else wrote in it; a redo puts the comment
    /// back in its place, and with the last comment the thread is gone.
    #[test]
    fn undoing_the_comment_that_opened_a_thread_leaves_the_replies_of_others() {
        let (agent, bob) = (Origin::agent("person:local"), Origin::person("bob"));
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let thread = asks(&mut doc, &agent, "agent:local");
        doc.transact(&bob, |tx| reply(tx, &thread, &said("bob", "Because.", "2026-12-26T10:01:00Z"))).unwrap();

        assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
        assert_eq!(writers(&doc), vec![vec!["bob"]]);
        assert_eq!(threads(&doc).unwrap()[0].id, thread, "the thread is the one it was");
        assert_eq!(doc.objects_of_type(COMMENT_TYPE).len(), 1, "no comment is left without a thread");
        assert!(doc.redo_in(UndoScope::Agent).unwrap().is_done());
        assert_eq!(writers(&doc), vec![vec!["agent:local", "bob"]]);

        // The reply taken back as well: nobody's words are left, and a redo gives them back.
        assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
        assert!(doc.undo_in(UndoScope::Person).unwrap().is_done());
        assert!(threads(&doc).unwrap().is_empty());
        assert!(doc.redo_in(UndoScope::Person).unwrap().is_done());
        assert_eq!(writers(&doc), vec![vec!["bob"]]);

        // A thread nobody else wrote in goes whole, as before.
        let mut alone = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let thread = asks(&mut alone, &agent, "agent:local");
        alone.transact(&agent, |tx| reply(tx, &thread, &said("agent:local", "And why?", "2026-12-26T10:01:00Z"))).unwrap();
        assert!(alone.undo_in(UndoScope::Agent).unwrap().is_done());
        assert!(alone.undo_in(UndoScope::Agent).unwrap().is_done());
        assert!(!alone.exists(&thread) && alone.objects_of_type(COMMENT_TYPE).is_empty());
    }

    /// The same for a redo of a deletion the reply came after, for a step taken back without a
    /// redo, and for an undo with nothing of its own left in the thread, which is passed over.
    #[test]
    fn no_way_back_takes_a_reply_it_did_not_write() {
        let (agent, bob) = (Origin::agent("person:local"), Origin::person("bob"));
        let answer = |doc: &mut KdmState, thread: &ObjectId| {
            doc.transact(&bob, |tx| reply(tx, thread, &said("bob", "Because.", "2026-12-26T10:01:00Z"))).unwrap()
        };
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let thread = asks(&mut doc, &agent, "agent:local");
        doc.transact(&agent, |tx| delete_thread(tx, &thread)).unwrap();
        assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
        answer(&mut doc, &thread);
        assert!(doc.redo_in(UndoScope::Agent).unwrap().is_done());
        assert_eq!(writers(&doc), vec![vec!["bob"]]);

        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let thread = asks(&mut doc, &agent, "agent:local");
        let step = doc.undo_step(UndoScope::Agent);
        answer(&mut doc, &thread);
        assert!(doc.take_back_step(UndoScope::Agent, step).unwrap());
        assert_eq!(writers(&doc), vec![vec!["bob"]]);

        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let thread = asks(&mut doc, &agent, "agent:local");
        answer(&mut doc, &thread);
        let first = doc.list(&thread, "comments").unwrap().remove(0);
        doc.transact(&bob, |tx| delete_comment(tx, &thread, &first)).unwrap();
        assert!(!doc.undo_in(UndoScope::Agent).unwrap().is_done());
        assert_eq!(writers(&doc), vec![vec!["bob"]]);
    }

    /// While several people edit, an undo that waits for the server is carried over a reply that
    /// was agreed before it: the reply stays there too, and both documents are one.
    #[test]
    fn an_undo_that_waits_leaves_a_reply_agreed_before_it() {
        let actor = |id: u64| ActorId::from_u64(id).unwrap();
        let line = KdmState::create(schema(), DocId::new(), actor(1)).unwrap();
        let (mut mine, mut theirs) = (line.fork(actor(2)).unwrap(), line.fork(actor(3)).unwrap());
        mine.start_live(0).unwrap();
        theirs.start_live(0).unwrap();
        let agreed = |author: &mut KdmState, peer: &mut KdmState, seq: u64| {
            let bytes = author.export_live().unwrap();
            author.accept_live(seq, &bytes).unwrap();
            peer.receive_live(seq, &bytes).unwrap();
        };
        let thread = asks(&mut mine, &Origin::agent("person:local"), "agent:local");
        agreed(&mut mine, &mut theirs, 1);
        assert!(mine.undo_in(UndoScope::Agent).unwrap().is_done());
        theirs.transact(&Origin::person("bob"), |tx| reply(tx, &thread, &said("bob", "Because.", "2026-12-26T10:01:00Z"))).unwrap();
        agreed(&mut theirs, &mut mine, 2);
        assert_eq!(writers(&mine), vec![vec!["bob"]]);
        agreed(&mut mine, &mut theirs, 3);
        assert_eq!(writers(&theirs), vec![vec!["bob"]]);
        assert_eq!(mine.snapshot().unwrap(), theirs.snapshot().unwrap());
    }

    /// A draft and the document's comments: whichever side takes a thread away while the other
    /// writes in it, the merge is refused and both keep their words (data model D8); and an undo of
    /// a merge that opened a thread leaves what somebody wrote in it since. A draft has no undo of
    /// what was there before it, and what it made and took back is nothing (D2).
    #[test]
    fn a_merge_takes_nobodys_reply() {
        let (agent, bob) = (Origin::agent("person:local"), Origin::person("bob"));
        let answer = |doc: &mut KdmState, origin: &Origin, thread: &ObjectId, who: &str| {
            doc.transact(origin, |tx| reply(tx, thread, &said(who, "Because.", "2026-12-26T10:01:00Z"))).unwrap()
        };
        let opened = || {
            let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
            let thread = asks(&mut doc, &agent, "agent:local");
            let draft = doc.fork(ActorId::random()).unwrap();
            let base = draft.version();
            (doc, draft, base, thread)
        };

        // The document's undo took the thread, the draft wrote in it.
        let (mut doc, mut draft, base, thread) = opened();
        answer(&mut draft, &agent, &thread, "agent:local");
        assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
        let refused = doc.merge_changes(&draft.export_changes(&base).unwrap(), &agent).unwrap_err().to_string();
        assert!(refused.contains("collides"), "{refused}");
        assert_eq!(writers(&draft), vec![vec!["agent:local", "agent:local"]], "the draft keeps the reply");

        // The draft deletes the thread, somebody wrote in it in the document, before an undo or not.
        for undone in [false, true] {
            let (mut doc, mut draft, base, thread) = opened();
            draft.transact(&agent, |tx| delete_thread(tx, &thread)).unwrap();
            answer(&mut doc, &bob, &thread, "bob");
            if undone {
                assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
            }
            let kept = writers(&doc);
            let refused = doc.merge_changes(&draft.export_changes(&base).unwrap(), &agent).unwrap_err().to_string();
            assert!(refused.contains("collides"), "{refused}");
            assert_eq!(writers(&doc), kept);
            assert!(kept[0].contains(&"bob".to_owned()), "{kept:?}");
        }

        // An undo that left the thread for a reply, and a reply in the draft: both replies stay.
        let (mut doc, mut draft, base, thread) = opened();
        answer(&mut draft, &agent, &thread, "agent:local");
        answer(&mut doc, &bob, &thread, "bob");
        assert!(doc.undo_in(UndoScope::Agent).unwrap().is_done());
        doc.merge_changes(&draft.export_changes(&base).unwrap(), &agent).unwrap();
        assert_eq!(writers(&doc), vec![vec!["bob", "agent:local"]]);

        // The draft opened the thread; the undo of its merge, the person's step, leaves the reply.
        // One it opened and took back is not there at all, and there is nothing of the document's
        // for it to undo.
        let (mut doc, mut draft, base, _) = opened();
        assert!(!draft.undo_in(UndoScope::Agent).unwrap().is_done());
        asks(&mut draft, &agent, "agent:local");
        assert!(draft.undo_in(UndoScope::Agent).unwrap().is_done());
        let second = asks(&mut draft, &agent, "agent:local");
        doc.merge_changes(&draft.export_changes(&base).unwrap(), &agent).unwrap();
        assert_eq!(threads(&doc).unwrap().len(), 2);
        answer(&mut doc, &bob, &second, "bob");
        assert!(doc.undo_in(UndoScope::Person).unwrap().is_done(), "bob's own reply is undone first");
        answer(&mut doc, &Origin::system("host"), &second, "bob");
        assert!(doc.undo_in(UndoScope::Person).unwrap().is_done(), "then the merge");
        let left: Vec<_> = threads(&doc).unwrap().into_iter().filter(|left| left.id == second).collect();
        assert_eq!(left.iter().map(|left| left.comments.len()).collect::<Vec<_>>(), [1], "the reply stays");
        assert_eq!(left[0].comments[0].author, "bob");
    }

    #[test]
    fn threads_sort_by_when_they_opened_and_other_types_are_refused() {
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let object = ObjectId::from_string("root");
        let (late, _) = doc
            .transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", "late", "2026-10-19T11:00:00Z")))
            .unwrap();
        let (early, _) = doc
            .transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", "early", "2026-10-19T09:00:00Z")))
            .unwrap();
        assert_eq!(threads(&doc).unwrap().iter().map(|thread| thread.id.clone()).collect::<Vec<_>>(), vec![early, late.clone()]);
        // A comment is not a thread.
        let comment = doc.list(&late, "comments").unwrap().remove(0);
        assert!(doc.transact(&Origin::person("a"), |tx| set_resolved(tx, &comment, true)).is_err());
        assert!(is_comment_type("Comment") && is_comment_type("CommentThread") && !is_comment_type("Doc"));
    }

    #[test]
    fn a_schema_without_comments_has_none_and_refuses_to_add_one() {
        let schema = Arc::new(
            Schema::parse(r#"{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": { "Doc": { "fields": {} } } }"#).unwrap(),
        );
        let mut kdm_state = KdmState::create(schema, DocId::new(), ActorId::random()).unwrap();
        assert!(threads(&kdm_state).unwrap().is_empty());
        let object = ObjectId::from_string("root");
        assert!(kdm_state.transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", "x", "t"))).is_err());
    }

    #[test]
    fn an_anchor_is_one_structure_and_names_a_place() {
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let pinned = CommentAnchor {
            page: Some("artboard-2".into()),
            point: Some(AnchorPoint { x: 12.5, y: 40.5 }),
            label: Some("Artboard 2".into()),
            ..CommentAnchor::default()
        };
        let (thread, _) = doc.transact(&Origin::person("a"), |tx| add_thread(tx, &pinned, &said("a", "here", "2026-12-01T09:00:00Z"))).unwrap();
        let found = threads(&doc).unwrap();
        assert_eq!(found[0].anchor, serde_json::json!({ "page": "artboard-2", "point": { "x": 12.5, "y": 40.5 }, "label": "Artboard 2" }));
        assert_eq!(found[0].anchor(), Some(pinned));
        assert!(doc.transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::default(), &said("a", "nowhere", "t"))).is_err());
        // An anchor that names neither objects nor a page reads as none.
        let stored = CommentThread { id: thread, anchor: serde_json::json!({ "object": "root" }), resolved: false, comments: Vec::new() };
        assert_eq!(stored.anchor(), None);
    }

    /// `area` (photo), `time` (motion) and `node` (design) are members of the one anchor
    /// (comments-by-hand-1216 D11): stored and read back as they are, and held to their
    /// description by the conformance check.
    #[test]
    fn an_anchor_keeps_its_area_time_and_node() {
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let anchor = CommentAnchor {
            page: Some("image".into()),
            area: Some(AnchorArea { x: 10.0, y: 20.0, width: 30.5, height: 40.0 }),
            time: Some(254_016_000_000),
            node: Some(7),
            ..CommentAnchor::default()
        };
        doc.transact(&Origin::person("a"), |tx| add_thread(tx, &anchor, &said("a", "here", "2026-12-16T09:00:00Z"))).unwrap();
        let found = threads(&doc).unwrap();
        assert_eq!(
            found[0].anchor,
            serde_json::json!({ "page": "image", "area": { "x": 10, "y": 20, "width": 30.5, "height": 40 }, "time": 254_016_000_000_i64, "node": 7 })
        );
        assert_eq!(found[0].anchor(), Some(anchor));
        let definition = CommentAnchor::definition();
        assert_eq!(definition["members"]["time"]["type"], "kdm.Tick");
        assert_eq!(definition["members"]["node"]["kind"], "integer");
        assert_eq!(definition["members"]["area"]["members"]["width"]["kind"], "number");
        let types = serde_json::from_value(Value::Object(crate::conformance::kdm_type_definitions())).unwrap();
        let shared = crate::conformance::SharedTypes::new(types).unwrap();
        assert_eq!(shared.check_type("kdm.CommentAnchor", &found[0].anchor), Vec::new());
        assert!(
            !shared.check_type("kdm.CommentAnchor", &serde_json::json!({ "page": "p", "area": { "x": 1, "y": 2 } })).is_empty(),
            "an area has its size"
        );
        assert!(!shared.check_type("kdm.CommentAnchor", &serde_json::json!({ "page": "p", "time": 1.5 })).is_empty(), "a time is in ticks");
    }

    fn with_mentions() -> Arc<Schema> {
        let mut comment: Value = serde_json::from_str(COMMENT_TYPE_JSON).unwrap();
        comment["fields"]["mentions"] = serde_json::from_str(COMMENT_MENTIONS_FIELD_JSON).unwrap();
        let text = format!(
            r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {{ "Doc": {{ "fields": {{ "body": {{ "kind": "text" }} }} }}, "CommentThread": {COMMENT_THREAD_TYPE_DESCRIBED_JSON}, "Comment": {comment} }} }}"#
        );
        Arc::new(Schema::parse(&text).unwrap())
    }

    fn mention(person: &str, start: u64, length: u64) -> CommentMention {
        CommentMention { person: person.into(), name: person.to_uppercase(), start, length }
    }

    /// KitModel M23, CM-C11: a comment keeps the people its text mentions and where, in UTF-16
    /// units of its body, in a kit whose `Comment` declares `mentions`; they read back in order,
    /// an empty list leaves the field out, and a schema without the field keeps none.
    #[test]
    fn a_comment_keeps_its_mentions_where_the_schema_declares_them() {
        let mut doc = KdmState::create(with_mentions(), DocId::new(), ActorId::random()).unwrap();
        let object = ObjectId::from_string("root");
        // "😀" is two UTF-16 units: "@Bo" starts at 3, "@Ann" at 10.
        let body = "😀 @Bo and @Ann, look";
        let mentions = vec![mention("u:ann", 10, 4), mention("u:bo", 3, 3)];
        let (_, first) = doc
            .transact(&Origin::person("alice"), |tx| {
                let (thread, first) = add_thread(tx, &CommentAnchor::object(&object), &said("alice", body, "2026-12-15T09:00:00Z"))?;
                set_mentions(tx, &first, &mentions)?;
                Ok((thread, first))
            })
            .unwrap();
        let read = &threads(&doc).unwrap()[0].comments[0];
        assert_eq!(read.mentions, vec![mention("u:bo", 3, 3), mention("u:ann", 10, 4)]);
        assert_eq!(
            doc.get(&first, "mentions").unwrap(),
            serde_json::json!([
                { "person": "u:bo", "name": "U:BO", "start": 3, "length": 3 },
                { "person": "u:ann", "name": "U:ANN", "start": 10, "length": 4 }
            ])
        );
        doc.transact(&Origin::person("alice"), |tx| set_mentions(tx, &first, &[])).unwrap();
        assert!(threads(&doc).unwrap()[0].comments[0].mentions.is_empty());
        assert_eq!(doc.get(&first, "mentions").unwrap(), Value::Null);

        // Without the field: none read, and none written.
        let mut plain = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let (_, comment) =
            plain.transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", "@Bo", "t"))).unwrap();
        assert!(threads(&plain).unwrap()[0].comments[0].mentions.is_empty());
        assert!(plain.transact(&Origin::person("a"), |tx| set_mentions(tx, &comment, &[mention("u:bo", 0, 3)])).is_err());
    }

    /// Mentions fit their body: a person, at least one unit, inside the body, between characters,
    /// none over another; a thread is not a comment.
    #[test]
    fn mentions_that_do_not_fit_the_body_are_refused() {
        let body = "😀 @Bo";
        assert_eq!(CommentMention::problem(body, &[mention("u:bo", 3, 3)]), None);
        assert_eq!(CommentMention::problem(body, &[]), None);
        for (bad, says) in [
            (vec![mention(" ", 3, 3)], "names no person"),
            (vec![mention("u:bo", 3, 0)], "covers nothing"),
            (vec![mention("u:bo", 3, 4)], "past the body's 6 UTF-16 units"),
            (vec![mention("u:bo", 1, 2)], "inside a character"),
            (vec![mention("u:bo", 3, 3), mention("u:ann", 4, 1)], "covers another mention"),
        ] {
            let problem = CommentMention::problem(body, &bad).unwrap_or_default();
            assert!(problem.contains(says), "{problem}");
        }
        // A mention covers `@` and the name, letter case aside (CM-C13).
        let named = |name: &str, start, length| CommentMention { person: "u:bo".into(), name: name.into(), start, length };
        assert_eq!(CommentMention::name_problem(body, &[named("bo", 3, 3)]), None);
        assert!(CommentMention::name_problem(body, &[named("Ada", 3, 3)]).is_some_and(|problem| problem.contains("not \"@Ada\"")));
        assert!(CommentMention::name_problem(body, &[named(" ", 3, 3)]).is_some_and(|problem| problem.contains("no `name`")));
        let mut doc = KdmState::create(with_mentions(), DocId::new(), ActorId::random()).unwrap();
        let object = ObjectId::from_string("root");
        let (thread, comment) =
            doc.transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", body, "t"))).unwrap();
        assert!(doc.transact(&Origin::person("a"), |tx| set_mentions(tx, &comment, &[mention("u:bo", 3, 9)])).is_err());
        assert!(doc.transact(&Origin::person("a"), |tx| set_mentions(tx, &thread, &[])).is_err());
        assert!(threads(&doc).unwrap()[0].comments[0].mentions.is_empty());
    }

    /// A comment whose time is not known (one a file gives without a date) has no `created`: the
    /// field is left out, not written `""`, and reads back as `None`; its thread sorts first.
    #[test]
    fn a_comment_without_a_time_has_no_created() {
        let mut doc = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap();
        let object = ObjectId::from_string("root");
        let (dated, _) = doc
            .transact(&Origin::person("a"), |tx| add_thread(tx, &CommentAnchor::object(&object), &said("a", "dated", "2026-10-19T09:00:00Z")))
            .unwrap();
        let undated = NewComment { created: None, ..said("b", "from the file", "") };
        let (thread, comment) = doc.transact(&Origin::person("b"), |tx| add_thread(tx, &CommentAnchor::object(&object), &undated)).unwrap();
        assert_eq!(doc.get(&comment, "created").unwrap(), Value::Null);
        assert!(!doc.state_json().unwrap().to_string().contains(r#""created":"""#), "no empty time is stored");
        let found = threads(&doc).unwrap();
        assert_eq!(found.iter().map(|thread| thread.id.clone()).collect::<Vec<_>>(), vec![thread, dated]);
        assert_eq!((found[0].comments[0].created.as_deref(), found[1].comments[0].created.as_deref()), (None, Some("2026-10-19T09:00:00Z")));
    }
}
