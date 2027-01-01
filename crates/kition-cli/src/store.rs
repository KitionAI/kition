// Copied from kition-sdk crates/kition-cli/src/store.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The kit store: `kits/<kit>/<version>/` in the Kition home, each holding the kit's `kit.json`
//! and its executable (`kition-<kit>`, `.exe` on Windows). No links and no index file: the folders
//! are the truth, so another program (Kition's desktop app) adds a kit by putting a complete
//! version folder in place with one rename, and `kition` sees it.
//!
//! - A version is installed when its folder is complete: a `kit.json` whose `id` is
//!   `kit.<kit>` and whose `version` is the folder's name, and the executable it names
//!   (`headless.executable`) beside it. Anything else in `kits/` is not a kit and is left alone.
//! - The version in use is the one `kits/<kit>/pinned` names, when that one is installed;
//!   else the newest installed (semver).
//! - Installing downloads into the home's `tmp/`, checks the size and SHA-256 the index gives,
//!   unpacks there (refusing any entry that is not a plain file or folder inside the archive),
//!   checks the unpacked `kit.json` against the index, and then renames the finished folder into
//!   `kits/<kit>/<version>/`. A failed or interrupted install leaves nothing in `kits/`; two
//!   processes installing the same version both end with the one folder that won the rename.
//! - A program that runs kits for as long as it runs keeps their versions here ([`Store::keep`]): it
//!   holds `locks/<kit>-<version>.use`, shared. A version is deleted or replaced only by a program that
//!   has that file alone: an upgrade leaves a version it cannot have alone, and the one Kition Desktop
//!   wants (`host_pins.rs`), and removing the kit is refused while a program uses it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use semver::Version;
use serde_json::Value;

use crate::home::{Home, NotHeld, executable_name, hold, hold_alone, no_link, read_small};
use crate::host_pins::HostPins;
use crate::index::{IndexKit, Loaded};
use crate::resources::OWN_FOLDER;

/// The most an archive may unpack to.
const UNPACKED_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

/// The file that names a kit's pinned version.
const PINNED: &str = "pinned";
/// What the name of that file begins with while it is written.
const PINNING: &str = ".pin";

/// An installed version of a kit.
#[derive(Clone, Debug)]
pub struct Installed {
    /// Short name: `note`.
    pub name: String,
    pub version: Version,
    pub folder: PathBuf,
    /// Its `kit.json`, as found.
    pub manifest: String,
    pub executable: PathBuf,
    /// `headless.protocol`, when its `kit.json` says.
    pub protocol: Option<String>,
}

/// What came of [`Store::keep`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The version stays here until this process ends.
    Held,
    /// It is gone.
    Gone,
    /// It is here and nothing holds it, for the reason given: the disk has no locks, or takes no file. No
    /// program deletes a version there by itself; a person's `kition kit remove` does.
    NotPossible(String),
}

/// A kit in the store: its installed versions, newest first, and the one in use.
#[derive(Clone, Debug)]
pub struct StoredKit {
    pub name: String,
    pub versions: Vec<Installed>,
    pub pinned: Option<Version>,
}

impl StoredKit {
    /// The version in use: the pinned one when installed, else the newest.
    pub fn in_use(&self) -> Option<&Installed> {
        self.pinned.as_ref().and_then(|pinned| self.versions.iter().find(|installed| &installed.version == pinned)).or_else(|| self.versions.first())
    }

    /// The version a person pinned, when it is in use.
    pub fn chosen(&self) -> Option<&Version> {
        self.in_use().map(|installed| &installed.version).filter(|version| self.pinned.as_ref() == Some(*version))
    }
}

/// What an install did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed(Version),
    /// That version was installed already (by this program or another).
    Present(Version),
}

impl Outcome {
    pub fn version(&self) -> &Version {
        match self {
            Self::Installed(version) | Self::Present(version) => version,
        }
    }
}

/// The kit store in a Kition home. What changes a kit in it holds the kit meanwhile ([`Store::hold`]).
#[derive(Clone, Debug)]
pub struct Store {
    home: Home,
}

/// A kit that no other program changes until this is dropped ([`Store::hold`]). Its versions, the
/// pinned one and its editors change through it alone; [`Store`]'s methods hold the kit for one change.
#[derive(Debug)]
pub struct Held {
    store: Store,
    name: String,
    _lock: std::fs::File,
}

fn read_version(folder: &Path, name: &str) -> Option<Installed> {
    let version = Version::parse(folder.file_name()?.to_str()?).ok()?;
    let manifest = read_small(&folder.join("kit.json")).ok()?;
    let value: Value = serde_json::from_str(&manifest).ok()?;
    if value.get("id").and_then(Value::as_str) != Some(&format!("kit.{name}"))
        || value.get("version").and_then(Value::as_str) != Some(&version.to_string())
    {
        return None;
    }
    let executable = folder.join(executable_name(value.pointer("/headless/executable").and_then(Value::as_str)?));
    if !executable.is_file() {
        return None;
    }
    let protocol = value.pointer("/headless/protocol").and_then(Value::as_str).map(str::to_owned);
    Some(Installed { name: name.to_owned(), version, folder: folder.to_path_buf(), manifest, executable, protocol })
}

