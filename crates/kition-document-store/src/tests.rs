// Copied from kition-sdk crates/kition-document-store/src/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
use super::*;

const FILE: &str = "0199c2a4-7b3e-4cde-8f00-1234567890ab";
const W: Access = Access::Writer;

fn ok<T>(result: io::Result<T>) -> T {
    result.unwrap_or_else(|err| panic!("{err}"))
}

fn error_text<T: std::fmt::Debug>(result: io::Result<T>) -> String {
    result.err().map(|err| err.to_string()).unwrap_or_default()
}

fn workspace() -> (tempfile::TempDir, PathBuf) {
    let dir = ok(tempfile::tempdir());
    let root = dir.path().join("workspace");
    ok(fs::create_dir_all(&root));
    (dir, root)
}

fn meta(file_id: &str, path: &str) -> Value {
    json!({ "fileId": file_id, "kit": "kit.note", "path": path, "fileStamp": "v1" })
}

fn save<'a>(meta: &'a Value, snapshot: &'a [u8], version: &'a str, checkpoint: Option<CheckpointInput>) -> Save<'a> {
    Save { write: Write { meta, snapshot, version, blobs: None, comments: None }, checkpoint, expected: None, file: None }
}

fn checkpoint_input() -> CheckpointInput {
    CheckpointInput { origin: KIT_ORIGIN.into(), ..CheckpointInput::default() }
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn validates_file_ids_and_paths() {
    for valid in [FILE, "a", "A:b_c-d", &"x".repeat(128)] {
        assert!(validate_file_id(valid).is_ok(), "{valid}");
    }
    for bad in ["", "-a", ":a", "_a", "a/b", "a\\b", "..", "a.b", "a b", &"x".repeat(129), "\u{e9}"] {
        assert!(validate_file_id(bad).is_err(), "{bad}");
    }
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    assert!(store.read_entry("../escape").is_err());
    let bad = meta("../x", "a.md");
    assert!(store.write_entry(W, "../x", save(&bad, b"s", "v", None)).is_err());
    assert!(store.delete_entry(W, "a/b", None).is_err());
    assert!(store.drafts_dir("a/b").is_err());
    assert!(store.assign_file_id("../outside.md").is_err());
    assert!(store.assign_file_id("/etc/passwd").is_err());
    assert!(!root.join(".kition").exists(), "nothing refused wrote anything");
}

#[test]
fn gives_each_file_one_id() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    assert_eq!(ok(store.file_id("notes/a.md")), None);
    assert_eq!(ok(store.read_index()), Index::default());
    let id = ok(store.assign_file_id("notes/a.md"));
    assert!(uuid::Uuid::parse_str(&id).is_ok(), "a random UUID: {id}");
    assert_eq!(ok(store.assign_file_id("notes/./a.md")), id, "the same path, written another way");
    assert_eq!(ok(store.file_id("notes/a.md")), Some(id.clone()));
    let other = ok(store.assign_file_id("notes/b.md"));
    assert_ne!(other, id);
    let index = ok(store.read_index());
    assert_eq!(index.entries.len(), 2);
    assert!(index.version.is_some());
    // The store keeps itself out of the workspace's Git history.
    assert_eq!(ok(fs::read_to_string(root.join(".kition/data/.gitignore"))), "*\n!.gitignore\n");
    assert!(!root.join(".kition/data/index.lock").exists(), "the index lock goes with its change");
}

#[test]
fn gives_a_file_one_id_when_many_ask_at_once() {
    let (_dir, root) = workspace();
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let root = root.clone();
            // Separate stores, as separate processes would have.
            std::thread::spawn(move || {
                let store = DocumentStore::new(root);
                (ok(store.assign_file_id("shared.md")), ok(store.assign_file_id(&format!("own-{n}.md"))))
            })
        })
        .collect();
    let answers: Vec<(String, String)> = threads.into_iter().map(|thread| thread.join().unwrap_or_else(|_| panic!("a thread failed"))).collect();
    assert!(answers.iter().all(|(shared, _)| *shared == answers[0].0), "{answers:?}");
    let index = ok(DocumentStore::new(&root).read_index());
    assert_eq!(index.entries.len(), 9, "no assignment was lost: {:?}", index.entries);
}

#[test]
fn a_damaged_index_is_an_error_and_is_not_written_over() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    ok(store.assign_file_id("a.md"));
    let index = root.join(".kition/data/index.json");
    ok(fs::write(&index, b"{ torn"));
    assert!(store.read_index().err().is_some_and(|error| is_damaged(&error)));
    assert!(store.file_id("a.md").is_err());
    assert!(store.assign_file_id("b.md").is_err());
    assert_eq!(ok(fs::read(&index)), b"{ torn");
    ok(fs::write(&index, json!({ "format": 2, "entries": {} }).to_string()));
    assert!(store.read_index().err().is_some_and(|error| is_damaged(&error)), "an index of another format");
}

#[test]
fn guards_index_writes() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let entries = BTreeMap::from([("notes/a.md".to_owned(), FILE.to_owned())]);
    let first = ok(store.write_index(&entries, None));
    assert_eq!(error_text(store.write_index(&entries, None)), INDEX_CONFLICT);
    let second = ok(store.write_index(&BTreeMap::new(), Some(&first)));
    assert_eq!(ok(store.read_index()).version, Some(second));
    let outside = BTreeMap::from([("../a.md".to_owned(), FILE.to_owned())]);
    assert!(store.write_index(&outside, None).is_err());
    let bad_id = BTreeMap::from([("a.md".to_owned(), "a/b".to_owned())]);
    assert!(store.write_index(&bad_id, None).is_err());
}

#[test]
fn writes_and_reads_a_documents_state() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    assert_eq!(ok(store.read_entry(FILE)), None);
    let first = meta(FILE, "notes/a.md");
    let written = ok(store.write_entry(W, FILE, save(&first, &[0, 1, 2, 255], "v1", None)));
    assert_eq!(written.written.version, "v1");
    let entry = ok(store.read_entry(FILE)).unwrap_or_else(|| panic!("no entry"));
    assert_eq!((entry.meta, entry.snapshot, entry.version, entry.blobs), (first, vec![0, 1, 2, 255], "v1".to_owned(), None));
    assert_eq!(file_names(&root.join(".kition/data").join(FILE)), vec!["meta.json", "state.bin"]);
    // The meta names the file it is written for.
    let wrong = meta("another", "notes/a.md");
    assert!(store.write_entry(W, FILE, save(&wrong, b"x", "v2", None)).is_err());
    assert!(store.write_entry(W, FILE, save(&json!([]), b"x", "v2", None)).is_err());

    ok(store.delete_entry(W, FILE, None));
    assert_eq!(ok(store.read_entry(FILE)), None);
    ok(store.delete_entry(W, FILE, None));
}

#[test]
fn only_the_writer_writes_the_hosts_parts() {
    let (_dir, root) = workspace();
    let writer = StoreLock::open(&root);
    let other = StoreLock::open(&root);
    assert_eq!((Access::of(&writer), Access::of(&other)), (Access::Writer, Access::ReadOnly));
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(Access::of(&writer), FILE, save(&meta, b"one", "v1", None)));
    let read_only = Access::of(&other);
    assert_eq!(error_text(store.write_entry(read_only, FILE, save(&meta, b"two", "v2", None))), STORE_READ_ONLY);
    assert_eq!(error_text(store.delete_entry(read_only, FILE, None)), STORE_READ_ONLY);
    assert_eq!(error_text(store.delete_checkpoint(read_only, FILE, "x")), STORE_READ_ONLY);
    // A reader still reads.
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"one"));
    // And still gives files their ids and keeps drafts, while the writer holds the lock.
    assert!(store.assign_file_id("b.md").is_ok());
    let lock = ok(store.lock_drafts(FILE));
    ok(fs::create_dir_all(ok(store.drafts_dir(FILE))));
    ok(fs::write(ok(store.drafts_dir(FILE)).join("draft.json"), b"{}"));
    drop(lock);
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"one"), "a draft leaves the state alone");
}

