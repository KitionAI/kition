//! The list of workspace folders the user has opened, kept in
//! `workspaces.json` inside the shared data directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::files::iso_time;

const REGISTRY_FILENAME: &str = "workspaces.json";

/// The sample workspace's folder in the home folder, the same name in every language.
pub const SAMPLE_WORKSPACE_FOLDER: &str = "Kition Samples";
/// Why a new workspace was refused: its folder is there and holds something, or a file has its name.
/// The renderer reads this text to say it in the person's language.
pub const FOLDER_TAKEN: &str = "workspace folder already exists and is not empty";
/// Why a new workspace was refused: its name cannot be a folder name on every platform.
pub const INVALID_NAME: &str = "workspace name is not a valid folder name";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Vault {
    pub path: String,
    pub name: String,
    pub added_at: String,
    pub last_opened_at: String,
}

#[derive(Clone, Debug, Default, Serialize)]
struct State {
    vaults: Vec<Vault>,
    active_vault_path: String,
    seeded_default: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Listing {
    pub vaults: Vec<Vault>,
    pub active_vault_path: String,
}

pub struct Registry {
    data_dir: PathBuf,
    file: PathBuf,
    state: State,
    loaded: bool,
    pub was_missing: bool,
}

fn now() -> String {
    iso_time(SystemTime::now())
}

fn basename(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches(['/', '\\']);
    trimmed
        .split(['/', '\\'])
        .rfind(|segment| !segment.is_empty())
        .unwrap_or(trimmed)
        .to_owned()
}

fn sanitize_name(name: &str, fallback: &str) -> String {
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        return trimmed.chars().take(200).collect();
    }
    if fallback.is_empty() {
        "Workspace".to_owned()
    } else {
        fallback.to_owned()
    }
}

/// A new workspace's folder name, or `INVALID_NAME`: one path segment that every platform accepts.
fn folder_name(name: &str) -> io::Result<String> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, INVALID_NAME);
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name.ends_with('.')
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
    {
        return Err(invalid());
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(invalid());
    }
    Ok(name.to_owned())
}

/// Creates `parent/name` for a new workspace. An empty folder of that name is used as it is; a
/// folder that holds anything, or a file of that name, is refused (`FOLDER_TAKEN`) and left alone.
fn create_workspace_folder(parent: &str, name: &str) -> io::Result<PathBuf> {
    let folder = folder_name(name)?;
    if !fs::metadata(parent)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the workspace location must be a directory",
        ));
    }
    let target = Path::new(parent).join(folder);
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_dir() => {
            if fs::read_dir(&target)?.next().is_some() {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, FOLDER_TAKEN));
            }
        }
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, FOLDER_TAKEN)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&target)?,
        Err(error) => return Err(error),
    }
    Ok(target)
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn dedupe(raw: &[Value]) -> Vec<Vault> {
    let mut seen = std::collections::HashSet::new();
    let mut vaults = Vec::new();
    for item in raw {
        let path = text(item, "path").unwrap_or_default().trim().to_owned();
        if path.is_empty() || !seen.insert(path.clone()) {
            continue;
        }
        vaults.push(Vault {
            name: sanitize_name(&text(item, "name").unwrap_or_default(), &basename(&path)),
            added_at: text(item, "added_at").unwrap_or_else(now),
            last_opened_at: text(item, "last_opened_at").unwrap_or_default(),
            path,
        });
    }
    vaults
}

fn sorted(vaults: &[Vault]) -> Vec<Vault> {
    let mut vaults = vaults.to_vec();
    let key = |vault: &Vault| {
        if vault.last_opened_at.is_empty() {
            vault.added_at.clone()
        } else {
            vault.last_opened_at.clone()
        }
    };
    vaults.sort_by_key(|vault| std::cmp::Reverse(key(vault)));
    vaults
}

