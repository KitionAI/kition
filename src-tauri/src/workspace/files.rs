//! Workspace file operations behind the document tree: listing, reading,
//! saving, creating, moving, deleting, and importing files.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{Value, json};

use super::formats;
use super::guarded::SAVE_CONFLICT;
use super::safety::{
    assert_safe, create_atomically, invalid, join_relative, normalize_relative, write_atomically,
};
use crate::request::Request;
use crate::transfers::{Received, take_upload};
use kition_document_store::Access;

pub const WORKSPACE_CHANGED: &str = "DESIGN_WORKSPACE_CHANGED";
/// The largest file a page may send as base64 content. A file named by its path, or sent as an
/// upload (`crate::transfers`), has no limit.
const MAX_IMPORT_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// A path resolved against the workspace root.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub relative: String,
    pub absolute: PathBuf,
}

#[derive(Clone, Debug, Serialize)]
pub struct DocumentResponse {
    pub path: String,
    pub name: String,
    pub content: String,
    pub format: String,
    pub updated_at: String,
    pub size: u64,
    pub mtime_ms: f64,
}

pub fn resolve(root: &Path, raw: &str, allow_root: bool) -> io::Result<Resolved> {
    let relative = normalize_relative(raw, allow_root)?;
    Ok(Resolved {
        absolute: join_relative(root, &relative),
        relative,
    })
}

pub fn resolve_safe(
    root: &Path,
    raw: &str,
    allow_root: bool,
    allow_missing: bool,
) -> io::Result<Resolved> {
    let resolved = resolve(root, raw, allow_root)?;
    assert_safe(root, &resolved.absolute, allow_missing)?;
    Ok(resolved)
}

/// Rejects writes meant for a workspace the user has since switched away from.
pub fn check_expected_root(root: &Path, request: &Request) -> io::Result<()> {
    match request.string("expected_root") {
        Some(expected) if Path::new(&expected) != root => Err(invalid(WORKSPACE_CHANGED)),
        _ => Ok(()),
    }
}

/// Makes the workspace folder if it is missing.
pub fn ensure_initialized(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)
}

pub fn iso_time(time: SystemTime) -> String {
    DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn mtime_ms(metadata: &fs::Metadata) -> f64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or_default()
}

fn updated_at(metadata: &fs::Metadata) -> String {
    metadata.modified().map(iso_time).unwrap_or_default()
}

/// Compares names the way the tree has always been ordered: case-insensitive
/// first, then by the exact name.
fn compare_names(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| right.cmp(left))
}

pub fn read_tree(root: &Path, parent: &str) -> io::Result<Vec<Value>> {
    let resolved = resolve_safe(root, parent, true, false)?;
    let entries = fs::read_dir(&resolved.absolute)?;
    Ok(read_entries(entries, &resolved.relative))
}

/// The items of the folder `parent` (workspace-relative). A folder of it that does not open (another
/// account's, a system's, one the person did not allow Kition to read) is listed empty, and an entry
/// that went or does not read is left out: neither keeps the rest of the workspace from opening.
fn read_entries(entries: fs::ReadDir, parent: &str) -> Vec<Value> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let (Ok(file_type), Ok(metadata)) = (entry.file_type(), entry.metadata()) else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let relative = join_relative_path(parent, &name);
        if file_type.is_dir() {
            let children = match fs::read_dir(entry.path()) {
                Ok(entries) => read_entries(entries, &relative),
                Err(error) => {
                    eprintln!("workspace: the folder {relative} does not open: {error}");
                    Vec::new()
                }
            };
            folders.push((
                name.clone(),
                json!({
                    "type": "folder",
                    "path": relative,
                    "name": name,
                    "updated_at": updated_at(&metadata),
                    "children": children,
                }),
            ));
        } else if file_type.is_file() && formats::is_supported(&name) {
            files.push((
                name.clone(),
                json!({
                    "type": "file",
                    "path": relative,
                    "name": name,
                    "format": formats::infer_format(&relative),
                    "size": metadata.len(),
                    "updated_at": updated_at(&metadata),
                }),
            ));
        }
    }
    folders.sort_by(|left, right| compare_names(&left.0, &right.0));
    files.sort_by(|left, right| compare_names(&left.0, &right.0));
    folders
        .into_iter()
        .chain(files)
        .map(|item| item.1)
        .collect()
}

/// Whether the folder holds something [`read_tree`] does not show (source code, an archive, a
/// repository), so that it is not an empty one: what Kition and the systems leave in a folder does
/// not count.
fn holds_more(root: &Path) -> io::Result<bool> {
    const LEFT: [&str; 5] = [
        ".kition",
        ".DS_Store",
        ".localized",
        "desktop.ini",
        "Thumbs.db",
    ];
    Ok(fs::read_dir(root)?.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        !LEFT.contains(&name.as_str()) && !name.starts_with("._")
    }))
}

pub fn list(root: &Path) -> io::Result<Value> {
    ensure_initialized(root)?;
    let items = read_tree(root, "")?;
    let unlisted = items.is_empty() && holds_more(root)?;
    Ok(json!({
        "root_path": root.to_string_lossy(),
        "items": items,
        "unlisted": unlisted,
    }))
}

pub fn list_with(root: &Path, key: &str, value: &str) -> io::Result<Value> {
    let mut response = list(root)?;
    if let Some(object) = response.as_object_mut() {
        object.insert(key.to_owned(), Value::String(value.to_owned()));
    }
    Ok(response)
}

fn file_name(relative: &str) -> String {
    relative.rsplit('/').next().unwrap_or_default().to_owned()
}

pub fn document_response(relative: &str, absolute: &Path) -> io::Result<DocumentResponse> {
    let metadata = fs::metadata(absolute)?;
    let content = if formats::is_text(relative) {
        fs::read_to_string(absolute)?
    } else {
        String::new()
    };
    Ok(DocumentResponse {
        path: relative.to_owned(),
        name: file_name(relative),
        content,
        format: formats::infer_format(relative),
        updated_at: updated_at(&metadata),
        size: metadata.len(),
        mtime_ms: mtime_ms(&metadata),
    })
}

