// Copied from kition-sdk crates/kition-document-store/src/safety.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Keeping the store's paths inside the workspace, and writing files so a crash never leaves a
//! half-written one behind.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// A workspace path as forward-slash segments without `.` or `..`; refused when it is empty,
/// absolute, or leaves the workspace.
pub fn normalize_relative(raw: &str) -> io::Result<String> {
    let value = raw.replace('\\', "/");
    let value = value.trim();
    if value.is_empty() {
        return Err(invalid("document path is required"));
    }
    if value.contains('\0') || is_absolute(value) {
        return Err(invalid("invalid document path"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(invalid("invalid document path"));
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(invalid("invalid document path"));
    }
    Ok(parts.join("/"))
}

fn is_absolute(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.starts_with('/') || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// Joins a normalized relative path onto the workspace root.
pub(crate) fn join_relative(root: &Path, relative: &str) -> PathBuf {
    let mut target = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        target.push(part);
    }
    target
}

/// Removes `.` and `..` lexically.
fn lexical_resolve(path: &Path) -> PathBuf {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    resolved
}

fn is_within(root: &Path, target: &Path) -> bool {
    target == root || target.starts_with(root)
}

/// Rejects symbolic links, non-directory parents, and anything that resolves outside `root`.
/// With `allow_missing`, the first missing segment ends the walk once its parent is known to be
/// inside the root.
pub(crate) fn assert_safe(root: &Path, target: &Path, allow_missing: bool) -> io::Result<PathBuf> {
    let root = lexical_resolve(root);
    let target = lexical_resolve(target);
    if !is_within(&root, &target) {
        return Err(invalid("workspace path escapes the workspace root"));
    }
    let real_root = fs::canonicalize(&root)?;
    let relative = target.strip_prefix(&root).unwrap_or(Path::new(""));
    let segments: Vec<_> = relative.components().collect();
    let mut current = root.clone();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment.as_os_str());
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && allow_missing => {
                let parent = current.parent().unwrap_or(&root);
                let real_parent = fs::canonicalize(parent)?;
                if !is_within(&real_root, &real_parent) {
                    return Err(invalid("workspace path resolves outside the workspace root"));
                }
                return Ok(target);
            }
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() {
            return Err(invalid("symbolic links are not supported inside a workspace path"));
        }
        if index < segments.len() - 1 && !metadata.is_dir() {
            return Err(invalid("workspace path contains a non-directory parent"));
        }
    }
    let real_target = fs::canonicalize(&target)?;
    if !is_within(&real_root, &real_target) {
        return Err(invalid("workspace path resolves outside the workspace root"));
    }
    Ok(target)
}

/// Reads a file inside the workspace, or `None` when it does not exist.
pub(crate) fn read_confined(root: &Path, path: &Path) -> io::Result<Option<Vec<u8>>> {
    assert_safe(root, path, true)?;
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Writes through a temporary sibling and renames it into place, keeping the existing file's
/// permissions.
pub(crate) fn write_atomically(path: &Path, content: &[u8]) -> io::Result<()> {
    write_atomically_at(path, content, None)
}

/// [`write_atomically`], the file in place having the modification time `modified` from the start.
pub(crate) fn write_atomically_at(path: &Path, content: &[u8], modified: Option<std::time::SystemTime>) -> io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(directory)?;
    let filename = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = directory.join(format!(".{filename}.{}.{}.tmp", std::process::id(), uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::OpenOptionsExt;
            use std::os::unix::fs::PermissionsExt;
            let mode = match fs::metadata(path) {
                Ok(metadata) => metadata.permissions().mode() & 0o777,
                Err(error) if error.kind() == io::ErrorKind::NotFound => 0o644,
                Err(error) => return Err(error),
            };
            options.mode(mode);
            mode
        };
        let mut file = options.open(&temporary)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.write_all(content)?;
        file.flush()?;
        if let Some(modified) = modified {
            file.set_modified(modified)?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        sync_directory(directory);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(unix)]
pub(crate) fn sync_directory(directory: &Path) {
    if let Ok(handle) = fs::File::open(directory) {
        let _ = handle.sync_all();
    }
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_directory: &Path) {}

/// Removes a folder and what it holds; one that is not there is no failure.
pub(crate) fn remove_folder(root: &Path, dir: &Path) -> io::Result<()> {
    assert_safe(root, dir, true)?;
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn normalizes_relative_paths() {
        assert_eq!(normalize_relative("a\\b/./c").ok(), Some("a/b/c".into()));
        assert_eq!(normalize_relative("a/../b").ok(), Some("b".into()));
        for bad in ["", ".", "../x", "a/../..", "/etc/passwd", "C:/x", "a\0b"] {
            assert!(normalize_relative(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_symlinks_and_escapes() {
        let dir = ok(tempfile::tempdir());
        let root = dir.path().join("root");
        ok(fs::create_dir_all(root.join("docs")));
        ok(fs::write(root.join("docs/a.md"), "x"));
        assert!(assert_safe(&root, &root.join("docs/a.md"), false).is_ok());
        assert!(assert_safe(&root, &root.join("docs/new.md"), true).is_ok());
        assert!(assert_safe(&root, &root.join("docs/new.md"), false).is_err());
        assert!(assert_safe(&root, &dir.path().join("outside"), true).is_err());
        assert!(assert_safe(&root, &root.join("docs/a.md/child"), true).is_err());
        assert!(assert_safe(&root, &root.join("docs/../../outside"), true).is_err());
        #[cfg(unix)]
        {
            ok(std::os::unix::fs::symlink(dir.path(), root.join("link")));
            let error = assert_safe(&root, &root.join("link/file.md"), true).err().map(|err| err.to_string());
            assert_eq!(error.as_deref(), Some("symbolic links are not supported inside a workspace path"));
        }
    }

    #[test]
    fn writes_atomically_and_keeps_the_mode() {
        let dir = ok(tempfile::tempdir());
        let file = dir.path().join("nested/doc.bin");
        ok(write_atomically(&file, b"first"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ok(fs::set_permissions(&file, fs::Permissions::from_mode(0o600)));
        }
        ok(write_atomically(&file, b"second"));
        assert_eq!(fs::read_to_string(&file).ok().as_deref(), Some("second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).map(|m| m.permissions().mode() & 0o777).ok(), Some(0o600));
        }
        assert_eq!(fs::read_dir(dir.path().join("nested")).map(Iterator::count).ok(), Some(1));
    }
}
