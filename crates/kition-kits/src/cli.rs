// Copied from kition-sdk crates/kition-kits/src/cli.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The command lines of `kition-kits` (`serve`) and `kition-kits-mcp`, shared with `kition`
//! (`kition serve`, `kition mcp`), which runs the same code.

pub mod mcp;
pub mod serve;

use std::path::PathBuf;
use std::sync::Arc;

use kition_kit_host::{FontSource, SystemFonts};

/// Which fonts the kits are lent: what a document names is then drawn as its reader sees it in other
/// programs, and alike by the editor's page and by a kit without one, which are lent the same
/// ([`crate::KitManager::with_fonts`]).
#[derive(Default)]
struct Fonts {
    /// `--no-system-fonts`: not those installed on this machine.
    no_system: bool,
    /// `--fonts`: those in these folders.
    folders: Vec<PathBuf>,
}

impl Fonts {
    /// Takes the folder `--fonts` names. One that is not there is refused at the start: a mistyped one
    /// would else show only as wrong fonts in a document.
    fn add_folder(&mut self, folder: &str) -> Result<(), String> {
        let folder = PathBuf::from(folder);
        if !folder.is_dir() {
            return Err(format!("--fonts must name a folder, and {} is none", folder.display()));
        }
        self.folders.push(folder);
        Ok(())
    }

    /// The fonts to lend; `None` when there are none. They are looked through when the first kit asks.
    fn source(&self) -> Option<Arc<dyn FontSource>> {
        let fonts = SystemFonts::with_folders(&self.folders);
        match (self.no_system, self.folders.is_empty()) {
            (true, true) => None,
            (true, false) => Some(Arc::new(fonts.without_installed())),
            (false, _) => Some(Arc::new(fonts)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_are_lent_from_the_machine_from_folders_from_both_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let mut fonts = Fonts::default();
        assert!(fonts.source().is_some(), "the machine's");
        fonts.no_system = true;
        assert!(fonts.source().is_none());
        assert_eq!(fonts.add_folder(&folder.path().display().to_string()), Ok(()));
        assert!(fonts.source().is_some_and(|source| source.families().is_empty()), "the folder's alone, which has none yet");
        let refused = fonts.add_folder(&folder.path().join("nowhere").display().to_string());
        assert!(refused.is_err_and(|why| why.contains("--fonts must name a folder") && why.contains("nowhere")));
    }
}