pub fn read_document(root: &Path, request: &Request) -> io::Result<DocumentResponse> {
    ensure_initialized(root)?;
    check_expected_root(root, request)?;
    let resolved = resolve_safe(root, &request.str("path"), false, false)?;
    if !formats::is_text(&resolved.relative) {
        return Err(invalid("this workspace file is not text-editable"));
    }
    document_response(&resolved.relative, &resolved.absolute)
}

/// Resolves a document the renderer wants to save.
pub fn writable_document(root: &Path, request: &Request) -> io::Result<Resolved> {
    ensure_initialized(root)?;
    check_expected_root(root, request)?;
    let resolved = resolve_safe(root, &request.str("path"), false, true)?;
    if !formats::is_editable(&resolved.relative) {
        return Err(invalid(
            "only editable workspace documents can be saved as text",
        ));
    }
    Ok(resolved)
}

pub fn write_document(resolved: &Resolved, content: &str) -> io::Result<DocumentResponse> {
    write_atomically(&resolved.absolute, content.as_bytes())?;
    document_response(&resolved.relative, &resolved.absolute)
}

/// [`write_document`] of a file that is not there: one made meanwhile is left as it is
/// ([`SAVE_CONFLICT`]).
pub fn write_missing_document(resolved: &Resolved, content: &str) -> io::Result<DocumentResponse> {
    create_atomically(&resolved.absolute, &mut content.as_bytes()).map_err(|error| match error
        .kind()
    {
        io::ErrorKind::AlreadyExists => io::Error::other(SAVE_CONFLICT),
        _ => error,
    })?;
    document_response(&resolved.relative, &resolved.absolute)
}

fn sanitize_base(value: &str, fallback: &str) -> String {
    let replaced: String = value
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (ch as u32) < 0x20
            {
                '-'
            } else {
                ch
            }
        })
        .collect();
    let collapsed = collapse_whitespace(&replaced);
    let without_dots = collapsed.trim_start_matches('.');
    let limited: String = without_dots.chars().take(80).collect();
    let trimmed = limited.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn collapse_whitespace(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut in_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() {
            if !in_space {
                output.push(' ');
            }
            in_space = true;
        } else {
            output.push(ch);
            in_space = false;
        }
    }
    output
}

/// A Markdown document's file name for `title` (other files are made by their kits).
pub fn sanitize_document_filename(title: &str) -> String {
    let fallback = "Untitled note";
    let title = if title.is_empty() { fallback } else { title };
    let base = sanitize_base(title, fallback);
    if base.to_lowercase().ends_with(".md") {
        return format!("{}.md", &base[..base.len() - 3]);
    }
    format!("{base}.md")
}

/// Node's `path.extname`: the last dot in the final segment, ignoring a
/// leading dot.
pub fn extname(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    match base.rfind('.') {
        Some(index) if index > 0 => &base[index..],
        _ => "",
    }
}

/// Node's `path.basename(name, ext)`.
pub fn basename_without<'a>(name: &'a str, extension: &str) -> &'a str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    if !extension.is_empty() && base != extension && base.ends_with(extension) {
        &base[..base.len() - extension.len()]
    } else {
        base
    }
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// A filename that collides with neither a file nor the document's
/// same-named child folder.
pub fn unique_document_target(folder: &Path, requested: &str) -> io::Result<String> {
    let extension = match extname(requested) {
        "" => ".md",
        other => other,
    };
    let stem = basename_without(requested, extension).to_owned();
    let mut candidate = requested.to_owned();
    let mut index = 2;
    loop {
        let candidate_stem = basename_without(&candidate, extension).to_owned();
        if exists(&folder.join(&candidate))? || exists(&folder.join(&candidate_stem))? {
            candidate = format!("{stem} {index}{extension}");
            index += 1;
            continue;
        }
        return Ok(candidate);
    }
}

pub fn unique_folder_target(parent: &Path, requested: &str) -> io::Result<String> {
    let base = sanitize_base(requested, "Untitled");
    let mut candidate = base.clone();
    let mut index = 2;
    while exists(&parent.join(&candidate))? {
        candidate = format!("{base} {index}");
        index += 1;
    }
    Ok(candidate)
}

fn unique_imported_target(folder: &Path, requested: &str) -> io::Result<String> {
    let extension = extname(requested).to_owned();
    let stem = basename_without(requested, &extension).to_owned();
    let mut candidate = requested.to_owned();
    let mut index = 2;
    while exists(&folder.join(&candidate))? {
        candidate = format!("{stem} {index}{extension}");
        index += 1;
    }
    Ok(candidate)
}

fn join_relative_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn parent_relative(relative: &str) -> String {
    match relative.rfind('/') {
        Some(index) => relative[..index].to_owned(),
        None => String::new(),
    }
}

pub fn create_document(root: &Path, request: &Request) -> io::Result<DocumentResponse> {
    ensure_initialized(root)?;
    let folder = normalize_relative(&request.str("folder"), true)?;
    let folder_resolved = resolve_safe(root, &folder, true, true)?;
    fs::create_dir_all(&folder_resolved.absolute)?;
    assert_safe(root, &folder_resolved.absolute, false)?;

    let filename = unique_document_target(
        &folder_resolved.absolute,
        &sanitize_document_filename(&request.str("title")),
    )?;
    let relative = join_relative_path(&folder, &filename);
    let absolute = folder_resolved.absolute.join(&filename);
    assert_safe(root, &absolute, true)?;
    write_atomically(&absolute, b"")?;
    document_response(&relative, &absolute)
}

pub fn create_folder(root: &Path, request: &Request) -> io::Result<Value> {
    ensure_initialized(root)?;
    let parent = normalize_relative(&request.str("parent_folder"), true)?;
    let parent_resolved = resolve_safe(root, &parent, true, false)?;
    fs::create_dir_all(&parent_resolved.absolute)?;
    let requested = request.trimmed("name");
    let requested = if requested.is_empty() {
        "Untitled folder".to_owned()
    } else {
        requested
    };
    let name = unique_folder_target(&parent_resolved.absolute, &requested)?;
    let relative = join_relative_path(&parent, &name);
    let absolute = parent_resolved.absolute.join(&name);
    assert_safe(root, &absolute, true)?;
    fs::create_dir_all(&absolute)?;
    assert_safe(root, &absolute, false)?;
    list_with(root, "created_path", &relative)
}