fn hidden(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_none_or(|name| name.starts_with('.'))
}

impl Store {
    pub fn new(home: Home) -> Self {
        Self { home }
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    fn kit_folder(&self, name: &str) -> PathBuf {
        self.home.kits().join(name)
    }

    /// The file that the programs using `version` of the kit `name` hold. It is not in the kit's folder,
    /// which goes with the kit.
    fn used(&self, name: &str, version: &Version) -> PathBuf {
        let _ = std::fs::create_dir_all(self.home.locks());
        self.home.locks().join(format!("{name}-{version}.use"))
    }

    /// Keeps `installed` here until this process ends, whatever other programs do to the kit. An error
    /// when another program deletes it now and is not done in time.
    pub fn keep(&self, installed: &Installed) -> Result<Kept, String> {
        static KEPT: Mutex<BTreeMap<PathBuf, File>> = Mutex::new(BTreeMap::new());
        let (name, version) = (&installed.name, &installed.version);
        let file = self.used(name, version);
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        let held = if kept.contains_key(&file) { Ok(()) } else { hold(&file).map(|held| drop(kept.insert(file.clone(), held))) };
        // Looked at once it is held: another program may have deleted it until then.
        if read_version(&installed.folder, name).is_none() {
            kept.remove(&file);
            return Ok(Kept::Gone);
        }
        match held {
            Ok(()) => Ok(Kept::Held),
            Err(NotHeld::NotPossible(why)) => Ok(Kept::NotPossible(why.to_string())),
            Err(NotHeld::Taken) => Err(format!("{name} {version} is being deleted by another program: try again in a moment")),
        }
    }

    /// The kit `name` as the store holds it; `None` when no version of it is installed.
    pub fn kit(&self, name: &str) -> Option<StoredKit> {
        let folder = self.kit_folder(name);
        let mut versions: Vec<Installed> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && !hidden(path))
            .filter_map(|path| read_version(&path, name))
            .collect();
        if versions.is_empty() {
            return None;
        }
        versions.sort_by(|a, b| b.version.cmp(&a.version));
        let pinned = read_small(&folder.join(PINNED)).ok().and_then(|text| Version::parse(text.trim()).ok());
        Some(StoredKit { name: name.to_owned(), versions, pinned })
    }

