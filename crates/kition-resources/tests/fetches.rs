// Copied from kition-sdk crates/kition-resources/tests/fetches.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! One file once, whoever asks: threads, programs, a failure and a reconnection, wrong bytes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use kition_resources::{Brought, Fetches, Folder, Given, Install, Lock, LockedFile, Source, State, sha256_of};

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

/// The folder for what is not whole yet is the host's own: nothing is written in one that a link leads to.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link_in_the_place_of_the_temporary_folder() {
    let machine = Machine::new();
    let (shared, tmp) = (machine.root.path().join("shared"), machine.root.path().join("tmp"));
    std::fs::create_dir(&shared).unwrap();
    std::os::unix::fs::symlink(&shared, &tmp).unwrap();
    let (fetches, lock) = (machine.fetches(), lock());
    let State::Unavailable(why) = fetches.wait(&lock, &lock.files[0], LIMIT) else { panic!("it was got by way of the link") };
    assert!(why.contains("is a link"), "{why}");
    assert_eq!((machine.downloads(), machine.kept(), std::fs::read_dir(&shared).unwrap().count()), (0, 0, 0));

    // Nor when its path is written as that of what is in it, which the system reads as the folder behind the link.
    for written in ["tmp/", "tmp/.", "tmp//./"] {
        let fetches = Fetches::new(Folder::new(machine.root.path().join("resources")), machine.root.path().join(written), machine.source.clone());
        let State::Unavailable(why) = fetches.wait(&lock, &lock.files[0], LIMIT) else { panic!("{written}: it was got by way of the link") };
        assert!(why.contains("is a link"), "{written}: {why}");
        assert_eq!((machine.downloads(), machine.kept(), std::fs::read_dir(&shared).unwrap().count()), (0, 0, 0), "{written}");
    }

    // Another attempt once the link is gone, as after any failure.
    std::fs::remove_file(&tmp).unwrap();
    std::thread::sleep(Duration::from_millis(2100));
    assert_eq!(fetches.wait(&lock, &lock.files[0], LIMIT), State::Here);
}

/// A name proves nothing: only a folder with the mark of a download's work in it is a dead program's, which the
/// next download of the package takes away. Any other is somebody's, as is a file that has the lock's name.
#[test]
fn what_is_in_the_place_of_a_downloads_work_is_kept_without_the_mark_of_one() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    let tmp = machine.root.path().join("tmp");
    let place = |file: &LockedFile| format!("resource-{}", &sha256_of(file.from.as_deref().unwrap().as_bytes())[..16]);
    let (mine, dead) = (place(&lock.files[0]), place(&lock.files[2]));
    std::fs::create_dir_all(tmp.join(&mine)).unwrap();
    std::fs::write(tmp.join(&mine).join("notes.txt"), "mine").unwrap();
    std::fs::write(tmp.join(format!("{mine}.lock")), "mine").unwrap();
    // Of a program that died: one beside what is somebody's, and one in its usual place.
    for work in [format!("{mine}-2"), dead.clone()] {
        std::fs::create_dir(tmp.join(&work)).unwrap();
        std::fs::write(tmp.join(&work).join(".kition-work"), "").unwrap();
        std::fs::write(tmp.join(&work).join("package.tgz"), "half").unwrap();
    }
    for file in &lock.files {
        assert_eq!(fetches.wait(&lock, file, LIMIT), State::Here, "{}", file.path);
    }
    let mut left: Vec<_> = std::fs::read_dir(&tmp).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    let mut kept = [mine.clone(), format!("{mine}.lock"), format!("{dead}.lock")];
    kept.sort();
    assert_eq!(left, kept, "the work is taken away, and nothing else");
    assert_eq!(std::fs::read_to_string(tmp.join(&mine).join("notes.txt")).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(tmp.join(format!("{mine}.lock"))).unwrap(), "mine");
}

