// Copied from kition-sdk crates/kition-kdm/src/file_fork.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A file as a new document (`KitModel` M7a; Kit Process Protocol `file.fork`, section 5.6;
//! `KitTemplates 1.0` TI1): the one code path the headless executable's `file.fork` and
//! `template.instantiate` (through `kition-kit-server`) and the WebAssembly engine's static
//! `forkFile` (through `kition-kit`) run, so the page and headless cannot drift.
//!
//! The kit's code only finds the KDM state's bytes in its container and writes others in their
//! place; this module loads the KDM state (which checks it), copies it under a new id with no
//! history ([`KdmState::copy_as_new_document`]) and asks the container to hold the copy's content.
//! A file that holds no KDM state comes back unchanged, and no Kition id is written into it.

use std::sync::Arc;

use crate::{ActorId, DocId, KdmError, KdmState, Schema};

/// Why [`fork_file`] failed.
#[derive(Debug)]
pub enum FileForkError<E> {
    /// The kit's container refused the file (finding or replacing its KDM state).
    Container(E),
    /// The KDM state the container found does not load: the file is damaged, never read as one
    /// without a KDM state.
    Damaged(KdmError),
    /// Copying or writing the copy failed (a fault of the KDM, not of the file).
    Copy(KdmError),
}

impl<E: std::fmt::Display> std::fmt::Display for FileForkError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Container(error) => write!(f, "{error}"),
            Self::Damaged(error) => write!(f, "the file's KDM state is damaged: {error}"),
            Self::Copy(error) => write!(f, "the file's KDM state could not be copied: {error}"),
        }
    }
}

/// `file` as a new document. `find` answers the KDM state's bytes (KDM content or a snapshot) in
/// `file`, or `None` when it holds none; `replace` answers `file` with its KDM state replaced by
/// the given content, everything else as it was. Answers the new bytes and the new document's id,
/// or `file` unchanged and `None` when it holds no KDM state.
pub fn fork_file<E>(
    file: &[u8],
    schema: Arc<Schema>,
    find: impl FnOnce(&[u8]) -> Result<Option<Vec<u8>>, E>,
    replace: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, E>,
) -> Result<(Vec<u8>, Option<DocId>), FileForkError<E>> {
    let Some(embedded) = find(file).map_err(FileForkError::Container)? else { return Ok((file.to_vec(), None)) };
    let source = KdmState::load(schema, &embedded, ActorId::random()).map_err(FileForkError::Damaged)?;
    let doc_id = DocId::new();
    let copy = source.copy_as_new_document(doc_id, ActorId::random()).map_err(FileForkError::Copy)?;
    let content = copy.content_snapshot().map_err(FileForkError::Copy)?;
    Ok((replace(file, &content).map_err(FileForkError::Container)?, Some(doc_id)))
}

