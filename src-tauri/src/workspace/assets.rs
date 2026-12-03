//! The workspace's asset store: the attachments documents refer to as
//! `kition-asset:<sha256>` (Kit UI protocol host services `asset.put` and
//! `asset.get`), shared by every document and kit of the workspace.
//!
//! ```text
//! .kition/objects/sha256/
//!   <first two hex>/<hash>        the bytes, written once, never changed
//!   <first two hex>/<hash>.json   { "mime", "size" }
//! ```
//!
//! An object is named by the lowercase hex SHA-256 of its bytes, which the
//! store computes itself: storing bytes it already has writes nothing, and a
//! read answers only bytes that still hash to their name. The layout is the
//! one Kition One and its S3 prefix use (`sha256/<hash>`), so a sync sends the
//! hashes the other side lacks.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::docstore::Access;
use super::files::{check_expected_root, ensure_initialized};
use super::guarded::GuardedWrites;
use super::safety::{assert_safe, invalid, join_relative, write_atomically};
use crate::request::Request;

pub const OBJECTS_DIR: &str = ".kition/objects/sha256";
/// The type an object without a usable one is kept as.
pub const DEFAULT_MIME: &str = "application/octet-stream";
const HASH_LEN: usize = 64;
const MAX_MIME_LEN: usize = 255;

/// An object's bytes and type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A store name: 64 lowercase hex digits, nothing else (so a name never
/// leaves its folder).
pub fn is_hash(text: &str) -> bool {
    text.len() == HASH_LEN
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A MIME type as the store keeps it: `type/subtype` in printable ASCII, lowercase;
/// anything else is `application/octet-stream`.
pub fn clean_mime(mime: &str) -> String {
    let mime = mime.trim().to_ascii_lowercase();
    let valid = !mime.is_empty()
        && mime.len() <= MAX_MIME_LEN
        && mime
            .split_once('/')
            .is_some_and(|(kind, sub)| !kind.is_empty() && !sub.is_empty())
        && mime
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ');
    if valid { mime } else { DEFAULT_MIME.to_owned() }
}

fn object_path(root: &Path, hash: &str) -> io::Result<PathBuf> {
    if !is_hash(hash) {
        return Err(invalid("an asset is named by the SHA-256 of its bytes"));
    }
    Ok(join_relative(root, OBJECTS_DIR).join(&hash[..2]).join(hash))
}

fn record_path(object: &Path) -> PathBuf {
    let mut name = object.file_name().unwrap_or_default().to_os_string();
    name.push(".json");
    object.with_file_name(name)
}

/// Keeps `bytes` in the store as `mime` and answers their hash. When `expected`
/// names a hash, the bytes must hash to it. An object the store already has
/// (same name, same size) is left as it is.
pub fn put(root: &Path, bytes: &[u8], mime: &str, expected: Option<&str>) -> io::Result<String> {
    let hash = sha256_hex(bytes);
    if let Some(expected) = expected
        && expected != hash
    {
        return Err(invalid("the asset's bytes do not hash to its name"));
    }
    let path = object_path(root, &hash)?;
    assert_safe(root, &path, true)?;
    let present = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata.is_file() && metadata.len() == bytes.len() as u64,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if !present {
        write_atomically(&path, bytes)?;
    }
    let record = record_path(&path);
    assert_safe(root, &record, true)?;
    if !present || fs::symlink_metadata(&record).is_err() {
        let mut json =
            serde_json::to_vec_pretty(&json!({ "mime": clean_mime(mime), "size": bytes.len() }))
                .map_err(io::Error::other)?;
        json.push(b'\n');
        write_atomically(&record, &json)?;
    }
    Ok(hash)
}

/// Whether the store has an object named `hash` (by name and record; the bytes are not hashed).
pub fn has(root: &Path, hash: &str) -> io::Result<bool> {
    let path = object_path(root, hash)?;
    assert_safe(root, &path, true)?;
    Ok(fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()))
}

/// The object named `hash`, or `None` when the store does not have it or its
/// bytes no longer hash to its name.
pub fn get(root: &Path, hash: &str) -> io::Result<Option<Asset>> {
    if !is_hash(hash) {
        return Ok(None);
    }
    let path = object_path(root, hash)?;
    assert_safe(root, &path, true)?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if sha256_hex(&bytes) != hash {
        return Ok(None);
    }
    let record = record_path(&path);
    assert_safe(root, &record, true)?;
    let mime = fs::read(&record)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|value| value.get("mime").and_then(Value::as_str).map(clean_mime))
        .unwrap_or_else(|| DEFAULT_MIME.to_owned());
    Ok(Some(Asset { bytes, mime }))
}

// --- Renderer requests --------------------------------------------------

fn prepare(root: &Path, request: &Request) -> io::Result<()> {
    ensure_initialized(root)?;
    check_expected_root(root, request)
}

/// `{ bytes_base64, mime, hash?, expected_root? }` to `{ hash }`. Objects are
/// immutable and named by their bytes, so any Kition may add one: the store
/// lock is not needed.
pub fn put_request(
    root: &Path,
    _locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let bytes = BASE64
        .decode(request.str("bytes_base64").trim())
        .map_err(|_| invalid("the asset's bytes are not base64"))?;
    let expected = request.string("hash");
    let hash = put(root, &bytes, &request.str("mime"), expected.as_deref())?;
    Ok(json!({ "hash": hash }))
}