#[test]
fn serves_checkpoints() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.kmockup");
    let input =
        |origin: &str, label: Option<&str>| CheckpointInput { origin: origin.into(), label: label.map(str::to_owned), ..CheckpointInput::default() };
    let saved = ok(store.write_entry(W, FILE, save(&meta, b"first", "Cgs=", Some(input("save", None)))));
    let first = saved.checkpoint.unwrap_or_else(|| panic!("no checkpoint"));
    // A label at the newest version makes that checkpoint the kit's.
    let named = ok(store.write_entry(W, FILE, save(&meta, b"first", "Cgs=", Some(input(KIT_ORIGIN, Some("Draft"))))));
    let named = named.checkpoint.unwrap_or_else(|| panic!("no checkpoint"));
    assert_eq!((named.id.as_str(), named.label.as_deref(), named.origin.as_str()), (first.id.as_str(), Some("Draft"), KIT_ORIGIN));
    ok(store.write_entry(W, FILE, save(&meta, b"second", "DA0=", Some(input("agent", None)))));

    let (listed, more) = ok(store.checkpoints(FILE, &Page { labelled: false, before: None, limit: 200 }));
    assert_eq!((listed.len(), more), (2, false));
    assert_eq!(listed[0].origin, "agent");
    let (labelled, _) = ok(store.checkpoints(FILE, &Page { labelled: true, before: None, limit: 0 }));
    assert_eq!(labelled.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec![named.id.as_str()]);
    assert_eq!(
        kit_checkpoint_json(&labelled[0]),
        json!({
            "id": named.id, "time": named.time, "origin": KIT_ORIGIN, "label": "Draft", "version": "Cgs=",
        })
    );

    let state = ok(store.read_checkpoint(FILE, &named.id));
    assert_eq!((state.snapshot.as_slice(), state.blobs.len()), (&b"first"[..], 0));
    assert_eq!(error_text(store.read_checkpoint(FILE, "none")), CHECKPOINT_NOT_FOUND);
    let renamed = ok(store.update_checkpoint(W, FILE, &named.id, Edit { label: Some("Final".into()), description: None }));
    assert_eq!(renamed.label.as_deref(), Some("Final"));
    assert_eq!(error_text(store.delete_checkpoint(W, FILE, &listed[0].id)), CHECKPOINT_READ_ONLY);
    ok(store.delete_checkpoint(W, FILE, &named.id));
    assert_eq!(ok(store.find_checkpoint(FILE, &named.id)), None);
    assert_eq!(ok(store.history(FILE)).len(), 1);

    // A checkpoint whose state was lost is damage, not an empty state.
    let kept = ok(store.history(FILE)).remove(0);
    ok(fs::remove_dir_all(root.join(".kition/data").join(FILE).join("states")));
    assert!(store.read_checkpoint(FILE, &kept.id).err().is_some_and(|error| is_damaged(&error)));
}

#[test]
fn a_history_that_does_not_read_stops_the_write() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", None)));
    let history = root.join(".kition/data").join(FILE).join("history.json");
    ok(fs::write(&history, b"garbage"));
    assert!(store.write_entry(W, FILE, save(&meta, b"two", "v2", None)).is_err());
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"one"), "nothing was written");
    assert_eq!(ok(fs::read(&history)), b"garbage");
}

#[test]
fn keeps_drafts_beside_the_state() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    assert!(ok(store.draft_folders()).is_empty());
    let id = ok(store.assign_file_id("a.md"));
    let drafts = ok(store.drafts_dir(&id));
    assert!(drafts.ends_with(format!(".kition/data/{id}/drafts")));
    {
        let held = ok(store.lock_drafts(&id));
        // Not in the document's folder: whoever deletes that folder holds the lock, and Windows
        // deletes no folder with an open file in it.
        assert!(root.join(".kition/data").join(format!("{id}.drafts.lock")).is_file());
        ok(fs::create_dir_all(&drafts));
        ok(fs::write(drafts.join("draft.json"), b"{}"));
        // A second taker in another thread waits for it.
        let waiting = {
            let store = store.clone();
            let id = id.clone();
            std::thread::spawn(move || store.lock_drafts(&id).map(|_| ()))
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!waiting.is_finished());
        drop(held);
        assert!(waiting.join().is_ok_and(|taken| taken.is_ok()));
    }
    // A Desktop id with `:` lives in a folder that spells it `%3A`.
    let desktop = "doc:1";
    ok(store.lock_drafts(desktop).map(drop));
    ok(fs::create_dir_all(ok(store.drafts_dir(desktop))));
    assert!(root.join(".kition/data/doc%3A1/drafts").is_dir());
    let found: Vec<String> = ok(store.draft_folders()).into_iter().map(|(id, _)| id).collect();
    let mut expected = vec![id.clone(), desktop.to_owned()];
    expected.sort();
    assert_eq!(found, expected);

    ok(store.remove_drafts(&id));
    assert!(!drafts.exists());
    ok(store.remove_drafts(&id));
    // Deleting the entry takes its drafts too.
    ok(store.delete_entry(W, desktop, None));
    assert!(ok(store.draft_folders()).is_empty());
}

#[test]
fn removes_the_stores_it_replaced() {
    let (_dir, root) = workspace();
    assert!(ok(remove_replaced(&root)).is_empty());
    ok(fs::create_dir_all(root.join(".kition/replicas/0123")));
    ok(fs::write(root.join(".kition/replicas/0123/replica.bin"), b"x"));
    ok(fs::create_dir_all(root.join(".kition/drafts/abcd")));
    ok(fs::create_dir_all(root.join(".kition/data")));
    assert_eq!(ok(remove_replaced(&root)), REPLACED.to_vec());
    assert!(!root.join(".kition/replicas").exists());
    assert!(!root.join(".kition/drafts").exists());
    assert!(root.join(".kition/data").is_dir(), "the store itself stays");
    assert!(ok(remove_replaced(&root)).is_empty());
}

/// Writes `content` to the workspace file `path` and a KDM state for it, the way a host does: the
/// id the store gives the path, the meta naming the path and its stamp.
fn document(store: &DocumentStore, path: &str, content: &[u8], stamp: &str) -> String {
    ok(fs::write(store.root().join(path), content));
    let file_id = ok(store.assign_file_id(path));
    let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": path, "fileStamp": stamp });
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    file_id
}

fn recorded(root: &Path, file_id: &str) -> Value {
    let bytes = ok(fs::read(root.join(DATA_DIR).join(file_id).join("meta.json")));
    let manifest: Value = ok(serde_json::from_slice(&bytes).map_err(io::Error::other));
    manifest["file"].clone()
}

#[test]
fn records_the_bound_file_as_kition_desktop_does() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    let file = recorded(&root, &file_id);
    assert_eq!(file["sha256"], "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    assert_eq!(file["size"], 5);
    assert!(file["written"].as_u64().is_some_and(|written| written > 0));
    // The same stamp keeps the recorded hash only while the file has it: a file changed since the
    // stamp (a headless save writing the comments over an editor's state) is hashed again.
    ok(fs::write(root.join("a.md"), b"changed"));
    let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": "a.md", "fileStamp": "s1" });
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    assert_eq!(recorded(&root, &file_id)["size"], 7);
    let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": "a.md", "fileStamp": "s2" });
    ok(fs::write(root.join("a.md"), b"changed again"));
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    assert_eq!(recorded(&root, &file_id)["size"], 13);
}

