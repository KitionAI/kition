// Copied from kition-sdk crates/kition-document-store/src/objects.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The workspace's attachment store (document-data standard section 2, kit-assets standard section
//! 3): the bytes documents refer to as `kition-asset:<sha256>`, shared by every document and kit
//! of the workspace.
//!
//! ```text
//! <workspace>/.kition/objects/sha256/
//!   <first two hex>/<hash>        the bytes, written once, never changed
//!   <first two hex>/<hash>.json   { "mime", "size" }
//! ```
//!
//! The layout and the writing steps are Kition Desktop's (`workspace/assets.rs`): an object is named
//! by the lowercase hex SHA-256 of its bytes, which the store computes itself; storing bytes it
//! already holds writes nothing; an object counts as held only while its bytes still hash to its
//! name.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::safety::{assert_safe, invalid, read_confined, write_atomically};
use crate::{is_hash, sha256_hex};

/// The store's folder in the workspace.
pub const OBJECTS_DIR: &str = ".kition/objects/sha256";

/// One workspace's attachment store.
#[derive(Clone, Debug)]
pub struct ObjectStore {
    root: PathBuf,
}

impl ObjectStore {
    /// The store of the workspace `root` (nothing is created until an object is put).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn object_path(&self, hash: &str) -> io::Result<PathBuf> {
        if !is_hash(hash) {
            return Err(invalid("an attachment is named by the SHA-256 of its bytes"));
        }
        Ok(self.root.join(OBJECTS_DIR).join(&hash[..2]).join(hash))
    }

    /// Whether the store holds the object `hash`: a file of that name whose bytes hash to it (a
    /// damaged one is not held, so it is put again).
    pub fn holds(&self, hash: &str) -> io::Result<bool> {
        let path = self.object_path(hash)?;
        Ok(read_confined(&self.root, &path)?.is_some_and(|bytes| sha256_hex(&bytes) == hash))
    }

    /// Puts `bytes` as the object `hash` of type `mime` unless the store holds it; answers whether
    /// it wrote them. Bytes that do not hash to `hash` are refused (`InvalidInput`) and nothing is
    /// written.
    pub fn put(&self, hash: &str, bytes: &[u8], mime: &str) -> io::Result<bool> {
        let path = self.object_path(hash)?;
        if sha256_hex(bytes) != hash {
            return Err(invalid("the attachment's bytes do not hash to its name"));
        }
        if self.holds(hash)? {
            return Ok(false);
        }
        assert_safe(&self.root, &path, true)?;
        write_atomically(&path, bytes)?;
        let mut record = path.file_name().unwrap_or_default().to_os_string();
        record.push(".json");
        let record = path.with_file_name(record);
        assert_safe(&self.root, &record, true)?;
        let mut json = serde_json::to_vec_pretty(&json!({ "mime": mime, "size": bytes.len() })).map_err(io::Error::other)?;
        json.push(b'\n');
        write_atomically(&record, &json)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn keeps_an_object_once_by_the_hash_of_its_bytes() {
        let temp = ok(tempfile::tempdir());
        let store = ObjectStore::new(ok(fs::canonicalize(temp.path())));
        let hash = sha256_hex(b"logo");
        assert!(!ok(store.holds(&hash)));
        assert!(ok(store.put(&hash, b"logo", "image/png")), "written");
        assert!(ok(store.holds(&hash)));
        assert!(!ok(store.put(&hash, b"logo", "image/png")), "held already: nothing written");
        let path = store.root().join(OBJECTS_DIR).join(&hash[..2]).join(&hash);
        assert_eq!(ok(fs::read(&path)), b"logo");
        let record: serde_json::Value = serde_json::from_slice(&ok(fs::read(path.with_file_name(format!("{hash}.json"))))).unwrap_or_default();
        assert_eq!(record, json!({ "mime": "image/png", "size": 4 }));

        // Bytes that do not hash to the name are refused; a damaged object is not held.
        assert_eq!(store.put(&hash, b"other", "image/png").map_err(|error| error.kind()).err(), Some(io::ErrorKind::InvalidInput));
        ok(fs::write(&path, b"damaged"));
        assert!(!ok(store.holds(&hash)));
        assert!(ok(store.put(&hash, b"logo", "image/png")), "put again");
        assert!(store.holds("not a hash").is_err());
    }
}
