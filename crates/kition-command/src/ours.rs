//! `desktop/placed.json`: which files in the Kition home Kition put there for its command, and what it
//! put. A name says nothing of who made a file: what is not in this list, or is not what the list says,
//! is somebody's own.
//!
//! ```json
//! { "format": 1, "files": { "desktop/bin/1.2.0/kition": { "is": "sha256-9f86...", "ran": true } } }
//! ```
//!
//! The list has a file before the disk does: `next` is what Kition is about to put there, and until it is
//! done the file it writes beside the place ([`beside`]) is Kition's too.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{CURRENT, PROGRAM};

const FORMAT: u64 = 1;
/// Where the programs are in the Kition home.
const BIN: &str = "desktop/bin/";
/// The most that is read of a file that is a line or a list.
const SMALL: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ours {
    files: BTreeMap<String, Put>,
}

/// What Kition put at a path; each content as [`what`] names it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Put {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    is: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// The program that `is` there has run for Kition.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ran: bool,
    /// The folder the file is in, when a link leads out of the Kition home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Listed {
    format: u64,
    files: BTreeMap<String, Put>,
}

impl Ours {
    /// The list in the file's `text`; `None` when it is not one, or names a file that Kition never makes.
    pub fn read(text: &[u8]) -> Option<Self> {
        let listed: Listed = serde_json::from_slice(text).ok()?;
        let good = listed.format == FORMAT && listed.files.keys().all(|file| is_kitions(file));
        good.then_some(Self {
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

    /// Whether `text` is a list that Kition had begun to write: all of the beginning that every list has,
    /// or as much of it as there is.
    pub fn is_begun(text: &[u8]) -> bool {
        let empty = Self::default().text();
        let head = empty.split('}').next().unwrap_or_default().as_bytes();
        text.starts_with(head) || head.starts_with(text)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn has(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    pub fn files(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// The versions whose program Kition put there.
    pub fn versions(&self) -> BTreeSet<String> {
        let versions = self.files.keys().filter_map(|file| version_in(file));
        versions.map(str::to_owned).collect()
    }

    /// Whether Kition put `what` at `file`, or was about to.
    pub fn wrote(&self, file: &str, what: &str) -> bool {
        let put = self.files.get(file);
        put.is_some_and(|put| {
            [&put.is, &put.next]
                .map(Option::as_deref)
                .contains(&Some(what))
        })
    }

    /// The program at `file` when it last ran for Kition.
    pub fn ran(&self, file: &str) -> Option<&str> {
        let put = self.files.get(file).filter(|put| put.ran)?;
        put.is.as_deref()
    }

    pub fn folder(&self, file: &str) -> Option<&str> {
        self.files.get(file)?.folder.as_deref()
    }

    /// What Kition is about to put at `file`, or was when it was stopped.
    pub fn next(&self, file: &str) -> Option<&str> {
        self.files.get(file)?.next.as_deref()
    }

    /// Kition is about to put `what` at `file`, which is in `folder`.
    pub fn begin(&mut self, file: String, what: &str, folder: Option<String>) {
        let put = self.files.entry(file).or_default();
        put.next = Some(what.to_owned());
        put.folder = folder;
    }

    /// Nothing is being put at `file` any more, where `there` is now.
    pub fn end(&mut self, file: &str, there: Option<&str>) {
        let Some(put) = self.files.get_mut(file) else {
            return;
        };
        if let Some(next) = put.next.take()
            && Some(next.as_str()) == there
            && put.is.as_ref() != Some(&next)
        {
            (put.is, put.ran) = (Some(next), false);
        }
        if put.is.is_none() {
            self.files.remove(file);
        }
    }

    /// The program `what` at `file` ran for Kition.
    pub fn has_run(&mut self, file: &str, what: &str) {
        if let Some(put) = self.files.get_mut(file) {
            (put.is, put.next, put.ran) = (Some(what.to_owned()), None, true);
        }
    }

    pub fn forget(&mut self, file: &str) {
        self.files.remove(file);
    }
}

/// Whether `file`, a path in the Kition home, is one that Kition makes for its command.
fn is_kitions(file: &str) -> bool {
    match file.strip_prefix(BIN) {
        Some(name) => name == PROGRAM || name == CURRENT || version_in(file).is_some(),
        None => file == "kits/host.json",
    }
}

/// The version whose program `file` is.
pub fn version_in(file: &str) -> Option<&str> {
    let (version, program) = file.strip_prefix(BIN)?.split_once('/')?;
    (program == PROGRAM && Version::parse(version).is_ok()).then_some(version)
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
    Ok(named(hash))
}

/// The digest of `bytes`.
pub fn digest_of(bytes: &[u8]) -> String {
    named(Sha256::new_with_prefix(bytes))
}

fn named(hash: Sha256) -> String {
    format!("sha256-{}", hex::encode(hash.finalize()))
}

/// How the list names a link to `target`.
pub fn link_to(target: &Path) -> String {
    format!("link {}", target.to_string_lossy())
}

/// What is at `path`, as the list names it: the digest of a file, and where a link leads. `None` when
/// nothing is there; anything else, such as a folder, has a name that nothing of Kition's has.
pub fn what(path: &Path) -> io::Result<Option<String>> {
    match itself(path) {
        None => Ok(None),
        Some(file) if file.is_file() => digest(File::open(path)?).map(Some),
        Some(link) if link.is_symlink() => fs::read_link(path).map(|to| Some(link_to(&to))),
        Some(_) => Ok(Some(String::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> String {
        format!("desktop/bin/1.0.0/{PROGRAM}")
    }

    #[test]
    fn the_list_is_read_as_it_was_written() {
        let (mut ours, program) = (Ours::default(), program());
        ours.begin("desktop/bin/current".into(), "a", None);
        ours.begin(program.clone(), "b", None);
        ours.begin("kits/host.json".into(), "c", Some("/a disk/kits".into()));
        ours.has_run(&program, "b");
        ours.end("kits/host.json", Some("c"));
        let read = Ours::read(ours.text().as_bytes());
        assert_eq!(read, Some(ours.clone()));
        assert_eq!(ours.next("desktop/bin/current"), Some("a"));
        assert_eq!(ours.ran(&program), Some("b"));
        assert_eq!(ours.folder("kits/host.json"), Some("/a disk/kits"));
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

    /// Cleaning up goes by the list, so a list that names anything else is not Kition's.
    #[test]
    fn a_list_names_only_the_files_kition_makes() {
        let list = |file: &str| {
            let files = serde_json::json!({ file: { "is": "a" } });
            let list = serde_json::json!({ "format": 1, "files": files });
            Ours::read(list.to_string().as_bytes()).is_some()
        };
        for file in [
            program(),
            format!("desktop/bin/2.0.0-rc.1+a/{PROGRAM}"),
            format!("desktop/bin/{PROGRAM}"),
            "desktop/bin/current".into(),
            "kits/host.json".into(),
        ] {
            assert!(list(&file), "{file}");
        }
        for file in [
            format!("/tmp/{PROGRAM}"),
            format!("../{PROGRAM}"),
            format!("desktop/bin/../{PROGRAM}"),
            format!("desktop/bin/1.0.0/../{PROGRAM}"),
            format!("desktop/bin/1.0.0/a/{PROGRAM}"),
            format!("desktop/bin/1.0.0\\..\\{PROGRAM}"),
            "desktop/bin/1.0.0/notes".into(),
            "desktop/bin/1.0/current".into(),
            "desktop/bin/".into(),
            "desktop/bin".into(),
            "desktop/off".into(),
            "desktop/placed.json".into(),
            "kits/../host.json".into(),
            "kits/sheet/kit.json".into(),
            "C:\\host.json".into(),
            String::new(),
        ] {
            assert!(!list(&file), "{file}");
        }
    }

    /// A Kition that is stopped leaves the old content or the new one: either is its own.
    #[test]
    fn what_is_put_somewhere_is_known_before_and_after() {
        let file = "kits/host.json";
        let mut ours = Ours::default();
        ours.begin(file.into(), "new", None);
        assert!(ours.wrote(file, "new") && !ours.wrote(file, "old"));
        // It was stopped before, or after.
        let mut before = ours.clone();
        before.end(file, None);
        assert!(before.is_empty());
        ours.end(file, Some("new"));
        assert!(ours.wrote(file, "new") && ours.next(file).is_none());

        ours.has_run(file, "new");
        ours.begin(file.into(), "newer", None);
        assert!(ours.wrote(file, "new") && ours.wrote(file, "newer"));
        assert_eq!(ours.ran(file), Some("new"));
        let mut before = ours.clone();
        before.end(file, Some("new"));
        assert_eq!(before.ran(file), Some("new"));
        // A person's own is there by now.
        before.end(file, Some("a person's"));
        assert!(!before.wrote(file, "a person's"));
        ours.end(file, Some("newer"));
        assert!(!ours.wrote(file, "new") && ours.wrote(file, "newer"));
        assert_eq!(ours.ran(file), None, "these bytes have not run");
    }

    #[test]
    fn a_list_that_was_begun_is_told_from_a_persons_file() {
        let mut ours = Ours::default();
        let whole = ours.text();
        assert!(Ours::is_begun(whole.as_bytes()));
        ours.begin("kits/host.json".into(), "a", None);
        let whole = ours.text();
        for end in 0..=whole.len() {
            assert!(Ours::is_begun(&whole.as_bytes()[..end]), "{end}");
        }
        for other in ["a person's own", "{}", "{ \"format\": 1 }"] {
            assert!(!Ours::is_begun(other.as_bytes()), "{other}");
        }
    }
}