/// A write whose stamp is the file's own keeps the recorded hash (the file is not read again); an
/// empty stamp names no version, so every write with one hashes the file.
#[test]
fn the_recorded_hash_is_kept_while_the_file_keeps_its_stamp() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let path = root.join("a.md");
    ok(fs::write(&path, b"hello"));
    let modified = ok(ok(fs::metadata(&path)).modified());
    let stamp = file_stamp(&ok(fs::metadata(&path)));
    let file_id = document(&store, "a.md", b"hello", &stamp);
    let hello = recorded(&root, &file_id)["sha256"].clone();
    // Same size and modification time: the stamp is the same, the hash recorded is kept.
    ok(fs::write(&path, b"hellx"));
    ok(ok(fs::File::options().write(true).open(&path)).set_modified(modified));
    assert_eq!(file_stamp(&ok(fs::metadata(&path))), stamp);
    let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": "a.md", "fileStamp": stamp });
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    assert_eq!(recorded(&root, &file_id)["sha256"], hello);
    // An empty stamp: hashed again, though the previous write had it too.
    let meta = json!({ "fileId": file_id, "kit": "kit.note", "path": "a.md", "fileStamp": "" });
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    ok(fs::write(&path, b"other content"));
    ok(store.write_entry(W, &file_id, save(&meta, b"state", "v", None)));
    assert_eq!(recorded(&root, &file_id)["size"], 13);
    assert_ne!(recorded(&root, &file_id)["sha256"], hello);
}

#[test]
fn recognising_a_file_in_a_workspace_without_document_data_writes_nothing() {
    let (_dir, root) = workspace();
    ok(fs::write(root.join("a.md"), b"hello"));
    let store = DocumentStore::new(&root);
    assert_eq!(ok(store.recognize("a.md")), None);
    assert_eq!(file_names(&root), vec!["a.md".to_owned()], "opening a file creates no .kition folder");
}

#[test]
fn recognises_a_file_renamed_outside_kition() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    ok(fs::rename(root.join("a.md"), root.join("b.md")));
    assert_eq!(ok(store.recognize("b.md")), Some(file_id.clone()));
    let index = ok(store.read_index());
    assert_eq!(index.entries.into_iter().collect::<Vec<_>>(), vec![("b.md".to_owned(), file_id.clone())], "the old path is forgotten");
    assert_eq!(ok(store.recognize("b.md")), Some(file_id.clone()), "indexed now: answered from the index");
    // A host that only asks for an id gets the document back the same way.
    ok(fs::rename(root.join("b.md"), root.join("c.md")));
    assert_eq!(ok(store.assign_file_id("c.md")), file_id);
}

#[test]
fn a_copy_and_other_content_are_new_documents() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    // A copy of a live document is a new document (I1).
    ok(fs::write(root.join("copy.md"), b"hello"));
    assert_eq!(ok(store.recognize("copy.md")), None);
    assert_ne!(ok(store.assign_file_id("copy.md")), file_id);
    // Of two copies of a file renamed away, the first one asked about gets it back (C5).
    ok(fs::remove_file(root.join("a.md")));
    ok(fs::remove_file(root.join("copy.md")));
    ok(fs::write(root.join("x.md"), b"hello"));
    ok(fs::write(root.join("y.md"), b"hello"));
    assert_eq!(ok(store.recognize("x.md")), Some(file_id.clone()));
    assert_ne!(ok(store.assign_file_id("y.md")), file_id);
    // Another content is no match; a file that is not there is not recognised.
    ok(fs::write(root.join("z.md"), b"other"));
    assert_eq!(ok(store.recognize("z.md")), None);
    assert_eq!(ok(store.recognize("missing.md")), None);
}

/// A file renamed outside Kition and changed since, to as many bytes, is another document: the
/// index goes on naming the old path.
#[test]
fn a_renamed_file_with_other_bytes_of_the_same_length_is_a_new_document() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    ok(fs::rename(root.join("a.md"), root.join("b.md")));
    ok(fs::write(root.join("b.md"), b"hellO"));
    assert_eq!(ok(store.recognize("b.md")), None);
    assert_eq!(ok(store.read_index()).entries.into_iter().collect::<Vec<_>>(), vec![("a.md".to_owned(), file_id)]);
}

/// A stored state that does not read is not written over by the store's own write (#26); deleting
/// the entry, the person's choice, is the way out.
#[test]
fn a_damaged_state_is_not_written_over() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let first = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&first, b"one", "v1", None)));
    let dir = root.join(DATA_DIR).join(FILE);
    ok(fs::write(dir.join("state.bin"), b"tampered"));
    assert!(store.read_entry(FILE).err().is_some_and(|error| is_damaged(&error)));
    assert!(store.write_entry(W, FILE, save(&first, b"two", "v2", None)).err().is_some_and(|error| is_damaged(&error)));
    assert_eq!(ok(fs::read(dir.join("state.bin"))), b"tampered");
    ok(store.delete_entry(W, FILE, None));
    ok(store.write_entry(W, FILE, save(&first, b"two", "v2", None)));
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"two"));
}

/// A save over document data of another format (an older layout) keeps it whole beside the entry,
/// in `<fileId>.format-<n>/`, the drafts staying with the document, and writes a new entry; reads
/// still answer no entry and leave it in place, as Kition Desktop's store does.
#[test]
fn keeps_an_entry_of_an_older_layout_aside_and_saves_anew() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let folder = root.join(DATA_DIR).join(FILE);
    ok(fs::create_dir_all(folder.join("changes")));
    ok(fs::create_dir_all(folder.join(DRAFTS_DIR)));
    ok(fs::write(folder.join("drafts/d.json"), b"{}"));
    let old = json!({
        "format": 2, "meta": meta(FILE, "a.md"),
        "snapshot": { "sha256": sha256_hex(b"snap"), "size": 4, "seq": 1 },
        "changes": [{ "sha256": sha256_hex(b"c"), "size": 1, "seq": 2 }],
        "head": { "seq": 2, "version": "0a" },
    });
    let old_history: &[u8] = b"{\"format\":1,\"checkpoints\":[{\"id\":\"old\",\"time\":1,\"origin\":\"save\",\"version\":\"0a\",\"seq\":1}]}";
    ok(fs::write(folder.join("meta.json"), old.to_string()));
    ok(fs::write(folder.join("snapshot.bin"), b"snap"));
    ok(fs::write(folder.join("changes/2.bin"), b"c"));
    ok(fs::write(folder.join("history.json"), old_history));
    // It reads as no entry, and a read leaves it in place.
    assert_eq!(ok(store.read_entry(FILE)), None);
    assert_eq!(ok(fs::read(folder.join("meta.json"))), old.to_string().into_bytes());
    // The next save keeps the old data whole beside the entry (drafts stay) and writes a new entry.
    let new = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&new, b"new", "v1", None)));
    let kept = root.join(DATA_DIR).join(format!("{FILE}.format-2"));
    assert_eq!(file_names(&kept), vec!["changes", "history.json", "meta.json", "snapshot.bin"]);
    assert_eq!(ok(fs::read(kept.join("meta.json"))), old.to_string().into_bytes());
    assert_eq!(ok(fs::read(kept.join("changes/2.bin"))), b"c".to_vec());
    assert_eq!(ok(fs::read(kept.join("history.json"))), old_history.to_vec());
    assert_eq!(file_names(&folder), vec!["drafts", "meta.json", "state.bin"]);
    assert_eq!(ok(fs::read(folder.join("drafts/d.json"))), b"{}".to_vec());
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"new"));
    assert_eq!(
        ok(store.draft_folders()).into_iter().map(|(file_id, _)| file_id).collect::<Vec<_>>(),
        vec![FILE.to_owned()],
        "the kept folder is no document"
    );
    // A later save writes over the new entry; the kept data stays. A second old entry goes beside it.
    ok(store.write_entry(W, FILE, save(&new, b"newer", "v2", None)));
    assert_eq!(ok(fs::read(kept.join("meta.json"))), old.to_string().into_bytes());
    ok(fs::remove_file(folder.join("state.bin")));
    ok(fs::write(folder.join("meta.json"), old.to_string()));
    ok(store.write_entry(W, FILE, save(&new, b"third", "v3", None)));
    assert_eq!(ok(fs::read(root.join(DATA_DIR).join(format!("{FILE}.format-2.2")).join("meta.json"))), old.to_string().into_bytes());
    // A manifest that does not read is not set aside, nor written over.
    ok(fs::write(folder.join("meta.json"), b"{ not json"));
    assert!(store.write_entry(W, FILE, save(&new, b"fourth", "v4", None)).err().is_some_and(|error| is_damaged(&error)));
    assert_eq!(ok(fs::read(folder.join("meta.json"))), b"{ not json".to_vec());
}

