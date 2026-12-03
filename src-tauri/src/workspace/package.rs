//! A document packed to leave the workspace (File ▸ Send a Copy…, Kit UI
//! protocol host service `file.sendCopy`), and unpacked when it comes back.
//!
//! In the workspace a document is unpacked: it refers to its attachments as
//! `kition-asset:<sha256>` and their bytes are in the asset store (`assets`).
//! What is shared is packed: one ZIP with the document and every asset it
//! refers to.
//!
//! ```text
//! <name>.<the document's own extension>      ZIP
//!   kition.json                { "format": "kition-package/1", "kit", "document": "document/<file>" }
//!   document/<file>            the workspace file, byte for byte
//!   objects/sha256/<hash>      each asset the document refers to
//!   objects/sha256/<hash>.json { "mime", "size" }
//! ```
//!
//! A text document (Markdown, plain text, HTML) leaves as `<name>.zip` that
//! any editor of its format reads once unzipped: `<file>` at the top with each
//! `kition-asset:<hash>` written as `assets/<hash>.<ext>`, the assets in
//! `assets/`, and the same `kition.json` (`"document": "<file>"`, `"assets":
//! "assets/"`) so that Kition unpacks it too.
//!
//! Which assets: the references in the document's bytes and in its replica's
//! stored state (`.kition/docs/<docId>/state.bin`), whichever kit wrote them.
//! A file is a package only when it is a ZIP whose `kition.json` names this
//! format; nothing else is ever unpacked.
//!
//! Only Kition's own formats and text documents are packed (`send_copy`): a
//! document of another application's format (`.docx`, `.xlsx`, `.pptx`,
//! `.pdf`) holds its attachments itself, and its copy is the file.

use std::collections::BTreeSet;
use std::io::{self, Cursor, Read, Write as _};
use std::path::Path;

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::assets::{self, Asset, DEFAULT_MIME, clean_mime, is_hash, sha256_hex};
use super::docstore;
use super::formats;
use super::guarded::GuardedWrites;
use super::safety::invalid;

pub const FORMAT: &str = "kition-package/1";
pub const MANIFEST: &str = "kition.json";
const ASSET_PREFIX: &[u8] = b"kition-asset:";
const DOCUMENT_DIR: &str = "document/";
const OBJECTS_DIR: &str = "objects/sha256/";
const TEXT_ASSETS_DIR: &str = "assets/";
const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";
/// The largest entry a package may hold (kit files go up to 2 GiB).
const MAX_ENTRY: u64 = 2 << 30;
const MAX_MANIFEST: u64 = 64 << 10;

/// Adds to `found` the hash of every `kition-asset:<64 hex>` in `bytes`
/// (lowercased; exactly 64 hex digits, so a longer run is no reference).
pub fn scan(bytes: &[u8], found: &mut BTreeSet<String>) {
    let mut at = 0;
    while let Some(offset) = find(&bytes[at..], ASSET_PREFIX) {
        let start = at + offset + ASSET_PREFIX.len();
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

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The assets `document` (the bytes of the workspace file `path`) refers to:
/// those in its bytes and in its replica's stored state.
pub fn referenced_assets(
    root: &Path,
    locks: &GuardedWrites,
    path: &str,
    document: &[u8],
) -> io::Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    scan(document, &mut found);
    let index = docstore::read_index(root, locks)?;
    if let Some(doc_id) = index.entries.get(path)
        && let Some(entry) = docstore::read_entry(root, locks, doc_id)?
    {
        scan(&entry.snapshot, &mut found);
    }
    Ok(found)
}

/// The usual extension of a MIME type, for an asset written as a plain file.
pub fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/heic" => "heic",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/json" => "json",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        "text/markdown" => "md",
        _ => "bin",
    }
}

/// The MIME type of an asset file's extension (the reverse of `extension_for`).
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
        "heic" => "image/heic",
        "ico" => "image/x-icon",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "html" => "text/html",
        "md" => "text/markdown",
        _ => DEFAULT_MIME,
    }
}

/// Bytes that are compressed already (most pictures, video, sound, archives)
/// are stored; compressing them again only costs time.
fn already_compressed(mime: &str, bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_SIGNATURE)
        || matches!(
            mime,
            "image/png"
                | "image/jpeg"
                | "image/jpg"
                | "image/gif"
                | "image/webp"
                | "image/avif"
                | "image/heic"
                | "application/pdf"
                | "application/zip"
                | "application/gzip"
        )
        || (mime.starts_with("video/"))
        || (mime.starts_with("audio/")
            && !matches!(mime, "audio/wav" | "audio/x-wav" | "audio/wave"))
}

fn options(stored: bool, size: usize) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(if stored {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        })
        .large_file(size as u64 >= u64::from(u32::MAX))
}

