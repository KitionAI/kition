//! The command in a Kition home, with a stand-in for the `kition` program
//! (`examples/stand_in_kition.rs`), on macOS, Linux and Windows.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use kition_command::{Brought, DesktopCommand, PlaceError, Placed, line};

const ENTRY: &str = env!("CARGO_BIN_EXE_kition-entry");

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("{error}"))
}

fn named(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn stand_in() -> PathBuf {
    let built = Path::new(ENTRY).parent().unwrap_or(Path::new("."));
    built.join("examples").join(named("stand_in_kition"))
}

/// A Kition home whose path has a space, and the folders of installed Kitions beside it.
struct Computer {
    folder: tempfile::TempDir,
    command: DesktopCommand,
}

impl Computer {
    fn new() -> Self {
        let folder = ok(tempfile::tempdir());
        let command = DesktopCommand::in_home(folder.path().join("Ana Li").join(".kition"));
        Self { folder, command }
    }

    fn brought(&self, version: &str) -> Brought {
        brought_in(&self.folder.path().join("installed").join(version), version)
    }

    fn bin(&self) -> PathBuf {
        self.home().join("desktop").join("bin")
    }

    fn home(&self) -> PathBuf {
        self.folder.path().join("Ana Li").join(".kition")
    }

    /// What the command is told of the kits.
    fn told(&self) -> Option<String> {
        fs::read_to_string(self.home().join("kits").join("host.json")).ok()
    }

    /// The names in `desktop/bin`, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = ok(fs::read_dir(self.bin()))
            .map(|entry| ok(entry).file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

/// An installed Kition's `bin` folder.
fn brought_in(folder: &Path, version: &str) -> Brought {
    ok(fs::create_dir_all(folder));
    ok(fs::copy(stand_in(), folder.join(named("kition"))));
    ok(fs::copy(ENTRY, folder.join(named("kition-entry"))));
    Brought {
        program: folder.join(named("kition")),
        version: version.to_owned(),
        kits: format!("the kits of {version}"),
    }
}

/// Runs a program to its end. A copy just written may still be open in a program another test is
/// starting at this moment (Linux: "text file busy").
fn run(program: &Path, words: &[&str], input: &str) -> Output {
    let mut child = start(program, words);
    let mut stdin = child.stdin.take().unwrap_or_else(|| panic!("no input"));
    ok(stdin.write_all(input.as_bytes()));
    drop(stdin);
    ok(child.wait_with_output())
}

fn start(program: &Path, words: &[&str]) -> Child {
    loop {
        let started = Command::new(program)
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match started {
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => {
                thread::sleep(Duration::from_millis(20));
            }
            started => return ok(started),
        }
    }
}

/// The version the program at `path` states.
fn version_of(path: &Path) -> String {
    let output = run(path, &["--version"], "");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.split_whitespace().nth(1).unwrap_or(&said).to_owned()
}

/// A running command of `version`: it has said that it holds its version.
fn hold(program: &Path) -> Child {
    let mut child = start(program, &["hold"]);
    let output = child.stdout.take().unwrap_or_else(|| panic!("no output"));
    let mut line = String::new();
    ok(BufReader::new(output).read_line(&mut line));
    assert_eq!(line.trim(), "held");
    child
}

/// Ends its input, which ends a held command.
fn let_go(mut child: Child) {
    drop(child.stdin.take());
    assert!(ok(child.wait()).success());
}

fn modified(path: &Path) -> std::time::SystemTime {
    ok(ok(fs::symlink_metadata(path)).modified())
}

#[test]
fn the_path_that_stays_starts_the_version_kition_brings() {
    let computer = Computer::new();
    let entry = computer.bin().join(named("kition"));
    let first = computer.brought("1.0.0");
    assert_eq!(computer.command.current(), None);
    assert_eq!(
        ok(computer.command.place(&first)),
        Placed {
            entry: entry.clone(),
            version: "1.0.0".into()
        }
    );
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(computer.command.current().as_deref(), Some("1.0.0"));

    // Placed again: nothing is written.
    let files = [
        entry.clone(),
        computer.bin().join("current"),
        computer.command.program("1.0.0"),
    ];
    let before = files.each_ref().map(|path| modified(path));
    thread::sleep(Duration::from_millis(30));
    ok(computer.command.place(&first));
    assert_eq!(files.each_ref().map(|path| modified(path)), before);

    // An update: the same path starts the new version, and the old one is gone. The file it was held by
    // stays, as it always does.
    ok(computer.command.place(&computer.brought("1.1.0")));
    assert_eq!(version_of(&entry), "1.1.0");
    assert_eq!(
        computer.names(),
        ["1.0.0.use", "1.1.0", "current", &named("kition")].map(String::from)
    );
    if cfg!(windows) {
        assert_eq!(modified(&entry), before[0], "the entry is never replaced");
    }

    // Another installed Kition, older: the one started last provides the command.
    ok(computer.command.place(&first));
    assert_eq!(version_of(&entry), "1.0.0");
}

#[test]
fn a_copy_that_fails_leaves_the_command_as_it_was() {
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    // The new version's folder cannot be made.
    ok(fs::write(computer.bin().join("2.0.0"), "a file"));
    let refused = computer.command.place(&computer.brought("2.0.0"));
    let Err(PlaceError::NotWritten { path, why }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(path, computer.command.program("2.0.0"));
    assert!(!why.is_empty());
    assert_eq!(version_of(&entry), "1.0.0");

    // The installed Kition has no command in it.
    let nothing = computer.folder.path().join("nothing");
    let missing = Brought {
        program: nothing.join(named("kition")),
        version: "3.0.0".into(),
        kits: String::new(),
    };
    assert!(matches!(
        computer.command.place(&missing),
        Err(PlaceError::NotWritten { path, .. }) if path.starts_with(&nothing)
    ));
    assert_eq!(version_of(&entry), "1.0.0");
}

#[cfg(unix)]
#[test]
fn a_folder_that_takes_no_files_leaves_the_command_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    let mode = |mode| {
        ok(fs::set_permissions(
            computer.bin(),
            fs::Permissions::from_mode(mode),
        ))
    };
    mode(0o555);
    let refused = computer.command.place(&computer.brought("2.0.0"));
    mode(0o755);
    assert!(
        matches!(&refused, Err(PlaceError::NotWritten { why, .. }) if why.contains("ermission")),
        "{refused:?}"
    );
    assert_eq!(version_of(&entry), "1.0.0");
}

#[test]
fn a_program_the_system_refuses_is_not_switched_to() {
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    let refused = computer.command.place(&computer.brought("2.0.0-refused"));
    let Err(PlaceError::NotRun { program, why }) = refused else {
        panic!("{refused:?}");
    };
    // It is there for the person to allow.
    assert_eq!(program, computer.command.program("2.0.0-refused"));
    assert!(program.is_file());
    assert!(
        why.contains('3') && why.contains("this system does not allow it"),
        "{why}"
    );
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(computer.command.current().as_deref(), Some("1.0.0"));

    // The first command of a computer, refused: nothing is said to be in place.
    let computer = Computer::new();
    assert!(
        computer
            .command
            .place(&computer.brought("2.0.0-refused"))
            .is_err()
    );
    assert_eq!(computer.command.current(), None);
    assert!(!computer.command.entry().exists());
}

#[test]
fn a_damaged_program_is_put_right() {
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    ok(fs::write(
        computer.command.program("1.0.0"),
        "half a program",
    ));
    ok(computer.command.place(&brought));
    assert_eq!(version_of(&entry), "1.0.0");
}

/// The command and what it is told of the kits change together or not at all.
#[test]
fn the_command_keeps_the_kits_of_the_kition_it_came_with() {
    let computer = Computer::new();
    let mut first = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&first)).entry;
    assert_eq!(computer.told().as_deref(), Some("the kits of 1.0.0"));

    // The same command, other kits.
    let before = modified(&computer.command.program("1.0.0"));
    first.kits = "other kits".into();
    ok(computer.command.place(&first));
    assert_eq!(computer.told().as_deref(), Some("other kits"));
    let kits = ok(fs::read_dir(computer.home().join("kits"))).count();
    assert_eq!(kits, 1, "no half-written file stays");
    assert_eq!(modified(&computer.command.program("1.0.0")), before);

    // The new command does not run.
    let refused = computer.command.place(&computer.brought("2.0.0-refused"));
    assert!(matches!(refused, Err(PlaceError::NotRun { .. })));
    assert_eq!(computer.told().as_deref(), Some("other kits"));

    // The kits cannot be told.
    let told = computer.home().join("kits").join("host.json");
    ok(fs::remove_file(&told));
    ok(fs::create_dir_all(told.join("a folder")));
    let refused = computer.command.place(&computer.brought("2.0.0"));
    assert!(
        matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == told),
        "{refused:?}"
    );
    assert_eq!(version_of(&entry), "1.0.0");
    ok(fs::remove_dir_all(&told));
    ok(computer.command.place(&first));

    // The command cannot be switched to.
    let marker = computer.bin().join("current");
    ok(fs::remove_file(&marker));
    ok(fs::create_dir_all(marker.join("a folder")));
    assert!(computer.command.place(&computer.brought("2.0.0")).is_err());
    assert_eq!(computer.told().as_deref(), Some("other kits"));
    if cfg!(unix) {
        assert_eq!(computer.command.current().as_deref(), Some("1.0.0"));
        assert_eq!(version_of(&entry), "1.0.0");
    }

    // The next start puts it right.
    ok(fs::remove_dir_all(&marker));
    ok(computer.command.place(&computer.brought("2.0.0")));
    assert_eq!(version_of(&entry), "2.0.0");
    assert_eq!(computer.told().as_deref(), Some("the kits of 2.0.0"));
}

