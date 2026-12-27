// Copied from kition-sdk crates/kition-kits/src/originals.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Keeping a person's file as it was before a save of this host replaces it (document-data
//! standard, D20): an editor page's save (`KitManager::write_file`) and a headless kit's commit
//! (`GrantStore`).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, PoisonError};

use kition_document_store::{DocumentStore, Originals, file_stamp};
use kition_kit_host::files::Commits;

/// The originals of one workspace's files.
pub(crate) struct Keeper {
    store: DocumentStore,
    /// The files this process made, by their stamp: the first save of one replaces nothing of the
    /// person's.
    made: Mutex<HashMap<PathBuf, String>>,
    /// Done once an older Kition's store was looked for: an id given before it moved would leave
    /// the file without its data.
    older_store: Once,
}

impl Keeper {
    pub(crate) fn new(workspace: &Path) -> Self {
        Self { store: DocumentStore::new(workspace), made: Mutex::default(), older_store: Once::new() }
    }

    /// The originals of `file`; `None` for a file of the host's own (a draft in `.kition/`).
    fn of(&self, file: &Path) -> io::Result<Option<Originals>> {
        let Ok(path) = file.strip_prefix(self.store.root()) else {
            return Ok(None);
        };
        if path.starts_with(".kition") {
            return Ok(None);
        }
        self.older_store.call_once(|| kition_document_store::move_older_store(self.store.root()));
        self.store.originals(&path.to_string_lossy()).map(Some)
    }

    fn is_made(&self, file: &Path) -> bool {
        let made = self.made.lock().unwrap_or_else(PoisonError::into_inner).remove(file);
        made.is_some() && made == stamp(file)
    }
}

fn stamp(file: &Path) -> Option<String> {
    std::fs::metadata(file).ok().map(|metadata| file_stamp(&metadata))
}

/// The save goes on when an original cannot be kept: refusing it would cost the person the work in
/// the editor. The host's log says it.
impl Commits for Keeper {
    fn replacing(&self, file: &Path, protects: bool) {
        // A copy of the file as it was could be read by anybody (D21).
        if self.is_made(file) || protects {
            return;
        }
        if let Err(error) = self.of(file).and_then(|originals| originals.map_or(Ok(()), |originals| originals.keep(file))) {
            eprintln!("[kition] {} is saved without keeping the file as it was: {error}", file.display());
        }
    }

    fn replaced(&self, file: &Path) {
        if let Err(error) = self.of(file).and_then(|originals| originals.map_or(Ok(()), |originals| originals.written(file))) {
            eprintln!("[kition] {} was saved, and not recorded as Kition's own: {error}", file.display());
        }
    }

    fn made(&self, file: &Path) {
        if let Some(stamp) = stamp(file) {
            self.made.lock().unwrap_or_else(PoisonError::into_inner).insert(file.to_path_buf(), stamp);
        }
    }
}
