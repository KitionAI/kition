//! Files inside the document workspace. Every path the model supplies is
//! relative, normalized, and checked to stay inside the workspace, also
//! through symlinks.

use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kition_core::claimed::write_claimed;
use serde::Serialize;

use crate::reads::{self, Version};
use crate::text::{self, Encoding};

pub type Result<T> = std::result::Result<T, String>;

const SEARCHABLE_EXTENSIONS: &[&str] =
    &["md", "markdown", "txt", "csv", "tsv", "json", "html", "htm"];

/// The largest text file a search, or the check before `document_write` replaces one, reads.
pub const MAX_SEARCHED_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    given: GivenNames,
}

/// The names given to files nobody has made yet, in lower case: many file systems take names that
/// differ only in case for one.
type GivenNames = Arc<Mutex<HashSet<String>>>;

/// A relative path that is kept free for its holder until this is dropped.
#[derive(Debug)]
pub struct FreeName {
    path: String,
    given: GivenNames,
}

impl std::ops::Deref for FreeName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.path
    }
}

impl Drop for FreeName {
    fn drop(&mut self) {
        self.given
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path.to_lowercase());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRead {
    pub text: String,
    pub total_bytes: u64,
    pub truncated: bool,
    /// `None` when the bytes are no text the agent can write back; `text` then shows what can be
    /// read of them.
    pub encoding: Option<Encoding>,
    /// The version of a file read whole.
    pub version: Option<Version>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub readable: bool,
}

/// Normalizes a model-supplied relative path (`/` separators, no `..`
/// escapes, no absolute or drive paths). The root is `""`.
pub fn clean_path(raw: &str, allow_root: bool) -> Result<String> {
    let value = raw.trim().replace('\\', "/");
    if value.contains('\0') || value.starts_with('/') {
        return Err("document path is invalid".into());
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err("document path must stay within workspace".into());
                }
            }
            part if part.contains(':') && parts.is_empty() && cfg!(windows) => {
                return Err("document path is invalid".into());
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() && !allow_root {
        return Err(if value.is_empty() {
            "document path cannot be empty".into()
        } else {
            "document path is invalid".into()
        });
    }
    Ok(parts.join("/"))
}

pub fn is_searchable(path: &str) -> bool {
    extension(path).is_some_and(|ext| SEARCHABLE_EXTENSIONS.contains(&ext.as_str()))
}

/// The lowercase extension without the dot.
pub fn extension(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
}

/// The most characters of a file name.
const MAX_NAME_CHARS: usize = 80;

/// `name` cut to [`MAX_NAME_CHARS`]. Its extension stays: it says what the file is.
fn cut_name(name: &str) -> String {
    if name.chars().count() <= MAX_NAME_CHARS {
        return name.to_owned();
    }
    let extension = name
        .rfind('.')
        .map(|dot| &name[dot..])
        .filter(|ext| ext.len() <= 12 && ext[1..].bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default();
    let stem: String = name
        .chars()
        .take(MAX_NAME_CHARS - extension.len())
        .collect();
    if extension.is_empty() {
        stem
    } else {
        format!("{}{extension}", stem.trim_end())
    }
}

/// Replaces characters that are unsafe in filenames and caps the length.
pub fn sanitize_filename(title: &str, fallback: &str) -> String {
    let clean = |value: &str| {
        let mut out = String::new();
        let mut last_dash = false;
        for c in value.trim().chars() {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                if !last_dash {
                    out.push('-');
                }
                last_dash = true;
            } else {
                out.push(c);
                last_dash = false;
            }
        }
        cut_name(out.trim().trim_matches(['.', ' ']))
    };
    let value = clean(title);
    if value.is_empty() {
        clean(fallback)
    } else {
        value
    }
}

/// The parent folder of a workspace path, or `""`.
pub fn parent_folder(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    match path.rsplit_once('/') {
        Some((parent, _)) => parent.trim_matches('/').to_owned(),
        None => String::new(),
    }
}

/// Up to ~135 characters around the match at byte `index`.
pub fn snippet(text: &str, index: Option<usize>) -> String {
    let text = text.trim();
    let chars: Vec<char> = text.chars().collect();
    let Some(index) = index else {
        return if chars.len() > 120 {
            format!("{}...", chars[..120].iter().collect::<String>())
        } else {
            text.to_owned()
        };
    };
    let at = text.get(..index).map_or(0, |prefix| prefix.chars().count());
    let start = at.saturating_sub(45);
    let end = (at + 90).min(chars.len());
    let mut out = chars[start..end]
        .iter()
        .collect::<String>()
        .trim()
        .to_owned();
    if start > 0 {
        out = format!("...{out}");
    }
    if end < chars.len() {
        out.push_str("...");
    }
    out
}

/// At most the first `max` bytes of a file, however large it is.
pub fn read_start(path: &Path, max: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(max as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes through a temporary sibling (a dot file the workspace walk skips)
/// and renames it into place, so a reader never sees a half-written file.
/// Keeps an existing file's permissions; a symlink's target is replaced, not
/// the link.
pub fn write_atomically(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    std::fs::create_dir_all(target.parent().unwrap_or(Path::new(".")))?;
    let existing = std::fs::metadata(&target).ok();
    let (temporary, mut file) = scratch(&target)?;
    let result = (|| {
        if let Some(existing) = &existing {
            file.set_permissions(existing.permissions())?;
        }
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// A new file under a `hidden_sibling` of `target`, to be written before it goes there.
fn scratch(target: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    loop {
        let candidate = hidden_sibling(target);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// A name beside `path` that no other call of this process gives: a dot file the workspace walk skips,
/// and never longer than a disk takes.
pub fn hidden_sibling(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let sibling = path.with_file_name(format!(
            ".kition-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // One a process of this number left behind may be the only copy of a file.
        if sibling.symlink_metadata().is_err() {
            return sibling;
        }
    }
}

/// Makes the new file `path`, written whole under a hidden name first; one that is there, also one
/// made just now, is never replaced (`AlreadyExists`).
pub fn create_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let (temporary, mut file) = scratch(path)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        // A link refuses a name that is taken, where a rename replaces the file.
        match std::fs::hard_link(&temporary, path) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                write_claimed(path, |file| file.write_all(data))
            }
            linked => linked,
        }
    })();
    let _ = std::fs::remove_file(&temporary);
    result
}

/// Whether a file system may take `name` for `.git`: in any case, and as Windows reads a name,
/// without a stream or trailing dots and spaces, or in its short form.
fn is_git_folder(name: &str) -> bool {
    let name = name.split(':').next().unwrap_or(name);
    let name = name.trim_end_matches(['.', ' ']);
    name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("git~1")
}

impl Workspace {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            given: GivenNames::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_text(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    fn ensure_root(&self) -> Result<()> {
        if self.root.as_os_str().is_empty() {
            return Err("document workspace directory is not configured".into());
        }
        std::fs::create_dir_all(&self.root)
            .map_err(|_| "document workspace directory is not writable".to_owned())
    }

    /// The absolute path for a cleaned relative path. Existing targets (or
    /// their nearest existing ancestor) must resolve inside the workspace.
    pub fn resolve(&self, relative: &str) -> Result<PathBuf> {
        self.ensure_root()?;
        let mut path = self.root.clone();
        for part in relative.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
        }
        if !path
            .components()
            .skip(self.root.components().count())
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("document path is invalid".into());
        }
        let root = self
            .root
            .canonicalize()
            .map_err(|_| "document workspace directory is not configured".to_owned())?;
        let mut probe = path.as_path();
        loop {
            if let Ok(real) = probe.canonicalize() {
                if !real.starts_with(&root) {
                    return Err("document path must stay within workspace".into());
                }
                break;
            }
            match probe.parent() {
                Some(parent) => probe = parent,
                None => break,
            }
        }
        Ok(path)
    }

    /// Cleans and resolves a model-supplied path.
    pub fn locate(&self, raw: &str, allow_root: bool) -> Result<(String, PathBuf)> {
        let relative = clean_path(raw, allow_root)?;
        let absolute = self.resolve(&relative)?;
        Ok((relative, absolute))
    }

    /// Cleans and resolves the path of something to write, make or remove. Git's own folder is not
    /// for the agent: its settings and hooks name programs that git starts.
    pub fn locate_write(&self, raw: &str, allow_root: bool) -> Result<(String, PathBuf)> {
        let (relative, path) = self.locate(raw, allow_root)?;
        let existing = path.ancestors().find_map(|path| path.canonicalize().ok());
        let root = self.root.canonicalize().unwrap_or_default();
        let linked = existing
            .as_deref()
            .and_then(|path| path.strip_prefix(root).ok())
            .is_some_and(|path| {
                path.components()
                    .any(|part| is_git_folder(&part.as_os_str().to_string_lossy()))
            });
        if linked || relative.split('/').any(is_git_folder) {
            return Err(format!(
                "`{relative}` is inside a `.git` folder, which holds Git's own files; nothing was changed"
            ));
        }
        Ok((relative, path))
    }

    pub fn read_text(&self, raw: &str, max_bytes: usize) -> Result<TextRead> {
        let (_, path) = self.locate(raw, false)?;
        let meta = std::fs::metadata(&path).map_err(|_| "failed to read document".to_owned())?;
        if meta.is_dir() {
            return Err("cannot read a directory".into());
        }
        let raw =
            read_start(&path, max_bytes + 1).map_err(|_| "failed to read document".to_owned())?;
        let truncated = raw.len() > max_bytes;
        let raw = &raw[..raw.len().min(max_bytes)];
        let decoded = if truncated {
            text::decode_start(raw)
        } else {
            text::decode(raw)
        };
        let encoding = decoded.as_ref().map(|(_, encoding)| *encoding);
        Ok(TextRead {
            text: decoded.map_or_else(|| text::show(raw, !truncated), |(text, _)| text),
            total_bytes: meta.len().max(raw.len() as u64),
            truncated,
            encoding,
            version: (!truncated).then(|| reads::version(raw)),
        })
    }

    /// Cleans and resolves the path of an existing file (not a directory).
    pub fn locate_existing(&self, raw: &str) -> Result<(String, PathBuf)> {
        let (relative, path) = self.locate_write(raw, false)?;
        let meta = std::fs::metadata(&path).map_err(|_| "failed to read document".to_owned())?;
        if meta.is_dir() {
            return Err("cannot write to a directory".into());
        }
        Ok((relative, path))
    }

    /// Overwrites an existing file.
    pub fn write_existing(&self, raw: &str, content: impl AsRef<[u8]>) -> Result<String> {
        let (relative, path) = self.locate_existing(raw)?;
        write_atomically(&path, content.as_ref())
            .map_err(|_| "failed to write document".to_owned())?;
        Ok(relative)
    }

    /// Writes a new file into `folder`, adding ` 2`, ` 3`, ... to the name
    /// when it exists. Returns the relative path.
    pub fn write_new(&self, folder: &str, filename: &str, data: &[u8]) -> Result<String> {
        loop {
            let name = self.free_name(folder, filename)?;
            match create_file(&self.root.join(&*name), data) {
                Ok(()) => return Ok(name.to_owned()),
                // Made by another program since: the next name.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("failed to write file".into()),
            }
        }
    }

    /// The relative path of a file of `filename` that does not exist yet in `folder` (created
    /// if missing), named as `write_new` names it, for another writer to make there. Nobody else
    /// gets the name while the answer is held.
    pub fn free_name(&self, folder: &str, filename: &str) -> Result<FreeName> {
        let (folder, dir) = self.locate_write(folder, true)?;
        std::fs::create_dir_all(&dir)
            .map_err(|_| "failed to create document directory".to_owned())?;
        let filename = sanitize_filename(filename, "Agent output");
        let (stem, ext) = match filename.rfind('.') {
            Some(dot) if dot > 0 => (&filename[..dot], &filename[dot..]),
            _ => (filename.as_str(), ""),
        };
        let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        let mut name = filename.clone();
        let mut counter = 2;
        loop {
            let path = if folder.is_empty() {
                name.clone()
            } else {
                format!("{folder}/{name}")
            };
            if std::fs::symlink_metadata(dir.join(&name)).is_err()
                && given.insert(path.to_lowercase())
            {
                return Ok(FreeName {
                    path,
                    given: self.given.clone(),
                });
            }
            name = format!("{stem} {counter}{ext}");
            counter += 1;
        }
    }

    /// Writes a file at an exact relative path, creating folders.
    pub fn write_at(&self, raw: &str, data: &[u8]) -> Result<String> {
        let (relative, path) = self.locate_write(raw, false)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|_| "failed to create document directory".to_owned())?;
        }
        write_atomically(&path, data).map_err(|_| "failed to write file".to_owned())?;
        Ok(relative)
    }

    /// Relative path of an absolute path inside the workspace.
    pub fn relative(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(&self.root).ok()?;
        Some(
            relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// Visits files below `base` (skipping dot entries), sorted, stopping
    /// when `visit` returns false.
    pub fn walk(&self, base: &Path, visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> bool) {
        fn inner(dir: &Path, visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> bool) -> bool {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return true;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                let path = entry.path();
                if meta.is_dir() {
                    if !inner(&path, visit) {
                        return false;
                    }
                } else if !visit(&path, &meta) {
                    return false;
                }
            }
            true
        }
        inner(base, visit);
    }

    pub fn search_text(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.ensure_root()?;
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Err("search query cannot be empty".into());
        }
        let mut hits = Vec::new();
        let root = self.root.clone();
        self.walk(&root, &mut |path, meta| {
            let relative = self.relative(path).unwrap_or_default();
            if !is_searchable(&relative) || meta.len() > MAX_SEARCHED_BYTES {
                return true;
            }
            let Some((text, _)) = std::fs::read(path)
                .ok()
                .and_then(|bytes| text::decode(&bytes))
            else {
                return true;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let index = text.to_lowercase().find(&query);
            if index.is_none() && !name.contains(&query) {
                return true;
            }
            let title = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Lowercasing can shift byte offsets; only use exact positions.
            let index = index.filter(|&i| text.is_char_boundary(i));
            hits.push(SearchHit {
                path: relative,
                title,
                snippet: snippet(&text, index),
            });
            hits.len() < limit
        });
        Ok(hits)
    }

    pub fn list_entries(&self, raw: &str, limit: usize) -> Result<Vec<Entry>> {
        let (_, base) = self.locate(raw, true)?;
        let meta = std::fs::metadata(&base).map_err(|_| "failed to read directory".to_owned())?;
        if !meta.is_dir() {
            return Err("not a directory".into());
        }
        let mut entries = Vec::new();
        self.walk(&base, &mut |path, meta| {
            let relative = self.relative(path).unwrap_or_default();
            entries.push(Entry {
                readable: is_searchable(&relative),
                path: relative,
                size: meta.len(),
            });
            entries.len() < limit
        });
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_paths() {
        assert_eq!(
            clean_path(" a\\b/./c.md ", false).as_deref(),
            Ok("a/b/c.md")
        );
        assert_eq!(clean_path("a/../b.md", false).as_deref(), Ok("b.md"));
        assert!(clean_path("../x", false).is_err());
        assert!(clean_path("/etc/passwd", false).is_err());
        assert!(clean_path("", false).is_err());
        assert_eq!(clean_path("", true).as_deref(), Ok(""));
    }

    #[test]
    fn writes_reads_and_dedupes() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let ws = Workspace::new(dir.path());
        assert_eq!(
            ws.write_new("Notes", "a.md", b"hello world").as_deref(),
            Ok("Notes/a.md")
        );
        assert_eq!(
            ws.write_new("Notes", "a.md", b"x").as_deref(),
            Ok("Notes/a 2.md")
        );
        assert_eq!(
            ws.write_existing("Notes/a.md", "hello again").as_deref(),
            Ok("Notes/a.md")
        );
        let read = ws
            .read_text("Notes/a.md", 5)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            (read.text.as_str(), read.truncated, read.total_bytes),
            ("hello", true, 11)
        );
        let hits = ws.search_text("AGAIN", 5).unwrap_or_default();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "Notes/a.md");
        let entries = ws.list_entries("", 10).unwrap_or_default();
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn writes_replace_files_atomically() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let ws = Workspace::new(dir.path());
        assert_eq!(
            ws.write_at("Notes/new.md", b"first").as_deref(),
            Ok("Notes/new.md")
        );
        let file = dir.path().join("Notes/new.md");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        // A reader holding the old file keeps the old content: the new one is a new inode.
        let old = std::fs::File::open(&file).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            ws.write_existing("Notes/new.md", "second").as_deref(),
            Ok("Notes/new.md")
        );
        let mut kept = String::new();
        std::io::Read::read_to_string(&mut &old, &mut kept).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(kept, "first");
        assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "second");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file)
                .map(|meta| meta.permissions().mode() & 0o777)
                .unwrap_or_default();
            assert_eq!(mode, 0o640, "the file keeps its permissions");
        }
        let leftovers: Vec<String> = std::fs::read_dir(dir.path().join("Notes"))
            .unwrap_or_else(|err| panic!("{err}"))
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, ["new.md"], "no temporary file is left behind");
    }

    #[test]
    fn a_new_file_is_never_put_over_another_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let file = dir.path().join("a.md");
        create_file(&file, b"mine").unwrap_or_else(|err| panic!("{err}"));
        let refused = create_file(&file, b"again").err();
        assert_eq!(
            refused.map(|error| error.kind()),
            Some(std::io::ErrorKind::AlreadyExists)
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "mine");
        let there = std::fs::read_dir(dir.path()).map(Iterator::count);
        assert_eq!(there.unwrap_or_default(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_symlink_to_its_target() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(dir.path().join("real.md"), "a").unwrap_or_else(|err| panic!("{err}"));
        std::os::unix::fs::symlink(dir.path().join("real.md"), dir.path().join("alias.md"))
            .unwrap_or_else(|err| panic!("{err}"));
        let ws = Workspace::new(dir.path());
        assert!(ws.write_existing("alias.md", "b").is_ok());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("real.md")).unwrap_or_default(),
            "b"
        );
        assert!(
            std::fs::symlink_metadata(dir.path().join("alias.md"))
                .is_ok_and(|meta| meta.file_type().is_symlink())
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_escapes() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(outside.path().join("secret.md"), "s").unwrap_or_else(|err| panic!("{err}"));
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link"))
            .unwrap_or_else(|err| panic!("{err}"));
        let ws = Workspace::new(dir.path());
        assert!(ws.read_text("link/secret.md", 100).is_err());
        assert!(ws.write_new("link", "x.md", b"x").is_err());
    }

    #[test]
    fn sanitizes_names_and_snippets() {
        assert_eq!(sanitize_filename(" a/b:c ", "x"), "a-b-c");
        assert_eq!(sanitize_filename("..", "fallback"), "fallback");
    }

    #[test]
    fn a_long_name_keeps_its_extension() {
        let name = sanitize_filename(&format!("{}.pptx", "word ".repeat(30)), "x");
        assert!(name.ends_with("word.pptx"), "{name}");
        assert!(name.chars().count() <= 80, "{name}");
        let title = sanitize_filename(&"word. ".repeat(30), "x");
        assert_eq!(title.chars().count(), 80, "{title}");
        assert_eq!(parent_folder("a/b/c.md"), "a/b");
        assert_eq!(parent_folder("c.md"), "");
        assert_eq!(snippet("short", None), "short");
    }
}
