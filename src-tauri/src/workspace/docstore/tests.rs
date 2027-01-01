use std::fs;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use kition_document_store::{
    DATA_CONFLICT, Entry, INDEX_CONFLICT, Index, StoreLock, validate_file_id,
};
use sha2::{Digest, Sha256};

use super::*;

const META_FILE: &str = "meta.json";
const STATE_FILE: &str = "state.bin";
const COMMENTS_FILE: &str = "comments.json";
const HISTORY_FILE: &str = "history.json";
const STATES_DIR: &str = "states";
const BLOBS_DIR: &str = "blobs";
const GITIGNORE: &str = "*\n!.gitignore\n";

const DOC: &str = "0199c2a4-7b3e-7cde-8f00-1234567890ab";

fn store(root: &Path) -> DocumentStore {
    DocumentStore::new(root)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

/// A bundle of `blobs` in the kit's encoding: each blob's hash, length and bytes.
pub(super) fn bundle(blobs: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for data in blobs {
        out.extend_from_slice(sha256_hex(data).as_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

fn workspace() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let root = dir.path().join("workspace");
    fs::create_dir_all(&root).unwrap_or_else(|err| panic!("{err}"));
    (dir, root)
}

fn meta(file_id: &str, path: &str) -> Value {
    json!({ "fileId": file_id, "kit": "kit.note", "path": path, "fileStamp": "v1" })
}

const W: Access = Access::Writer;

/// Writes a whole KDM state, as the store's writer.
fn put(
    root: &Path,
    file_id: &str,
    meta: &Value,
    snapshot: &[u8],
    blobs: Option<&[u8]>,
) -> io::Result<()> {
    let save = Save {
        write: Write {
            meta,
            snapshot,
            version: "v",
            blobs,
            comments: None,
        },
        checkpoint: None,
        expected: None,
        file: None,
    };
    store(root).write_entry(W, file_id, save).map(|_| ())
}

/// An entry's meta, snapshot, and blobs.
fn plain(entry: Option<Entry>) -> Option<(Value, Vec<u8>, Option<Vec<u8>>)> {
    entry.map(|entry| (entry.meta, entry.snapshot, entry.blobs))
}

fn ok<T>(result: io::Result<T>) -> T {
    result.unwrap_or_else(|err| panic!("{err}"))
}

fn error_text<T: std::fmt::Debug>(result: io::Result<T>) -> String {
    result.err().map(|err| err.to_string()).unwrap_or_default()
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn validates_document_ids() {
    for valid in [DOC, "a", "A:b_c-d", &"x".repeat(128)] {
        assert!(validate_file_id(valid).is_ok(), "{valid}");
    }
    for bad in [
        "",
        "-a",
        ":a",
        "_a",
        "a/b",
        "a\\b",
        "..",
        "a.b",
        "a b",
        &"x".repeat(129),
        "\u{e9}",
    ] {
        assert!(validate_file_id(bad).is_err(), "{bad}");
    }
    let (_dir, root) = workspace();
    assert!(store(&root).read_entry("../escape").is_err());
    assert!(put(&root, "../x", &meta("../x", "a.md"), b"s", None).is_err());
    assert!(store(&root).delete_entry(W, "a/b", None).is_err());
    assert!(!root.join(".kition").exists());
}

#[test]
fn writes_meta_and_snapshot_together() {
    let (_dir, root) = workspace();
    assert_eq!(ok(store(&root).read_entry(DOC)), None);
    let first = meta(DOC, "notes/a.md");
    ok(put(&root, DOC, &first, &[0, 1, 2, 255], None));
    let entry = ok(store(&root).read_entry(DOC));
    assert_eq!(
        plain(entry.clone()),
        Some((first, vec![0, 1, 2, 255], None))
    );
    assert!(entry.is_some_and(|entry| entry.version == "v"));

    let second = meta(DOC, "notes/b.md");
    ok(put(&root, DOC, &second, b"second", None));
    let entry = ok(store(&root).read_entry(DOC));
    assert_eq!(
        entry.map(|entry| (entry.meta, entry.snapshot)),
        Some((second, b"second".to_vec()))
    );

    let folder = root.join(".kition/data").join(DOC);
    assert_eq!(file_names(&folder), vec![META_FILE, STATE_FILE]);
    assert_eq!(
        file_names(&root.join(".kition/data")),
        vec![
            ".gitignore".to_owned(),
            DOC.to_owned(),
            format!("{DOC}.generation"),
            "commit.lock".to_owned()
        ]
    );
    // The document tree never shows the store.
    let tree = ok(super::super::files::read_tree(&root, ""));
    assert!(tree.is_empty(), "{tree:?}");
}

#[test]
fn keeps_a_kit_kdm_state_with_its_blobs() {
    let (_dir, root) = workspace();
    let kit_meta =
        json!({ "fileId": DOC, "kit": "kit.photo", "path": "art/a.psd", "fileStamp": "v1" });
    ok(put(&root, DOC, &kit_meta, b"snap", Some(b"blobs")));
    let entry = ok(store(&root).read_entry(DOC));
    assert_eq!(
        plain(entry),
        Some((kit_meta.clone(), b"snap".to_vec(), Some(b"blobs".to_vec())))
    );
    let folder = root.join(".kition/data").join(DOC);
    assert_eq!(file_names(&folder), vec![BLOBS_DIR, META_FILE, STATE_FILE]);

    // Damaged or missing blobs are damage: a snapshot without its blobs is
    // neither read nor written over.
    let blob = folder.join(BLOBS_DIR).join(sha256_hex(b"blobs"));
    ok(fs::write(&blob, b"other"));
    assert!(error_text(store(&root).read_entry(DOC)).starts_with(STORE_DAMAGED));
    ok(fs::remove_file(&blob));
    assert!(error_text(store(&root).read_entry(DOC)).starts_with(STORE_DAMAGED));
    assert!(
        error_text(put(&root, DOC, &kit_meta, b"snap", Some(b"blobs"))).starts_with(STORE_DAMAGED)
    );
    ok(fs::write(&blob, b"blobs"));

    // A write without blobs leaves none behind.
    ok(put(&root, DOC, &kit_meta, b"snap", Some(b"blobs")));
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"text", None));
    assert_eq!(file_names(&folder), vec![META_FILE, STATE_FILE]);
    assert_eq!(
        ok(store(&root).read_entry(DOC)).and_then(|entry| entry.blobs),
        None
    );

    let request = |value: Value| Request::new(Some(value));
    ok(write_entry_request(
        &root,
        W,
        &request(json!({
            "file_id": DOC,
            "meta": kit_meta,
            "snapshot_base64": BASE64.encode([1]),
            "version": "AQ==",
            "blobs_base64": BASE64.encode([2, 3]),
        })),
    ));
    let read = ok(read_entry_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    assert_eq!(read["blobs_base64"], json!(BASE64.encode([2, 3])));
    assert!(
        write_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC, "meta": meta(DOC, "a.md"), "snapshot_base64": "", "version": "", "blobs_base64": "%%%" })),
        )
        .is_err()
    );
}

