// Copied from kition-sdk crates/kition-cli/src/resources.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The kits' resources in the kition home (docs/standards/kit-resources.md): `resources/` holds them
//! once for every kit, in a folder for each kind and named by their content, and a kit's
//! `resources.lock.json` says which it may ask for. One that is not there comes from the npm package
//! its lock names, from the registries the kits come from (`kition_resources::registry`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use kition_resources::registry::Registries;
use kition_resources::{Fetches, Folder, Install, Lock, LockedFile, Npm, State};

use crate::home::Home;

/// The resources of one kition home, got from npm.
#[derive(Clone)]
pub struct Resources(Fetches);

impl Resources {
    pub fn new(home: &Home, registries: Registries) -> Self {
        Self(Fetches::new(Folder::new(home.resources()), home.tmp(), Npm(registries)))
    }

    /// The same over `fetches`, which something else of this program gets its files with too.
    #[must_use]
    pub fn over(fetches: Fetches) -> Self {
        Self(fetches)
    }

    #[must_use]
    pub fn fetches(&self) -> &Fetches {
        &self.0
    }

    /// What `lock` lists and the home has not: only what comes with the kit, or all of it.
    #[must_use]
    pub fn missing(&self, lock: &Lock, all: bool) -> Vec<LockedFile> {
        lock.files.iter().filter(|file| (all || file.install == Install::Kit) && !self.0.folder().has(file)).cloned().collect()
    }

    /// Starts getting what comes with the kit installed in `folder`, and waits for none of it: a kit
    /// that needs one before it is here waits for it, or says so.
    pub fn begin(&self, folder: &Path) {
        match Lock::beside(folder) {
            Ok(Some(lock)) => {
                for file in self.missing(&lock, false) {
                    self.0.ask(&lock, &file);
                }
            }
            Ok(None) => {}
            Err(why) => eprintln!("kition: {}: {why}", folder.display()),
        }
    }

    /// Gets `files` of `lock`, waiting `limit` at most for each; why, when some of them did not come.
    pub fn bring(&self, lock: &Lock, files: &[LockedFile], limit: Duration) -> Result<(), String> {
        for file in files {
            // All of them at once; the waiting comes after.
            self.0.ask(lock, file);
        }
        // The files of one package fail for one reason.
        let mut failed = BTreeSet::new();
        for file in files {
            match self.0.wait(lock, file, limit) {
                State::Here => {}
                State::Coming => drop(failed.insert(format!("{} is still on its way", file.path))),
                State::Unavailable(why) => drop(failed.insert(why)),
                State::Unlisted => drop(failed.insert(format!("{} is not listed", file.path))),
            }
        }
        if failed.is_empty() { Ok(()) } else { Err(failed.into_iter().collect::<Vec<_>>().join("; ")) }
    }
}

/// The lock of one kit version, or of its editor, installed in a home.
pub struct KitLock {
    /// The kit's short name: `note`.
    pub kit: String,
    /// The folder it is in, beside the `kit.json`.
    pub folder: PathBuf,
    /// What it says, or why it cannot be read.
    pub lock: Result<Lock, String>,
}