    /// Every kit with an installed version, by name.
    pub fn list(&self) -> Vec<StoredKit> {
        let mut names: Vec<String> = std::fs::read_dir(self.home.kits())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && !hidden(path))
            .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
            .collect();
        names.sort();
        names.iter().filter_map(|name| self.kit(name)).collect()
    }

    /// [`Held::pin`] of the kit `name`.
    pub fn pin(&self, name: &str, version: Option<&Version>) -> Result<(), String> {
        self.hold(name, &mut || {})?.pin(version)
    }

    /// The version of `kit` to install: `wanted`, or the newest that speaks this program's
    /// protocol and has an archive for `platform`. Refuses, saying what to do, a version that
    /// speaks another protocol.
    pub fn choose(name: &str, kit: &IndexKit, wanted: Option<&Version>, platform: &str) -> Result<Version, String> {
        let ours = crate::protocol();
        let speaks = |protocol: &str| speaks(name, protocol);
        if let Some(wanted) = wanted {
            let entry = kit.versions.iter().find(|(version, _)| Version::parse(version).ok().as_ref() == Some(wanted)).map(|(_, entry)| entry);
            let Some(entry) = entry else {
                let known: Vec<String> = kit.versions().iter().map(|(version, _)| version.to_string()).collect();
                return Err(format!("{name} {wanted} is not in the kit index; its versions are {}", known.join(", ")));
            };
            speaks(&entry.protocol).map_err(|why| format!("{name} {wanted} cannot be installed: {why}"))?;
            if !entry.platforms.contains_key(platform) {
                return Err(format!(
                    "{name} {wanted} has no build for {platform}; it is built for {}",
                    entry.platforms.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            return Ok(wanted.clone());
        }
        let versions = kit.versions();
        if let Some((version, _)) = versions.iter().find(|(_, entry)| entry.protocol == ours && entry.platforms.contains_key(platform)) {
            return Ok(version.clone());
        }
        match versions.iter().find(|(_, entry)| entry.platforms.contains_key(platform)) {
            Some((version, entry)) => Err(format!("{name} {version} cannot be installed: {}", speaks(&entry.protocol).err().unwrap_or_default())),
            None => Err(format!("{name} has no build for {platform} in the kit index")),
        }
    }

    /// The kit `name` of the index `loaded`, by its short name.
    pub fn listed<'a>(loaded: &'a Loaded, name: &str) -> Result<(&'a str, &'a IndexKit), String> {
        loaded.index.kit(name).ok_or_else(|| {
            let known: Vec<&str> = loaded.index.kits.keys().map(String::as_str).collect();
            format!("no kit named `{name}` is in the kit index; it lists {}", if known.is_empty() { "none".to_owned() } else { known.join(", ") })
        })
    }

    /// [`Held::install`] of the kit `name`; answers its short name too.
    pub fn install(&self, loaded: &Loaded, name: &str, wanted: Option<&Version>) -> Result<(String, Outcome), String> {
        let (name, _) = Self::listed(loaded, name)?;
        let outcome = self.hold(name, &mut || {})?.install(loaded, wanted, &mut |_, _| {})?;
        Ok((name.to_owned(), outcome))
    }

    /// [`Held::remove`] of the kit `name`.
    pub fn remove(&self, name: &str) -> Result<Vec<Version>, String> {
        self.remove_waiting(name, &mut || {})
    }

    /// [`Store::remove`]; `waiting` is [`Store::hold`]'s.
    pub fn remove_waiting(&self, name: &str, waiting: &mut dyn FnMut()) -> Result<Vec<Version>, String> {
        if self.kit(name).is_none() {
            return Err(format!("{name} is not installed"));
        }
        self.hold(name, waiting)?.remove()
    }

    /// Holds the kit `name` until the answer is dropped: an install or upgrade puts a version in use
    /// and removes the versions and editors it replaces as one change, so another program never takes
    /// away a part of the version this one just put there. `waiting` is called when another holds it,
    /// before this one waits; what was read of the kit before that is read again. Refused when the kit's
    /// folder is a link ([`no_link`]): whatever changes a kit holds it first, so nothing changes in the
    /// folder that one leads to.
    pub fn hold(&self, name: &str, waiting: &mut dyn FnMut()) -> Result<Held, String> {
        if !crate::index::short_name(name) {
            return Err(format!("`{name}` is no kit's name: lowercase letters and digits, a letter first"));
        }
        let file = self.home.locks().join(format!("{name}.lock"));
        let failed = |error: std::io::Error| format!("cannot lock {}: {error}", file.display());
        std::fs::create_dir_all(self.home.locks()).map_err(failed)?;
        // For reading too: a pipe in its place is then not waited for.
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&file).map_err(failed)?;
        match lock.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => {
                waiting();
                lock.lock().map_err(failed)?;
            }
            // A home on a file system without locks is one program's at a time, as every write to it is.
            Err(std::fs::TryLockError::Error(error)) if !keeps_no_locks(&error) => return Err(failed(error)),
            _ => {}
        }
        no_link(&self.kit_folder(name))?;
        Ok(Held { store: self.clone(), name: name.to_owned(), _lock: lock })
    }

    /// [`Held::prune`] of the kit `name`; none is removed of one that cannot be held.
    pub fn prune(&self, name: &str) -> Vec<Version> {
        self.hold(name, &mut || {}).map(|held| held.prune()).unwrap_or_default()
    }

    /// Puts a kit built or copied here into the store, with the checks and the one-rename move of
    /// an install from the index. `path` is a kit archive laid out like the index's (a `.tar.gz`
    /// with `kit.json` and the executable at its top), a folder holding `kit.json` and the
    /// executable, or a kit executable whose `kit.json` is the nearest one above it naming it
    /// (`headless.executable`), as `--kit` finds it. A kit of another Kit Process Protocol is
    /// refused as an install from the index is.
    pub fn add(&self, path: &Path) -> Result<(String, Outcome), String> {
        self.add_waiting(path, &mut |_| {})
    }

    /// [`Store::add`]; `waiting` is told the kit's name when another program holds it ([`Store::hold`]).
    pub fn add_waiting(&self, path: &Path, waiting: &mut dyn FnMut(&str)) -> Result<(String, Outcome), String> {
        self.home.sweep();
        let work = self.home.work("add")?;
        let done = self.add_in(&work, path, waiting);
        let _ = std::fs::remove_dir_all(&work);
        done
    }

    fn add_in(&self, work: &Path, path: &Path, waiting: &mut dyn FnMut(&str)) -> Result<(String, Outcome), String> {
        let shown = path.display();
        let staged = work.join("kit");
        std::fs::create_dir_all(&staged).map_err(|error| error.to_string())?;
        let copy = |from: &Path, name: &str| {
            std::fs::copy(from, staged.join(name)).map(|_| ()).map_err(|error| format!("cannot copy {}: {error}", from.display()))
        };
        // The files kept beside its kit.json, at their paths.
        let copy_kept_files = |folder: &Path| -> Result<(), String> {
            for name in KEPT_FILES {
                let from = folder.join(name);
                if from.is_file() {
                    std::fs::create_dir_all(staged.join(name).parent().unwrap_or(&staged)).map_err(|error| error.to_string())?;
                    copy(&from, name)?;
                }
            }
            Ok(())
        };
        if path.is_dir() {
            let text = new_manifest(path).map_err(|why| format!("{shown}: {why}"))?;
            let executable = executable_name(&manifest_executable(&text).map_err(|why| format!("{shown}: {why}"))?);
            if !path.join(&executable).is_file() {
                return Err(format!("{shown}: it has no {executable} beside its kit.json"));
            }
            copy(&path.join("kit.json"), "kit.json")?;
            copy(&path.join(&executable), &executable)?;
            copy_kept_files(path)?;
        } else if path.is_file() {
            if gzip(path) {
                unpack(path, &staged).map_err(|why| format!("{shown}: {why}: refused"))?;
            } else {
                let (manifest, text) = kition_kits::definitions::manifest_file_beside(path).ok_or_else(|| {
                    format!("{shown}: no kit.json above it names it (`headless.executable`); give the kit's archive or the folder holding kit.json and the executable")
                })?;
                let executable = executable_name(&manifest_executable(&text).map_err(|why| format!("{shown}: {why}"))?);
                std::fs::write(staged.join("kit.json"), &text).map_err(|error| error.to_string())?;
                copy(path, &executable)?;
                if let Some(folder) = manifest.parent() {
                    copy_kept_files(folder)?;
                }
            }
        } else {
            return Err(format!("{shown}: no such file or folder"));
        }
        let text = new_manifest(&staged).map_err(|why| format!("{shown}: {why}: refused"))?;
        let manifest: Value = serde_json::from_str(&text).map_err(|error| format!("{shown}: its kit.json is not JSON: {error}: refused"))?;
        let field = |pointer: &str| manifest.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned();
        let id = field("/id");
        let name = id
            .strip_prefix("kit.")
            .filter(|name| crate::index::short_name(name))
            .map(str::to_owned)
            .ok_or_else(|| format!("{shown}: its kit.json's id `{id}` is not kit.<name>, the name lowercase letters and digits: refused"))?;
        let version = Version::parse(&field("/version"))
            .map_err(|_| format!("{shown}: its kit.json's version `{}` is not a version (semver): refused", field("/version")))?;
        let protocol = field("/headless/protocol");
        if protocol.is_empty() {
            return Err(format!("{shown}: its kit.json names no protocol (`headless.protocol`): refused"));
        }
        speaks(&name, &protocol).map_err(|why| format!("{name} {version} cannot be installed: {why}"))?;
        check_unpacked(&staged, &id, &version, &protocol).map_err(|why| format!("{shown}: {why}: refused"))?;
        // The files the kit was carried here with go where every kit reads them; its own folder
        // keeps none.
        let carried = [staged.join(OWN_FOLDER), path.join(OWN_FOLDER), path.with_file_name(OWN_FOLDER)];
        // The kit first: another program may have it for as long as a download takes.
        let held = self.hold(&name, &mut || waiting(&name))?;
        // Until the kit is in its place nothing lists them.
        let _sharing = self.home.share_resources()?;
        if let Some(lock) = kition_resources::Lock::beside(&staged).map_err(|why| format!("{shown}: {why}: refused"))? {
            let home = kition_resources::Folder::new(self.home.resources());
            for folder in carried.iter().filter(|folder| folder.is_dir()) {
                home.take(&kition_resources::Folder::new(folder), &lock).map_err(|why| format!("{shown}: {why}"))?;
            }
        }
        let _ = std::fs::remove_dir_all(&carried[0]);
        let outcome = if held.has(&version) { Outcome::Present(version) } else { held.place(&staged, &version)? };
        Ok((name, outcome))
    }

    /// Writes the version in use of `name` into the folder `out` as a kit archive laid out like the
    /// index's, `kition-<kit>-<version>-<platform>.tar.gz` (kit.json and the executable at its
    /// top), for [`Store::add`] on another machine; answers its path. It has the resources of the kit
    /// that are in the home too (`resources/`); one that comes with the kit and is not there is a
    /// mistake, as the other machine may have no network.
    pub fn pack(&self, name: &str, out: &Path) -> Result<PathBuf, String> {
        let kit = self
            .kit(name)
            .ok_or_else(|| format!("{name} is not installed: install it with `kition kit install {name}` or `kition kit add <path>`"))?;
        let installed = kit.in_use().ok_or_else(|| format!("{name} has no version in use"))?;
        let manifest: Value = serde_json::from_str(&installed.manifest).map_err(|error| format!("{name}: its kit.json is not JSON: {error}"))?;
        let executable = executable_name(manifest.pointer("/headless/executable").and_then(Value::as_str).unwrap_or_default());
        std::fs::create_dir_all(out).map_err(|error| format!("cannot write {}: {error}", out.display()))?;
        let file = out.join(format!("kition-{name}-{}-{}.tar.gz", installed.version, crate::home::platform()));
        let scratch = crate::fetch::scratch(out, ".kition-pack");
        let manifest_file = installed.folder.join("kit.json");
        let mut kept: Vec<(String, PathBuf)> =
            KEPT_FILES.iter().map(|name| ((*name).to_owned(), installed.folder.join(name))).filter(|(_, path)| path.is_file()).collect();
        if let Some(lock) = kition_resources::Lock::beside(&installed.folder)? {
            let home = kition_resources::Folder::new(self.home.resources());
            for file in &lock.files {
                if home.has(file) {
                    kept.push((format!("{OWN_FOLDER}/{}", file.name()), home.path(file)));
                } else if file.install == kition_resources::Install::Kit {
                    return Err(format!("{} of {name} is not here: get it with `kition resources fetch {name}`", file.path));
                }
            }
        }
        let mut files: Vec<(&str, &Path, u32)> = vec![("kit.json", &manifest_file, 0o644), (&executable, &installed.executable, 0o755)];
        files.extend(kept.iter().map(|(name, path)| (name.as_str(), path.as_path(), 0o644)));
        let written = write_archive(&scratch, &files).and_then(|()| std::fs::rename(&scratch, &file).map_err(|error| error.to_string()));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&scratch);
            return Err(format!("cannot write {}: {error}", file.display()));
        }
        Ok(file)
    }
}

