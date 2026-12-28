//! `kition` in the terminals of macOS and Linux: the lines in the person's settings file, and what the
//! shells themselves make of them.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kition_command::{InTerminal, PlaceError, Shell, Terminal};

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("{error}"))
}

/// A person whose name has what a shell would read as its own.
struct Person(tempfile::TempDir);

impl Person {
    fn new() -> Self {
        let folder = ok(tempfile::tempdir());
        ok(fs::create_dir_all(folder.path().join("Ana O'Neil $x")));
        Self(folder)
    }

    fn home(&self) -> PathBuf {
        self.0.path().join("Ana O'Neil $x")
    }

    fn terminal(&self, shell: Shell) -> Terminal {
        Terminal::new(self.home().join(".kition"), shell)
    }

    fn zsh(&self) -> Terminal {
        self.terminal(Shell::Zsh(self.home()))
    }

    /// Puts a `kition` in `folder`, which says its name.
    fn install(&self, folder: &Path, says: &str) {
        ok(fs::create_dir_all(folder));
        let program = folder.join("kition");
        ok(fs::write(&program, format!("#!/bin/sh\necho {says}\n")));
        ok(fs::set_permissions(
            &program,
            fs::Permissions::from_mode(0o755),
        ));
    }

    /// What typing `kition` says in a new terminal of `shell`; `None` when this computer has no such shell.
    fn types_kition(&self, shell: &str, args: &[&str], path: &str) -> Option<String> {
        let output = Command::new(shell)
            .args(args)
            .arg("kition; true")
            .env_clear()
            .env("HOME", self.home())
            .env("PATH", path)
            .env("TERM", "dumb")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        assert!(output.status.success(), "{output:?}");
        Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }
}

const SYSTEM: &str = "/usr/bin:/bin";

