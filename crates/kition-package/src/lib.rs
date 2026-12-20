// Copied from kition-sdk crates/kition-package/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The Kition package: a document together with the attachments it refers to, one ZIP that
//! travels between storages (File ▸ Send a Copy, a template, `KitTemplates 1.0` section 4.1).
//!
//! ```text
//! <name>.<the document's own extension>     ZIP
//!   kition.json                { "format": "kition-package/2", "kit": "<kit id>", "document": "document/<file name>" }
//!   document/<file name>       the document itself
//!   comments.json              optional: the document's comments part (`kition-comments/1`)
//!   history/                   optional: never read here
//!   objects/sha256/<hash>      each attachment the document refers to
//!   objects/sha256/<hash>.json { "mime", "size" }
//! ```
//!
//! A text document's package (`"assets": "assets/"` in `kition.json`) holds the document at the
//! top, its attachments as `assets/<hash>.<extension>` and its links to them in that form; reading
//! it turns every such link back into `kition-asset:<hash>`, also one whose entry is missing
//! ([`relink_text_assets`]).
//!
//! - [`unpack`] recognises a package (TA6: the ZIP signature and a `kition.json` whose `format` is
//!   `kition-package/1` or `kition-package/2`) and reads it within bounds: no entry outside the
//!   package's own names, a cap on each entry and on the whole. An object is kept only when its
//!   bytes hash to its name (TA2); a `comments.json` that does not read refuses the package, since
//!   it may be the only copy of the comments. [`unpack_objects`] reads only a package's objects.
//! - [`scan_document`] lists the `kition-asset:` hashes a document refers to (TA1), in its bytes
//!   and in every deflated entry of a ZIP container.
//! - [`held_objects`] lists the attachments a ZIP document carries inside itself (`assets/<hash>`).
//! - [`pack`] writes a package of a document and the objects it uses.
//! - [`instance`] composes what `template.instantiate` writes (TI3, the package side of TI5).

pub mod instance;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write as _};

use kition_kdm::asset::{ASSET_REF_PREFIX, is_asset_hash, sha256_hex};
use kition_kdm::comments_part;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The format written.
pub const FORMAT: &str = "kition-package/2";
/// The format without a comments part, still read.
pub const FORMAT_1: &str = "kition-package/1";
/// The manifest's entry.
pub const MANIFEST: &str = "kition.json";
/// The comments part's entry, beside `kition.json`.
pub const COMMENTS: &str = "comments.json";
/// The media type of an object whose package names none.
pub const DEFAULT_MIME: &str = "application/octet-stream";

const DOCUMENT_DIR: &str = "document/";
const OBJECTS_DIR: &str = "objects/sha256/";
const TEXT_ASSETS_DIR: &str = "assets/";
const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";
/// The largest entry a package may hold.
pub const MAX_ENTRY: u64 = 2 << 30;
/// The most bytes all of a package's entries read may have together.
pub const MAX_TOTAL: u64 = 4 << 30;
const MAX_MANIFEST: u64 = 64 << 10;
/// The most entries a package or a scanned ZIP document may have.
pub const MAX_ENTRIES: usize = 100_000;

/// An attachment's bytes and media type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// The objects of a package, by hash.
pub type Objects = BTreeMap<String, Object>;

/// A package read: its document and the objects that hash to their names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// The format `kition.json` names (`kition-package/1` or `/2`).
    pub format: String,
    /// The kit `kition.json` names (`kit.<name>`); empty when it names none.
    pub kit: String,
    /// The document's file name, as the package names it.
    pub file_name: String,
    /// The document's bytes (a text package's links written back as `kition-asset:`).
    pub document: Vec<u8>,
    /// The comments part a `kition-package/2` carries, checked.
    pub comments: Option<Vec<u8>>,
    /// Every object whose bytes hash to its name; one that does not is left out (TA2).
    pub objects: Objects,
}