/// macOS and Linux: Kition was stopped, or refused, between `current` and the link.
#[cfg(unix)]
#[test]
fn the_link_says_what_runs() {
    let computer = Computer::new();
    let first = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&first)).entry;
    let marker = computer.bin().join("current");
    ok(fs::write(&marker, "2.0.0\n"));
    assert_eq!(computer.command.current().as_deref(), Some("1.0.0"));
    assert_eq!(computer.command.in_place().as_deref(), Some("1.0.0"));
    ok(computer.command.place(&first));
    assert_eq!(ok(fs::read_to_string(&marker)), "1.0.0\n");

    ok(fs::remove_file(&entry));
    ok(fs::create_dir_all(entry.join("a folder")));
    let refused = computer.command.place(&computer.brought("2.0.0"));
    assert!(
        matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == entry),
        "{refused:?}"
    );
    assert_eq!(ok(fs::read_to_string(&marker)), "1.0.0\n");
    assert_eq!(computer.told().as_deref(), Some("the kits of 1.0.0"));
    assert_eq!(computer.command.current(), None);
}

/// Bytes of the same length, and another build that calls itself the same version.
#[test]
fn the_version_in_use_is_replaced_only_by_one_that_runs() {
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    let program = computer.command.program("1.0.0");
    let good = ok(fs::read(&program));
    ok(fs::write(&program, vec![0; good.len()]));
    ok(computer.command.place(&brought));
    assert_eq!(version_of(&entry), "1.0.0");

    let shipped = brought.program.clone();
    ok(fs::write(&shipped, vec![0; good.len()]));
    for _ in 0..2 {
        let refused = computer.command.place(&brought);
        assert!(
            matches!(refused, Err(PlaceError::NotRun { .. })),
            "{refused:?}"
        );
        assert_eq!(version_of(&entry), "1.0.0");
    }

    // An app runs it: it stays, for it works.
    let running = hold(&program);
    ok(computer.command.place(&brought));
    assert_eq!(version_of(&entry), "1.0.0");
    let_go(running);

    // A build that runs takes the place. (macOS wants a changed program signed again.)
    if !cfg!(target_os = "macos") {
        let rebuilt = [good.as_slice(), b"built again"].concat();
        ok(fs::write(&shipped, &rebuilt));
        ok(computer.command.place(&brought));
        assert_eq!(ok(fs::read(&program)), rebuilt);
        assert_eq!(version_of(&entry), "1.0.0");
        let left: Vec<_> = ok(fs::read_dir(program.parent().unwrap_or(&program))).collect();
        assert_eq!(left.len(), 1, "{left:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_program_that_lost_its_permission_to_run_gets_it_back() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    ok(fs::set_permissions(
        computer.command.program("1.0.0"),
        fs::Permissions::from_mode(0o644),
    ));
    assert_eq!(computer.command.in_place(), None);
    ok(computer.command.place(&brought));
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(computer.command.in_place().as_deref(), Some("1.0.0"));
}

