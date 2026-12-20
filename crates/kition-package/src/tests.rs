// Copied from kition-sdk crates/kition-package/src/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::io::Cursor;

use kition_kdm::asset::sha256_hex;
use serde_json::json;
use zip::write::SimpleFileOptions;

use super::instance::{carried_comments, compose, iso};
use super::*;

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, SimpleFileOptions::default()).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn comments(role: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({ "format": "kition-comments/1", "role": role, "file": { "sha256": sha256_hex(b"old") }, "threads": [] })).unwrap()
}

fn picture() -> (String, Object) {
    let bytes = b"\x89PNG picture".to_vec();
    (sha256_hex(&bytes), Object { bytes, mime: "image/png".into() })
}

#[test]
fn a_package_round_trips_with_its_objects_and_comments_part() {
    let (hash, object) = picture();
    let document = format!("see kition-asset:{hash}").into_bytes();
    let part = comments("home");
    let bytes =
        pack(&PackRequest { kit: "kit.note", file_name: "a.md", document: &document, comments: Some(&part), objects: vec![(&hash, &object)] })
            .unwrap();
    let read = unpack(&bytes).unwrap().expect("a package");
    assert_eq!((read.format.as_str(), read.kit.as_str(), read.file_name.as_str()), (FORMAT, "kit.note", "a.md"));
    assert_eq!(read.document, document);
    assert_eq!(read.comments.as_deref(), Some(part.as_slice()));
    assert_eq!(read.objects.get(&hash), Some(&object));
}

