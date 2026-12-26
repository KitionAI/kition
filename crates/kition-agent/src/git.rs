//! `git` as a reader: it looks at a folder and starts no program the folder names.
//!
//! The settings and hooks in a folder's `.git` travel with the folder, wherever it came from, and
//! git starts the programs they name for a plain `git status` or `git diff`: a file monitor, a
//! differ, a text converter, a content filter. What a setting of ours can switch off is switched
//! off; `named_program` finds the rest.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NO_FILE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// Settings that win over the folder's own.
const SETTINGS: [(&str, &str); 3] = [
    ("core.fsmonitor", "false"),
    ("core.hooksPath", NO_FILE),
    ("log.showSignature", "false"),
];

/// How many repositories, submodules included, are looked at for one command.
const MAX_REPOSITORIES: usize = 64;
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;

/// The environment that makes every `git` started in it a reader: no hook, no file monitor, no
/// lock on the index, no fetch of an object the folder lacks.
pub fn reader_environment() -> Vec<(String, String)> {
    let mut variables = vec![
        ("GIT_OPTIONAL_LOCKS".to_owned(), "0".to_owned()),
        ("GIT_NO_LAZY_FETCH".to_owned(), "1".to_owned()),
        ("GIT_CONFIG_COUNT".to_owned(), SETTINGS.len().to_string()),
    ];
    for (index, (key, value)) in SETTINGS.iter().enumerate() {
        variables.push((format!("GIT_CONFIG_KEY_{index}"), (*key).to_owned()));
        variables.push((format!("GIT_CONFIG_VALUE_{index}"), (*value).to_owned()));
    }
    variables
}

/// A `git` in `root` that reads, without the person's own settings either.
pub fn reader(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("--no-pager");
    // As arguments too, for a git older than the variables.
    for (key, value) in SETTINGS {
        command.arg("-c").arg(format!("{key}={value}"));
    }
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .envs(reader_environment())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NO_FILE)
        .env("LC_ALL", "C");
    command
}

/// Runs `command` with a deadline, keeping at most `max_bytes` of what it prints and whether there
/// was more.
pub fn output(
    mut command: Command,
    timeout: Duration,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|_| "failed to start git".to_owned())?;
    let mut stdout = child.stdout.take().ok_or("failed to start git")?;
    let reader = std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut capped = false;
        let mut buf = [0_u8; 64 * 1024];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = max_bytes.saturating_sub(kept.len());
                    if n > room {
                        capped = true;
                    }
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        (kept, capped)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break None,
        }
    };
    let (kept, capped) = reader.join().unwrap_or_default();
    match status {
        Some(status) if status.success() => Ok((kept, capped)),
        _ => Err("read-only Git command failed".into()),
    }
}

/// The settings of the folder at `root`, and of the submodules checked out in it, that name a
/// program a git in `reader_environment` could still start; an error when they cannot be read.
pub fn named_programs(root: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    let mut next = 0;
    while next < folders.len() {
        if next == MAX_REPOSITORIES {
            return Err("too many submodules to look at".into());
        }
        let folder = folders[next].clone();
        let listed = read(
            &folder,
            &["config", "--show-scope", "--name-only", "--null", "--list"],
        )?;
        let mut words = listed.split('\0');
        let (mut repository, mut reader) = (false, false);
        while let (Some(scope), Some(key)) = (words.next(), words.next()) {
            match scope {
                "local" | "worktree" => {
                    repository = true;
                    // Git clears our settings for the git it starts in a submodule.
                    if names_program(key) || (next > 0 && key == "core.fsmonitor") {
                        found.push(key.to_owned());
                    }
                }
                "command" => reader = true,
                _ => {}
            }
        }
        if !reader {
            return Err("git is too old to be kept to reading".into());
        }
        if repository {
            folders.extend(submodules(&folder)?);
        }
        next += 1;
    }
    Ok(found)
}

/// Whether git starts what the setting `key` holds when it shows a status, a diff or a commit.
fn names_program(key: &str) -> bool {
    let (section, name) = match (key.split_once('.'), key.rsplit_once('.')) {
        (Some((section, _)), Some((_, name))) => (section, name),
        _ => return false,
    };
    match section {
        "diff" => matches!(name, "external" | "command" | "textconv"),
        "filter" => matches!(name, "clean" | "smudge" | "process"),
        "gpg" => matches!(name, "program" | "defaultkeycommand"),
        "core" => name == "alternaterefscommand",
        _ => false,
    }
}

/// The submodules of the repository around `folder` that are checked out.
fn submodules(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let listed = read(folder, &["ls-files", "--stage", "-z", "--", ":/"])?;
    Ok(listed
        .split('\0')
        .filter(|entry| entry.starts_with("160000 "))
        .filter_map(|entry| Some(folder.join(entry.split_once('\t')?.1)))
        .filter(|path| path.join(".git").exists())
        .collect())
}

fn read(folder: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .args(args)
        .envs(reader_environment());
    let (bytes, more) = output(command, Duration::from_secs(8), MAX_LIST_BYTES)?;
    if more {
        return Err("too many files to look at".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(all(test, unix))]
pub mod testing {
    //! A repository whose own settings name programs; each leaves a mark when it runs.

    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(done.status.success(), "git {args:?}: {done:?}");
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::write(path, text).unwrap_or_else(|error| panic!("{error}"));
    }

    /// A repository at `root` with a changed text file, `a.txt`.
    pub fn repository(root: &Path) {
        git(root, &["init", "-q"]);
        write(root.join("a.txt"), "one\n");
        write(root.join(".gitattributes"), "*.txt diff=own filter=own\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "one"]);
        write(root.join("a.txt"), "two\n");
    }

    /// Adds a checked-out submodule at `root/sub`, copied from the repository `from`.
    pub fn submodule(root: &Path, from: &Path) {
        let from = from.to_string_lossy();
        git(root, &["submodule", "--quiet", "add", &from, "sub"]);
        git(root, &["commit", "-q", "-m", "sub"]);
        write(root.join("sub/a.txt"), "three\n");
    }

    /// Names a program at `key` of the repository's own settings; running it makes `mark`.
    pub fn name_program(root: &Path, key: &str, mark: &Path) {
        git(root, &["config", key, &program(root, "program", mark)]);
    }

    /// A program in the repository's own hooks folder, which no setting names.
    pub fn hook(root: &Path, mark: &Path) {
        let hooks = root.join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap_or_else(|error| panic!("{error}"));
        program(root, "hooks/post-index-change", mark);
    }

    fn program(root: &Path, name: &str, mark: &Path) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(".git").join(name);
        write(
            path.clone(),
            &format!(
                "#!/bin/sh\n: > '{}'\ncat \"$1\" 2>/dev/null\n",
                mark.display()
            ),
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|error| panic!("{error}"));
        path.to_string_lossy().into_owned()
    }
}
