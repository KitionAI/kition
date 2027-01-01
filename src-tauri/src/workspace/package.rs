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
//!   kition.json                { "format": "kition-package/2", "kit", "document": "document/<file>" }
//!   document/<file>            the workspace file, byte for byte
//!   comments.json              the comments part, when the file's format has no place for them
//!   history/history.json       read only: a version history another host sent
//!   history/states/<sha256>    each snapshot its checkpoints keep
//!   objects/sha256/<hash>      each asset the document refers to
//!   objects/sha256/<hash>.json { "mime", "size" }
//!   linked/<n>/<file>          each workspace file the document links (a film's media)
//! ```
//!
//! The parts of the document's data that go along (document-data standard section 7): the
//! comments part (`comments.json`, `kition-comments/1`) when its role is `home` (the file's format
//! holds no comments: `.md`, `.html`, `.dxf`, ...); a `mirror` part stays home, since the file
//! carries the comments. Never the KDM state (the receiver rebuilds it from the file and the
//! comments part). Unpacking a package with a comments part gives the new document a data entry
//! holding it (`receive_data`), so its kit brings the threads back when it opens the file.
//!
//! The version history (`history/`: `history.json` and the `states/<sha256>` it names) is
//! optional in the standard, which says neither when a copy carries it nor that it must. Kition
//! reads it and writes it never. Read: a package that carries one (another host's, or a later
//! Kition's) gives the new document those checkpoints (`receive_data`, `DocumentStore::receive_history`),
//! less those naming KDM blobs, which no package carries, so their states would not restore
//! whole. Not written: the history is the person's record of their own edits on this device
//! (document-data standard section 1), with earlier states they may have taken out of the
//! document on purpose, and Send a Copy shares the document as it is now; nothing in the copy may
//! surprise the sender. A template never carries it either (D13: instantiation reads none).
//!
//! Kition wrote `kition-package/1` (the same layout without `comments.json`) before; such files
//! are out there, so they are still unpacked, and only `kition-package/2` is written. The package
//! code belongs in kition-sdk, shared with the other hosts, once the SDK has it.
//!
//! The files a document links where they are (`KitLinks 1.0`: a project's video and audio files,
//! which no asset store holds) come along when the kit reported them (`links/changed`): the
//! manifest's `"linked": [{ "entry": "linked/<n>/<file>", "path": "<document-relative path>" }]`
//! names where each one goes beside the document, and unpacking writes each one there unless a
//! file is there already (`write_linked`); one whose place is taken or above the workspace goes
//! into a folder beside the document (`write_aside`), so none is lost with the package. A package
//! comes from anyone: only files a document shows are carried or written (`is_carried_file`),
//! never a hidden one or a text file another program would take for its settings.
//!
//! A text document (Markdown, plain text, HTML) leaves as `<name>.zip` that
//! any editor of its format reads once unzipped: `<file>` at the top with each
//! `kition-asset:<hash>` written as `assets/<hash>.<ext>`, the assets in
//! `assets/`, its comments part as `comments.json`, and the same `kition.json`
//! (`"document": "<file>"`, `"assets": "assets/"`) so that Kition unpacks it too.
//!
//! Which assets: the references in the document's bytes (and, for a ZIP
//! container, in every entry inflated: a kit's `content.json` is deflated) and
//! in its KDM state's stored state (`.kition/data/<fileId>/state.bin`), whichever
//! kit wrote them.
//! A file is a package only when it is a ZIP whose `kition.json` names this
//! format; nothing else is ever unpacked.
//!
//! Only Kition's own formats and text documents are packed (`send_copy`): a
//! document of another application's format (`.docx`, `.xlsx`, `.pptx`,
//! `.pdf`) holds its attachments itself, and its copy is the file, unless its
//! comments live only in Kition (a `.dxf` or `.png` with a `home` comments
//! part): then it is packed too, as `<file>.zip`, so the comments go along.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Cursor, Read, Write as _};
use std::path::Path;

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use kition_document_store::{
    Access, DocumentStore, Generation, INDEX_CONFLICT, Save, Write, is_damaged,
};
use kition_kdm::comments_part::{self, CommentsRole};

use super::assets::{self, Asset, DEFAULT_MIME, clean_mime, is_hash, sha256_hex};
use super::docstore;
use super::formats;
use super::safety::{create_atomically, invalid};