#[test]
fn only_a_zip_with_a_package_manifest_is_a_package() {
    assert_eq!(unpack(b"plain text").unwrap(), None);
    assert_eq!(unpack(&zip_of(&[("content.json", b"{}")])).unwrap(), None, "a kit's own container is a document");
    let unknown = zip_of(&[(MANIFEST, br#"{ "format": "kition-package/9", "document": "document/a.md" }"#), ("document/a.md", b"x")]);
    assert!(unpack(&unknown).unwrap_err().contains("kition-package/9"), "an unknown package format is refused (TA6)");
    let damaged = zip_of(&[(MANIFEST, b"not json")]);
    assert!(unpack(&damaged).is_err());
    let no_document = zip_of(&[(MANIFEST, br#"{ "format": "kition-package/2", "document": "document/a.md" }"#)]);
    assert!(unpack(&no_document).unwrap_err().contains("document is missing"));
    let climbing = zip_of(&[(MANIFEST, br#"{ "format": "kition-package/2", "document": "document/../a.md" }"#), ("document/../a.md", b"x")]);
    assert!(unpack(&climbing).unwrap_err().contains("names no document"));
    let bad_comments =
        zip_of(&[(MANIFEST, br#"{ "format": "kition-package/2", "document": "document/a.md" }"#), ("document/a.md", b"x"), (COMMENTS, b"{}")]);
    assert!(unpack(&bad_comments).unwrap_err().contains(COMMENTS));
}

#[test]
fn a_comments_part_left_unread_refuses_nothing() {
    let bad_comments =
        zip_of(&[(MANIFEST, br#"{ "format": "kition-package/2", "document": "document/a.md" }"#), ("document/a.md", b"x"), (COMMENTS, b"{}")]);
    assert!(unpack_with(&bad_comments, true).unwrap_err().contains(COMMENTS), "read, a damaged part refuses the package");
    let read = unpack_with(&bad_comments, false).unwrap().expect("unread, the package still reads");
    assert_eq!((read.document.as_slice(), read.comments), (b"x".as_slice(), None));
    let part = comments("home");
    let good = pack(&PackRequest { kit: "kit.note", file_name: "a.md", document: b"x", comments: Some(&part), objects: Vec::new() }).unwrap();
    assert_eq!(unpack_with(&good, false).unwrap().unwrap().comments, None, "a part left unread is not handed on");
    assert_eq!(unpack_with(&good, true).unwrap().unwrap().comments.as_deref(), Some(part.as_slice()));
}

#[test]
fn a_version_1_package_reads_and_carries_no_comments_part() {
    let part = comments("home");
    let old = zip_of(&[
        (MANIFEST, br#"{ "format": "kition-package/1", "kit": "kit.note", "document": "document/a.md" }"#),
        ("document/a.md", b"x"),
        (COMMENTS, &part),
    ]);
    let read = unpack(&old).unwrap().unwrap();
    assert_eq!((read.format.as_str(), read.comments), (FORMAT_1, None));
}

#[test]
fn an_object_that_does_not_hash_to_its_name_is_left_out() {
    let (hash, _) = picture();
    let forged = zip_of(&[
        (MANIFEST, br#"{ "format": "kition-package/2", "document": "document/a.md" }"#),
        ("document/a.md", format!("kition-asset:{hash}").as_bytes()),
        (&format!("objects/sha256/{hash}"), b"other bytes"),
    ]);
    let read = unpack(&forged).unwrap().unwrap();
    assert!(read.objects.is_empty(), "TA2: forged bytes are not kept");
}

#[test]
fn a_text_package_turns_its_links_back_into_references() {
    let (hash, object) = picture();
    let link = format!("![a](assets/{hash}.png)");
    let text = zip_of(&[
        (MANIFEST, br#"{ "format": "kition-package/2", "kit": "kit.note", "document": "a.md", "assets": "assets/" }"#),
        ("a.md", link.as_bytes()),
        (&format!("assets/{hash}.png"), &object.bytes),
    ]);
    let read = unpack(&text).unwrap().unwrap();
    assert_eq!(read.document, format!("![a](kition-asset:{hash})").into_bytes());
    assert_eq!(read.objects.get(&hash), Some(&object));
}

#[test]
fn a_text_package_turns_every_link_back_even_one_whose_entry_is_missing() {
    let (hash, object) = picture();
    let absent = "e".repeat(64);
    let body = format!(
        "![a](assets/{hash}.png) ![gone](assets/{absent}.jpg) <img src=\"assets/{absent}.webp\"> x/assets/{absent}.png myassets/{absent}.png assets/{absent}. assets/{}.png",
        "E".repeat(64)
    );
    let text = zip_of(&[
        (MANIFEST, br#"{ "format": "kition-package/2", "kit": "kit.note", "document": "a.md", "assets": "assets/" }"#),
        ("a.md", body.as_bytes()),
        (&format!("assets/{hash}.png"), &object.bytes),
    ]);
    let read = unpack(&text).unwrap().unwrap();
    let expected = format!(
        "![a](kition-asset:{hash}) ![gone](kition-asset:{absent}) <img src=\"kition-asset:{absent}\"> x/assets/{absent}.png myassets/{absent}.png assets/{absent}. assets/{}.png",
        "E".repeat(64)
    );
    assert_eq!(
        String::from_utf8(read.document.clone()).unwrap(),
        expected,
        "a link inside another path, without an extension or with upper-case digits is no link"
    );
    assert_eq!(read.objects.keys().collect::<Vec<_>>(), vec![&hash]);
    // The link with no entry is a reference no source holds: reported missing (TA4), never fatal.
    let composed = compose("kit.note", "new.md", read.document, None, &[&read.objects]).unwrap();
    assert_eq!(composed.missing, vec![kition_kdm::asset::AssetRef::new(&absent, DEFAULT_MIME)]);
    assert_eq!(composed.copied.len(), 1);
    // A document package's text is not a text package: its links stay as they are.
    assert_eq!(relink_text_assets(b"assets/x.png"), b"assets/x.png");
}

#[test]
fn only_the_objects_of_a_package_are_read_when_asked_for() {
    let (hash, object) = picture();
    let damaged = zip_of(&[
        (MANIFEST, br#"{ "format": "kition-package/2", "kit": "kit.note", "document": "document/a.md" }"#),
        ("comments.json", b"not a comments part"),
        (&format!("objects/sha256/{hash}"), &object.bytes),
        (&format!("objects/sha256/{hash}.json"), br#"{ "mime": "image/png", "size": 12 }"#),
    ]);
    assert!(unpack(&damaged).is_err(), "unpack reads the comments part and refuses it");
    let objects = unpack_objects(&damaged).unwrap().expect("a package");
    assert_eq!(objects.get(&hash), Some(&object), "neither the comments part nor the missing document refuses the objects");
    assert_eq!(unpack_objects(b"plain text").unwrap(), None);
    assert!(unpack_objects(&zip_of(&[(MANIFEST, br#"{ "format": "kition-package/9" }"#)])).is_err());
}

#[test]
fn scanning_finds_references_in_bytes_and_in_deflated_entries() {
    let (hash, _) = picture();
    let other = "b".repeat(64);
    let mut found = BTreeSet::new();
    let container = zip_of(&[("content.json", format!("{{\"asset\":\"kition-asset:{other}\"}}").as_bytes())]);
    scan_document(&container, &mut found);
    scan_document(format!("kition-asset:{hash} kition-asset:{}0", "c".repeat(64)).as_bytes(), &mut found);
    assert_eq!(found, BTreeSet::from([hash, other]), "a run longer than 64 digits is no reference");
}

#[test]
fn an_instance_with_attachments_leaves_as_a_package_and_reports_what_is_missing() {
    let (hash, object) = picture();
    let absent = "d".repeat(64);
    let document = format!("kition-asset:{hash} kition-asset:{absent}").into_bytes();
    let template = Objects::from([(hash.clone(), object.clone())]);
    let composed = compose("kit.note", "new.md", document.clone(), None, &[&template]).unwrap();
    assert!(composed.packed);
    assert_eq!(composed.copied, vec![kition_kdm::asset::AssetRef::new(&hash, "image/png").with_size(object.bytes.len() as u64)]);
    assert_eq!(composed.missing, vec![kition_kdm::asset::AssetRef::new(&absent, DEFAULT_MIME)]);
    let read = unpack(&composed.bytes).unwrap().unwrap();
    assert_eq!((read.file_name.as_str(), read.document), ("new.md", document));
    assert_eq!(read.objects.keys().collect::<Vec<_>>(), vec![&hash], "only the objects the document uses");

    let plain = compose("kit.note", "new.md", b"no pictures".to_vec(), None, &[&template]).unwrap();
    assert_eq!((plain.packed, plain.bytes.as_slice(), plain.copied.len()), (false, b"no pictures".as_slice(), 0));
    let all_missing = compose("kit.note", "new.md", format!("kition-asset:{absent}").into_bytes(), None, &[]).unwrap();
    assert!(!all_missing.packed && all_missing.missing.len() == 1, "nothing to carry: the plain file");
}

#[test]
fn only_a_home_comments_part_kept_goes_with_the_instance_bound_to_its_bytes() {
    let home = comments("home");
    let mirror = comments("mirror");
    assert_eq!(carried_comments(Some(&home), false), None, "drop is the default");
    assert_eq!(carried_comments(Some(&mirror), true), None, "the file holds the comments and wins");
    assert_eq!(carried_comments(None, true), None);
    let kept = carried_comments(Some(&home), true).unwrap();
    let composed = compose("kit.note", "new.md", b"text".to_vec(), Some(kept), &[]).unwrap();
    assert!(composed.packed, "a comments part needs a package");
    let read = unpack(&composed.bytes).unwrap().unwrap();
    let part = kition_kdm::comments_part::parse(read.comments.as_deref().unwrap()).unwrap();
    assert_eq!(part.file.sha256, sha256_hex(b"text"));
}

#[test]
fn the_time_of_an_instance_is_iso_utc() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_797_672_600), "2026-12-19T09:30:00Z");
}

#[test]
fn a_zip_document_holds_the_attachments_whose_entries_hash_to_their_names() {
    let (hash, object) = picture();
    let wrong = sha256_hex(b"other bytes");
    let content = format!("{{\"tile\":\"kition-asset:{hash}\",\"other\":\"kition-asset:{wrong}\"}}");
    let document = zip_of(&[
        ("content.json", content.as_bytes()),
        (&format!("assets/{hash}"), &object.bytes),
        // Bytes that do not hash to their name are not held (TA2).
        (&format!("assets/{wrong}"), b"not the other bytes"),
        ("assets/readme", b"no hash"),
    ]);
    let mut referred = BTreeSet::new();
    scan_document(&document, &mut referred);
    assert_eq!(referred, BTreeSet::from([hash.clone(), wrong]));
    assert_eq!(held_objects(&document), BTreeSet::from([hash.clone()]));
    assert!(held_objects(format!("kition-asset:{hash}").as_bytes()).is_empty(), "a document that is no ZIP holds none");
}

#[test]
fn only_a_top_level_assets_entry_holds_an_attachment() {
    let (hash, object) = picture();
    // The same bytes under the hash in another folder, or deeper, are no attachment the file holds (D15).
    for name in [format!("media/{hash}"), format!("x/assets/{hash}"), hash.clone(), format!("assets/{hash}/")] {
        let document = zip_of(&[("content.json", format!("kition-asset:{hash}").as_bytes()), (&name, &object.bytes)]);
        assert!(held_objects(&document).is_empty(), "{name} holds nothing");
    }
    let document = zip_of(&[(&format!("assets/{hash}"), &object.bytes)]);
    assert_eq!(held_objects(&document), BTreeSet::from([hash]));
}

#[test]
fn an_attachment_the_document_carries_inside_is_neither_copied_nor_missing() {
    let (hash, object) = picture();
    let wrong = sha256_hex(b"other bytes");
    let absent = "f".repeat(64);
    let content = format!("kition-asset:{hash} kition-asset:{wrong} kition-asset:{absent}");
    let document = zip_of(&[
        ("content.json", content.as_bytes()),
        (&format!("assets/{hash}"), &object.bytes),
        (&format!("assets/{wrong}"), b"not the other bytes"),
    ]);
    // Even a source that holds it does not make it copied: it travels with the file's bytes (D15).
    let template: Objects = [(hash.clone(), object)].into_iter().collect();
    let composed = compose("kit.photo", "new.kphoto", document.clone(), None, &[&template]).unwrap();
    assert!(composed.copied.is_empty(), "{:?}", composed.copied);
    let missing: BTreeSet<String> = composed.missing.iter().map(|asset| asset.asset.clone()).collect();
    assert_eq!(missing, BTreeSet::from([format!("kition-asset:{wrong}"), format!("kition-asset:{absent}")]));
    assert!(!composed.packed && composed.bytes == document, "nothing carried: the document itself");
}