/// A packed document: the package's file name and bytes, the assets packed,
/// and the referenced assets the store does not have (left out).
#[derive(Debug)]
pub struct Packed {
    pub name: String,
    pub bytes: Vec<u8>,
    pub assets: Vec<String>,
    pub missing: Vec<String>,
}

/// What a package is for.
pub struct PackRequest<'a> {
    /// The workspace file's name (its last path segment).
    pub file_name: &'a str,
    /// The kit that edits it (`kit.<name>`).
    pub kit: &'a str,
    /// The file's bytes.
    pub document: &'a [u8],
    /// The assets it refers to (`referenced_assets`).
    pub references: &'a BTreeSet<String>,
    /// A text document: pack it as `<name>.zip` with plain links.
    pub text: bool,
}

fn zip_error(error: zip::result::ZipError) -> io::Error {
    io::Error::other(error.to_string())
}

/// A workspace file's name made safe as one ZIP entry name.
fn entry_name(file_name: &str) -> io::Result<String> {
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() || name == "." || name == ".." || name.chars().any(char::is_control) {
        return Err(invalid("a package needs the document's file name"));
    }
    Ok(name.to_owned())
}

/// What File ▸ Send a Copy… gives for a workspace file: a document of one of
/// Kition's own formats (`formats::is_native`: `.kdoc`, `.ksheet`, `.kslide`,
/// `.kboard`, …) or a text document is packed (`pack`); a document of another
/// application's format (`.docx`, `.xlsx`, `.pptx`, `.pdf`, `.psd`) carries its
/// attachments itself, so its copy is the file, byte for byte, under its name.
pub fn send_copy(root: &Path, request: &PackRequest<'_>) -> io::Result<Packed> {
    if request.text || formats::is_native(request.file_name) {
        return pack(root, request);
    }
    Ok(Packed {
        name: entry_name(request.file_name)?,
        bytes: request.document.to_vec(),
        assets: Vec::new(),
        missing: Vec::new(),
    })
}

/// Packs a document with every referenced asset the store has.
pub fn pack(root: &Path, request: &PackRequest<'_>) -> io::Result<Packed> {
    let file_name = entry_name(request.file_name)?;
    let mut found: Vec<(String, Asset)> = Vec::new();
    let mut missing = Vec::new();
    for hash in request.references {
        match assets::get(root, hash)? {
            Some(asset) => found.push((hash.clone(), asset)),
            None => missing.push(hash.clone()),
        }
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, bytes: &[u8], stored: bool| -> io::Result<()> {
        writer
            .start_file(name, options(stored, bytes.len()))
            .map_err(zip_error)?;
        writer.write_all(bytes)
    };
    let name = if request.text {
        let mut text = request.document.to_vec();
        for (hash, asset) in &found {
            let reference = format!("kition-asset:{hash}");
            let link = format!("{TEXT_ASSETS_DIR}{hash}.{}", extension_for(&asset.mime));
            text = replace_all(&text, reference.as_bytes(), link.as_bytes());
        }
        let manifest = json!({ "format": FORMAT, "kit": request.kit, "document": file_name, "assets": TEXT_ASSETS_DIR });
        add(MANIFEST, &manifest_bytes(&manifest)?, false)?;
        add(&file_name, &text, false)?;
        for (hash, asset) in &found {
            let path = format!("{TEXT_ASSETS_DIR}{hash}.{}", extension_for(&asset.mime));
            add(
                &path,
                &asset.bytes,
                already_compressed(&asset.mime, &asset.bytes),
            )?;
        }
        let stem = match file_name.rfind('.') {
            Some(dot) if dot > 0 => &file_name[..dot],
            _ => file_name.as_str(),
        };
        format!("{stem}.zip")
    } else {
        let document = format!("{DOCUMENT_DIR}{file_name}");
        let manifest = json!({ "format": FORMAT, "kit": request.kit, "document": document });
        add(MANIFEST, &manifest_bytes(&manifest)?, false)?;
        add(
            &document,
            request.document,
            request.document.starts_with(ZIP_SIGNATURE),
        )?;
        for (hash, asset) in &found {
            add(
                &format!("{OBJECTS_DIR}{hash}"),
                &asset.bytes,
                already_compressed(&asset.mime, &asset.bytes),
            )?;
            let record = json!({ "mime": asset.mime, "size": asset.bytes.len() });
            add(
                &format!("{OBJECTS_DIR}{hash}.json"),
                &manifest_bytes(&record)?,
                false,
            )?;
        }
        file_name.clone()
    };
    let bytes = writer.finish().map_err(zip_error)?.into_inner();
    Ok(Packed {
        name,
        bytes,
        assets: found.into_iter().map(|(hash, _)| hash).collect(),
        missing,
    })
}

fn manifest_bytes(value: &Value) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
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

/// A package's document, once its assets are in the store.
#[derive(Debug, PartialEq, Eq)]
pub struct Unpacked {
    /// The document's file name, as the package names it.
    pub file_name: String,
    /// The document's bytes (a text package's links written back as `kition-asset:`).
    pub document: Vec<u8>,
    /// The kit the package names.
    pub kit: String,
    /// The assets the package held; `added` of them were new to the store.
    pub assets: usize,
    pub added: usize,
}

/// Whether `bytes` start as a ZIP does (a cheap first test before `unpack`).
pub fn looks_like_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_SIGNATURE)
}