/// regressions/issue-104: the pictures and videos of a large document travel
/// beside the request, raw, both ways; the checkpoint that keeps them too.
#[test]
fn large_bytes_travel_beside_the_request() {
    use crate::transfers::{
        INLINE_MAX,
        tests::{downloaded, uploaded},
    };
    let (_dir, root) = workspace();
    let request = |value: Value| Request::new(Some(value));
    let kit_meta =
        json!({ "fileId": DOC, "kit": "kit.slide", "path": "Talk.pptx", "fileStamp": "v1" });
    let snapshot = vec![3; INLINE_MAX + 1];
    let blobs = bundle(&[&vec![7; INLINE_MAX + 1], b"small"]);
    let written = ok(write_entry_request(
        &root,
        W,
        &request(json!({
            "file_id": DOC, "meta": kit_meta, "version": "AQ==", "checkpoint": { "origin": "save" },
            "snapshot_upload": uploaded(&snapshot), "blobs_upload": uploaded(&blobs),
        })),
    ));
    let read = ok(read_entry_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    assert_eq!(read["version"], json!("AQ=="));
    assert!(read.get("snapshot_base64").is_none() && read.get("blobs_base64").is_none());
    assert!(downloaded(&read["snapshot_download"]) == snapshot);
    assert!(downloaded(&read["blobs_download"]) == blobs);
    let at = ok(checkpoints::read_request(
        &root,
        W,
        &request(json!({ "file_id": DOC, "id": written["checkpoint"]["id"] })),
    ));
    assert!(downloaded(&at["snapshot_download"]) == snapshot);
    assert!(downloaded(&at["blobs_download"]) == blobs);
}

/// The comments part travels with the KDM state (Kit UI protocol UI-R8): a
/// write commits both, a read answers the part stored with the state, a write
/// without one deletes it, and a part that does not check stores nothing.
#[test]
fn keeps_the_comments_part_with_the_kdm_state() {
    let (_dir, root) = workspace();
    let request = |value: Value| Request::new(Some(value));
    let kit_meta =
        json!({ "fileId": DOC, "kit": "kit.note", "path": "notes/a.md", "fileStamp": "v1" });
    let comments = json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [
        { "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
    ] })
    .to_string();
    let write = |snapshot: &[u8], comments: Value, checkpoint: Value| {
        write_entry_request(
            &root,
            W,
            &request(json!({
                "file_id": DOC,
                "meta": kit_meta,
                "snapshot_base64": BASE64.encode(snapshot),
                "version": BASE64.encode(snapshot),
                "blobs_base64": "",
                "comments_json": comments,
                "checkpoint": checkpoint,
            })),
        )
    };
    let read = || {
        ok(read_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC })),
        ))
    };
    let folder = root.join(".kition/data").join(DOC);

    ok(write(
        b"one",
        json!(comments),
        json!({ "origin": "kit", "label": "first" }),
    ));
    assert_eq!(read()["comments_json"], json!(comments));
    assert!(file_names(&folder).contains(&COMMENTS_FILE.to_owned()));
    // A checkpoint keeps the KDM state's snapshot only: the threads are in it,
    // and restoring it writes them back with the next save's part.
    let states = folder.join(STATES_DIR);
    assert_eq!(fs::read_dir(&states).map(Iterator::count).unwrap_or(0), 1);

    // A part that does not check is refused, and the stored state and part stay.
    for bad in [
        json!("{}"),
        json!("not json"),
        json!({ "format": "kition-comments/1" }),
    ] {
        assert!(write(b"two", bad, Value::Null).is_err());
    }
    assert_eq!(read()["snapshot_base64"], json!(BASE64.encode(b"one")));
    assert_eq!(read()["comments_json"], json!(comments));

    // A store this Kition does not write refuses a commenter's write too.
    let refused = write_entry_request(
        &root,
        Access::ReadOnly,
        &request(
            json!({ "file_id": DOC, "meta": kit_meta, "snapshot_base64": BASE64.encode(b"x"), "version": "eA==", "comments_json": Value::Null }),
        ),
    );
    assert_eq!(error_text(refused), STORE_READ_ONLY);
    assert_eq!(read()["comments_json"], json!(comments));

    // Without a part (absent or null), the stored one is deleted.
    ok(write(b"three", Value::Null, Value::Null));
    assert_eq!(read().get("comments_json"), None);
    assert!(!file_names(&folder).contains(&COMMENTS_FILE.to_owned()));
}

