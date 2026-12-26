//! Finds the agent programs the user installed. An app started from the
//! Finder does not inherit the user's shell PATH, so the search covers the
//! login shell's PATH and the folders package managers install into.
//! Programs are always started by absolute path, never through the shell,
//! so a shell alias (`alias claude='claude --dangerously-skip-permissions'`)
//! never changes how they run.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::channel;
use std::time::Duration;

/// How long the login shell is waited for: it reads the person's settings, which may wait for something
/// that never comes.
const SHELL_PATIENCE: Duration = Duration::from_secs(10);

/// The most that is read of what it says.
const SHELL_WORDS: u64 = 1024 * 1024;

/// The login shell's PATH, read once per process; none when the shell does not answer in time.
fn login_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        if cfg!(windows) {
            return String::new();
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        said(&mut login_shell(&shell), SHELL_PATIENCE).unwrap_or_default()
    })
}

/// `shell` as a login shell that says its PATH.
fn login_shell(shell: &str) -> Command {
    let mut ask = Command::new(shell);
    ask.args(["-l", "-c", "printf '%s\\0' \"$PATH\""]);
    ask
}

/// What the program of `command` says up to the zero byte its answer ends with; `None` when that has not come
/// within `patience`. The program is stopped then: its answer is all that is wanted of it, and neither it
/// nor one it started is waited for.
fn said(command: &mut Command, patience: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let output = child.stdout.take()?;
    let (send, answer) = channel();
    std::thread::spawn(move || {
        let mut words = Vec::new();
        let read = BufReader::new(output.take(SHELL_WORDS)).read_until(0, &mut words);
        let _ = send.send(read.map(|_| words));
    });
    let answer = answer.recv_timeout(patience);
    let _ = child.kill();
    let _ = child.wait();
    let mut words = answer.ok()?.ok()?;
    if words.pop() != Some(0) {
        return None;
    }
    String::from_utf8(words).ok()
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

/// The file names that typing `program` in a terminal starts, in the order it looks for them: Windows
/// has it in `PATHEXT`, and starts nothing without such an end.
fn typed_names(program: &str, windows: bool, pathext: &str) -> Vec<String> {
    if !windows {
        return vec![program.to_owned()];
    }
    let pathext = if pathext.trim().is_empty() {
        ".com;.exe;.bat;.cmd"
    } else {
        pathext
    };
    pathext
        .split(';')
        .map(str::trim)
        .filter(|end| end.starts_with('.'))
        .map(|end| format!("{program}{}", end.to_ascii_lowercase()))
        .collect()
}

/// The absolute path of `program`, if it is installed.
pub fn find(program: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let path = std::env::var("PATH").unwrap_or_default();
    let dirs = search_dirs(home.as_deref(), &path, login_path());
    find_in(dirs, &names(program))
}

/// The absolute path of what typing `program` in a terminal starts: only the folders of the PATH
/// count. A terminal's own settings may add others.
pub fn find_typed(program: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(login_path())
        .chain(std::env::split_paths(&path))
        .filter(|dir| dir.is_absolute())
        .collect();
    let pathext = std::env::var("PATHEXT").unwrap_or_default();
    find_in(dirs, &typed_names(program, cfg!(windows), &pathext))
}

fn find_in(dirs: Vec<PathBuf>, names: &[String]) -> Option<PathBuf> {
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

    /// A terminal starts the end that `PATHEXT` has first, within one folder.
    #[test]
    fn a_terminal_finds_the_end_its_system_puts_first() {
        let names = |pathext| typed_names("kition", true, pathext);
        assert_eq!(
            names(""),
            ["kition.com", "kition.exe", "kition.bat", "kition.cmd"]
        );
        assert_eq!(
            typed_names("kition", false, ".EXE"),
            ["kition"],
            "not on Windows"
        );
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let dirs = ["one", "two"].map(|name| folder.path().join(name));
        for file in ["one/kition.cmd", "two/kition.exe", "two/kition.cmd"] {
            let file = folder.path().join(file);
            let made = std::fs::create_dir_all(file.parent().unwrap_or(&file))
                .and_then(|()| std::fs::write(&file, ""));
            made.unwrap_or_else(|error| panic!("{error}"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let run = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(&file, run).unwrap_or_else(|error| panic!("{error}"));
            }
        }
        let [one, two] = &dirs;
        for (dirs, pathext, found) in [
            (
                vec![two.clone()],
                ".COM;.EXE;.BAT;.CMD",
                two.join("kition.exe"),
            ),
            (vec![two.clone()], ".CMD;.EXE", two.join("kition.cmd")),
            (dirs.to_vec(), ".EXE;.CMD", one.join("kition.cmd")),
        ] {
            assert_eq!(find_in(dirs, &names(pathext)), Some(found), "{pathext}");
        }
    }

    /// A shell whose settings wait for something that never comes, or start a program that stays, keeps
    /// nobody waiting.
    #[cfg(unix)]
    #[test]
    fn a_login_shell_that_does_not_answer_is_not_waited_for() {
        let start = std::time::Instant::now();
        let sh = |script: &str, patience: u64| {
            let mut command = Command::new("/bin/sh");
            said(
                command.args(["-c", script]),
                Duration::from_millis(patience),
            )
        };
        let answer = "printf '%s\\0' /a:/b";
        assert_eq!(sh(answer, 60_000).as_deref(), Some("/a:/b"));
        assert_eq!(
            sh(&format!("sleep 60 & {answer}; sleep 60"), 60_000).as_deref(),
            Some("/a:/b")
        );
        assert_eq!(sh("exec sleep 60", 200), None);
        // A part of an answer is none, and neither is nothing.
        assert_eq!(sh("printf %s /a:/b; exec sleep 60", 200), None);
        assert_eq!(sh("printf %s /a:/b", 60_000), None);
        assert_eq!(sh("exit 3", 60_000), None);
        assert_eq!(sh("cat /dev/zero | tr '\\0' a", 60_000), None);
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    /// Asked as the person's own shell is.
    #[cfg(unix)]
    #[test]
    fn the_login_shell_says_its_path() {
        let mut ask = login_shell("/bin/sh");
        ask.env("PATH", "/usr/bin:/bin").env("HOME", "/nonexistent");
        let path = said(&mut ask, Duration::from_secs(60)).unwrap_or_default();
        assert!(path.split(':').any(|folder| folder == "/bin"), "{path}");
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