impl Held {
    /// The kit as the store holds it now; `None` when no version of it is installed.
    pub fn kit(&self) -> Option<StoredKit> {
        self.store.kit(&self.name)
    }

    /// The kit's short name.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn folder(&self) -> PathBuf {
        self.store.kit_folder(&self.name)
    }

    fn has(&self, version: &Version) -> bool {
        self.kit().is_some_and(|stored| stored.versions.iter().any(|installed| &installed.version == version))
    }

    /// Pins `version` (it is used even when a newer one is installed), or, with `None`, unpins the kit.
    pub fn pin(&self, version: Option<&Version>) -> Result<(), String> {
        let (name, file) = (&self.name, self.folder().join(PINNED));
        match version {
            None => match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot unpin {name}: {error}")),
                _ => Ok(()),
            },
            Some(version) => {
                let scratch = crate::fetch::scratch(&self.folder(), PINNING);
                std::fs::write(&scratch, format!("{version}\n"))
                    .and_then(|()| std::fs::rename(&scratch, &file))
                    .map_err(|error| format!("cannot pin {name}: {error}"))
            }
        }
    }

    /// Installs version `wanted` (or the newest that this program can run) from the index `loaded`,
    /// for this machine's platform, telling `progress` the bytes downloaded and the archive's size as
    /// the download goes.
    pub fn install(&self, loaded: &Loaded, wanted: Option<&Version>, progress: &mut dyn FnMut(u64, u64)) -> Result<Outcome, String> {
        let (name, kit) = Store::listed(loaded, &self.name)?;
        let platform = crate::home::platform();
        let version = Store::choose(name, kit, wanted, &platform)?;
        if self.has(&version) {
            return Ok(Outcome::Present(version));
        }
        let entry = &kit.versions[&version.to_string()];
        let archive = &entry.platforms[&platform];
        self.store.home.sweep();
        let work = self.store.home.work(&format!("install-{name}-{version}"))?;
        let done = self.install_in(&work, &loaded.registries, kit, &version, entry, archive, progress);
        let _ = std::fs::remove_dir_all(&work);
        done
    }

    #[allow(clippy::too_many_arguments)]
    fn install_in(
        &self,
        work: &Path,
        registries: &kition_resources::registry::Registries,
        kit: &IndexKit,
        version: &Version,
        entry: &crate::index::IndexVersion,
        archive: &crate::index::Archive,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Outcome, String> {
        let file = work.join("package.tgz");
        let size = archive.size;
        kition_resources::registry::download(registries, &archive.package, &version.to_string(), size, &archive.integrity, &file, &mut |done| {
            progress(done, size)
        })?;
        let shown = format!("{}@{version}", archive.package);
        let unpacked = work.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|error| error.to_string())?;
        unpack(&file, &unpacked).map_err(|why| format!("{shown}: {why}: refused"))?;
        let root = npm_root(&unpacked, &archive.package, version).map_err(|why| format!("{shown}: {why}: refused"))?;
        check_unpacked(&root, &kit.id, version, &entry.protocol).map_err(|why| format!("{shown}: {why}: refused"))?;
        let ready = work.join(version.to_string());
        std::fs::rename(&root, &ready).map_err(|error| error.to_string())?;
        self.place(&ready, version)
    }

    /// Moves the checked version folder `unpacked` into `kits/<name>/<version>/` with one rename.
    fn place(&self, unpacked: &Path, version: &Version) -> Result<Outcome, String> {
        let (name, target_folder) = (&self.name, self.folder());
        std::fs::create_dir_all(&target_folder).map_err(|error| format!("cannot write {}: {error}", target_folder.display()))?;
        let target = target_folder.join(version.to_string());
        let broken = target.exists() && read_version(&target, name).is_none();
        let _alone = if broken { Some(self.alone(version)) } else { None }.transpose().map_err(|why| match why {
            NotHeld::Taken => self.taken(version),
            NotHeld::NotPossible(why) => {
                let target = target.display();
                format!("{target} is not a complete {name}, and whether a program uses it cannot be told ({why}): close the programs that may use it, move that folder elsewhere, then try again")
            }
        })?;
        if broken {
            // Not a complete version (left by hand, or by a program that does not rename into
            // place): set it aside rather than mix files into it. What is in it may be a person's.
            if let Some(kept) = self.store.home.keep_aside(&target, &format!("{name}-{version}"))? {
                eprintln!("kition: {} was not a complete {name}: what was in it is in {}", target.display(), kept.display());
            }
        }
        match std::fs::rename(unpacked, &target) {
            Ok(()) => Ok(Outcome::Installed(version.clone())),
            Err(_) if read_version(&target, name).is_some() => Ok(Outcome::Present(version.clone())),
            Err(error) => Err(format!("cannot move {name} {version} into {}: {error}", target.display())),
        }
    }

    /// Has `version` alone, so that no program uses it or starts to, until the answer is dropped.
    fn alone(&self, version: &Version) -> Result<File, NotHeld> {
        hold_alone(&self.store.used(&self.name, version))
    }

    fn taken(&self, version: &Version) -> String {
        let name = &self.name;
        format!("{name} {version} is in use by a program that is running (an agent's kition, kition gateway): close it and try again")
    }

    /// Removes every version; answers the versions removed. The kit's folder leaves `kits/` with one
    /// rename, so no half-removed kit stays behind. Refused while a program uses one of them. Where that
    /// cannot be told, for the disk has no locks, a person's word is enough, and it is said.
    pub fn remove(&self) -> Result<Vec<Version>, String> {
        if self.kit().is_none() {
            return Err(format!("{} is not installed", self.name));
        }
        self.clear()
    }

    /// [`Held::remove`] of whatever is kept of the kit: one with no version may still have an editor. Refused
    /// when the folder has something that no kition puts there, which is somebody's. What has a version's name
    /// and is no complete version may hold a person's files as well: it goes to `kept/`, as when that version
    /// is installed, and it is said.
    pub fn clear(&self) -> Result<Vec<Version>, String> {
        let name = &self.name;
        // Before anything moves: without it the kit's folder could not go at the end.
        self.store.home.work_folder()?;
        let versions = self.kit().map(|kit| kit.versions).unwrap_or_default();
        let entries = |folder: &Path| -> Result<Vec<(PathBuf, String)>, String> {
            let failed = |error: std::io::Error| format!("cannot read {}: {error}", folder.display());
            let found = std::fs::read_dir(folder)
                .map_err(failed)?
                .map(|entry| entry.map(|entry| (entry.path(), entry.file_name().to_string_lossy().into_owned())));
            found.collect::<Result<_, _>>().map_err(failed)
        };
        let not_ours = |path: &Path| format!("{} is not of {name}: put it elsewhere, then try again", path.display());
        let (mut alone, mut incomplete) = (Vec::new(), Vec::new());
        for (path, kept) in entries(&self.folder())? {
            if kept == crate::editors::UI_FOLDER {
                if !std::fs::symlink_metadata(&path).is_ok_and(|there| there.is_dir()) {
                    return Err(not_ours(&path));
                }
                for (path, kept) in entries(&path)? {
                    match Version::parse(&kept) {
                        Ok(version) if !crate::editors::complete(&path, name) => incomplete.push((path, format!("{name}-{version}-editor"))),
                        Ok(_) => {}
                        Err(_) if of_the_system(&kept) => {}
                        Err(_) => return Err(not_ours(&path)),
                    }
                }
                continue;
            }
            // A version whose kit.json is gone may be in use as well as a whole one.
            let Ok(version) = Version::parse(&kept) else {
                if kept == PINNED || kept.starts_with(PINNING) || of_the_system(&kept) {
                    continue;
                }
                return Err(not_ours(&path));
            };
            match self.alone(&version) {
                Ok(file) => alone.push(file),
                Err(NotHeld::Taken) => return Err(self.taken(&version)),
                Err(NotHeld::NotPossible(why)) => {
                    eprintln!("kition: whether a program uses {name} {version} cannot be told ({why}): removing it all the same");
                }
            }
            if read_version(&path, name).is_none() {
                incomplete.push((path, format!("{name}-{version}")));
            }
        }
        for (path, called) in incomplete {
            if let Some(kept) = self.store.home.keep_aside(&path, &called)? {
                eprintln!("kition: {} was not a complete {name}: what was in it is in {}", path.display(), kept.display());
            }
        }
        let work = self.store.home.work(&format!("remove-{name}"))?;
        let removed = std::fs::rename(self.folder(), work.join(name))
            .map_err(|error| format!("cannot remove {name}: {error}; if a program is running it (an MCP server, Kition), close it and try again"));
        let _ = std::fs::remove_dir_all(&work);
        removed?;
        Ok(versions.into_iter().map(|installed| installed.version).collect())
    }

    /// Removes the versions other than the one in use and the one Kition Desktop wants; answers those
    /// removed. One a running program uses stays, and goes next time; on a disk without locks all stay.
    pub fn prune(&self) -> Vec<Version> {
        let Some(kit) = self.kit() else { return Vec::new() };
        let wanted = HostPins::read(&self.store.home).and_then(|app| app.wanted(&self.name));
        let keep = [kit.in_use().map(|installed| installed.version.clone()), wanted];
        let mut removed = Vec::new();
        for installed in kit.versions.iter().filter(|installed| !keep.iter().flatten().any(|version| version == &installed.version)) {
            let Ok(_alone) = self.alone(&installed.version) else { continue };
            let Ok(work) = self.store.home.work(&format!("remove-{}-{}", self.name, installed.version)) else { break };
            if std::fs::rename(&installed.folder, work.join(installed.version.to_string())).is_ok() {
                removed.push(installed.version.clone());
            }
            let _ = std::fs::remove_dir_all(&work);
        }
        removed
    }
}

