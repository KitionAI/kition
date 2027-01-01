use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use kition_document_store::STORE_DAMAGED;
use serde_json::json;

use super::*;

/// The assets `carried` finds.
fn referenced_assets(root: &Path, path: &str, document: &[u8]) -> io::Result<BTreeSet<String>> {
    carried(root, path, document).map(|carried| carried.assets)
}

fn store(root: &Path) -> DocumentStore {
    DocumentStore::new(root)
}

fn ok<T>(result: io::Result<T>) -> T {
    result.unwrap_or_else(|err| panic!("{err}"))
}

fn workspace() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let root = fs::canonicalize(dir.path()).unwrap_or_else(|err| panic!("{err}"));
    (dir, root)
}

/// Every entry of a ZIP: its bytes and whether it is stored uncompressed.
fn entries(bytes: &[u8]) -> BTreeMap<String, (Vec<u8>, bool)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap_or_else(|err| panic!("{err}"));
    let mut out = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .unwrap_or_else(|err| panic!("{err}"));
        let stored = entry.compression() == CompressionMethod::Stored;
        let name = entry.name().to_owned();
        let mut data = Vec::new();
        ok(entry.read_to_end(&mut data));
        out.insert(name, (data, stored));
    }
    out
}

fn json_of(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or_else(|err| panic!("{err}"))
}

