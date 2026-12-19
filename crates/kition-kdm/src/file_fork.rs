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
}