#[test]
fn keeps_a_comments_part_alone_until_a_state_is_written() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("new.md"));
    let meta = meta(&id, "new.md");
    let part = br#"{"format":"kition-comments/1","role":"home","file":{"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"threads":[]}"#;
    assert!(store.write_comments(Access::ReadOnly, &id, &meta, part, None).is_err(), "only the writer writes it");
    assert!(store.write_comments(W, &id, &meta, b"{}", None).is_err(), "a part that does not read is refused");
    ok(store.write_comments(W, &id, &meta, part, None));
    // Readable without a state (standard D5), and no state is made up for it.
    assert_eq!(ok(store.read_comments(&id)).as_deref(), Some(part.as_slice()));
    assert_eq!(ok(store.read_entry(&id)), None);
    let folder = root.join(DATA_DIR).join(&id);
    assert_eq!(file_names(&folder), vec!["comments.json", "meta.json"]);
    // Written again, alone, it is replaced.
    let other = br#"{"format":"kition-comments/1","role":"home","file":{"sha256":"1111111111111111111111111111111111111111111111111111111111111111"},"threads":[]}"#.to_vec();
    ok(store.write_comments(W, &id, &meta, &other, None));
    assert_eq!(ok(store.read_comments(&id)), Some(other.clone()));
    // Its comments missing is damage, as for a state's.
    ok(fs::rename(folder.join("comments.json"), folder.join("moved")));
    assert!(store.read_entry(&id).err().is_some_and(|error| is_damaged(&error)));
    ok(fs::rename(folder.join("moved"), folder.join("comments.json")));
    // The first state write takes the part it gives, and from then the part goes with the state.
    let write = Write { meta: &meta, snapshot: b"state", version: "v1", blobs: None, comments: Some(&other) };
    ok(store.write_entry(W, &id, Save { write, checkpoint: None, expected: None, file: None }));
    let entry = ok(store.read_entry(&id)).unwrap_or_else(|| panic!("an entry"));
    assert_eq!((entry.snapshot.as_slice(), entry.comments), (b"state".as_slice(), Some(other.clone())));
    assert!(store.write_comments(W, &id, &meta, part, None).is_err(), "a document with a state writes its comments with it");
    assert_eq!(ok(store.read_comments(&id)), Some(other));
}

fn part(sha: char) -> Vec<u8> {
    let sha: String = std::iter::repeat_n(sha, 64).collect();
    json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": sha }, "threads": [] }).to_string().into_bytes()
}

/// Every commit of an entry has a new generation, whatever it changed (the state, the comments
/// alone over the same state bytes and version, or a comments part stored alone), and a read
/// answers it with the data it read.
#[test]
fn every_commit_has_a_new_generation() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    assert_eq!(ok(store.generation(&id)), Generation::NONE, "nothing stored");
    let alone = ok(store.write_comments(W, &id, &meta, &part('a'), Some(Generation::NONE)));
    assert!(!alone.is_none());
    assert_eq!(ok(store.read_comments_at(&id)), Some((part('a'), alone)));
    let mut seen = vec![alone];
    for comments in [part('b'), part('c')] {
        // The same state bytes and the same KDM version each time: only the comments change.
        let write = Write { meta: &meta, snapshot: b"state", version: "v1", blobs: None, comments: Some(&comments) };
        let saved = ok(store.write_entry(W, &id, Save { write, checkpoint: None, expected: seen.last().copied(), file: None }));
        let entry = ok(store.read_entry(&id)).unwrap_or_else(|| panic!("an entry"));
        assert_eq!((entry.generation, entry.comments), (saved.written.generation, Some(comments.clone())));
        assert_eq!(ok(store.generation(&id)), saved.written.generation);
        assert!(!seen.contains(&saved.written.generation), "{seen:?}");
        assert!(seen.iter().all(|older| *older < saved.written.generation), "monotonic: {seen:?}");
        seen.push(saved.written.generation);
    }
    // Deleted and written anew, the entry does not take a generation a reader may still hold.
    ok(store.delete_entry(W, &id, None));
    let again = ok(store.write_comments(W, &id, &meta, &part('d'), Some(Generation::NONE)));
    assert!(!seen.contains(&again), "{seen:?}");
}

/// Runs `work` with the generation clock stopped at `now` (on this thread).
fn at_time<T>(now: u64, work: impl FnOnce() -> T) -> T {
    entry::CLOCK.with(|clock| clock.set(Some(now)));
    let result = work();
    entry::CLOCK.with(|clock| clock.set(None));
    result
}

/// With the clock standing still (or set back), an entry deleted and written anew still gets a
/// generation greater than every one it had: the last one given is kept outside the entry's
/// folder, so a reader holding the deleted entry's generation cannot write over the new one.
#[test]
fn a_deleted_entry_never_gives_a_generation_again() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let first = at_time(1_000, || ok(store.write_entry(W, &id, save(&meta, b"one", "v1", None))).written.generation);
    ok(store.delete_entry(W, &id, None));
    assert_eq!(ok(store.generation(&id)), Generation::NONE, "nothing stored");
    let again = at_time(1_000, || ok(store.write_entry(W, &id, save(&meta, b"two", "v2", None))).written.generation);
    assert!(again > first, "{again} after {first}");
    // A reader that holds the deleted entry's generation is refused over the new one.
    let stale = Save {
        write: Write { meta: &meta, snapshot: b"x", version: "v3", blobs: None, comments: None },
        checkpoint: None,
        expected: Some(first),
        file: None,
    };
    assert_eq!(store.write_entry(W, &id, stale).err().and_then(|error| conflict_of(&error)), Some(again));
    // The clock set back: still greater.
    ok(store.delete_entry(W, &id, None));
    let later = at_time(5, || ok(store.write_comments(W, &id, &meta, &part('a'), Some(Generation::NONE))));
    assert!(later > again, "{later} after {again}");
}

/// When no greater generation is left, the write is refused and nothing is written.
#[test]
fn exhausted_generations_refuse_the_write() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    ok(store.write_entry(W, &id, save(&meta, b"one", "v1", None)));
    ok(fs::write(root.join(DATA_DIR).join(format!("{id}.generation")), u64::MAX.to_string()));
    let refused = store.write_entry(W, &id, save(&meta, b"two", "v2", None));
    assert!(error_text(refused).contains(GENERATIONS_EXHAUSTED));
    assert_eq!(ok(store.read_entry(&id)).map(|entry| entry.snapshot), Some(b"one".to_vec()), "nothing written");
}

/// A write whose checkpoint cannot be recorded after the entry was committed answers the committed
/// generation with the failure, so the caller holds what is stored and does not retry over the
/// generation it named before.
#[test]
fn a_failure_after_the_commit_carries_the_committed_generation() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let read = ok(store.write_entry(W, &id, save(&meta, b"one", "v1", None))).written.generation;
    // `states/` cannot be made: a file stands in its place.
    ok(fs::write(root.join(DATA_DIR).join(&id).join("states"), b"in the way"));
    let input = CheckpointInput { origin: "kit".into(), label: Some("named".into()), ..CheckpointInput::default() };
    let write = Write { meta: &meta, snapshot: b"two", version: "v2", blobs: None, comments: None };
    let error = store
        .write_entry(W, &id, Save { write, checkpoint: Some(input), expected: Some(read), file: None })
        .err()
        .unwrap_or_else(|| panic!("the checkpoint was recorded"));
    let committed = committed_of(&error).unwrap_or_else(|| panic!("no committed generation: {error}"));
    assert_eq!(ok(store.generation(&id)), committed);
    assert_ne!(committed, read);
    assert_eq!(ok(store.read_entry(&id)).map(|entry| entry.snapshot), Some(b"two".to_vec()));
}

