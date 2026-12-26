// Copied from kition-sdk crates/kition-resources/src/npm.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The npm packages the kits' files come in (`@kition/resource-fonts-inter`), from the registries the
//! kits come from. Only the files the lock lists are taken out of one, each checked.

use std::path::{Path, PathBuf};

use semver::Version;

use crate::registry::{self, Registries, download_unchecked};
use crate::{Fetches, Folder, LockedFile, Source};

/// The npm registries as a source of resource packages.
#[derive(Clone, Debug)]
pub struct Npm(pub Registries);

impl Fetches {
    /// Gets files from npm into `home`: whole ones in `resources/` there, what is on its way in `tmp/`.
    /// All a program that runs kits has to say to have their fonts and other files
    /// (`KitManager::with_resources`). The registries are those this process is set to use
    /// ([`registry::configured`]).
    pub fn from_npm(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        Self::new(Folder::new(home.join("resources")), home.join("tmp"), Npm(registry::configured()))
    }
}

/// What a package may have besides the files the lock lists: its licences and its package.json.
const EXTRAS: u64 = 1 << 20;

impl Source for Npm {
    fn get(&self, from: &str, files: &[LockedFile], into: &Path, checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
        let (package, version) = package_of(from)?;
        let limit = files.iter().map(|file| file.size).sum::<u64>() + EXTRAS;
        let archive = into.join("package.tgz");
        let mut tried = Vec::new();
        for registry in &self.0.0 {
            let got =
                download_unchecked(registry, package, &version, limit, &archive).and_then(|()| take(&archive, files, into)).and_then(
                    |()| match files.iter().find(|file| !checked(file, &into.join(&file.sha256))) {
                        Some(file) => Err(format!("{} in it is not the file the kit's lock names: refused", file.path)),
                        None => Ok(()),
                    },
                );
            match got {
                Ok(()) => return Ok(()),
                Err(why) => tried.push(format!("{registry}: {why}")),
            }
        }
        Err(format!("{from} could not be downloaded (tried {})", tried.join("; ")))
    }
}

/// `<name>@<version>`, when both are plain.
fn package_of(from: &str) -> Result<(&str, String), String> {
    let refused = || format!("{from} is no npm package and version");
    let (package, version) = from.rsplit_once('@').ok_or_else(refused)?;
    let name =
        package.strip_prefix('@').and_then(|scoped| scoped.split_once('/')).map_or(package, |(scope, name)| if scope.is_empty() { "" } else { name });
    let plain =
        |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    let version = Version::parse(version).map_err(|_| refused())?;
    if !plain(name) || name.starts_with('.') {
        return Err(refused());
    }
    Ok((package, version.to_string()))
}

/// Takes `files` out of the package `archive` (`package/<path>`) into the folder `into`, each named by
/// the SHA-256 the lock gives it. Nothing else of the archive is written, whatever its names are.
fn take(archive: &Path, files: &[LockedFile], into: &Path) -> Result<(), String> {
    use std::io::Read as _;
    let broken = |error: std::io::Error| format!("not a .tar.gz archive: {error}");
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(archive).map_err(|error| error.to_string())?));
    let mut left: Vec<&LockedFile> = files.iter().collect();
    for entry in tar.entries().map_err(broken)? {
        let entry = entry.map_err(broken)?;
        let path = entry.path().map_err(broken)?.into_owned();
        let Some(at) = left.iter().position(|file| path == Path::new("package").join(&file.path)) else { continue };
        let file = left.swap_remove(at);
        let mut out = std::fs::File::create(into.join(&file.sha256)).map_err(|error| error.to_string())?;
        std::io::copy(&mut entry.take(file.size + 1), &mut out).map_err(|error| format!("unpacking {} failed: {error}", file.path))?;
    }
    left.first().map_or(Ok(()), |file| Err(format!("it holds no {}", file.path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Install, sha256_of};

    fn file(path: &str, bytes: &[u8]) -> LockedFile {
        LockedFile {
            path: path.into(),
            sha256: sha256_of(bytes),
            size: bytes.len() as u64,
            install: Install::Use,
            from: None,
            license: None,
            about: None,
        }
    }

    fn packed(at: &Path, files: &[(&str, &[u8])]) {
        let out = std::fs::File::create(at).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(out, flate2::Compression::fast()));
        for (name, bytes) in files {
            let mut header = tar::Header::new_old();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            // As an archive made to do harm has them: set_path refuses `..`.
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, *bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn only_the_files_the_lock_lists_are_taken_out_named_by_their_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("package.tgz");
        let into = dir.path().join("into");
        std::fs::create_dir(&into).unwrap();
        packed(&archive, &[("package/package.json", b"{}"), ("package/../../out.ttf", b"out"), ("package/fonts/a/A.ttf", b"face a, and more")]);
        let wanted = file("fonts/a/A.ttf", b"face a");
        take(&archive, std::slice::from_ref(&wanted), &into).unwrap();
        let found: Vec<_> = std::fs::read_dir(&into).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(found, std::slice::from_ref(&wanted.sha256));
        assert!(!dir.path().join("out.ttf").exists());
        assert_eq!(std::fs::read(into.join(&wanted.sha256)).unwrap().len(), 7, "no more than one byte past the lock's size is read");

        let missing = take(&archive, &[file("fonts/b/B.ttf", b"b")], &into).unwrap_err();
        assert!(missing.contains("fonts/b/B.ttf"), "{missing}");
        std::fs::write(&archive, "not an archive").unwrap();
        assert!(take(&archive, &[wanted], &into).unwrap_err().contains("not a .tar.gz archive"));
    }

    #[test]
    fn a_program_says_only_where_its_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let fetches = Fetches::from_npm(dir.path());
        assert_eq!(fetches.folder().root(), dir.path().join("resources"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is written before a kit asks");
    }

    #[test]
    fn a_package_is_a_plain_name_and_a_version() {
        assert_eq!(package_of("@kition/resource-fonts-inter@1.0.0"), Ok(("@kition/resource-fonts-inter", "1.0.0".to_owned())));
        assert_eq!(package_of("fonts@2.1.0"), Ok(("fonts", "2.1.0".to_owned())));
        for refused in [
            "fonts",
            "@kition/fonts",
            "@kition/fonts@latest",
            "@kition/../x@1.0.0",
            "@kition/a/b@1.0.0",
            "@/x@1.0.0",
            "@kition/@1.0.0",
            "https://x/y@1.0.0",
            "Fonts@1.0.0",
        ] {
            assert!(package_of(refused).unwrap_err().contains("no npm package"), "{refused}");
        }
    }

    #[test]
    fn a_registry_that_cannot_give_the_files_passes_to_the_next_and_each_is_named() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing listens there.
        let nowhere = Registries(vec!["http://127.0.0.1:9/".into(), "http://127.0.0.1:1/".into()]);
        let why = Npm(nowhere).get("fonts@1.0.0", &[file("fonts/a.ttf", b"a")], dir.path(), &|_, _| true).unwrap_err();
        assert!(why.starts_with("fonts@1.0.0 could not be downloaded") && why.contains("127.0.0.1:9/") && why.contains("127.0.0.1:1/"), "{why}");
    }
}
