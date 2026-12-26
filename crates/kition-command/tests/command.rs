//! The command in a Kition home, with a stand-in for the `kition` program
//! (`examples/stand_in_kition.rs`), on macOS, Linux and Windows.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use kition_command::{Brought, DesktopCommand, PlaceError, Placed};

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
        folder: folder.to_path_buf(),
        version: version.to_owned(),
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

    // An update: the same path starts the new version, and the old one is gone.
    ok(computer.command.place(&computer.brought("1.1.0")));
    assert_eq!(version_of(&entry), "1.1.0");
    assert_eq!(
        computer.names(),
        ["1.1.0", "current", &named("kition")].map(String::from)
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
    let missing = Brought {
        folder: computer.folder.path().join("nothing"),
        version: "3.0.0".into(),
    };
    assert!(matches!(
        computer.command.place(&missing),
        Err(PlaceError::NotWritten { path, .. }) if path.starts_with(&missing.folder)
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
    assert_eq!(
        computer.names(),
        [current.as_str(), "current", &named("kition")].map(String::from)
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
        ["2.0.0", "current", &named("kition")].map(String::from)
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
    ok(fs::write(computer.bin().join(".kition-half"), "half"));

    ok(computer.command.turn_off());
    assert_eq!(computer.names(), ["1.0.0", "1.0.0.use"].map(String::from));
    assert_eq!(computer.command.current(), None);
    assert!(!pins.exists());
    assert!(computer.home().join("kits").join("sheet").is_dir());

    let_go(running);
    ok(computer.command.remove());
    assert!(!computer.bin().exists());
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
    let installed = computer.brought(version).folder;
    let subst = |words: &[&str]| ok(Command::new("subst").args(words).status()).success();
    let folder = installed.to_string_lossy().into_owned();
    let drive = ["X:", "W:", "V:", "U:", "T:"]
        .into_iter()
        .find(|drive| !Path::new(&format!("{drive}\\")).exists() && subst(&[*drive, &folder]))
        .unwrap_or_else(|| panic!("no drive letter could be given to {folder}"));
    let placed = computer.command.place(&Brought {
        folder: PathBuf::from(format!("{drive}\\")),
        version: version.into(),
    });
    subst(&[drive, "/D"]);
    assert_eq!(version_of(&ok(placed).entry), version);
}