/// Every lock under the home's `kits/`: each kit's versions and editors. A folder that cannot be listed
/// is there with the reason: it may hold any lock.
#[must_use]
pub fn kit_locks(home: &Home) -> Vec<KitLock> {
    let mut locks = Vec::new();
    let below = |kit: &str, folder: PathBuf, locks: &mut Vec<KitLock>| {
        let mut found = Vec::new();
        let mut fail = |folder: PathBuf, why: String| locks.push(KitLock { kit: kit.to_owned(), folder, lock: Err(why) });
        match std::fs::read_dir(&folder).and_then(Iterator::collect::<std::io::Result<Vec<_>>>) {
            Ok(entries) => {
                for path in entries.into_iter().map(|entry| entry.path()) {
                    match std::fs::metadata(&path) {
                        Ok(what) if what.is_dir() => found.push(path),
                        Ok(_) => {}
                        // A link to nothing, or a folder that went meanwhile.
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => fail(path, format!("cannot be looked at: {error}")),
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => fail(folder, format!("cannot be listed: {error}")),
        }
        found.sort();
        found
    };
    for kit in below("", home.kits(), &mut locks) {
        let name = kit.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let versions = below(&name, kit.clone(), &mut locks);
        let editors = below(&name, kit.join(crate::editors::UI_FOLDER), &mut locks);
        for folder in versions.into_iter().chain(editors) {
            if let Some(lock) = Lock::beside(&folder).transpose() {
                locks.push(KitLock { kit: name.clone(), folder, lock });
            }
        }
    }
    locks
}

/// One of the files the kits share, as a person sees it in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// What it is called (`fonts/inter/Inter-Variable.ttf`); `None` when no kit lists it.
    pub path: Option<String>,
    /// Its name in the folder ([`LockedFile::name`]).
    pub file: String,
    pub size: u64,
    /// It is in the folder.
    pub here: bool,
    /// The kits that list it, by short name.
    pub kits: BTreeSet<String>,
    /// Its licence's SPDX identifier, when a lock says.
    pub license: Option<String>,
}

/// The files `locks` list, by what they are called, however many kits list one; then those in
/// `folder` that none lists.
#[must_use]
pub fn listing(folder: &Folder, locks: &[(String, Lock)]) -> Vec<Listed> {
    let held: BTreeMap<String, u64> = folder.files().into_iter().map(|(name, _, size)| (name, size)).collect();
    let mut rows: BTreeMap<(String, String), Listed> = BTreeMap::new();
    for (kit, file) in locks.iter().flat_map(|(kit, lock)| lock.files.iter().map(move |file| (kit, file))) {
        let name = file.name();
        let row = rows.entry((file.path.clone(), name.clone())).or_insert_with(|| Listed {
            path: Some(file.path.clone()),
            here: held.get(&name) == Some(&file.size),
            file: name,
            size: file.size,
            kits: BTreeSet::new(),
            license: file.license.as_ref().map(|license| license.id.clone()),
        });
        row.kits.insert(kit.clone());
    }
    let listed: BTreeSet<String> = rows.keys().map(|(_, name)| name.clone()).collect();
    let unlisted = held.into_iter().filter(|(name, _)| !listed.contains(name));
    let unlisted: Vec<Listed> =
        unlisted.map(|(file, size)| Listed { path: None, file, size, here: true, kits: BTreeSet::new(), license: None }).collect();
    rows.into_values().chain(unlisted).collect()
}

/// Removes from `folder` the files none of `locks` lists; answers how many and their bytes.
pub fn clean(folder: &Folder, locks: &[(String, Lock)]) -> Result<(usize, u64), String> {
    let (mut removed, mut size) = (0, 0);
    for file in listing(folder, locks).into_iter().filter(|file| file.kits.is_empty()) {
        std::fs::remove_file(folder.root().join(&file.file)).map_err(|error| format!("cannot remove {}: {error}", file.file))?;
        (removed, size) = (removed + 1, size + file.size);
    }
    Ok((removed, size))
}

/// The folder in a kit's package that holds the files themselves, when it was made to need no
/// download: `kition kit pack`, a development build.
pub const OWN_FOLDER: &str = "resources";

/// How long a page's request waits for a file on its way.
#[cfg(feature = "program")]
const PAGE_WAIT: Duration = Duration::from_secs(300);

/// The resources `kition gateway` serves its pages: the home's, for the kits installed there and for
/// the development builds in `local`.
#[cfg(feature = "program")]
pub struct GatewayResources {
    home: Home,
    local: Vec<PathBuf>,
    resources: Resources,
}

#[cfg(feature = "program")]
impl GatewayResources {
    pub fn new(home: Home, local: Vec<PathBuf>, resources: Resources) -> Self {
        Self { home, local, resources }
    }
}

#[cfg(feature = "program")]
impl kition_kits_http::resources::ResourceStore for GatewayResources {
    fn get(&self, name: &str) -> kition_kits_http::resources::Resource {
        use kition_kits_http::resources::Resource;
        use kition_resources::Given;
        let fetches = self.resources.fetches();
        if let Some(path) = fetches.here(name) {
            return Resource::Here(path);
        }
        let local = self.local.iter().filter_map(|folder| Some((folder.clone(), Lock::beside(folder).ok()??)));
        let installed = kit_locks(&self.home).into_iter().filter_map(|kit| Some((kit.folder, kit.lock.ok()?)));
        for (folder, lock) in local.chain(installed) {
            let Some(file) = lock.named(name) else { continue };
            // A build that has its own files beside its engine needs no download. One whose bytes are
            // not the lock's is as one that is not there.
            if let Some(bytes) = Folder::new(folder.join(OWN_FOLDER)).read(file) {
                return Resource::Bytes(bytes);
            }
            return match fetches.give(&lock, name, PAGE_WAIT) {
                Ok(Given::File(path)) => Resource::Here(path),
                Ok(Given::Bytes(bytes)) => Resource::Bytes(bytes),
                Err(State::Unavailable(why)) => Resource::Unavailable(why),
                Err(State::Unlisted) => Resource::Unlisted,
                Err(_) => Resource::Unavailable(format!("{} is still being downloaded", file.path)),
            };
        }
        Resource::Unlisted
    }
}

#[cfg(all(test, feature = "program"))]
mod tests {
    use super::*;
    use kition_kits_http::resources::{Resource, ResourceStore as _};
    use kition_resources::{Source, sha256_of};

    /// A registry that has the file only while `online` is there.
    struct Fake(PathBuf);

    impl Source for Fake {
        fn get(&self, _from: &str, files: &[LockedFile], into: &Path, _checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
            if !self.0.exists() {
                return Err("no connection".to_owned());
            }
            std::fs::write(into.join(&files[0].sha256), b"a face").map_err(|error| error.to_string())
        }
    }

    #[test]
    fn a_page_gets_what_an_installed_kit_lists_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let online = dir.path().join("online");
        let resources = Resources::over(Fetches::new(Folder::new(home.resources()), home.tmp(), Fake(online.clone())));
        let gateway = GatewayResources::new(home.clone(), Vec::new(), resources);
        let name = format!("fonts/{}.ttf", sha256_of(b"a face"));
        assert!(matches!(gateway.get(&name), Resource::Unlisted), "no kit is installed");

        let editor = home.kits().join("note").join(crate::editors::UI_FOLDER).join("0.1.0");
        std::fs::create_dir_all(&editor).unwrap();
        let lock = format!(
            r#"{{"format":1,"files":[{{"path":"fonts/a/A.ttf","sha256":"{}","size":6,"install":"use","from":"@kition/a@1.0.0"}}]}}"#,
            sha256_of(b"a face")
        );
        std::fs::write(editor.join(kition_resources::FILE_NAME), lock).unwrap();
        assert!(matches!(gateway.get(&name), Resource::Unavailable(why) if why.contains("no connection")));

        std::fs::write(&online, "").unwrap();
        // One that failed is tried again a little later.
        std::thread::sleep(Duration::from_millis(2100));
        let Resource::Here(path) = gateway.get(&name) else { panic!("it is here once it can be had") };
        assert_eq!(std::fs::read(path).unwrap(), b"a face");
        assert!(matches!(gateway.get(&format!("fonts/{}.ttf", "0".repeat(64))), Resource::Unlisted));

        // Damaged on the disk since, it is not served by the next gateway but got again.
        let kept = home.resources().join(&name);
        std::fs::write(&kept, b"a fact").unwrap();
        let resources = Resources::over(Fetches::new(Folder::new(home.resources()), home.tmp(), Fake(online)));
        let Resource::Here(path) = GatewayResources::new(home, Vec::new(), resources).get(&name) else { panic!("it can be had") };
        assert_eq!((std::fs::read(&path).unwrap(), path), (b"a face".to_vec(), kept));
    }

    /// The lock of a kit that lists the one face.
    fn face_lock() -> String {
        let file = serde_json::json!({
            "path": "fonts/a/A.ttf", "sha256": sha256_of(b"a face"), "size": 6, "install": "use", "from": "@kition/a@1.0.0",
        });
        serde_json::json!({ "format": 1, "files": [file] }).to_string()
    }

    /// A build that brought its files is not served one that was damaged on the disk, whose length is
    /// as it was: it is as one that is not there, and is got.
    #[test]
    fn a_file_a_build_brought_is_served_with_the_locks_bytes_alone() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let (online, build) = (dir.path().join("online"), dir.path().join("build"));
        let name = format!("fonts/{}.ttf", sha256_of(b"a face"));
        let own = build.join(OWN_FOLDER).join(&name);
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(build.join(kition_resources::FILE_NAME), face_lock()).unwrap();
        std::fs::write(&own, b"a face").unwrap();
        let gateway = || {
            let resources = Resources::over(Fetches::new(Folder::new(home.resources()), home.tmp(), Fake(online.clone())));
            GatewayResources::new(home.clone(), vec![build.clone()], resources)
        };
        assert_eq!(gateway().get(&name), Resource::Bytes(b"a face".to_vec()), "without a connection");

        std::fs::write(&own, b"a fact").unwrap();
        assert!(matches!(gateway().get(&name), Resource::Unavailable(why) if why.contains("no connection")), "never the damaged one");
        std::fs::write(&online, "").unwrap();
        assert_eq!(gateway().get(&name), Resource::Here(home.resources().join(&name)));
        assert_eq!(std::fs::read(home.resources().join(&name)).unwrap(), b"a face");
    }

    /// A link under a file's name, whose bytes are even the right ones, is as a file that is not there:
    /// the page gets the file itself, or why it cannot be had.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_home_is_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let (online, build, beside) = (dir.path().join("online"), dir.path().join("build"), dir.path().join("beside"));
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join(kition_resources::FILE_NAME), face_lock()).unwrap();
        std::fs::write(&beside, b"a face").unwrap();
        let name = format!("fonts/{}.ttf", sha256_of(b"a face"));
        let kept = home.resources().join(&name);
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&beside, &kept).unwrap();
        let resources = Resources::over(Fetches::new(Folder::new(home.resources()), home.tmp(), Fake(online.clone())));
        let gateway = GatewayResources::new(home, vec![build], resources);
        assert!(matches!(gateway.get(&name), Resource::Unavailable(why) if why.contains("no connection")));
        std::fs::write(&online, "").unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        assert_eq!(gateway.get(&name), Resource::Here(kept.clone()));
        assert!(std::fs::symlink_metadata(&kept).unwrap().is_file());
    }

    /// What a kit's folder holds that cannot be listed may be any lock, so nothing is taken for unused.
    #[test]
    fn a_folder_that_cannot_be_listed_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        assert!(kit_locks(&home).is_empty(), "nothing is installed");
        let note = home.kits().join("note");
        std::fs::create_dir_all(note.join("0.1.0")).unwrap();
        assert!(kit_locks(&home).is_empty(), "a version without a lock");
        // A file where the editors' folder should be cannot be listed, with full permissions either.
        std::fs::write(note.join(crate::editors::UI_FOLDER), b"").unwrap();
        let [found] = &kit_locks(&home)[..] else { panic!("one folder") };
        assert_eq!((found.kit.as_str(), &found.folder), ("note", &note.join(crate::editors::UI_FOLDER)));
        assert!(found.lock.as_ref().is_err_and(|why| why.contains("cannot be listed")));
    }

    /// Nor while one of the folders in it cannot be looked at.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_looked_at_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let note = home.kits().join("note");
        std::fs::create_dir_all(&note).unwrap();
        std::os::unix::fs::symlink("gone", note.join("0.1.0")).unwrap();
        assert!(kit_locks(&home).is_empty(), "a link to nothing");
        // A link to itself cannot be followed, with full permissions either.
        std::os::unix::fs::symlink("0.2.0", note.join("0.2.0")).unwrap();
        let [found] = &kit_locks(&home)[..] else { panic!("one folder") };
        assert_eq!((found.kit.as_str(), &found.folder), ("note", &note.join("0.2.0")));
        assert!(found.lock.as_ref().is_err_and(|why| why.contains("cannot be looked at")));
    }

    /// A home nobody may write: the page gets what the program was installed with.
    #[test]
    fn what_the_home_cannot_keep_is_served_from_the_installation() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home"));
        let build = dir.path().join("build");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join(kition_resources::FILE_NAME), face_lock()).unwrap();
        std::fs::create_dir_all(home.resources().parent().unwrap()).unwrap();
        // A file where the folder should be.
        std::fs::write(home.resources(), b"").unwrap();
        let installed = |_: &LockedFile| Some(b"a face".to_vec());
        let source = kition_resources::Brought { read: installed, then: Fake(dir.path().join("online")) };
        let resources = Resources::over(Fetches::new(Folder::new(home.resources()), home.tmp(), source));
        let gateway = GatewayResources::new(home, vec![build], resources);
        assert_eq!(gateway.get(&format!("fonts/{}.ttf", sha256_of(b"a face"))), Resource::Bytes(b"a face".to_vec()));
    }
}