impl Registry {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            file: data_dir.join(REGISTRY_FILENAME),
            state: State::default(),
            loaded: false,
            was_missing: false,
        }
    }

    pub fn load(&mut self) -> &mut Self {
        if self.loaded {
            return self;
        }
        self.state = match fs::read_to_string(&self.file) {
            Ok(raw) => match serde_json::from_str::<Value>(&raw) {
                Ok(parsed) => {
                    let vaults = parsed
                        .get("vaults")
                        .and_then(Value::as_array)
                        .map(|items| dedupe(items))
                        .unwrap_or_default();
                    let active = text(&parsed, "active_vault_path")
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    State {
                        active_vault_path: if vaults.iter().any(|vault| vault.path == active) {
                            active
                        } else {
                            String::new()
                        },
                        seeded_default: parsed
                            .get("seeded_default")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        vaults,
                    }
                }
                Err(error) => {
                    eprintln!("failed to load workspace registry, resetting: {error}");
                    State::default()
                }
            },
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound {
                    self.was_missing = true;
                } else {
                    eprintln!("failed to load workspace registry, resetting: {error}");
                }
                State::default()
            }
        };
        self.loaded = true;
        self
    }

    pub fn reload(&mut self) -> &mut Self {
        self.loaded = false;
        self.was_missing = false;
        self.load()
    }

    fn save(&self) -> io::Result<()> {
        fs::create_dir_all(&self.data_dir)?;
        let payload = serde_json::to_string_pretty(&self.state).map_err(io::Error::other)?;
        let temporary = self.file.with_extension(format!(
            "json.{}.{}.tmp",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        fs::write(&temporary, payload)?;
        if let Err(error) = fs::rename(&temporary, &self.file) {
            let _ = fs::remove_file(&self.file);
            if let Err(retry) = fs::rename(&temporary, &self.file) {
                let _ = fs::remove_file(&temporary);
                return Err(if retry.kind() == error.kind() {
                    error
                } else {
                    retry
                });
            }
        }
        Ok(())
    }

    pub fn list(&self) -> Listing {
        Listing {
            vaults: sorted(&self.state.vaults),
            active_vault_path: self.state.active_vault_path.clone(),
        }
    }

    /// Adds `path`, or creates the new workspace folder `parent_path/name` and adds that (an
    /// existing folder that is not empty is refused, never written into).
    pub fn add(&mut self, path: &str, parent_path: &str, name: &str) -> io::Result<Vault> {
        self.reload();
        let mut resolved = path.trim().to_owned();
        if resolved.is_empty() {
            let parent = parent_path.trim();
            if parent.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "vault path or (parent_path + name) is required",
                ));
            }
            resolved = create_workspace_folder(parent, name)?
                .to_string_lossy()
                .into_owned();
        } else if !fs::metadata(&resolved)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "vault path must be a directory",
            ));
        }
        let resolved_name = sanitize_name(name, &basename(&resolved));
        if let Some(existing) = self
            .state
            .vaults
            .iter_mut()
            .find(|vault| vault.path == resolved)
        {
            if !name.is_empty() {
                existing.name = resolved_name;
            }
        } else {
            self.state.vaults.push(Vault {
                path: resolved.clone(),
                name: resolved_name,
                added_at: now(),
                last_opened_at: String::new(),
            });
        }
        self.save()?;
        self.find(&resolved)
    }

    /// Adds the sample workspace, `Kition Samples` in `home`, making the folder when it is not
    /// there. A folder that is there is kept as it is, files and all; a file of that name is refused.
    pub fn add_sample(&mut self, home: &Path) -> io::Result<Vault> {
        let target = home.join(SAMPLE_WORKSPACE_FOLDER);
        match fs::metadata(&target) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, FOLDER_TAKEN)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&target)?,
            Err(error) => return Err(error),
        }
        self.add(&target.to_string_lossy(), "", "")
    }

    fn find(&self, path: &str) -> io::Result<Vault> {
        self.state
            .vaults
            .iter()
            .find(|vault| vault.path == path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "vault not found in registry"))
    }

    pub fn remove(&mut self, path: &str) -> io::Result<Listing> {
        self.reload();
        let target = path.trim();
        if target.is_empty() {
            return Ok(self.list());
        }
        self.state.vaults.retain(|vault| vault.path != target);
        if self.state.active_vault_path == target {
            self.state.active_vault_path.clear();
        }
        self.save()?;
        Ok(self.list())
    }

    pub fn rename(&mut self, path: &str, name: &str) -> io::Result<Vault> {
        self.reload();
        let target = path.trim().to_owned();
        let vault = self
            .state
            .vaults
            .iter_mut()
            .find(|vault| vault.path == target)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "vault not found in registry")
            })?;
        vault.name = sanitize_name(name, &vault.name.clone());
        self.save()?;
        self.find(&target)
    }

    pub fn set_active(&mut self, path: &str) -> io::Result<Listing> {
        self.reload();
        let target = path.trim().to_owned();
        if target.is_empty() {
            self.state.active_vault_path.clear();
            self.save()?;
            return Ok(self.list());
        }
        if !self.state.vaults.iter().any(|vault| vault.path == target) {
            self.add(&target, "", "")?;
        }
        if fs::metadata(&target).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "workspace directory does not exist",
            ));
        }
        if let Some(vault) = self
            .state
            .vaults
            .iter_mut()
            .find(|vault| vault.path == target)
        {
            vault.last_opened_at = now();
        }
        self.state.active_vault_path = target;
        self.save()?;
        Ok(self.list())
    }

    pub fn clear_active(&mut self) -> io::Result<Listing> {
        self.reload();
        self.state.active_vault_path.clear();
        self.save()?;
        Ok(self.list())
    }

    /// The workspace the app starts in: the one its window was asked for, else the last active one.
    /// Without `restore` no workspace is active any more (empty).
    pub fn at_launch(&mut self, requested: Option<&str>, restore: bool) -> String {
        if let Some(requested) = requested {
            return requested.to_owned();
        }
        if !restore && let Err(error) = self.clear_active() {
            eprintln!("failed to start without a workspace: {error}");
            self.state.active_vault_path.clear();
        }
        self.active_vault_path().to_owned()
    }

    /// Adds the default workspace once, the first time it exists.
    pub fn seed_default(&mut self, default_path: &Path) -> io::Result<()> {
        self.reload();
        if self.state.seeded_default {
            return Ok(());
        }
        let target = default_path.to_string_lossy().trim().to_owned();
        if target.is_empty() || !fs::metadata(&target).map(|m| m.is_dir()).unwrap_or(false) {
            return Ok(());
        }
        if !self.state.vaults.iter().any(|vault| vault.path == target) {
            self.state.vaults.push(Vault {
                name: sanitize_name("", &basename(&target)),
                path: target,
                added_at: now(),
                last_opened_at: String::new(),
            });
        }
        self.state.seeded_default = true;
        self.save()
    }

    pub fn active_vault_path(&self) -> &str {
        &self.state.active_vault_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_in_the_last_workspace_only_when_asked_to() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let data = dir.path().join("data");
        let last = dir.path().join("last");
        fs::create_dir_all(&last).unwrap_or_else(|err| panic!("{err}"));
        let last = last.to_string_lossy().into_owned();
        let mut registry = Registry::new(&data);
        registry.load();
        registry
            .set_active(&last)
            .unwrap_or_else(|err| panic!("{err}"));

        assert_eq!(registry.at_launch(None, true), last);
        assert_eq!(registry.at_launch(Some("/asked/for"), false), "/asked/for");
        assert_eq!(registry.active_vault_path(), last);

        assert_eq!(registry.at_launch(None, false), "");
        let mut reloaded = Registry::new(&data);
        reloaded.load();
        assert_eq!(reloaded.active_vault_path(), "");
        // It stays in the launcher's list.
        assert_eq!(reloaded.list().vaults[0].path, last);
    }

    #[test]
    fn tracks_vaults_and_the_active_one() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let data = dir.path().join("data");
        let first = dir.path().join("first");
        fs::create_dir_all(&first).unwrap_or_else(|err| panic!("{err}"));
        let first_path = first.to_string_lossy().into_owned();

        let mut registry = Registry::new(&data);
        registry.load();
        assert!(registry.was_missing);
        let vault = registry
            .add(&first_path, "", "")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(vault.name, "first");

        let created = registry
            .add("", &dir.path().to_string_lossy(), "Second")
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(Path::new(&created.path).is_dir());

        registry
            .set_active(&first_path)
            .unwrap_or_else(|err| panic!("{err}"));
        let listing = registry.list();
        assert_eq!(listing.active_vault_path, first_path);
        assert_eq!(listing.vaults[0].path, first_path);

        let renamed = registry
            .rename(&first_path, "  Main  ")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(renamed.name, "Main");

        let mut reloaded = Registry::new(&data);
        reloaded.load();
        assert!(!reloaded.was_missing);
        assert_eq!(reloaded.active_vault_path(), first_path);

        let listing = reloaded
            .remove(&first_path)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(listing.active_vault_path, "");
        assert_eq!(listing.vaults.len(), 1);
    }

    #[test]
    fn creates_a_new_workspace_folder_and_never_writes_into_a_full_one() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let parent = dir.path().to_string_lossy().into_owned();
        let mut registry = Registry::new(&dir.path().join("data"));

        let created = registry
            .add("", &parent, "  Notes  ")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(created.name, "Notes");
        assert_eq!(Path::new(&created.path), dir.path().join("Notes"));
        assert!(Path::new(&created.path).is_dir());

        // An empty folder of that name is used; one that holds a file is refused and kept.
        fs::create_dir_all(dir.path().join("Empty")).unwrap_or_else(|err| panic!("{err}"));
        assert!(registry.add("", &parent, "Empty").is_ok());
        let full = dir.path().join("Full");
        fs::create_dir_all(&full).unwrap_or_else(|err| panic!("{err}"));
        fs::write(full.join("plan.md"), "mine").unwrap_or_else(|err| panic!("{err}"));
        let refused = registry
            .add("", &parent, "Full")
            .err()
            .unwrap_or_else(|| panic!("a full folder was accepted"));
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(refused.to_string(), FOLDER_TAKEN);
        assert_eq!(
            fs::read_to_string(full.join("plan.md")).unwrap_or_else(|err| panic!("{err}")),
            "mine"
        );
        fs::write(dir.path().join("file.txt"), "x").unwrap_or_else(|err| panic!("{err}"));
        assert!(registry.add("", &parent, "file.txt").is_err());
        assert!(
            !registry
                .list()
                .vaults
                .iter()
                .any(|vault| vault.path.ends_with("Full") || vault.path.ends_with("file.txt"))
        );

        for name in [
            "", " ", ".", "..", "a/b", "a\\b", "x:y", "dot.", "CON", "com1", "nul.txt",
        ] {
            let error = registry
                .add("", &parent, name)
                .err()
                .unwrap_or_else(|| panic!("{name:?} was accepted"));
            assert_eq!(error.to_string(), INVALID_NAME, "{name:?}");
        }
        // A missing location is not made.
        assert!(
            registry
                .add("", &dir.path().join("missing").to_string_lossy(), "New")
                .is_err()
        );
        assert!(!dir.path().join("missing").exists());
    }

    #[test]
    fn adds_the_sample_workspace_and_keeps_what_is_in_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap_or_else(|err| panic!("{err}"));
        let mut registry = Registry::new(&dir.path().join("data"));

        let sample = registry
            .add_sample(&home)
            .unwrap_or_else(|err| panic!("{err}"));
        let folder = home.join(SAMPLE_WORKSPACE_FOLDER);
        assert_eq!(Path::new(&sample.path), folder);
        assert_eq!(sample.name, SAMPLE_WORKSPACE_FOLDER);
        assert!(folder.is_dir());

        // The second time the folder and its files are kept, and the list holds it once.
        fs::write(folder.join("edited.md"), "mine").unwrap_or_else(|err| panic!("{err}"));
        let again = registry
            .add_sample(&home)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(again.path, sample.path);
        assert_eq!(
            fs::read_to_string(folder.join("edited.md")).unwrap_or_else(|err| panic!("{err}")),
            "mine"
        );
        assert_eq!(registry.list().vaults.len(), 1);

        // A file in the way is refused and kept.
        let other = dir.path().join("other");
        fs::create_dir_all(&other).unwrap_or_else(|err| panic!("{err}"));
        fs::write(other.join(SAMPLE_WORKSPACE_FOLDER), "file")
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(registry.add_sample(&other).is_err());
        assert!(other.join(SAMPLE_WORKSPACE_FOLDER).is_file());
    }

    #[test]
    fn seeds_the_default_vault_once() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let default = dir.path().join("workspace");
        let mut registry = Registry::new(dir.path());
        registry
            .seed_default(&default)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(registry.list().vaults.is_empty());
        fs::create_dir_all(&default).unwrap_or_else(|err| panic!("{err}"));
        registry
            .seed_default(&default)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .remove(&default.to_string_lossy())
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .seed_default(&default)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(registry.list().vaults.is_empty());
    }
}