/// Windows: the program at the path that stays is damaged, or another Kition's.
#[cfg(windows)]
#[test]
fn the_entry_is_renewed_when_no_app_runs_it() {
    let computer = Computer::new();
    let first = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&first)).entry;
    let shipped = ok(fs::read(&entry));
    ok(fs::write(&entry, vec![0; shipped.len()]));
    ok(computer.command.place(&first));
    assert_eq!(version_of(&entry), "1.0.0");

    // The next Kition's entry is another one, and an app keeps this one running.
    let running = hold(&entry);
    let newer = computer.brought("2.0.0");
    let changed = [shipped.as_slice(), b"changed"].concat();
    ok(fs::write(
        newer.program.with_file_name("kition-entry.exe"),
        &changed,
    ));
    ok(computer.command.place(&newer));
    assert_eq!(version_of(&entry), "2.0.0");
    assert_eq!(ok(fs::read(&entry)), shipped);
    let_go(running);
    ok(computer.command.place(&newer));
    assert_eq!(version_of(&entry), "2.0.0");
    assert_eq!(ok(fs::read(&entry)), changed);

    // One that does not run takes nobody's place.
    ok(fs::write(
        newer.program.with_file_name("kition-entry.exe"),
        "damaged",
    ));
    ok(computer.command.place(&newer));
    assert_eq!(version_of(&entry), "2.0.0");
}