/// Whether `bytes` are a Kition package (a ZIP whose `kition.json` names this format).
fn is_package(bytes: &[u8]) -> bool {
    looks_like_zip(bytes)
        && ZipArchive::new(Cursor::new(bytes))
            .ok()
            .is_some_and(|mut archive| manifest(&mut archive).ok().flatten().is_some())
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";
const SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

#[test]
fn scan_finds_each_reference_once_and_nothing_else() {
    let a = sha256_hex(b"a");
    let b = sha256_hex(b"b");
    let text = format!(
        "![x](kition-asset:{a}) {{\"url\":\"kition-asset:{}\"}} kition-asset:{a} \
         kition-asset:{b}0 kition-asset:abc kition-blob:{b} kition-asset:",
        b.to_ascii_uppercase()
    );
    let mut found = BTreeSet::new();
    scan(text.as_bytes(), &mut found);
    assert_eq!(found, BTreeSet::from([a, b]));
}

#[test]
fn references_come_from_the_file_and_from_its_kdm_state() {
    let (_dir, root) = workspace();
    let in_file = sha256_hex(b"in file");
    let in_kdm_state = sha256_hex(b"in KDM state");
    ok(docstore::write_index(
        &root,
        Access::Writer,
        &BTreeMap::from([("Report.ktable".to_owned(), "doc-1".to_owned())]),
        None,
    ));
    let snapshot = format!("{{\"kdm\":1,\"cells\":[{{\"url\":\"kition-asset:{in_kdm_state}\"}}]}}");
    ok(store(&root).write_entry(
        Access::Writer,
        "doc-1",
        Save {
            write: Write {
                meta: &json!({ "fileId": "doc-1" }),
                snapshot: snapshot.as_bytes(),
                version: "v1",
                blobs: None,
                comments: None,
            },
            checkpoint: None,
            expected: None,
            file: None,
        },
    ));
    let document = format!("SQLite format 3\0 kition-asset:{in_file}");
    let found = ok(referenced_assets(
        &root,
        "Report.ktable",
        document.as_bytes(),
    ));
    assert_eq!(found, BTreeSet::from([in_file.clone(), in_kdm_state]));
    // Another file's KDM state is not this one's.
    assert_eq!(
        ok(referenced_assets(
            &root,
            "Other.ktable",
            document.as_bytes()
        )),
        BTreeSet::from([in_file])
    );
}

#[test]
fn references_inside_a_compressed_entry_of_a_zip_document_are_found() {
    let (_dir, root) = workspace();
    let deflated = sha256_hex(b"in content.json");
    let plain = sha256_hex(b"in a stored entry");
    let content = format!("{{\"objects\":[{{\"lut\":\"kition-asset:{deflated}\"}}]}}").repeat(20);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    ok(writer.start_file("mimetype", stored).map_err(zip_error));
    ok(std::io::Write::write_all(
        &mut writer,
        b"application/vnd.kition.film+zip",
    ));
    ok(writer
        .start_file("content.json", deflate)
        .map_err(zip_error));
    ok(std::io::Write::write_all(&mut writer, content.as_bytes()));
    ok(writer.start_file("notes.txt", stored).map_err(zip_error));
    ok(std::io::Write::write_all(
        &mut writer,
        format!("kition-asset:{plain}").as_bytes(),
    ));
    let bytes = ok(writer.finish().map_err(zip_error)).into_inner();
    let mut raw = BTreeSet::new();
    scan(&bytes, &mut raw);
    assert!(
        !raw.contains(&deflated),
        "the control: the deflated reference is not in the raw bytes"
    );
    let found = ok(referenced_assets(&root, "Cut.kfilm", &bytes));
    assert_eq!(found, BTreeSet::from([deflated, plain]));
    // Bytes that only look like a ZIP are scanned as bytes.
    let mut fake = b"PK\x03\x04 not a zip ".to_vec();
    fake.extend_from_slice(format!("kition-asset:{}", sha256_hex(b"raw")).as_bytes());
    assert_eq!(
        ok(referenced_assets(&root, "Fake.kfilm", &fake)),
        BTreeSet::from([sha256_hex(b"raw")])
    );
}

#[test]
fn a_package_holds_the_document_and_every_asset_it_refers_to() {
    let (_dir, root) = workspace();
    let png = ok(assets::put(&root, PNG, "image/png", None));
    let svg = ok(assets::put(&root, SVG, "image/svg+xml", None));
    let gone = sha256_hex(b"not in the store");
    let unused = ok(assets::put(&root, b"unused", "text/plain", None));
    let document = b"SQLite format 3\0 the table".repeat(20);
    let references = BTreeSet::from([png.clone(), svg.clone(), gone.clone()]);
    let packed = ok(pack(
        &root,
        &PackRequest {
            file_name: "Report.ktable",
            kit: "kit.table",
            document: &document,
            references: &references,
            text: false,
            linked: &[],
            comments: None,
        },
    ));
    assert_eq!(packed.name, "Report.ktable");
    assert_eq!(packed.missing, vec![gone]);
    assert!(packed.bytes.starts_with(b"PK\x03\x04"));
    let entries = entries(&packed.bytes);
    let mut expected_names = vec![
        "kition.json".to_owned(),
        "document/Report.ktable".to_owned(),
        format!("objects/sha256/{png}"),
        format!("objects/sha256/{png}.json"),
        format!("objects/sha256/{svg}"),
        format!("objects/sha256/{svg}.json"),
    ];
    expected_names.sort();
    assert_eq!(entries.keys().cloned().collect::<Vec<_>>(), expected_names);
    assert!(!entries.keys().any(|name| name.contains(&unused)));
    assert_eq!(
        json_of(&entries["kition.json"].0),
        json!({ "format": "kition-package/2", "kit": "kit.table", "document": "document/Report.ktable" })
    );
    assert_eq!(entries["document/Report.ktable"].0, document);
    assert!(
        !entries["document/Report.ktable"].1,
        "the document is compressed"
    );
    let png_entry = &entries[&format!("objects/sha256/{png}")];
    assert_eq!(
        (png_entry.0.as_slice(), png_entry.1),
        (PNG, true),
        "a PNG is stored"
    );
    let svg_entry = &entries[&format!("objects/sha256/{svg}")];
    assert_eq!(
        (svg_entry.0.as_slice(), svg_entry.1),
        (SVG, false),
        "an SVG is compressed"
    );
    assert_eq!(
        json_of(&entries[&format!("objects/sha256/{png}.json")].0),
        json!({ "mime": "image/png", "size": PNG.len() })
    );
    assert!(is_package(&packed.bytes));
}

#[test]
fn a_text_package_is_a_zip_any_editor_reads() {
    let (_dir, root) = workspace();
    let png = ok(assets::put(&root, PNG, "image/png", None));
    let gone = sha256_hex(b"not in the store");
    let note = format!(
        "# Trip\n\n![beach](kition-asset:{png})\n\n![gone](kition-asset:{gone})\n![again](kition-asset:{png})\n"
    );
    let references = BTreeSet::from([png.clone(), gone.clone()]);
    let packed = ok(pack(
        &root,
        &PackRequest {
            file_name: "Trip.md",
            kit: "kit.note",
            document: note.as_bytes(),
            references: &references,
            text: true,
            linked: &[],
            comments: None,
        },
    ));
    assert_eq!(packed.name, "Trip.zip");
    let entries = entries(&packed.bytes);
    let link = format!("assets/{png}.png");
    assert_eq!(
        entries.keys().cloned().collect::<Vec<_>>(),
        vec!["Trip.md".to_owned(), link.clone(), "kition.json".to_owned()]
    );
    assert_eq!(
        String::from_utf8_lossy(&entries["Trip.md"].0),
        format!("# Trip\n\n![beach]({link})\n\n![gone](kition-asset:{gone})\n![again]({link})\n")
    );
    assert_eq!(entries[&link].0, PNG);
    assert_eq!(
        json_of(&entries["kition.json"].0),
        json!({ "format": "kition-package/2", "kit": "kit.note", "document": "Trip.md", "assets": "assets/" })
    );
}

#[test]
fn unpacking_puts_the_assets_into_the_store_and_answers_the_document() {
    let (_sender, from) = workspace();
    let png = ok(assets::put(&from, PNG, "image/png", None));
    let document = format!("{{\"image\":\"kition-asset:{png}\"}}");
    let packed = ok(pack(
        &from,
        &PackRequest {
            file_name: "Board.kboard",
            kit: "kit.board",
            document: document.as_bytes(),
            references: &BTreeSet::from([png.clone()]),
            text: false,
            linked: &[],
            comments: None,
        },
    ));

    let (_receiver, to) = workspace();
    let unpacked = ok(unpack(&to, &packed.bytes)).unwrap_or_else(|| panic!("a package"));
    assert_eq!(
        unpacked,
        Unpacked {
            file_name: "Board.kboard".into(),
            document: document.clone().into_bytes(),
            kit: "kit.board".into(),
            assets: 1,
            added: 1,
            linked: Vec::new(),
            comments: None,
            history: None,
        }
    );
    assert_eq!(
        ok(assets::get(&to, &png)),
        Some(Asset {
            bytes: PNG.to_vec(),
            mime: "image/png".into()
        })
    );
    // Again: the store has it, nothing new.
    assert_eq!(
        ok(unpack(&to, &packed.bytes)).map(|again| again.added),
        Some(0)
    );
}

#[test]
fn a_text_package_unpacks_with_its_links_written_back() {
    let (_sender, from) = workspace();
    let png = ok(assets::put(&from, PNG, "image/png", None));
    let note = format!("![beach](kition-asset:{png}) and assets/other.png\n");
    let packed = ok(pack(
        &from,
        &PackRequest {
            file_name: "Trip.md",
            kit: "kit.note",
            document: note.as_bytes(),
            references: &BTreeSet::from([png.clone()]),
            text: true,
            linked: &[],
            comments: None,
        },
    ));
    let (_receiver, to) = workspace();
    let unpacked = ok(unpack(&to, &packed.bytes)).unwrap_or_else(|| panic!("a package"));
    assert_eq!(unpacked.file_name, "Trip.md");
    assert_eq!(String::from_utf8_lossy(&unpacked.document), note);
    assert_eq!(
        ok(assets::get(&to, &png)).map(|asset| asset.mime),
        Some("image/png".to_owned())
    );
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap_or_else(|err| panic!("{err}"));
        ok(writer.write_all(bytes));
    }
    writer
        .finish()
        .unwrap_or_else(|err| panic!("{err}"))
        .into_inner()
}

