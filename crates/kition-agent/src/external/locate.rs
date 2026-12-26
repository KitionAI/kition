//! Finds the agent programs the user installed. An app started from the
//! Finder does not inherit the user's shell PATH, so the search covers the
//! login shell's PATH and the folders package managers install into.
//! Programs are always started by absolute path, never through the shell,
//! so a shell alias (`alias claude='claude --dangerously-skip-permissions'`)
//! never changes how they run.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The login shell's PATH, read once per process.
fn login_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        if cfg!(windows) {
            return String::new();
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        std::process::Command::new(shell)
            .args(["-l", "-c", "printf %s \"$PATH\""])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .unwrap_or_default()
    })
}

/// The folders searched, in order: the process PATH, the login shell's
/// PATH, then the usual install folders.
pub fn search_dirs(home: Option<&Path>, path: &str, login: &str) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path)
        .chain(std::env::split_paths(login))
        .collect();
    if let Some(home) = home {
        for relative in [
            ".local/bin",
            ".bun/bin",
            ".volta/bin",
            ".cargo/bin",
            ".npm-global/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
        ] {
            dirs.push(home.join(relative));
        }
        // nvm: the newest installed Node first.
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            let mut versions: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            versions.sort();
            dirs.extend(
                versions
                    .into_iter()
                    .rev()
                    .map(|version| version.join("bin")),
            );
        }
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| !dir.as_os_str().is_empty() && seen.insert(dir.clone()));
    dirs
}

/// The file names `program` may have: on Windows with `.exe`, or `.cmd`
/// for an npm shim.
fn names(program: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![
            format!("{program}.exe"),
            format!("{program}.cmd"),
            program.to_owned(),
        ]
    } else {
        vec![program.to_owned()]
    }
}

/// The absolute path of `program`, if it is installed.
pub fn find(program: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let path = std::env::var("PATH").unwrap_or_default();
    find_in(search_dirs(home.as_deref(), &path, login_path()), program)
}

/// The absolute path of what typing `program` in a terminal starts: only the folders of the PATH
/// count. A terminal's own settings may add others.
pub fn find_typed(program: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(login_path())
        .chain(std::env::split_paths(&path))
        .filter(|dir| dir.is_absolute())
        .collect();
    find_in(dirs, program)
}

fn find_in(dirs: Vec<PathBuf>, program: &str) -> Option<PathBuf> {
    let names = names(program);
    dirs.into_iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| is_executable(candidate))
}

/// The environment an agent runs with: the process's, with the login
/// shell's PATH so the agent finds its own tools (node, git).
pub fn agent_env() -> Vec<(String, String)> {
    let path = std::env::var("PATH").unwrap_or_default();
    let login = login_path();
    let joined = match (path.is_empty(), login.is_empty()) {
        (_, true) => path,
        (true, false) => login.to_owned(),
        (false, false) => format!("{login}:{path}"),
    };
    vec![("PATH".into(), joined)]
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_path_then_login_then_install_folders_once_each() {
        let home = Path::new("/home/u");
        // The platform's separator: `:` on Unix, `;` on Windows.
        let join = |dirs: &[&str]| {
            std::env::join_paths(dirs)
                .map(|joined| joined.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let dirs = search_dirs(
            Some(home),
            &join(&["/usr/bin", "/home/u/.local/bin"]),
            &join(&["/opt/homebrew/bin", "/x"]),
        );
        assert_eq!(dirs[0], PathBuf::from("/usr/bin"));
        assert_eq!(dirs[1], PathBuf::from("/home/u/.local/bin"));
        assert_eq!(dirs[2], PathBuf::from("/opt/homebrew/bin"));
        assert_eq!(dirs[3], PathBuf::from("/x"));
        let local = dirs
            .iter()
            .filter(|dir| *dir == &PathBuf::from("/home/u/.local/bin"))
            .count();
        assert_eq!(local, 1);
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
    }

    #[test]
    fn windows_programs_are_found_by_their_exe_or_npm_shim() {
        let names = names("codex");
        if cfg!(windows) {
            assert_eq!(names, vec!["codex.exe", "codex.cmd", "codex"]);
        } else {
            assert_eq!(names, vec!["codex"]);
        }
    }
}
