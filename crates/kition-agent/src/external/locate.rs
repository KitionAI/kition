//! Finds the agent programs the user installed. An app started from the
//! Finder does not inherit the user's shell PATH, so the search covers the
//! login shell's PATH and the folders package managers install into.
//! Programs are always started by absolute path, never through the shell,
//! so a shell alias (`alias claude='claude --dangerously-skip-permissions'`)
//! never changes how they run.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How long the login shell is waited for: it reads the person's settings, which may wait for something
/// that never comes.
const SHELL_PATIENCE: Duration = Duration::from_secs(10);

/// How long a shell that did not answer is not asked again.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// The most that is read of what it says.
const SHELL_WORDS: u64 = 1024 * 1024;

/// What the shell says around its PATH: the person's settings may say something of their own.
const BEFORE: &[u8] = b"<kition-path>";
const AFTER: &[u8] = b"</kition-path>";

/// The PATH a login shell said, which holds for the process, or when it did not say one.
struct LoginPath {
    said: Option<String>,
    missed: Option<Instant>,
}

impl LoginPath {
    /// The PATH, which `ask` asks the shell for while there is none; empty when it does not say one. A
    /// computer that was busy once is asked again at a later call, after [`ASK_AGAIN`].
    fn get(&mut self, now: impl Fn() -> Instant, ask: impl FnOnce() -> Option<String>) -> String {
        let waiting = |missed| now().duration_since(missed) < ASK_AGAIN;
        if self.said.is_none() && !self.missed.is_some_and(waiting) {
            self.said = ask();
            self.missed = self.said.is_none().then(&now);
        }
        self.said.clone().unwrap_or_default()
    }
}

/// The login shell's PATH; empty when the shell does not answer in time, and on Windows, which has none.
fn login_path() -> String {
    static PATH: Mutex<LoginPath> = Mutex::new(LoginPath {
        said: None,
        missed: None,
    });
    if cfg!(windows) {
        return String::new();
    }
    let mut path = PATH.lock().unwrap_or_else(PoisonError::into_inner);
    path.get(Instant::now, || {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        said(&mut login_shell(&shell), SHELL_PATIENCE)
    })
}

/// `shell` as a login shell that says its PATH.
fn login_shell(shell: &str) -> Command {
    asked(shell, &["-l"], "PATH")
}

/// `shell` started with `args` to say its variable `name`.
fn asked(shell: &str, args: &[&str], name: &str) -> Command {
    let mut ask = Command::new(shell);
    let say = format!("printf '<kition-path>%s</kition-path>' \"${name}\"");
    ask.args(args).args(["-c", &say]);
    ask
}

/// The shell a terminal of this person starts.
pub fn shell() -> String {
    let usual = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    };
    std::env::var("SHELL").unwrap_or_else(|_| usual.into())
}

/// The folder zsh, the program `shell`, reads the person's `.zshrc` from when it is not their home folder:
/// `ZDOTDIR`, which they set in a file that zsh alone reads. An error when it does not answer in time.
pub fn zsh_folder(shell: &str) -> io::Result<Option<PathBuf>> {
    let folder = said(&mut asked(shell, &[], "ZDOTDIR"), SHELL_PATIENCE)
        .ok_or_else(|| io::Error::other(format!("{shell} did not answer")))?;
    Ok(Some(PathBuf::from(folder)).filter(|folder| folder.is_absolute()))
}