#[test]
fn nothing_but_a_kition_package_is_unpacked() {
    let (_dir, root) = workspace();
    // Not a ZIP; a ZIP of another kind (a Word file); a manifest of another format.
    assert_eq!(ok(unpack(&root, b"plain bytes")), None);
    let docx = zip_of(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", b"<w:document/>"),
    ]);
    assert_eq!(ok(unpack(&root, &docx)), None);
    assert!(!is_package(&docx));
    let other = zip_of(&[
        (
            "kition.json",
            br#"{"format":"kition-package/3","document":"document/a.kboard"}"#,
        ),
        ("document/a.kboard", b"{}"),
    ]);
    assert_eq!(ok(unpack(&root, &other)), None);
    assert!(!root.join(assets::OBJECTS_DIR).exists());
}

#[test]
fn a_damaged_or_hostile_package_is_refused() {
    let (_dir, root) = workspace();
    let manifest = |document: &str| {
        json!({ "format": FORMAT, "kit": "kit.board", "document": document }).to_string()
    };
    // An object whose bytes are not its name.
    let forged = zip_of(&[
        ("kition.json", manifest("document/a.kboard").as_bytes()),
        ("document/a.kboard", b"{}"),
        (
            &format!("objects/sha256/{}", sha256_hex(b"real")),
            b"forged",
        ),
    ]);
    assert!(unpack(&root, &forged).is_err());
    assert!(!root.join(assets::OBJECTS_DIR).exists());
    // A document named out of the package's folder, or missing.
    for document in [
        "document/../../etc/passwd",
        "../a.kboard",
        "document/",
        "document/a/b.kboard",
        "a.kboard",
    ] {
        let package = zip_of(&[
            ("kition.json", manifest(document).as_bytes()),
            (document, b"{}"),
        ]);
        assert!(unpack(&root, &package).is_err(), "{document}");
    }
    let missing = zip_of(&[("kition.json", manifest("document/a.kboard").as_bytes())]);
    assert!(unpack(&root, &missing).is_err());
    // An entry name that is not a hash is no object, and never a path into the store.
    let odd = zip_of(&[
        ("kition.json", manifest("document/a.kboard").as_bytes()),
        ("document/a.kboard", b"{}"),
        ("objects/sha256/../../../../evil", b"evil"),
    ]);
    assert_eq!(
        ok(unpack(&root, &odd)).map(|unpacked| unpacked.assets),
        Some(0)
    );
    assert!(!root.join("evil").exists());
}

#[test]
fn a_copy_of_kition_s_own_format_is_a_package_and_of_another_application_s_the_file() {
    let (_dir, root) = workspace();
    let png = ok(assets::put(&root, PNG, "image/png", None));
    let references = BTreeSet::from([png.clone()]);
    let document = format!("PK\x03\x04 a deck that shows kition-asset:{png}").into_bytes();
    let request = |file_name| PackRequest {
        file_name,
        kit: "kit.slide",
        document: &document,
        references: &references,
        text: false,
        linked: &[],
        comments: None,
    };
    // Kition's own format: the package of the asset standard, under the same extension.
    let native = ok(send_copy(&root, &request("Launch.kslide")));
    assert_eq!(native.name, "Launch.kslide");
    assert_eq!(native.assets, vec![png.clone()]);
    assert!(is_package(&native.bytes));
    assert_eq!(entries(&native.bytes)["document/Launch.kslide"].0, document);
    // Another application's format (its pictures are inside it): the file itself, unchanged.
    for name in ["Launch.pptx", "Plan.docx", "Budget.xlsx", "Scan.pdf"] {
        let copy = ok(send_copy(&root, &request(name)));
        assert_eq!(copy.name, name);
        assert_eq!(copy.bytes, document, "{name}");
        assert!(copy.assets.is_empty() && copy.missing.is_empty(), "{name}");
        assert!(!is_package(&copy.bytes), "{name}");
    }
    // A text document is packed as a ZIP whatever its extension says.
    let text = ok(send_copy(
        &root,
        &PackRequest {
            text: true,
            linked: &[],
            ..request("Notes.md")
        },
    ));
    assert_eq!(text.name, "Notes.zip");
    assert!(is_package(&text.bytes));
}