/// A shell, how a terminal starts it for one command, and what Kition takes it for.
type Tried = (&'static str, &'static [&'static str], fn(PathBuf) -> Shell);

#[test]
fn a_new_terminal_finds_kition_and_another_one_stays_first() {
    let shells: [Tried; 4] = [
        ("zsh", &["-i", "-c"], Shell::Zsh),
        ("bash", &["-i", "-c"], Shell::Bash),
        ("bash", &["-l", "-c"], Shell::Bash),
        ("fish", &["-c"], |person| {
            Shell::Fish(person.join(".config/fish"))
        }),
    ];
    let mut tried = Vec::new();
    for (name, args, shell) in shells {
        let person = Person::new();
        let terminal = person.terminal(shell(person.home()));
        person.install(&terminal.folder(), "desktop");
        let Some(before) = person.types_kition(name, args, SYSTEM) else {
            continue;
        };
        tried.push(name);
        assert_eq!(before, "", "{name}");
        assert_eq!(terminal.state(), InTerminal::Unasked, "{name}");
        ok(terminal.turn_on());
        ok(terminal.turn_on());
        assert_eq!(terminal.state(), InTerminal::On, "{name}");
        let typed = |path: &str| person.types_kition(name, args, path);
        assert_eq!(typed(SYSTEM).as_deref(), Some("desktop"), "{name} {args:?}");

        ok(terminal.turn_off());
        assert_eq!(terminal.state(), InTerminal::Off, "{name}");
        assert_eq!(typed(SYSTEM).as_deref(), Some(""), "{name}");
        let files = terminal.files();
        for file in &files {
            assert!(!file.exists(), "Kition made {} and left it", file.display());
        }

        // One the person installed comes first.
        let npm = person.0.path().join("npm");
        person.install(&npm, "npm");
        let theirs = match name {
            "fish" => format!("set -gx PATH {} $PATH\n", npm.display()),
            _ => format!("export PATH={}:\"$PATH\"\n", npm.display()),
        };
        for file in &files {
            ok(fs::create_dir_all(file.parent().unwrap_or(file)));
            ok(fs::write(file, &theirs));
        }
        ok(terminal.turn_on());
        assert_eq!(typed(SYSTEM).as_deref(), Some("npm"), "{name}");
    }
    assert!(tried.contains(&"bash"), "{tried:?}");
    #[cfg(target_os = "macos")]
    assert!(tried.contains(&"zsh"), "{tried:?}");
}

#[test]
fn the_settings_of_a_person_stay_as_they_are() {
    for text in [
        "",
        "alias a=b\n",
        "# no end of line",
        "\u{feff}x\r\n\r\n",
        "a\n\n\n",
    ] {
        let person = Person::new();
        let file = person.home().join(".zshrc");
        ok(fs::write(&file, text));
        ok(fs::set_permissions(
            &file,
            fs::Permissions::from_mode(0o600),
        ));
        let terminal = person.zsh();
        ok(terminal.turn_on());
        ok(terminal.turn_on());
        let on = ok(fs::read_to_string(&file));
        assert!(on.starts_with(text), "{on}");
        assert_eq!(on.matches("esac").count(), 1, "{on}");

        // What the person adds later stays, too.
        ok(fs::write(&file, format!("{on}export LATER=1\n")));
        ok(terminal.turn_off());
        let end = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let rest = ok(fs::read_to_string(&file));
        assert_eq!(rest, format!("{text}{end}export LATER=1\n"));
        assert_eq!(ok(fs::metadata(&file)).permissions().mode() & 0o777, 0o600);
        let names = ok(fs::read_dir(person.home())).count();
        assert_eq!(names, 2, "something was left beside the file");
    }
}

#[test]
fn an_empty_file_of_a_person_is_not_deleted() {
    let person = Person::new();
    let file = person.home().join(".zshrc");
    ok(fs::write(&file, ""));
    ok(person.zsh().turn_on());
    ok(person.zsh().turn_off());
    assert_eq!(ok(fs::read_to_string(&file)), "");
}

#[test]
fn a_file_that_is_kept_elsewhere_is_changed_there() {
    let person = Person::new();
    let (file, kept) = (
        person.home().join(".zshrc"),
        person.home().join("dotfiles/zshrc"),
    );
    ok(fs::create_dir_all(person.home().join("dotfiles")));
    ok(fs::write(&kept, "alias a=b\n"));
    ok(symlink("dotfiles/zshrc", &file));
    ok(person.zsh().turn_on());
    assert!(ok(fs::read_to_string(&kept)).contains("desktop/bin"));
    ok(person.zsh().turn_off());
    assert_eq!(ok(fs::read_to_string(&kept)), "alias a=b\n");
    assert!(ok(fs::symlink_metadata(&file)).file_type().is_symlink());
}

#[test]
fn a_file_that_cannot_be_changed_is_named_and_nothing_is_written() {
    // A link to nothing that is a file, and one that leads nowhere.
    for leads in ["/dev/null", "gone/zshrc"] {
        let person = Person::new();
        let file = person.home().join(".zshrc");
        ok(symlink(leads, &file));
        let terminal = person.zsh();
        let refused = terminal.turn_on();
        assert!(
            matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == file),
            "{refused:?}"
        );
        assert_ne!(terminal.state(), InTerminal::On);
        assert!(terminal.by_hand().contains("export PATH"));
        assert!(!person.home().join("gone").exists());
    }
}

#[test]
fn a_line_that_the_person_changed_is_theirs() {
    let person = Person::new();
    let file = person.home().join(".zshrc");
    let terminal = person.zsh();
    ok(terminal.turn_on());
    let changed = ok(fs::read_to_string(&file)).replace("export PATH=\"$PATH\":", "export PATH=");
    ok(fs::write(&file, &changed));
    assert_eq!(terminal.state(), InTerminal::Off);
    let refused = terminal.turn_off();
    assert_eq!(refused, Err(PlaceError::Edited { path: file.clone() }));
    assert_eq!(ok(fs::read_to_string(&file)), changed);
    // Once the person deleted them there is nothing to take away.
    ok(fs::write(&file, "alias a=b\n"));
    assert_eq!(terminal.turn_off(), Ok(()));
}

#[test]
fn bash_reads_the_profile_that_is_there() {
    let person = Person::new();
    let bash = person.terminal(Shell::Bash(person.home()));
    let files = |profile: &str| [".bashrc", profile].map(|name| person.home().join(name));
    // A new `.bash_profile` would hide a `.profile` that comes later.
    assert_eq!(bash.files(), files(".profile"));
    ok(fs::write(files(".bash_login")[1].as_path(), "export A=1\n"));
    assert_eq!(bash.files(), files(".bash_login"));
    ok(bash.turn_on());
    assert!(!person.home().join(".profile").exists());
    assert!(!person.home().join(".bash_profile").exists());
    ok(bash.turn_off());
    let login = ok(fs::read_to_string(&files(".bash_login")[1]));
    assert_eq!(login, "export A=1\n");
}

#[test]
fn the_first_answer_of_two_windows_stays() {
    let person = Person::new();
    ok(person.zsh().answer_once(false));
    ok(person.zsh().answer_once(true));
    assert_eq!(person.zsh().state(), InTerminal::Off);
    ok(person.zsh().turn_on());
    ok(person.zsh().answer_once(false));
    assert_eq!(person.zsh().state(), InTerminal::On);
}

#[test]
fn what_was_added_for_another_shell_goes_as_well() {
    let person = Person::new();
    ok(person.zsh().turn_on());
    let fish = person.terminal(Shell::Fish(person.home().join(".config/fish")));
    assert_eq!(fish.state(), InTerminal::Off);
    ok(fish.turn_on());
    ok(fish.turn_off());
    assert!(!person.home().join(".zshrc").exists());
    assert!(!person.home().join(".config/fish/config.fish").exists());
}

#[test]
fn a_person_who_says_no_is_not_asked_again_until_kition_is_installed_anew() {
    let person = Person::new();
    let terminal = person.zsh();
    ok(terminal.turn_off());
    assert_eq!(terminal.state(), InTerminal::Off);
    assert!(!person.home().join(".zshrc").exists());
    ok(terminal.turn_on());
    ok(terminal.forget());
    assert_eq!(terminal.state(), InTerminal::Unasked);
    assert!(!person.home().join(".zshrc").exists());
    ok(terminal.forget());
}
