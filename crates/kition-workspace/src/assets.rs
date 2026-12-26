//! The workspace's object store, `.kition/objects/sha256/` (one store for
//! every attachment of the workspace, the layout Kition Desktop's asset store
//! and Kition One use), and the workspace manifest at `.kition/workspace.json`.
//!
//! ```text
//! .kition/objects/sha256/
//!   <first two hex>/<hash>        the bytes, written once, never changed
//!   <first two hex>/<hash>.json   { "mime", "size" }
//! ```
//!
//! An older runtime kept attachments in `.kition/assets/sha256/<2>/<hash>.<ext>`;
//! `AssetStore::merge_old_assets` moves them into the object store once.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use kition_core::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fsutil::{resolve_within, write_atomic, write_json_atomic};

/// The workspace manifest, relative to the workspace.
pub const MANIFEST: &str = ".kition/workspace.json";
/// The object store, relative to the workspace.
pub const OBJECTS_DIR: &str = ".kition/objects/sha256";
/// Where an older runtime kept attachments.
pub const OLD_ASSETS_DIR: &str = ".kition/assets";
/// The type an object without a usable one is kept as.
pub const DEFAULT_MIME: &str = "application/octet-stream";
const MAX_MIME_LEN: usize = 255;

pub const CAPABILITY: &str = "workspace_portable_storage_v1";
pub const STORAGE_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub url: String,
    pub name: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    #[serde(rename = "sizeBytes")]
    pub size_bytes: i64,
    #[serde(rename = "assetId")]
    pub asset_id: String,
    pub sha256: String,
    #[serde(rename = "workspacePath")]
    pub workspace_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: i64,
    pub storage_version: i64,
    pub workspace_id: String,
}

#[derive(Debug, Clone)]
pub struct AssetStore {
    workspace_dir: PathBuf,
    upload_dir: Option<PathBuf>,
}

/// What `AssetStore::merge_old_assets` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OldAssets {
    /// Files moved into the object store (or already there).
    pub moved: usize,
    /// Whether `.kition/assets/` is gone.
    pub removed: bool,
    /// What stayed in `.kition/assets/`, and why.
    pub kept: Vec<String>,
}

impl AssetStore {
    /// `workspace_dir` and `upload_dir` must already be absolute.
    pub fn new(workspace_dir: &Path, upload_dir: Option<&Path>) -> AppResult<Self> {
        if workspace_dir.as_os_str().is_empty() {
            return Err(AppError::internal("workspace directory is not configured"));
        }
        Ok(Self {
            workspace_dir: workspace_dir.to_path_buf(),
            upload_dir: upload_dir.map(Path::to_path_buf),
        })
    }

    pub fn workspace_dir(&self) -> &Path {
        &self.workspace_dir
    }

    /// Keeps `reader`'s bytes in the object store once per SHA-256 digest,
    /// with their type in `<hash>.json`.
    pub fn save(
        &self,
        reader: &mut dyn Read,
        original_name: &str,
        mime_type: &str,
    ) -> AppResult<Asset> {
        let objects = self.workspace_dir.join(OBJECTS_DIR);
        std::fs::create_dir_all(&objects)?;
        let mut temp = tempfile::Builder::new()
            .prefix(".asset-")
            .suffix(".tmp")
            .tempfile_in(&objects)?;
        let mut hasher = Sha256::new();
        let mut size: i64 = 0;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            temp.write_all(&buffer[..read])?;
            size += i64::try_from(read).unwrap_or(i64::MAX);
        }
        temp.as_file().sync_all()?;

        let digest = hex::encode(hasher.finalize());
        let mut mime = mime_type.trim().to_owned();
        if mime.is_empty() {
            mime = mime_for_name(original_name);
        }
        let mime = clean_mime(&mime);
        let workspace_path = object_path(&digest);
        let absolute = self.workspace_dir.join(&workspace_path);
        let present = match std::fs::symlink_metadata(&absolute) {
            Ok(meta) => {
                if !meta.is_file() || i64::try_from(meta.len()).unwrap_or(-1) != size {
                    return Err(AppError::internal(
                        "existing workspace object has unexpected size",
                    ));
                }
                true
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(err) => return Err(err.into()),
        };
        if !present {
            if let Some(parent) = absolute.parent() {
                std::fs::create_dir_all(parent)?;
            }
            temp.persist(&absolute)
                .map_err(|err| AppError::from(err.error))?;
        }
        write_record(&absolute, &mime, size, !present)?;

        let base = Path::new(original_name.trim())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = if base.is_empty() || base == "." {
            digest.clone()
        } else {
            base
        };
        Ok(Asset {
            url: format!("/workspace-files/{workspace_path}"),
            name,
            mime_type: mime,
            size_bytes: size,
            asset_id: digest.clone(),
            sha256: digest,
            workspace_path,
        })
    }