/// A file that the system leaves in a folder it shows or keeps on a disk of another kind: nobody's work.
fn of_the_system(name: &str) -> bool {
    matches!(name, ".DS_Store" | "desktop.ini" | "Thumbs.db") || name.starts_with("._")
}

/// The path of an archive entry inside the folder it unpacks to: relative, with no `..`, no root
/// and no drive. `None` for one that would land elsewhere.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

/// Unpacks the `.tar.gz` `archive` into `to`: plain files and folders only, each inside `to`.
pub fn unpack(archive: &Path, to: &Path) -> Result<(), String> {
    unpack_within(archive, to, UNPACKED_LIMIT)
}

/// [`unpack`], of at most `limit` bytes: the ones written are counted, whatever sizes the archive claims.
fn unpack_within(archive: &Path, to: &Path, limit: u64) -> Result<(), String> {
    let file = std::fs::File::open(archive).map_err(|error| error.to_string())?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut left = limit;
    for entry in tar.entries().map_err(|error| format!("not a .tar.gz archive: {error}"))? {
        let mut entry = entry.map_err(|error| format!("not a .tar.gz archive: {error}"))?;
        let raw = entry.path().map_err(|error| format!("an entry's path is unreadable: {error}"))?.into_owned();
        let Some(relative) = inside(&raw) else {
            if raw.components().all(|component| component == Component::CurDir) {
                continue;
            }
            return Err(format!("the entry `{}` would be written outside the kit's folder", raw.display()));
        };
        let target = to.join(&relative);
        match entry.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&target).map_err(|error| error.to_string())?,
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                let over = || format!("it unpacks to more than {limit} bytes");
                if entry.size() > left {
                    return Err(over());
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                let mut out = std::fs::File::create(&target).map_err(|error| error.to_string())?;
                let written = std::io::copy(&mut (&mut entry).take(left.saturating_add(1)), &mut out)
                    .map_err(|error| format!("unpacking `{}` failed: {error}", relative.display()))?;
                left = left.checked_sub(written).ok_or_else(over)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = entry.header().mode().unwrap_or(0o644) & 0o755;
                    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode | 0o600)).map_err(|error| error.to_string())?;
                }
            }
            tar::EntryType::XGlobalHeader | tar::EntryType::XHeader | tar::EntryType::GNULongName => {}
            other => return Err(format!("the entry `{}` is a {other:?}, not a file or folder", raw.display())),
        }
    }
    Ok(())
}