/// `{ hash, expected_root? }` to `{ bytes_base64, mime }`, or `null` when the
/// store does not have it.
pub fn get_request(
    root: &Path,
    _locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    Ok(match get(root, &request.str("hash"))? {
        None => Value::Null,
        Some(asset) => json!({ "bytes_base64": BASE64.encode(&asset.bytes), "mime": asset.mime }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = fs::canonicalize(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        (dir, root)
    }

    #[test]
    fn keeps_an_object_by_the_hash_of_its_bytes() {
        let (_dir, root) = workspace();
        let hash = ok(put(&root, b"picture", "Image/PNG", None));
        assert_eq!(hash, sha256_hex(b"picture"));
        let path = root.join(OBJECTS_DIR).join(&hash[..2]).join(&hash);
        assert_eq!(ok(fs::read(&path)), b"picture");
        let record: Value =
            ok(serde_json::from_slice(&ok(fs::read(record_path(&path)))).map_err(io::Error::other));
        assert_eq!(record, json!({ "mime": "image/png", "size": 7 }));
        assert_eq!(
            ok(get(&root, &hash)),
            Some(Asset {
                bytes: b"picture".to_vec(),
                mime: "image/png".into()
            })
        );
        assert!(ok(has(&root, &hash)));
    }

    #[test]
    fn refuses_bytes_that_do_not_hash_to_the_name_asked() {
        let (_dir, root) = workspace();
        let wrong = sha256_hex(b"other");
        assert!(put(&root, b"picture", "image/png", Some(&wrong)).is_err());
        assert!(!root.join(OBJECTS_DIR).exists());
        let right = sha256_hex(b"picture");
        assert_eq!(ok(put(&root, b"picture", "image/png", Some(&right))), right);
    }

    #[test]
    fn storing_the_same_bytes_again_writes_nothing() {
        let (_dir, root) = workspace();
        let hash = ok(put(&root, b"picture", "image/png", None));
        let path = root.join(OBJECTS_DIR).join(&hash[..2]).join(&hash);
        let before = ok(fs::metadata(&path).and_then(|metadata| metadata.modified()));
        let record_before = ok(fs::read(record_path(&path)));
        std::thread::sleep(std::time::Duration::from_millis(20));
        // Another type for the same bytes does not change the object or its record.
        assert_eq!(ok(put(&root, b"picture", "image/jpeg", None)), hash);
        assert_eq!(
            ok(fs::metadata(&path).and_then(|metadata| metadata.modified())),
            before
        );
        assert_eq!(ok(fs::read(record_path(&path))), record_before);
        let folder = root.join(OBJECTS_DIR).join(&hash[..2]);
        let names: Vec<_> = ok(fs::read_dir(folder))
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            names.len(),
            2,
            "the object and its record, no temporary files"
        );
    }

    #[test]
    fn a_missing_or_damaged_object_reads_as_none() {
        let (_dir, root) = workspace();
        assert_eq!(ok(get(&root, &sha256_hex(b"nothing"))), None);
        assert!(!ok(has(&root, &sha256_hex(b"nothing"))));
        let hash = ok(put(&root, b"picture", "", None));
        assert_eq!(
            ok(get(&root, &hash)).map(|asset| asset.mime),
            Some(DEFAULT_MIME.to_owned())
        );
        ok(fs::write(
            root.join(OBJECTS_DIR).join(&hash[..2]).join(&hash),
            b"PICTURE",
        ));
        assert_eq!(ok(get(&root, &hash)), None);
    }

    #[test]
    fn a_name_never_leaves_the_store() {
        let (_dir, root) = workspace();
        ok(fs::write(root.join("secret.txt"), b"secret"));
        for name in [
            "../../secret.txt",
            "/etc/passwd",
            "..",
            "",
            &"A".repeat(64),
            &format!("{}/x", "a".repeat(62)),
            &format!("../{}", "a".repeat(61)),
        ] {
            assert_eq!(ok(get(&root, name)), None, "{name}");
            assert!(has(&root, name).is_err(), "{name}");
        }
        let request = Request::new(Some(json!({ "hash": "../../secret.txt" })));
        assert_eq!(
            ok(get_request(
                &root,
                &GuardedWrites::default(),
                Access::ReadOnly,
                &request
            )),
            Value::Null
        );
    }

    #[test]
    fn a_symbolic_link_in_the_store_is_refused() {
        #[cfg(unix)]
        {
            let (_dir, root) = workspace();
            let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
            ok(fs::create_dir_all(root.join(".kition/objects")));
            ok(std::os::unix::fs::symlink(
                outside.path(),
                root.join(OBJECTS_DIR),
            ));
            assert!(put(&root, b"picture", "image/png", None).is_err());
            assert_eq!(ok(fs::read_dir(outside.path())).count(), 0);
        }
    }

    #[test]
    fn requests_carry_base64_and_answer_the_hash() {
        let (_dir, root) = workspace();
        let locks = GuardedWrites::default();
        let put_answer = ok(put_request(
            &root,
            &locks,
            Access::ReadOnly,
            &Request::new(Some(
                json!({ "bytes_base64": BASE64.encode(b"picture"), "mime": "image/png" }),
            )),
        ));
        let hash = sha256_hex(b"picture");
        assert_eq!(put_answer, json!({ "hash": hash }));
        let get_answer = ok(get_request(
            &root,
            &locks,
            Access::ReadOnly,
            &Request::new(Some(json!({ "hash": hash }))),
        ));
        assert_eq!(
            get_answer,
            json!({ "bytes_base64": BASE64.encode(b"picture"), "mime": "image/png" })
        );
        assert!(
            put_request(
                &root,
                &locks,
                Access::Writer,
                &Request::new(Some(
                    json!({ "bytes_base64": "not base64!", "mime": "image/png" })
                ))
            )
            .is_err()
        );
    }
}