/// An app keeps the command running while Kition is updated.
#[test]
fn an_update_leaves_the_command_an_app_runs() {
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    let running = hold(&entry);
    let newer = computer.brought("2.0.0");
    ok(computer.command.place(&newer));
    assert_eq!(version_of(&entry), "2.0.0");
    assert!(computer.command.program("1.0.0").is_file());
    let_go(running);
    ok(computer.command.place(&newer));
    assert!(!computer.command.program("1.0.0").exists());
}

#[test]
fn a_program_that_says_much_or_nothing_is_not_waited_for_without_end() {
    let computer = Computer::new();
    let noisy = ok(computer.command.place(&computer.brought("1.0.0-noisy")));
    assert_eq!(version_of(&noisy.entry), "1.0.0-noisy");

    let start = std::time::Instant::now();
    let silent = computer
        .command
        .place_within(Duration::from_secs(2), &computer.brought("2.0.0-slow"));
    assert!(
        matches!(&silent, Err(PlaceError::Silent { .. })),
        "{silent:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_eq!(version_of(&noisy.entry), "1.0.0-noisy");

    // The installed Kition has another version of the command than it says.
    let wrong = computer.command.place(&computer.brought("3.0.0-other"));
    assert!(
        matches!(&wrong, Err(PlaceError::Wrong { why, .. }) if why.contains("3.0.0-other")),
        "{wrong:?}"
    );
    assert_eq!(version_of(&noisy.entry), "1.0.0-noisy");
}

/// The line of an app is pasted into a terminal: each of this system starts the command with the
/// words it names, whatever characters the person's folder has.
#[test]
fn the_line_starts_the_command_in_the_terminals_of_this_system() {
    let names: &[&str] = if cfg!(windows) {
        &[
            "ana",
            "Ana Li",
            "O'Neil",
            "O\u{2019}Brien \u{2018}x",
            "$HOME $x `n",
            "%TEMP% 100%",
            "\u{201c}q\u{201d} \u{201e}z",
            "\u{738b}\u{82b3}",
            "a & b ^ (c) {0}",
        ]
    } else {
        &[
            "ana",
            "Ana Li",
            "O'Neil",
            "$HOME `x` %y% \\ \"z\"",
            "\u{738b}\u{82b3}",
        ]
    };
    for name in names {
        let folder = ok(tempfile::tempdir());
        let bin = folder.path().join(name);
        ok(fs::create_dir(&bin));
        let entry = bin.join(named("kition"));
        ok(fs::copy(stand_in(), &entry));
        let line = line(&entry, "cursor", cfg!(windows));
        for (terminal, mut paste) in terminals(folder.path(), &line) {
            let output = loop {
                match paste.output() {
                    Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => {}
                    output => break ok(output),
                }
            };
            let said = fs::read_to_string(bin.join("said")).unwrap_or_default();
            assert_eq!(
                said, "agent|add|cursor|--scope|user|--app|cursor",
                "{terminal}: {line}\n{output:?}"
            );
            ok(fs::remove_file(bin.join("said")));
        }
    }
}

/// The terminals of this system, each about to read `line`.
#[cfg(unix)]
fn terminals(_folder: &Path, line: &str) -> Vec<(&'static str, Command)> {
    ["/bin/sh", "/bin/bash", "/bin/zsh"]
        .into_iter()
        .filter(|shell| Path::new(shell).exists())
        .map(|shell| {
            let mut paste = Command::new(shell);
            paste.args(["-c", line]);
            (shell, paste)
        })
        .collect()
}

#[cfg(windows)]
fn terminals(folder: &Path, line: &str) -> Vec<(&'static str, Command)> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/D /S /C \"{line}\""));
    // PowerShell reads a file with this mark as it reads what is typed, in every language.
    let script = folder.join("line.ps1");
    ok(fs::write(&script, format!("\u{feff}{line}\r\n")));
    let mut powershell = Command::new("powershell");
    powershell
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script);
    vec![("cmd", cmd), ("PowerShell", powershell)]
}

