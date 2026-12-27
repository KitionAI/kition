// Copied from kition-sdk crates/kition-cli/src/index.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The kit index: one JSON file listing every kit `kition` can install, each version's Kit
//! Process Protocol, and per platform the npm package holding its kit (`kit.json` and the
//! executable), with the package's size and integrity (`schemas/kits-index.schema.json`);
//! per version, the package holding its editor. Packages are downloaded from npm registries
//! (`kition_resources::registry`) and checked against the integrity the index gives.
//!
//! The index is read from `--index` or `KITION_INDEX` (an address or a file), else from the npm
//! package [`Scope::index_package`] (`@kition/kits`) at its `latest`, which kition-sdk's
//! `.github/workflows/kits-index.yml` publishes from the kit packages' registry metadata (`tools/kits-index.mjs`); each read is kept
//! in the home's `cache/`, so a person without a network still sees what was there last time.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::home::Home;
use kition_resources::registry::{self, Registries, Scope};

/// The index format this program reads (`schemaVersion`).
pub const SCHEMA_VERSION: u64 = 1;

/// Where the index is when nothing else is named and `KITION_NPM_SCOPE` is not set: the npm
/// package `@kition/kits` at its `latest`, from the registries `kition_resources::registry` lists. In another
/// scope, its [`Scope::index_package`] (`<scope>/kits`).
pub const DEFAULT_INDEX: &str = "npm:@kition/kits";

/// The variable that names another index: an address or a file.
pub const INDEX_VARIABLE: &str = "KITION_INDEX";

/// The most an index may weigh.
const INDEX_LIMIT: u64 = 8 * 1024 * 1024;

/// The kit index.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub schema_version: u64,
    /// Each kit by its short name (`note` for `kit.note`).
    pub kits: BTreeMap<String, IndexKit>,
}

/// One kit in the index.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IndexKit {
    /// Its `kit.json` `id`: `kit.<short name>`.
    pub id: String,
    /// Its display name (`kit.json` `name`).
    pub name: String,
    /// The extensions it edits, lowercase, without the dot.
    pub extensions: Vec<String>,
    /// The extensions it only views (opened read-only), lowercase, without the dot; absent from an
    /// index made before the index listed them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<String>,
    /// Each version (semver) published.
    pub versions: BTreeMap<String, IndexVersion>,
}

/// One version of a kit.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IndexVersion {
    /// The Kit Process Protocol it speaks, as its `kit.json` says (`headless.protocol`):
    /// `kition-kit/1`.
    pub protocol: String,
    /// Its package for each platform (`darwin-arm64`, `linux-x64`, `win32-x64`, ...):
    /// `<scope>/<kit>-<platform>`, `kit.json` and the executable at its top.
    pub platforms: BTreeMap<String, Archive>,
    /// Its editor package (the kit's UI, engine and fonts for a Kit UI protocol host),
    /// `<scope>/<kit>`: one folder `<kit>-ui/` with the editor's `index.html` and the kit's
    /// `kit.json`. The same for every platform. Absent for a version published without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Archive>,
}

/// One npm package of a kit version, at the version it is listed under: its name, its tarball's
/// size and npm's integrity of it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Archive {
    /// `<scope>/<kit>-<platform>` or `<scope>/<kit>` ([`Scope::kit_package`]).
    pub package: String,
    /// The tarball's bytes.
    pub size: u64,
    /// `sha512-<base64>`, as npm's `dist.integrity`.
    pub integrity: String,
}

/// Whether `name` is a kit's short name or an extension: lowercase letters and digits, a letter first.
pub fn short_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// The protocol version a `kition-kit/<n>` names.
pub fn protocol_number(protocol: &str) -> Option<u32> {
    protocol.strip_prefix("kition-kit/")?.parse().ok()
}