fn read_entry(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limit: u64,
) -> io::Result<Option<Vec<u8>>> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(zip_error(error)),
    };
    if entry.size() > limit {
        return Err(invalid(format!("the package's {name} is too large")));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid(format!("the package's {name} is too large")));
    }
    Ok(Some(bytes))
}

/// The package's manifest, or `None` when `bytes` are no Kition package (any
/// other file, a ZIP included).
fn manifest(archive: &mut ZipArchive<Cursor<&[u8]>>) -> io::Result<Option<Value>> {
    let Some(raw) = read_entry(archive, MANIFEST, MAX_MANIFEST)? else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(None);
    };
    Ok((value.get("format").and_then(Value::as_str) == Some(FORMAT)).then_some(value))
}

/// The document entry the manifest names: `document/<file>`, or `<file>` in a
/// text package; one plain file name, never a path out of the package.
fn document_entry(manifest: &Value, text: bool) -> io::Result<(String, String)> {
    let named = manifest
        .get("document")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let file = if text {
        Some(named)
    } else {
        named.strip_prefix(DOCUMENT_DIR)
    };
    match file {
        Some(file) if !file.is_empty() && entry_name(file).is_ok_and(|safe| safe == file) => {
            Ok((named.to_owned(), file.to_owned()))
        }
        _ => Err(invalid("the package names no document")),
    }
}

/// Puts a package's assets into the store (verifying each against its hash;
/// those the store has are left as they are) and answers its document.
/// `None`: `bytes` are no Kition package, and nothing was touched.
pub fn unpack(root: &Path, bytes: &[u8]) -> io::Result<Option<Unpacked>> {
    if !looks_like_zip(bytes) {
        return Ok(None);
    }
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else {
        return Ok(None);
    };
    let Some(manifest) = manifest(&mut archive)? else {
        return Ok(None);
    };
    let text = manifest.get("assets").and_then(Value::as_str) == Some(TEXT_ASSETS_DIR);
    let (entry, file_name) = document_entry(&manifest, text)?;
    let Some(mut document) = read_entry(&mut archive, &entry, MAX_ENTRY)? else {
        return Err(invalid("the package's document is missing"));
    };
    // Every asset entry: `objects/sha256/<hash>` (its type in `<hash>.json`) or, in a text
    // package, `assets/<hash>.<ext>`.
    let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
    let mut objects: Vec<(String, String, Option<String>)> = Vec::new();
    for name in &names {
        if let Some(hash) = name.strip_prefix(OBJECTS_DIR)
            && is_hash(hash)
        {
            objects.push((name.clone(), hash.to_owned(), None));
        } else if text
            && let Some(file) = name.strip_prefix(TEXT_ASSETS_DIR)
            && let Some((hash, extension)) = file.split_once('.')
            && is_hash(hash)
            && !extension.contains(['/', '\\', '.'])
        {
            objects.push((name.clone(), hash.to_owned(), Some(extension.to_owned())));
        }
    }
    let (mut count, mut added) = (0, 0);
    for (name, hash, extension) in objects {
        let Some(data) = read_entry(&mut archive, &name, MAX_ENTRY)? else {
            continue;
        };
        if sha256_hex(&data) != hash {
            return Err(invalid(format!(
                "the package's {name} does not hash to its name"
            )));
        }
        let mime = match &extension {
            Some(extension) => mime_for_extension(extension).to_owned(),
            None => read_entry(&mut archive, &format!("{name}.json"), MAX_MANIFEST)?
                .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
                .and_then(|record| record.get("mime").and_then(Value::as_str).map(clean_mime))
                .unwrap_or_else(|| DEFAULT_MIME.to_owned()),
        };
        if !assets::has(root, &hash)? {
            assets::put(root, &data, &mime, Some(&hash))?;
            added += 1;
        }
        if let Some(extension) = &extension {
            let link = format!("{TEXT_ASSETS_DIR}{hash}.{extension}");
            document = replace_all(
                &document,
                link.as_bytes(),
                format!("kition-asset:{hash}").as_bytes(),
            );
        }
        count += 1;
    }
    Ok(Some(Unpacked {
        file_name,
        document,
        kit: manifest
            .get("kit")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        assets: count,
        added,
    }))
}

#[cfg(test)]
mod tests;