#[test]
fn two_at_once_end_in_the_state_of_one_of_them() {
    let computer = Computer::new();
    let start = Arc::new(Barrier::new(2));
    let placing = ["1.0.0", "2.0.0"].map(|version| {
        let (command, brought) = (computer.command.clone(), computer.brought(version));
        let start = start.clone();
        thread::spawn(move || {
            start.wait();
            command.place(&brought)
        })
    });
    for placed in placing {
        ok(placed.join().unwrap_or_else(|_| panic!("a thread failed")));
    }
    let current = computer.command.current().unwrap_or_default();
    assert_eq!(version_of(&computer.command.entry()), current);
    let versions = if current == "1.0.0" {
        ["1.0.0", "2.0.0.use"]
    } else {
        ["1.0.0.use", "2.0.0"]
    };
    assert_eq!(
        computer.names(),
        [versions[0], versions[1], "current", &named("kition")].map(String::from)
    );
}

#[test]
fn a_version_in_use_stays_until_it_is_let_go() {
    let computer = Computer::new();
    ok(computer.command.place(&computer.brought("1.0.0")));
    let running = hold(&computer.command.program("1.0.0"));
    let newer = computer.brought("2.0.0");
    let entry = ok(computer.command.place(&newer)).entry;
    assert_eq!(version_of(&entry), "2.0.0");
    assert!(computer.command.program("1.0.0").is_file());

    let_go(running);
    ok(computer.command.place(&newer));
    assert_eq!(
        computer.names(),
        ["1.0.0.use", "2.0.0", "current", &named("kition")].map(String::from)
    );
}

#[test]
fn the_command_is_taken_away_but_for_what_is_in_use() {
    let computer = Computer::new();
    // Where nothing was put, nothing is made.
    ok(computer.command.remove());
    assert!(!computer.home().exists());

    ok(computer.command.place(&computer.brought("1.0.0")));
    let running = hold(&computer.command.program("1.0.0"));
    ok(computer.command.place(&computer.brought("2.0.0")));
    let pins = computer.home().join("kits").join("host.json");
    ok(fs::create_dir_all(
        computer.home().join("kits").join("sheet"),
    ));
    ok(fs::write(&pins, "{}"));
    // A file a stopped Kition left.
    ok(fs::write(computer.bin().join(".kition-current"), "half"));

    ok(computer.command.turn_off());
    assert_eq!(
        computer.names(),
        ["1.0.0", "1.0.0.use", "2.0.0.use"].map(String::from)
    );
    assert_eq!(computer.command.current(), None);
    assert!(!pins.exists());
    assert!(computer.home().join("kits").join("sheet").is_dir());

    let_go(running);
    ok(computer.command.remove());
    assert_eq!(
        computer.names(),
        ["1.0.0.use", "2.0.0.use"].map(String::from)
    );
}

/// Another Kition was about to put its command there when the person turned it off.
#[test]
fn a_command_that_is_turned_off_is_not_put_back() {
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    ok(computer.command.place(&brought));
    ok(computer.command.turn_off());
    assert_eq!(computer.command.place(&brought), Err(PlaceError::TurnedOff));
    assert_eq!(computer.names(), ["1.0.0.use"].map(String::from));
    assert_eq!(computer.told(), None);
    ok(computer.command.turn_on());
    let entry = ok(computer.command.place(&brought)).entry;
    assert_eq!(version_of(&entry), "1.0.0");
}

/// What cannot be taken away stays turned on, so that the switch says what is there.
#[cfg(unix)]
#[test]
fn a_command_that_cannot_be_taken_away_stays() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    let mode = |mode| {
        ok(fs::set_permissions(
            computer.bin(),
            fs::Permissions::from_mode(mode),
        ))
    };
    mode(0o555);
    let refused = computer.command.turn_off();
    mode(0o755);
    assert!(refused.is_err());
    assert!(!computer.home().join("desktop").join("off").exists());
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(computer.told().as_deref(), Some("the kits of 1.0.0"));
}

