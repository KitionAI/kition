// Copied from kition-sdk crates/kition-kits/src/template_store.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A new document from a template, settled into the workspace it was made in (`KitTemplates 1.0`
//! TA2, TA4, TA7; kit-assets standard 9.4): the host side of `template.instantiate` for a host that
//! has the workspace's attachment store, `.kition/objects/` ([`ObjectStore`]). The Kits Service's
//! `template.new` and `kition template new` in a workspace run it on what the kit answered.
//!
//! The Kit Process Protocol gives a kit no asset store, so a kit writes the new document as a
//! package when it carries objects (section 7); the store is the host's, and the host settles:
//!
//! - every object of a package the kit wrote is put into the store unless the store holds it (TA2:
//!   bytes that do not hash to their name are never written);
//! - `assets.copied` keeps only the objects put now: one the store held already is neither copied
//!   nor missing;
//! - `assets.missing` drops every hash the store holds (TA4: an object is looked for in the new
//!   document's storage before it is missing);
//! - the target becomes the plain document. A kept comments part (TI5, a format whose files hold
//!   no comments) becomes the new document's comments part in the workspace's document data, stored
//!   alone until an editor saves a state for it (document data D5,
//!   [`DocumentStore::write_comments`]), created only where nothing is stored for the file's id (a
//!   path the index still binds to an older document keeps that document's data); when it cannot be
//!   stored (another app holds the store, or data is stored there), the host restores the package
//!   or reports why restoration failed (D18). The store's writes are serialised with every other
//!   store of the workspace in this process.
//!
//! A kit that wrote the plain file has its `assets.missing` checked against the store the same
//! way. A host without a store keeps what the kit wrote.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use kition_document_store::{Access, DocumentStore, Generation, ObjectStore, StoreLock, conflict_of, file_stamp};
use kition_kdm::asset::asset_hash_of;
use kition_kit_host::files::write_whole;
use kition_kit_process_protocol::TemplateInstantiateResult;

/// Settles the new document the kit wrote to `target` (an absolute path in `workspace`) into the
/// attachment store and the document data of `workspace`, and answers `result` as the host reports
/// it. `lock` is the store's writer lock this process holds, if any (else it is taken for the
/// write of a comments part). Unpacking and restoring the package preserve the target's Unix
/// permission bits.
pub fn settle(
    workspace: &Path,
    target: &Path,
    lock: Option<&StoreLock>,
    mut result: TemplateInstantiateResult,
) -> Result<TemplateInstantiateResult, String> {
    // Before anything asks for the file's id: an instance is a new document (D13), also when a deleted
    // one had the same content.
    if let Ok(path) = relative_path(workspace, target)
        && let Err(error) = DocumentStore::new(workspace).assign_new_file_id(&path)
    {
        eprintln!("document data: the new document {path} has no id of its own yet: {error}");
    }
    let store = ObjectStore::new(workspace);
    let failed = |error: std::io::Error| format!("the attachment store of the workspace: {error}");
    let held = |reference: &str| asset_hash_of(reference).is_some_and(|hash| store.holds(hash).unwrap_or(false));
    let bytes = fs::read(target).map_err(|error| format!("the new document {} does not read: {error}", target.display()))?;
    let package = kition_package::unpack(&bytes).map_err(|why| format!("the kit wrote a package that does not read: {why}"))?;
    let Some(package) = package else {
        result.assets.missing.retain(|asset| !held(&asset.asset));
        return Ok(result);
    };
    let mut written = BTreeSet::new();
    for (hash, object) in &package.objects {
        if store.put(hash, &object.bytes, &object.mime).map_err(failed)? {
            written.insert(hash.as_str());
        }
    }
    result.assets.copied.retain(|asset| asset_hash_of(&asset.asset).is_some_and(|hash| written.contains(hash)));
    result.assets.missing.retain(|asset| !held(&asset.asset));
    // Both writes replace the file the kit just created and keep its permissions.
    write_whole(target, &package.document, false).map_err(|error| format!("the new document {} does not write: {error}", target.display()))?;
    let metadata = fs::metadata(target).map_err(|error| format!("the new document {} does not read: {error}", target.display()))?;
    if let Some(comments) = &package.comments {
        // The plain file first, so the part is bound to the file as it is now.
        if let Err(why) = keep_comments(workspace, target, lock, &package.kit, &file_stamp(&metadata), comments) {
            write_whole(target, &bytes, false).map_err(|error| {
                format!("the comments of the new document {} could not be kept: {why}. Restoring the package failed: {error}", target.display())
            })?;
            return Err(format!(
                "the comments of the new document {} could not be kept in the workspace, so it is left as the package the kit wrote: {why}",
                target.display()
            ));
        }
    }
    result.version = kition_kit_host::files::version_of(&metadata);
    Ok(result)
}