pub fn move_document(root: &Path, request: &Request) -> io::Result<DocumentResponse> {
    ensure_initialized(root)?;
    let source = resolve_safe(root, &request.str("path"), false, false)?;
    let metadata = fs::metadata(&source.absolute)?;
    if !metadata.is_file() {
        return Err(invalid("only workspace files can be moved"));
    }
    let source_parent = parent_relative(&source.relative);
    let target_folder = if request.has("target_folder") {
        normalize_relative(&request.str("target_folder"), true)?
    } else {
        source_parent.clone()
    };
    let source_name = file_name(&source.relative);
    // A new name without an extension keeps the file's own.
    let requested = match request.trimmed("target_name") {
        name if !name.is_empty() && extname(&name).is_empty() => {
            format!("{name}{}", extname(&source_name))
        }
        name => name,
    };
    if target_folder == source_parent && (requested.is_empty() || requested == source_name) {
        return document_response(&source.relative, &source.absolute);
    }

    let target_folder_resolved = resolve_safe(root, &target_folder, true, false)?;
    fs::create_dir_all(&target_folder_resolved.absolute)?;
    let filename = unique_document_target(
        &target_folder_resolved.absolute,
        if requested.is_empty() {
            &source_name
        } else {
            &requested
        },
    )?;
    let target_relative = join_relative_path(&target_folder, &filename);
    let target_absolute = target_folder_resolved.absolute.join(&filename);

    let source_stem = basename_without(&source.relative, extname(&source.relative)).to_owned();
    let target_stem = basename_without(&filename, extname(&filename)).to_owned();
    let source_child = resolve_safe(
        root,
        &join_relative_path(&source_parent, &source_stem),
        true,
        true,
    )?;
    let target_child = resolve_safe(
        root,
        &join_relative_path(&target_folder, &target_stem),
        true,
        true,
    )?;
    assert_safe(root, &target_absolute, true)?;
    fs::rename(&source.absolute, &target_absolute)?;

    if source_child.absolute != target_child.absolute
        && has_child_pages(&source.relative)
        && has_child_pages(&target_relative)
    {
        match fs::metadata(&source_child.absolute) {
            Ok(child) if child.is_dir() && has_its_name(&source_child.absolute) => {
                fs::rename(&source_child.absolute, &target_child.absolute)?
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    document_response(&target_relative, &target_absolute)
}

pub fn move_folder(root: &Path, request: &Request) -> io::Result<Value> {
    ensure_initialized(root)?;
    let source = resolve_safe(root, &request.str("path"), true, false)?;
    if source.relative.is_empty() {
        return Err(invalid("root folder cannot be moved"));
    }
    if !fs::metadata(&source.absolute)?.is_dir() {
        return Err(invalid("only workspace folders can be moved"));
    }
    let source_parent = parent_relative(&source.relative);
    let source_name = file_name(&source.relative);
    let target_folder = if request.has("target_folder") {
        normalize_relative(&request.str("target_folder"), true)?
    } else {
        source_parent.clone()
    };
    let requested = match request.trimmed("target_name") {
        name if name.is_empty() => source_name.clone(),
        name => name,
    };
    let target_relative = join_relative_path(&target_folder, &requested);
    if target_relative == source.relative
        || target_relative.starts_with(&format!("{}/", source.relative))
    {
        return Err(invalid("folder cannot be moved into itself"));
    }
    let target_folder_resolved = resolve_safe(root, &target_folder, true, false)?;
    fs::create_dir_all(&target_folder_resolved.absolute)?;
    let final_name = if target_folder == source_parent && requested == source_name {
        source_name
    } else {
        unique_folder_target(&target_folder_resolved.absolute, &requested)?
    };
    let final_relative = join_relative_path(&target_folder, &final_name);
    let final_absolute = target_folder_resolved.absolute.join(&final_name);
    assert_safe(root, &final_absolute, true)?;
    if final_relative == source.relative {
        return list_with(root, "moved_path", &source.relative);
    }
    fs::rename(&source.absolute, &final_absolute)?;
    list_with(root, "moved_path", &final_relative)
}

/// Whether the document at `path` can have child pages, in the folder named as it. A file no Kition opens
/// any more has none: `Brand/` beside `Brand.ai` is a folder of its own, as the tree shows it and as
/// the document index takes it (`childFolderPath` in `src/lib/documentIndex.ts`).
fn has_child_pages(path: &str) -> bool {
    formats::infer_format(path) != "retired"
}

/// Whether the file at `path` is named so, letter case included: where the disk takes `report` for
/// `Report`, the folder `report/` is not the one of `Report.pdf` (the tree shows them apart).
fn has_its_name(path: &Path) -> bool {
    path.parent()
        .and_then(|parent| fs::read_dir(parent).ok())
        .is_some_and(|entries| {
            entries
                .flatten()
                .any(|entry| Some(entry.file_name().as_os_str()) == path.file_name())
        })
}

pub(super) fn trash(path: &Path) -> io::Result<()> {
    trash::delete(path).map_err(|error| io::Error::other(error.to_string()))
}

/// `{ files }`: how many files the workspace folder `path` holds, those the tree does not list (hidden
/// ones, kinds Kition does not open) included: what the person is told before the folder goes with
/// its document.
pub fn count_folder_files(root: &Path, request: &Request) -> io::Result<Value> {
    fn count(folder: &Path) -> io::Result<u64> {
        let mut files = 0;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            files += if entry.file_type()?.is_dir() {
                count(&entry.path())?
            } else {
                1
            };
        }
        Ok(files)
    }
    let folder = resolve_safe(root, &request.str("path"), false, false)?;
    Ok(json!({ "files": count(&folder.absolute)? }))
}

/// Moves the document `path` to the system Trash, and with `with_folder` the folder of its child pages
/// (named as it, without the extension), which the person was asked about; without, that folder stays.
pub fn delete_document(root: &Path, request: &Request) -> io::Result<Value> {
    ensure_initialized(root)?;
    let source = resolve_safe(root, &request.str("path"), false, false)?;
    let metadata = fs::metadata(&source.absolute)?;
    if !metadata.is_file() || !formats::is_supported(&source.relative) {
        return Err(invalid("only workspace files can be deleted"));
    }
    trash(&source.absolute)?;
    if let Some(folder) = child_folder(root, &source.relative, request)? {
        trash(&folder)?;
    }
    list(root)
}

/// The folder of the child pages of the document `path`, when `request` names it (`with_folder`).
fn child_folder(root: &Path, path: &str, request: &Request) -> io::Result<Option<PathBuf>> {
    if !request.bool("with_folder") || !has_child_pages(path) {
        return Ok(None);
    }
    let stem = basename_without(path, extname(path));
    let folder = join_relative_path(&parent_relative(path), stem);
    let child = resolve_safe(root, &folder, false, true)?;
    let is_folder = fs::symlink_metadata(&child.absolute).is_ok_and(|metadata| metadata.is_dir());
    Ok((is_folder && has_its_name(&child.absolute)).then_some(child.absolute))
}

pub fn delete_folder(root: &Path, request: &Request) -> io::Result<Value> {
    ensure_initialized(root)?;
    let source = resolve_safe(root, &request.str("path"), false, false)?;
    if source.relative.is_empty() {
        return Err(invalid("the workspace root cannot be deleted"));
    }
    if !fs::metadata(&source.absolute)?.is_dir() {
        return Err(invalid("only folders can be deleted here"));
    }
    trash(&source.absolute)?;
    list(root)
}

/// JavaScript's `encodeURIComponent`.
pub fn encode_uri_component(value: &str) -> String {
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(value, SET).to_string()
}

fn sanitize_imported_filename(filename: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let fallback = format!("imported-file-{now}");
    let raw = filename.trim();
    if raw.is_empty() {
        return fallback;
    }
    let extension = extname(raw);
    let stem: String = basename_without(raw, extension)
        .chars()
        .map(|ch| {
            if matches!(
                ch,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'
            ) {
                '-'
            } else {
                ch
            }
        })
        .collect();
    let stem = collapse_whitespace(&stem);
    let stem: String = stem.trim_start_matches('.').chars().take(80).collect();
    let stem = match stem.trim() {
        "" => fallback,
        other => other.to_owned(),
    };
    format!("{stem}{extension}")
}

/// Imports a file (`import_file_path`); `access` is the document store's, where a
/// package's comments part goes.
pub fn import_file(root: &Path, request: &Request, access: Access) -> io::Result<Value> {
    let Imported {
        path,
        aside,
        incomplete,
    } = import_file_path(root, request, access)?;
    let mut response = list_with(root, "imported_path", &path)?;
    if !aside.is_empty() {
        response["aside"] = json!(aside);
    }
    if incomplete {
        response["incomplete"] = json!(true);
    }
    Ok(response)
}

/// A file copied into the workspace.
#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    /// Its workspace path.
    pub path: String,
    /// The files a package's document links whose place was taken, in a folder beside it
    /// (`package::write_aside`), and the package itself when it holds more (`package::keep_package`).
    pub aside: Vec<String>,
    /// The comments and the version history a package carried did not become the document's: they
    /// are in the package alone.
    pub incomplete: bool,
}

/// Brings a copy someone sent (a Kition package) at `source`, outside the workspace, to the top of
/// the workspace, its document unpacked; `None` when the file is no package.
pub fn receive_copy(
    root: &Path,
    source: &Path,
    name: &str,
    access: Access,
) -> io::Result<Option<Imported>> {
    let mut file = fs::File::open(source)?;
    let mut signature = Vec::with_capacity(4);
    (&mut file).take(4).read_to_end(&mut signature)?;
    if !super::package::looks_like_zip(&signature) || !super::package::names_a_package(&file) {
        return Ok(None);
    }
    let request = Request::new(Some(json!({ "source_path": source, "filename": name })));
    import_file_path(root, &request, access).map(Some)
}

/// Copies a file into the workspace (a page's bytes, or a file a kit's picker chose outside it).
/// A package's comments part and version history become the imported document's
/// (`package::receive_entry`).
fn import_file_path(root: &Path, request: &Request, access: Access) -> io::Result<Imported> {
    ensure_initialized(root)?;
    check_expected_root(root, request)?;
    let folder = request.trimmed("folder");
    let mut requested = sanitize_imported_filename(&request.str("filename"));
    // A file on disk is copied as it is, whatever its size; only a Kition package is read into
    // memory.
    let mut source_file = None;
    let mut bytes = Vec::new();
    // Deleted when the import is done.
    let upload = match request.string("upload") {
        Some(token) => Some(take_upload(&token)?),
        None => None,
    };
    let source = upload
        .as_ref()
        .map(Received::path)
        .or_else(|| request.string("source_path").map(PathBuf::from));
    if let Some(source) = source {
        let metadata = fs::metadata(&source)?;
        if !metadata.is_file() {
            return Err(invalid("source is not a file"));
        }
        let mut file = fs::File::open(&source)?;
        let mut signature = Vec::with_capacity(4);
        (&mut file).take(4).read_to_end(&mut signature)?;
        if super::package::looks_like_zip(&signature) && super::package::names_a_package(&file) {
            bytes = fs::read(&source)?;
        } else {
            file.seek(SeekFrom::Start(0))?;
            source_file = Some(file);
        }
    } else if let Some(content) = request.string("base64_content") {
        bytes = BASE64
            .decode(content.trim())
            .map_err(|error| invalid(format!("invalid base64 content: {error}")))?;
        if bytes.len() as u64 > MAX_IMPORT_FILE_BYTES {
            return Err(invalid("file exceeds 50 MB import limit"));
        }
    } else {
        return Err(invalid("missing source_path, upload or base64_content"));
    }
    // A copy someone sent (a Kition package, a text document's `.zip` included) comes in
    // unpacked: its assets into the store, its document as the file.
    let mut linked = Vec::new();
    let mut received = None;
    let mut package = None;
    if source_file.is_none()
        && let Some(unpacked) = super::package::unpack(root, &bytes)?
    {
        requested = sanitize_imported_filename(&unpacked.file_name);
        let packed = std::mem::replace(&mut bytes, unpacked.document);
        linked = unpacked.linked;
        package = super::package::holds_more(&linked).then_some(packed);
        if unpacked.comments.is_some() || unpacked.history.is_some() {
            received = Some((unpacked.kit, unpacked.comments, unpacked.history));
        }
    }
    if !formats::is_supported(&requested) {
        return Err(invalid("unsupported workspace file type"));
    }
    let folder_resolved = if folder.is_empty() {
        resolve_safe(root, "", true, false)?
    } else {
        resolve_safe(root, &folder, true, true)?
    };
    fs::create_dir_all(&folder_resolved.absolute)?;
    assert_safe(root, &folder_resolved.absolute, false)?;
    let mut incomplete = false;
    let imported = loop {
        let filename = unique_imported_target(&folder_resolved.absolute, &requested)?;
        let target = folder_resolved.absolute.join(&filename);
        assert_safe(root, &target, true)?;
        let imported = join_relative_path(&folder, &filename);
        // The document's data first: when the store is another Kition's, nothing is written. It is
        // the document's once the name is: until then another import may take that.
        let entry = match &received {
            Some((kit, comments, history)) => Some(super::package::receive_entry(
                root,
                access,
                &imported,
                kit,
                comments.as_deref(),
                history.as_ref(),
            )?),
            None => None,
        };
        let created = match source_file.as_mut() {
            Some(file) => {
                file.seek(SeekFrom::Start(0))?;
                create_atomically(&target, file)
            }
            None => create_atomically(&target, &mut bytes.as_slice()),
        };
        match created {
            Ok(()) => {
                // The document is in its place, and another program may have saved it there already:
                // it stays, also when its data cannot be given to it.
                if let Some(entry) = entry
                    && let Err(error) = super::package::bind_entry(root, access, &imported, &entry)
                {
                    tracing::warn!(
                        "{imported} came in without its comments and version history: {error}"
                    );
                    incomplete = true;
                }
                break imported;
            }
            // Another program took the name while the file was copied: its file stays, and the
            // import takes the next one.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    };
    // The files a packed document links, where its links name them (existing ones kept), or in a
    // folder beside it.
    super::package::write_linked(root, &imported, &linked)?;
    let mut aside = super::package::write_aside(root, &imported, &linked)?;
    if let Some(package) = package {
        aside.push(super::package::keep_package(root, &imported, &package)?);
    }
    Ok(Imported {
        path: imported,
        aside,
        incomplete,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request(value: Value) -> Request {
        Request::new(Some(value))
    }

    /// `super::import_file` with a store this test writes.
    fn import_file(root: &Path, request: &Request) -> io::Result<Value> {
        super::import_file(root, request, Access::Writer)
    }

    fn import_file_path(root: &Path, request: &Request) -> io::Result<String> {
        super::import_file_path(root, request, Access::Writer).map(|imported| imported.path)
    }

    /// A document written where none was does not replace one made meanwhile.
    #[test]
    fn a_missing_document_is_written_only_where_none_is() {
        let (_dir, root) = workspace();
        let resolved = Resolved {
            relative: "Plan.md".to_owned(),
            absolute: root.join("Plan.md"),
        };
        write_missing_document(&resolved, "mine").unwrap_or_else(|err| panic!("{err}"));
        let refused = write_missing_document(&resolved, "mine again");
        assert_eq!(
            refused.err().map(|error| error.to_string()).as_deref(),
            Some(SAVE_CONFLICT)
        );
        assert_eq!(
            fs::read_to_string(&resolved.absolute).ok().as_deref(),
            Some("mine")
        );
    }

    /// A folder of files Kition does not show is not an empty one: no sample files go into it.
    #[test]
    fn a_folder_of_files_that_are_not_shown_says_so() {
        for (name, unlisted) in [
            (".DS_Store", false),
            ("._photo", false),
            ("main.go", true),
            (".git", true),
        ] {
            let (_dir, root) = workspace();
            let listed = |root: &Path| list(root).unwrap_or_else(|err| panic!("{err}"));
            assert_eq!(listed(&root)["unlisted"], json!(false));
            fs::write(root.join(name), "").unwrap_or_else(|err| panic!("{err}"));
            let answer = listed(&root);
            assert_eq!(answer["items"], json!([]), "{name}");
            assert_eq!(answer["unlisted"], json!(unlisted), "{name}");
        }
    }

    /// One folder that does not open hides itself, not the workspace.
    #[cfg(unix)]
    #[test]
    fn lists_a_workspace_with_a_folder_that_does_not_open() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = workspace();
        let private = root.join("private");
        fs::create_dir_all(&private).unwrap_or_else(|err| panic!("{err}"));
        fs::write(root.join("Plan.md"), "x").unwrap_or_else(|err| panic!("{err}"));
        let mode = |mode| {
            fs::set_permissions(&private, fs::Permissions::from_mode(mode))
                .unwrap_or_else(|err| panic!("{err}"));
        };
        mode(0o000);
        // Whoever runs as root opens it anyway.
        let closed = fs::read_dir(&private).is_err();
        let items = read_tree(&root, "");
        mode(0o755);
        let items = items.unwrap_or_else(|err| panic!("{err}"));
        let names: Vec<_> = items.iter().map(|item| item["name"].clone()).collect();
        assert_eq!(names, ["private", "Plan.md"]);
        assert!(!closed || items[0]["children"] == json!([]));
    }

    /// A name is what the disk says, spaces around it included: each path names its own file, and a
    /// folder named by spaces is not its parent again.
    #[cfg(unix)]
    #[test]
    fn names_with_spaces_around_them_are_their_own() {
        let (_dir, root) = workspace();
        fs::create_dir_all(root.join("  ")).unwrap_or_else(|err| panic!("{err}"));
        for (name, text) in [
            ("Plan.md", "one"),
            (" Plan.md", "two"),
            ("  /In.md", "three"),
        ] {
            fs::write(root.join(name), text).unwrap_or_else(|err| panic!("{err}"));
        }
        let items = read_tree(&root, "").unwrap_or_else(|err| panic!("{err}"));
        let folder = items
            .iter()
            .find(|item| item["type"] == "folder")
            .unwrap_or_else(|| panic!("no folder: {items:?}"));
        assert_eq!(folder["children"][0]["path"], "  /In.md");
        for (path, text) in [
            ("Plan.md", "one"),
            (" Plan.md", "two"),
            ("  /In.md", "three"),
        ] {
            let read = read_document(&root, &request(json!({ "path": path })));
            assert_eq!(read.map(|read| read.content).ok().as_deref(), Some(text));
        }
    }

    /// A document goes to the Trash alone unless the person was told of the folder named as it, with
    /// every file it holds, and only the folder with exactly its name is that one.
    #[test]
    fn a_document_s_folder_goes_with_it_only_when_asked() {
        let (_dir, root) = workspace();
        fs::create_dir_all(root.join("Report/raw")).unwrap_or_else(|err| panic!("{err}"));
        fs::create_dir_all(root.join("notes")).unwrap_or_else(|err| panic!("{err}"));
        for name in [
            "Report.pdf",
            "Notes.md",
            "Report/archive.zip",
            "Report/raw/.hidden",
        ] {
            fs::write(root.join(name), "x").unwrap_or_else(|err| panic!("{err}"));
        }
        let folder = |path: &str, request_value: Value| {
            child_folder(&root, path, &request(request_value)).unwrap_or_else(|err| panic!("{err}"))
        };
        assert_eq!(folder("Report.pdf", json!({})), None);
        assert_eq!(
            folder("Report.pdf", json!({ "with_folder": true })),
            Some(root.join("Report"))
        );
        assert_eq!(folder("Notes.md", json!({ "with_folder": true })), None);
        let count = count_folder_files(&root, &request(json!({ "path": "Report" })));
        assert_eq!(count.ok(), Some(json!({ "files": 2 })));
    }

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = fs::canonicalize(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        (dir, root)
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_document_filename(""), "Untitled note.md");
        assert_eq!(sanitize_document_filename("a/b: c"), "a-b- c.md");
        assert_eq!(sanitize_document_filename("Plan.MD"), "Plan.md");
        assert_eq!(sanitize_document_filename("...hidden"), "hidden.md");
        assert_eq!(
            sanitize_imported_filename("re|port  v2.pdf"),
            "re-port v2.pdf"
        );
        assert_eq!(extname("a.b/c"), "");
        assert_eq!(extname(".md"), "");
        assert_eq!(basename_without("dir/a.md", ".md"), "a");
    }

    #[test]
    fn creates_unique_documents_and_lists_the_tree() {
        let (_dir, root) = workspace();
        let first = create_document(&root, &request(json!({ "title": "Plan" })))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(first.path, "Plan.md");
        fs::create_dir_all(root.join("Plan 2")).unwrap_or_else(|err| panic!("{err}"));
        let second = create_document(&root, &request(json!({ "title": "Plan" })))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(second.path, "Plan 3.md");
        let nested = create_document(
            &root,
            &request(json!({ "title": "Sales", "folder": "data" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(nested.path, "data/Sales.md");

        let listing = list(&root).unwrap_or_else(|err| panic!("{err}"));
        let items = listing["items"].as_array().cloned().unwrap_or_default();
        let names: Vec<_> = items.iter().map(|item| item["name"].clone()).collect();
        assert_eq!(
            names,
            vec![
                json!("data"),
                json!("Plan 2"),
                json!("Plan 3.md"),
                json!("Plan.md")
            ]
        );
    }

    #[test]
    fn moves_documents_with_their_child_folder() {
        let (_dir, root) = workspace();
        fs::write(root.join("Doc.md"), "body").unwrap_or_else(|err| panic!("{err}"));
        fs::create_dir_all(root.join("Doc")).unwrap_or_else(|err| panic!("{err}"));
        fs::write(root.join("Doc/child.md"), "child").unwrap_or_else(|err| panic!("{err}"));
        fs::create_dir_all(root.join("archive")).unwrap_or_else(|err| panic!("{err}"));
        let moved = move_document(
            &root,
            &request(json!({ "path": "Doc.md", "target_folder": "archive", "target_name": "Renamed.md" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(moved.path, "archive/Renamed.md");
        assert_eq!(moved.content, "body");
        assert!(root.join("archive/Renamed/child.md").is_file());
        assert!(!root.join("Doc").exists());
    }

    #[test]
    fn a_file_no_kition_opens_any_more_has_no_child_folder() {
        let (_dir, root) = workspace();
        fs::write(root.join("Brand.ai"), "%PDF-1.5").unwrap_or_else(|err| panic!("{err}"));
        fs::create_dir_all(root.join("Brand")).unwrap_or_else(|err| panic!("{err}"));
        fs::write(root.join("Brand/Notes.md"), "notes").unwrap_or_else(|err| panic!("{err}"));

        let renamed = move_document(
            &root,
            &request(json!({ "path": "Brand.ai", "target_name": "Logo.ai" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(renamed.path, "Logo.ai");
        assert!(root.join("Brand/Notes.md").is_file(), "the folder stayed");
        assert!(!root.join("Logo").exists());

        // Nor does the folder go to the Trash with it, whatever the caller asked for.
        let with_folder = request(json!({ "path": "Brand.ai", "with_folder": true }));
        let folder = child_folder(&root, "Brand.ai", &with_folder);
        assert_eq!(folder.unwrap_or_else(|err| panic!("{err}")), None);
        let folder = child_folder(&root, "Brand.md", &with_folder);
        assert!(folder.unwrap_or_else(|err| panic!("{err}")).is_some());
    }

    #[test]
    fn moves_and_renames_any_file_keeping_its_extension() {
        let (_dir, root) = workspace();
        fs::write(root.join("Deck.kslide"), [0x50, 0x4b, 0x03, 0x04, 0xff])
            .unwrap_or_else(|err| panic!("{err}"));
        fs::write(root.join("Budget.xlsx"), [0x50, 0x4b, 0x00])
            .unwrap_or_else(|err| panic!("{err}"));
        fs::write(root.join("Page.html"), "<p>hi</p>").unwrap_or_else(|err| panic!("{err}"));
        fs::create_dir_all(root.join("finance")).unwrap_or_else(|err| panic!("{err}"));

        // A name without an extension keeps the file's own, not a note's.
        let renamed = move_document(
            &root,
            &request(json!({ "path": "Deck.kslide", "target_name": "Pitch" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(renamed.path, "Pitch.kslide");
        assert_eq!(
            fs::read(root.join("Pitch.kslide")).unwrap_or_default(),
            vec![0x50, 0x4b, 0x03, 0x04, 0xff]
        );
        let moved = move_document(
            &root,
            &request(json!({ "path": "Budget.xlsx", "target_folder": "finance" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(moved.path, "finance/Budget.xlsx");
        let page = move_document(
            &root,
            &request(json!({ "path": "Page.html", "target_name": "Home.html" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            (page.path.as_str(), page.content.as_str()),
            ("Home.html", "<p>hi</p>")
        );
    }

    #[test]
    fn moves_folders_but_not_into_themselves() {
        let (_dir, root) = workspace();
        fs::create_dir_all(root.join("a/b")).unwrap_or_else(|err| panic!("{err}"));
        let error = move_folder(
            &root,
            &request(json!({ "path": "a", "target_folder": "a/b" })),
        )
        .err()
        .map(|err| err.to_string());
        assert_eq!(error.as_deref(), Some("folder cannot be moved into itself"));
        let moved = move_folder(
            &root,
            &request(json!({ "path": "a/b", "target_folder": "" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(moved["moved_path"], json!("b"));
    }

    #[test]
    fn checks_the_expected_root_and_reads_documents() {
        let (_dir, root) = workspace();
        fs::write(root.join("a.md"), "hello").unwrap_or_else(|err| panic!("{err}"));
        let document = read_document(&root, &request(json!({ "path": "a.md" })))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(document.content, "hello");
        let error = read_document(
            &root,
            &request(json!({ "path": "a.md", "expected_root": "/elsewhere" })),
        )
        .err()
        .map(|err| err.to_string());
        assert_eq!(error.as_deref(), Some(WORKSPACE_CHANGED));
    }

    #[test]
    fn imports_files() {
        let (_dir, root) = workspace();
        let imported = import_file(
            &root,
            &request(json!({ "filename": "notes.txt", "base64_content": "aGk=", "folder": "in" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported["imported_path"], json!("in/notes.txt"));
        let again = import_file(
            &root,
            &request(json!({ "filename": "notes.txt", "base64_content": "aGk=", "folder": "in" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(again["imported_path"], json!("in/notes 2.txt"));
        assert!(
            import_file(
                &root,
                &request(json!({ "filename": "x.exe", "base64_content": "aGk=" }))
            )
            .is_err()
        );
    }

    #[test]
    fn imports_a_file_on_disk_of_any_size() {
        let (_dir, root) = workspace();
        let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let source = outside.path().join("Room.kscene");
        let content: Vec<u8> = (0..MAX_IMPORT_FILE_BYTES + 1)
            .map(|index| (index % 251) as u8)
            .collect();
        fs::write(&source, &content).unwrap_or_else(|err| panic!("{err}"));
        let imported = import_file_path(
            &root,
            &request(json!({ "source_path": source, "filename": "Room.kscene" })),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported, "Room.kscene");
        let copied = fs::read(root.join("Room.kscene")).unwrap_or_else(|err| panic!("{err}"));
        assert!(copied == content);
    }

    /// regressions/issue-104: a file dropped on the workspace comes as an upload, with no
    /// 50 MB limit, and a ZIP that is no Kition package (a presentation) is copied as it is.
    #[test]
    fn imports_an_upload_of_any_size() {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;
        let (_dir, root) = workspace();
        let picture: Vec<u8> = (0..MAX_IMPORT_FILE_BYTES + 1)
            .map(|index| (index % 251) as u8)
            .collect();
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer
            .start_file("ppt/media/image1.png", stored)
            .unwrap_or_else(|err| panic!("{err}"));
        writer
            .write_all(&picture)
            .unwrap_or_else(|err| panic!("{err}"));
        let content = writer
            .finish()
            .unwrap_or_else(|err| panic!("{err}"))
            .into_inner();
        let token = crate::transfers::tests::uploaded(&content);
        let sent = request(json!({ "upload": token, "filename": "Talk.pptx", "folder": "in" }));
        let imported = import_file_path(&root, &sent).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported, "in/Talk.pptx");
        let copied = fs::read(root.join("in/Talk.pptx")).unwrap_or_else(|err| panic!("{err}"));
        assert!(copied == content);
        // An upload is imported once.
        assert!(import_file_path(&root, &sent).is_err());
    }

    #[test]
    fn imports_a_sent_copy_unpacked() {
        use crate::workspace::{assets, package};
        let (_sender, from) = workspace();
        let hash =
            assets::put(&from, b"picture", "image/png", None).unwrap_or_else(|err| panic!("{err}"));
        let note = format!("![beach](kition-asset:{hash})\n");
        let references = std::collections::BTreeSet::from([hash.clone()]);
        let packed = package::pack(
            &from,
            &package::PackRequest {
                file_name: "Trip.md",
                kit: "kit.example",
                document: note.as_bytes(),
                references: &references,
                text: true,
                linked: &[],
                comments: None,
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(packed.name, "Trip.zip");
        let (_dir, root) = workspace();
        let imported = import_file(
            &root,
            &request(
                json!({ "filename": packed.name, "base64_content": BASE64.encode(&packed.bytes) }),
            ),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported["imported_path"], json!("Trip.md"));
        assert_eq!(
            fs::read_to_string(root.join("Trip.md")).unwrap_or_else(|err| panic!("{err}")),
            note
        );
        assert_eq!(
            assets::get(&root, &hash)
                .unwrap_or_else(|err| panic!("{err}"))
                .map(|asset| asset.bytes),
            Some(b"picture".to_vec())
        );
    }

    /// A sent copy's comments part (`kition-package/2`, a `home` part) becomes the imported
    /// document's: a data entry of its own, bound to the imported path, holding the part
    /// (document-data-1218 phase 8).
    #[test]
    fn imports_a_sent_copy_unpacked_with_its_comments() {
        use crate::workspace::package;
        let (_sender, from) = workspace();
        let comments = json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [
            { "id": "thread:t1", "anchor": { "ids": ["block:b1"], "quote": "Plan" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
        ] })
        .to_string();
        let packed = package::pack(
            &from,
            &package::PackRequest {
                file_name: "Plan.md",
                kit: "kit.note",
                document: b"# Plan\n",
                references: &std::collections::BTreeSet::new(),
                text: true,
                linked: &[],
                comments: Some(comments.as_bytes()),
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let (_dir, root) = workspace();
        let import = |access| {
            super::import_file(
                &root,
                &request(
                    json!({ "filename": packed.name, "base64_content": BASE64.encode(&packed.bytes) }),
                ),
                access,
            )
        };
        // Another Kition writes the store: nothing is imported, so no comment is lost.
        assert!(import(Access::ReadOnly).is_err());
        assert!(!root.join("Plan.md").exists());
        let imported = import(Access::Writer).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported["imported_path"], json!("Plan.md"));
        let index = kition_document_store::DocumentStore::new(&root)
            .read_index()
            .unwrap_or_else(|err| panic!("{err}"));
        let file_id = index
            .entries
            .get("Plan.md")
            .unwrap_or_else(|| panic!("the imported document is in the index"));
        let entry = kition_document_store::DocumentStore::new(&root)
            .read_entry(file_id)
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("the imported document has a data entry"));
        assert_eq!(entry.comments, Some(comments.into_bytes()));
        assert_eq!(entry.meta["kit"], json!("kit.note"));
        assert_eq!(entry.meta["path"], json!("Plan.md"));
        assert!(entry.snapshot.is_empty(), "no KDM state travels");
    }

    /// The index does not take the document's data: the document, which another program can have
    /// saved by then, stays, and the import says that the comments are not in it.
    #[test]
    fn a_document_whose_comments_cannot_be_bound_stays_and_says_so() {
        use crate::workspace::package;
        let (_sender, from) = workspace();
        let comments = json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [
            { "id": "thread:t1", "anchor": { "ids": ["block:b1"], "quote": "Plan" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": "Why?" }] }
        ] })
        .to_string();
        let packed = package::pack(
            &from,
            &package::PackRequest {
                file_name: "Plan.md",
                kit: "kit.note",
                document: b"# Plan\n",
                references: &std::collections::BTreeSet::new(),
                text: true,
                linked: &[],
                comments: Some(comments.as_bytes()),
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let sent = request(
            json!({ "filename": packed.name, "base64_content": BASE64.encode(&packed.bytes) }),
        );
        let (_dir, root) = workspace();
        let index = root.join(".kition/data/index.json");
        fs::create_dir_all(root.join(".kition/data")).unwrap_or_else(|err| panic!("{err}"));
        fs::write(&index, b"does not read").unwrap_or_else(|err| panic!("{err}"));
        let imported = import_file(&root, &sent).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported["imported_path"], json!("Plan.md"));
        assert_eq!(imported["incomplete"], json!(true));
        let read = |path: &Path| fs::read(path).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read(&root.join("Plan.md")), b"# Plan\n");
        assert_eq!(read(&index), b"does not read");
        // One that takes it says nothing.
        fs::remove_file(&index).unwrap_or_else(|err| panic!("{err}"));
        let imported = import_file(&root, &sent).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(imported["imported_path"], json!("Plan 2.md"));
        assert_eq!(imported.get("incomplete"), None);
    }

    /// Copies of one name that come in at the same time each keep the comments they came with.
    #[test]
    fn copies_imported_at_once_keep_their_own_comments() {
        use crate::workspace::package;
        let (_sender, from) = workspace();
        let (_dir, root) = workspace();
        let copies: Vec<String> = (0..4)
            .map(|copy| {
                let comments = json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": "a".repeat(64) }, "threads": [
                    { "id": "thread:t1", "anchor": { "ids": ["block:b1"], "quote": "copy" }, "resolved": false, "comments": [{ "id": "comment:c1", "author": "u1", "body": format!("copy {copy}") }] }
                ] });
                let packed = package::pack(
                    &from,
                    &package::PackRequest {
                        file_name: "Plan.md",
                        kit: "kit.note",
                        document: format!("copy {copy}").as_bytes(),
                        references: &std::collections::BTreeSet::new(),
                        text: true,
                        linked: &[],
                        comments: Some(comments.to_string().as_bytes()),
                    },
                )
                .unwrap_or_else(|err| panic!("{err}"));
                BASE64.encode(&packed.bytes)
            })
            .collect();
        for _ in 0..10 {
            std::thread::scope(|scope| {
                for copy in &copies {
                    let root = &root;
                    scope.spawn(move || {
                        import_file(
                            root,
                            &request(json!({ "filename": "Plan.zip", "base64_content": copy })),
                        )
                        .unwrap_or_else(|err| panic!("{err}"));
                    });
                }
            });
        }
        let store = kition_document_store::DocumentStore::new(&root);
        let index = store.read_index().unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(index.entries.len(), 40);
        for (path, file_id) in index.entries {
            let text = fs::read_to_string(root.join(&path)).unwrap_or_else(|err| panic!("{err}"));
            let entry = store
                .read_entry(&file_id)
                .unwrap_or_else(|err| panic!("{err}"));
            let comments = entry.and_then(|entry| entry.comments).unwrap_or_default();
            assert!(
                String::from_utf8_lossy(&comments).contains(&text),
                "{path}: {text}"
            );
        }
    }
}
