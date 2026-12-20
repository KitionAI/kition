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
    Save { write: Write { meta, snapshot, version, blobs: None, comments: None }, checkpoint }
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
    assert!(store.delete_entry(W, "a/b").is_err());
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

    ok(store.delete_entry(W, FILE));
    assert_eq!(ok(store.read_entry(FILE)), None);
    ok(store.delete_entry(W, FILE));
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
    assert_eq!(error_text(store.delete_entry(read_only, FILE)), STORE_READ_ONLY);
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
    let meta = meta(FILE, "a.kdesign");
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
    ok(store.delete_entry(W, desktop));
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
    ok(store.delete_entry(W, FILE));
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
    assert!(store.write_comments(Access::ReadOnly, &id, &meta, part).is_err(), "only the writer writes it");
    assert!(store.write_comments(W, &id, &meta, b"{}").is_err(), "a part that does not read is refused");
    ok(store.write_comments(W, &id, &meta, part));
    // Readable without a state (standard D5), and no state is made up for it.
    assert_eq!(ok(store.read_comments(&id)).as_deref(), Some(part.as_slice()));
    assert_eq!(ok(store.read_entry(&id)), None);
    let folder = root.join(DATA_DIR).join(&id);
    assert_eq!(file_names(&folder), vec!["comments.json", "meta.json"]);
    // Written again, alone, it is replaced.
    let other = br#"{"format":"kition-comments/1","role":"home","file":{"sha256":"1111111111111111111111111111111111111111111111111111111111111111"},"threads":[]}"#.to_vec();
    ok(store.write_comments(W, &id, &meta, &other));
    assert_eq!(ok(store.read_comments(&id)), Some(other.clone()));
    // The first state write takes the part it gives, and from then the part goes with the state.
    let write = Write { meta: &meta, snapshot: b"state", version: "v1", blobs: None, comments: Some(&other) };
    ok(store.write_entry(W, &id, Save { write, checkpoint: None }));
    let entry = ok(store.read_entry(&id)).unwrap_or_else(|| panic!("an entry"));
    assert_eq!((entry.snapshot.as_slice(), entry.comments), (b"state".as_slice(), Some(other.clone())));
    assert!(store.write_comments(W, &id, &meta, part).is_err(), "a document with a state writes its comments with it");
    assert_eq!(ok(store.read_comments(&id)), Some(other));
}
