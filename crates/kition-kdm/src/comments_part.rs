// Copied from kition-sdk crates/kition-kdm/src/comments_part.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The comments part of a document's data, `comments.json` (document-data standard section 5):
//! the document's comment threads as `comment.list` reads them, with each comment's mentions,
//! beside the KDM state and written in the same commit.
//!
//! ```json
//! { "format": "kition-comments/1", "role": "home", "file": { "sha256": "…" },
//!   "threads": [ { "id": "thread:…", "anchor": { "ids": ["…"] }, "resolved": false,
//!                  "comments": [ { "id": "comment:…", "author": "u_42", "body": "…" } ] } ] }
//! ```
//!
//! `role` says which copy is authoritative ([`CommentsRole`]); `file.sha256` is the hash of the
//! file's content when the part was written, so a host sees that the file changed outside it. The
//! part is public: a host reads it without starting the kit (an inbox, unread counts, search).
//!
//! [`parse`] is the one reader, for every host and the kit: it checks the format, the ids, each
//! anchor ([`check_anchor`], the checks of the Kit UI protocol's `parseCommentAnchor`), the
//! mentions against their body ([`CommentMention::problem`], [`CommentMention::name_problem`]) and the sizes ([`PART_LIMIT`] and the
//! others), and refuses the whole part on the first problem. Members it does not know are left
//! out; an anchor is kept as written (a kit's own anchor members included).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::comment::CommentMention;

/// The part's format.
pub const FORMAT: &str = "kition-comments/1";
/// The largest part, in bytes of JSON.
pub const PART_LIMIT: usize = 8 * 1024 * 1024;
/// The most threads a part holds.
pub const THREADS_LIMIT: usize = 10_000;
/// The most comments one thread holds.
pub const COMMENTS_LIMIT: usize = 1_000;
/// The longest thread or comment id, author, and `created`, in UTF-16 code units.
pub const ID_LIMIT: usize = 256;
/// The longest comment body, in characters (the comment commands' `MAX_BODY`).
pub const BODY_LIMIT: usize = 10_000;
/// The longest display name, in characters (the comment commands' `MAX_NAME`).
pub const NAME_LIMIT: usize = 200;
/// The most `ids` an anchor names (the Kit UI protocol's `ANCHOR_IDS_LIMIT`).
pub const ANCHOR_IDS_LIMIT: usize = 256;
/// The longest anchor `quote` and `label`, in UTF-16 code units (`ANCHOR_TEXT_LIMIT`).
pub const ANCHOR_TEXT_LIMIT: usize = 500;

/// Which copy of the comments is authoritative (standard section 5, "以谁为准").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommentsRole {
    /// The file's format has no place for comments (`.md`, `.html`, `.dxf`): this part is their
    /// home. On opening, the KDM state's threads are brought in line with it.
    Home,
    /// The file holds the comments (`.docx`, `.pdf`, a `.k*` file): the file wins, and the part
    /// only gives back what the file cannot hold (authors' and mentioned people's user ids).
    Mirror,
}

/// The file the part was written with: the SHA-256 of its content, lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentsFile {
    pub sha256: String,
}

/// One comment, as `comment.list` reads it, with its mentions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitionComment {
    /// `comment:<identity>` for a kit on the shared comment commands.
    pub id: String,
    /// The principal who wrote it, as the host names people.
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<CommentMention>,
}

/// One thread, as `comment.list` reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitionCommentThread {
    /// `thread:<identity>` for a kit on the shared comment commands.
    pub id: String,
    /// The anchor as the kit stores it: a `kdm.CommentAnchor` ([`check_anchor`]).
    pub anchor: Value,
    #[serde(default)]
    pub resolved: bool,
    /// The kit could not find the anchor's place when it listed the thread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub orphaned: bool,
    pub comments: Vec<KitionComment>,
}

/// The comments part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitionComments {
    pub format: String,
    pub role: CommentsRole,
    pub file: CommentsFile,
    pub threads: Vec<KitionCommentThread>,
}

impl KitionComments {
    /// A part of `role` for the file whose content hashes to `sha256`, from a `comment.list`
    /// answer (`{ threads }`), checked as [`parse`] checks one.
    pub fn from_list(role: CommentsRole, sha256: &str, list: &Value) -> Result<Self, String> {
        let threads = list.get("threads").cloned().ok_or("a comment.list answer has `threads`")?;
        let threads: Vec<KitionCommentThread> = serde_json::from_value(threads).map_err(|error| format!("the threads do not read: {error}"))?;
        let part = Self { format: FORMAT.to_owned(), role, file: CommentsFile { sha256: sha256.to_owned() }, threads };
        check(&part)?;
        Ok(part)
    }

