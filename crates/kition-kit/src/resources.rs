// Copied from kition-sdk crates/kition-kit/src/resources.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The files a kit brings with it that not every document needs (engine contract E9c): its fonts, the
//! recordings of its instruments. They are not part of its engine: its package's lock lists them
//! (docs/standards/kit-resources.md), each by its kind, its group and its name
//! (`fonts/inter/Inter-Variable.ttf`). The engine names those a
//! document needs ([`crate::KitDocument::package_resources`], and
//! [`crate::KitDocument::background_resources`] for those nothing it draws depends on), and is given them
//! ([`crate::KitDocument::add_package_resource`]). It opens none itself.
//!
//! Code that knows one kind names its files alone; [`paths`] and [`file_of`] go between those names and
//! the paths.

/// The folder of the kit's fonts.
pub const FONTS: &str = "fonts";

/// Reads a file the kit brings by its path; `None` when it cannot
/// ([`crate::KitDocument::read_package_resources`]).
pub type Reader = std::sync::Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// The paths of the files `files` of `kind`: `fonts/inter/Inter-Variable.ttf` for
/// `inter/Inter-Variable.ttf` of [`FONTS`].
pub fn paths<File: AsRef<str>>(kind: &str, files: impl IntoIterator<Item = File>) -> Vec<String> {
    files.into_iter().map(|file| format!("{kind}/{}", file.as_ref())).collect()
}

/// The name of the file at `path` when it is one of `kind`.
#[must_use]
pub fn file_of<'path>(kind: &str, path: &'path str) -> Option<&'path str> {
    path.strip_prefix(kind)?.strip_prefix('/').filter(|file| !file.is_empty())
}

/// Whether `path` may name a file a kit brings: names between single slashes, none of
/// them hidden or `..`.
#[must_use]
pub fn is_path(path: &str) -> bool {
    !path.contains('\\') && !path.contains(':') && path.split('/').all(|name| !name.is_empty() && !name.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_by_its_kind_and_name() {
        assert_eq!(paths(FONTS, ["A.ttf", "B.otf"]), ["fonts/A.ttf", "fonts/B.otf"]);
        assert_eq!(file_of(FONTS, "fonts/A.ttf"), Some("A.ttf"));
        for other in ["instruments/A.ttf", "fontsA.ttf", "fonts/", "A.ttf", ""] {
            assert_eq!(file_of(FONTS, other), None, "{other:?}");
        }
    }

    #[test]
    fn a_path_stays_in_the_folder() {
        for good in ["fonts/A.ttf", "instruments/piano.opus", "fonts/Song Ti.ttf", "a/b/c.bin"] {
            assert!(is_path(good), "{good:?}");
        }
        for bad in
            ["", "/etc/passwd", "../secret", "fonts/../../secret", "fonts//A.ttf", "fonts/", ".hidden", "fonts/.hidden", "fonts\\A.ttf", "C:/A.ttf"]
        {
            assert!(!is_path(bad), "{bad:?}");
        }
    }
}