/// `file` without the comments its KDM state holds (`KitTemplates 1.0` TI5: a document made from a
/// template holds none of the template author's comments unless the caller keeps them): every
/// comment thread deleted with its comments ([`crate::comment::delete_thread`]), and any comment
/// left outside a thread, in one transaction of the loaded KDM state, whose content `replace`
/// writes in place of the old. The same document id, every other object kept. `find` and
/// `replace` are the container functions [`fork_file`] takes. A file that holds no KDM state, or
/// one that holds no comment, comes back unchanged.
pub fn drop_comments<E>(
    file: &[u8],
    schema: Arc<Schema>,
    find: impl FnOnce(&[u8]) -> Result<Option<Vec<u8>>, E>,
    replace: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, FileForkError<E>> {
    use crate::comment::{COMMENT_THREAD_TYPE, COMMENT_TYPE, delete_thread};
    let Some(embedded) = find(file).map_err(FileForkError::Container)? else { return Ok(file.to_vec()) };
    let mut kdm_state = KdmState::load(schema, &embedded, ActorId::random()).map_err(FileForkError::Damaged)?;
    let threads = kdm_state.objects_of_type(COMMENT_THREAD_TYPE);
    let comments = kdm_state.objects_of_type(COMMENT_TYPE);
    if threads.is_empty() && comments.is_empty() {
        return Ok(file.to_vec());
    }
    kdm_state
        .transact(&crate::Origin::system("template.instantiate"), |tx| {
            for thread in &threads {
                delete_thread(tx, thread)?;
            }
            for comment in &comments {
                if tx.exists(comment) {
                    tx.delete(comment)?;
                }
            }
            Ok(())
        })
        .map_err(FileForkError::Copy)?;
    let content = kdm_state.content_snapshot().map_err(FileForkError::Copy)?;
    replace(file, &content).map_err(FileForkError::Container)
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;
    use crate::Origin;

    const SCHEMA: &str = r#"{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Page",
        "types": { "Page": { "fields": { "title": { "kind": "string" } } } } }"#;

    fn schema() -> Arc<Schema> {
        Arc::new(Schema::parse(SCHEMA).unwrap_or_else(|error| panic!("{error}")))
    }

    /// A container of a header, then the KDM state after a zero byte.
    fn find(file: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if !file.starts_with(b"TEST") {
            return Err("not a test file".into());
        }
        Ok(file.iter().position(|byte| *byte == 0).and_then(|at| file.get(at + 1..)).map(<[u8]>::to_vec))
    }

    fn replace(file: &[u8], content: &[u8]) -> Result<Vec<u8>, String> {
        let at = file.iter().position(|byte| *byte == 0).unwrap_or(file.len());
        Ok([file.get(..at).unwrap_or_default(), &[0], content].concat())
    }

    fn file() -> (Vec<u8>, DocId) {
        let mut kdm_state = KdmState::create(schema(), DocId::new(), ActorId::random()).unwrap_or_else(|error| panic!("{error}"));
        kdm_state
            .transact(&Origin::person("person:test"), |tx| {
                let mut fields = Map::new();
                fields.insert("title".into(), "Kept".into());
                tx.create("Page", fields).map(|_| ())
            })
            .unwrap_or_else(|error| panic!("{error}"));
        let snapshot = kdm_state.snapshot().unwrap_or_else(|error| panic!("{error}"));
        ([b"TEST header\0".as_slice(), &snapshot].concat(), kdm_state.doc_id())
    }

    fn id_of(file: &[u8]) -> DocId {
        let embedded = find(file).unwrap_or_else(|error| panic!("{error}")).unwrap_or_else(|| panic!("a KDM state"));
        KdmState::load(schema(), &embedded, ActorId::random()).unwrap_or_else(|error| panic!("{error}")).doc_id()
    }

    #[test]
    fn a_file_with_a_kdm_state_forks_under_a_new_id_each_time_and_keeps_the_rest() {
        let (bytes, id) = file();
        let (first, first_id) = fork_file(&bytes, schema(), find, replace).unwrap_or_else(|error| panic!("{error}"));
        let (second, second_id) = fork_file(&bytes, schema(), find, replace).unwrap_or_else(|error| panic!("{error}"));
        let (first_id, second_id) = (first_id.unwrap_or_else(|| panic!("an id")), second_id.unwrap_or_else(|| panic!("an id")));
        assert!(first_id != id && second_id != id && first_id != second_id, "three different internal ids");
        assert_eq!((id_of(&first), id_of(&second)), (first_id, second_id), "the id answered is the one in the file");
        assert!(first.starts_with(b"TEST header\0") && second.starts_with(b"TEST header\0"), "the container's rest is kept");
        let loaded =
            KdmState::load(schema(), &find(&first).ok().flatten().unwrap_or_default(), ActorId::random()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(loaded.content_snapshot().ok().map(|bytes| String::from_utf8_lossy(&bytes).contains("Kept")), Some(true));
    }

    #[test]
    fn a_file_without_a_kdm_state_comes_back_unchanged_and_a_damaged_one_is_refused() {
        let plain = b"TEST without a KDM state".to_vec();
        assert_eq!(fork_file(&plain, schema(), find, replace).unwrap_or_else(|error| panic!("{error}")), (plain, None));
        assert!(matches!(fork_file(b"TEST\0not KDM", schema(), find, replace), Err(FileForkError::Damaged(_))));
        assert!(matches!(fork_file(b"other", schema(), find, replace), Err(FileForkError::Container(_))));
    }

    #[test]
    fn comments_are_dropped_from_the_same_document_and_a_file_without_any_comes_back_unchanged() {
        use crate::comment::{COMMENT_THREAD_TYPE_JSON, COMMENT_TYPE_JSON, CommentAnchor, NewComment, add_thread, reply, threads};
        let schema = Arc::new(
            Schema::parse(&format!(
                r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Page", "types": {{
                    "Page": {{ "fields": {{ "title": {{ "kind": "string" }} }} }},
                    "CommentThread": {COMMENT_THREAD_TYPE_JSON}, "Comment": {COMMENT_TYPE_JSON} }} }}"#
            ))
            .unwrap_or_else(|error| panic!("{error}")),
        );
        let mut kdm_state = KdmState::create(Arc::clone(&schema), DocId::new(), ActorId::random()).unwrap_or_else(|error| panic!("{error}"));
        let note = |body: &str| NewComment { author: "ann".into(), name: None, body: body.into(), created: None };
        kdm_state
            .transact(&Origin::person("person:test"), |tx| {
                let mut fields = Map::new();
                fields.insert("title".into(), "Kept".into());
                let page = tx.create("Page", fields)?;
                let anchor = CommentAnchor { ids: vec![page.to_string()], ..CommentAnchor::default() };
                let (thread, _) = add_thread(tx, &anchor, &note("Replace the name"))?;
                reply(tx, &thread, &note("Done"))?;
                add_thread(tx, &anchor, &note("Check the date")).map(|_| ())
            })
            .unwrap_or_else(|error| panic!("{error}"));
        let content = kdm_state.content_snapshot().unwrap_or_else(|error| panic!("{error}"));
        let bytes = [b"TEST header\0".as_slice(), &content].concat();
        let load = |file: &[u8]| {
            KdmState::load(Arc::clone(&schema), &find(file).ok().flatten().unwrap_or_default(), ActorId::random())
                .unwrap_or_else(|error| panic!("{error}"))
        };
        assert_eq!(threads(&load(&bytes)).map(|threads| threads.len()).ok(), Some(2));

        let dropped = drop_comments(&bytes, Arc::clone(&schema), find, replace).unwrap_or_else(|error| panic!("{error}"));
        let loaded = load(&dropped);
        assert!(loaded.objects_of_type(crate::comment::COMMENT_THREAD_TYPE).is_empty(), "no thread left");
        assert!(loaded.objects_of_type(crate::comment::COMMENT_TYPE).is_empty(), "no comment left");
        assert_eq!(loaded.doc_id(), kdm_state.doc_id(), "the same document");
        assert_eq!(loaded.objects_of_type("Page").len(), 1, "every other object kept");
        assert!(dropped.starts_with(b"TEST header\0"), "the container's rest is kept");

        // Nothing to drop: the bytes as they were.
        assert_eq!(drop_comments(&dropped, Arc::clone(&schema), find, replace).ok(), Some(dropped.clone()));
        let plain = b"TEST without a KDM state".to_vec();
        assert_eq!(drop_comments(&plain, Arc::clone(&schema), find, replace).ok(), Some(plain));
        assert!(matches!(drop_comments(b"TEST\0not KDM", schema, find, replace), Err(FileForkError::Damaged(_))));
    }
}