#[test]
fn rejects_a_torn_or_foreign_entry() {
    let (_dir, root) = workspace();
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"one", None));
    let folder = root.join(".kition/data").join(DOC);
    // A state the meta does not describe is damage, and is not written over.
    ok(fs::write(folder.join(STATE_FILE), b"two"));
    assert!(error_text(store(&root).read_entry(DOC)).starts_with(STORE_DAMAGED));
    assert!(
        error_text(put(&root, DOC, &meta(DOC, "a.md"), b"three", None)).starts_with(STORE_DAMAGED)
    );
    assert_eq!(ok(fs::read(folder.join(STATE_FILE))), b"two".to_vec());
    // A manifest that does not read is damage too (and is not written over
    // either): a copy sent never leaves its comments out as if it had none.
    ok(fs::write(folder.join(META_FILE), b"not json"));
    assert!(error_text(store(&root).read_entry(DOC)).starts_with(STORE_DAMAGED));
    assert!(
        error_text(put(&root, DOC, &meta(DOC, "a.md"), b"three", None)).starts_with(STORE_DAMAGED)
    );
    ok(fs::remove_file(folder.join(META_FILE)));
    assert_eq!(ok(store(&root).read_entry(DOC)), None);

    assert_eq!(
        error_text(put(&root, DOC, &meta("other", "a.md"), b"x", None)),
        "a document's meta names another file"
    );
    assert!(put(&root, DOC, &json!([]), b"x", None).is_err());
}

#[test]
fn stores_ids_with_colons_under_portable_names() {
    let (_dir, root) = workspace();
    let id = "urn:uuid:1";
    ok(put(&root, id, &meta(id, "a.md"), b"s", None));
    assert!(root.join(".kition/data/urn%3Auuid%3A1/meta.json").is_file());
    assert_eq!(
        ok(store(&root).read_entry(id)).map(|entry| entry.snapshot),
        Some(b"s".to_vec())
    );
}