/// The command and what any `kition` is told of the kits go together or stay together, and what stays
/// is an error.
#[test]
fn a_command_whose_kits_cannot_be_taken_away_stays() {
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    // A folder with something in it is no file to delete.
    let told = computer.home().join("kits").join("host.json");
    ok(fs::remove_file(&told));
    ok(fs::create_dir_all(told.join("a folder")));
    for refused in [computer.command.turn_off(), computer.command.remove()] {
        assert!(
            matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == told),
            "{refused:?}"
        );
        assert!(computer.command.is_left());
        assert_eq!(computer.command.in_place().as_deref(), Some("1.0.0"));
        assert_eq!(version_of(&entry), "1.0.0");
        assert!(!computer.home().join("desktop").join("off").exists());
    }
    ok(fs::remove_dir_all(&told));
    ok(computer.command.turn_off());
    assert!(!computer.command.is_left());
    assert_eq!(computer.names(), ["1.0.0.use"].map(String::from));
}

/// The rest of a command that is off: it is said, and goes when it can.
#[test]
fn what_cannot_be_deleted_of_a_command_that_is_off_is_said() {
    let computer = Computer::new();
    ok(computer.command.place(&computer.brought("1.0.0")));
    let stuck = computer.command.program("0.9.0");
    ok(fs::create_dir_all(stuck.join("a folder")));
    for refused in [computer.command.turn_off(), computer.command.remove()] {
        assert!(
            matches!(&refused, Err(PlaceError::NotWritten { path, .. }) if *path == stuck),
            "{refused:?}"
        );
        assert!(!computer.command.is_left());
        assert_eq!(computer.told(), None);
        assert!(computer.home().join("desktop").join("off").exists());
        assert_eq!(
            computer.names(),
            ["0.9.0", "0.9.0.use", "1.0.0.use"].map(String::from)
        );
    }
    ok(fs::remove_dir_all(&stuck));
    ok(computer.command.remove());
    assert_eq!(
        computer.names(),
        ["0.9.0.use", "1.0.0.use"].map(String::from)
    );
}

/// Only the program Kition put there goes with a version, and what a stopped Kition left.
#[test]
fn a_file_of_the_person_in_an_old_version_stays() {
    let computer = Computer::new();
    ok(computer.command.place(&computer.brought("1.0.0")));
    let note = computer.bin().join("1.0.0").join("a note.txt");
    ok(fs::write(&note, "mine"));
    ok(fs::write(computer.bin().join("0.9.0.use"), ""));
    ok(computer.command.place(&computer.brought("2.0.0")));
    assert!(!computer.command.program("1.0.0").exists());
    assert_eq!(ok(fs::read_to_string(&note)), "mine");
    assert_eq!(
        computer.names(),
        [
            "0.9.0.use",
            "1.0.0",
            "1.0.0.use",
            "2.0.0",
            "current",
            &named("kition")
        ]
        .map(String::from)
    );
    ok(computer.command.remove());
    assert_eq!(
        computer.names(),
        ["0.9.0.use", "1.0.0", "1.0.0.use", "2.0.0.use"].map(String::from)
    );
}

/// Everything a place needs, in the way already: a person's own file with Kition's name.
#[test]
fn what_kition_did_not_put_there_is_named_and_stays() {
    let mine = "a person's own";
    let list = "desktop/placed.json";
    for file in [
        format!("desktop/bin/1.0.0/{}", named("kition")),
        format!("desktop/bin/{}", named("kition")),
        "desktop/bin/current".into(),
        "desktop/bin/.kition-current".into(),
        "kits/host.json".into(),
        list.into(),
    ] {
        let computer = Computer::new();
        let path = file
            .split('/')
            .fold(computer.home(), |path, part| path.join(part));
        ok(fs::create_dir_all(path.parent().unwrap_or(&path)));
        ok(fs::write(&path, mine));
        for _ in 0..2 {
            assert_eq!(
                computer.command.place(&computer.brought("1.0.0")),
                Err(PlaceError::NotOurs { path: path.clone() }),
            );
        }
        assert_eq!(ok(fs::read_to_string(&path)), mine);
        assert_eq!(
            computer.command.program("1.0.0").exists(),
            path == computer.command.program("1.0.0"),
            "{file}: nothing was begun"
        );
        // Neither is it taken away with a command that is turned off.
        let refused = computer.command.turn_off();
        assert_eq!(refused.is_ok(), file != list && !file.contains("1.0.0"));
        assert_eq!(ok(fs::read_to_string(&path)), mine, "{file}");
    }

    // Beside a command that is there: files Kition would have made under these names.
    let computer = Computer::new();
    ok(computer.command.place(&computer.brought("1.0.0")));
    let older = computer.command.program("0.9.0");
    let half = computer.home().join("kits").join(".kition-notes");
    for path in [&older, &half] {
        ok(fs::create_dir_all(path.parent().unwrap_or(path)));
        ok(fs::write(path, mine));
    }
    ok(computer.command.place(&computer.brought("2.0.0")));
    assert_eq!(
        computer.command.turn_off(),
        Err(PlaceError::NotOurs {
            path: older.clone()
        })
    );
    assert!(!computer.command.is_left(), "the command is off");
    for path in [&older, &half] {
        assert_eq!(ok(fs::read_to_string(path)), mine);
    }
}

