// Copied from kition-sdk crates/kition-cli/src/shelf.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The kits on this machine as a host with editors of its own shows them to a person, and what it
//! does there for them (Kition Desktop's Settings, Kits). The host ships every kit's editor at one
//! version and no executable; the kits' programs, which edit files no editor has open (`kition mcp`,
//! scripts), are in the kit store of the Kition home, which `kition` uses too.
//!
//! - The host pins each kit's program with its editor: the same version, the npm package of each
//!   platform, its size and integrity. So a file comes out the same whether its editor is open or not,
//!   and what can be downloaded is known without the network or a kit index. A program older than its
//!   pin is `outdated`; one a person pinned (`kition kit install <kit>@<version>`) or a newer one stays
//!   as it is.
//! - An install runs beside the host, a few at a time, with the checks and the one-rename move of
//!   every install (`store.rs`). Only one runs for a kit; how far it is, and why it failed, is in the
//!   state until the next one starts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use kition_resources::registry::Registries;
use kition_resources::{Folder, Lock};
use semver::Version;
use serde::Serialize;

use crate::editors::{Download, Downloads};
use crate::home::Home;
use crate::index::{Archive, Index, IndexKit, IndexVersion, Loaded, SCHEMA_VERSION};
use crate::resources::{self, Listed, Resources, kit_locks};
use crate::store::Store;

/// How many programs are downloaded at once; the others wait.
const AT_ONCE: usize = 3;

/// A kit whose editor the host ships.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKit {
    /// Short name: `note`.
    pub name: String,
    /// Its editor's version, which its program should have too.
    pub version: Version,
    /// The Kit Process Protocol its program speaks: `kition-kit/1`.
    pub protocol: String,
    /// The package of its program by platform (`darwin-arm64`).
    pub programs: BTreeMap<String, Archive>,
    /// The files its editor may ask for, when it lists any (`resources.lock.json`).
    pub lock: Option<Lock>,
}

/// Every kit of the host, and what is on the disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfState {
    /// The Kition home.
    pub folder: PathBuf,
    pub kits: Vec<ShelfKit>,
    pub storage: Storage,
}

/// Bytes on the disk under the Kition home.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    /// The kits: their programs, and the editors `kition gateway` installed.
    pub kits: u64,
    /// The files the kits share.
    pub resources: u64,
    /// Those of them no kit lists any more.
    pub unused: u64,
}

/// One kit's program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfKit {
    /// Short name: `note`.
    pub kit: String,
    /// The host's editor's version, the one a download gets.
    pub wanted: String,
    /// The version a program without an editor uses now.
    pub in_use: Option<String>,
    /// A person chose the version in use: it is not updated here.
    pub pinned: bool,
    /// Bytes on the disk under `kits/<kit>/`.
    pub size: u64,
    /// The bytes a download gets; `None` when there is no program for this machine.
    pub download_size: Option<u64>,
    #[serde(flatten)]
    pub standing: Standing,
}

/// How a kit's program stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Standing {
    Absent,
    Ready,
    /// It is older than the host's editor.
    Outdated,
    /// Its download waits for others.
    Waiting,
    Downloading {
        done: u64,
        total: u64,
    },
    Failed {
        why: String,
    },
}

/// The kits of a host in a Kition home.
#[derive(Clone)]
pub struct Shelf(Arc<Inner>);

struct Inner {
    store: Store,
    resources: Resources,
    kits: Vec<HostKit>,
    /// The kits' programs as a kit index lists them, for the store.
    pins: Loaded,
    downloads: Downloads,
    running: Mutex<usize>,
    ended: Condvar,
}

fn held<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The bytes of the files under `folder`.
fn size_of(folder: &Path) -> u64 {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size_of(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |found| found.len()),
            _ => 0,
        })
        .sum()
}

