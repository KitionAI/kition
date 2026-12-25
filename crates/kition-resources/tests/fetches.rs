// Copied from kition-sdk crates/kition-resources/tests/fetches.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! One file once, whoever asks: threads, programs, a failure and a reconnection, wrong bytes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use kition_resources::{Brought, Fetches, Folder, Install, Lock, LockedFile, Source, State, sha256_of};

const LIMIT: Duration = Duration::from_secs(20);

fn file(path: &str, bytes: &[u8], from: &str) -> LockedFile {
    LockedFile {
        path: path.into(),
        sha256: sha256_of(bytes),
        size: bytes.len() as u64,
        install: Install::Use,
        from: Some(from.into()),
        license: None,
        about: None,
    }
}

/// Two faces of one package and a file of another.
fn lock() -> Lock {
    let faces = "@kition/resource-fonts-test@1.0.0";
    let files = vec![
        file("fonts/a.ttf", b"face a", faces),
        file("fonts/b.ttf", b"face b", faces),
        file("luts/c.cube", b"table c", "@kition/resource-luts-test@1.0.0"),
    ];
    Lock { format: 1, files }
}

/// Writes "face a" for `a.ttf` and so on, slowly, and notes each download as a file in `log`.
#[derive(Clone, Default)]
struct Slow {
    log: PathBuf,
    offline: Arc<AtomicBool>,
    wrong: Arc<AtomicBool>,
}

impl Source for Slow {
    fn get(&self, from: &str, files: &[LockedFile], into: &Path, checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        std::fs::write(self.log.join(format!("{}-{call}", std::process::id())), from).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        if self.offline.load(Ordering::Relaxed) {
            return Err("cannot reach it".into());
        }
        for file in files {
            let (_, name) = file.path.rsplit_once('/').unwrap();
            let kind = if name.ends_with(".cube") { "table" } else { "face" };
            let text = if self.wrong.load(Ordering::Relaxed) { "tampered".into() } else { format!("{kind} {}", &name[..1]) };
            std::fs::write(into.join(&file.sha256), text).unwrap();
            assert_eq!(checked(file, &into.join(&file.sha256)), !self.wrong.load(Ordering::Relaxed));
        }
        Ok(())
    }
}

struct Machine {
    root: tempfile::TempDir,
    source: Slow,
}

impl Machine {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("log")).unwrap();
        let source = Slow { log: root.path().join("log"), ..Slow::default() };
        Self { root, source }
    }

    fn fetches(&self) -> Fetches {
        fetches(self.root.path(), self.source.clone())
    }

    fn downloads(&self) -> usize {
        std::fs::read_dir(self.root.path().join("log")).unwrap().count()
    }

    fn kept(&self) -> usize {
        Folder::new(self.root.path().join("resources")).files().len()
    }
}

fn fetches(root: &Path, source: Slow) -> Fetches {
    Fetches::new(Folder::new(root.join("resources")), root.join("tmp"), source)
}

#[test]
fn a_file_is_asked_for_at_once_and_comes_with_its_package() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    let (a, b) = (&lock.files[0], &lock.files[1]);
    assert_eq!(fetches.ask(&lock, a), State::Coming, "never waits");
    assert_eq!(fetches.wait(&lock, a, Duration::ZERO), State::Coming);
    assert_eq!(fetches.wait(&lock, a, LIMIT), State::Here);
    assert_eq!(fetches.ask(&lock, b), State::Here, "the other face came with it");
    assert_eq!(fetches.folder().read(a).as_deref(), Some(&b"face a"[..]));
    assert_eq!((machine.downloads(), machine.kept()), (1, 2), "and the other package was not touched");
}

#[test]
fn many_requests_are_one_download() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    std::thread::scope(|scope| {
        for at in 0..16 {
            let (fetches, lock) = (&fetches, &lock);
            scope.spawn(move || assert_eq!(fetches.wait(lock, &lock.files[at % 2], LIMIT), State::Here));
        }
    });
    assert_eq!((machine.downloads(), machine.kept()), (1, 2));
}

/// Not a test of its own: the other program of [`programs_share_a_download`].
#[test]
fn another_program() {
    let Some(root) = std::env::var_os("KITION_TEST_RESOURCES") else { return };
    let root = PathBuf::from(root);
    let fetches = fetches(&root, Slow { log: root.join("log"), ..Slow::default() });
    let lock = lock();
    assert_eq!(fetches.wait(&lock, &lock.files[0], LIMIT), State::Here);
}