#[test]
fn deletes_an_entry() {
    let (_dir, root) = workspace();
    ok(store(&root).delete_entry(W, DOC, None));
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"s", None));
    ok(store(&root).delete_entry(W, DOC, None));
    assert_eq!(ok(store(&root).read_entry(DOC)), None);
    assert!(!root.join(".kition/data").join(DOC).exists());
    ok(store(&root).delete_entry(W, DOC, None));
}

#[test]
fn creates_the_gitignore_once() {
    let (_dir, root) = workspace();
    let gitignore = root.join(".kition/data/.gitignore");
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"s", None));
    assert_eq!(ok(fs::read_to_string(&gitignore)), "*\n!.gitignore\n");
    ok(fs::write(&gitignore, "# kept by the user\n"));
    ok(write_index(&root, W, &BTreeMap::new(), None));
    assert_eq!(ok(fs::read_to_string(&gitignore)), "# kept by the user\n");
    ok(fs::remove_file(&gitignore));
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"t", None));
    assert_eq!(ok(fs::read_to_string(&gitignore)), GITIGNORE);
}

#[test]
fn guards_index_writes_by_version() {
    let (_dir, root) = workspace();
    assert_eq!(ok(store(&root).read_index()), Index::default());

    let mut entries = BTreeMap::new();
    entries.insert("notes/a.md".to_owned(), DOC.to_owned());
    let first = ok(write_index(&root, W, &entries, None));
    let index = ok(store(&root).read_index());
    assert_eq!(index.entries, entries);
    assert_eq!(index.version.as_deref(), Some(first.as_str()));

    assert_eq!(
        error_text(write_index(&root, W, &entries, None)),
        INDEX_CONFLICT
    );
    assert_eq!(
        error_text(write_index(&root, W, &entries, Some("stale"))),
        INDEX_CONFLICT
    );

    entries.insert("b.md".to_owned(), "other-doc".to_owned());
    let second = ok(write_index(&root, W, &entries, Some(&first)));
    assert_ne!(first, second);
    assert_eq!(
        error_text(write_index(&root, W, &entries, Some(&first))),
        INDEX_CONFLICT
    );
    assert_eq!(ok(store(&root).read_index()).entries.len(), 2);

    // Another writer changes the file: the version moves with it.
    ok(fs::write(
        root.join(".kition/data/index.json"),
        b"{\"format\":1,\"entries\":{}}",
    ));
    assert_eq!(
        error_text(write_index(&root, W, &entries, Some(&second))),
        INDEX_CONFLICT
    );
}

#[test]
fn validates_index_entries() {
    let (_dir, root) = workspace();
    for (path, file_id) in [
        ("../a.md", DOC),
        ("/abs.md", DOC),
        ("a//b.md", DOC),
        ("", DOC),
        ("a.md", "bad id"),
    ] {
        let entries = BTreeMap::from([(path.to_owned(), file_id.to_owned())]);
        assert!(
            write_index(&root, W, &entries, None).is_err(),
            "{path} {file_id}"
        );
    }
    // Entries that do not read are left out of an index that does.
    ok(fs::create_dir_all(root.join(".kition/data")));
    ok(fs::write(
        root.join(".kition/data/index.json"),
        format!(
            "{{\"format\":1,\"entries\":{{\"ok.md\":\"{DOC}\",\"../x.md\":\"{DOC}\",\"n.md\":3}}}}"
        ),
    ));
    let index = ok(store(&root).read_index());
    assert_eq!(
        index.entries,
        BTreeMap::from([("ok.md".to_owned(), DOC.to_owned())])
    );
    // An index that does not read is damage: never read as empty, never
    // written over, whatever version a write names.
    for damaged in [
        &b"garbage"[..],
        b"{\"entries\":{}}",
        b"{\"format\":2,\"entries\":{}}",
    ] {
        ok(fs::write(root.join(".kition/data/index.json"), damaged));
        assert!(error_text(store(&root).read_index()).starts_with(STORE_DAMAGED));
        let version = sha256_hex(damaged);
        assert!(
            error_text(write_index(&root, W, &BTreeMap::new(), Some(&version)))
                .starts_with(STORE_DAMAGED)
        );
        assert_eq!(
            ok(fs::read(root.join(".kition/data/index.json"))),
            damaged.to_vec()
        );
    }
}

