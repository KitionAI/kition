//! Which document a workspace file is: the index's, or the document whose file was renamed, moved or
//! restored outside Kition and has the same content (document-data standard section 6;
//! `kition-document-store` recognises it), and which paths of the workspace exist.

use std::fs;
use std::io;
use std::path::Path;

use kition_document_store::{Access, DocumentStore, normalize_relative};
use serde_json::{Value, json};

use super::prepare;
use crate::request::Request;
use crate::workspace::safety::{invalid, join_relative};

/// The id of the workspace file at `path`, now bound to it; `None` when it is a new document. A
/// Kition that does not hold the store lock only answers the index's: it changes no binding.
pub fn recognize(root: &Path, access: Access, path: &str) -> io::Result<Option<String>> {
    let store = DocumentStore::new(root);
    match access {
        Access::Writer => store.recognize(path),
        Access::ReadOnly => store.file_id(path),
    }
}

/// `{ path, expected_root? }` to `{ file_id }`, `null` for a new document.
pub fn recognize_request(root: &Path, access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let file_id = recognize(root, access, &request.str("path"))?;
    Ok(json!({ "file_id": file_id }))
}

/// Which of `paths` name something in the workspace: a file, a link, a
/// folder, whatever the workspace's file tree leaves out (hidden names,
/// links, formats no kit opens). A path that is not a workspace path names
/// nothing. What prunes the index asks this before it takes a path's file for
/// gone, so a document whose file is there never loses its data.
pub fn existing(root: &Path, paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| {
            normalize_relative(path).is_ok_and(|normalized| normalized == **path)
                && fs::symlink_metadata(join_relative(root, path)).is_ok()
        })
        .cloned()
        .collect()
}

/// `{ paths, expected_root? }` to `{ existing }` (see `existing`).
pub fn existing_request(root: &Path, _access: Access, request: &Request) -> io::Result<Value> {
    prepare(root, request)?;
    let Some(paths) = request.value("paths").and_then(Value::as_array) else {
        return Err(invalid("paths must be a list"));
    };
    let paths: Vec<String> = paths
        .iter()
        .filter_map(|path| path.as_str().map(str::to_owned))
        .collect();
    Ok(json!({ "existing": existing(root, &paths) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::docstore::write_index;
    use kition_document_store::{Save, Write};

    const W: Access = Access::Writer;

    fn store(root: &Path) -> DocumentStore {
        DocumentStore::new(root)
    }

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn workspace() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path().join("workspace");
        ok(fs::create_dir_all(&root));
        (dir, root)
    }

    /// Hidden files, links, and formats the file tree does not list exist;
    /// paths outside the workspace do not.
    #[test]
    fn answers_the_paths_that_exist_whatever_the_tree_lists() {
        let (_dir, root) = workspace();
        ok(fs::create_dir_all(root.join(".notes")));
        ok(fs::write(root.join(".notes/a.md"), b"a"));
        ok(fs::write(root.join("data.unknownformat"), b"b"));
        #[cfg(unix)]
        ok(std::os::unix::fs::symlink(
            root.join("data.unknownformat"),
            root.join("link.md"),
        ));
        let paths = [
            ".notes/a.md",
            "data.unknownformat",
            "gone.md",
            "../outside.md",
            "link.md",
        ]
        .map(str::to_owned);
        let mut expected = vec![".notes/a.md".to_owned(), "data.unknownformat".to_owned()];
        if cfg!(unix) {
            expected.push("link.md".to_owned());
        }
        assert_eq!(existing(&root, &paths), expected);
    }

    /// Writes `content` to `path`, a KDM state for it under `file_id`, and the index entry.
    fn document(root: &Path, file_id: &str, path: &str, content: &[u8], stamp: &str) {
        ok(fs::write(root.join(path), content));
        let meta =
            json!({ "fileId": file_id, "kit": "kit.note", "path": path, "fileStamp": stamp });
        let save = Save {
            write: Write {
                meta: &meta,
                snapshot: b"state",
                version: "v",
                blobs: None,
                comments: None,
            },
            checkpoint: None,
            expected: None,
            file: None,
        };
        ok(store(root).write_entry(W, file_id, save));
        let mut index = ok(store(root).read_index());
        index.entries.insert(path.to_owned(), file_id.to_owned());
        ok(write_index(
            root,
            W,
            &index.entries,
            index.version.as_deref(),
        ));
    }

    fn entries(root: &Path) -> Vec<(String, String)> {
        ok(store(root).read_index()).entries.into_iter().collect()
    }

    fn pair(path: &str, file_id: &str) -> (String, String) {
        (path.to_owned(), file_id.to_owned())
    }

    #[test]
    fn a_read_only_kition_only_answers_the_index() {
        let (_dir, root) = workspace();
        document(&root, "doc-a", "a.md", b"hello", "s1");
        ok(fs::rename(root.join("a.md"), root.join("b.md")));
        assert_eq!(ok(recognize(&root, Access::ReadOnly, "b.md")), None);
        assert_eq!(entries(&root), vec![pair("a.md", "doc-a")]);
    }
}