/// Whether `bytes` start as a ZIP does.
pub fn looks_like_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_SIGNATURE)
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str, limit: u64, total: &mut u64) -> Result<Option<Vec<u8>>, String> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(format!("the package's {name} does not read: {error}")),
    };
    if entry.size() > limit {
        return Err(format!("the package's {name} is too large"));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(limit + 1).read_to_end(&mut bytes).map_err(|error| format!("the package's {name} does not read: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("the package's {name} is too large"));
    }
    *total += bytes.len() as u64;
    if *total > MAX_TOTAL {
        return Err("the package unpacks to more than its limit".to_owned());
    }
    Ok(Some(bytes))
}

/// One plain file name: no path, nothing that climbs, no control character.
fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control)
}

fn replace_all(haystack: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while let Some(offset) = find(&haystack[at..], from) {
        out.extend_from_slice(&haystack[at..at + offset]);
        out.extend_from_slice(to);
        at += offset + from.len();
    }
    out.extend_from_slice(&haystack[at..]);
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// The package `bytes` hold, `Ok(None)` when they are no package (any other file, any other ZIP),
/// or an error saying why a file that claims to be one cannot be read as one (TA6): a `kition.json`
/// that does not read or names an unknown `kition-package/` format, no document, a damaged entry,
/// a `comments.json` that does not read, an entry or a whole over its limit.
pub fn unpack(bytes: &[u8]) -> Result<Option<Package>, String> {
    unpack_with(bytes, true)
}

/// A package opened: its archive, its manifest read and checked, and what it read so far.
struct Opened<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    manifest: Value,
    format: String,
    /// A text document's package (`"assets": "assets/"`).
    text: bool,
    total: u64,
}

/// The package `bytes` hold, its manifest checked (TA6), or `Ok(None)` for any other file.
fn open(bytes: &[u8]) -> Result<Option<Opened<'_>>, String> {
    if !looks_like_zip(bytes) {
        return Ok(None);
    }
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else { return Ok(None) };
    let mut total = 0;
    let Some(raw) = read_entry(&mut archive, MANIFEST, MAX_MANIFEST, &mut total)? else { return Ok(None) };
    if archive.len() > MAX_ENTRIES {
        return Err(format!("the package has more than {MAX_ENTRIES} entries"));
    }
    let manifest: Value = serde_json::from_slice(&raw).map_err(|error| format!("the package's {MANIFEST} does not read: {error}"))?;
    let format = manifest.get("format").and_then(Value::as_str).unwrap_or_default().to_owned();
    if format != FORMAT && format != FORMAT_1 {
        return Err(format!("the package's {MANIFEST} names the format {format:?}, not {FORMAT_1} or {FORMAT}"));
    }
    let text = manifest.get("assets").and_then(Value::as_str) == Some(TEXT_ASSETS_DIR);
    Ok(Some(Opened { archive, manifest, format, text, total }))
}

/// [`unpack`], reading the comments part only when `comments` is true. Without it a package's
/// `comments.json` is not read at all, so one that does not read refuses nothing, and
/// [`Package::comments`] is `None`: what `template.instantiate` does with `comments: "drop"`
/// (`KitTemplates 1.0` TI5).
pub fn unpack_with(bytes: &[u8], comments: bool) -> Result<Option<Package>, String> {
    let Some(Opened { mut archive, manifest, format, text, mut total }) = open(bytes)? else { return Ok(None) };
    let named = manifest.get("document").and_then(Value::as_str).unwrap_or_default();
    let file_name = if text { Some(named) } else { named.strip_prefix(DOCUMENT_DIR) };
    let file_name = file_name.filter(|name| is_file_name(name)).ok_or("the package names no document")?.to_owned();
    let mut document = read_entry(&mut archive, named, MAX_ENTRY, &mut total)?.ok_or("the package's document is missing")?;
    let comments = if format == FORMAT && comments {
        match read_entry(&mut archive, COMMENTS, comments_part::PART_LIMIT as u64, &mut total)? {
            Some(part) => {
                comments_part::parse(&part).map_err(|why| format!("the package's {COMMENTS} does not read: {why}"))?;
                Some(part)
            }
            None => None,
        }
    } else {
        None
    };
    let objects = read_objects(&mut archive, text, &mut total, text.then_some(&mut document))?;
    if text {
        // A link whose attachment the package does not hold is turned back too, so the reference
        // is found and reported missing (TA4) rather than left as a dead relative link.
        document = relink_text_assets(&document);
    }
    let kit = manifest.get("kit").and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(Some(Package { format, kit, file_name, document, comments, objects }))
}

