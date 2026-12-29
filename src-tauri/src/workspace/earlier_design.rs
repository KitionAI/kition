//! A `.kdesign` file of the earlier Design, the editor that is Kition Mockup now. The Design of
//! today writes `.kdesign` too, says the same in `mimetype` and `meta.json`, and would show such a
//! file as an empty page: only the content tells them apart. It becomes the `.kmockup` file it is,
//! with the content as it was but for the name of its root. `kits/earlier-files.json` names the two editors and their files.

use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::safety::create_atomically;

/// The object that holds a document.
#[derive(Deserialize)]
struct Root {
    id: String,
    #[serde(rename = "type")]
    kind: String,
}

/// What a file says of itself: its extension, its editor, its format and its root.
#[derive(Deserialize)]
struct Named {
    extension: String,
    kit: String,
    format: String,
    mimetype: String,
    root: Root,
}

#[derive(Deserialize)]
struct EarlierFiles {
    written: Named,
    is: Named,
    /// The type of an object only the earlier editor's files hold.
    with: String,
    /// The type of an object only today's hold.
    without: String,
}

#[allow(clippy::expect_used)] // the file is in the program, and the tests read it
static EARLIER: LazyLock<EarlierFiles> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../kits/earlier-files.json"))
        .expect("kits/earlier-files.json")
});

/// Makes `path`, when it is a file of the earlier Design, a `.kmockup` file beside it, and moves the
/// `.kdesign` file to the system Trash. Answers the new file; `None` for any other file, which stays
/// as it is.
pub fn to_mockup(path: &Path) -> io::Result<Option<PathBuf>> {
    if !named_design(path) {
        return Ok(None);
    }
    let Some(converted) = converted(&fs::read(path)?)? else {
        return Ok(None);
    };
    let target = create_beside(path, &converted)?;
    // The new file is whole on the disk by now. Without a Trash (some network disks) both stay.
    let _ = super::files::trash(path);
    Ok(Some(target))
}

fn named_design(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(&EARLIER.written.extension))
}

/// Writes `bytes` beside `path` under its name with `.kmockup`, a number after it when that is taken.
fn create_beside(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for number in 1..1000 {
        let count = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        let target = path.with_file_name(format!("{stem}{count}.{}", EARLIER.is.extension));
        match create_atomically(&target, &mut Cursor::new(bytes)) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
            Ok(()) => return Ok(target),
        }
    }
    Err(io::Error::other("no free name beside the file"))
}

/// `bytes` as a Mockup file when the earlier Design wrote them. What cannot be read as a Kition
/// document (damaged, with a password) is no such file: its editor says what is wrong with it.
fn converted(bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(None);
    };
    if entry(&mut archive, "mimetype").as_deref() != Some(EARLIER.written.mimetype.as_bytes())
        || !entry(&mut archive, "content.json").is_some_and(|content| of_earlier_design(&content))
    {
        return Ok(None);
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = |method| SimpleFileOptions::default().compression_method(method);
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(io::Error::other)?;
        let name = file.name().to_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        // `mimetype` comes first and is stored, so that a file's kind is read without unzipping it.
        let method = file.compression();
        let data = match name.as_str() {
            "mimetype" => EARLIER.is.mimetype.clone().into_bytes(),
            name if name.ends_with(".json") => renamed(data),
            _ => data,
        };
        let method = if name == "mimetype" {
            CompressionMethod::Stored
        } else {
            method
        };
        writer
            .start_file(name, options(method))
            .map_err(io::Error::other)?;
        writer.write_all(&data)?;
    }
    Ok(Some(
        writer.finish().map_err(io::Error::other)?.into_inner(),
    ))
}

fn entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    archive.by_name(name).ok()?.read_to_end(&mut data).ok()?;
    Some(data)
}

/// Whether the content is the earlier Design's: everything on its pages is a `Node`, a type the
/// Design of today does not have (its pages are `Page` and `Layer`).
fn of_earlier_design(content: &[u8]) -> bool {
    let Ok(content) = serde_json::from_slice::<Value>(content) else {
        return false;
    };
    content["kit"] == EARLIER.written.kit
        && content["objects"].as_object().is_some_and(|objects| {
            objects
                .values()
                .any(|object| object["$type"] == EARLIER.with)
                && !objects
                    .values()
                    .any(|object| object["$type"] == EARLIER.without)
        })
}

/// Gives the root of a document the id and the type it has today, where the objects are sorted by id,
/// and comments that are on the root its new id. Answers whether there was one.
fn root_renamed(objects: &mut Map<String, Value>) -> bool {
    let (was, is) = (&EARLIER.written.root, &EARLIER.is.root);
    if objects
        .get(&was.id)
        .is_none_or(|root| root["$type"] != was.kind)
    {
        return false;
    }
    let mut sorted: Vec<(String, Value)> = std::mem::take(objects).into_iter().collect();
    for (id, object) in &mut sorted {
        if *id == was.id {
            id.clone_from(&is.id);
            object["$type"] = json!(is.kind);
        }
        if let Some(ids) = object
            .pointer_mut("/anchor/ids")
            .and_then(Value::as_array_mut)
        {
            for id in ids.iter_mut().filter(|id| **id == was.id) {
                *id = json!(is.id);
            }
        }
    }
    sorted.sort_by(|(one, _), (other, _)| one.cmp(other));
    objects.extend(sorted);
    true
}

/// A part of the file with the editor's name of today, where the part says one.
fn renamed(data: Vec<u8>) -> Vec<u8> {
    let Ok(mut part) = serde_json::from_slice::<Value>(&data) else {
        return data;
    };
    let mut changed = false;
    for (key, from, to) in [
        ("kit", &EARLIER.written.kit, &EARLIER.is.kit),
        ("format", &EARLIER.written.format, &EARLIER.is.format),
    ] {
        if part.get(key).is_some_and(|value| value == from) {
            part[key] = json!(to);
            changed = true;
        }
    }
    if let Some(objects) = part.get_mut("objects").and_then(Value::as_object_mut) {
        changed |= root_renamed(objects);
    }
    if changed {
        part.to_string().into_bytes()
    } else {
        data
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn file(kind: &str) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, data) in [
            ("mimetype", "application/vnd.kition.design+zip".to_owned()),
            (
                "meta.json",
                json!({ "format": "kition.design", "formatVersion": 1, "kit": "kit.design", "docId": "d" }).to_string(),
            ),
            (
                "content.json",
                json!({ "kdm": 1, "kit": "kit.design", "objects": { "a": { "$type": kind, "name": "kit.design" } } }).to_string(),
            ),
            ("assets/1", "bytes".to_owned()),
        ] {
            writer.start_file(name, stored).unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn part(bytes: &[u8], name: &str) -> Vec<u8> {
        entry(&mut ZipArchive::new(Cursor::new(bytes)).unwrap(), name).unwrap()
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
        assert_eq!(to_mockup(&today).unwrap(), None);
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
}