#[test]
fn a_link_names_a_workspace_path_from_the_document_s_folder() {
    let at = |document: &str, link: &str| linked_workspace_path(document, link);
    assert_eq!(
        at("films/Cut.kfilm", "../clips/a.mov").as_deref(),
        Some("clips/a.mov")
    );
    assert_eq!(
        at("films/Cut.kfilm", "media/a.mov").as_deref(),
        Some("films/media/a.mov")
    );
    assert_eq!(at("Cut.kfilm", "a.mov").as_deref(), Some("a.mov"));
    for (document, link) in [
        ("Cut.kfilm", "../a.mov"),
        ("films/Cut.kfilm", "/etc/passwd"),
        ("films/Cut.kfilm", "C:/a.mov"),
        ("films/Cut.kfilm", "a\\b.mov"),
        ("films/Cut.kfilm", "./a.mov"),
        ("films/Cut.kfilm", "a//b.mov"),
        ("films/Cut.kfilm", "../.kition/assets/x"),
        ("films/Cut.kfilm", ""),
    ] {
        assert_eq!(at(document, link), None, "{document} → {link}");
    }
}

#[test]
fn a_copy_carries_the_files_its_document_links_and_unpacks_them_beside_it() {
    let (_dir, root) = workspace();
    ok(fs::create_dir_all(root.join("films")));
    ok(fs::create_dir_all(root.join("clips")));
    let movie = b"\x00\x00\x00\x18ftypmp42 a movie".to_vec();
    ok(fs::write(root.join("clips/a.mov"), &movie));
    let links = vec![
        "../clips/a.mov".to_owned(),
        "../clips/gone.mov".to_owned(),
        "/etc/passwd".to_owned(),
        "../clips/a.mov".to_owned(),
    ];
    let (linked, unlinked) = ok(linked_files(&root, "films/Cut.kfilm", &links));
    assert_eq!(
        linked
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["../clips/a.mov"],
        "each once"
    );
    assert_eq!(unlinked, ["../clips/gone.mov", "/etc/passwd"]);
    let document = b"PK\x03\x04 a film".to_vec();
    let packed = ok(send_copy(
        &root,
        &PackRequest {
            file_name: "Cut.kfilm",
            kit: "kit.film",
            document: &document,
            references: &BTreeSet::new(),
            text: false,
            linked: &linked,
            comments: None,
        },
    ));
    let inside = entries(&packed.bytes);
    assert_eq!(
        inside.get("linked/0/a.mov"),
        Some(&(movie.clone(), true)),
        "stored as it is"
    );
    let manifest: Value = serde_json::from_slice(&inside["kition.json"].0).unwrap_or_default();
    assert_eq!(
        manifest["linked"],
        json!([{ "entry": "linked/0/a.mov", "path": "../clips/a.mov" }])
    );

    // Opened in another workspace: the document, and the movie where its link names it.
    let (_other, elsewhere) = workspace();
    let unpacked = ok(unpack(&elsewhere, &packed.bytes)).unwrap_or_else(|| panic!("a package"));
    assert_eq!(unpacked.document, document);
    assert_eq!(unpacked.linked.len(), 1);
    ok(fs::create_dir_all(elsewhere.join("shared")));
    let written = ok(write_linked(
        &elsewhere,
        "shared/Cut.kfilm",
        &unpacked.linked,
    ));
    assert_eq!(written, ["clips/a.mov"]);
    assert_eq!(ok(fs::read(elsewhere.join("clips/a.mov"))), movie);
    // A file already there is kept; a link that would leave the workspace is not written.
    ok(fs::write(elsewhere.join("clips/a.mov"), b"theirs"));
    assert!(
        ok(write_linked(
            &elsewhere,
            "shared/Cut.kfilm",
            &unpacked.linked
        ))
        .is_empty()
    );
    assert_eq!(ok(fs::read(elsewhere.join("clips/a.mov"))), b"theirs");
    assert!(
        ok(write_linked(&elsewhere, "Cut.kfilm", &unpacked.linked)).is_empty(),
        "../clips from the root leaves the workspace"
    );

    // A hostile manifest's path is never written outside the workspace.
    let hostile = zip_of(&[
        ("kition.json", br#"{"format":"kition-package/1","kit":"kit.film","document":"document/Cut.kfilm","linked":[{"entry":"linked/0/x","path":"../../../../etc/x"},{"entry":"document/Cut.kfilm","path":"y"}]}"#),
        ("document/Cut.kfilm", b"film"),
        ("linked/0/x", b"x"),
    ]);
    let opened = ok(unpack(&elsewhere, &hostile)).unwrap_or_else(|| panic!("a package"));
    assert_eq!(
        opened.linked.len(),
        1,
        "an entry outside linked/ is no linked file"
    );
    assert!(ok(write_linked(&elsewhere, "shared/Cut.kfilm", &opened.linked)).is_empty());
}

/// A comments part of `role` for a file whose content hashes to `sha256` of `b"file"`.
fn comments_part_json(role: &str) -> String {
    json!({ "format": "kition-comments/1", "role": role, "file": { "sha256": sha256_hex(b"file") }, "threads": [
        { "id": "thread:t1", "anchor": { "ids": ["block:b1"], "quote": "Plan" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
    ] })
    .to_string()
}

/// Stores `comments` with a KDM state for the workspace file `path`.
fn store_comments(root: &Path, path: &str, comments: Option<&str>) {
    ok(docstore::write_index(
        root,
        Access::Writer,
        &BTreeMap::from([(path.to_owned(), "doc-1".to_owned())]),
        None,
    ));
    ok(store(root).write_entry(
        Access::Writer,
        "doc-1",
        Save {
            write: Write {
                meta: &json!({ "fileId": "doc-1" }),
                snapshot: b"state",
                version: "v1",
                blobs: None,
                comments: comments.map(str::as_bytes),
            },
            checkpoint: None,
            expected: None,
            file: None,
        },
    ));
}

/// `kition-package/2` (document-data standard section 7): a `home` comments part goes along, a
/// `mirror` part does not (the file carries those comments), and the KDM state never does
/// (document-data-1218 phase 8).
#[test]
fn a_copy_carries_the_comments_only_when_they_live_in_kition() {
    let home = comments_part_json("home");
    let (_home_dir, root) = workspace();
    store_comments(&root, "Plan.md", Some(&home));
    let carried_home = ok(carried(&root, "Plan.md", b"# Plan\n"));
    assert_eq!(carried_home.comments.as_deref(), Some(home.as_bytes()));
    let (_mirror_dir, mirror_root) = workspace();
    store_comments(
        &mirror_root,
        "Plan.kdoc",
        Some(&comments_part_json("mirror")),
    );
    assert_eq!(
        ok(carried(&mirror_root, "Plan.kdoc", b"PK\x03\x04")).comments,
        None
    );
    let (_none_dir, none_root) = workspace();
    store_comments(&none_root, "Plan.md", None);
    assert_eq!(
        ok(carried(&none_root, "Plan.md", b"# Plan\n")).comments,
        None
    );

    // In a package: `comments.json` at the top, beside `kition.json`; no KDM state.
    let no_assets = BTreeSet::new();
    let request = |file_name, text| PackRequest {
        file_name,
        kit: "kit.note",
        document: b"# Plan\n",
        references: &no_assets,
        text,
        linked: &[],
        comments: carried_home.comments.as_deref(),
    };
    for (name, text, document) in [
        ("Plan.md", true, "Plan.md"),
        ("Plan.kslide", false, "document/Plan.kslide"),
    ] {
        let packed = ok(send_copy(&root, &request(name, text)));
        let inside = entries(&packed.bytes);
        // `entries` answers them by name.
        let mut expected = ["comments.json", document, "kition.json"];
        expected.sort_unstable();
        assert_eq!(
            inside.keys().map(String::as_str).collect::<Vec<_>>(),
            expected,
            "{name}"
        );
        assert_eq!(inside["comments.json"].0, home.as_bytes(), "{name}");
        assert_eq!(json_of(&inside["kition.json"].0)["format"], json!(FORMAT));
    }
    // Another application's format whose comments live in Kition is packed too, as `<file>.zip`.
    let drawing = ok(send_copy(&root, &request("Site.dxf", false)));
    assert_eq!(drawing.name, "Site.dxf.zip");
    assert!(is_package(&drawing.bytes));
    assert!(entries(&drawing.bytes).contains_key("comments.json"));
}

/// A copy whose stored state is damaged (a state not the one named, a manifest that does not
/// read) still carries its comments, read without the state (document-data standard D5); when the
/// comments do not read either, it fails, saying why, instead of going without them
/// (document-data-1218 review #25, review 2 #7).
#[test]
fn a_copy_of_a_document_with_damaged_data_carries_its_comments_or_fails() {
    let (_dir, root) = workspace();
    let home = comments_part_json("home");
    store_comments(&root, "Plan.md", Some(&home));
    let folder = root.join(".kition/data/doc-1");
    ok(fs::write(folder.join("state.bin"), b"not the state"));
    let sent = ok(carried(&root, "Plan.md", b"# Plan\n"));
    assert_eq!(sent.comments.as_deref(), Some(home.as_bytes()));
    ok(fs::write(folder.join("meta.json"), b"{ not json"));
    let sent = ok(carried(&root, "Plan.md", b"# Plan\n"));
    assert_eq!(
        sent.comments.as_deref(),
        Some(home.as_bytes()),
        "a manifest that does not read"
    );
    ok(fs::write(folder.join("comments.json"), b"{ not json"));
    let error = carried(&root, "Plan.md", b"# Plan\n")
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        error.contains("cannot go with the copy") && error.contains(STORE_DAMAGED),
        "{error}"
    );
}

/// Comments with no manifest beside them, which an open reads, go with a copy too; ones that do not
/// read fail it.
#[test]
fn a_copy_carries_comments_that_have_no_manifest() {
    let (_dir, root) = workspace();
    let home = comments_part_json("home");
    store_comments(&root, "Plan.md", Some(&home));
    let folder = root.join(".kition/data/doc-1");
    ok(fs::remove_file(folder.join("meta.json")));
    ok(fs::remove_file(folder.join("state.bin")));
    let sent = ok(carried(&root, "Plan.md", b"# Plan\n"));
    assert_eq!(sent.comments.as_deref(), Some(home.as_bytes()));
    ok(fs::write(folder.join("comments.json"), b"{ not json"));
    assert!(carried(&root, "Plan.md", b"# Plan\n").is_err());
}

/// Unpacking answers the comments part a `kition-package/2` carries, checked; one that does not
/// read refuses the package; a `kition-package/1` (still read, never written) carries none.
#[test]
fn unpacking_answers_the_comments_part() {
    let (_dir, root) = workspace();
    let home = comments_part_json("home");
    let package = |format: &str, comments: &[u8]| {
        zip_of(&[
            (
                "kition.json",
                json!({ "format": format, "kit": "kit.note", "document": "document/Plan.md" })
                    .to_string()
                    .as_bytes(),
            ),
            ("document/Plan.md", b"# Plan\n"),
            ("comments.json", comments),
        ])
    };
    let unpacked =
        ok(unpack(&root, &package(FORMAT, home.as_bytes()))).unwrap_or_else(|| panic!("a package"));
    assert_eq!(unpacked.comments.as_deref(), Some(home.as_bytes()));
    assert!(
        unpack(
            &root,
            &package(FORMAT, br#"{"format":"kition-comments/1"}"#)
        )
        .is_err()
    );
    let older = ok(unpack(&root, &package("kition-package/1", home.as_bytes())))
        .unwrap_or_else(|| panic!("a kition-package/1 is still unpacked"));
    assert_eq!(older.document, b"# Plan\n");
    assert_eq!(older.comments, None);
}

/// The received comments part becomes the new document's: an entry under a new file id holding
/// the part and no KDM state, bound to the document's path in place of any earlier binding.
#[test]
fn received_comments_get_a_data_entry_of_their_own() {
    let (_dir, root) = workspace();
    let home = comments_part_json("home");
    store_comments(&root, "Plan.md", None);
    assert!(
        receive_data(
            &root,
            Access::ReadOnly,
            "Plan.md",
            "kit.note",
            Some(home.as_bytes()),
            None,
        )
        .is_err()
    );
    assert_eq!(
        ok(store(&root).read_index())
            .entries
            .get("Plan.md")
            .map(String::as_str),
        Some("doc-1"),
        "a store this Kition does not write is left as it is"
    );
    let file_id = ok(receive_data(
        &root,
        Access::Writer,
        "Plan.md",
        "kit.note",
        Some(home.as_bytes()),
        None,
    ));
    assert_ne!(file_id, "doc-1");
    assert_eq!(
        ok(store(&root).read_index()).entries.get("Plan.md"),
        Some(&file_id)
    );
    let entry = ok(store(&root).read_entry(&file_id)).unwrap_or_else(|| panic!("an entry"));
    assert_eq!(entry.comments, Some(home.into_bytes()));
    assert_eq!(
        entry.meta,
        json!({ "fileId": file_id, "kit": "kit.note", "path": "Plan.md", "fileStamp": "" })
    );
    assert!(entry.snapshot.is_empty());
    assert_eq!(entry.blobs, Some(Vec::new()));
}

/// A package's `history/` (document-data standard section 7, read only): unpacking answers it with
/// the snapshots its checkpoints name, and receiving gives the new document those checkpoints,
/// less one whose snapshot is missing or does not hash to its name and one naming KDM blobs (no
/// package carries them); a `kition-package/1` carries none.
#[test]
fn a_received_version_history_becomes_the_new_document_s() {
    let (_dir, root) = workspace();
    let (kept, damaged, missing) = (b"kept state".as_slice(), b"damaged".as_slice(), b"missing");
    let checkpoint = |id: &str, state: &[u8], extra: Value| {
        let mut value = json!({
            "id": id, "time": 1, "origin": "save", "label": "Sent", "version": format!("v-{id}"),
            "state": sha256_hex(state), "size": state.len(),
        });
        if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            value.extend(extra.clone());
        }
        value
    };
    let history = json!({ "format": 2, "checkpoints": [
        checkpoint("c1", kept, json!({})),
        checkpoint("c2", damaged, json!({})),
        checkpoint("c3", missing, json!({})),
        checkpoint("c4", kept, json!({ "blobs": { "sha256": sha256_hex(b"b"), "size": 1 } })),
    ] })
    .to_string();
    let package = |format: &str| {
        zip_of(&[
            (
                "kition.json",
                json!({ "format": format, "kit": "kit.note", "document": "document/Plan.md" })
                    .to_string()
                    .as_bytes(),
            ),
            ("document/Plan.md", b"# Plan\n"),
            (HISTORY, history.as_bytes()),
            (&format!("{HISTORY_STATES}{}", sha256_hex(kept)), kept),
            (
                &format!("{HISTORY_STATES}{}", sha256_hex(damaged)),
                b"not it",
            ),
        ])
    };
    let older =
        ok(unpack(&root, &package("kition-package/1"))).unwrap_or_else(|| panic!("a package"));
    assert_eq!(older.history, None);
    let unpacked = ok(unpack(&root, &package(FORMAT))).unwrap_or_else(|| panic!("a package"));
    let received = unpacked
        .history
        .clone()
        .unwrap_or_else(|| panic!("a history"));
    assert_eq!(received.history, history.as_bytes());
    assert_eq!(
        received.states,
        BTreeMap::from([(sha256_hex(kept), kept.to_vec())])
    );
    let file_id = ok(receive_data(
        &root,
        Access::Writer,
        "Plan.md",
        "kit.note",
        None,
        unpacked.history.as_ref(),
    ));
    let checkpoints = ok(docstore::read_history(&root, &file_id));
    assert_eq!(
        checkpoints
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["c1"]
    );
    assert_eq!(
        store(&root)
            .read_checkpoint(&file_id, &checkpoints[0].id)
            .ok()
            .map(|state| state.snapshot),
        Some(kept.to_vec())
    );
    let entry = ok(store(&root).read_entry(&file_id)).unwrap_or_else(|| panic!("an entry"));
    assert_eq!(entry.comments, None);
    // A history that does not read is left out; the document is received all the same.
    let broken = ReceivedHistory {
        history: b"garbage".to_vec(),
        states: BTreeMap::new(),
    };
    let other = ok(receive_data(
        &root,
        Access::Writer,
        "Other.md",
        "kit.note",
        None,
        Some(&broken),
    ));
    assert!(ok(docstore::read_history(&root, &other)).is_empty());
}

/// Opening a package that someone sent writes only what a document shows: never a hidden file, nor a
/// text file another program reads as its settings or instructions; and a copy sends none either.
#[test]
fn a_package_carries_no_hidden_and_no_text_file() {
    for link in [
        ".git/config",
        "../.vscode/tasks.mov",
        "../.KITION/data/x.mov",
        "AGENTS.md",
        "../package.json",
        "page.html",
        "run.sh",
        "Library/LaunchAgents/a.plist",
        ".mov",
        "noextension",
    ] {
        assert_eq!(
            linked_workspace_path("films/Cut.kfilm", link),
            None,
            "{link}"
        );
    }
    for link in [
        "a.MOV",
        "../clips/a.mkv",
        "voice.aiff",
        "words.srt",
        "Logo.kdesign",
        "a.pdf",
    ] {
        assert!(
            linked_workspace_path("films/Cut.kfilm", link).is_some(),
            "{link}"
        );
    }
    let (_dir, root) = workspace();
    let hostile = [LinkedFile {
        path: "../.git/config".to_owned(),
        bytes: b"[core]".to_vec(),
    }];
    assert!(ok(write_linked(&root, "films/Cut.kfilm", &hostile)).is_empty());
    assert!(ok(write_aside(&root, "films/Cut.kfilm", &hostile)).is_empty());
    assert!(
        ok(fs::read_dir(&root)).next().is_none(),
        "nothing is written"
    );
}

/// The package may be the only copy of a linked file: one whose place another file has, or is above
/// the workspace, is kept in a folder beside the document, once however often it is tried.
#[test]
fn a_linked_file_without_its_place_is_kept_beside_the_document() {
    let (_dir, root) = workspace();
    let linked = [
        LinkedFile {
            path: "../clips/a.mov".to_owned(),
            bytes: b"a movie".to_vec(),
        },
        LinkedFile {
            path: "../sound/a.mov".to_owned(),
            bytes: b"another".to_vec(),
        },
        LinkedFile {
            path: "b.mov".to_owned(),
            bytes: b"beside".to_vec(),
        },
    ];
    // At the root, `../` is above the workspace.
    for _ in 0..2 {
        ok(write_linked(&root, "Cut.kfilm", &linked));
        assert_eq!(
            ok(write_aside(&root, "Cut.kfilm", &linked)),
            ["Cut files/a.mov", "Cut files/a 2.mov"]
        );
    }
    assert_eq!(ok(fs::read(root.join("Cut files/a.mov"))), b"a movie");
    assert_eq!(ok(fs::read(root.join("Cut files/a 2.mov"))), b"another");
    assert_eq!(ok(fs::read(root.join("b.mov"))), b"beside");
    // In a folder both have their places, one of them taken.
    ok(fs::create_dir_all(root.join("clips")));
    ok(fs::create_dir_all(root.join("films")));
    ok(fs::write(root.join("clips/a.mov"), b"theirs!"));
    ok(write_linked(&root, "films/Cut.kfilm", &linked));
    assert_eq!(
        ok(write_aside(&root, "films/Cut.kfilm", &linked)),
        ["films/Cut files/a.mov"]
    );
    assert_eq!(ok(fs::read(root.join("clips/a.mov"))), b"theirs!");
    assert_eq!(ok(fs::read(root.join("films/Cut files/a.mov"))), b"a movie");
}

/// An older Kition packed files no package may carry now. The document replaces the package, so the
/// package is kept: it is the only copy of them.
#[test]
fn a_package_that_holds_a_file_not_written_is_kept_beside_the_document() {
    let (_dir, root) = workspace();
    let file = |path: &str| LinkedFile {
        path: path.to_owned(),
        bytes: b"a,b".to_vec(),
    };
    assert!(!holds_more(&[file("a.mov")]));
    assert!(holds_more(&[file("a.mov"), file("data.csv")]));
    for _ in 0..2 {
        assert_eq!(
            ok(keep_package(&root, "films/Cut.kfilm", b"packed")),
            "films/Cut files/Cut.kfilm.zip"
        );
    }
    assert_eq!(
        ok(keep_package(&root, "films/Cut.kfilm", b"another")),
        "films/Cut files/Cut.kfilm 2.zip"
    );
    assert_eq!(
        ok(fs::read(root.join("films/Cut files/Cut.kfilm.zip"))),
        b"packed"
    );
}

/// regressions/issue-package-linked-files: a file another program makes while a linked one is written
/// to its place stays, and the linked one goes beside the document.
#[test]
fn a_file_made_while_a_linked_one_is_written_stays() {
    let linked = [LinkedFile {
        path: "a.mov".to_owned(),
        bytes: vec![7; 32 << 20],
    }];
    // Until the other program was in time, on a busy computer not at the first try.
    let raced = (0..50).any(|_| {
        let (_dir, root) = workspace();
        let place = root.join("a.mov");
        let made = std::thread::scope(|scope| {
            let theirs = scope.spawn(|| {
                // The linked file is on its way once its temporary file is there.
                let on_its_way = || {
                    fs::read_dir(&root)
                        .into_iter()
                        .flatten()
                        .filter_map(Result::ok)
                        .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                };
                while !place.exists() && !on_its_way() {
                    std::thread::yield_now();
                }
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&place)
                    .and_then(|mut file| file.write_all(b"theirs"))
                    .is_ok()
            });
            ok(write_linked(&root, "Cut.kfilm", &linked));
            theirs.join().unwrap_or(false)
        });
        if made {
            assert_eq!(ok(fs::read(&place)), b"theirs");
            let aside = ok(write_aside(&root, "Cut.kfilm", &linked));
            assert_eq!(aside, ["Cut files/a.mov"]);
        }
        made
    });
    assert!(raced, "the other program was never in time");
}

/// A copy is made in memory: linked files that weigh more together than it takes are left out, and named.
#[test]
fn linked_files_too_large_together_are_left_out() {
    let (_dir, root) = workspace();
    let links = ["a.mov", "b.mov", "c.mov"].map(str::to_owned);
    for (link, size) in links.iter().zip([60, 50, 40]) {
        ok(fs::write(root.join(link), vec![1; size]));
    }
    let (found, missing) = ok(linked_files_within(&root, "Cut.kfilm", &links, 100));
    let found: Vec<_> = found.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(found, ["a.mov", "c.mov"]);
    assert_eq!(missing, ["b.mov"]);
}

/// A copy of a document with as many links as one may have opens again.
#[test]
fn a_copy_with_many_links_opens_again() {
    let (_dir, root) = workspace();
    let linked: Vec<LinkedFile> = (0..MAX_LINKED)
        .map(|n| LinkedFile {
            path: format!("../clips/{}-{n}.mov", "a-long-name-for-a-clip".repeat(4)),
            bytes: vec![b'x'],
        })
        .collect();
    let packed = ok(pack(
        &root,
        &PackRequest {
            file_name: "Cut.kfilm",
            kit: "kit.film",
            document: b"film",
            references: &BTreeSet::new(),
            text: false,
            linked: &linked,
            comments: None,
        },
    ));
    let opened = ok(unpack(&root, &packed.bytes)).unwrap_or_else(|| panic!("a package"));
    assert_eq!(opened.linked.len(), MAX_LINKED);
}

/// A few megabytes made to unpack to gigabytes are refused before anything is unpacked.
#[test]
fn a_package_that_unpacks_to_far_more_than_its_size_is_refused() {
    let (_dir, root) = workspace();
    let zeros = vec![0_u8; 64 << 20];
    let names: Vec<String> = (0..5).map(|n| format!("linked/{n}/a.mov")).collect();
    let mut entries: Vec<(&str, &[u8])> = vec![
        (
            "kition.json",
            br#"{"format":"kition-package/2","kit":"kit.film","document":"document/Cut.kfilm"}"#,
        ),
        ("document/Cut.kfilm", b"film"),
    ];
    entries.extend(names.iter().map(|name| (name.as_str(), zeros.as_slice())));
    let bomb = zip_of(&entries);
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    let refused = unpack(&root, &bomb).err().map(|error| error.to_string());
    assert_eq!(
        refused.as_deref(),
        Some("the package unpacks to far more than its size")
    );
}