/// The index changes under `index.lock`, which any process takes (kition-sdk's
/// store too): a write waits while another holds it, and leaves none behind.
#[test]
fn writes_the_index_under_its_lock() {
    let (_dir, root) = workspace();
    ok(write_index(&root, W, &BTreeMap::new(), None));
    let lock_path = root.join(".kition/data/index.lock");
    assert!(!lock_path.exists());
    let before = ok(store(&root).read_index());
    let unchanged = ok(fs::read(root.join(".kition/data/index.json")));
    // As another process holds it.
    let record =
        json!({ "pid": std::process::id(), "host": "here", "taken": now_ms(), "token": "held" });
    ok(fs::write(&lock_path, record.to_string()));
    let writer = std::thread::spawn({
        let (root, version) = (root.clone(), before.version.clone());
        move || {
            let entries = BTreeMap::from([("a.md".to_owned(), DOC.to_owned())]);
            write_index(&root, W, &entries, version.as_deref())
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    // Read from the file: the waiting writer holds this process's guard.
    assert_eq!(
        ok(fs::read(root.join(".kition/data/index.json"))),
        unchanged
    );
    assert!(!writer.is_finished(), "the write waits for the lock");
    ok(fs::remove_file(&lock_path));
    assert!(writer.join().is_ok_and(|written| written.is_ok()));
    assert_eq!(ok(store(&root).read_index()).entries.len(), 1);
    assert!(!lock_path.exists());
}

#[cfg(unix)]
#[test]
fn stays_inside_the_workspace() {
    let (dir, root) = workspace();
    let outside = dir.path().join("outside");
    ok(fs::create_dir_all(&outside));
    // A `.kition` that links out of the workspace is refused.
    ok(std::os::unix::fs::symlink(&outside, root.join(".kition")));
    assert!(put(&root, DOC, &meta(DOC, "a.md"), b"s", None).is_err());
    assert!(write_index(&root, W, &BTreeMap::new(), None).is_err());
    assert!(store(&root).read_index().is_err());
    assert!(store(&root).read_entry(DOC).is_err());
    assert!(store(&root).delete_entry(W, DOC, None).is_err());
    assert!(file_names(&outside).is_empty());
    ok(fs::remove_file(root.join(".kition")));

    // So is an entry file that links out.
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"s", None));
    let secret = outside.join("secret");
    ok(fs::write(&secret, b"secret"));
    let snapshot = root.join(".kition/data").join(DOC).join(STATE_FILE);
    ok(fs::remove_file(&snapshot));
    ok(std::os::unix::fs::symlink(&secret, &snapshot));
    assert!(store(&root).read_entry(DOC).is_err());
    assert!(put(&root, DOC, &meta(DOC, "a.md"), b"t", None).is_err());
    assert_eq!(ok(fs::read(&secret)), b"secret");
}

#[test]
fn serialises_concurrent_writes_of_one_document() {
    let (_dir, root) = workspace();
    ok(put(&root, DOC, &meta(DOC, "start.md"), b"start.md", None));
    let workers: Vec<_> = (0..4)
        .map(|worker| {
            let root = root.clone();
            std::thread::spawn(move || {
                for round in 0..25 {
                    let path = format!("w{worker}-{round}.md");
                    let snapshot = path.repeat(64);
                    ok(put(
                        &root,
                        DOC,
                        &meta(DOC, &path),
                        snapshot.as_bytes(),
                        None,
                    ));
                    // Interleaved reads never see a meta from one write and a snapshot from another.
                    let entry = ok(store(&root).read_entry(DOC))
                        .unwrap_or_else(|| panic!("entry missing during concurrent writes"));
                    let stored_path = entry.meta["path"].as_str().unwrap_or_default().to_owned();
                    assert_eq!(entry.snapshot, stored_path.repeat(64).into_bytes());
                }
            })
        })
        .collect();
    for worker in workers {
        assert!(worker.join().is_ok());
    }
    let folder = root.join(".kition/data").join(DOC);
    assert_eq!(file_names(&folder), vec![META_FILE, STATE_FILE]);
}

#[test]
fn answers_renderer_requests() {
    let (_dir, root) = workspace();
    let root_text = root.to_string_lossy().into_owned();
    let request = |value: Value| Request::new(Some(value));

    let written = write_entry_request(
        &root,
        W,
        &request(json!({
            "file_id": DOC,
            "meta": meta(DOC, "a.md"),
            "snapshot_base64": BASE64.encode([1, 2, 3]),
            "version": "",
            "expected_root": root_text,
        })),
    );
    // The empty version (a KDM state without changes) is a version like any other.
    assert_eq!(ok(written), json!({ "version": "" }));
    // A write without its version stores nothing.
    assert!(
        write_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC, "meta": meta(DOC, "b.md"), "snapshot_base64": BASE64.encode([9]) })),
        )
        .is_err()
    );
    let read = ok(read_entry_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    assert_eq!(read["snapshot_base64"], json!(BASE64.encode([1, 2, 3])));
    assert_eq!(read["meta"]["path"], json!("a.md"));
    assert_eq!(read["version"], json!(""));
    assert!(
        write_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC, "meta": meta(DOC, "a.md"), "snapshot_base64": "%%%", "version": "" })),
        )
        .is_err()
    );
    assert_eq!(
        error_text(read_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC, "expected_root": "/elsewhere" })),
        )),
        super::super::files::WORKSPACE_CHANGED
    );

    let index = ok(read_index_request(&root, W, &request(json!({}))));
    assert_eq!(index, json!({ "entries": {}, "version": null }));
    let written = ok(write_index_request(
        &root,
        W,
        &request(json!({ "entries": { "a.md": DOC }, "expected_version": null })),
    ));
    let version = written["version"].as_str().unwrap_or_default().to_owned();
    let index = ok(read_index_request(&root, W, &request(json!({}))));
    assert_eq!(
        index,
        json!({ "entries": { "a.md": DOC }, "version": version })
    );
    assert_eq!(
        error_text(write_index_request(
            &root,
            W,
            &request(json!({ "entries": {}, "expected_version": null })),
        )),
        INDEX_CONFLICT
    );
    assert!(
        write_index_request(
            &root,
            W,
            &request(json!({ "entries": { "a.md": 1 }, "expected_version": version })),
        )
        .is_err()
    );

    ok(delete_entry_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    assert_eq!(
        ok(read_entry_request(
            &root,
            W,
            &request(json!({ "file_id": DOC }))
        )),
        Value::Null
    );
}