/// The format written.
pub const FORMAT: &str = "kition-package/2";
/// The format Kition wrote before (no comments part): still unpacked, never written.
const FORMAT_1: &str = "kition-package/1";
pub const MANIFEST: &str = "kition.json";
/// The comments part's entry: at the top of the package, beside `kition.json`.
pub const COMMENTS: &str = "comments.json";
/// A version history's list of checkpoints (read only, see the module).
pub const HISTORY: &str = "history/history.json";
/// Where the snapshots of `HISTORY`'s checkpoints are, by hash.
pub const HISTORY_STATES: &str = "history/states/";
/// The largest `history.json` read (a full history's list is well under it).
const MAX_HISTORY: u64 = 16 << 20;
const ASSET_PREFIX: &[u8] = b"kition-asset:";
const DOCUMENT_DIR: &str = "document/";
const OBJECTS_DIR: &str = "objects/sha256/";
const TEXT_ASSETS_DIR: &str = "assets/";
const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";
/// The largest entry a package may hold (kit files go up to 2 GiB).
const MAX_ENTRY: u64 = 2 << 30;
/// The largest `kition.json`: [`MAX_LINKED`] links with paths of 1 KiB stay under it.
const MAX_MANIFEST: u64 = 4 << 20;
/// The largest `<hash>.json` record of an asset.
const MAX_RECORD: u64 = 64 << 10;
/// What a package may unpack to: this much, and [`MAX_RATIO`] times its own size on top.
const MAX_UNPACKED: u64 = 256 << 20;
const MAX_RATIO: u64 = 100;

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

/// The most entries of a ZIP document [`scan_document`] reads.
const MAX_SCANNED_ENTRIES: usize = 10_000;
/// The most bytes of one ZIP entry [`scan_document`] inflates.
const MAX_SCANNED_ENTRY: u64 = 256 << 20;