/// The workspace path of `target`.
fn relative_path(workspace: &Path, target: &Path) -> Result<String, String> {
    let relative = target.strip_prefix(workspace).map_err(|_| "the new document is outside the workspace".to_owned())?;
    Ok(relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

/// Stores `comments` as the comments part of the workspace file `target`, alone (no state yet).
fn keep_comments(workspace: &Path, target: &Path, lock: Option<&StoreLock>, kit: &str, stamp: &str, comments: &[u8]) -> Result<(), String> {
    let path = relative_path(workspace, target)?;
    let store = DocumentStore::new(workspace);
    let file_id = store.assign_file_id(&path).map_err(|error| error.to_string())?;
    let meta = serde_json::json!({ "fileId": file_id, "kit": kit, "path": path, "fileStamp": stamp });
    // The part of a document just made: created only where nothing is stored (no session read the
    // file's data, so whatever is stored there is not written over).
    let create = Some(Generation::NONE);
    let written = match lock {
        Some(lock) => store.write_comments(Access::of(lock), &file_id, &meta, comments, create),
        None => {
            let lock = StoreLock::open(workspace);
            let written = store.write_comments(Access::of(&lock), &file_id, &meta, comments, create);
            lock.release();
            written
        }
    };
    written.map(|_| ()).map_err(|error| match conflict_of(&error) {
        Some(_) => format!("document data is stored for {path} already (an earlier document of that path), and is left as it is"),
        None => error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kition_kdm::asset::{AssetRef, sha256_hex};
    use kition_kit_process_protocol::TemplateAssets;
    use kition_package::{DEFAULT_MIME, Object, PackRequest, pack};

    fn result(copied: &[&str], missing: &[&str]) -> TemplateInstantiateResult {
        let refs = |hashes: &[&str]| hashes.iter().map(|hash| AssetRef::new(hash, DEFAULT_MIME)).collect();
        TemplateInstantiateResult {
            name: "new.md".into(),
            version: "\"kit\"".into(),
            format: "md".into(),
            lossy: Vec::new(),
            assets: TemplateAssets { copied: refs(copied), missing: refs(missing) },
            properties: None,
        }
    }

    #[test]
    fn a_package_the_kit_wrote_settles_into_the_store_and_the_plain_document() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let root = fs::canonicalize(temp.path()).unwrap_or_else(|error| panic!("{error}"));
        let store = ObjectStore::new(&root);
        let (logo, photo, absent, elsewhere) = (sha256_hex(b"logo"), sha256_hex(b"photo"), "e".repeat(64), sha256_hex(b"elsewhere"));
        // The store holds the photo and another object already.
        assert!(store.put(&photo, b"photo", "image/png").unwrap_or(false) && store.put(&elsewhere, b"elsewhere", "image/png").unwrap_or(false));
        let document = format!("kition-asset:{logo} kition-asset:{photo} kition-asset:{absent} kition-asset:{elsewhere}");
        let object = |bytes: &[u8]| Object { bytes: bytes.to_vec(), mime: "image/png".into() };
        let (logo_object, photo_object) = (object(b"logo"), object(b"photo"));
        let package = pack(&PackRequest {
            kit: "kit.note",
            file_name: "new.md",
            document: document.as_bytes(),
            comments: None,
            objects: vec![(&logo, &logo_object), (&photo, &photo_object)],
        })
        .unwrap_or_default();
        let target = root.join("new.md");
        fs::write(&target, &package).unwrap_or_else(|error| panic!("{error}"));
        let settled = settle(&root, &target, None, result(&[&logo, &photo], &[&absent, &elsewhere])).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(fs::read(&target).ok(), Some(document.into_bytes()), "the plain document");
        assert!(store.holds(&logo).unwrap_or(false), "the object the store lacked is put");
        let hashes = |refs: &[AssetRef]| refs.iter().filter_map(|asset| asset_hash_of(&asset.asset).map(str::to_owned)).collect::<Vec<_>>();
        assert_eq!(hashes(&settled.assets.copied), vec![logo.clone()], "the object the store held is not copied");
        assert_eq!(hashes(&settled.assets.missing), vec![absent.clone()], "the object the store holds is not missing");
        assert_ne!(settled.version, "\"kit\"", "the version of the file as it is now");

        // A plain file: only its missing list is checked against the store.
        let plain = root.join("plain.md");
        fs::write(&plain, format!("kition-asset:{elsewhere} kition-asset:{absent}")).unwrap_or_else(|error| panic!("{error}"));
        let settled = settle(&root, &plain, None, result(&[], &[&elsewhere, &absent])).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(hashes(&settled.assets.missing), vec![absent.clone()]);
        assert_eq!(settled.version, "\"kit\"", "the file is left as the kit wrote it");

        // A kept comments part becomes the new document's comments part in the workspace, stored
        // alone; the file is the plain document and the objects go to the store.
        let part = serde_json::to_vec(&serde_json::json!({
            "format": "kition-comments/1", "role": "home", "file": { "sha256": sha256_hex(b"words kition-asset:") }, "threads": []
        }))
        .unwrap_or_default();
        let fresh = sha256_hex(b"fresh");
        let fresh_object = object(b"fresh");
        let words = format!("words kition-asset:{fresh}");
        let package = pack(&PackRequest {
            kit: "kit.note",
            file_name: "kept.md",
            document: words.as_bytes(),
            comments: Some(&part),
            objects: vec![(&fresh, &fresh_object)],
        })
        .unwrap_or_default();
        let kept = root.join("kept.md");
        fs::write(&kept, &package).unwrap_or_else(|error| panic!("{error}"));
        let settled = settle(&root, &kept, None, result(&[&fresh], &[])).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(hashes(&settled.assets.copied), vec![fresh.clone()]);
        assert_eq!(fs::read(&kept).ok(), Some(words.clone().into_bytes()), "the plain document, byte for byte");
        let documents = DocumentStore::new(&root);
        let file_id = documents.file_id("kept.md").ok().flatten().unwrap_or_else(|| panic!("the new document has a file id"));
        assert_eq!(documents.read_comments(&file_id).ok().flatten(), Some(part.clone()), "its comments part");
        assert_eq!(documents.read_entry(&file_id).ok().flatten(), None, "and no state made up for it");
        assert!(store.holds(&fresh).unwrap_or(false));
        // Another app holds the document store: the comments cannot be kept, so the target stays the
        // package the kit wrote, and the error says so.
        let holder = StoreLock::open(&root);
        assert!(holder.is_writer());
        let busy = root.join("busy.md");
        fs::write(&busy, &package).unwrap_or_else(|error| panic!("{error}"));
        let refused = settle(&root, &busy, None, result(&[], &[]));
        assert!(refused.as_ref().is_err_and(|why| why.contains("left as the package")), "{refused:?}");
        assert_eq!(fs::read(&busy).ok(), Some(package.clone()));
        holder.release();
        // The index still binds a path to an earlier document whose file went away, and that
        // document's comments part is stored: the new document's part is not written over it, and
        // the target stays the package.
        let earlier = DocumentStore::new(&root);
        let old_id = earlier.assign_file_id("again.md").unwrap_or_else(|error| panic!("{error}"));
        let old_part = serde_json::to_vec(&serde_json::json!({
            "format": "kition-comments/1", "role": "home", "file": { "sha256": "b".repeat(64) }, "threads": [
                { "id": "thread:t1", "anchor": { "page": "p1" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Earlier" }] }
            ]
        }))
        .unwrap_or_default();
        let meta = serde_json::json!({ "fileId": old_id, "kit": "kit.note", "path": "again.md", "fileStamp": "s" });
        earlier.write_comments(Access::Writer, &old_id, &meta, &old_part, None).unwrap_or_else(|error| panic!("{error}"));
        let again = root.join("again.md");
        fs::write(&again, &package).unwrap_or_else(|error| panic!("{error}"));
        let refused = settle(&root, &again, None, result(&[], &[]));
        assert!(refused.as_ref().is_err_and(|why| why.contains("left as the package")), "{refused:?}");
        assert_eq!(fs::read(&again).ok(), Some(package.clone()), "the package the kit wrote");
        assert_eq!(earlier.read_comments(&old_id).ok().flatten(), Some(old_part), "the earlier document's comments stay");
        let leftovers = fs::read_dir(&root).map(|entries| {
            entries.flatten().filter(|entry| matches!(entry.path().extension().and_then(|ext| ext.to_str()), Some("part" | "tmp"))).count()
        });
        assert_eq!(leftovers.ok(), Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn template_document_mode_survives_unpacking_and_restoring_the_package() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;

        let comments = serde_json::to_vec(&serde_json::json!({
            "format": "kition-comments/1", "role": "home", "file": { "sha256": sha256_hex(b"words") }, "threads": []
        }))?;
        let package = pack(&PackRequest { kit: "kit.note", file_name: "new.md", document: b"words", comments: Some(&comments), objects: vec![] })?;

        // A single mode might happen to match the process's default for new files.
        for mode in [0o600, 0o640] {
            let temp = tempfile::tempdir()?;
            let root = fs::canonicalize(temp.path())?;
            let target = root.join("new.md");
            fs::write(&target, &package)?;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;

            let holder = StoreLock::open(&root);
            assert!(holder.is_writer());
            let refused = settle(&root, &target, None, result(&[], &[]));
            holder.release();
            assert!(refused.is_err_and(|why| why.contains("left as the package")));
            assert_eq!(fs::read(&target)?, package);
            assert_eq!(fs::metadata(&target)?.permissions().mode() & 0o777, mode, "restored package");

            settle(&root, &target, None, result(&[], &[]))?;
            assert_eq!(fs::read(&target)?, b"words");
            assert_eq!(fs::metadata(&target)?.permissions().mode() & 0o777, mode, "plain document");
        }
        Ok(())
    }

    /// An instance with the content of a deleted document is a new document: it takes neither that
    /// document's comments nor its history.
    #[test]
    fn an_instance_is_not_taken_for_a_deleted_document_of_the_same_content() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let root = fs::canonicalize(temp.path()).unwrap_or_else(|error| panic!("{error}"));
        let documents = DocumentStore::new(&root);
        let old = root.join("old.md");
        fs::write(&old, b"template").unwrap_or_else(|error| panic!("{error}"));
        let old_id = documents.assign_file_id("old.md").unwrap_or_else(|error| panic!("{error}"));
        let meta = serde_json::json!({ "fileId": old_id, "kit": "kit.note", "path": "old.md", "fileStamp": "s" });
        let part = serde_json::to_vec(&serde_json::json!({
            "format": "kition-comments/1", "role": "home", "file": { "sha256": sha256_hex(b"template") }, "threads": []
        }))
        .unwrap_or_default();
        documents.write_comments(Access::Writer, &old_id, &meta, &part, None).unwrap_or_else(|error| panic!("{error}"));
        fs::remove_file(&old).unwrap_or_else(|error| panic!("{error}"));

        let target = root.join("new.md");
        fs::write(&target, b"template").unwrap_or_else(|error| panic!("{error}"));
        settle(&root, &target, None, result(&[], &[])).unwrap_or_else(|error| panic!("{error}"));
        let new_id = documents.recognize("new.md").ok().flatten().unwrap_or_else(|| panic!("the instance has an id"));
        assert_ne!(new_id, old_id);
        assert_eq!(documents.read_comments(&new_id).ok().flatten(), None);
        assert!(documents.read_comments(&old_id).ok().flatten().is_some(), "the deleted document keeps its data");
    }
}