#[test]
fn programs_share_a_download() {
    let machine = Machine::new();
    let program = || {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "another_program"]).env("KITION_TEST_RESOURCES", machine.root.path()).spawn().unwrap()
    };
    let programs: Vec<_> = (0..4).map(|_| program()).collect();
    for mut program in programs {
        assert!(program.wait().unwrap().success());
    }
    assert_eq!((machine.downloads(), machine.kept()), (1, 2));
}

#[test]
fn a_failure_is_for_now_only() {
    let machine = Machine::new();
    machine.source.offline.store(true, Ordering::Relaxed);
    let (fetches, lock) = (machine.fetches(), lock());
    let a = &lock.files[0];
    assert_eq!(fetches.wait(&lock, a, LIMIT), State::Unavailable("cannot reach it".into()));
    assert_eq!(fetches.ask(&lock, a), State::Unavailable("cannot reach it".into()), "not at once again");
    assert_eq!(machine.downloads(), 1);
    machine.source.offline.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(2100));
    assert_eq!(fetches.wait(&lock, a, LIMIT), State::Here, "reconnected");
}

#[test]
fn bytes_the_lock_does_not_name_are_never_kept() {
    let machine = Machine::new();
    machine.source.wrong.store(true, Ordering::Relaxed);
    let (fetches, lock) = (machine.fetches(), lock());
    let State::Unavailable(why) = fetches.wait(&lock, &lock.files[0], LIMIT) else { panic!("kept") };
    assert!(why.contains("fonts/a.ttf") && why.contains("refused"), "{why}");
    assert_eq!(machine.kept(), 0);
    // One changed on the disk later is not read either.
    let a = &lock.files[0];
    std::fs::create_dir_all(fetches.folder().path(a).parent().unwrap()).unwrap();
    std::fs::write(fetches.folder().path(a), b"face x").unwrap();
    assert_eq!(fetches.folder().read(a), None);
}

#[test]
fn a_disk_that_takes_nothing_is_said() {
    let machine = Machine::new();
    // A file where the folder should be.
    std::fs::write(machine.root.path().join("resources"), b"").unwrap();
    let (fetches, lock) = (machine.fetches(), lock());
    let State::Unavailable(why) = fetches.wait(&lock, &lock.files[0], LIMIT) else { panic!("kept") };
    assert!(why.contains("cannot write"), "{why}");
}

#[test]
fn a_file_that_only_comes_with_the_kit_is_not_looked_for() {
    let machine = Machine::new();
    let mut lock = lock();
    lock.files[0].from = None;
    assert!(matches!(machine.fetches().ask(&lock, &lock.files[0]), State::Unavailable(_)));
    assert_eq!(machine.downloads(), 0);
}

#[test]
fn what_a_program_was_installed_with_is_not_downloaded() {
    let machine = Machine::new();
    let lock = lock();
    let (a, b, c) = (&lock.files[0], &lock.files[1], &lock.files[2]);
    let installed = Folder::new(machine.root.path().join("installed"));
    for file in [a, c] {
        std::fs::create_dir_all(installed.path(file).parent().unwrap()).unwrap();
    }
    std::fs::write(installed.path(a), b"face a").unwrap();
    // One that was changed on the disk is not taken.
    std::fs::write(installed.path(c), b"table x").unwrap();
    let both = Brought { read: move |file: &LockedFile| std::fs::read(installed.path(file)).ok(), then: machine.source.clone() };
    let fetches = Fetches::new(Folder::new(machine.root.path().join("resources")), machine.root.path().join("tmp"), both);

    machine.source.offline.store(true, Ordering::Relaxed);
    assert!(matches!(fetches.wait(&lock, b, LIMIT), State::Unavailable(_)), "it was not installed, and there is no connection");
    machine.source.offline.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(2100));
    let from = machine.downloads();
    assert_eq!(fetches.wait(&lock, c, LIMIT), State::Here);
    assert_eq!(fetches.folder().read(c).as_deref(), Some(&b"table c"[..]));
    assert_eq!(machine.downloads(), from + 1, "the changed one was downloaded");

    let alone = Lock { format: 1, files: vec![a.clone()] };
    assert_eq!(fetches.wait(&alone, a, LIMIT), State::Here);
    assert_eq!(machine.downloads(), from + 1, "the installed one was not");
    // Cleaned, it comes back without a connection.
    machine.source.offline.store(true, Ordering::Relaxed);
    std::fs::remove_file(fetches.folder().path(a)).unwrap();
    assert_eq!(fetches.named(&alone, &a.name(), LIMIT), Ok(fetches.folder().path(a)));
    assert_eq!(fetches.named(&alone, &b.name(), LIMIT), Err(State::Unlisted));
}