#[test]
fn records_checkpoints_through_requests() {
    let (_dir, root) = workspace();
    let request = |value: Value| Request::new(Some(value));
    let kit_meta =
        json!({ "fileId": DOC, "kit": "kit.photo", "path": "art/a.psd", "fileStamp": "v1" });
    let first = bundle(&[b"layer"]);
    let write = |state: &[u8], version: &str, blobs: &[u8], checkpoint: Value| {
        write_entry_request(
            &root,
            W,
            &request(json!({
                "file_id": DOC, "meta": kit_meta, "snapshot_base64": BASE64.encode(state), "version": version,
                "blobs_base64": BASE64.encode(blobs), "checkpoint": checkpoint,
            })),
        )
    };
    let written = ok(write(
        b"one",
        "qg==",
        &first,
        json!({ "origin": "save", "author": "user:local" }),
    ));
    assert_eq!(written["checkpoint"]["version"], json!("qg=="));
    assert_eq!(written["checkpoint"]["origin"], json!("save"));
    let second = bundle(&[b"layer", b"mask"]);
    ok(write(b"two", "uw==", &second, json!({ "origin": "agent" })));
    // A write without a checkpoint keeps the state and records nothing.
    ok(write(b"three", "zA==", &bundle(&[b"other"]), Value::Null));

    let read = ok(read_entry_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    assert_eq!(read["snapshot_base64"], json!(BASE64.encode(b"three")));
    assert_eq!(read["version"], json!("zA=="));
    assert_eq!(
        read["blobs_base64"],
        json!(BASE64.encode(bundle(&[b"other"])))
    );

    // The history, newest first; each checkpoint keeps its state and the blobs of its time.
    let history = ok(read_history_request(
        &root,
        W,
        &request(json!({ "file_id": DOC })),
    ));
    let checkpoints = history["checkpoints"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        checkpoints
            .iter()
            .map(|c| c["origin"].clone())
            .collect::<Vec<_>>(),
        vec![json!("agent"), json!("save")]
    );
    let oldest = checkpoints[1]["id"].as_str().unwrap_or_default().to_owned();
    let at = ok(checkpoints::read_request(
        &root,
        W,
        &request(json!({ "file_id": DOC, "id": oldest })),
    ));
    assert_eq!(at["snapshot_base64"], json!(BASE64.encode(b"one")));
    assert_eq!(at["blobs_base64"], json!(BASE64.encode(&first)));

    // The folder holds the state, its blobs, the history, and one state per checkpoint.
    let folder = root.join(".kition/data").join(DOC);
    assert_eq!(
        file_names(&folder),
        vec![BLOBS_DIR, HISTORY_FILE, META_FILE, STATE_FILE, STATES_DIR]
    );
    assert_eq!(file_names(&folder.join(STATES_DIR)).len(), 2);
    // layer, mask, other: what the state and the checkpoints name.
    assert_eq!(file_names(&folder.join(BLOBS_DIR)).len(), 3);

    // A checkpoint needs an origin.
    assert!(write(b"four", "3Q==", b"", json!({})).is_err());
}

#[test]
fn keeps_an_entry_of_an_older_layout_aside_and_saves_anew() {
    let (_dir, root) = workspace();
    let folder = root.join(".kition/data").join(DOC);
    ok(fs::create_dir_all(folder.join("changes")));
    ok(fs::create_dir_all(folder.join("drafts")));
    ok(fs::write(folder.join("drafts/d.json"), b"{}"));
    let old = json!({
        "format": 2, "meta": meta(DOC, "a.md"),
        "snapshot": { "sha256": sha256_hex(b"snap"), "size": 4, "seq": 1 },
        "changes": [{ "sha256": sha256_hex(b"c"), "size": 1, "seq": 2 }],
        "head": { "seq": 2, "version": "0a" },
    });
    let old_history: &[u8] =
        b"{\"format\":1,\"checkpoints\":[{\"id\":\"old\",\"time\":1,\"origin\":\"save\",\"version\":\"0a\",\"seq\":1}]}";
    ok(fs::write(folder.join(META_FILE), old.to_string()));
    ok(fs::write(folder.join("snapshot.bin"), b"snap"));
    ok(fs::write(folder.join("changes/2.bin"), b"c"));
    ok(fs::write(folder.join(HISTORY_FILE), old_history));
    // It reads as no entry and no history, for a reader as for the writer,
    // and a read leaves it in place.
    assert_eq!(ok(store(&root).read_entry(DOC)), None);
    assert!(ok(read_history(&root, DOC)).is_empty());
    assert_eq!(
        ok(fs::read(folder.join(META_FILE))),
        old.to_string().into_bytes()
    );
    // The next save keeps the old data whole beside the entry (drafts stay)
    // and writes a new entry.
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"new", None));
    let kept = root.join(".kition/data").join(format!("{DOC}.format-2"));
    assert_eq!(
        file_names(&kept),
        vec!["changes", HISTORY_FILE, META_FILE, "snapshot.bin"]
    );
    assert_eq!(
        ok(fs::read(kept.join(META_FILE))),
        old.to_string().into_bytes()
    );
    assert_eq!(ok(fs::read(kept.join("changes/2.bin"))), b"c".to_vec());
    assert_eq!(ok(fs::read(kept.join(HISTORY_FILE))), old_history.to_vec());
    assert_eq!(file_names(&folder), vec!["drafts", META_FILE, STATE_FILE]);
    assert_eq!(
        plain(ok(store(&root).read_entry(DOC))).map(|(_, snapshot, _)| snapshot),
        Some(b"new".to_vec())
    );
    // A later save writes over the new entry; the kept data stays.
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"newer", None));
    assert_eq!(
        ok(fs::read(kept.join(META_FILE))),
        old.to_string().into_bytes()
    );
}