impl Shelf {
    /// The host's `kits` in `home`, their programs downloaded from `registries`.
    pub fn new(home: Home, registries: Registries, kits: Vec<HostKit>) -> Self {
        let listed = kits.iter().map(|kit| {
            let version = IndexVersion { protocol: kit.protocol.clone(), platforms: kit.programs.clone(), ui: None };
            let versions = BTreeMap::from([(kit.version.to_string(), version)]);
            let id = format!("kit.{}", kit.name);
            (kit.name.clone(), IndexKit { id, name: kit.name.clone(), extensions: Vec::new(), views: Vec::new(), versions })
        });
        let index = Index { schema_version: SCHEMA_VERSION, kits: listed.collect() };
        Self(Arc::new(Inner {
            resources: Resources::new(&home, registries.clone()),
            store: Store::new(home),
            pins: Loaded { index, location: "the host's pins".to_owned(), stale: None, registries },
            kits,
            downloads: Downloads::default(),
            running: Mutex::new(0),
            ended: Condvar::new(),
        }))
    }

    /// Every kit of the host in its order, and what is on the disk.
    pub fn state(&self) -> ShelfState {
        let inner = &*self.0;
        // Before the files are looked through: a kit that is ready here is one whose list counts below.
        let kits = inner.kits.iter().map(|kit| inner.kit(kit)).collect();
        let files = self.files();
        let sum = |files: &mut dyn Iterator<Item = &Listed>| files.map(|file| file.size).sum();
        let storage = Storage {
            kits: size_of(&inner.store.home().kits()),
            resources: sum(&mut files.iter().filter(|file| file.here)),
            unused: sum(&mut files.iter().filter(|file| file.kits.is_empty())),
        };
        ShelfState { folder: inner.store.home().root().to_path_buf(), kits, storage }
    }

    /// The files the kits share: those the host's editors and the installed kits list, and those on
    /// the disk that none lists.
    pub fn files(&self) -> Vec<Listed> {
        resources::listing(&self.folder(), &self.locks().0)
    }

    /// Removes the shared files neither the host nor an installed kit lists; answers how many and
    /// their bytes. A lock that cannot be read may list any of them: nothing is removed then.
    pub fn clean(&self) -> Result<(usize, u64), String> {
        let _alone = self.0.store.home().clean_resources()?;
        let (locks, unreadable) = self.locks();
        match unreadable {
            Some(why) => Err(why),
            None => resources::clean(&self.folder(), &locks),
        }
    }

    fn folder(&self) -> Folder {
        Folder::new(self.0.store.home().resources())
    }

    /// The host's locks and the installed kits', by kit; and why one of them cannot be read.
    fn locks(&self) -> (Vec<(String, Lock)>, Option<String>) {
        let mut locks: Vec<(String, Lock)> = self.0.kits.iter().filter_map(|kit| Some((kit.name.clone(), kit.lock.clone()?))).collect();
        let mut unreadable = None;
        for found in kit_locks(self.0.store.home()) {
            match found.lock {
                Ok(lock) => locks.push((found.kit, lock)),
                Err(why) => unreadable = Some(format!("{}: {why}", found.folder.display())),
            }
        }
        (locks, unreadable)
    }

    /// Starts downloading the program of `name` at the host's version, or updating it; `false` when
    /// that runs already or there is nothing to get.
    pub fn install(&self, name: &str) -> Result<bool, String> {
        let kit = self.0.host_kit(name)?.clone();
        if !self.0.behind(&kit)? {
            return Ok(false);
        }
        if self.0.offer(&kit).is_none() {
            return Err(format!("{name} {} has no program for {}", kit.version, crate::home::platform()));
        }
        if !self.0.downloads.start(name) {
            return Ok(false);
        }
        let shelf = self.clone();
        let begun = std::thread::Builder::new().spawn(move || {
            let done = shelf.0.in_turn(|| shelf.fetch(&kit));
            shelf.0.downloads.finish(&kit.name, done.unwrap_or_else(|| Err("it stopped by a mistake of Kition's own: try again".to_owned())));
        });
        if let Err(error) = begun {
            self.0.downloads.finish(name, Err(format!("it cannot begin: {error}")));
        }
        Ok(true)
    }