/// Every folder a download works in has the mark from the start, by which `kition` takes away what is a day old.
#[test]
fn a_download_marks_the_folder_it_works_in() {
    struct Looks;
    impl Source for Looks {
        fn get(&self, _: &str, _: &[LockedFile], into: &Path, _: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
            let there: Vec<_> = std::fs::read_dir(into).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            Err(there.join(", "))
        }
    }
    let machine = Machine::new();
    let lock = lock();
    let fetches = Fetches::new(Folder::new(machine.root.path().join("resources")), machine.root.path().join("tmp"), Looks);
    assert_eq!(fetches.wait(&lock, &lock.files[0], LIMIT), State::Unavailable(".kition-work".into()));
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

/// A copy that was damaged on the disk keeps its name and its length: it was given out as it was, and a
/// page that refused its bytes got the same ones again. Each start reads a file before it gives it.
#[test]
fn a_file_damaged_on_the_disk_is_got_again_after_a_start() {
    let machine = Machine::new();
    let lock = lock();
    let (a, b) = (&lock.files[0], &lock.files[1]);
    assert_eq!(machine.fetches().wait(&lock, a, LIMIT), State::Here);
    let kept = machine.fetches().folder().path(a);
    std::fs::write(&kept, b"face x").unwrap();

    machine.source.offline.store(true, Ordering::Relaxed);
    let started = machine.fetches();
    assert_eq!(started.here(&a.name()), None, "its bytes are not the ones its name says");
    assert_eq!(started.here(&b.name()), Some(started.folder().path(b)));
    assert_eq!(started.wait(&lock, a, LIMIT), State::Unavailable("cannot reach it".into()), "never the damaged one");
    assert_eq!(started.ask(&lock, b), State::Here, "the other face is as it was");

    machine.source.offline.store(false, Ordering::Relaxed);
    let started = machine.fetches();
    assert_eq!(started.named(&lock, &a.name(), LIMIT), Ok(kept));
    assert_eq!(started.folder().read(a).as_deref(), Some(&b"face a"[..]), "replaced");
    assert_eq!((started.here(&a.name()).is_some(), machine.downloads(), machine.kept()), (true, 3, 2));
}

/// Whoever asks for a file by its name gets one of the folder and reads no other: not one beside the
/// folder that has a right name and right bytes, by whichever path.
#[test]
fn only_a_files_own_name_is_looked_for_and_only_in_the_folder() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    let a = &lock.files[0];
    assert_eq!(fetches.wait(&lock, a, LIMIT), State::Here);
    let beside = Folder::new(machine.root.path().join("beside"));
    std::fs::create_dir_all(beside.path(a).parent().unwrap()).unwrap();
    std::fs::write(beside.path(a), b"face a").unwrap();
    let bare = format!("{}.ttf", a.sha256);
    std::fs::write(fetches.folder().root().join(&bare), b"face a").unwrap();
    for name in [
        format!("../beside/{}", a.name()),
        format!("fonts/../../beside/{}", a.name()),
        beside.path(a).display().to_string(),
        fetches.folder().path(a).display().to_string(),
        format!("./{}", a.name()),
        bare,
        format!("fonts/{}", a.sha256),
        String::new(),
    ] {
        assert_eq!(fetches.here(&name), None, "{name}");
    }
    assert_eq!(fetches.here(&a.name()), Some(fetches.folder().path(a)));
    #[cfg(unix)]
    {
        let linked = &lock.files[2];
        std::fs::create_dir_all(beside.path(linked).parent().unwrap()).unwrap();
        std::fs::write(beside.path(linked), b"table c").unwrap();
        std::fs::create_dir_all(fetches.folder().path(linked).parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(beside.path(linked), fetches.folder().path(linked)).unwrap();
        assert_eq!(fetches.here(&linked.name()), None, "a link leads out of the folder");
        // Nor by the ways that get one: the link is as a file that is not there, and gives way to it.
        assert!(!fetches.folder().has(linked) && fetches.folder().read(linked).is_none());
        machine.source.offline.store(true, Ordering::Relaxed);
        assert_eq!(fetches.give(&lock, &linked.name(), LIMIT), Err(State::Unavailable("cannot reach it".into())));
        machine.source.offline.store(false, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(2100));
        assert_eq!(fetches.give(&lock, &linked.name(), LIMIT), Ok(Given::File(fetches.folder().path(linked))));
        assert!(std::fs::symlink_metadata(fetches.folder().path(linked)).unwrap().is_file(), "the file itself");
    }
}

/// The folder of a kind that is a link to another place: nothing there is read, and nothing is put there.
#[cfg(unix)]
#[test]
fn a_kinds_folder_that_is_a_link_is_not_followed() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    let (a, b) = (&lock.files[0], &lock.files[1]);
    let beside = Folder::new(machine.root.path().join("beside"));
    std::fs::create_dir_all(beside.path(a).parent().unwrap()).unwrap();
    std::fs::write(beside.path(a), b"face a").unwrap();
    std::fs::create_dir_all(fetches.folder().root()).unwrap();
    std::os::unix::fs::symlink(beside.root().join("fonts"), fetches.folder().root().join("fonts")).unwrap();
    assert_eq!(fetches.here(&a.name()), None);
    for file in [a, b] {
        let Err(State::Unavailable(why)) = fetches.give(&lock, &file.name(), LIMIT) else { panic!("{} was given", file.path) };
        assert!(why.contains("a link to another folder"), "{why}");
    }
    assert_eq!(beside.files().len(), 1, "nothing was put there");
}