/// A link in the place of Kition's own folder: nothing is done where it leads.
#[cfg(unix)]
#[test]
fn a_link_to_another_folder_is_not_followed() {
    use std::os::unix::fs::symlink;
    let computer = Computer::new();
    let elsewhere = computer.folder.path().join("elsewhere");
    ok(fs::create_dir_all(&elsewhere));
    for folder in ["desktop", "desktop/bin", "desktop/bin/1.0.0"] {
        let link = computer.home().join(folder);
        ok(fs::create_dir_all(link.parent().unwrap_or(&link)));
        ok(symlink(&elsewhere, &link));
        assert_eq!(
            computer.command.place(&computer.brought("1.0.0")),
            Err(PlaceError::NotOurs { path: link.clone() })
        );
        assert_eq!(ok(fs::read_dir(&elsewhere)).count(), 0, "{folder}");
        ok(fs::remove_file(&link));
    }
    ok(computer.command.place(&computer.brought("1.0.0")));

    // The kits may be on another disk.
    let kits = computer.home().join("kits");
    ok(fs::remove_dir_all(&kits));
    ok(symlink(&elsewhere, &kits));
    ok(computer.command.place(&computer.brought("2.0.0")));
    assert_eq!(computer.told().as_deref(), Some("the kits of 2.0.0"));
}

/// The program of a version is a script here, so that a test can say what it does.
#[cfg(unix)]
fn script(brought: &Brought, commands: &str) {
    let version = &brought.version;
    let script = format!("#!/bin/sh\n{commands}\necho kition {version}\n");
    ok(fs::write(&brought.program, script));
}

/// Bytes that Kition does not ship and that never ran for it are not started, also when they are in the
/// program's place and an app has them running, and get no permission to run.
#[cfg(unix)]
#[test]
fn a_program_that_is_not_the_one_kition_ships_is_not_started() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    let program = computer.command.program("1.0.0");
    let ran = computer.folder.path().join("ran");
    let other = format!("#!/bin/sh\ntouch '{}'\necho kition 1.0.0\n", ran.display());
    ok(fs::write(&program, &other));
    ok(fs::set_permissions(
        &program,
        fs::Permissions::from_mode(0o644),
    ));
    let used = ok(fs::File::create(computer.bin().join("1.0.0.use")));
    ok(used.lock_shared());
    ok(computer.command.place(&brought));
    assert!(!ran.exists());
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(ok(fs::read(&program)), ok(fs::read(&brought.program)));

    // Kition ships nothing that runs: what is there stays as it is.
    ok(fs::write(&program, &other));
    ok(fs::set_permissions(
        &program,
        fs::Permissions::from_mode(0o644),
    ));
    script(&brought, "exit 3");
    assert!(computer.command.place(&brought).is_err());
    assert_eq!(
        ok(fs::metadata(&program)).permissions().mode() & 0o777,
        0o644
    );
    assert!(!ran.exists());
}

/// The system refused the program, and it is there all the same: it is asked again, not taken for good.
#[cfg(unix)]
#[test]
fn a_program_that_was_refused_is_asked_again() {
    let computer = Computer::new();
    let blocked = computer.folder.path().join("blocked");
    let brought = computer.brought("1.0.0");
    script(
        &brought,
        &format!("[ ! -e '{}' ] || exit 3", blocked.display()),
    );
    let entry = ok(computer.command.place(&brought)).entry;
    // A virus scanner takes the program away, and does not let the next one run.
    ok(fs::remove_file(computer.command.program("1.0.0")));
    ok(fs::write(&blocked, ""));
    for _ in 0..3 {
        let refused = computer.command.place(&brought);
        assert!(
            matches!(refused, Err(PlaceError::NotRun { .. })),
            "{refused:?}"
        );
    }
    ok(fs::remove_file(&blocked));
    ok(computer.command.place(&brought));
    assert_eq!(version_of(&entry), "1.0.0");
}