/// The objects of the package `bytes` hold, and nothing else of it: its document and its comments
/// part are not read, so neither refuses it. `Ok(None)` for a file that is no package; an error for
/// one that claims to be and cannot be read as one (its manifest, a damaged object entry, a bound).
/// What `template.instantiate` reads of its `assets` package (`KitTemplates 1.0` section 7).
pub fn unpack_objects(bytes: &[u8]) -> Result<Option<Objects>, String> {
    let Some(Opened { mut archive, text, mut total, .. }) = open(bytes)? else { return Ok(None) };
    read_objects(&mut archive, text, &mut total, None).map(Some)
}

/// Every object of an opened package that hashes to its name (TA2): `objects/sha256/<hash>` and,
/// in a text package, `assets/<hash>.<extension>`, whose links in `document`, when given, become
/// `kition-asset:<hash>`.
fn read_objects(archive: &mut ZipArchive<Cursor<&[u8]>>, text: bool, total: &mut u64, mut document: Option<&mut Vec<u8>>) -> Result<Objects, String> {
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|error| format!("the package's entry {index} does not read: {error}"))?;
        let name = entry.name().map_err(|error| format!("the package's entry {index} has no readable name: {error}"))?;
        names.push(name.into_owned());
    }
    let mut objects = Objects::new();
    for name in &names {
        let (hash, extension) = if let Some(hash) = name.strip_prefix(OBJECTS_DIR)
            && is_asset_hash(hash)
        {
            (hash.to_owned(), None)
        } else if text
            && let Some(file) = name.strip_prefix(TEXT_ASSETS_DIR)
            && let Some((hash, extension)) = file.split_once('.')
            && is_asset_hash(hash)
            && !extension.is_empty()
            && !extension.contains(['/', '\\', '.'])
        {
            (hash.to_owned(), Some(extension.to_owned()))
        } else {
            continue;
        };
        let Some(data) = read_entry(archive, name, MAX_ENTRY, total)? else { continue };
        if let (Some(extension), Some(document)) = (&extension, document.as_deref_mut()) {
            let link = format!("{TEXT_ASSETS_DIR}{hash}.{extension}");
            *document = replace_all(document, link.as_bytes(), format!("{ASSET_REF_PREFIX}{hash}").as_bytes());
        }
        // TA2: bytes that do not hash to their name are not kept; the attachment is missing.
        if sha256_hex(&data) != hash {
            continue;
        }
        let mime = match &extension {
            Some(extension) => mime_for_extension(extension).to_owned(),
            None => read_entry(archive, &format!("{name}.json"), MAX_MANIFEST, total)?
                .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
                .and_then(|record| record.get("mime").and_then(Value::as_str).map(clean_mime))
                .unwrap_or_else(|| DEFAULT_MIME.to_owned()),
        };
        objects.insert(hash, Object { bytes: data, mime });
    }
    Ok(objects)
}