/// A file is looked through again once it is another: one written over, or put in its place, while the
/// program runs.
#[test]
fn a_file_that_changed_since_it_was_given_is_looked_through_again() {
    let machine = Machine::new();
    let (fetches, lock) = (machine.fetches(), lock());
    let (a, b) = (&lock.files[0], &lock.files[1]);
    assert_eq!(fetches.wait(&lock, a, LIMIT), State::Here);
    machine.source.offline.store(true, Ordering::Relaxed);
    let at = |file: &LockedFile| fetches.folder().path(file);
    let later = |path: &Path| {
        let written = std::fs::File::options().write(true).open(path).unwrap();
        written.set_modified(std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
    };
    std::fs::write(at(a), b"face x").unwrap();
    later(&at(a));
    let other = machine.root.path().join("other");
    std::fs::write(&other, b"face y").unwrap();
    later(&other);
    std::fs::rename(&other, at(b)).unwrap();
    for file in [a, b] {
        assert_eq!(fetches.here(&file.name()), None, "{}", file.path);
        assert_eq!(fetches.give(&lock, &file.name(), LIMIT), Err(State::Unavailable("cannot reach it".into())), "{}", file.path);
    }
}

/// What a kit brought is read when it is a file as long as its lock says: a pipe under its name holds up
/// nobody.
#[test]
fn only_a_file_as_long_as_the_lock_says_is_read() {
    let machine = Machine::new();
    let lock = lock();
    let (a, b) = (&lock.files[0], &lock.files[1]);
    let brought = Folder::new(machine.root.path().join("brought"));
    std::fs::create_dir_all(brought.path(a).parent().unwrap()).unwrap();
    std::fs::write(brought.path(a), b"face a and more").unwrap();
    assert_eq!(brought.read(a), None);
    std::fs::write(brought.path(a), b"face a").unwrap();
    assert_eq!(brought.read(a).as_deref(), Some(&b"face a"[..]));
    #[cfg(unix)]
    {
        assert!(Command::new("mkfifo").arg(brought.path(b)).status().unwrap().success());
        let (ended, waits) = std::sync::mpsc::channel();
        let (brought, b) = (brought.clone(), b.clone());
        std::thread::spawn(move || ended.send(brought.read(&b)));
        assert_eq!(waits.recv_timeout(LIMIT), Ok(None), "it waits for whoever writes to the pipe");
    }
    #[cfg(not(unix))]
    let _ = b;
}

/// A home nobody may write, or a full disk: what the program was installed with is given from there.
#[test]
fn what_the_folder_does_not_take_is_given_from_the_installation() {
    let lock = lock();
    let (a, b, c) = (&lock.files[0], &lock.files[1], &lock.files[2]);
    // A file where the folder should be, for what is whole and for what is not yet.
    for blocked in ["resources", "tmp"] {
        let machine = Machine::new();
        std::fs::write(machine.root.path().join(blocked), b"").unwrap();
        let installed = |file: &LockedFile| match file.path.as_str() {
            "fonts/a.ttf" => Some(b"face a".to_vec()),
            // Damaged there too.
            "luts/c.cube" => Some(b"table x".to_vec()),
            _ => None,
        };
        let both = Brought { read: installed, then: machine.source.clone() };
        let fetches = Fetches::new(Folder::new(machine.root.path().join("resources")), machine.root.path().join("tmp"), both);
        for _ in 0..2 {
            assert_eq!(fetches.give(&lock, &a.name(), LIMIT), Ok(Given::Bytes(b"face a".to_vec())), "{blocked}");
        }
        for file in [b, c] {
            let Err(State::Unavailable(why)) = fetches.give(&lock, &file.name(), LIMIT) else { panic!("{blocked}: {}", file.path) };
            assert!(why.contains("cannot write"), "{blocked}: {why}");
        }
    }
    let machine = Machine::new();
    let fetches = machine.fetches();
    assert_eq!(fetches.give(&lock, &b.name(), LIMIT), Ok(Given::File(fetches.folder().path(b))), "from the folder when it can be kept");
    assert_eq!(fetches.give(&lock, "fonts/none.ttf", LIMIT), Err(State::Unlisted));
}