/// The files of the npm package unpacked into `unpacked`: its folder `package/`, whose
/// `package.json` must name `package` at `version` (the package the index lists, nothing else),
/// and which holds nothing else of npm's once that is checked and taken away.
pub(crate) fn npm_root(unpacked: &Path, package: &str, version: &Version) -> Result<PathBuf, String> {
    let root = unpacked.join("package");
    let others: Vec<String> = std::fs::read_dir(unpacked)
        .map_err(|error| error.to_string())?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "package")
        .collect();
    if !root.is_dir() || !others.is_empty() {
        return Err("it is not an npm package (one folder `package/` at its top)".to_owned());
    }
    let text = std::fs::read_to_string(root.join("package.json")).map_err(|_| "it has no package/package.json".to_owned())?;
    let manifest: Value = serde_json::from_str(&text).map_err(|error| format!("its package.json is not JSON: {error}"))?;
    let field = |name: &str| manifest.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
    if field("name") != package || field("version") != version.to_string() {
        return Err(format!("its package.json is {}@{}, and the kit index lists {package}@{version}", field("name"), field("version")));
    }
    std::fs::remove_file(root.join("package.json")).map_err(|error| error.to_string())?;
    Ok(root)
}

/// Whether this program speaks `protocol`, a kit's (`name`); else why not and what to do.
pub fn speaks(name: &str, protocol: &str) -> Result<(), String> {
    let ours = crate::protocol();
    if protocol == ours {
        return Ok(());
    }
    Err(format!(
        "it speaks {protocol}, and this kition {} speaks {ours}: install a version of the kit that speaks {ours} (`kition kit install {name}`)",
        crate::VERSION
    ))
}