/// A text package's document with every link `assets/<hash>.<extension>` written back as
/// `kition-asset:<hash>` (TA7), whether or not the package holds the entry: a link starts where no
/// name character (`A-Z a-z 0-9 . _ - / \`) comes before it, names a hash of 64 lower-case
/// hexadecimal digits, and has an extension of letters and digits. A link to a missing entry thus
/// becomes a reference the instantiation reports missing (TA4).
pub fn relink_text_assets(document: &[u8]) -> Vec<u8> {
    let dir = TEXT_ASSETS_DIR.as_bytes();
    let name_byte = |byte: u8| byte.is_ascii_alphanumeric() || b"._-/\\".contains(&byte);
    let mut out = Vec::with_capacity(document.len());
    let (mut at, mut kept) = (0, 0);
    while let Some(offset) = find(&document[at..], dir) {
        let start = at + offset;
        let hash_start = start + dir.len();
        let hash_end = hash_start + 64;
        let boundary = start == 0 || !name_byte(document[start - 1]);
        if boundary
            && let Some(hash) = document.get(hash_start..hash_end)
            && std::str::from_utf8(hash).is_ok_and(is_asset_hash)
            && document.get(hash_end) == Some(&b'.')
        {
            let extension = document[hash_end + 1..].iter().take_while(|byte| byte.is_ascii_alphanumeric()).count();
            if extension > 0 {
                out.extend_from_slice(&document[kept..start]);
                out.extend_from_slice(ASSET_REF_PREFIX.as_bytes());
                out.extend_from_slice(hash);
                kept = hash_end + 1 + extension;
                at = kept;
                continue;
            }
        }
        at = hash_start;
    }
    out.extend_from_slice(&document[kept..]);
    out
}

/// A media type as a package records it, or [`DEFAULT_MIME`] for one that is not `type/subtype`.
fn clean_mime(mime: &str) -> String {
    let mime = mime.trim().to_ascii_lowercase();
    let valid = mime.split_once('/').is_some_and(|(kind, sub)| {
        let token = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&byte));
        token(kind) && token(sub)
    });
    if valid { mime } else { DEFAULT_MIME.to_owned() }
}

/// The media type of a text package's asset file, by its extension.
fn mime_for_extension(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "txt" => "text/plain",
        "csv" => "text/csv",
        _ => DEFAULT_MIME,
    }
}

/// Adds to `found` the hash of every `kition-asset:<64 hex>` in `bytes` (lowercased; exactly 64
/// hexadecimal digits, so a longer run is no reference).
pub fn scan(bytes: &[u8], found: &mut BTreeSet<String>) {
    let prefix = ASSET_REF_PREFIX.as_bytes();
    let mut at = 0;
    while let Some(offset) = find(&bytes[at..], prefix) {
        let start = at + offset + prefix.len();
        let end = start + 64;
        if let Some(digits) = bytes.get(start..end)
            && digits.iter().all(u8::is_ascii_hexdigit)
            && !bytes.get(end).is_some_and(u8::is_ascii_hexdigit)
        {
            found.insert(String::from_utf8_lossy(digits).to_ascii_lowercase());
        }
        at = start;
    }
}

/// The most bytes of one ZIP entry [`scan_document`] inflates.
const MAX_SCANNED_ENTRY: u64 = 256 << 20;

/// [`scan`] of a document (TA1): its bytes and, for a ZIP (a kit's own container, whose
/// `content.json` is deflated), every deflated entry's bytes too. An entry that does not read is
/// skipped; a ZIP that does not open is scanned as bytes only.
pub fn scan_document(bytes: &[u8], found: &mut BTreeSet<String>) {
    scan(bytes, found);
    if !looks_like_zip(bytes) {
        return;
    }
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else { return };
    for index in 0..archive.len().min(MAX_ENTRIES) {
        let Ok(entry) = archive.by_index(index) else { continue };
        if entry.is_dir() || entry.compression() == CompressionMethod::Stored {
            continue;
        }
        let mut inflated = Vec::new();
        if entry.take(MAX_SCANNED_ENTRY).read_to_end(&mut inflated).is_ok() {
            scan(&inflated, found);
        }
    }
}

/// Where a kit's own container keeps the attachments it holds inside itself (D15).
const HELD_ASSETS_DIR: &str = "assets/";