impl Index {
    /// The index in `text`, checked: the format version this program reads, and every kit,
    /// version and archive well formed, each package named as `scope` names it.
    pub fn parse(text: &str, scope: &Scope) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|error| format!("the kit index is not JSON: {error}"))?;
        match value.get("schemaVersion").and_then(serde_json::Value::as_u64) {
            Some(SCHEMA_VERSION) => {}
            Some(other) => return Err(format!("the kit index is format {other}, and this kition {} reads format {SCHEMA_VERSION}", crate::VERSION)),
            None => return Err(format!("the kit index has no `schemaVersion` {SCHEMA_VERSION}")),
        }
        let mut index: Self = serde_json::from_value(value).map_err(|error| format!("the kit index is malformed: {error}"))?;
        // npm's placeholder of a first publish is no kit version: never chosen, never downloaded.
        for kit in index.kits.values_mut() {
            kit.versions.remove(registry::NPM_PLACEHOLDER);
        }
        index.check(scope)?;
        Ok(index)
    }

    /// Whether every kit, version and package is well formed and named as `scope` names it.
    pub(crate) fn check(&self, scope: &Scope) -> Result<(), String> {
        for (name, kit) in &self.kits {
            let bad = |what: String| Err(format!("the kit index is malformed: kit `{name}`: {what}"));
            if !short_name(name) {
                return bad("a kit's name is lowercase letters and digits".into());
            }
            if kit.id != format!("kit.{name}") {
                return bad(format!("its id is `{}`, not `kit.{name}`", kit.id));
            }
            if kit.name.trim().is_empty() {
                return bad("it has no display name".into());
            }
            if kit.extensions.is_empty() || !kit.extensions.iter().all(|extension| short_name(extension)) {
                return bad("its extensions are lowercase letters and digits, without the dot, and at least one".into());
            }
            for (version, entry) in &kit.versions {
                if Version::parse(version).is_err() {
                    return bad(format!("`{version}` is not a version (semver)"));
                }
                if protocol_number(&entry.protocol).is_none() {
                    return bad(format!("{version}: the protocol `{}` is not `kition-kit/<n>`", entry.protocol));
                }
                for (platform, archive) in
                    entry.platforms.iter().map(|(platform, archive)| (platform.as_str(), archive)).chain(entry.ui.iter().map(|ui| ("ui", ui)))
                {
                    let Some(expected) = scope.kit_package(name, platform) else {
                        return bad(format!("{name} is another package's name in {}, not a kit's", scope.name()));
                    };
                    if archive.package != expected || !scope.owns(&archive.package) {
                        return bad(format!("{version} {platform}: its package is `{}`, not {expected}", archive.package));
                    }
                    if archive.size == 0 || !registry::integrity_form(&archive.integrity) {
                        return bad(format!("{version} {platform}: a package has a size above 0 and an integrity sha512-<base64>"));
                    }
                }
            }
        }
        Ok(())
    }

    /// The kit named `name` (`note`), or whose id is `name` (`kit.note`).
    pub fn kit(&self, name: &str) -> Option<(&str, &IndexKit)> {
        let short = name.strip_prefix("kit.").unwrap_or(name);
        self.kits.get_key_value(short).map(|(name, kit)| (name.as_str(), kit))
    }

    /// The kit that edits files with `extension` (lowercase, no dot).
    pub fn for_extension(&self, extension: &str) -> Option<(&str, &IndexKit)> {
        self.kits.iter().find(|(_, kit)| kit.extensions.iter().any(|known| known == extension)).map(|(name, kit)| (name.as_str(), kit))
    }
}

impl IndexKit {
    /// Its versions, newest first.
    pub fn versions(&self) -> Vec<(Version, &IndexVersion)> {
        let mut versions: Vec<(Version, &IndexVersion)> =
            self.versions.iter().filter_map(|(version, entry)| Some((Version::parse(version).ok()?, entry))).collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        versions
    }

    /// The newest version, whatever it speaks and wherever it runs.
    pub fn latest(&self) -> Option<Version> {
        self.versions().into_iter().next().map(|(version, _)| version)
    }
}

/// Where the index is read from.
#[derive(Clone, Debug)]
pub struct Source {
    pub location: String,
}

impl Source {
    /// `given` (`--index`), else `KITION_INDEX`, else the index package of the scope
    /// (`KITION_NPM_SCOPE`; [`DEFAULT_INDEX`] without it): an address or a file, or `npm:<package>`
    /// for the index package on the npm registries. A malformed scope leaves [`DEFAULT_INDEX`]
    /// here; [`load`] refuses it before reading anything.
    pub fn choose(given: Option<&str>) -> Self {
        let location = given
            .map(str::to_owned)
            .or_else(|| std::env::var(INDEX_VARIABLE).ok().filter(|value| !value.trim().is_empty()))
            .unwrap_or_else(|| Scope::from_env().map_or_else(|_| DEFAULT_INDEX.to_owned(), |scope| format!("npm:{}", scope.index_package())));
        Self { location }
    }

    /// Where it is, as a message or a list may show it ([`crate::fetch::shown`]).
    pub fn shown(&self) -> String {
        crate::fetch::shown(&self.location)
    }

    fn cache_file(&self, home: &Home) -> PathBuf {
        let key = hex::encode(&Sha256::digest(self.location.as_bytes())[..8]);
        home.cache().join(format!("kits-index-{key}.json"))
    }

