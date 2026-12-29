//! A new file on a disk that cannot put a finished one in its place without replacing: one with
//! neither hard links nor a rename that refuses (ExFAT, some network shares).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

/// Takes the name `path`, which no file may have (`AlreadyExists`), and gives `write` the file that
/// took it. Nothing goes by the name after that: what another program puts there meanwhile is neither
/// replaced nor, when `write` fails, removed. The file that failed is.
pub fn write_claimed(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ alone: nobody writes, moves or removes the file until it is closed.
        options.share_mode(1);
    }
    let mut file = options.open(path)?;
    let result = write(&mut file).and_then(|()| file.sync_all());
    let failed = result.is_err() && is_at(&file, path);
    drop(file);
    if failed {
        let _ = fs::remove_file(path);
    }
    result
}

/// Gives the finished file `from` the name `to`, which no file may have (`AlreadyExists`), in the same
/// folder. The name is taken by an empty file first, so whoever reads it reads nothing or the whole.
pub fn rename_claimed(from: &Path, to: &Path) -> io::Result<()> {
    drop(OpenOptions::new().write(true).create_new(true).open(to)?);
    fs::rename(from, to).inspect_err(|_| {
        if fs::metadata(to).is_ok_and(|there| there.len() == 0) {
            let _ = fs::remove_file(to);
        }
    })
}

/// Whether the file at `path` is `file`.
#[cfg(unix)]
fn is_at(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), fs::symlink_metadata(path)) {
        (Ok(file), Ok(there)) => (file.dev(), file.ino()) == (there.dev(), there.ino()),
        _ => false,
    }
}

/// It is: nobody puts another there while it is open (`share_mode`).
#[cfg(not(unix))]
fn is_at(_file: &File, _path: &Path) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn a_new_file_that_fails_is_gone_and_one_that_is_there_is_never_taken() {
        let dir = ok(tempfile::tempdir());
        let path = dir.path().join("Movie.mp4");
        let failed = write_claimed(&path, |file| {
            file.write_all(b"mi")?;
            Err(io::Error::other("the disk is full"))
        });
        assert_eq!(
            failed.err().map(|error| error.to_string()).as_deref(),
            Some("the disk is full")
        );
        assert!(!path.exists());
        ok(write_claimed(&path, |file| file.write_all(b"mine")));
        let refused = write_claimed(&path, |file| file.write_all(b"again"));
        assert_eq!(
            refused.err().map(|error| error.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(ok(fs::read(&path)), b"mine");
    }

    #[test]
    fn a_finished_file_takes_a_free_name_whole_and_replaces_none() {
        let dir = ok(tempfile::tempdir());
        let (from, to) = (dir.path().join(".finished"), dir.path().join("Movie.mp4"));
        ok(fs::write(&from, "whole"));
        ok(rename_claimed(&from, &to));
        assert_eq!(ok(fs::read(&to)), b"whole");
        assert!(!from.exists());
        ok(fs::write(&from, "other"));
        let refused = rename_claimed(&from, &to);
        assert_eq!(
            refused.err().map(|error| error.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(ok(fs::read(&to)), b"whole");
        // What cannot be moved leaves no empty file behind.
        ok(fs::remove_file(&to));
        assert!(rename_claimed(&dir.path().join("none"), &to).is_err());
        assert!(!to.exists());
    }

    /// Windows lets nobody do this while the file is open.
    #[cfg(unix)]
    #[test]
    fn what_another_program_puts_there_meanwhile_stays() {
        let dir = ok(tempfile::tempdir());
        let path = dir.path().join("Movie.mp4");
        for fails in [false, true] {
            let _ = fs::remove_file(&path);
            let result = write_claimed(&path, |file| {
                file.write_all(b"mi")?;
                fs::remove_file(&path)?;
                fs::write(&path, "theirs")?;
                if fails {
                    return Err(io::Error::other("the disk is full"));
                }
                file.write_all(b"ne")
            });
            assert_eq!(result.is_err(), fails);
            assert_eq!(ok(fs::read(&path)), b"theirs");
        }
    }
}