/// A write that keeps the same state bytes and replaces the comments, whose staged comments cannot
/// be renamed into place, committed nothing: the folder still selects the record before it, so the
/// failure carries no committed generation, the generation stored stays the one the writer read,
/// and the next write over that generation is not refused.
#[test]
fn a_failure_before_the_commit_is_published_carries_no_committed_generation() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let write = Write { meta: &meta, snapshot: b"same", version: "v1", blobs: None, comments: Some(&part('a')) };
    let read = ok(store.write_entry(W, &id, Save { write, checkpoint: None, expected: None, file: None })).written.generation;
    entry::FAIL_COMMENTS_RENAME.with(|fail| fail.set(true));
    let write = Write { meta: &meta, snapshot: b"same", version: "v1", blobs: None, comments: Some(&part('b')) };
    let failed = store.write_entry(W, &id, Save { write, checkpoint: None, expected: Some(read), file: None });
    entry::FAIL_COMMENTS_RENAME.with(|fail| fail.set(false));
    let error = failed.err().unwrap_or_else(|| panic!("the rename did not fail"));
    assert_eq!(committed_of(&error), None, "nothing was committed: {error}");
    assert_eq!(ok(store.generation(&id)), read);
    assert_eq!(ok(store.read_entry(&id)).and_then(|entry| entry.comments), Some(part('a')), "the comments read are the stored ones");
    let write = Write { meta: &meta, snapshot: b"same", version: "v1", blobs: None, comments: Some(&part('b')) };
    let retried = ok(store.write_entry(W, &id, Save { write, checkpoint: None, expected: Some(read), file: None })).written.generation;
    assert_ne!(retried, read);
    assert_eq!(ok(store.read_entry(&id)).and_then(|entry| entry.comments), Some(part('b')));
}

/// The generation the manifest names is read without the state: a state that no longer reads does
/// not change it (a full read says it is damaged), and a manifest naming a write in flight is
/// resolved from the files as a read resolves it.
#[test]
fn the_named_generation_is_read_from_the_manifest() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    assert_eq!(ok(store.named_generation(&id)), Generation::NONE, "nothing stored");
    let meta = meta(&id, "a.md");
    let first = ok(store.write_entry(W, &id, save(&meta, b"one", "v1", None))).written.generation;
    assert_eq!(ok(store.named_generation(&id)), first);
    let dir = root.join(DATA_DIR).join(&id);
    let manifest = ok(fs::read(dir.join("meta.json")));
    ok(fs::write(dir.join("state.bin"), b"not the state"));
    assert!(store.generation(&id).is_err_and(|error| is_damaged(&error)));
    assert_eq!(ok(store.named_generation(&id)), first, "the state is not read");
    // A write in flight whose state was renamed into place: the pending record is the one stored.
    ok(fs::write(dir.join("state.bin"), b"one"));
    let second = ok(store.write_entry(W, &id, save(&meta, b"two", "v2", None))).written.generation;
    let mut value: Value = ok(serde_json::from_slice(&manifest).map_err(io::Error::other));
    let mut pending = value.clone();
    pending.as_object_mut().map(|object| object.remove("format"));
    pending["generation"] = json!(second);
    pending["version"] = json!("v2");
    pending["state"] = json!({ "sha256": sha256_hex(b"two"), "size": 3 });
    value["pending"] = pending;
    ok(fs::write(dir.join("meta.json"), value.to_string()));
    assert_eq!(ok(store.named_generation(&id)), second);
    assert_eq!(ok(store.generation(&id)), second);
}

/// `read_data` answers what is stored with the generation it read, as one: nothing, a comments
/// part alone, the entry, or a state that does not read beside comments that do.
#[test]
fn read_data_answers_what_is_stored_with_its_generation() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    assert!(matches!(ok(store.read_data(&id)), Data::Nothing { generation } if generation.is_none()));
    let alone = ok(store.write_comments(W, &id, &meta, &part('a'), Some(Generation::NONE)));
    match ok(store.read_data(&id)) {
        Data::Comments { comments, generation } => assert_eq!((comments, generation), (part('a'), alone)),
        other => panic!("{other:?}"),
    }
    let write = Write { meta: &meta, snapshot: b"state", version: "v1", blobs: None, comments: Some(&part('b')) };
    let saved = ok(store.write_entry(W, &id, Save { write, checkpoint: None, expected: Some(alone), file: None })).written.generation;
    match ok(store.read_data(&id)) {
        Data::Entry(entry) => assert_eq!((entry.generation, entry.comments), (saved, Some(part('b')))),
        other => panic!("{other:?}"),
    }
    ok(fs::write(root.join(DATA_DIR).join(&id).join("state.bin"), b"not the state"));
    let data = ok(store.read_data(&id));
    assert_eq!(data.generation(), None, "what does not read gives no generation to write over");
    match data {
        Data::Unreadable { error, comments } => {
            assert!(is_damaged(&error));
            assert_eq!(comments, Some((part('b'), saved)));
        }
        other => panic!("{other:?}"),
    }
}

/// Two stores made apart for one workspace (one through a path with `..`) share the entry's
/// critical section: a writer that compared its generation holds it until it published, so a second
/// writer over the same generation waits, then is refused as a conflict.
#[test]
fn independent_stores_of_one_workspace_share_the_critical_section() {
    let (_dir, root) = workspace();
    let first = DocumentStore::new(&root);
    let second = DocumentStore::new(root.join("..").join("workspace"));
    let id = ok(first.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let read = ok(first.write_entry(W, &id, save(&meta, b"s0", "v", None))).written.generation;
    let (sender, receiver) = std::sync::mpsc::channel();
    let committed = std::thread::scope(|scope| {
        ok(first.with_entry(&id, |dir| {
            // The first writer compared `read` and has not published yet: the second one starts.
            let (other, other_meta, other_id, sender) = (second.clone(), meta.clone(), id.clone(), sender.clone());
            scope.spawn(move || {
                let write = Write { meta: &other_meta, snapshot: b"second", version: "v", blobs: None, comments: None };
                let written = other.write_entry(W, &other_id, Save { write, checkpoint: None, expected: Some(read), file: None });
                let _ = sender.send(written.map(|saved| saved.written.generation));
            });
            std::thread::sleep(std::time::Duration::from_millis(150));
            assert!(receiver.try_recv().is_err(), "the second writer ran inside the first one's critical section");
            let write = Write { meta: &meta, snapshot: b"first", version: "v", blobs: None, comments: None };
            entry::write(&root, dir, &id, &write, Some(read)).map(|written| written.generation)
        }))
    });
    let second_result = receiver.recv().unwrap_or_else(|error| panic!("{error}"));
    let error = second_result.err().unwrap_or_else(|| panic!("both writers committed over one generation"));
    assert_eq!(conflict_of(&error), Some(committed), "{error}");
    assert_eq!(ok(second.read_entry(&id)).map(|entry| entry.snapshot), Some(b"first".to_vec()));
}

/// regressions/issue-editor-state-of-the-file-it-names: a writer names the content of the file its state is
/// of. Another program puts as many other bytes there and gives the file its time back while the writer
/// waits for its turn: nothing is stored, and what is stored later records the content, not the old one.
#[test]
fn a_state_is_stored_only_of_the_content_it_names() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let path = root.join("a.md");
    ok(fs::write(&path, b"hello"));
    let metadata = ok(fs::metadata(&path));
    let id = document(&store, "a.md", b"hello", &file_stamp(&metadata));
    let read = ok(store.generation(&id));
    let meta = json!({ "fileId": id, "kit": "kit.note", "path": "a.md", "fileStamp": file_stamp(&metadata) });
    let write = |file: &str| {
        let write = Write { meta: &meta, snapshot: b"next", version: "v", blobs: None, comments: None };
        store.write_entry(W, &id, Save { write, checkpoint: None, expected: Some(read), file: Some(file) })
    };
    let refused = std::thread::scope(|scope| {
        let waits = ok(store.with_entry(&id, |_| {
            let waits = scope.spawn(|| write(&sha256_hex(b"hello")));
            // The writer has the commit lock and now waits for this entry: whatever it compared before its
            // turn, it compared with the file as it was.
            let commit = ok(fs::File::options().write(true).open(store_dir(&root).join("commit.lock")));
            until("the writer has the commit lock", || {
                let free = commit.try_lock().is_ok();
                if free {
                    ok(commit.unlock());
                }
                !free
            });
            ok(fs::write(&path, b"other"));
            ok(ok(fs::File::options().write(true).open(&path)).set_modified(ok(metadata.modified())));
            Ok(waits)
        }));
        waits.join().unwrap_or_else(|_| panic!("the writer stopped"))
    });
    assert_eq!(file_stamp(&ok(fs::metadata(&path))), file_stamp(&metadata));
    let error = refused.err().unwrap_or_else(|| panic!("a state of another content was stored"));
    assert!(is_file_changed(&error), "{error}");
    assert_eq!((ok(store.generation(&id)), conflict_of(&error), committed_of(&error)), (read, None, None));

    ok(write(&sha256_hex(b"other")));
    assert_eq!(recorded(&root, &id)["sha256"], sha256_hex(b"other"));
    ok(fs::remove_file(&path));
    let gone = Save {
        write: Write { meta: &meta, snapshot: b"x", version: "v", blobs: None, comments: None },
        checkpoint: None,
        expected: None,
        file: Some(""),
    };
    assert!(store.write_entry(W, &id, gone).err().is_some_and(|error| is_file_changed(&error)));
}

