// Copied from kition-sdk crates/kition-resources/src/repository.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The files a kit's lock lists, read where its repository has them: for the kit's build and its
//! tests, which have no host and may run on a machine that installed no kit.

use std::path::{Path, PathBuf};

use crate::{FILE_NAME, Folder, Lock, LockedFile, sha256_of};

/// The sources of the files a kit brings.
#[derive(Clone, Debug)]
pub struct RepositoryFiles {
    lock: Lock,
    /// The kition-resources checkout, which has the files at their paths (`fonts/inter/Inter-Variable.ttf`).
    root: PathBuf,
}

impl RepositoryFiles {
    /// The files of the kit whose repository is `repo`, in the kition-resources checkout: the one
    /// `KITION_RESOURCES_DIR` names, or the one beside `repo`.
    pub fn of(repo: &Path) -> Result<Self, String> {
        Self::in_checkout(repo, std::env::var_os("KITION_RESOURCES_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from))
    }

    fn in_checkout(repo: &Path, checkout: Option<PathBuf>) -> Result<Self, String> {
        let lock = Lock::beside(repo)?.ok_or_else(|| format!("{} has no {FILE_NAME}", repo.display()))?;
        Ok(Self { lock, root: checkout.unwrap_or_else(|| repo.join("../kition-resources")) })
    }

    /// The paths of the files themselves, without the texts of their licences.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files().map(|file| file.path.as_str())
    }

    /// The bytes of the file at `path`, those the lock says.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.found(path).map(|(_, bytes)| bytes)
    }

    /// Puts the files where a program run from `folder` reads them, its `resources/`.
    pub fn place(&self, folder: &Path) -> Result<(), String> {
        let kept = Folder::new(folder.join("resources"));
        std::fs::create_dir_all(kept.root()).map_err(|error| format!("{}: {error}", kept.root().display()))?;
        for file in self.files().filter(|file| !kept.has(file)) {
            let part = kept.root().join(format!(".{}-{}", std::process::id(), file.sha256));
            std::fs::write(&part, self.read(&file.path)?).map_err(|error| format!("{}: {error}", part.display()))?;
            kept.place(&part, file)?;
        }
        Ok(())
    }

    fn found(&self, path: &str) -> Result<(PathBuf, Vec<u8>), String> {
        let file = self.lock.file(path).ok_or_else(|| format!("{FILE_NAME} lists no {path}"))?;
        let from = self.root.join(path);
        let bytes = std::fs::read(&from).ok().filter(|bytes| sha256_of(bytes) == file.sha256);
        bytes.map(|bytes| (from, bytes)).ok_or_else(|| {
            format!(
                "no {path} with the bytes {FILE_NAME} lists in {} (KITION_RESOURCES_DIR, or a kition-resources checkout beside the repository)",
                self.root.display()
            )
        })
    }

    fn files(&self) -> impl Iterator<Item = &LockedFile> {
        self.lock.files.iter().filter(|file| file.license.is_some())
    }
}

/// For the build script of a kit's headless program, in the repository `repo`: puts the files its lock
/// lists into `resources/` beside the program Cargo writes, so one started from the build folder (by a
/// test, or by a person) has them with no host and no network. The packages of a release do not have
/// that folder. A file that is not there is a warning: the program then asks its host for it.
pub fn place_beside_program(repo: &Path) {
    println!("cargo::rerun-if-env-changed=KITION_RESOURCES_DIR");
    println!("cargo::rerun-if-changed={}", repo.join(FILE_NAME).display());
    let placed = RepositoryFiles::of(repo).and_then(|files| {
        for path in files.paths() {
            println!("cargo::rerun-if-changed={}", files.found(path)?.0.display());
        }
        let out = std::env::var_os("OUT_DIR").map(PathBuf::from).unwrap_or_default();
        let programs = programs_of(&out).ok_or_else(|| format!("no build folder in {}", out.display()))?;
        files.place(programs)
    });
    if let Err(why) = placed {
        println!("cargo::warning=the program built here draws without some of its files: {why}");
    }
}

/// The folder Cargo writes programs to, of a build script's `OUT_DIR` (`target/debug/build/…/out`).
fn programs_of(out: &Path) -> Option<&Path> {
    out.ancestors().find(|folder| folder.file_name().is_some_and(|name| name == "build")).and_then(Path::parent)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_files_come_from_the_repository_with_the_bytes_of_the_lock_and_are_placed_by_them() {
        let folder = std::env::temp_dir().join(format!("kition-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let repo = folder.join("kition-song");
        let font = folder.join("kition-resources/fonts/song/Song.ttf");
        std::fs::create_dir_all(font.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        assert!(RepositoryFiles::in_checkout(&repo, None).unwrap_err().contains("has no resources.lock.json"));
        let lock = format!(
            r#"{{"format":1,"files":[{{"path":"fonts/song/Song.ttf","sha256":"{}","size":4,"install":"use","license":{{"id":"OFL-1.1","text":"fonts/song/OFL.txt"}}}},{{"path":"fonts/song/OFL.txt","sha256":"{}","size":5,"install":"use"}}]}}"#,
            sha256_of(b"song"),
            sha256_of(b"terms"),
        );
        std::fs::write(repo.join(FILE_NAME), lock).unwrap();
        std::fs::write(&font, b"tune").unwrap();
        let files = RepositoryFiles::in_checkout(&repo, None).unwrap();
        assert_eq!(files.paths().collect::<Vec<_>>(), ["fonts/song/Song.ttf"], "not the text of its licence");
        assert!(files.read("fonts/song/Song.ttf").unwrap_err().contains("KITION_RESOURCES_DIR"), "other bytes are not the file");
        std::fs::write(&font, b"song").unwrap();
        assert_eq!(files.read("fonts/song/Song.ttf").unwrap(), b"song");
        let elsewhere = RepositoryFiles::in_checkout(&repo, Some(folder.join("elsewhere"))).unwrap();
        assert!(elsewhere.read("fonts/song/Song.ttf").unwrap_err().contains("elsewhere"), "only the checkout that is named");

        let programs = repo.join("target/debug");
        for out in ["build/kition-song-1a2b/out", "build/kition-song/1a2b/out"] {
            assert_eq!(programs_of(&programs.join(out)), Some(programs.as_path()));
        }
        files.place(&programs).unwrap();
        files.place(&programs).unwrap();
        let kept: Vec<_> = Folder::new(programs.join("resources")).files().into_iter().map(|(name, _, _)| name).collect();
        assert_eq!(kept, [format!("fonts/{}.ttf", sha256_of(b"song"))]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