/// A pipe has nobody at its other end: reading it would keep Kition, and every other, waiting.
#[cfg(unix)]
#[test]
fn a_pipe_in_the_place_of_a_file_is_not_waited_for() {
    let computer = Computer::new();
    let brought = computer.brought("1.0.0");
    let entry = ok(computer.command.place(&brought)).entry;
    let files = [
        computer.bin().join("current"),
        computer.home().join("kits").join("host.json"),
        computer.command.program("1.0.0"),
        computer.bin().join("1.0.0.use"),
    ];
    for file in &files {
        let _ = fs::remove_file(file);
        assert!(ok(Command::new("mkfifo").arg(file).status()).success());
    }
    let (send, placed) = std::sync::mpsc::channel();
    let command = computer.command.clone();
    thread::spawn(move || {
        let state = (command.in_place(), command.is_left());
        let _ = send.send((state, command.place(&brought)));
    });
    let (state, placed) = ok(placed.recv_timeout(Duration::from_secs(60)));
    assert_eq!(state, (None, true));
    ok(placed);
    assert_eq!(version_of(&entry), "1.0.0");
    assert_eq!(computer.told().as_deref(), Some("the kits of 1.0.0"));
}

#[test]
fn the_entry_passes_words_input_output_and_code_through() {
    let folder = ok(tempfile::tempdir());
    let entry = folder.path().join(named("kition"));
    ok(fs::copy(ENTRY, &entry));
    for version in ["1.0.0", "2.0.0"] {
        ok(fs::create_dir(folder.path().join(version)));
        let program = folder.path().join(version).join(named("kition"));
        ok(fs::copy(stand_in(), &program));
        assert_eq!(version_of(&program), version);
    }
    ok(fs::write(folder.path().join("current"), "1.0.0\n"));
    let output = run(
        &entry,
        &["echo", "two words", "\"quoted\"", ""],
        "line one\r\nline two\n",
    );
    assert_eq!(output.stdout, b"line one\r\nline two\n");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "two words|\"quoted\"|"
    );
    assert_eq!(output.status.code(), Some(7));

    assert_eq!(version_of(&entry), "1.0.0");
    ok(fs::write(folder.path().join("current"), "2.0.0\n"));
    assert_eq!(version_of(&entry), "2.0.0");

    ok(fs::remove_file(folder.path().join("current")));
    let output = run(&entry, &["--version"], "");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Open Kition"));

    // What is no version starts nothing: not itself again and again, and nothing elsewhere.
    for damaged in ["", "\n", ".", "..", "1.0.0/../2.0.0"] {
        ok(fs::write(folder.path().join("current"), damaged));
        let output = run(&entry, &["--version"], "");
        assert_eq!(output.status.code(), Some(1), "{damaged:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Open Kition"),
            "{damaged:?}"
        );
    }
}

/// An app that stops the command it was given stops the program that does the work.
#[cfg(windows)]
#[test]
fn the_program_ends_with_the_entry() {
    let computer = Computer::new();
    let entry = ok(computer.command.place(&computer.brought("1.0.0"))).entry;
    let mut running = hold(&entry);
    let used = ok(fs::File::open(computer.bin().join("1.0.0.use")));
    assert!(used.try_lock().is_err());
    // Its input stays open: only the entry's end can end the program.
    let input = running.stdin.take();
    ok(running.kill());
    ok(running.wait());
    let ended = (0..200).any(|_| {
        thread::sleep(Duration::from_millis(50));
        used.try_lock().is_ok()
    });
    assert!(ended);
    drop(input);
}

/// Kition on one drive and the Kition home on another (KitionAI/kition#110).
#[cfg(windows)]
#[test]
fn kition_on_another_drive_brings_its_command() {
    let computer = Computer::new();
    let version = "1.0.0";
    let installed = computer.brought(version).program;
    let subst = |words: &[&str]| ok(Command::new("subst").args(words).status()).success();
    let folder = installed.parent().unwrap_or(&installed);
    let folder = folder.to_string_lossy().into_owned();
    let drive = ["X:", "W:", "V:", "U:", "T:"]
        .into_iter()
        .find(|drive| !Path::new(&format!("{drive}\\")).exists() && subst(&[*drive, &folder]))
        .unwrap_or_else(|| panic!("no drive letter could be given to {folder}"));
    let placed = computer.command.place(&Brought {
        program: PathBuf::from(format!("{drive}\\kition.exe")),
        version: version.into(),
        kits: String::new(),
    });
    subst(&[drive, "/D"]);
    assert_eq!(version_of(&ok(placed).entry), version);
}