/// Waits for what another thread is to get to; fails when it does not.
fn until(what: &str, is_so: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !is_so() {
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "not so: {what}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The comparison is made again inside the entry's write, with the manifest it replaces: a write
/// whose generation was replaced is refused there too.
#[test]
fn the_entry_write_compares_the_generation_it_replaces() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let read = ok(store.write_entry(W, &id, save(&meta, b"s0", "v", None))).written.generation;
    let now = ok(store.write_entry(W, &id, save(&meta, b"s1", "v", None))).written.generation;
    let dir = root.join(DATA_DIR).join(&id);
    let write = Write { meta: &meta, snapshot: b"stale", version: "v", blobs: None, comments: None };
    assert_eq!(entry::write(&root, &dir, &id, &write, Some(read)).err().and_then(|error| conflict_of(&error)), Some(now));
    assert_eq!(entry::write_comments(&root, &dir, &id, &meta, &part('a'), Some(read)).err().and_then(|error| conflict_of(&error)), Some(now));
    assert_eq!(ok(store.read_entry(&id)).map(|entry| entry.snapshot), Some(b"s1".to_vec()));
}

/// Two writers read the same data and commit different comments over the same KDM version: the
/// second, naming the generation it read, is refused and writes nothing, for a state write and
/// for a comments part stored alone; the refusal names what is stored now.
#[test]
fn a_writer_over_a_generation_since_replaced_is_refused() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    let read = ok(store.write_comments(W, &id, &meta, &part('a'), None));
    let first = Write { meta: &meta, snapshot: b"same", version: "v2", blobs: None, comments: Some(&part('b')) };
    let committed = ok(store.write_entry(W, &id, Save { write: first, checkpoint: None, expected: Some(read), file: None })).written.generation;
    let second = Write { meta: &meta, snapshot: b"same", version: "v2", blobs: None, comments: Some(&part('c')) };
    let refused = store.write_entry(W, &id, Save { write: second, checkpoint: None, expected: Some(read), file: None });
    let error = refused.err().unwrap_or_else(|| panic!("the stale write was taken"));
    assert_eq!(conflict_of(&error), Some(committed), "{error}");
    assert!(error.to_string().starts_with(DATA_CONFLICT));
    assert_eq!(ok(store.read_entry(&id)).and_then(|entry| entry.comments), Some(part('b')), "the first writer's comments stay");
    // A writer that read nothing is refused over what is stored, and one with no expectation writes.
    let blind = Write { meta: &meta, snapshot: b"x", version: "v3", blobs: None, comments: None };
    assert_eq!(
        store
            .write_entry(W, &id, Save { write: blind, checkpoint: None, expected: Some(Generation::NONE), file: None })
            .err()
            .and_then(|error| conflict_of(&error)),
        Some(committed)
    );
    // The same for a part stored alone.
    let (_dir2, root2) = workspace();
    let other = DocumentStore::new(&root2);
    let id2 = ok(other.assign_file_id("b.md"));
    let meta2 = json!({ "fileId": id2, "kit": "kit.note", "path": "b.md", "fileStamp": "v1" });
    let read = ok(other.write_comments(W, &id2, &meta2, &part('a'), None));
    let now = ok(other.write_comments(W, &id2, &meta2, &part('b'), Some(read)));
    assert_eq!(other.write_comments(W, &id2, &meta2, &part('c'), Some(read)).err().and_then(|error| conflict_of(&error)), Some(now));
    assert_eq!(ok(other.read_comments(&id2)), Some(part('b')));
}

/// Writers on many threads that each read, then write over the generation they read: one commit
/// per generation, never two (the comparison and the write are one critical section).
#[test]
fn concurrent_writers_never_both_commit_over_one_generation() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = ok(store.assign_file_id("a.md"));
    let meta = meta(&id, "a.md");
    ok(store.write_entry(W, &id, save(&meta, b"s0", "v", None)));
    let read = ok(store.generation(&id));
    // Each writer has its own store, made apart from the others (not a clone), half of them
    // through another spelling of the workspace's path.
    let results: Vec<io::Result<Generation>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8u8)
            .map(|n| {
                let root = if n % 2 == 0 { root.clone() } else { root.join("..").join("workspace") };
                let (meta, id) = (meta.clone(), id.clone());
                scope.spawn(move || {
                    let store = DocumentStore::new(root);
                    let snapshot = [n];
                    let write = Write { meta: &meta, snapshot: &snapshot, version: "v", blobs: None, comments: None };
                    store
                        .write_entry(W, &id, Save { write, checkpoint: None, expected: Some(read), file: None })
                        .map(|saved| saved.written.generation)
                })
            })
            .collect();
        workers.into_iter().map(|worker| worker.join().unwrap_or_else(|_| panic!("a writer panicked"))).collect()
    });
    let committed: Vec<Generation> = results.iter().filter_map(|result| result.as_ref().ok().copied()).collect();
    assert_eq!(committed.len(), 1, "{results:?}");
    for result in &results {
        if let Err(error) = result {
            assert_eq!(conflict_of(error), Some(committed[0]), "a refusal that is not the generation conflict: {error}");
        }
    }
}

/// What `store.lock` says, edited: as another process that took the lock over would leave it.
fn rewrite_lock(root: &Path, edit: impl FnOnce(&mut Value)) {
    let path = root.join(".kition/data/store.lock");
    let mut record: Value = serde_json::from_slice(&ok(fs::read(&path))).unwrap_or_else(|error| panic!("{error}"));
    edit(&mut record);
    ok(fs::write(&path, record.to_string()));
}

#[test]
fn a_writer_that_was_taken_over_writes_nothing() {
    let (_dir, root) = workspace();
    let lock = StoreLock::open(&root);
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(
        Access::of(&lock),
        FILE,
        save(&meta, b"one", "v1", Some(CheckpointInput { label: Some("Kept".into()), ..checkpoint_input() })),
    ));
    let kept = ok(store.history(FILE)).remove(0).id;
    // This process slept, and another device took the lock over; no heartbeat has told it yet.
    let access = Access::of(&lock);
    assert_eq!(access, Access::Writer);
    rewrite_lock(&root, |record| {
        record["instance"] = json!("other");
        record["host"] = json!("other-device");
    });
    assert_eq!(error_text(store.write_entry(access, FILE, save(&meta, b"two", "v2", None))), STORE_READ_ONLY);
    assert_eq!(error_text(store.write_comments(access, "new", &json!({ "fileId": "new" }), b"{}", None)), STORE_READ_ONLY);
    assert_eq!(error_text(store.update_checkpoint(access, FILE, &kept, Edit { label: Some("x".into()), ..Edit::default() })), STORE_READ_ONLY);
    assert_eq!(error_text(store.delete_checkpoint(access, FILE, &kept)), STORE_READ_ONLY);
    assert_eq!(error_text(store.delete_entry(access, FILE, None)), STORE_READ_ONLY);
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"one"));
}