/// The executable a kit.json names (`headless.executable`), without a folder.
fn manifest_executable(text: &str) -> Result<String, String> {
    let manifest: Value = serde_json::from_str(text).map_err(|error| format!("its kit.json is not JSON: {error}"))?;
    match manifest.pointer("/headless/executable").and_then(Value::as_str) {
        Some(executable) if !executable.is_empty() && !executable.contains(['/', '\\']) => Ok(executable.to_owned()),
        _ => Err("its kit.json names no executable (`headless.executable`)".to_owned()),
    }
}

/// Whether `path` starts as a gzip stream does.
fn gzip(path: &Path) -> bool {
    let mut magic = [0u8; 2];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && magic == [0x1f, 0x8b]
}

/// Writes the `.tar.gz` `archive` holding `files` (name in the archive, the file, its mode) at its
/// top.
fn write_archive(archive: &Path, files: &[(&str, &Path, u32)]) -> Result<(), String> {
    let out = std::fs::File::create(archive).map_err(|error| error.to_string())?;
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(out, flate2::Compression::default()));
    for (name, from, mode) in files {
        let mut file = std::fs::File::open(from).map_err(|error| format!("cannot read {}: {error}", from.display()))?;
        let meta = file.metadata().map_err(|error| error.to_string())?;
        let mut header = tar::Header::new_gnu();
        header.set_size(meta.len());
        header.set_mode(*mode);
        header.set_mtime(meta.modified().ok().and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs()));
        header.set_cksum();
        builder.append_data(&mut header, name, &mut file).map_err(|error| error.to_string())?;
    }
    let encoder = builder.into_inner().map_err(|error| error.to_string())?;
    let file = encoder.finish().map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())
}