    /// How long ago the copy of this index kept in `home` was read; `None` when none is kept.
    pub fn kept_age(&self, home: &Home) -> Option<Duration> {
        let at = std::fs::metadata(self.cache_file(home)).and_then(|meta| meta.modified()).ok()?;
        Some(SystemTime::now().duration_since(at).unwrap_or_default())
    }
}

/// An index read, and how.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub index: Index,
    /// Where it came from, to be shown: an address, a file, or `npm:<package>@<version> from <registry>`.
    pub location: String,
    /// `Some(why)` when it is the copy kept from an earlier read, because reading it now failed.
    pub stale: Option<String>,
    /// The npm registries its packages are downloaded from (`registry::configured`).
    pub registries: Registries,
}

/// How fresh the index must be.
#[derive(Clone, Copy, Debug)]
pub enum Freshness {
    /// Read it now; the kept copy only when that fails.
    Now,
    /// The kept copy when it is younger than this; else as [`Freshness::Now`].
    Within(Duration),
}

/// Reads the index from `source`, keeping each good read in the home's cache. Its packages must be
/// those of the scope `KITION_NPM_SCOPE` names; a malformed scope is refused before anything is read.
pub fn load(home: &Home, source: &Source, freshness: Freshness) -> Result<Loaded, String> {
    let scope = Scope::from_env()?;
    let cache = source.cache_file(home);
    let cached = || -> Option<Index> { Index::parse(&crate::home::read_small(&cache).ok()?, &scope).ok() };
    if let Freshness::Within(age) = freshness {
        let young = std::fs::metadata(&cache)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|since| since < age);
        if young && let Some(index) = cached() {
            return Ok(Loaded { index, location: source.shown(), stale: None, registries: registry::configured() });
        }
    }
    let read = match source.location.strip_prefix("npm:") {
        Some(package) => read_package(home, package, &scope),
        None => crate::fetch::read_text(&source.location, INDEX_LIMIT).map(|text| (text, source.shown())),
    }
    .and_then(|(text, location)| Index::parse(&text, &scope).map(|index| (index, text, location)));
    match read {
        Ok((index, text, location)) => {
            // A cache that cannot be written only costs the offline copy.
            let _ = std::fs::create_dir_all(home.cache()).and_then(|()| {
                let scratch = crate::fetch::scratch(&home.cache(), "index");
                std::fs::write(&scratch, text)?;
                std::fs::rename(&scratch, &cache)
            });
            Ok(Loaded { index, location, stale: None, registries: registry::configured() })
        }
        Err(error) => match cached() {
            Some(index) => Ok(Loaded { index, location: source.shown(), stale: Some(error), registries: registry::configured() }),
            None => Err(error),
        },
    }
}

/// The index in the npm package `package` at its `latest`, from the first registry that has it:
/// its `kits-index.json`, and where it came from. The tarball must have the integrity the
/// registry's own metadata gives, which finds a cut or damaged download; it does not show that the
/// registry serves the index kition-sdk published.
fn read_package(home: &Home, package: &str, scope: &Scope) -> Result<(String, String), String> {
    if !scope.owns(package) {
        return Err(format!("{package} is not a package of {}", scope.name()));
    }
    let registries = registry::configured();
    let (metadata, answered) = registry::read_json(&registries, &registry::metadata_path(package, "latest"), 4 * 1024 * 1024)?;
    let version = metadata
        .get("version")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{}: {package}'s latest names no version", registry::shown(&answered)))?
        .to_owned();
    // A first publish: npm points latest at its placeholder until the version published shows.
    if registry::is_placeholder(&version) {
        return Err(registry::being_published(package));
    }
    let integrity = metadata.pointer("/dist/integrity").and_then(serde_json::Value::as_str).filter(|integrity| registry::integrity_form(integrity));
    let integrity = integrity.ok_or_else(|| format!("{}: {package}@{version} gives no sha512 integrity", registry::shown(&answered)))?.to_owned();
    // The registry that answered first, then the others.
    let mut order = vec![answered.clone()];
    order.extend(registries.0.into_iter().filter(|other| other != &answered));
    std::fs::create_dir_all(home.tmp()).map_err(|error| format!("cannot write {}: {error}", home.tmp().display()))?;
    let file = crate::fetch::scratch(&home.tmp(), "index");
    let got = registry::download_bounded(&Registries(order), package, &version, INDEX_LIMIT, &integrity, &file);
    let text = got.and_then(|from| {
        let text = registry::read_member(&file, "package/kits-index.json", INDEX_LIMIT).map_err(|why| format!("{package}@{version}: {why}"))?;
        Ok((text, format!("npm:{package}@{version} from {}", registry::shown(&from))))
    });
    let _ = std::fs::remove_file(&file);
    text
}
