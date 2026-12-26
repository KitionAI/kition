//! `desktop/placed.json`: which files in the Kition home Kition put there for its command. A name says
//! nothing of who made a file: what is not in this list is somebody's own, and is neither replaced nor
//! deleted.
//!
//! ```json
//! { "format": 1, "files": { "desktop/bin/1.2.0/kition": "sha256-9f86...", "desktop/bin/current": null } }
//! ```
//!
//! A file is listed before it is made, so one that a stopped Kition left is in the list, and so is the
//! new one being written beside it ([`beside`]). A program that has run has the digest of what ran.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const FORMAT: u64 = 1;
/// The most that is read of a file that is a line or a list.
const SMALL: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ours {
    files: BTreeMap<String, Option<String>>,
}

#[derive(Serialize, Deserialize)]
struct Listed {
    format: u64,
    files: BTreeMap<String, Option<String>>,
}

impl Ours {
    /// The list in the file's `text`; `None` when it is not one.
    pub fn read(text: &[u8]) -> Option<Self> {
        let listed: Listed = serde_json::from_slice(text).ok()?;
        (listed.format == FORMAT).then_some(Self {
            files: listed.files,
        })
    }

    pub fn text(&self) -> String {
        let listed = Listed {
            format: FORMAT,
            files: self.files.clone(),
        };
        let text = serde_json::to_string_pretty(&listed).unwrap_or_default();
        format!("{text}\n")
    }

    pub fn has(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    /// The digest of the program `file` when it last ran for Kition.
    pub fn ran(&self, file: &str) -> Option<&str> {
        self.files.get(file)?.as_deref()
    }

    /// `file` is about to be made. What is made there has not run.
    pub fn add(&mut self, file: String) {
        self.files.insert(file, None);
    }

    pub fn has_run(&mut self, file: String, digest: &str) {
        self.files.insert(file, Some(digest.to_owned()));
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Keeps the files that `there` finds.
    pub fn retain(&mut self, there: impl Fn(&str) -> bool) {
        self.files.retain(|file, _| there(file));
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Where the next content of `path` is written before it takes the place.
pub fn beside(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".kition-{name}"))
}

/// What is at `path` itself, not where a link there leads.
pub fn itself(path: &Path) -> Option<fs::Metadata> {
    fs::symlink_metadata(path).ok()
}

/// The bytes of the plain file at `path`, `None` when nothing is there. Anything else is refused before
/// it is opened: a pipe would be waited for without an end.
pub fn plain(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let Some(file) = itself(path) else {
        return Ok(None);
    };
    if !file.is_file() || file.len() > SMALL {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "it is not a file of Kition's",
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(SMALL).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// The digest of all that `bytes` has.
pub fn digest(mut bytes: impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut bytes, &mut hash)?;
    Ok(format!("sha256-{}", hex::encode(hash.finalize())))
}

/// The digest of the file at `path`: `None` when nothing is there, and one that no file has when it is
/// something else, such as a folder or a link.
pub fn digest_there(path: &Path) -> io::Result<Option<String>> {
    match itself(path) {
        None => Ok(None),
        Some(file) if file.is_file() => digest(File::open(path)?).map(Some),
        Some(_) => Ok(Some(String::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_as_it_was_written() {
        let mut ours = Ours::default();
        ours.add("desktop/bin/current".into());
        ours.has_run("desktop/bin/1.0.0/kition".into(), "sha256-ab");
        assert_eq!(ours.ran("desktop/bin/1.0.0/kition"), Some("sha256-ab"));
        assert_eq!(ours.ran("desktop/bin/current"), None);
        assert_eq!(Ours::read(ours.text().as_bytes()), Some(ours.clone()));
        ours.add("desktop/bin/1.0.0/kition".into());
        assert_eq!(ours.ran("desktop/bin/1.0.0/kition"), None);
        for other in [
            "",
            "{",
            "[]",
            r#"{"format":2,"files":{}}"#,
            r#"{"format":1}"#,
        ] {
            assert_eq!(Ours::read(other.as_bytes()), None, "{other}");
        }
    }
}