#[test]
fn a_commit_waits_for_another_process_that_is_committing() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", None)));
    // Another process between its comparison and its write: it holds the system's lock on the file.
    let other = ok(fs::OpenOptions::new().write(true).open(root.join(".kition/data/commit.lock")));
    ok(other.lock());
    let waiting = {
        let (root, meta) = (root.clone(), meta.clone());
        std::thread::spawn(move || DocumentStore::new(&root).write_entry(W, FILE, save(&meta, b"two", "v2", None)).map(|_| ()))
    };
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!waiting.is_finished(), "the commit waits");
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"one"));
    ok(other.unlock());
    ok(waiting.join().unwrap_or_else(|_| panic!("the commit panicked")));
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"two"));
}

#[test]
fn deletes_only_the_data_the_deleter_read() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    let read = ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", None))).written.generation;
    let newer = ok(store.write_entry(W, FILE, save(&meta, b"two", "v2", None))).written.generation;
    let refused = store.delete_entry(W, FILE, Some(read)).expect_err("another commit is stored");
    assert_eq!(conflict_of(&refused), Some(newer));
    assert!(ok(store.read_entry(FILE)).is_some_and(|entry| entry.snapshot == b"two"));
    ok(store.delete_entry(W, FILE, Some(newer)));
    assert_eq!(ok(store.read_entry(FILE)), None);
}

#[test]
fn a_damaged_state_file_of_the_same_length_is_written_again() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", Some(checkpoint_input()))));
    let states = root.join(".kition/data").join(FILE).join("states");
    let state = states.join(&file_names(&states)[0]);
    ok(fs::write(&state, b"0ne"));
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v2", Some(checkpoint_input()))));
    let newest = ok(store.history(FILE)).remove(0);
    assert_eq!(newest.version, "v2");
    assert_eq!(ok(store.read_checkpoint(FILE, &newest.id)).snapshot, b"one");
}

#[test]
fn a_checkpoint_of_another_state_at_the_same_version_is_its_own() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", Some(checkpoint_input()))));
    let named = CheckpointInput { label: Some("Sent".into()), ..checkpoint_input() };
    let saved = ok(store.write_entry(W, FILE, save(&meta, b"two", "v1", Some(named)))).checkpoint.unwrap_or_else(|| panic!("no checkpoint"));
    assert_eq!(ok(store.read_checkpoint(FILE, &saved.id)).snapshot, b"two", "the label names the state it was given to");
    assert_eq!(ok(store.history(FILE)).len(), 2);
}

/// A file the index keeps as deleted (its path in the store's own `deleted/`, as Kition Desktop
/// keeps it) is its document again when it comes back under any name.
#[test]
fn recognises_a_file_the_host_marked_deleted() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    let index = ok(store.read_index());
    let buried = BTreeMap::from([(format!(".kition/data/deleted/{file_id}"), file_id.clone())]);
    ok(store.write_index(&buried, index.version.as_deref()));
    ok(fs::rename(root.join("a.md"), root.join("restored.md")));
    assert_eq!(ok(store.recognize("restored.md")), Some(file_id.clone()));
    assert_eq!(ok(store.read_index()).entries, BTreeMap::from([("restored.md".to_owned(), file_id)]));
}

#[test]
fn the_first_of_two_copies_gets_the_document_back() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let file_id = document(&store, "a.md", b"hello", "s1");
    ok(fs::rename(root.join("a.md"), root.join("b.md")));
    ok(fs::copy(root.join("b.md"), root.join("c.md")));
    assert_eq!(ok(store.recognize("c.md")), Some(file_id));
    assert_eq!(ok(store.recognize("b.md")), None);
}

#[test]
fn of_several_candidates_takes_the_one_written_last() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let old = document(&store, "old.md", b"same", "s1");
    std::thread::sleep(std::time::Duration::from_millis(5));
    let new = document(&store, "new.md", b"same", "s1");
    ok(fs::remove_file(root.join("old.md")));
    ok(fs::rename(root.join("new.md"), root.join("moved.md")));
    assert_eq!(ok(store.recognize("moved.md")), Some(new.clone()));
    assert_eq!(ok(store.read_index()).entries, BTreeMap::from([("moved.md".to_owned(), new), ("old.md".to_owned(), old)]));
}

/// An editor that read a document's data does not write it back once its file is another document:
/// the write would land where nobody looks for that file's data.
#[test]
fn a_write_for_a_file_that_is_another_document_now_is_refused() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let id = document(&store, "a.md", b"hello", "s1");
    let read = ok(store.generation(&id));
    let index = ok(store.read_index());
    ok(store.write_index(&BTreeMap::from([("a.md".to_owned(), "another".to_owned())]), index.version.as_deref()));
    let meta = meta(&id, "a.md");
    let write = |expected| {
        let write = Write { meta: &meta, snapshot: b"late", version: "2", blobs: None, comments: None };
        store.write_entry(W, &id, Save { write, checkpoint: None, expected, file: None })
    };
    let refused = write(Some(read)).err().unwrap_or_else(|| panic!("refused"));
    assert_eq!(conflict_of(&refused), Some(read));
    assert!(refused.to_string().starts_with(DATA_CONFLICT), "{refused}");
    assert_eq!(ok(store.read_entry(&id)).map(|entry| entry.snapshot), Some(b"state".to_vec()));
    // Bound again, it writes.
    let version = ok(store.read_index()).version;
    ok(store.write_index(&index.entries, version.as_deref()));
    ok(write(Some(read)));
}

/// A document that came as a copy keeps the checkpoints whose states came whole; a document with a
/// history of its own takes none.
#[test]
fn receives_the_checkpoints_a_document_came_with() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"state", "v", None)));
    let checkpoint =
        |id: &str, state: &[u8]| json!({ "id": id, "time": 1, "origin": "save", "version": id, "state": sha256_hex(state), "size": state.len() });
    let history = json!({ "format": HISTORY_FORMAT, "checkpoints": [checkpoint("one", b"1"), checkpoint("one", b"1"), checkpoint("lost", b"2")] });
    let states = BTreeMap::from([(sha256_hex(b"1"), b"1".to_vec()), (sha256_hex(b"2"), b"other".to_vec())]);
    assert_eq!(error_text(store.receive_history(Access::ReadOnly, FILE, history.to_string().as_bytes(), &states)), STORE_READ_ONLY);
    assert!(store.receive_history(W, FILE, b"garbage", &states).is_err());
    assert_eq!(ok(store.receive_history(W, FILE, history.to_string().as_bytes(), &states)), 1);
    assert_eq!(ok(store.history(FILE)).iter().map(|checkpoint| checkpoint.id.clone()).collect::<Vec<_>>(), vec!["one"]);
    assert_eq!(ok(store.read_checkpoint(FILE, "one")).snapshot, b"1");
    assert!(store.receive_history(W, FILE, history.to_string().as_bytes(), &states).is_err(), "it has a history now");
}

/// Opening the writer lock moves an older Kition's `.kition/docs/` here first; while it cannot be
/// moved nobody writes, and the status says why.
#[test]
fn the_writer_lock_moves_an_older_store_first() {
    let (_dir, root) = workspace();
    let old = root.join(".kition/docs");
    ok(fs::create_dir_all(&old));
    ok(fs::write(old.join("index.json"), b"garbage"));
    let lock = StoreLock::open(&root);
    assert_eq!(Access::of(&lock), Access::ReadOnly);
    assert!(lock.status()["moveFailed"].is_string());
    ok(fs::write(old.join("index.json"), json!({ "format": 1, "entries": { "a.md": FILE } }).to_string()));
    assert!(lock.refresh());
    assert_eq!(Access::of(&lock), Access::Writer);
    assert_eq!(lock.status()["moveFailed"], Value::Null);
    assert!(!old.exists());
    assert_eq!(ok(DocumentStore::new(&root).file_id("a.md")), Some(FILE.to_owned()));
}