    pub fn save_bytes(
        &self,
        data: &[u8],
        original_name: &str,
        mime_type: &str,
    ) -> AppResult<Asset> {
        self.save(&mut std::io::Cursor::new(data), original_name, mime_type)
    }

    /// Maps `/workspace-files/...` or `/uploads/...` to an absolute path.
    pub fn resolve_url(&self, raw_url: &str) -> AppResult<PathBuf> {
        let raw = raw_url.trim();
        if let Some(relative) = raw.strip_prefix("/workspace-files/") {
            return resolve_within(&self.workspace_dir, relative);
        }
        if let (Some(relative), Some(upload_dir)) =
            (raw.strip_prefix("/uploads/"), &self.upload_dir)
        {
            return resolve_within(upload_dir, relative);
        }
        Err(AppError::bad_request(format!(
            "unsupported attachment URL: {raw}"
        )))
    }

    pub fn resolve_workspace_path(&self, workspace_path: &str) -> AppResult<PathBuf> {
        resolve_within(&self.workspace_dir, workspace_path)
    }

    /// Moves the attachments an older runtime kept in `.kition/assets/` into
    /// the object store, checking that each file's bytes hash to its name and
    /// keeping its type (from its extension) in `<hash>.json`. The old folder
    /// is removed only when every file in it was moved; anything else (a file
    /// whose bytes do not match its name, a link, an unknown file) is left
    /// there and reported in `OldAssets::kept`.
    pub fn merge_old_assets(&self) -> AppResult<OldAssets> {
        let old = self.workspace_dir.join(OLD_ASSETS_DIR);
        let mut report = OldAssets::default();
        match std::fs::symlink_metadata(&old) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(report),
            Err(err) => return Err(err.into()),
            Ok(meta) if !meta.is_dir() => {
                report
                    .kept
                    .push(format!("{OLD_ASSETS_DIR} is not a folder"));
                return Ok(report);
            }
            Ok(_) => {}
        }
        for item in std::fs::read_dir(&old)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            let kind = item.file_type()?;
            match name.as_str() {
                // An older runtime's unfinished uploads.
                ".tmp" if kind.is_dir() => {}
                "sha256" if kind.is_dir() => {
                    for shard in std::fs::read_dir(item.path())? {
                        let shard = shard?;
                        if !shard.file_type()?.is_dir() {
                            report
                                .kept
                                .push(format!("sha256/{}", shard.file_name().to_string_lossy()));
                            continue;
                        }
                        for file in std::fs::read_dir(shard.path())? {
                            let file = file?;
                            let shown = format!(
                                "sha256/{}/{}",
                                shard.file_name().to_string_lossy(),
                                file.file_name().to_string_lossy()
                            );
                            match self.move_old_asset(&file.path(), file.file_type()?) {
                                Ok(()) => report.moved += 1,
                                Err(reason) => report.kept.push(format!("{shown}: {reason}")),
                            }
                        }
                    }
                }
                _ => report.kept.push(name),
            }
        }
        if report.kept.is_empty() {
            std::fs::remove_dir_all(&old)?;
            report.removed = true;
        }
        Ok(report)
    }

    /// Copies one old attachment into the object store; the reason it was not.
    fn move_old_asset(&self, path: &Path, kind: std::fs::FileType) -> Result<(), String> {
        if !kind.is_file() {
            return Err("not a file".into());
        }
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let named = file_name.split_at_checked(64).filter(|(hash, extension)| {
            is_hash(hash) && (extension.is_empty() || extension.starts_with('.'))
        });
        let Some((hash, extension)) = named else {
            return Err("not named by a SHA-256".into());
        };
        let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
        if hex::encode(Sha256::digest(&bytes)) != hash {
            return Err("its bytes do not hash to its name".into());
        }
        let mime = clean_mime(&mime_for_extension(extension));
        let absolute = self.workspace_dir.join(object_path(hash));
        // An object already there counts only when its bytes are the ones named: one of the
        // same length but other bytes (a torn or changed copy) is replaced, as the old one
        // is deleted once all are moved.
        let present = std::fs::symlink_metadata(&absolute)
            .is_ok_and(|meta| meta.is_file() && meta.len() == bytes.len() as u64)
            && std::fs::read(&absolute)
                .is_ok_and(|object| hex::encode(Sha256::digest(&object)) == hash);
        if !present {
            write_atomic(&absolute, &bytes).map_err(|err| err.to_string())?;
        }
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        write_record(&absolute, &mime, size, !present).map_err(|err| err.to_string())
    }

    /// Reads the workspace manifest, creating it with a random 16-hex-digit
    /// workspace ID when absent. One that is damaged (cut off, or no manifest
    /// at all) is put aside first, so that the workspace still opens; one of
    /// another form than this version's is refused and left as it is.
    pub fn ensure_manifest(&self) -> AppResult<Manifest> {
        let path = self.workspace_dir.join(MANIFEST);
        match std::fs::read(&path) {
            Ok(data) => match usable_manifest(&data) {
                Some(manifest) => Ok(manifest),
                _ if serde_json::from_slice::<serde_json::Value>(&data)
                    .is_ok_and(|value| value.is_object()) =>
                {
                    Err(AppError::internal("workspace manifest is invalid"))
                }
                _ => {
                    std::fs::rename(&path, path.with_file_name("workspace.damaged.json"))?;
                    new_manifest(&path)
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => new_manifest(&path),
            Err(err) => Err(err.into()),
        }
    }

    /// Gives the workspace an identity of its own: a copy of a workspace's folder carries the
    /// original's.
    pub fn renew_manifest(&self) -> AppResult<Manifest> {
        new_manifest(&self.workspace_dir.join(MANIFEST))
    }
}

/// The identity of the workspace in `dir`, when there is one with a manifest this version reads.
pub fn workspace_id_in(dir: &Path) -> Option<String> {
    let data = std::fs::read(dir.join(MANIFEST)).ok()?;
    usable_manifest(&data).map(|manifest| manifest.workspace_id)
}

fn usable_manifest(data: &[u8]) -> Option<Manifest> {
    serde_json::from_slice(data)
        .ok()
        .filter(|manifest: &Manifest| {
            valid_workspace_id(&manifest.workspace_id)
                && manifest.schema_version == 1
                && manifest.storage_version >= 1
        })
}

/// Writes a manifest with a workspace ID of its own.
fn new_manifest(path: &Path) -> AppResult<Manifest> {
    let id: [u8; 8] = rand::random();
    let manifest = Manifest {
        schema_version: 1,
        storage_version: STORAGE_VERSION,
        workspace_id: hex::encode(id),
    };
    write_json_atomic(path, &manifest)?;
    Ok(manifest)
}

fn valid_workspace_id(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The object store path of `hash`, relative to the workspace.
fn object_path(hash: &str) -> String {
    format!("{OBJECTS_DIR}/{}/{hash}", &hash[..2])
}

/// Writes `<object>.json` (`{ "mime", "size" }`) when `replace` is set or it
/// is missing.
fn write_record(object: &Path, mime: &str, size: i64, replace: bool) -> AppResult<()> {
    let mut name = object.file_name().unwrap_or_default().to_os_string();
    name.push(".json");
    let record = object.with_file_name(name);
    if replace || std::fs::symlink_metadata(&record).is_err() {
        write_json_atomic(&record, &serde_json::json!({ "mime": mime, "size": size }))?;
    }
    Ok(())
}

/// 64 lowercase hex digits.
fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A MIME type as the object store keeps it (as Kition Desktop's does):
/// `type/subtype` in printable ASCII, lowercase; anything else is
/// `application/octet-stream`.
fn clean_mime(mime: &str) -> String {
    let mime = mime.trim().to_ascii_lowercase();
    let valid = !mime.is_empty()
        && mime.len() <= MAX_MIME_LEN
        && mime
            .split_once('/')
            .is_some_and(|(kind, sub)| !kind.is_empty() && !sub.is_empty())
        && mime
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ');
    if valid { mime } else { DEFAULT_MIME.to_owned() }
}

/// Preferred extensions for common types, so the choice does not depend on
/// platform MIME tables.
const PREFERRED_EXTENSIONS: [(&str, &str); 12] = [
    ("image/png", ".png"),
    ("image/jpeg", ".jpg"),
    ("image/gif", ".gif"),
    ("image/webp", ".webp"),
    ("image/svg+xml", ".svg"),
    ("image/avif", ".avif"),
    ("application/pdf", ".pdf"),
    ("text/plain", ".txt"),
    ("text/markdown", ".md"),
    ("application/json", ".json"),
    ("video/mp4", ".mp4"),
    ("audio/mpeg", ".mp3"),
];

/// The type a file name's extension stands for.
fn mime_for_name(name: &str) -> String {
    let extension = Path::new(name.trim())
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    mime_for_extension(&extension)
}

fn mime_for_extension(extension: &str) -> String {
    let body = extension.trim_start_matches('.');
    if let Some((mime, _)) = PREFERRED_EXTENSIONS
        .iter()
        .find(|(_, ext)| ext.trim_start_matches('.') == body)
    {
        return (*mime).to_owned();
    }
    mime_guess::from_ext(body)
        .first_raw()
        .map_or_else(|| "application/octet-stream".to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, AssetStore) {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let store = AssetStore::new(dir.path(), Some(&dir.path().join("uploads")))
            .unwrap_or_else(|err| panic!("{err}"));
        (dir, store)
    }

    fn ok<T>(result: AppResult<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn record(dir: &Path, workspace_path: &str) -> serde_json::Value {
        let bytes = std::fs::read(dir.join(format!("{workspace_path}.json")))
            .unwrap_or_else(|err| panic!("{err}"));
        serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn saves_objects_once_with_their_type() {
        let (dir, store) = store();
        let first = ok(store.save_bytes(b"hello", "Greeting.TXT", ""));
        assert_eq!(
            first.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(
            first.workspace_path,
            format!(".kition/objects/sha256/2c/{}", first.sha256)
        );
        assert_eq!(
            first.url,
            format!("/workspace-files/{}", first.workspace_path)
        );
        assert_eq!(first.name, "Greeting.TXT");
        assert_eq!(first.mime_type, "text/plain");
        assert_eq!(first.size_bytes, 5);
        assert_eq!(
            record(dir.path(), &first.workspace_path),
            serde_json::json!({ "mime": "text/plain", "size": 5 })
        );
        let second = ok(store.save_bytes(b"hello", "", "text/plain"));
        assert_eq!(second.workspace_path, first.workspace_path);
        assert_eq!(second.name, first.sha256);
        assert!(dir.path().join(&first.workspace_path).is_file());
        assert!(!dir.path().join(OLD_ASSETS_DIR).exists());
    }

    #[test]
    fn guesses_the_type_from_the_name_when_none_is_given() {
        assert_eq!(mime_for_name("x.Png"), "image/png");
        assert_eq!(mime_for_name("photo"), "application/octet-stream");
        assert_eq!(clean_mime(" Image/JPEG "), "image/jpeg");
        assert_eq!(clean_mime("not a type"), DEFAULT_MIME);
    }

    #[test]
    fn merges_old_assets_into_the_object_store() {
        let (dir, store) = store();
        let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let old = dir.path().join(OLD_ASSETS_DIR).join("sha256/2c");
        std::fs::create_dir_all(&old).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(old.join(format!("{hash}.png")), b"hello")
            .unwrap_or_else(|err| panic!("{err}"));
        let report = ok(store.merge_old_assets());
        assert_eq!((report.moved, report.removed), (1, true));
        assert!(report.kept.is_empty());
        let object = format!("{OBJECTS_DIR}/2c/{hash}");
        assert_eq!(
            std::fs::read(dir.path().join(&object)).unwrap_or_default(),
            b"hello".to_vec()
        );
        assert_eq!(
            record(dir.path(), &object),
            serde_json::json!({ "mime": "image/png", "size": 5 })
        );
        assert!(!dir.path().join(OLD_ASSETS_DIR).exists());
        // Nothing left: a second run does nothing.
        assert_eq!(ok(store.merge_old_assets()), OldAssets::default());
    }

    #[test]
    fn replaces_an_object_of_the_same_length_but_other_bytes() {
        let (dir, store) = store();
        let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let old = dir.path().join(OLD_ASSETS_DIR).join("sha256/2c");
        std::fs::create_dir_all(&old).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(old.join(hash), b"hello").unwrap_or_else(|err| panic!("{err}"));
        let object = dir.path().join(OBJECTS_DIR).join("2c").join(hash);
        std::fs::create_dir_all(object.parent().unwrap_or(dir.path()))
            .unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(&object, b"HELLO").unwrap_or_else(|err| panic!("{err}"));
        let report = ok(store.merge_old_assets());
        assert_eq!((report.moved, report.removed), (1, true));
        assert_eq!(
            std::fs::read(&object).unwrap_or_default(),
            b"hello".to_vec()
        );
    }

    #[test]
    fn keeps_old_assets_whose_bytes_do_not_match_their_name() {
        let (dir, store) = store();
        let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let old = dir.path().join(OLD_ASSETS_DIR).join("sha256/2c");
        std::fs::create_dir_all(&old).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(old.join(format!("{hash}.png")), b"changed")
            .unwrap_or_else(|err| panic!("{err}"));
        let report = ok(store.merge_old_assets());
        assert_eq!(
            (report.moved, report.removed, report.kept.len()),
            (0, false, 1)
        );
        assert!(old.join(format!("{hash}.png")).is_file());
        assert!(!dir.path().join(OBJECTS_DIR).join("2c").join(hash).exists());
    }

    #[test]
    fn resolves_urls() {
        let (dir, store) = store();
        assert_eq!(
            store.resolve_url("/workspace-files/a/b.png").ok(),
            Some(dir.path().join("a/b.png"))
        );
        assert_eq!(
            store.resolve_url("/uploads/x.png").ok(),
            Some(dir.path().join("uploads/x.png"))
        );
        assert!(store.resolve_url("/workspace-files/../x").is_err());
        assert!(store.resolve_url("https://example.com/a.png").is_err());
    }

    #[test]
    fn manifest_is_created_then_reused() {
        let (dir, store) = store();
        let first = store
            .ensure_manifest()
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(first.workspace_id.len(), 16);
        let second = store
            .ensure_manifest()
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(first, second);
        // A copy of the folder, made another workspace.
        assert_eq!(
            workspace_id_in(dir.path()),
            Some(first.workspace_id.clone())
        );
        let renewed = ok(store.renew_manifest());
        assert_ne!(renewed.workspace_id, first.workspace_id);
        assert_eq!(ok(store.ensure_manifest()), renewed);
    }

    #[test]
    fn keeps_an_old_asset_whose_name_is_cut_inside_a_letter() {
        let (dir, store) = store();
        let old = dir.path().join(OLD_ASSETS_DIR).join("sha256/2c");
        std::fs::create_dir_all(&old).unwrap_or_else(|err| panic!("{err}"));
        let name = format!("{}\u{6587}.png", "a".repeat(63));
        std::fs::write(old.join(&name), b"hello").unwrap_or_else(|err| panic!("{err}"));
        let report = ok(store.merge_old_assets());
        assert_eq!((report.moved, report.kept.len()), (0, 1));
        assert!(old.join(&name).is_file());
    }

    #[test]
    fn a_manifest_that_cannot_be_read_is_put_aside_and_made_anew() {
        let (dir, store) = store();
        ok(store.ensure_manifest());
        let path = dir.path().join(".kition/workspace.json");
        for damaged in ["", "{\"schema_version\": 1, \"works", "[]"] {
            std::fs::write(&path, damaged).unwrap_or_else(|err| panic!("{err}"));
            let made = ok(store.ensure_manifest());
            assert_eq!(ok(store.ensure_manifest()), made);
            let aside = dir.path().join(".kition/workspace.damaged.json");
            assert_eq!(
                std::fs::read_to_string(aside).ok().as_deref(),
                Some(damaged)
            );
        }
        // One of another form is not damaged: it stays as it is.
        let other = "{\"schema_version\": 2, \"workspace_id\": \"x\"}";
        std::fs::write(&path, other).unwrap_or_else(|err| panic!("{err}"));
        assert!(store.ensure_manifest().is_err());
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some(other));
    }
}