/// The files of a kit version beside its `kit.json` that `kit add` and `kit pack` keep with it: its
/// guide and check catalogue for models (KHP K17), which `kition mcp` serves and reads its start from,
/// and the list of the resources it may ask for.
const KEPT_FILES: [&str; 3] = [kition_kits::definitions::GUIDE_FILE, kition_kits::definitions::CHECKS_FILE, kition_resources::FILE_NAME];

/// The `kit.json` in `folder` of a kit that is to be put in the store, read as it is once the kit is there:
/// one that is too large for that is no kit's.
fn new_manifest(folder: &Path) -> Result<String, String> {
    read_small(&folder.join("kit.json")).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "it has no kit.json at its top".to_owned(),
        _ => format!("its kit.json cannot be read: {error}"),
    })
}

/// Checks a kit unpacked into `folder` against what it must be: its `kit.json` is the kit `id`
/// at `version`, speaks `protocol`, and its executable is there.
fn check_unpacked(folder: &Path, id: &str, version: &Version, protocol: &str) -> Result<(), String> {
    let text = new_manifest(folder)?;
    let manifest: Value = serde_json::from_str(&text).map_err(|error| format!("its kit.json is not JSON: {error}"))?;
    let field = |pointer: &str| manifest.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned();
    if field("/id") != id {
        return Err(format!("its kit.json is {}, and the index lists {id}", field("/id")));
    }
    if field("/version") != version.to_string() {
        return Err(format!("its kit.json is version {}, and the index lists {version}", field("/version")));
    }
    if field("/headless/protocol") != protocol {
        return Err(format!("its kit.json speaks `{}`, and the index gives {protocol}", field("/headless/protocol")));
    }
    let executable = field("/headless/executable");
    if executable.is_empty() || executable.contains(['/', '\\']) {
        return Err("its kit.json names no executable (`headless.executable`)".to_owned());
    }
    let path = folder.join(executable_name(&executable));
    if !path.is_file() {
        return Err(format!("it has no {} beside its kit.json", executable_name(&executable)));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
    }
    kition_kits::KitDefinition::from_manifest_text(&text).map_err(|error| format!("its kit.json declares no usable kit: {error}"))?;
    Ok(())
}

/// Whether `error`, of taking a lock, says that the file system keeps none: it has no such call, or there
/// is no lock to give (`ENOLCK`), as in a home on a network share without a lock service.
fn keeps_no_locks(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    let none_to_give = rustix::io::Errno::from_io_error(error) == Some(rustix::io::Errno::NOLCK);
    #[cfg(not(unix))]
    let none_to_give = false;
    none_to_give || error.kind() == std::io::ErrorKind::Unsupported
}
