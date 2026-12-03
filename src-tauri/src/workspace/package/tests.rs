use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::workspace::docstore::{Access, Save, Write};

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
fn references_come_from_the_file_and_from_its_replica() {
    let (_dir, root) = workspace();
    let locks = GuardedWrites::default();
    let in_file = sha256_hex(b"in file");
    let in_replica = sha256_hex(b"in replica");
    ok(docstore::write_index(
        &root,
        &locks,
        Access::Writer,
        &BTreeMap::from([("Report.ktable".to_owned(), "doc-1".to_owned())]),
        None,
    ));
    let snapshot = format!("{{\"kdm\":1,\"cells\":[{{\"url\":\"kition-asset:{in_replica}\"}}]}}");
    ok(docstore::write_entry(
        &root,
        &locks,
        Access::Writer,
        "doc-1",
        Save {
            write: Write {
                meta: &json!({ "docId": "doc-1" }),
                snapshot: snapshot.as_bytes(),
                version: "v1",
                blobs: None,
            },
            checkpoint: None,
        },
    ));
    let document = format!("SQLite format 3\0 kition-asset:{in_file}");
    let found = ok(referenced_assets(
        &root,
        &locks,
        "Report.ktable",
        document.as_bytes(),
    ));
    assert_eq!(found, BTreeSet::from([in_file.clone(), in_replica]));
    // Another file's replica is not this one's.
    assert_eq!(
        ok(referenced_assets(
            &root,
            &locks,
            "Other.ktable",
            document.as_bytes()
        )),
        BTreeSet::from([in_file])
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
        json!({ "format": "kition-package/1", "kit": "kit.table", "document": "document/Report.ktable" })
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
        json!({ "format": "kition-package/1", "kit": "kit.note", "document": "Trip.md", "assets": "assets/" })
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
            added: 1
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
            br#"{"format":"kition-package/2","document":"document/a.kboard"}"#,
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
            ..request("Notes.md")
        },
    ));
    assert_eq!(text.name, "Notes.zip");
    assert!(is_package(&text.bytes));
}
