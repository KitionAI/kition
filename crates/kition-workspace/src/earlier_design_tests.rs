#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};
use tempfile::{NamedTempFile, TempDir};

use super::*;

/// The files Kition's own Mockup test documents were before the editor's name changed.
const APP: &[u8] = include_bytes!("../tests/fixtures/earlier/App.kdesign");
const SYSTEM: &[u8] = include_bytes!("../tests/fixtures/earlier/Design System.kdesign");
/// The same documents as Mockup has them.
const APP_TODAY: &[u8] = include_bytes!("../../kition-kits/tests/fixtures/App.kmockup");
const SYSTEM_TODAY: &[u8] =
    include_bytes!("../../kition-kits/tests/fixtures/Design System.kmockup");

fn packed(entries: &[(&str, String)], method: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file(*name, options).unwrap();
        writer.write_all(data.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn with_objects(objects: Value) -> Vec<u8> {
    packed(
        &[
            ("mimetype", "application/vnd.kition.design+zip".to_owned()),
            (
                "meta.json",
                json!({ "format": "kition.design", "formatVersion": 1, "kit": "kit.design", "docId": "d" }).to_string(),
            ),
            (
                "content.json",
                json!({ "kdm": 1, "kit": "kit.design", "objects": objects }).to_string(),
            ),
            ("assets/1", "bytes".to_owned()),
        ],
        CompressionMethod::Stored,
    )
}

fn file(kind: &str) -> Vec<u8> {
    with_objects(json!({ "a": { "$type": kind, "name": "kit.design" } }))
}

fn part(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut data = Vec::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

/// A folder with the files `files` in it.
fn folder(files: &[(&str, &[u8])]) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    folder
}

fn names(folder: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn converted(bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let folder = folder(&[("Shop.kdesign", bytes)]);
    mockup_bytes(&folder.path().join("Shop.kdesign"), None)
}

fn renamed(content: Vec<u8>) -> Vec<u8> {
    part_today(&content, &Libraries::of(Path::new("Shop.kdesign"), None)).unwrap_or(content)
}

fn create_beside(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut file = NamedTempFile::new_in(folder_of(path))?;
    file.write_all(bytes)?;
    let nothing = Origin {
        sha256: String::new(),
        place: Place {
            place: String::new(),
            within: None,
        },
    };
    Ok(place_beside(file.into_temp_path(), path, &nothing)?.path)
}

fn copy_beside(path: &Path, root: Option<&Path>, limits: &Limits) -> io::Result<Option<Copy>> {
    match prepare_within(path, root, limits)? {
        None => Ok(None),
        Some(Prepared::There(path)) => Ok(Some(Copy { path, made: false })),
        Some(Prepared::New(draft)) => draft.place().map(Some),
    }
}

fn mockup_state(path: &Path, root: Option<&Path>, state: &[u8]) -> Option<Vec<u8>> {
    state_today(state, &Libraries::of(path, root))
}

fn refusal(path: &Path) -> Option<String> {
    super::refusal(path, None)
}

/// The name of the copy of `path`, and whether it was made now.
fn opened(path: &Path) -> (String, bool) {
    let copy = to_mockup(path, None).unwrap().unwrap();
    let name = copy.path.file_name().unwrap().to_str().unwrap().to_owned();
    (name, copy.made)
}

#[test]
fn a_file_of_the_earlier_design_is_a_mockup_file_with_the_same_content() {
    let converted = converted(&file("Node")).unwrap().unwrap();
    assert_eq!(
        part(&converted, "mimetype"),
        b"application/vnd.kition.mockup+zip"
    );
    let meta: Value = serde_json::from_slice(&part(&converted, "meta.json")).unwrap();
    assert_eq!(
        meta,
        json!({ "format": "kition.mockup", "formatVersion": 1, "kit": "kit.mockup", "docId": "d" })
    );
    let content: Value = serde_json::from_slice(&part(&converted, "content.json")).unwrap();
    assert_eq!(
        content,
        json!({ "kdm": 1, "kit": "kit.mockup", "objects": { "a": { "$type": "Node", "name": "kit.design" } } })
    );
    assert_eq!(part(&converted, "assets/1"), b"bytes");
    let mut archive = ZipArchive::new(Cursor::new(converted)).unwrap();
    let first = archive.by_index(0).unwrap();
    assert_eq!(first.name(), "mimetype");
    assert_eq!(first.compression(), CompressionMethod::Stored);
}

#[test]
fn the_root_of_an_earlier_design_is_the_root_of_a_mockup() {
    let content = json!({ "kdm": 1, "kit": "kit.design", "objects": {
        "7a": { "$type": "Node", "name": "design" },
        "design": { "$type": "Design", "settings": { "kind": "design" } },
        "e1": { "$type": "CommentThread", "anchor": { "ids": ["design"] } },
        "z9": { "$type": "CommentThread", "anchor": { "ids": ["7a"] } },
    } });
    let renamed: Value =
        serde_json::from_slice(&renamed(content.to_string().into_bytes())).unwrap();
    assert_eq!(
        renamed.to_string(),
        json!({ "kdm": 1, "kit": "kit.mockup", "objects": {
            "7a": { "$type": "Node", "name": "design" },
            "e1": { "$type": "CommentThread", "anchor": { "ids": ["mockup"] } },
            "mockup": { "$type": "Mockup", "settings": { "kind": "design" } },
            "z9": { "$type": "CommentThread", "anchor": { "ids": ["7a"] } },
        } })
        .to_string()
    );
}

#[test]
fn every_other_file_stays_as_it_is() {
    assert!(converted(&file("Page")).unwrap().is_none());
    assert!(converted(b"not a document").unwrap().is_none());
    let folder = tempfile::tempdir().unwrap();
    let today = folder.path().join("Poster.kdesign");
    fs::write(&today, file("Page")).unwrap();
    assert_eq!(to_mockup(&today, None).unwrap(), None);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn the_new_file_replaces_none_of_its_name() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("Shop.kmockup"), b"mine").unwrap();
    let made = create_beside(&folder.path().join("Shop.kdesign"), b"new").unwrap();
    assert_eq!(made, folder.path().join("Shop 2.kmockup"));
    assert_eq!(
        fs::read(folder.path().join("Shop.kmockup")).unwrap(),
        b"mine"
    );
    assert_eq!(fs::read(made).unwrap(), b"new");
}

#[test]
fn the_persons_file_stays_where_it_is_byte_for_byte() {
    let source = file("Node");
    let folder = folder(&[("Shop.kdesign", &source)]);
    let path = folder.path().join("Shop.kdesign");
    let copy = to_mockup(&path, None).unwrap().unwrap();
    assert_eq!(copy.path, folder.path().join("Shop.kmockup"));
    assert!(copy.made);
    assert_eq!(fs::read(&path).unwrap(), source);
    assert_eq!(names(&folder), ["Shop.kdesign", "Shop.kmockup"]);
}

#[test]
fn a_design_opened_again_opens_the_copy_it_has() {
    let folder = folder(&[("Shop.kdesign", &file("Node"))]);
    let path = folder.path().join("Shop.kdesign");
    let first = to_mockup(&path, None).unwrap().unwrap().path;
    let again = |path: &Path| {
        let copy = to_mockup(path, None).unwrap().unwrap();
        (
            copy.path.file_name().unwrap().to_str().unwrap().to_owned(),
            copy.made,
        )
    };
    assert_eq!(again(&path), ("Shop.kmockup".to_owned(), false));
    // The person named the copy otherwise.
    fs::rename(&first, folder.path().join("Autumn shop.kmockup")).unwrap();
    assert_eq!(again(&path), ("Autumn shop.kmockup".to_owned(), false));
    // The same design under another name is another document.
    let duplicate = folder.path().join("Shop copy.kdesign");
    fs::copy(&path, &duplicate).unwrap();
    fs::rename(folder.path().join("Autumn shop.kmockup"), &first).unwrap();
    assert_eq!(again(&duplicate), ("Shop copy.kmockup".to_owned(), true));
    assert_eq!(again(&duplicate), ("Shop copy.kmockup".to_owned(), false));
    assert_eq!(again(&path), ("Shop.kmockup".to_owned(), false));
    // A design changed since its copy was made is not what the copy holds.
    fs::write(
        &path,
        with_objects(json!({ "b": { "$type": "Node", "name": "later" } })),
    )
    .unwrap();
    assert_eq!(again(&path), ("Shop 2.kmockup".to_owned(), true));
    assert_eq!(again(&path), ("Shop 2.kmockup".to_owned(), false));
    assert_eq!(
        part(&fs::read(&first).unwrap(), "content.json"),
        part(&converted(&file("Node")).unwrap().unwrap(), "content.json")
    );
}

#[test]
fn a_real_pair_is_what_mockup_writes_and_the_document_names_the_librarys_copy() {
    let folder = folder(&[("App.kdesign", APP), ("Design System.kdesign", SYSTEM)]);
    let library = to_mockup(
        &folder.path().join("Design System.kdesign"),
        Some(folder.path()),
    );
    let library = fs::read(library.unwrap().unwrap().path).unwrap();
    for name in ["mimetype", "content.json", "library/content.json"] {
        assert_eq!(part(&library, name), part(SYSTEM_TODAY, name), "{name}");
    }
    let app = to_mockup(&folder.path().join("App.kdesign"), Some(folder.path()));
    let app = fs::read(app.unwrap().unwrap().path).unwrap();
    assert_eq!(part(&app, "content.json"), part(APP_TODAY, "content.json"));
    let json = |bytes: &[u8]| serde_json::from_slice::<Value>(&part(bytes, "meta.json")).unwrap();
    assert_eq!(json(&app), json(APP_TODAY));
    assert_eq!(json(&library), json(SYSTEM_TODAY));
}

/// The path the copy of a document in `Work/` has for the library `path`.
fn library_path(path: &str, files: &[(&str, &[u8])], converted: &[&str]) -> String {
    let document = with_objects(json!({
        "a": { "$type": "Node" },
        "l": { "$type": "Library", "name": "Icons", "path": path },
    }));
    let folder = folder(files);
    let root = folder.path().join("Workspace");
    fs::create_dir_all(root.join("Work")).unwrap();
    for name in converted {
        assert!(
            to_mockup(&folder.path().join(name), None)
                .unwrap()
                .unwrap()
                .made
        );
    }
    let document_path = root.join("Work/App.kdesign");
    fs::write(&document_path, document).unwrap();
    let copy = to_mockup(&document_path, Some(&root)).unwrap().unwrap();
    let content = part(&fs::read(copy.path).unwrap(), "content.json");
    let content: Value = serde_json::from_slice(&content).unwrap();
    content["objects"]["l"]["path"].as_str().unwrap().to_owned()
}

#[test]
fn a_documents_library_is_the_copy_there_is_and_stays_when_there_is_none() {
    let icons = file("Node");
    let icons: &[u8] = &icons;
    let beside = "Workspace/Work/Icons.kdesign";
    assert_eq!(
        library_path("Icons.kdesign", &[(beside, icons)], &[beside]),
        "Icons.kmockup"
    );
    let shared = "Workspace/Libraries/My Icons.kdesign";
    for (path, today) in [
        (
            "../Libraries/My Icons.kdesign",
            "../Libraries/My Icons.kmockup",
        ),
        ("/Libraries/My Icons.kdesign", "/Libraries/My Icons.kmockup"),
    ] {
        assert_eq!(library_path(path, &[(shared, icons)], &[shared]), today);
    }
    // Its name was taken.
    let taken: (&str, &[u8]) = ("Workspace/Work/Icons.kmockup", b"another");
    assert_eq!(
        library_path("Icons.kdesign", &[(beside, icons), taken], &[beside]),
        "Icons 2.kmockup"
    );
    // No copy yet, none at all, a library of today's Design, and one outside the workspace.
    assert_eq!(
        library_path("Icons.kdesign", &[(beside, icons)], &[]),
        "Icons.kdesign"
    );
    assert_eq!(library_path("Icons.kdesign", &[], &[]), "Icons.kdesign");
    let poster = file("Page");
    assert_eq!(
        library_path("Icons.kdesign", &[(beside, &poster), taken], &[]),
        "Icons.kdesign"
    );
    let outside = "Icons.kdesign";
    assert_eq!(
        library_path("../../Icons.kdesign", &[(outside, icons)], &[outside]),
        "../../Icons.kdesign"
    );
}

#[test]
fn what_the_copy_does_not_rename_keeps_its_bytes() {
    let content = concat!(
        "{\"kdm\":1,\"kit\":\"kit.design\",\"objects\":{\n",
        "\"a\":{\"$type\":\"Node\",\"x\":0.10000000000000000555,\"big\":123456789012345678901,\"text\":\"\\u4f60 A\\/B\"},\n",
        "\"design\":{\"$type\":\"Design\",\"y\":1e-7}\n}}\n"
    );
    assert_eq!(
        String::from_utf8(renamed(content.as_bytes().to_vec())).unwrap(),
        content.replace("kit.design", "kit.mockup").replace(
            "\"design\":{\"$type\":\"Design\"",
            "\"mockup\":{\"$type\":\"Mockup\""
        )
    );
    // Every part that is no JSON is copied packed as it was.
    let design = packed(
        &[
            ("mimetype", "application/vnd.kition.design+zip".to_owned()),
            ("content.json", content.to_owned()),
            ("assets/1", "bytes ".repeat(100)),
        ],
        CompressionMethod::Deflated,
    );
    let copy = converted(&design).unwrap().unwrap();
    assert_eq!(part(&copy, "assets/1"), "bytes ".repeat(100).as_bytes());
    let mut archive = ZipArchive::new(Cursor::new(copy)).unwrap();
    assert_eq!(
        archive.by_name("assets/1").unwrap().compression(),
        CompressionMethod::Deflated
    );
}

#[test]
fn a_design_too_large_to_copy_is_refused_and_says_what_is_too_large() {
    let packed = packed(
        &[
            ("mimetype", "application/vnd.kition.design+zip".to_owned()),
            (
                "content.json",
                json!({ "kit": "kit.design", "objects": { "a": { "$type": "Node" } } }).to_string(),
            ),
            ("assets/1", "0".repeat(4 << 20)),
        ],
        CompressionMethod::Deflated,
    );
    let folder = folder(&[("Shop.kdesign", &packed)]);
    let path = folder.path().join("Shop.kdesign");
    let refused = |limits: Limits| {
        let error = copy_beside(&path, None, &limits).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(names(&folder), ["Shop.kdesign"]);
        error.to_string()
    };
    for (limits, what) in [
        (
            Limits {
                file: 100,
                ..LIMITS
            },
            "the file is larger than",
        ),
        (
            Limits {
                entries: 2,
                ..LIMITS
            },
            "it holds more than 2 files",
        ),
        (
            Limits {
                entry: 1 << 20,
                ..LIMITS
            },
            "assets/1 in it is larger than 1 MB",
        ),
        (
            Limits {
                entry: 10,
                ..LIMITS
            },
            "content.json in it is larger",
        ),
        (
            Limits {
                total: 1 << 20,
                ..LIMITS
            },
            "unpacked, it is larger than 1 MB",
        ),
    ] {
        let error = refused(limits);
        assert!(
            error.starts_with("this design is too large to copy: ") && error.contains(what),
            "{error}"
        );
    }
    assert!(copy_beside(&path, None, &LIMITS).unwrap().unwrap().made);
}

/// A file that says it holds more than a ZIP without the 64-bit records can is refused by its last
/// bytes, before a list of that length is made.
#[test]
fn a_design_that_claims_a_list_of_files_without_end_is_refused() {
    let mut bytes = file("Node");
    let end = bytes.len() - 22;
    bytes[end + 10..end + 12].copy_from_slice(&u16::MAX.to_le_bytes());
    let error = converted(&bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
}

#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_written_is_an_error_and_the_design_stays() {
    use std::os::unix::fs::PermissionsExt;
    let source = file("Node");
    let folder = folder(&[("Shop.kdesign", &source)]);
    let path = folder.path().join("Shop.kdesign");
    let set = |mode| fs::set_permissions(folder.path(), fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    let failed = to_mockup(&path, None);
    // The bytes of the copy are there for a place the person chooses.
    let bytes = mockup_bytes(&path, None).unwrap().unwrap();
    set(0o755);
    assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(names(&folder), ["Shop.kdesign"]);
    assert_eq!(fs::read(&path).unwrap(), source);
    let made = to_mockup(&path, None).unwrap().unwrap().path;
    assert_eq!(fs::read(made).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn the_copy_of_a_design_only_its_owner_reads_is_its_owners_too() {
    use std::os::unix::fs::PermissionsExt;
    let folder = folder(&[("Shop.kdesign", &file("Node"))]);
    let path = folder.path().join("Shop.kdesign");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let made = to_mockup(&path, None).unwrap().unwrap().path;
    assert_eq!(
        fs::metadata(made).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn a_refusal_makes_nothing_and_names_the_copy_there_is() {
    let folder = folder(&[
        ("Shop.kdesign", &file("Node")),
        ("Poster.kdesign", &file("Page")),
        ("Notes.md", b"notes"),
    ]);
    let path = folder.path().join("Shop.kdesign");
    let before = refusal(&path).unwrap();
    assert!(
        before.contains("A person has to open it once in Kition"),
        "{before}"
    );
    assert_eq!(
        names(&folder),
        ["Notes.md", "Poster.kdesign", "Shop.kdesign"]
    );
    to_mockup(&path, None).unwrap();
    let after = refusal(&path).unwrap();
    assert!(
        after.contains("Its Kition Mockup copy is Shop.kmockup: use that file"),
        "{after}"
    );
    for other in ["Poster.kdesign", "Notes.md", "Shop.kmockup", "None.kdesign"] {
        assert_eq!(refusal(&folder.path().join(other)), None, "{other}");
    }
}

#[test]
fn a_kept_state_of_the_earlier_design_is_one_mockup_reads() {
    let state = part(SYSTEM, "content.json");
    let path = Path::new("Design System.kdesign");
    assert_eq!(
        mockup_state(path, None, &state).unwrap(),
        part(SYSTEM_TODAY, "content.json")
    );
    assert_eq!(mockup_state(path, None, b"garbage"), None);
    let today = json!({ "kit": "kit.design", "objects": { "a": { "$type": "Page" } } });
    assert_eq!(mockup_state(path, None, today.to_string().as_bytes()), None);
}

/// The copy the person worked on and named otherwise is the first design's: its duplicate, which has the
/// same bytes, gets a copy of its own.
#[test]
fn a_duplicate_of_a_design_never_opens_the_copy_the_person_worked_on() {
    let folder = folder(&[("A.kdesign", &file("Node"))]);
    let there = |name: &str| folder.path().join(name);
    assert_eq!(opened(&there("A.kdesign")), ("A.kmockup".to_owned(), true));
    fs::rename(there("A.kmockup"), there("Final.kmockup")).unwrap();
    fs::copy(there("A.kdesign"), there("B.kdesign")).unwrap();
    assert_eq!(opened(&there("B.kdesign")), ("B.kmockup".to_owned(), true));
    assert_eq!(
        opened(&there("A.kdesign")),
        ("Final.kmockup".to_owned(), false)
    );
    // Of two copies with names of the person's, nobody can tell which one it is.
    fs::copy(there("Final.kmockup"), there("Final copy.kmockup")).unwrap();
    assert_eq!(opened(&there("A.kdesign")), ("A.kmockup".to_owned(), true));
    assert_eq!(opened(&there("A.kdesign")), ("A.kmockup".to_owned(), false));
}

/// The place is the design's in its workspace and on this computer: it is the same design in both.
#[test]
fn a_design_has_one_copy_in_its_workspace_and_out_of_it() {
    let folder = folder(&[("Work/Shop.kdesign", &file("Node"))]);
    let path = folder.path().join("Work/Shop.kdesign");
    let made = to_mockup(&path, None).unwrap().unwrap();
    let again = to_mockup(&path, Some(folder.path())).unwrap().unwrap();
    assert_eq!((again.path, again.made), (made.path.clone(), false));
    // The copy names no folder of the person's.
    let origin = String::from_utf8(part(&fs::read(made.path).unwrap(), ORIGIN)).unwrap();
    assert!(
        !origin.contains("Work") && !origin.contains("Shop"),
        "{origin}"
    );
}

/// Gives the folder `root` the id a workspace has.
fn as_workspace(root: &Path) {
    let store = crate::AssetStore::new(root, None).unwrap_or_else(|error| panic!("{error}"));
    store
        .ensure_manifest()
        .unwrap_or_else(|error| panic!("{error}"));
}

/// Two workspaces with the same design at the same place in them: the copy the person worked on in one is
/// no copy of the other's, wherever they put it. A workspace that moved is still the same one.
#[test]
fn the_same_design_in_another_workspace_gets_a_copy_of_its_own() {
    let design = file("Node");
    let folder = folder(&[
        ("First/Work/Shop.kdesign", &design),
        ("Second/Work/Shop.kdesign", &design),
    ]);
    let there = |path: &str| folder.path().join(path);
    let open = |workspace: &str, root: bool| {
        let root = root.then(|| there(workspace));
        let path = there(workspace).join("Work/Shop.kdesign");
        let copy = to_mockup(&path, root.as_deref()).unwrap().unwrap();
        let name = copy.path.file_name().unwrap().to_str().unwrap().to_owned();
        (name, copy.made)
    };
    as_workspace(&there("First"));
    as_workspace(&there("Second"));
    assert_eq!(open("First", true), ("Shop.kmockup".to_owned(), true));
    // Opened from outside its workspace, it is the same design.
    assert_eq!(open("First", false), ("Shop.kmockup".to_owned(), false));
    fs::rename(
        there("First/Work/Shop.kmockup"),
        there("Second/Work/Final.kmockup"),
    )
    .unwrap();
    assert_eq!(open("Second", true), ("Shop.kmockup".to_owned(), true));
    // The library that is gone was the second workspace's, and the copy there is the first one's.
    fs::remove_file(there("Second/Work/Shop.kdesign")).unwrap();
    let library = || {
        let document = there("Second/Work/App.kdesign");
        Libraries::of(&document, Some(&there("Second"))).today("Shop.kdesign")
    };
    assert_eq!(library().as_deref(), Some("Shop.kmockup"));
    fs::rename(
        there("Second/Work/Final.kmockup"),
        there("Second/Work/Shop.kmockup"),
    )
    .unwrap();
    assert_eq!(library(), None);

    assert_eq!(open("First", true), ("Shop.kmockup".to_owned(), true));
    fs::rename(there("First"), there("Moved")).unwrap();
    assert_eq!(open("Moved", true), ("Shop.kmockup".to_owned(), false));
    // Without the workspace nobody can tell that it is the same design.
    assert_eq!(open("Moved", false), ("Shop 2.kmockup".to_owned(), true));
}

/// Another program puts another design of the same size and time in its place while it is copied.
#[test]
fn a_copy_names_the_bytes_it_is_made_of() {
    let named = |name: &str| with_objects(json!({ "a": { "$type": "Node", "name": name } }));
    let (first, second) = (named("first"), named("other"));
    assert_eq!(first.len(), second.len());
    let folder = folder(&[("Shop.kdesign", &first), ("Other.kdesign", &second)]);
    let path = folder.path().join("Shop.kdesign");
    let mut open = Earlier::open(&path, &LIMITS).unwrap().unwrap();
    let other = folder.path().join("Other.kdesign");
    let time = open.metadata.modified().unwrap();
    File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(time)
        .unwrap();
    fs::rename(other, &path).unwrap();
    let source = open.source(None).unwrap();
    assert_eq!(source.sha256, hex::encode(Sha256::digest(&first)));
    let mut copy = Vec::new();
    open.write_copy(&source, &Libraries::of(&path, None), Cursor::new(&mut copy))
        .unwrap();
    assert!(
        String::from_utf8(part(&copy, CONTENT))
            .unwrap()
            .contains("first")
    );
}

#[test]
fn a_library_that_is_gone_is_its_own_copy_and_no_others() {
    let icons = file("Node");
    let folder = folder(&[("Icons.kdesign", &icons), ("Shop.kdesign", &icons)]);
    let there = |name: &str| folder.path().join(name);
    let today = || Libraries::of(&there("App.kdesign"), Some(folder.path())).today("Icons.kdesign");
    to_mockup(&there("Icons.kdesign"), Some(folder.path())).unwrap();
    fs::remove_file(there("Icons.kdesign")).unwrap();
    assert_eq!(today().as_deref(), Some("Icons.kmockup"));
    // Another design's copy has the name.
    to_mockup(&there("Shop.kdesign"), Some(folder.path())).unwrap();
    fs::rename(there("Shop.kmockup"), there("Icons.kmockup")).unwrap();
    assert_eq!(today(), None);
}

/// Every kept version names the same libraries, and a library may be large.
#[test]
fn a_library_is_looked_for_once() {
    let folder = folder(&[("Icons.kdesign", &file("Node"))]);
    let path = folder.path().join("Icons.kdesign");
    let copy = to_mockup(&path, None).unwrap().unwrap().path;
    let libraries = Libraries::of(&folder.path().join("App.kdesign"), None);
    assert_eq!(
        libraries.today("Icons.kdesign").as_deref(),
        Some("Icons.kmockup")
    );
    fs::remove_file(copy).unwrap();
    assert_eq!(
        libraries.today("Icons.kdesign").as_deref(),
        Some("Icons.kmockup")
    );
}

/// A copy has no name of its own until it is whole, and then takes no file's: the one another program made
/// of the same design meanwhile is the copy, and any other file stays beside it.
#[test]
fn a_copy_is_seen_once_it_is_whole_and_is_the_only_one() {
    let folder = folder(&[("Shop.kdesign", &file("Node"))]);
    let path = folder.path().join("Shop.kdesign");
    let draft = || match prepare(&path, None).unwrap() {
        Some(Prepared::New(draft)) => draft,
        _ => panic!("there is no copy yet"),
    };
    let seen = || -> Vec<String> {
        names(&folder)
            .into_iter()
            .filter(|name| !name.starts_with('.'))
            .collect()
    };
    let first = draft();
    assert_eq!(seen(), ["Shop.kdesign"]);
    let theirs = mockup_bytes(&path, None).unwrap().unwrap();
    fs::write(folder.path().join("Shop.kmockup"), &theirs).unwrap();
    let copy = first.place().unwrap();
    assert_eq!(
        (copy.path, copy.made),
        (folder.path().join("Shop.kmockup"), false)
    );
    assert_eq!(names(&folder), ["Shop.kdesign", "Shop.kmockup"]);

    fs::remove_file(folder.path().join("Shop.kmockup")).unwrap();
    let second = draft();
    fs::write(folder.path().join("Shop.kmockup"), b"another").unwrap();
    let copy = second.place().unwrap();
    assert_eq!(
        (copy.path, copy.made),
        (folder.path().join("Shop 2.kmockup"), true)
    );
    assert_eq!(
        fs::read(folder.path().join("Shop.kmockup")).unwrap(),
        b"another"
    );
}

/// Bytes after the end of a ZIP are nobody's, and its readers pass over them.
#[test]
fn a_design_with_bytes_after_its_end_is_still_a_design() {
    let mut design = file("Node");
    let whole = converted(&design).unwrap().unwrap();
    design.extend(vec![0; 4096]);
    let padded = converted(&design).unwrap().unwrap();
    assert_eq!(part(&padded, CONTENT), part(&whole, CONTENT));
    // As many as the kits' reader looks past.
    let far = |design: Vec<u8>| [design, vec![0; 1 << 16]].concat();
    let padded = converted(&far(file("Node"))).unwrap().unwrap();
    assert_eq!(part(&padded, CONTENT), part(&whole, CONTENT));
    assert!(converted(&far(file("Page"))).unwrap().is_none());
}

/// What begins as a design and cannot be read for certain is an error: taken for a design of today, it
/// would open in an editor that shows an empty page.
#[test]
fn a_design_nobody_can_read_for_certain_is_an_error() {
    let design = file("Node");
    let cut = design[..design.len() / 2].to_vec();
    let two = [design.clone(), file("Page")].concat();
    // The second one's list of files is further from its beginning than all of the first is long.
    let page = json!({ "kit": "kit.design", "objects": { "a": { "$type": "Page" } } });
    let larger = packed(
        &[
            ("mimetype", EARLIER.written.mimetype.clone()),
            (CONTENT, page.to_string()),
            ("assets/1", "0".repeat(2 * design.len())),
        ],
        CompressionMethod::Stored,
    );
    let two_unlike = [design.clone(), larger].concat();
    let no_content = packed(
        &[("mimetype", EARLIER.written.mimetype.clone())],
        CompressionMethod::Stored,
    );
    let garbled = packed(
        &[
            ("mimetype", EARLIER.written.mimetype.clone()),
            (CONTENT, "{\"kit\":\"kit.design\",".to_owned()),
        ],
        CompressionMethod::Stored,
    );
    for (what, bytes) in [
        ("cut", cut),
        ("two", two),
        ("two unlike", two_unlike),
        ("none", no_content),
        ("garbled", garbled),
    ] {
        let folder = folder(&[("Shop.kdesign", &bytes)]);
        let path = folder.path().join("Shop.kdesign");
        let error = is_earlier(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{what}: {error}");
        assert!(to_mockup(&path, None).is_err(), "{what}");
        assert_eq!(names(&folder), ["Shop.kdesign"], "{what}");
        let refused = refusal(&path).unwrap();
        assert!(
            refused.starts_with("Kition cannot tell which of its editors made this file"),
            "{refused}"
        );
    }
    // A copy someone sent is a ZIP and no design: it is unpacked, or its editor refuses it.
    let sent = packed(
        &[("kition.json", "{}".to_owned())],
        CompressionMethod::Stored,
    );
    assert!(converted(&sent).unwrap().is_none());
}

/// Mockup opens files of up to 1 GB: a copy it would refuse is not made.
#[test]
fn a_copy_larger_than_its_editor_opens_is_not_made() {
    let design = file("Node");
    let folder = folder(&[("Shop.kdesign", &design)]);
    let path = folder.path().join("Shop.kdesign");
    // The copy says what it was made of, so it is a little larger than the design.
    let limits = Limits {
        file: design.len() as u64,
        ..LIMITS
    };
    let error = copy_beside(&path, None, &limits).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(names(&folder), ["Shop.kdesign"]);
    assert_eq!(LIMITS.file, 1 << 30);
}

/// The copy has a part more than the design, and its content may be longer: a design at a limit is refused
/// before a copy past it is there, also one the person would save elsewhere.
#[test]
fn a_copy_past_a_limit_its_design_keeps_is_not_made() {
    let design = with_objects(json!({
        "a": { "$type": "Node" },
        "design": { "$type": "Design" },
    }));
    let folder = folder(&[("Shop.kdesign", &design)]);
    let path = folder.path().join("Shop.kdesign");
    let mut archive = ZipArchive::new(Cursor::new(&design)).unwrap();
    let content = archive.by_name(CONTENT).unwrap().size();
    let total = (0..archive.len()).map(|index| archive.by_index(index).unwrap().size());
    let total: u64 = total.sum();
    for (limits, what) in [
        (
            Limits {
                entries: 4,
                ..LIMITS
            },
            "it holds more than 4 files",
        ),
        (Limits { total, ..LIMITS }, "unpacked, it is larger than"),
        (
            Limits {
                entry: content,
                ..LIMITS
            },
            "content.json in it is larger than",
        ),
    ] {
        assert!(Earlier::open(&path, &limits).unwrap().is_some(), "{what}");
        let error = copy_beside(&path, None, &limits).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert!(error.to_string().contains(what), "{error}");
        assert_eq!(names(&folder), ["Shop.kdesign"]);
    }
    assert_eq!(LIMITS.entries, 65_534);
}