    /// The part as `comments.json` holds it.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// Reads and checks a comments part ([`check`]); refuses one larger than [`PART_LIMIT`].
pub fn parse(bytes: &[u8]) -> Result<KitionComments, String> {
    if bytes.len() > PART_LIMIT {
        return Err(format!("the comments part is {} bytes, more than {PART_LIMIT}", bytes.len()));
    }
    let part: KitionComments = serde_json::from_slice(bytes).map_err(|error| format!("the comments part does not read: {error}"))?;
    check(&part)?;
    Ok(part)
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// No control or bidirectional formatting characters (UI-V3).
fn is_line(text: &str) -> bool {
    !text.chars().any(|c| c.is_control() || is_bidi(c))
}

/// Lines and tabs allowed, no other control or bidirectional formatting characters.
fn is_body(text: &str) -> bool {
    !text.chars().any(|c| (c.is_control() && c != '\n' && c != '\t' && c != '\r') || is_bidi(c))
}

fn is_bidi(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')
}

fn line(text: &str, limit: usize) -> bool {
    !text.is_empty() && utf16_len(text) <= limit && is_line(text)
}

/// Checks a part: its format, a 64-digit lowercase hex `file.sha256`, at most [`THREADS_LIMIT`]
/// threads of 1 to [`COMMENTS_LIMIT`] comments, ids of one line and at most [`ID_LIMIT`] units,
/// each id once, a well-formed anchor ([`check_anchor`]), bodies of at most [`BODY_LIMIT`]
/// characters, names of at most [`NAME_LIMIT`], and mentions that fit their body.
pub fn check(part: &KitionComments) -> Result<(), String> {
    if part.format != FORMAT {
        return Err(format!("the comments part's format is {:?}, not {FORMAT:?}", part.format));
    }
    let sha = &part.file.sha256;
    if sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
        return Err("`file.sha256` is the file's SHA-256, 64 lowercase hex digits".into());
    }
    if part.threads.len() > THREADS_LIMIT {
        return Err(format!("the comments part has {} threads, more than {THREADS_LIMIT}", part.threads.len()));
    }
    let mut ids = std::collections::BTreeSet::new();
    for thread in &part.threads {
        if !line(&thread.id, ID_LIMIT) || !ids.insert(thread.id.as_str()) {
            return Err(format!("thread {:?}: an id is one line of at most {ID_LIMIT} units, each once", thread.id));
        }
        check_anchor(&thread.anchor).map_err(|why| format!("thread {:?}: {why}", thread.id))?;
        if thread.comments.is_empty() || thread.comments.len() > COMMENTS_LIMIT {
            return Err(format!("thread {:?} has {} comments: 1 to {COMMENTS_LIMIT}", thread.id, thread.comments.len()));
        }
        for comment in &thread.comments {
            let label = format!("comment {:?}", comment.id);
            if !line(&comment.id, ID_LIMIT) || !ids.insert(comment.id.as_str()) {
                return Err(format!("{label}: an id is one line of at most {ID_LIMIT} units, each once"));
            }
            if utf16_len(&comment.author) > ID_LIMIT || !is_line(&comment.author) {
                return Err(format!("{label}: `author` is one line of at most {ID_LIMIT} units"));
            }
            if comment.name.as_deref().is_some_and(|name| name.chars().count() > NAME_LIMIT || !is_line(name)) {
                return Err(format!("{label}: `name` is one line of at most {NAME_LIMIT} characters"));
            }
            if comment.body.chars().count() > BODY_LIMIT || !is_body(&comment.body) {
                return Err(format!("{label}: `body` is at most {BODY_LIMIT} characters, without control characters"));
            }
            if comment.created.as_deref().is_some_and(|created| !line(created, ID_LIMIT)) {
                return Err(format!("{label}: `created` is one line (ISO 8601 UTC)"));
            }
            if let Some(problem) =
                CommentMention::problem(&comment.body, &comment.mentions).or_else(|| CommentMention::name_problem(&comment.body, &comment.mentions))
            {
                return Err(format!("{label}: {problem}"));
            }
        }
    }
    Ok(())
}

/// Checks a stored anchor as the Kit UI protocol's `parseCommentAnchor` does (UI-V3): an object
/// naming 1 to [`ANCHOR_IDS_LIMIT`] string `ids` of one line, or a `page`, or both; a `field` of
/// one line; a `range` of integers with `start <= end`; a `point` and an `area` of finite numbers,
/// the area's size not below zero; an integer `time` and a `node` not below zero; a `quote` and a
/// `label` of at most [`ANCHOR_TEXT_LIMIT`] units (the label one line). Other members are the
/// kit's and are not checked.
pub fn check_anchor(value: &Value) -> Result<(), String> {
    let Some(anchor) = value.as_object() else { return Err("the anchor is an object".into()) };
    let present = |key: &str| anchor.get(key).filter(|value| !value.is_null());
    let finite = |value: Option<&Value>| value.and_then(Value::as_f64).is_some_and(f64::is_finite);
    if let Some(ids) = present("ids") {
        let ids = ids.as_array().ok_or("`anchor.ids` is a list of ids")?;
        if ids.is_empty() || ids.len() > ANCHOR_IDS_LIMIT || !ids.iter().all(|id| id.as_str().is_some_and(|id| line(id, 256))) {
            return Err(format!("`anchor.ids` is 1 to {ANCHOR_IDS_LIMIT} ids of one line"));
        }
    }
    for key in ["field", "page"] {
        if present(key).is_some_and(|text| !text.as_str().is_some_and(|text| line(text, 256))) {
            return Err(format!("`anchor.{key}` is one line"));
        }
    }
    if let Some(range) = present("range") {
        let (start, end) = (range.get("start").and_then(Value::as_u64), range.get("end").and_then(Value::as_u64));
        if !matches!((start, end), (Some(start), Some(end)) if start <= end) {
            return Err("`anchor.range` is { start, end }, whole numbers, start <= end".into());
        }
    }
    if present("point").is_some_and(|point| !finite(point.get("x")) || !finite(point.get("y"))) {
        return Err("`anchor.point` is { x, y }, finite numbers".into());
    }
    if let Some(area) = present("area") {
        let size = |key: &str| area.get(key).and_then(Value::as_f64).is_some_and(|n| n.is_finite() && n >= 0.0);
        if !finite(area.get("x")) || !finite(area.get("y")) || !size("width") || !size("height") {
            return Err("`anchor.area` is { x, y, width, height }, finite numbers, the size not below zero".into());
        }
    }
    if present("time").is_some_and(|time| time.as_i64().is_none()) {
        return Err("`anchor.time` is a whole number of ticks".into());
    }
    if present("node").is_some_and(|node| node.as_u64().is_none()) {
        return Err("`anchor.node` is a whole number, not below zero".into());
    }
    for key in ["quote", "label"] {
        if let Some(text) = present(key) {
            let ok =
                text.as_str().is_some_and(|text| utf16_len(text) <= ANCHOR_TEXT_LIMIT && if key == "label" { is_line(text) } else { is_body(text) });
            if !ok {
                return Err(format!("`anchor.{key}` is text of at most {ANCHOR_TEXT_LIMIT} units"));
            }
        }
    }
    if present("ids").is_none() && present("page").is_none() {
        return Err("the anchor names `ids`, a `page`, or both".into());
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    const SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn part(threads: Value) -> Value {
        json!({ "format": FORMAT, "role": "home", "file": { "sha256": SHA }, "threads": threads })
    }

    fn thread() -> Value {
        json!({
            "id": "thread:t1",
            "anchor": { "ids": ["p1"], "field": "body", "range": { "start": 2, "end": 5 }, "quote": "abc", "kitOwn": 7 },
            "resolved": false,
            "comments": [{ "id": "comment:c1", "author": "u_42", "name": "Ada", "body": "@Bo right?", "created": "2026-12-18T09:30:00Z",
                           "mentions": [{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }] }]
        })
    }

    /// A part reads as written, its anchor whole (the kit's own members too), and writes back the same.
    #[test]
    fn reads_and_writes_a_part() {
        let value = part(json!([thread()]));
        let read = parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(read.role, CommentsRole::Home);
        assert_eq!(read.threads[0].anchor["kitOwn"], json!(7));
        assert_eq!(read.threads[0].comments[0].mentions[0].person, "u_7");
        assert_eq!(serde_json::from_slice::<Value>(&read.to_json()).unwrap(), value);
    }

    /// The whole part is refused for one bad thread, comment, anchor, mention, id or format.
    #[test]
    fn refuses_a_malformed_part() {
        let refused = |value: Value| parse(&serde_json::to_vec(&value).unwrap()).is_err();
        assert!(refused(json!({ "format": "kition-comments/2", "role": "home", "file": { "sha256": SHA }, "threads": [] })));
        assert!(refused(json!({ "format": FORMAT, "role": "home", "file": { "sha256": "ABC" }, "threads": [] })));
        assert!(refused(json!({ "format": FORMAT, "role": "owner", "file": { "sha256": SHA }, "threads": [] })));
        let mut no_place = thread();
        no_place["anchor"] = json!({ "quote": "abc" });
        assert!(refused(part(json!([no_place]))));
        let mut backwards = thread();
        backwards["anchor"]["range"] = json!({ "start": 5, "end": 2 });
        assert!(refused(part(json!([backwards]))));
        let mut outside = thread();
        outside["comments"][0]["mentions"][0]["length"] = json!(40);
        assert!(refused(part(json!([outside]))));
        let mut misnamed = thread();
        misnamed["comments"][0]["mentions"][0]["name"] = json!("Ada");
        assert!(refused(part(json!([misnamed]))), "a mention covers `@` and its name");
        let mut other_case = thread();
        other_case["comments"][0]["mentions"][0]["name"] = json!("bo");
        assert!(!refused(part(json!([other_case]))), "letter case aside");
        let mut empty = thread();
        empty["comments"] = json!([]);
        assert!(refused(part(json!([empty]))));
        assert!(refused(part(json!([thread(), thread()]))), "an id appears once");
        let mut bidi = thread();
        bidi["comments"][0]["name"] = json!("Ada\u{202e}");
        assert!(refused(part(json!([bidi]))));
        assert!(!refused(part(json!([]))));
    }
}
