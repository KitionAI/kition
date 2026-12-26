//! Files one tool call changes together. Every change is worked out in memory first, each over
//! what the earlier ones left, so a change that cannot be made leaves the workspace as it was;
//! then all of them are written, each only while its file is still the one the change was made
//! from. A write that fails puts back what was written before it, except what another program has
//! saved over since.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use crate::reads::{SessionReads, version};
use crate::workspace::{Workspace, create_file, hidden_sibling, write_atomically};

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
    /// The file the workspace had whose text this one was made from, when it was moved.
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
            let known = &self.files[index].path;
            // A link and what it points at hold one text, but removing or moving one leaves the other.
            if *known != path && (is_link(known) || is_link(&path)) {
                let other = self.workspace.relative(known).unwrap_or_default();
                return Err(format!(
                    "`{relative}` and `{other}` are one file, one of them a link to the other. Nothing was written. Change them in two patches."
                ));
            }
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
        file.from = None;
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
        self.files[target].from = match self.files[source].original {
            Some(_) => Some(source),
            None => self.files[source].from,
        };
        self.files[source].staged = None;
        Ok(())
    }

    /// Whether the session knows all of what `index` will hold: it wrote the file here, or it had
    /// read whole what the changes started from.
    fn known(&self, index: usize, reads: &SessionReads<'_>) -> bool {
        let file = &self.files[index];
        let started = match (&file.original, file.from) {
            (None, Some(source)) => &self.files[source],
            _ => file,
        };
        match &started.original {
            Some(original) => reads.is(&started.path, version(original)),
            None => true,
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
        let mut written = Vec::new();
        for (file, _) in &changed {
            if let Err(error) = write(file, &mut written) {
                let mut kept: Vec<String> = written
                    .iter()
                    .rev()
                    .filter(|step| undo(step).is_err())
                    .map(|step| {
                        format!(
                            "`{}`",
                            self.workspace.relative(step.at()).unwrap_or_default()
                        )
                    })
                    .collect();
                let name = self.workspace.relative(&file.path).unwrap_or_default();
                let own = format!("`{name}`");
                if left_there(file, &error) && !kept.contains(&own) {
                    kept.push(own);
                }
                let outcome = if kept.is_empty() {
                    "Nothing was changed.".to_owned()
                } else {
                    format!(
                        "The patch was taken back, except for {}, which could not be put back or was saved by another program since: read what is there now.",
                        kept.join(", ")
                    )
                };
                return Err(format!("failed to write `{name}`: {error}. {outcome}"));
            }
        }
        for step in &written {
            if let Step::SetAside { aside, path } = step
                && let Err(error) = std::fs::remove_file(aside)
            {
                tracing::error!(path = %path.display(), %error, "a removed file is left under a hidden name");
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

/// What one write did, to put it back.
enum Step<'a> {
    Created {
        path: &'a Path,
        content: &'a [u8],
    },
    Replaced {
        path: &'a Path,
        original: &'a [u8],
        content: &'a [u8],
    },
    Renamed {
        path: &'a Path,
        renamed: &'a Path,
    },
    SetAside {
        path: &'a Path,
        aside: PathBuf,
    },
}

impl Step<'_> {
    fn at(&self) -> &Path {
        match self {
            Self::Created { path, .. }
            | Self::Replaced { path, .. }
            | Self::Renamed { path, .. }
            | Self::SetAside { path, .. } => path,
        }
    }
}

/// Whether `path` still holds `original`: a person or another chat may have saved it since the
/// change was worked out.
fn unchanged(path: &Path, original: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path)? == original {
        return Ok(());
    }
    Err(Error::other(
        "it was saved by another program in the meantime; read it again and make the change in its new text",
    ))
}

fn write<'a>(file: &'a File, written: &mut Vec<Step<'a>>) -> std::io::Result<()> {
    let path = file.path.as_path();
    match (&file.staged, &file.original) {
        (Some(content), None) => {
            create_file(path, content)?;
            written.push(Step::Created { path, content });
        }
        (Some(content), Some(original)) => {
            unchanged(path, original)?;
            if original != content {
                write_atomically(path, content)?;
                written.push(Step::Replaced {
                    path,
                    original,
                    content,
                });
            }
        }
        (None, Some(original)) => {
            unchanged(path, original)?;
            let aside = hidden_sibling(path);
            std::fs::rename(path, &aside)?;
            written.push(Step::SetAside { path, aside });
        }
        (None, None) => {}
    }
    if let Some(renamed) = &file.renamed {
        std::fs::rename(path, renamed)?;
        written.push(Step::Renamed { path, renamed });
    }
    Ok(())
}

/// Whether something is at the name of a new file that failed with `error`: a part of it that could
/// not be removed, or what another program put there meanwhile.
fn left_there(file: &File, error: &Error) -> bool {
    file.original.is_none()
        && file.staged.is_some()
        && error.kind() != ErrorKind::AlreadyExists
        && std::fs::symlink_metadata(&file.path).is_ok()
}