#[test]
fn refuses_every_write_without_the_store_lock() {
    let (_dir, root) = workspace();
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"s", None));
    let read_only = Access::ReadOnly;
    let save = Save {
        write: Write {
            meta: &meta(DOC, "a.md"),
            snapshot: b"t",
            version: "v",
            blobs: None,
            comments: None,
        },
        checkpoint: None,
        expected: None,
        file: None,
    };
    assert_eq!(
        error_text(store(&root).write_entry(read_only, DOC, save)),
        STORE_READ_ONLY
    );
    assert_eq!(
        error_text(store(&root).delete_entry(read_only, DOC, None)),
        STORE_READ_ONLY
    );
    assert_eq!(
        error_text(write_index(&root, read_only, &BTreeMap::new(), None)),
        STORE_READ_ONLY
    );
    // Reads still work.
    assert_eq!(
        plain(ok(store(&root).read_entry(DOC))).map(|(_, snapshot, _)| snapshot),
        Some(b"s".to_vec())
    );
    let lock = StoreLock::open(&root);
    assert_eq!(Access::of(&lock), Access::Writer);
}

/// What an editor asks the renderer to store: `snapshot` with `comments`, over the generation it
/// read (`expected`).
fn editor_write(snapshot: &[u8], comments: Option<&str>, expected: &Value) -> Request {
    Request::new(Some(json!({
        "file_id": DOC,
        "meta": meta(DOC, "a.md"),
        "snapshot_base64": BASE64.encode(snapshot),
        "version": BASE64.encode(snapshot),
        "comments_json": comments,
        "expected_generation": expected,
    })))
}