/// What the program of `command` says between the two marks; `None` when that has not come within
/// `patience`, and the program is stopped. One that answered ends by itself, as a shell with settings for
/// its end does, and is stopped when it has not after `patience`; nobody waits for it.
fn said(command: &mut Command, patience: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let output = child.stdout.take()?;
    let (send, answer) = channel();
    thread::spawn(move || {
        let mut output = BufReader::new(output.take(SHELL_WORDS));
        let mut words = Vec::new();
        while matches!(output.read_until(b'>', &mut words), Ok(1..)) {
            if let Some(path) = between(&words) {
                let _ = send.send(path);
                let _ = io::copy(&mut output, &mut io::sink());
                return;
            }
        }
    });
    let answer = answer.recv_timeout(patience).ok();
    let left = answer.as_ref().map_or(Duration::ZERO, |_| patience);
    let deadline = Instant::now() + left;
    let mut end = move || {
        while Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    if answer.is_some() {
        thread::spawn(end);
    } else {
        end();
    }
    answer
}

/// What is between the two marks when `words` end with the second.
fn between(words: &[u8]) -> Option<String> {
    let words = words.strip_suffix(AFTER)?;
    let mark = words
        .windows(BEFORE.len())
        .rposition(|part| part == BEFORE)?;
    String::from_utf8(words[mark + BEFORE.len()..].to_vec()).ok()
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
    let dirs = search_dirs(home.as_deref(), &path, &login_path());
    find_in(dirs, &names(program))
}

/// The absolute path of what typing `program` in a terminal starts: only the folders of the PATH
/// count. A terminal's own settings may add others.
pub fn find_typed(program: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    let pathext = std::env::var("PATHEXT").unwrap_or_default();
    let names = typed_names(program, cfg!(windows), &pathext);
    find_in(typed_dirs(&login_path(), &path), &names)
}

/// The folders a terminal looks in: those of the login shell's PATH. Kition's own PATH says it only where no
/// login shell does, for Kition may have been started with folders that no other terminal has.
fn typed_dirs(login: &str, own: &str) -> Vec<PathBuf> {
    let path = if login.is_empty() { own } else { login };
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .collect()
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
        (true, false) => login,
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
    fn a_terminal_looks_in_its_own_folders_alone() {
        let absolute = |name: &str| std::env::temp_dir().join(name);
        let join = |dirs: &[PathBuf]| {
            let joined = std::env::join_paths(dirs).unwrap_or_else(|error| panic!("{error}"));
            joined.to_string_lossy().into_owned()
        };
        let login = [absolute("one"), PathBuf::from("relative"), absolute("two")];
        let own = [absolute("three")];
        let dirs = typed_dirs(&join(&login), &join(&own));
        assert_eq!(dirs, [absolute("one"), absolute("two")]);
        assert_eq!(typed_dirs("", &join(&own)), own);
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

    /// What `/bin/sh` says with `script`, when it is waited for `patience` milliseconds.
    #[cfg(unix)]
    fn sh(script: &str, patience: u64) -> Option<String> {
        said(
            Command::new("/bin/sh").args(["-c", script]),
            Duration::from_millis(patience),
        )
    }

    #[cfg(unix)]
    const ANSWER: &str = "printf '<kition-path>%s</kition-path>' /a:/b";

    /// A shell whose settings wait for something that never comes, or start a program that stays, keeps
    /// nobody waiting.
    #[cfg(unix)]
    #[test]
    fn a_login_shell_that_does_not_answer_is_not_waited_for() {
        let start = Instant::now();
        assert_eq!(sh(ANSWER, 60_000).as_deref(), Some("/a:/b"));
        assert_eq!(
            sh(&format!("sleep 60 & {ANSWER}; sleep 60"), 20_000).as_deref(),
            Some("/a:/b")
        );
        assert_eq!(sh("exec sleep 60", 200), None);
        // A part of an answer is none, and neither is nothing.
        assert_eq!(sh("printf '<kition-path>/a:/b'; exec sleep 60", 200), None);
        assert_eq!(sh("printf '<kition-path>/a:/b'", 60_000), None);
        assert_eq!(sh("printf '/a:/b</kition-path>'", 60_000), None);
        assert_eq!(sh("exit 3", 60_000), None);
        assert_eq!(sh("cat /dev/zero | tr '\\0' a", 60_000), None);
        assert!(start.elapsed() < Duration::from_secs(30));
    }

    /// The person's settings greet, print a zero byte, or say something when the shell ends.
    #[cfg(unix)]
    #[test]
    fn what_the_settings_of_a_shell_say_is_not_its_path() {
        for said in [
            format!("echo '<Welcome> back'; {ANSWER}; echo bye"),
            format!("printf '/x\\0/y\\0'; {ANSWER}; printf '\\0'; exit 3"),
            format!("printf '<kition-path>'; {ANSWER}"),
        ] {
            assert_eq!(sh(&said, 60_000).as_deref(), Some("/a:/b"), "{said}");
        }
    }

    /// A shell that answered is let do what the person has it do at its end.
    #[cfg(unix)]
    #[test]
    fn a_shell_that_answered_ends_by_itself() {
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let ended = folder.path().join("ended");
        let script = format!("{ANSWER}; sleep 3; echo > '{}'", ended.display());
        assert_eq!(sh(&script, 60_000).as_deref(), Some("/a:/b"));
        assert!(!ended.exists(), "it was waited for");
        let there = (0..300).any(|_| {
            thread::sleep(Duration::from_millis(100));
            ended.exists()
        });
        assert!(there);
    }

    /// A computer that was busy at the first question finds the person's programs later all the same.
    #[test]
    fn a_shell_that_did_not_answer_is_asked_again_a_minute_later() {
        let start = Instant::now();
        let mut path = LoginPath {
            said: None,
            missed: None,
        };
        let mut asked = 0;
        for (second, answer, found) in [
            (0, None, ""),
            (59, Some("/a"), ""),
            (60, None, ""),
            (119, Some("/a"), ""),
            (120, Some("/a"), "/a"),
            (500, Some("/b"), "/a"),
        ] {
            let now = || start + Duration::from_secs(second);
            let said = path.get(now, || {
                asked += 1;
                answer.map(str::to_owned)
            });
            assert_eq!(said, found, "{second}");
        }
        assert_eq!(asked, 3);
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
