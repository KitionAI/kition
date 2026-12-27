// Copied from kition-sdk crates/kition-resources/src/lock.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `resources.lock.json`: the files a kit may ask for, beside its `kit.json`. A tool writes it
//! (`tools/resources.mjs`); the kit's package vouches for it, and it for each file.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The lock's name in a kit's package, beside `kit.json`.
pub const FILE_NAME: &str = "resources.lock.json";

/// The most that is read of a lock.
const LONGEST: u64 = 16 * 1024 * 1024;

/// The version of the lock's format this program reads.
pub const FORMAT: u32 = 1;

/// The files a kit may ask for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    pub format: u32,
    pub files: Vec<LockedFile>,
}

/// One file of a [`Lock`]. A field this program does not know is ignored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedFile {
    /// What the engine and people name it by: `fonts/inter/Inter-Variable.ttf`.
    pub path: String,
    /// The SHA-256 of its bytes, in lower-case hexadecimal: what the folder names it by.
    pub sha256: String,
    /// Its length in bytes.
    pub size: u64,
    pub install: Install,
    /// The package it is got from, `<name>@<version>`; `None` for one that only comes with the kit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<License>,
    /// What the engine needs to choose the file without reading it; the engine's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<serde_json::Value>,
}

/// When a file is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Install {
    /// With the kit.
    Kit,
    /// Once a document uses it. Also what a word means that a later format may bring.
    #[serde(other)]
    Use,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
    /// Its SPDX identifier: `OFL-1.1`.
    pub id: String,
    /// The path of its text, a file of the package it comes in.
    pub text: String,
}

impl Lock {
    /// Reads a lock's text; refused when any file of it could leave the folder or is listed twice
    /// with different bytes.
    pub fn parse(text: &str) -> Result<Self, String> {
        let lock: Self = serde_json::from_str(text).map_err(|error| format!("{FILE_NAME} is no lock: {error}"))?;
        if lock.format != FORMAT {
            return Err(format!("{FILE_NAME} has the format {}, and this program reads {FORMAT}", lock.format));
        }
        let mut paths = BTreeSet::new();
        for file in &lock.files {
            file.check().map_err(|why| format!("{FILE_NAME}: {}: {why}", file.path))?;
            if !paths.insert(file.path.as_str()) {
                return Err(format!("{FILE_NAME}: {}: is listed twice", file.path));
            }
        }
        Ok(lock)
    }

    /// The lock in a kit's package `folder`; `None` when the kit has none.
    pub fn beside(folder: &std::path::Path) -> Result<Option<Self>, String> {
        let path = folder.join(FILE_NAME);
        match crate::read_plain(&path, LONGEST) {
            Ok(text) => Self::parse(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("cannot read {}: {error}", path.display())),
        }
    }

    /// The file the engine names `path`.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<&LockedFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// The file whose name in the folder is `name`.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&LockedFile> {
        self.files.iter().find(|file| file.name() == name)
    }
}

impl LockedFile {
    /// Its name in the folder: `<kind>/<sha256>.<extension>`, `fonts/29160a80….ttf`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("{}/{}.{}", self.kind(), self.sha256, self.extension())
    }

    /// What it is, the first part of its path: `fonts`.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.path.split_once('/').map_or("", |(kind, _)| kind)
    }

    fn extension(&self) -> &str {
        self.path.rsplit_once('.').map_or("", |(_, extension)| extension)
    }

    fn check(&self) -> Result<(), &'static str> {
        let plain = |name: &str| !name.is_empty() && !name.starts_with('.') && !name.contains(['\\', ':', '\0']);
        if !self.path.contains('/') || !self.path.split('/').all(plain) {
            return Err("is no path of the form <kind>/<file>");
        }
        if !is_kind(self.kind()) {
            return Err("has a kind that is not lower-case letters, digits and hyphens");
        }
        if !is_extension(self.extension()) {
            return Err("has no plain, lower-case extension");
        }
        if !is_hash(&self.sha256) {
            return Err("`sha256` is not 64 lower-case hexadecimal digits");
        }
        if self.size == 0 {
            return Err("is empty");
        }
        Ok(())
    }
}

/// A folder's name, and a part of an address, on every system.
fn is_kind(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_extension(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `name` is one a file has in the folder ([`LockedFile::name`]), and no other path.
pub(crate) fn is_name(name: &str) -> bool {
    let file = |file: &str| file.split_once('.').is_some_and(|(hash, extension)| is_hash(hash) && is_extension(extension));
    name.split_once('/').is_some_and(|(kind, rest)| is_kind(kind) && file(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(path: &str, sha256: &str, rest: &str) -> Result<Lock, String> {
        Lock::parse(&format!(r#"{{"format":1,"files":[{{"path":"{path}","sha256":"{sha256}","size":3,"install":"use"{rest}}}]}}"#))
    }

    #[test]
    fn a_file_is_named_by_its_kind_and_its_content() {
        let hash = "ab".repeat(32);
        let lock = lock("fonts/inter/Inter-Variable.ttf", &hash, "").unwrap();
        let file = lock.file("fonts/inter/Inter-Variable.ttf").unwrap();
        assert_eq!(file.name(), format!("fonts/{hash}.ttf"));
        assert_eq!(lock.named(&file.name()), Some(file));
        assert!(lock.file("fonts/other.ttf").is_none());
    }

    #[test]
    fn what_a_later_format_adds_is_carried_or_ignored() {
        let lock = lock("luts/film.cube", &"0".repeat(64), r#","about":{"anything":[1]},"priority":7"#).unwrap();
        assert_eq!(lock.files[0].about, Some(serde_json::json!({ "anything": [1] })));
        assert_eq!(serde_json::from_str::<Install>("\"idle\"").unwrap(), Install::Use);
    }

    #[test]
    fn a_name_that_could_leave_the_folder_is_refused() {
        let hash = "0".repeat(64);
        for path in [
            "../secret.ttf",
            "fonts/../../x.ttf",
            "/etc/x.ttf",
            "loose.ttf",
            "fonts/x",
            "fonts/x.t/t",
            "fonts/.x.ttf",
            "C:/x.ttf",
            "fonts/x.TTF",
            "Fonts/x.ttf",
            "my fonts/x.ttf",
        ] {
            assert!(lock(path, &hash, "").is_err(), "{path}");
        }
        for sha256 in ["", "../../../etc/passwd", &"AB".repeat(32), &"0".repeat(63)] {
            assert!(lock("fonts/x.ttf", sha256, "").is_err(), "{sha256}");
        }
        assert!(Lock::parse(r#"{"format":2,"files":[]}"#).unwrap_err().contains("format 2"));
    }
}
