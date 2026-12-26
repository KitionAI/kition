//! Desktop secrets as files under `<data>/secrets`. The OS keychain is not
//! used: re-signed builds would prompt for keychain access on every update,
//! so the folder and its files are open to the person's own account only.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

const PLAINTEXT_PREFIX: &str = "plain-v1:";

pub struct SecureStore {
    directory: PathBuf,
}

fn sanitize_key(key: &str) -> String {
    key.replace(['/', '\\'], "_").replace("..", "_")
}

impl SecureStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            directory: data_dir.join("secrets"),
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.directory.join(format!("{}.secret", sanitize_key(key)))
    }

    pub fn set(&self, key: &str, value: &str) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700))?;
        }
        // Whole or not at all, and never readable by others on the way (a temporary file is the
        // person's own from the start).
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        write!(file, "{PLAINTEXT_PREFIX}{value}")?;
        file.as_file().sync_all()?;
        file.persist(self.path(key)).map_err(|error| error.error)?;
        Ok(())
    }

    /// The stored value, or empty when missing or not written by `set`.
    pub fn get(&self, key: &str) -> io::Result<String> {
        match fs::read_to_string(self.path(key)) {
            Ok(data) => Ok(data
                .strip_prefix(PLAINTEXT_PREFIX)
                .unwrap_or_default()
                .to_owned()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(error),
        }
    }

    pub fn delete(&self, key: &str) -> io::Result<()> {
        match fs::remove_file(self.path(key)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_values() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let store = SecureStore::new(dir.path());
        assert_eq!(store.get("a/b").ok().as_deref(), Some(""));
        store
            .set("a/b", "secret")
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(dir.path().join("secrets/a_b.secret").is_file());
        assert_eq!(store.get("a/b").ok().as_deref(), Some("secret"));
        #[cfg(unix)]
        for (path, mode) in [("secrets", 0o700), ("secrets/a_b.secret", 0o600)] {
            use std::os::unix::fs::PermissionsExt;
            let metadata =
                fs::metadata(dir.path().join(path)).unwrap_or_else(|err| panic!("{err}"));
            assert_eq!(metadata.permissions().mode() & 0o777, mode, "{path}");
        }
        fs::write(dir.path().join("secrets/other.secret"), "{\"a\":1}")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(store.get("other").ok().as_deref(), Some(""));
        store.delete("a/b").unwrap_or_else(|err| panic!("{err}"));
        store.delete("a/b").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(store.get("a/b").ok().as_deref(), Some(""));
    }
}