/// The attachments a document carries inside itself (TA1, TA2): for a ZIP (a kit's own container
/// that keeps a copy of its attachments), the hash of every entry named exactly `assets/<hash>`, at
/// the archive's top level, whose bytes hash to it; an entry of that name in any other folder
/// (`media/<hash>`, `x/assets/<hash>`) holds nothing. Such an attachment travels with
/// the file's bytes, so a file that refers only to these needs no package. Empty for any other
/// document; an entry that does not read, or is larger than a scanned entry may be, is left out.
pub fn held_objects(bytes: &[u8]) -> BTreeSet<String> {
    let mut held = BTreeSet::new();
    if !looks_like_zip(bytes) {
        return held;
    }
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else { return held };
    for index in 0..archive.len().min(MAX_ENTRIES) {
        let Ok(entry) = archive.by_index(index) else { continue };
        let Ok(full) = entry.name() else { continue };
        let Some(name) = full.strip_prefix(HELD_ASSETS_DIR).map(str::to_ascii_lowercase) else { continue };
        if entry.is_dir() || !is_asset_hash(&name) || entry.size() > MAX_SCANNED_ENTRY {
            continue;
        }
        let mut data = Vec::new();
        if entry.take(MAX_SCANNED_ENTRY).read_to_end(&mut data).is_ok() && sha256_hex(&data) == name {
            held.insert(name);
        }
    }
    held
}

/// Bytes that are compressed already are stored; compressing them again only costs time.
fn already_compressed(mime: &str, bytes: &[u8]) -> bool {
    looks_like_zip(bytes)
        || matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif" | "application/pdf" | "application/zip")
        || mime.starts_with("video/")
        || (mime.starts_with("audio/") && !matches!(mime, "audio/wav" | "audio/x-wav" | "audio/wave"))
}

/// What [`pack`] writes.
pub struct PackRequest<'a> {
    /// The kit that edits the document (`kit.<name>`).
    pub kit: &'a str,
    /// The document's file name (one last segment).
    pub file_name: &'a str,
    pub document: &'a [u8],
    /// The comments part to carry (`kition-comments/1`).
    pub comments: Option<&'a [u8]>,
    /// The objects to carry, by hash.
    pub objects: Vec<(&'a str, &'a Object)>,
}

/// A `kition-package/2` of the document and the objects given: `document/<file name>`, the
/// comments part when given, and each object with its `<hash>.json` record.
pub fn pack(request: &PackRequest<'_>) -> Result<Vec<u8>, String> {
    if !is_file_name(request.file_name) {
        return Err("a package needs the document's file name".to_owned());
    }
    let zip_error = |error: zip::result::ZipError| format!("the package does not write: {error}");
    let io_error = |error: std::io::Error| format!("the package does not write: {error}");
    let fixed = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    let options = |stored: bool, size: usize| {
        fixed
            .compression_method(if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated })
            .large_file(size as u64 >= u64::from(u32::MAX))
    };
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let document = format!("{DOCUMENT_DIR}{}", request.file_name);
    let manifest = json!({ "format": FORMAT, "kit": request.kit, "document": document });
    let mut add = |name: &str, bytes: &[u8], stored: bool| -> Result<(), String> {
        writer.start_file(name, options(stored, bytes.len())).map_err(zip_error)?;
        writer.write_all(bytes).map_err(io_error)
    };
    add(MANIFEST, &pretty(&manifest), false)?;
    add(&document, request.document, looks_like_zip(request.document))?;
    if let Some(comments) = request.comments {
        add(COMMENTS, comments, false)?;
    }
    for (hash, object) in &request.objects {
        if !is_asset_hash(hash) {
            return Err(format!("{hash:?} is not an attachment's hash"));
        }
        add(&format!("{OBJECTS_DIR}{hash}"), &object.bytes, already_compressed(&object.mime, &object.bytes))?;
        add(&format!("{OBJECTS_DIR}{hash}.json"), &pretty(&json!({ "mime": object.mime, "size": object.bytes.len() })), false)?;
    }
    Ok(writer.finish().map_err(zip_error)?.into_inner())
}

fn pretty(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(value).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests;