/// Comments that are there and do not read are not "no comments".
#[test]
fn says_when_stored_comments_do_not_read() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    let part = br#"{"format":"kition-comments/1","role":"home","file":{"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"threads":[]}"#;
    assert!(!ok(store.comments_lost(FILE)), "nothing stored");
    ok(store.write_entry(W, FILE, save(&meta, b"state", "v", None)));
    assert!(!ok(store.comments_lost(FILE)), "a document without comments");
    let write = Write { meta: &meta, snapshot: b"state", version: "v", blobs: None, comments: Some(part) };
    ok(store.write_entry(W, FILE, Save { write, checkpoint: None, expected: None, file: None }));
    let folder = root.join(DATA_DIR).join(FILE);
    ok(fs::write(folder.join("state.bin"), b"other"));
    assert!(!ok(store.comments_lost(FILE)), "they read without the state");
    ok(fs::write(folder.join("comments.json"), b"{ not json"));
    assert!(ok(store.comments_lost(FILE)), "not the part the manifest names");
    ok(fs::write(folder.join("meta.json"), b"garbage"));
    assert!(ok(store.comments_lost(FILE)), "no manifest, and not a comments part");
    ok(fs::remove_file(folder.join("comments.json")));
    assert!(!ok(store.comments_lost(FILE)));
}

/// Naming its version does not make a damaged index one to write over.
#[test]
fn a_damaged_index_is_not_replaced_by_a_guarded_write() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    ok(store.assign_file_id("a.md"));
    let path = root.join(".kition/data/index.json");
    for damaged in [&b"garbage"[..], b"{\"format\":2,\"entries\":{}}"] {
        ok(fs::write(&path, damaged));
        let refused = store.write_index(&BTreeMap::new(), Some(&sha256_hex(damaged)));
        assert!(refused.err().is_some_and(|error| is_damaged(&error)));
        assert_eq!(ok(fs::read(&path)), damaged);
    }
}

/// The drafts lock is beside the document's folder, and the folder is checked all the same: one that
/// leads out of the workspace gets neither a lock nor a drafts folder.
#[cfg(unix)]
#[test]
fn drafts_stay_inside_the_workspace() {
    for link in ["", "drafts"] {
        let (dir, root) = workspace();
        let store = DocumentStore::new(&root);
        ok(store.lock_drafts(FILE).map(drop));
        let outside = dir.path().join("outside");
        ok(fs::create_dir_all(outside.join("drafts")));
        ok(fs::write(outside.join("drafts/draft.json"), b"{}"));
        let folder = root.join(DATA_DIR).join(FILE);
        if link.is_empty() {
            ok(std::os::unix::fs::symlink(&outside, &folder));
        } else {
            ok(fs::create_dir_all(&folder));
            ok(std::os::unix::fs::symlink(outside.join("drafts"), folder.join(link)));
        }
        assert!(store.lock_drafts(FILE).is_err(), "{link:?}: no lock");
        assert!(store.drafts_dir(FILE).is_err(), "{link:?}: no folder to read or write");
        assert!(store.remove_drafts(FILE).is_err(), "{link:?}");
        assert!(outside.join("drafts/draft.json").is_file());
        assert_eq!(file_names(&root.join(DATA_DIR)).iter().filter(|name| name.ends_with(".lock")).count(), 0, "{link:?}: no lock left");
    }
}

/// Has another process do `work` right after this thread's next read of a manifest.
fn meanwhile(work: impl FnOnce() + 'static) {
    entry::AFTER_MANIFEST.with(|hook| *hook.borrow_mut() = Some(Box::new(work)));
}

/// A commit of another process: the entry written without this process's guard.
fn commit_elsewhere(root: &Path, snapshot: &'static [u8], comments: Option<Vec<u8>>) -> impl FnOnce() + 'static {
    let (root, dir) = (root.to_path_buf(), store_dir(root).join(FILE));
    move || {
        let write = Write { meta: &meta(FILE, "a.md"), snapshot, version: "elsewhere", blobs: None, comments: comments.as_deref() };
        ok(entry::write(&root, &dir, FILE, &write, None));
    }
}

#[test]
fn a_read_never_mixes_two_commits_of_another_process() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");

    // Nothing stored, then the first commit: its comments never come with "nothing committed".
    meanwhile(commit_elsewhere(&root, b"one", Some(part('a'))));
    let read = ok(store.read_data(FILE));
    assert!(matches!(&read, Data::Entry(entry) if entry.snapshot == b"one" && entry.comments == Some(part('a'))), "{read:?}");
    assert_eq!(read.generation(), Some(ok(store.generation(FILE))));

    // A state replaced between the manifest and the state file is not a damaged one.
    meanwhile(commit_elsewhere(&root, b"two", Some(part('b'))));
    let read = ok(store.read_data(FILE));
    assert!(matches!(&read, Data::Entry(entry) if entry.snapshot == b"two" && entry.comments == Some(part('b'))), "{read:?}");
    assert_eq!(read.generation(), Some(ok(store.generation(FILE))));

    // Each of the other reads: what they answer is one commit's.
    meanwhile(commit_elsewhere(&root, b"three", Some(part('c'))));
    assert_eq!(ok(store.read_entry(FILE)).map(|entry| entry.snapshot), Some(b"three".to_vec()));
    meanwhile(commit_elsewhere(&root, b"four", Some(part('d'))));
    let read = ok(store.read_comments_at(FILE));
    assert_eq!(read, Some((part('d'), ok(store.generation(FILE)))));
    meanwhile(commit_elsewhere(&root, b"five", Some(part('e'))));
    assert!(!ok(store.comments_lost(FILE)), "they were replaced, not lost");
    meanwhile(commit_elsewhere(&root, b"six", None));
    let read = ok(store.generation(FILE));
    assert_eq!(read, ok(store.named_generation(FILE)));

    // Comments stored alone, then a state that has none: neither "nothing" nor the old part at the
    // new generation.
    ok(store.delete_entry(W, FILE, None));
    ok(store.write_comments(W, FILE, &meta, &part('f'), None));
    meanwhile(commit_elsewhere(&root, b"seven", None));
    let read = ok(store.read_data(FILE));
    assert!(matches!(&read, Data::Entry(entry) if entry.snapshot == b"seven" && entry.comments.is_none()), "{read:?}");

    // Deleted while it is read: nothing is stored, and nothing is damaged.
    let dir = store_dir(&root).join(FILE);
    meanwhile(move || ok(fs::remove_dir_all(dir)));
    let read = ok(store.read_data(FILE));
    assert!(matches!(read, Data::Nothing { generation: Generation::NONE }), "{read:?}");
}

#[test]
fn a_read_of_a_damaged_state_waits_for_the_commit_in_flight_and_writes_nothing_of_it() {
    let (_dir, root) = workspace();
    let store = DocumentStore::new(&root);
    let meta = meta(FILE, "a.md");
    ok(store.write_entry(W, FILE, save(&meta, b"one", "v1", None)));
    let state = store_dir(&root).join(FILE).join("state.bin");
    ok(fs::write(&state, b"torn"));
    // Another process commits: what is read is not said to be damaged before it is done.
    let commit = ok(lock::CommitLock::hold(&root));
    let reading = {
        let store = store.clone();
        std::thread::spawn(move || ok(store.read_entry(FILE)).map(|entry| entry.snapshot))
    };
    std::thread::sleep(std::time::Duration::from_millis(100));
    ok(fs::write(&state, b"one"));
    drop(commit);
    assert_eq!(reading.join().ok(), Some(Some(b"one".to_vec())));

    // A process that is not the store's writer reads too, and damage that stays is said.
    rewrite_lock_of_another(&root);
    ok(fs::write(&state, b"torn"));
    assert!(store.read_entry(FILE).err().is_some_and(|error| is_damaged(&error)));
    assert_eq!(ok(fs::read(&state)), b"torn");
}

/// The store lock names another process of this computer.
fn rewrite_lock_of_another(root: &Path) {
    let lock = StoreLock::open(root);
    assert!(lock.is_writer());
    rewrite_lock(root, |record| {
        record["pid"] = json!(1);
        record["instance"] = json!("another");
    });
    assert!(lock::CommitLock::take(root).is_err_and(|error| error.to_string().contains(STORE_READ_ONLY)), "not the writer");
}
