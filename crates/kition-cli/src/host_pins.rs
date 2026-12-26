// Copied from kition-sdk crates/kition-cli/src/host_pins.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a desktop app that shares this Kition home wants of the kits: `kits/host.json`, which Kition
//! Desktop writes when it starts. It ships every kit's editor, and names here the version of each
//! kit's program that goes with it, with what is needed to download that program without a kit index. A
//! kit that is not installed is installed at that version (`supply.rs`, `kition kit install`), so the app
//! and `kition` have one version of it and download it once; no upgrade goes past it or takes it away.
//! The kit index has the packages; `program` here is for when the index cannot be read or has not that
//! version. A command given an index with `--index` goes by that alone. A version a person pinned
//! stays in use, in the app too.
//!
//! ```json
//! {
//!   "format": 1, "host": "Kition Desktop", "version": "0.2.2026122611", "executable": "/Applications/Kition.app/Contents/MacOS/kition",
//!   "kits": {
//!     "sheet": {
//!       "name": "Sheet", "version": "0.2.2026122601", "protocol": "kition-kit/1", "extensions": ["xlsx"], "views": ["ods"],
//!       "program": { "package": "@kition/sheet-darwin-arm64", "size": 9123456, "integrity": "sha512-..." }
//!     }
//!   }
//! }
//! ```
//!
//! Every field shown is required, and the app may add others. `name` is what a person calls the kit,
//! `program` the npm package for this machine, and a kit without one for it is left out. The file
//! counts while the app is there: one that cannot be read, is of another format, names a package that
//! is not the kit's, or whose `executable` is not a program's file any more is as no file.

use std::collections::BTreeMap;
use std::path::PathBuf;

use kition_resources::registry::{self, Scope};
use semver::Version;
use serde::Deserialize;

use crate::home::{Home, read_small};
use crate::index::{Archive, Index, IndexKit, IndexVersion, Loaded, SCHEMA_VERSION};
use crate::store::{Store, StoredKit};

/// The format this program reads.
pub const FORMAT: u64 = 1;

/// The name of the file, in the home's `kits/`.
pub const FILE_NAME: &str = "host.json";

/// What the desktop app of a Kition home wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPins {
    /// What a person calls the app: `Kition Desktop`.
    pub host: String,
    /// The app's version.
    pub version: String,
    /// The app's program.
    pub executable: PathBuf,
    /// Its kits as a kit index lists them: each at the one version the app wants, with the package for
    /// this machine.
    pub index: Index,
}

/// A kit a person pinned to another version than the app wants. The app uses the pinned one too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overruled {
    /// Short name: `note`.
    pub name: String,
    /// The version the person pinned, which is in use.
    pub chosen: Version,
    /// The version the app wants.
    pub wanted: Version,
    /// The command that puts the app's version in use again.
    pub fix: String,
}

/// The command that puts the version `wanted` of `kit` in use, from whichever is. Without a version
/// `kition kit install` leaves a newer one that is there in use.
pub fn install_command(kit: &StoredKit, wanted: &Version) -> String {
    let newer = kit.versions.iter().any(|installed| installed.version > *wanted);
    if newer { format!("kition kit install {}@{wanted}", kit.name) } else { format!("kition kit install {}", kit.name) }
}

#[derive(Deserialize)]
struct File {
    format: u64,
    host: String,
    version: String,
    executable: PathBuf,
    kits: BTreeMap<String, Kit>,
}

#[derive(Deserialize)]
struct Kit {
    name: String,
    version: String,
    protocol: String,
    extensions: Vec<String>,
    views: Vec<String>,
    program: Archive,
}

impl HostPins {
    /// The pins in `home`, when there are any that count.
    pub fn read(home: &Home) -> Option<Self> {
        let text = read_small(&home.kits().join(FILE_NAME)).ok()?;
        let file: File = serde_json::from_str(&text).ok()?;
        if file.format != FORMAT || !file.executable.is_file() {
            return None;
        }
        let platform = crate::home::platform();
        let kits = file.kits.into_iter().map(|(short, kit)| {
            let id = format!("kit.{short}");
            let program = BTreeMap::from([(platform.clone(), kit.program)]);
            let versions = BTreeMap::from([(kit.version, IndexVersion { protocol: kit.protocol, platforms: program, ui: None })]);
            (short, IndexKit { id, name: kit.name, extensions: kit.extensions, views: kit.views, versions })
        });
        let index = Index { schema_version: SCHEMA_VERSION, kits: kits.collect() };
        index.check(&Scope::from_env().ok()?).ok()?;
        Some(Self { host: file.host, version: file.version, executable: file.executable, index })
    }

    /// The pins in `home` of the kits that this program can run here.
    pub fn runnable(home: &Home) -> Option<Self> {
        let mut pins = Self::read(home)?;
        pins.index.kits.retain(|name, kit| Store::choose(name, kit, None, &crate::home::platform()).is_ok());
        Some(pins)
    }

    /// The version of the kit `name` the app wants; `None` when it wants none.
    pub fn wanted(&self, name: &str) -> Option<Version> {
        self.index.kits.get(name)?.latest()
    }

    /// The app's own list as an index to install `version` of the kit `name` from; `None` when the
    /// kit index `read` has that version for this machine, for it has the packages.
    pub fn stands_in(&self, read: Option<&Loaded>, name: &str, version: &Version) -> Option<Loaded> {
        let has = |loaded: &Loaded| {
            loaded.index.kits.get(name).is_some_and(|kit| Store::choose(name, kit, Some(version), &crate::home::platform()).is_ok())
        };
        (!read.is_some_and(has)).then(|| self.loaded())
    }

    /// The kits a person pinned to another version than the app wants.
    pub fn overruled(&self, store: &Store) -> Vec<Overruled> {
        let kits = self.index.kits.keys().filter_map(|name| {
            let (kit, wanted) = (store.kit(name)?, self.wanted(name)?);
            let chosen = kit.chosen().filter(|chosen| **chosen != wanted)?.clone();
            Some(Overruled { name: name.clone(), chosen, fix: install_command(&kit, &wanted), wanted })
        });
        kits.collect()
    }

    /// The pins as an index that was read, which the store installs from.
    fn loaded(&self) -> Loaded {
        Loaded { index: self.index.clone(), location: format!("{} {}", self.host, self.version), stale: None, registries: registry::configured() }
    }
}