/// [`scan`] of a workspace document: its bytes, and, when it is a ZIP (a
/// kit's native container such as `.kboard`, `.kslide` or `.kfilm`, whose
/// `content.json` is deflated), every entry's inflated bytes too, so a
/// reference inside a compressed entry is found. An entry that does not
/// read is skipped; a ZIP that does not open is scanned as bytes only.
pub fn scan_document(bytes: &[u8], found: &mut BTreeSet<String>) {
    scan(bytes, found);
    if !bytes.starts_with(ZIP_SIGNATURE) {
        return;
    }
    let Ok(mut archive) = ZipArchive::new(Cursor::new(bytes)) else {
        return;
    };
    for index in 0..archive.len().min(MAX_SCANNED_ENTRIES) {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() || entry.compression() == CompressionMethod::Stored {
            continue;
        }
        let mut inflated = Vec::new();
        if entry
            .take(MAX_SCANNED_ENTRY)
            .read_to_end(&mut inflated)
            .is_ok()
        {
            scan(&inflated, found);
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// What of a workspace document's data goes into its package.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Carried {
    /// The assets it refers to.
    pub assets: BTreeSet<String>,
    /// Its comments part (`comments.json`) when the part is their `home`; `None` for none or a
    /// `mirror` part (the file carries the comments).
    pub comments: Option<Vec<u8>>,
}

/// What `document` (the bytes of the workspace file `path`) takes along: the assets in its bytes
/// and in its KDM state's stored state, and its stored comments part when that is their home. A
/// stored state that does not read (`STORE_DAMAGED`) still sends its comments part, read without
/// it (document-data standard D5); a part that does not read either fails, saying so, rather than
/// leaving the comments out of the copy.
pub fn carried(root: &Path, path: &str, document: &[u8]) -> io::Result<Carried> {
    let mut carried = Carried::default();
    scan_document(document, &mut carried.assets);
    let store = DocumentStore::new(root);
    let index = store.read_index()?;
    let Some(file_id) = index.entries.get(path) else {
        return Ok(carried);
    };
    let unreadable = |error: io::Error| {
        io::Error::new(
            error.kind(),
            format!(
                "the document data of {path} does not read, so its comments cannot go with the copy ({error})"
            ),
        )
    };
    let comments = match store.read_entry(file_id) {
        // No manifest may still have the comments beside it (a folder a copy or a sync brought in
        // part): they are read without one, as an open does.
        Ok(None) => docstore::read_comments(root, file_id)
            .map_err(unreadable)?
            .map(|(comments, _)| comments),
        Ok(Some(entry)) => {
            scan(&entry.snapshot, &mut carried.assets);
            entry.comments
        }
        Err(error) if is_damaged(&error) => docstore::read_comments(root, file_id)
            .map_err(unreadable)?
            .map(|(comments, _)| comments),
        Err(error) => return Err(unreadable(error)),
    };
    if let Some(comments) = comments {
        let part = comments_part::parse(&comments)
            .map_err(|why| invalid(format!("the stored comments part of {path}: {why}")))?;
        if part.role == CommentsRole::Home {
            carried.comments = Some(comments);
        }
    }
    Ok(carried)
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

/// A workspace file a document links, for its package: the link's document-relative path (as
/// the kit reported it, `../clips/a.mov`) and the file's bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct LinkedFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The most linked files one package carries.
pub const MAX_LINKED: usize = 1_000;
/// The most they weigh together: a package is made in memory, beside the files it is made of.
const MAX_LINKED_BYTES: u64 = 4 << 30;
const LINKED_DIR: &str = "linked/";

/// The workspace path the link `link` (document-relative, `KitLinks 1.0` HC-P2) of the workspace
/// document `document` names, normalised; `None` for a link that is absolute, holds a backslash or
/// an empty or `.` segment, climbs above the workspace, or names a file no package carries
/// ([`is_carried_file`]) or one in a hidden folder (Kition's own `.kition` among them).
pub fn linked_workspace_path(document: &str, link: &str) -> Option<String> {
    if !is_link_path(link) {
        return None;
    }
    let mut parts: Vec<&str> = document
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    parts.pop();
    for segment in link.split('/') {
        match segment {
            "" | "." => return None,
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    if !is_carried_file(parts.last()?) || parts.iter().any(|part| part.starts_with('.')) {
        return None;
    }
    Some(parts.join("/"))
}

/// Media another application makes that a document links, beside those Kition shows itself.
const LINKED_MEDIA: &[&str] = &[
    "3gp", "aac", "ac3", "aif", "aifc", "aiff", "avi", "avif", "bmp", "caf", "cube", "exr", "flac",
    "hdr", "heic", "heif", "m2ts", "m4v", "mka", "mkv", "mpeg", "mpg", "mts", "mxf", "oga", "ogg",
    "ogv", "opus", "srt", "tif", "tiff", "ts", "vtt", "webm", "wma", "wmv",
];

/// Whether a package carries a linked file named `name`: media, or a document Kition or a kit
/// opens. Never a hidden file, and never a text file (`tasks.json`, `AGENTS.md`, `page.html`): what
/// a document shows is none, and other programs read those as their settings and instructions.
fn is_carried_file(name: &str) -> bool {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    !name.starts_with('.')
        && (LINKED_MEDIA.contains(&extension.as_str())
            || (formats::is_supported(name) && !formats::is_text(name)))
}

/// Whether `link` is a document-relative path (HC-P2): not absolute, no drive or scheme, no
/// backslash, no empty or `.` segment (`..` segments may climb to a sibling folder).
fn is_link_path(link: &str) -> bool {
    !link.is_empty()
        && !link.starts_with('/')
        && !link.contains(['\\', '\0', ':'])
        && link
            .split('/')
            .all(|segment| !segment.is_empty() && segment != ".")
}

/// The workspace files the document `document` (workspace-relative) links, read for its package:
/// those found, and the links left out: they name no readable file of the workspace, or one too many
/// or too large for a copy.
pub fn linked_files(
    root: &Path,
    document: &str,
    links: &[String],
) -> io::Result<(Vec<LinkedFile>, Vec<String>)> {
    linked_files_within(root, document, links, MAX_LINKED_BYTES)
}

fn linked_files_within(
    root: &Path,
    document: &str,
    links: &[String],
    mut room: u64,
) -> io::Result<(Vec<LinkedFile>, Vec<String>)> {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    let mut seen = BTreeSet::new();
    for link in links {
        if !seen.insert(link.clone()) {
            continue;
        }
        if found.len() == MAX_LINKED {
            missing.push(link.clone());
            continue;
        }
        let Some(path) = linked_workspace_path(document, link) else {
            missing.push(link.clone());
            continue;
        };
        let read = super::files::resolve_safe(root, &path, false, false).and_then(|resolved| {
            let meta = std::fs::metadata(&resolved.absolute)?;
            if !meta.is_file() || meta.len() > MAX_ENTRY.min(room) {
                return Err(invalid("not a file a package carries"));
            }
            std::fs::read(&resolved.absolute)
        });
        match read {
            Ok(bytes) => {
                room = room.saturating_sub(bytes.len() as u64);
                found.push(LinkedFile {
                    path: link.clone(),
                    bytes,
                });
            }
            Err(_) => missing.push(link.clone()),
        }
    }
    Ok((found, missing))
}

/// Writes the linked files an unpacked package carried beside its document, now at the workspace
/// path `document`: each where its link names it, unless a file is there already (that one is
/// kept) or the link leaves the workspace. Answers the workspace paths written.
pub fn write_linked(root: &Path, document: &str, linked: &[LinkedFile]) -> io::Result<Vec<String>> {
    let mut written = Vec::new();
    for file in linked {
        let Some(path) = linked_workspace_path(document, &file.path) else {
            continue;
        };
        let Ok(resolved) = super::files::resolve_safe(root, &path, false, true) else {
            continue;
        };
        if resolved.absolute.exists() {
            continue;
        }
        match create_atomically(&resolved.absolute, &mut file.bytes.as_slice()) {
            Ok(()) => written.push(path),
            // Another program made a file there meanwhile: that one stays.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(written)
}

/// Writes the linked files that [`write_linked`] had to leave, because another file has their place
/// or it is above the workspace, into `<document's name> files/` beside the document: the package
/// may be the only copy of them, and its document replaces it. Answers the workspace paths, with
/// the ones a try before this one wrote. A file no package may carry is left out
/// ([`holds_more`]).
pub fn write_aside(root: &Path, document: &str, linked: &[LinkedFile]) -> io::Result<Vec<String>> {
    let mut written = Vec::new();
    for file in linked {
        let Some(name) = file
            .path
            .rsplit('/')
            .next()
            .filter(|name| is_carried_file(name))
        else {
            continue;
        };
        if let Some(place) = linked_workspace_path(document, &file.path)
            && let Ok(resolved) = super::files::resolve_safe(root, &place, false, false)
            && holds(&resolved.absolute, &file.bytes)
        {
            continue;
        }
        written.push(write_beside(root, document, name, &file.bytes)?);
    }
    Ok(written)
}

/// Whether a package carried a file that stays inside it: one no package may carry now, which an
/// older Kition packed.
pub fn holds_more(linked: &[LinkedFile]) -> bool {
    !linked
        .iter()
        .all(|file| file.path.rsplit('/').next().is_some_and(is_carried_file))
}

/// Keeps `package`, a package that [`holds_more`] than was written of it, as `<document>.zip` where
/// [`write_aside`] writes: its document may be about to replace it. Answers the workspace path.
pub fn keep_package(root: &Path, document: &str, package: &[u8]) -> io::Result<String> {
    let name = document.rsplit('/').next().unwrap_or(document);
    write_beside(root, document, &format!("{name}.zip"), package)
}

/// Writes `bytes` as `name` into `<document's name> files/` beside the document, under the next
/// free name when another file has it. Answers the workspace path, also of a file there that is
/// `bytes` already.
fn write_beside(root: &Path, document: &str, name: &str, bytes: &[u8]) -> io::Result<String> {
    let (folder, document) = document.rsplit_once('/').unwrap_or(("", document));
    let stem = document.rsplit_once('.').map_or(document, |(stem, _)| stem);
    let beside = if folder.is_empty() {
        format!("{stem} files")
    } else {
        format!("{folder}/{stem} files")
    };
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut number = 1;
    loop {
        let path = match number {
            1 => format!("{beside}/{name}"),
            _ => format!("{beside}/{stem} {number}.{extension}"),
        };
        number += 1;
        let resolved = super::files::resolve_safe(root, &path, false, true)?;
        if !resolved.absolute.exists() {
            match create_atomically(&resolved.absolute, &mut &*bytes) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        } else if holds(&resolved.absolute, bytes) {
            return Ok(path);
        }
    }
}

/// Whether the file at `path` is `bytes`.
fn holds(path: &Path, bytes: &[u8]) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == bytes.len() as u64)
        && fs::read(path).is_ok_and(|held| held == bytes)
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
    /// The workspace files the document links (`linked_files`), carried with it.
    pub linked: &'a [LinkedFile],
    /// The comments part to carry (`Carried::comments`: a `home` part).
    pub comments: Option<&'a [u8]>,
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
/// attachments itself, so its copy is the file, byte for byte, under its name,
/// unless it has comments that live only in Kition (a `home` part): then it is
/// packed as `<file>.zip`, a name no other application mistakes for the file.
/// No copy carries the version history (see the module).
pub fn send_copy(root: &Path, request: &PackRequest<'_>) -> io::Result<Packed> {
    if request.text || formats::is_native(request.file_name) {
        return pack(root, request);
    }
    if request.comments.is_some() {
        let mut packed = pack(root, request)?;
        packed.name = format!("{}.zip", packed.name);
        return Ok(packed);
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
        if let Some(comments) = request.comments {
            add(COMMENTS, comments, false)?;
        }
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
        let mut linked = Vec::new();
        for (index, file) in request.linked.iter().enumerate() {
            let name = entry_name(&file.path)?;
            linked.push((format!("{LINKED_DIR}{index}/{name}"), file));
        }
        let mut manifest = json!({ "format": FORMAT, "kit": request.kit, "document": document });
        if !linked.is_empty() {
            manifest["linked"] = Value::Array(
                linked
                    .iter()
                    .map(|(entry, file)| json!({ "entry": entry, "path": file.path }))
                    .collect(),
            );
        }
        let manifest = manifest_bytes(&manifest)?;
        if manifest.len() as u64 > MAX_MANIFEST {
            return Err(invalid("the document links too many files for one copy"));
        }
        add(MANIFEST, &manifest, false)?;
        add(
            &document,
            request.document,
            request.document.starts_with(ZIP_SIGNATURE),
        )?;
        if let Some(comments) = request.comments {
            add(COMMENTS, comments, false)?;
        }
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
        // A linked file (a video, a sound) is stored: it is compressed already, or large.
        for (entry, file) in &linked {
            add(entry, &file.bytes, true)?;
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
    /// The workspace files the document links that the package carried, to write beside it
    /// (`write_linked`).
    pub linked: Vec<LinkedFile>,
    /// The comments part the package carried (checked), for the new document's data entry
    /// (`receive_data`).
    pub comments: Option<Vec<u8>>,
    /// The version history the package carried, for the new document's data entry
    /// (`receive_data`).
    pub history: Option<ReceivedHistory>,
}

/// A version history a package carried: the sender's `history.json` and the snapshots its
/// checkpoints name that the package holds, each hashing to its name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReceivedHistory {
    pub history: Vec<u8>,
    pub states: BTreeMap<String, Vec<u8>>,
}

/// Whether `bytes` start as a ZIP does (a cheap first test before `unpack`).
pub fn looks_like_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(ZIP_SIGNATURE)
}

/// Whether the ZIP in `file` names itself a Kition package, read from its directory alone: a large
/// document that is a ZIP of its own (`.pptx`, `.docx`) is never read whole to find out.
pub fn names_a_package(file: &fs::File) -> bool {
    ZipArchive::new(io::BufReader::new(file))
        .is_ok_and(|archive| archive.index_for_name(MANIFEST).is_some())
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
    // The size it says is what `check_unpacked_size` counted: it holds, or the package is refused.
    let size = entry.size();
    let mut bytes = Vec::new();
    entry.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > size {
        return Err(invalid(format!(
            "the package's {name} is larger than it says"
        )));
    }
    Ok(Some(bytes))
}

/// Refuses a package that unpacks to far more than its own size: a few megabytes made to fill the
/// memory. What a document holds is compressed already, or text, which never shrinks that much.
fn check_unpacked_size(archive: &mut ZipArchive<Cursor<&[u8]>>, packed: usize) -> io::Result<()> {
    let mut unpacked = 0_u64;
    for index in 0..archive.len() {
        unpacked = unpacked.saturating_add(archive.by_index_raw(index).map_err(zip_error)?.size());
    }
    if unpacked > MAX_UNPACKED.saturating_add((packed as u64).saturating_mul(MAX_RATIO)) {
        return Err(invalid("the package unpacks to far more than its size"));
    }
    Ok(())
}

/// The package's manifest, or `None` when `bytes` are no Kition package (any
/// other file, a ZIP included): one naming `kition-package/2`, or the older
/// `kition-package/1`.
fn manifest(archive: &mut ZipArchive<Cursor<&[u8]>>) -> io::Result<Option<Value>> {
    let Some(raw) = read_entry(archive, MANIFEST, MAX_MANIFEST)? else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(None);
    };
    let format = value.get("format").and_then(Value::as_str);
    Ok(matches!(format, Some(FORMAT | FORMAT_1)).then_some(value))
}

/// The comments part a `kition-package/2` carries, checked as the document store checks one
/// (`kition-comments/1`); a part that does not read refuses the package, since it may be the only
/// copy of the comments. A `kition-package/1` carries none.
fn package_comments(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    manifest: &Value,
) -> io::Result<Option<Vec<u8>>> {
    if manifest.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Ok(None);
    }
    let Some(bytes) = read_entry(archive, COMMENTS, comments_part::PART_LIMIT as u64)? else {
        return Ok(None);
    };
    comments_part::parse(&bytes)
        .map_err(|why| invalid(format!("the package's {COMMENTS} does not read: {why}")))?;
    Ok(Some(bytes))
}

/// The version history a `kition-package/2` carries (`history/`), with the snapshots its
/// checkpoints name; a snapshot missing or not hashing to its name is left out (its checkpoint
/// then is too, `DocumentStore::receive_history`). The history is checked when it is received.
fn package_history(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    manifest: &Value,
) -> io::Result<Option<ReceivedHistory>> {
    if manifest.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Ok(None);
    }
    let Some(history) = read_entry(archive, HISTORY, MAX_HISTORY)? else {
        return Ok(None);
    };
    let named: BTreeSet<String> = serde_json::from_slice::<Value>(&history)
        .ok()
        .and_then(|value| value.get("checkpoints").and_then(Value::as_array).cloned())
        .into_iter()
        .flatten()
        .filter_map(|checkpoint| checkpoint.get("state")?.as_str().map(str::to_owned))
        .filter(|hash| is_hash(hash))
        .collect();
    let mut states = BTreeMap::new();
    for hash in named {
        if let Some(bytes) = read_entry(archive, &format!("{HISTORY_STATES}{hash}"), MAX_ENTRY)?
            && sha256_hex(&bytes) == hash
        {
            states.insert(hash, bytes);
        }
    }
    Ok(Some(ReceivedHistory { history, states }))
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
    check_unpacked_size(&mut archive, bytes.len())?;
    let text = manifest.get("assets").and_then(Value::as_str) == Some(TEXT_ASSETS_DIR);
    let (entry, file_name) = document_entry(&manifest, text)?;
    let Some(mut document) = read_entry(&mut archive, &entry, MAX_ENTRY)? else {
        return Err(invalid("the package's document is missing"));
    };
    let comments = package_comments(&mut archive, &manifest)?;
    let history = package_history(&mut archive, &manifest)?;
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
            None => read_entry(&mut archive, &format!("{name}.json"), MAX_RECORD)?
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
    let mut linked = Vec::new();
    if !text {
        for record in manifest
            .get("linked")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LINKED)
        {
            let (Some(entry), Some(path)) = (
                record.get("entry").and_then(Value::as_str),
                record.get("path").and_then(Value::as_str),
            ) else {
                continue;
            };
            if !entry.starts_with(LINKED_DIR) || !is_link_path(path) {
                continue;
            }
            if let Some(bytes) = read_entry(&mut archive, entry, MAX_ENTRY)? {
                linked.push(LinkedFile {
                    path: path.to_owned(),
                    bytes,
                });
            }
        }
    }
    Ok(Some(Unpacked {
        linked,
        comments,
        history,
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

/// How many times `bind_entry` retries binding the path when another writer changed the
/// index meanwhile.
const INDEX_ATTEMPTS: usize = 8;

/// Gives the unpacked document at the workspace path `path` (edited by `kit`) a data entry of its
/// own holding what its package carried ([`receive_entry`]), and binds `path` to it ([`bind_entry`]).
/// Answers the file id. Fails with `DOCUMENT_STORE_READ_ONLY`, writing nothing, when another
/// Kition writes the store: call it before the document is written.
pub fn receive_data(
    root: &Path,
    access: Access,
    path: &str,
    kit: &str,
    comments: Option<&[u8]>,
    history: Option<&ReceivedHistory>,
) -> io::Result<String> {
    let file_id = receive_entry(root, access, path, kit, comments, history)?;
    bind_entry(root, access, path, &file_id)?;
    Ok(file_id)
}

/// Makes a data entry holding the comments part and the version history a package carried, for the
/// document that is, or will be, at the workspace path `path`: a new file id, since it is a new
/// document. The entry has no KDM state yet: its snapshot and blobs are empty and its `fileStamp`
/// names no file, so the kit opens the file alone and then brings the threads in from the part
/// (Kit UI protocol UI-R8: for a `home` part the part wins, and every thread is made again from
/// it); its first save writes the real state. The history is optional: one that cannot be kept is
/// left out, and said, not a reason to refuse the document. Nobody reads the entry before
/// [`bind_entry`].
pub fn receive_entry(
    root: &Path,
    access: Access,
    path: &str,
    kit: &str,
    comments: Option<&[u8]>,
    history: Option<&ReceivedHistory>,
) -> io::Result<String> {
    let file_id = uuid::Uuid::new_v4().to_string();
    let store = DocumentStore::new(root);
    write_received(&store, access, &file_id, path, kit, comments, None)?;
    if let Some(history) = history {
        match store.receive_history(access, &file_id, &history.history, &history.states) {
            Ok(kept) => eprintln!("document data: {path} came with {kept} checkpoints"),
            Err(error) => {
                eprintln!(
                    "document data: the version history {path} came with is left out: {error}"
                );
            }
        }
    }
    Ok(file_id)
}

/// Writes the entry `file_id` of [`receive_entry`] for the document at `path`, whose file the store
/// then knows by its content; with `expected`, only while nobody else wrote it. Its history stays.
pub fn write_received(
    store: &DocumentStore,
    access: Access,
    file_id: &str,
    path: &str,
    kit: &str,
    comments: Option<&[u8]>,
    expected: Option<Generation>,
) -> io::Result<()> {
    let meta = json!({ "fileId": file_id, "kit": kit, "path": path, "fileStamp": "" });
    let write = Write {
        meta: &meta,
        snapshot: &[],
        version: "",
        blobs: Some(&[]),
        comments,
    };
    let save = Save {
        write,
        checkpoint: None,
        expected,
        file: None,
    };
    store.write_entry(access, file_id, save).map(|_| ())
}

/// Binds `path` to the data entry `file_id` in the index; a binding `path` had is replaced.
pub fn bind_entry(root: &Path, access: Access, path: &str, file_id: &str) -> io::Result<()> {
    bind_when(root, access, path, file_id, |_| true).map(|_| ())
}

/// [`bind_entry`], unless the binding of `path` is no more `before`: the document got data of its own
/// since, and keeps it. Answers whether `file_id` is bound.
pub fn bind_unchanged(
    root: &Path,
    access: Access,
    path: &str,
    file_id: &str,
    before: Option<&String>,
) -> io::Result<bool> {
    bind_when(root, access, path, file_id, |now| now == before)
}

fn bind_when(
    root: &Path,
    access: Access,
    path: &str,
    file_id: &str,
    may: impl Fn(Option<&String>) -> bool,
) -> io::Result<bool> {
    let store = DocumentStore::new(root);
    for _ in 0..INDEX_ATTEMPTS {
        let index = store.read_index()?;
        let mut entries = index.entries;
        if !may(entries.get(path)) {
            return Ok(false);
        }
        entries.insert(path.to_owned(), file_id.to_owned());
        match docstore::write_index(root, access, &entries, index.version.as_deref()) {
            Ok(_) => return Ok(true),
            Err(error) if error.to_string().contains(INDEX_CONFLICT) => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(INDEX_CONFLICT))
}

#[cfg(test)]
mod tests;