/// Puts back what was there before `step`, unless another program has saved the file since.
fn undo(step: &Step<'_>) -> std::io::Result<()> {
    let result = match step {
        Step::Created { path, content } => {
            unchanged(path, content).and_then(|()| std::fs::remove_file(path))
        }
        Step::Replaced {
            path,
            original,
            content,
        } => unchanged(path, content).and_then(|()| write_atomically(path, original)),
        Step::Renamed { path, renamed } => std::fs::rename(renamed, path),
        Step::SetAside { path, aside } if std::fs::symlink_metadata(path).is_ok() => {
            Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("the removed file is kept as {}", aside.display()),
            ))
        }
        Step::SetAside { path, aside } => std::fs::rename(aside, path),
    };
    result.inspect_err(|error| {
        tracing::error!(path = %step.at().display(), %error, "a failed change could not be undone");
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reads::Reads;

    fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    fn folder(files: &[(&str, &str)]) -> (tempfile::TempDir, Workspace) {
        let dir = ok(tempfile::tempdir());
        for (name, text) in files {
            ok(std::fs::write(dir.path().join(name), text));
        }
        let workspace = Workspace::new(dir.path());
        (dir, workspace)
    }

    fn text(dir: &tempfile::TempDir, name: &str) -> String {
        ok(std::fs::read_to_string(dir.path().join(name)))
    }

    fn count(dir: &tempfile::TempDir) -> usize {
        ok(std::fs::read_dir(dir.path())).count()
    }

    #[test]
    fn a_file_saved_since_the_change_was_worked_out_is_kept_and_so_are_the_others() {
        let (dir, workspace) = folder(&[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]);
        for removed in [false, true] {
            ok(std::fs::write(dir.path().join("b.txt"), "b"));
            let mut files = Staged::new(&workspace);
            ok(files.create("new.txt", b"new".to_vec()));
            ok(files.replace("a.txt", b"A".to_vec()));
            if removed {
                ok(files.content("b.txt"));
                ok(files.remove("b.txt"));
            } else {
                ok(files.replace("b.txt", b"B".to_vec()));
            }
            ok(std::fs::write(
                dir.path().join("b.txt"),
                "saved by a person",
            ));
            let error = files
                .commit(&mut Reads::default().of(1))
                .err()
                .unwrap_or_default();
            assert!(
                error.contains("b.txt") && error.contains("Nothing was changed"),
                "{error}"
            );
            assert_eq!(text(&dir, "b.txt"), "saved by a person");
            assert_eq!(text(&dir, "a.txt"), "a");
            assert_eq!(count(&dir), 3, "no new file, no hidden one");
        }
    }

    #[test]
    fn a_name_taken_meanwhile_is_not_replaced() {
        let (dir, workspace) = folder(&[]);
        let mut files = Staged::new(&workspace);
        ok(files.create("new.txt", b"new".to_vec()));
        ok(std::fs::write(dir.path().join("new.txt"), "a person's"));
        assert!(files.commit(&mut Reads::default().of(1)).is_err());
        assert_eq!(text(&dir, "new.txt"), "a person's");
    }

    /// "Nothing was changed" is not said while a part of a new file, or another program's, is there.
    #[test]
    fn a_new_file_that_failed_and_is_there_is_named() {
        let (dir, workspace) = folder(&[]);
        let mut files = Staged::new(&workspace);
        ok(files.create("new.txt", b"new".to_vec()));
        let file = &files.files[0];
        let failed = Error::other("the disk is full");
        assert!(!left_there(file, &failed));
        ok(std::fs::write(dir.path().join("new.txt"), "ne"));
        assert!(left_there(file, &failed));
        assert!(!left_there(file, &Error::from(ErrorKind::AlreadyExists)));
    }

    #[test]
    fn what_was_saved_over_a_written_file_is_not_taken_back() {
        let (dir, _) = folder(&[("a.txt", "saved by a person")]);
        let path = dir.path().join("a.txt");
        let replaced = Step::Replaced {
            path: &path,
            original: b"a",
            content: b"A",
        };
        assert!(undo(&replaced).is_err());
        let created = Step::Created {
            path: &path,
            content: b"A",
        };
        assert!(undo(&created).is_err());
        assert_eq!(text(&dir, "a.txt"), "saved by a person");
    }

    #[test]
    fn a_new_file_moved_there_and_back_is_written() {
        let (dir, workspace) = folder(&[("old.txt", "old")]);
        let mut files = Staged::new(&workspace);
        ok(files.rename("old.txt", "a.txt", b"1".to_vec()));
        ok(files.rename("a.txt", "b.txt", b"2".to_vec()));
        ok(files.rename("b.txt", "a.txt", b"3".to_vec()));
        ok(files.create("c.txt", b"4".to_vec()));
        let reads = Reads::default();
        ok(files.commit(&mut reads.of(1)));
        assert_eq!((text(&dir, "a.txt").as_str(), count(&dir)), ("3", 2));
        let known = |name: &str, text: &[u8]| reads.of(1).is(&dir.path().join(name), version(text));
        assert!(!known("a.txt", b"3"), "made of a file nobody read");
        assert!(known("c.txt", b"4"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_what_it_points_at_are_not_changed_together() {
        let (dir, workspace) = folder(&[("report.txt", "text")]);
        ok(std::os::unix::fs::symlink(
            "report.txt",
            dir.path().join("alias.txt"),
        ));
        let mut files = Staged::new(&workspace);
        ok(files.replace("report.txt", b"new".to_vec()));
        assert!(files.remove("alias.txt").is_err());

        let mut files = Staged::new(&workspace);
        ok(files.remove("alias.txt"));
        ok(files.commit(&mut Reads::default().of(1)));
        assert_eq!(
            (text(&dir, "report.txt").as_str(), count(&dir)),
            ("text", 1)
        );
    }
}