    fn fetch(&self, kit: &HostKit) -> Result<(), String> {
        let inner = &*self.0;
        let held = inner.store.hold(&kit.name, &mut || {})?;
        // Another program may have changed the kit since this download was asked for.
        if inner.behind(kit)? {
            held.install(&inner.pins, Some(&kit.version), &mut |done, total| inner.downloads.update(&kit.name, done, total))?;
            held.prune();
        }
        if let Some(used) = held.kit().as_ref().and_then(|stored| stored.in_use()) {
            inner.resources.begin(&used.folder);
        }
        Ok(())
    }

    /// Removes the program of `name`: every version of it, the editor that `kition gateway` got for its
    /// pages, which comes again when one is opened, and which version was pinned; `false` when there is
    /// none of it. The host's editor and the files the kits share stay.
    pub fn remove(&self, name: &str) -> Result<bool, String> {
        self.0.host_kit(name)?;
        if matches!(self.0.downloads.get(name), Some(Download::Running { .. })) {
            return Err(format!("{name} is being downloaded"));
        }
        self.0.downloads.finish(name, Ok(()));
        if !self.0.store.home().kits().join(name).is_dir() {
            return Ok(false);
        }
        self.0.store.hold(name, &mut || {})?.clear().map(|_| true)
    }
}

impl Inner {
    fn host_kit(&self, name: &str) -> Result<&HostKit, String> {
        self.kits.iter().find(|kit| kit.name == name).ok_or_else(|| format!("no kit named `{name}` is in this Kition"))
    }

    /// Whether there is no program of `kit`, or one older than its editor; an error for one a person
    /// pinned, which stays.
    fn behind(&self, kit: &HostKit) -> Result<bool, String> {
        let Some(stored) = self.store.kit(&kit.name) else { return Ok(true) };
        let Some(used) = stored.in_use() else { return Ok(true) };
        if stored.pinned.as_ref() == Some(&used.version) {
            let (name, pinned) = (&kit.name, &used.version);
            return Err(format!("{name} stays at {pinned}, the version chosen with `kition kit install {name}@{pinned}`"));
        }
        Ok(used.version < kit.version)
    }

    /// The package of `kit`'s program for this machine, when it speaks this library's protocol.
    fn offer<'a>(&self, kit: &'a HostKit) -> Option<&'a Archive> {
        kit.programs.get(&crate::home::platform()).filter(|_| kit.protocol == crate::protocol())
    }

    /// Runs `work` once fewer than [`AT_ONCE`] others run; `None` when it panics, which must not leave the
    /// kit downloading for ever, nor the others waiting.
    fn in_turn<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        let mut running = held(&self.running);
        while *running >= AT_ONCE {
            running = self.ended.wait(running).unwrap_or_else(PoisonError::into_inner);
        }
        *running += 1;
        drop(running);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok();
        *held(&self.running) -= 1;
        self.ended.notify_one();
        done
    }

    fn kit(&self, kit: &HostKit) -> ShelfKit {
        let stored = self.store.kit(&kit.name);
        let used = stored.as_ref().and_then(|stored| stored.in_use());
        let pinned = stored.as_ref().zip(used).is_some_and(|(stored, used)| stored.pinned.as_ref() == Some(&used.version));
        let standing = match (self.downloads.get(&kit.name), used) {
            (Some(Download::Running { total: 0, .. }), _) => Standing::Waiting,
            (Some(Download::Running { done, total }), _) => Standing::Downloading { done, total },
            (_, Some(used)) if pinned || used.version >= kit.version => Standing::Ready,
            (Some(Download::Failed(why)), _) => Standing::Failed { why },
            (None, Some(_)) => Standing::Outdated,
            (None, None) => Standing::Absent,
        };
        ShelfKit {
            kit: kit.name.clone(),
            wanted: kit.version.to_string(),
            in_use: used.map(|used| used.version.to_string()),
            pinned,
            size: size_of(&self.store.home().kits().join(&kit.name)),
            download_size: self.offer(kit).map(|program| program.size),
            standing,
        }
    }
}
