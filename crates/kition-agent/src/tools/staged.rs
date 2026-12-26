//! Files one tool call changes together. Every change is worked out in memory first, each over
//! what the earlier ones left, so a change that cannot be made leaves the workspace as it was;
//! then all of them are written, and a write that fails puts back what was written before it.

use std::path::{Path, PathBuf};

use crate::reads::{SessionReads, version};
use crate::workspace::{Workspace, write_atomically};

struct File {
    /// Where the file is, or will be.
    path: PathBuf,
    /// One file for every way to write its path.
    key: PathBuf,
    /// What is there now.
    original: Option<Vec<u8>>,
    /// What the changes so far make of it.
    staged: Option<Vec<u8>>,
    /// The same file under a new name, which only differs in how it is written.
    renamed: Option<PathBuf>,
    /// The file whose text this one was made from, when it was moved.
    from: Option<usize>,
}

pub struct Staged<'a> {
    workspace: &'a Workspace,
    files: Vec<File>,
}

/// `path` with its folder's links resolved, and the file's own where it exists.
fn key(path: &Path) -> PathBuf {
    if let Ok(key) = std::fs::canonicalize(path) {
        return key;
    }
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => std::fs::canonicalize(folder)
            .unwrap_or_else(|_| folder.to_path_buf())
            .join(name),
        _ => path.to_path_buf(),
    }
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

impl<'a> Staged<'a> {
    pub fn new(workspace: &'a Workspace) -> Self {
        Self {
            workspace,
            files: Vec::new(),
        }
    }

    /// The cleaned path of `raw` and the file there.
    fn file(&mut self, raw: &str) -> Result<(String, usize), String> {
        let (relative, path) = self.workspace.locate_write(raw, false)?;
        let key = key(&path);
        if let Some(index) = self.files.iter().position(|file| file.key == key) {
            return Ok((relative, index));
        }
        let original = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(_) if path.is_dir() => return Err(format!("`{relative}` is a directory")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !is_link(&path) => None,
            Err(error) => return Err(format!("read {relative}: {error}")),
        };
        self.files.push(File {
            path,
            key,
            staged: original.clone(),
            original,
            renamed: None,
            from: None,
        });
        Ok((relative, self.files.len() - 1))
    }

    /// The content at `raw` as the changes so far leave it.
    pub fn content(&mut self, raw: &str) -> Result<Option<&[u8]>, String> {
        let (_, index) = self.file(raw)?;
        Ok(self.files[index].staged.as_deref())
    }

    /// A new file at `raw`, where none may be.
    pub fn create(&mut self, raw: &str, content: Vec<u8>) -> Result<(), String> {
        let (relative, index) = self.file(raw)?;
        let file = &mut self.files[index];
        if file.staged.is_some() {
            return Err(format!(
                "`{relative}` exists already, and it would be replaced. Nothing was written. Use another name, or change the file with `*** Update File`."
            ));
        }
        file.staged = Some(content);
        Ok(())
    }

    pub fn replace(&mut self, raw: &str, content: Vec<u8>) -> Result<(), String> {
        let (_, index) = self.file(raw)?;
        self.files[index].staged = Some(content);
        Ok(())
    }

    pub fn remove(&mut self, raw: &str) -> Result<(), String> {
        let (_, index) = self.file(raw)?;
        self.files[index].staged = None;
        Ok(())
    }

    /// Moves the file at `from` to `to`, where none may be, with new content.
    pub fn rename(&mut self, from: &str, to: &str, content: Vec<u8>) -> Result<(), String> {
        let (_, from_path) = self.workspace.locate_write(from, false)?;
        let (_, to_path) = self.workspace.locate_write(to, false)?;
        // `Budget.txt` and `budget.txt` are one file on a disk that does not tell case apart.
        let same_file =
            key(&from_path) == key(&to_path) && !is_link(&from_path) && !is_link(&to_path);
        if same_file {
            let (_, index) = self.file(from)?;
            let file = &mut self.files[index];
            file.staged = Some(content);
            file.renamed = (from_path != to_path).then_some(to_path);
            return Ok(());
        }
        self.create(to, content)?;
        let (_, source) = self.file(from)?;
        let (_, target) = self.file(to)?;
        self.files[target].from = Some(source);
        self.files[source].staged = None;
        Ok(())
    }

    /// Whether the session knows all of what `index` will hold: it wrote the file here, or it had
    /// read whole what the changes started from.
    fn known(&self, index: usize, reads: &SessionReads<'_>) -> bool {
        let file = &self.files[index];
        match (&file.original, file.from) {
            (None, Some(source)) => self.known(source, reads),
            (None, None) => true,
            (Some(original), _) => reads.is(&file.path, version(original)),
        }
    }

    /// Writes every change, or none when one of them fails.
    pub fn commit(self, reads: &mut SessionReads<'_>) -> Result<(), String> {
        let mut changed: Vec<(&File, bool)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| file.staged != file.original || file.renamed.is_some())
            .map(|(index, file)| (file, self.known(index, reads)))
            .collect();
        // Removals last: until then every file that was there still is.
        changed.sort_by_key(|(file, _)| file.staged.is_none());
        for (index, (file, _)) in changed.iter().enumerate() {
            if let Err(error) = write(file) {
                for (file, _) in changed[..=index].iter().rev() {
                    undo(file);
                }
                let name = self.workspace.relative(&file.path).unwrap_or_default();
                return Err(format!(
                    "failed to write `{name}`: {error}. Nothing was changed."
                ));
            }
        }
        for (file, known) in changed {
            if let (Some(content), true) = (&file.staged, known) {
                let path = file.renamed.as_ref().unwrap_or(&file.path);
                reads.whole(path, version(content));
            }
        }
        Ok(())
    }
}

fn write(file: &File) -> std::io::Result<()> {
    match &file.staged {
        Some(content) => {
            if file.original.as_ref() != Some(content) {
                write_atomically(&file.path, content)?;
            }
            match &file.renamed {
                Some(renamed) => std::fs::rename(&file.path, renamed),
                None => Ok(()),
            }
        }
        None => std::fs::remove_file(&file.path),
    }
}

/// Puts back what was at `file` before the call. A write that did not happen has nothing to undo.
fn undo(file: &File) {
    if let Some(renamed) = &file.renamed {
        let _ = std::fs::rename(renamed, &file.path);
    }
    let result = match &file.original {
        Some(original) if std::fs::read(&file.path).ok().as_ref() == Some(original) => Ok(()),
        Some(original) => write_atomically(&file.path, original),
        None if file.path.exists() => std::fs::remove_file(&file.path),
        None => Ok(()),
    };
    if let Err(error) = result {
        tracing::error!(path = %file.path.display(), %error, "a failed change could not be undone");
    }
}