fn comments_part(id: &str) -> String {
    json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [
        { "id": format!("thread:{id}"), "anchor": { "ids": ["block:b1"] }, "resolved": false, "comments": [{ "id": format!("comment:{id}"), "author": "u1", "body": "Why?" }] }
    ] })
    .to_string()
}

/// An editor's write never goes over data committed since it read: another writer's comments stay,
/// and the editor is told to read again.
#[test]
fn an_editor_does_not_write_over_data_committed_since_it_read() {
    let (_dir, root) = workspace();
    let read = || {
        ok(read_entry_request(
            &root,
            W,
            &Request::new(Some(json!({ "file_id": DOC }))),
        ))
    };
    // The editor read "nothing stored"; meanwhile an agent's save keeps the document's comments.
    assert_eq!(read(), Value::Null);
    let theirs = comments_part("theirs");
    ok(store(&root).write_comments(
        W,
        DOC,
        &meta(DOC, "a.md"),
        theirs.as_bytes(),
        Some(Generation::NONE),
    ));
    let refused = write_entry_request(&root, W, &editor_write(b"mine", None, &json!(0)));
    assert!(error_text(refused).starts_with(DATA_CONFLICT));
    let kept = ok(read_comments_request(
        &root,
        W,
        &Request::new(Some(json!({ "file_id": DOC }))),
    ));
    assert_eq!(kept["comments_json"], json!(theirs));
    // Read again, it writes over what it read, and each answer names the next write's generation.
    let written = ok(write_entry_request(
        &root,
        W,
        &editor_write(b"mine", Some(&theirs), &kept["generation"]),
    ));
    assert_eq!(read()["generation"], written["generation"]);
    let again = ok(write_entry_request(
        &root,
        W,
        &editor_write(b"mine too", Some(&theirs), &written["generation"]),
    ));
    // A second editor that read before that write is refused, and changes nothing.
    let refused = write_entry_request(
        &root,
        W,
        &editor_write(b"late", None, &written["generation"]),
    );
    assert!(error_text(refused).starts_with(DATA_CONFLICT));
    assert_eq!(read()["generation"], again["generation"]);
    assert_eq!(read()["comments_json"], json!(theirs));
    for bad in [json!("1"), json!(-1), json!(1.5)] {
        assert!(write_entry_request(&root, W, &editor_write(b"x", None, &bad)).is_err());
    }
}

/// A commit waits while another process of this computer commits (`commit.lock`).
#[test]
fn a_write_waits_for_another_process_s_commit() {
    let (_dir, root) = workspace();
    ok(put(&root, DOC, &meta(DOC, "a.md"), b"one", None));
    let commit = ok(fs::File::options()
        .write(true)
        .open(root.join(".kition/data/commit.lock")));
    ok(commit.lock());
    let writer = std::thread::spawn({
        let root = root.clone();
        move || put(&root, DOC, &meta(DOC, "a.md"), b"two", None)
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!writer.is_finished(), "the write waits for the commit");
    drop(commit);
    assert!(writer.join().is_ok_and(|written| written.is_ok()));
    assert_eq!(
        ok(store(&root).read_entry(DOC)).map(|entry| entry.snapshot),
        Some(b"two".to_vec())
    );
}

/// A write whose state was committed and whose checkpoint then failed stands: the answer names the
/// generation the next write goes over, and says what failed.
#[test]
fn a_checkpoint_that_fails_after_the_commit_is_a_warning() {
    let (_dir, root) = workspace();
    let folder = root.join(".kition/data").join(DOC);
    ok(fs::create_dir_all(&folder));
    // Not a folder: no checkpoint's state can be kept.
    ok(fs::write(folder.join(STATES_DIR), b""));
    let mut request = json!({
        "file_id": DOC, "meta": meta(DOC, "a.md"), "snapshot_base64": BASE64.encode(b"one"),
        "version": "AQ==", "expected_generation": 0, "checkpoint": { "origin": "save" },
    });
    let written = ok(write_entry_request(
        &root,
        W,
        &Request::new(Some(request.clone())),
    ));
    assert!(written["warning"].is_string(), "{written}");
    assert_eq!(written.get("checkpoint"), None);
    request["expected_generation"] = written["generation"].clone();
    request["checkpoint"] = Value::Null;
    ok(write_entry_request(&root, W, &Request::new(Some(request))));
}
