//! The install-level usage state (`kition.desktop.state.v1.json` in the app
//! data folder): how long and how much Kition has been used on this computer,
//! and what the proactive surfaces have shown. Plain JSON, local only; the
//! renderer owns its fields and this file only keeps one JSON object.
//!
//! Every workspace window is its own process, and all of them share this
//! file. A change is therefore a compare-and-swap: the object holds its
//! `revision`, and [`update`] stores the renderer's next state only while the
//! stored revision is still the one the renderer changed. Under an in-process
//! mutex and an exclusive lock on `kition.desktop.state.v1.lock` (the
//! operating system's file lock, which it releases when the holder dies), it
//! reads the file again, compares and writes atomically (a temporary file,
//! then a rename). A renderer that loses gets the stored state back, applies
//! its change to it and tries again.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::workspace::safety::write_atomically;

const STATE_FILE: &str = "kition.desktop.state.v1.json";
const LOCK_FILE: &str = "kition.desktop.state.v1.lock";
/// The stored object's member that holds its revision. The renderer neither
/// reads nor writes it: it gets the revision beside the state.
const REVISION: &str = "revision";
/// The largest revision: JavaScript's largest safe integer (2^53 - 1), so the
/// renderer compares every revision exactly. A stored revision above it is
/// revision 0, as a missing one is, and the revision after it is 1.
const MAX_REVISION: u64 = (1 << 53) - 1;
/// How long a change waits for another process's change to end.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// One change at a time in this process; the file lock orders the processes.
static CHANGES: Mutex<()> = Mutex::new(());

fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join(STATE_FILE)
}

/// The stored state without its revision (`Null` when there is no file or it
/// does not hold a JSON object, invalid UTF-8 included), and the revision (0
/// when it has none or one above [`MAX_REVISION`]).
fn load(data_dir: &Path) -> io::Result<(Value, u64)> {
    let raw = match fs::read(state_file(data_dir)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Value::Null, 0)),
        Err(error) => return Err(error),
    };
    let Ok(Value::Object(mut state)) = serde_json::from_slice::<Value>(&raw) else {
        return Ok((Value::Null, 0));
    };
    let revision = state
        .remove(REVISION)
        .and_then(|revision| revision.as_u64())
        .filter(|revision| *revision <= MAX_REVISION)
        .unwrap_or(0);
    Ok((Value::Object(state), revision))
}

/// The revision a stored change gets: one more, and 1 after [`MAX_REVISION`].
fn next_revision(revision: u64) -> u64 {
    if revision >= MAX_REVISION {
        1
    } else {
        revision + 1
    }
}

/// `{ state, revision }`: the stored object, or `null` when there is no file
/// yet or it does not hold a JSON object (the renderer then starts from a
/// fresh state), and the revision an [`update`] must name.
pub fn read(data_dir: &Path) -> io::Result<Value> {
    let (state, revision) = load(data_dir)?;
    Ok(json!({ "state": state, "revision": revision }))
}

/// Takes the exclusive lock on the lock file, waiting up to `wait` for the
/// process that holds it. The lock ends when the file is closed.
fn lock(data_dir: &Path, wait: Duration) -> io::Result<File> {
    fs::create_dir_all(data_dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data_dir.join(LOCK_FILE))?;
    let deadline = Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "the desktop state stays locked by another Kition window",
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// The compare-and-swap under the file lock only (the in-process mutex is
/// [`update`]'s).
fn swap(data_dir: &Path, expected_revision: u64, next: &Map<String, Value>) -> io::Result<Value> {
    let _lock = lock(data_dir, LOCK_WAIT)?;
    let (current, revision) = load(data_dir)?;
    if revision != expected_revision {
        return Ok(json!({ "written": false, "state": current, "revision": revision }));
    }
    let revision = next_revision(revision);
    let mut stored = next.clone();
    stored.remove(REVISION);
    let state = Value::Object(stored.clone());
    stored.insert(REVISION.to_owned(), json!(revision));
    let payload = serde_json::to_string_pretty(&stored).map_err(io::Error::other)?;
    write_atomically(&state_file(data_dir), format!("{payload}\n").as_bytes())?;
    Ok(json!({ "written": true, "state": state, "revision": revision }))
}

/// Stores `next` (which must be an object) when the stored revision is still
/// `expected_revision`: `{ written: true, state, revision }` with the new
/// revision. Otherwise nothing is written, and the answer is `{ written:
/// false, state, revision }` with what is stored now.
pub fn update(
    data_dir: &Path,
    expected_revision: Option<u64>,
    next: Option<&Value>,
) -> io::Result<Value> {
    let Some(expected_revision) = expected_revision else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a desktop state change names the revision it changed",
        ));
    };
    let Some(Value::Object(next)) = next else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the desktop state must be a JSON object",
        ));
    };
    let _change = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
    swap(data_dir, expected_revision, next)
}

/// How many times [`complete_star_prompt`] stores its change, each time on
/// what another process stored first, before it gives up.
const STAR_ATTEMPTS: usize = 8;

/// Answers the renderer's star prompt for good (`starPrompt.completed`), for
/// the Help menu's "Star Kition on GitHub", which may run with no window
/// open: the same compare-and-swap as a renderer's change, applied again to
/// what another window stored first. Answers whether it stored anything (an
/// answered prompt is left as it is).
pub fn complete_star_prompt(data_dir: &Path) -> io::Result<bool> {
    let _change = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
    for _ in 0..STAR_ATTEMPTS {
        let (current, revision) = load(data_dir)?;
        let mut state = match current {
            Value::Object(state) => state,
            _ => Map::new(),
        };
        let prompt = state
            .entry("starPrompt")
            .or_insert_with(|| Value::Object(Map::new()));
        if !prompt.is_object() {
            *prompt = Value::Object(Map::new());
        }
        if prompt.get("completed") == Some(&Value::Bool(true)) {
            return Ok(false);
        }
        if let Value::Object(prompt) = prompt {
            prompt.insert("completed".to_owned(), Value::Bool(true));
        }
        if swap(data_dir, revision, &state)?["written"] == json!(true) {
            return Ok(true);
        }
    }
    Err(io::Error::other(
        "the desktop state kept changing in another Kition window",
    ))
}

/// The environment variable through which a workspace window's process
/// (`workspace_window.rs`) joins the app session of the process that opened it.
pub const SESSION_ENV: &str = "KITION_DESKTOP_SESSION";

/// One run of Kition, from the start of its first process until it quits:
/// the renderer's "session" (`appSession` in `src/services/desktopState.ts`),
/// shared by every window and every reload of a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// `<started_at>-<pid of the first process>`: unique to the run.
    pub id: String,
    /// When the run began, in ms since the Unix epoch.
    pub started_at: u64,
}

static SESSION: OnceLock<Session> = OnceLock::new();

/// This run's session: the one inherited through `SESSION_ENV`, or a new one
/// that begins at the first call (made as the process starts, in `run`).
pub fn session() -> &'static Session {
    SESSION.get_or_init(|| {
        std::env::var(SESSION_ENV)
            .ok()
            .and_then(|value| parse_session(&value))
            .unwrap_or_else(|| {
                let started_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |since| {
                        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                    });
                Session {
                    id: format!("{started_at}-{}", std::process::id()),
                    started_at,
                }
            })
    })
}

/// A session id as `session` makes it, or `None`.
fn parse_session(value: &str) -> Option<Session> {
    let (started_at, pid) = value.trim().split_once('-')?;
    if pid.is_empty() || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(Session {
        id: value.trim().to_owned(),
        started_at: started_at.parse().ok()?,
    })
}

/// `{ id, startedAt }`: this run's session, for the renderer.
pub fn session_json() -> Value {
    let session = session();
    json!({ "id": session.id, "startedAt": session.started_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"))
    }

    fn read_ok(dir: &Path) -> Value {
        read(dir).unwrap_or_else(|err| panic!("{err}"))
    }

    fn update_ok(dir: &Path, expected: u64, next: &Value) -> Value {
        update(dir, Some(expected), Some(next)).unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn reads_null_without_a_file_and_back_what_was_written() {
        let dir = temp();
        assert_eq!(read_ok(dir.path()), json!({ "state": null, "revision": 0 }));

        let state = json!({ "savedEdits": 3, "tips": { "seen": ["kit-commands"] } });
        let answer = update_ok(dir.path(), 0, &state);
        assert_eq!(
            answer,
            json!({ "written": true, "state": state, "revision": 1 })
        );
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": state, "revision": 1 })
        );
        assert!(dir.path().join(STATE_FILE).is_file());
        // The revision is kept in the stored object itself.
        let raw = fs::read_to_string(dir.path().join(STATE_FILE)).unwrap_or_default();
        let stored: Value = serde_json::from_str(&raw).unwrap_or_default();
        assert_eq!(stored[REVISION], json!(1));
    }

    #[test]
    fn writes_only_over_the_revision_it_changed() {
        let dir = temp();
        update_ok(dir.path(), 0, &json!({ "savedEdits": 1 }));
        update_ok(dir.path(), 1, &json!({ "savedEdits": 2 }));

        // A window that changed revision 1 lost to the one that wrote 2.
        let lost = update_ok(dir.path(), 1, &json!({ "savedEdits": 7 }));
        assert_eq!(
            lost,
            json!({ "written": false, "state": { "savedEdits": 2 }, "revision": 2 })
        );
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "savedEdits": 2 }, "revision": 2 })
        );

        // Again on what is stored now, it wins.
        let won = update_ok(dir.path(), 2, &json!({ "savedEdits": 3 }));
        assert_eq!(won["written"], json!(true));
        assert_eq!(won["revision"], json!(3));
    }

    #[test]
    fn a_revision_the_renderer_sends_in_the_state_does_not_count() {
        let dir = temp();
        let answer = update_ok(dir.path(), 0, &json!({ "savedEdits": 1, "revision": 40 }));
        assert_eq!(
            answer,
            json!({ "written": true, "state": { "savedEdits": 1 }, "revision": 1 })
        );
    }

    #[test]
    fn a_file_without_a_revision_is_at_revision_zero() {
        let dir = temp();
        fs::write(dir.path().join(STATE_FILE), r#"{ "savedEdits": 4 }"#)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "savedEdits": 4 }, "revision": 0 })
        );
        let stale = update_ok(dir.path(), 3, &json!({ "savedEdits": 9 }));
        assert_eq!(stale["written"], json!(false));
        let won = update_ok(dir.path(), 0, &json!({ "savedEdits": 5 }));
        assert_eq!(won["revision"], json!(1));
    }

    #[test]
    fn reads_null_from_a_file_that_is_not_an_object() {
        let dir = temp();
        fs::write(dir.path().join(STATE_FILE), "[1, 2").unwrap_or_else(|err| panic!("{err}"));
        let broken = read_ok(dir.path());
        assert_eq!(broken, json!({ "state": null, "revision": 0 }));
        fs::write(dir.path().join(STATE_FILE), "[1, 2]").unwrap_or_else(|err| panic!("{err}"));
        let array = read_ok(dir.path());
        assert_eq!(array, json!({ "state": null, "revision": 0 }));
    }

    #[test]
    fn writes_over_a_file_that_is_not_an_object_at_revision_zero() {
        let dir = temp();
        fs::write(dir.path().join(STATE_FILE), "[1, 2").unwrap_or_else(|err| panic!("{err}"));
        let stale = update_ok(dir.path(), 1, &json!({ "savedEdits": 9 }));
        assert_eq!(
            stale,
            json!({ "written": false, "state": null, "revision": 0 })
        );
        let answer = update_ok(dir.path(), 0, &json!({ "savedEdits": 1 }));
        assert_eq!(answer["written"], json!(true));
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "savedEdits": 1 }, "revision": 1 })
        );
    }

    #[test]
    fn reads_null_from_a_file_that_is_not_utf8_and_writes_over_it() {
        let dir = temp();
        fs::write(dir.path().join(STATE_FILE), [b'{', 0xff, 0xfe, b'}'])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read_ok(dir.path()), json!({ "state": null, "revision": 0 }));
        let answer = update_ok(dir.path(), 0, &json!({ "savedEdits": 1 }));
        assert_eq!(
            answer,
            json!({ "written": true, "state": { "savedEdits": 1 }, "revision": 1 })
        );
    }

    #[test]
    fn a_revision_beyond_the_safe_integers_is_at_revision_zero() {
        let dir = temp();
        // 2^53 + 1: JavaScript cannot hold it exactly.
        fs::write(
            dir.path().join(STATE_FILE),
            r#"{ "savedEdits": 4, "revision": 9007199254740993 }"#,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "savedEdits": 4 }, "revision": 0 })
        );
        let won = update_ok(dir.path(), 0, &json!({ "savedEdits": 5 }));
        assert_eq!(won["revision"], json!(1));
    }

    #[test]
    fn the_revision_after_the_largest_is_one() {
        let dir = temp();
        fs::write(
            dir.path().join(STATE_FILE),
            format!(r#"{{ "savedEdits": 4, "revision": {MAX_REVISION} }}"#),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read_ok(dir.path())["revision"], json!(MAX_REVISION));
        let won = update_ok(dir.path(), MAX_REVISION, &json!({ "savedEdits": 5 }));
        assert_eq!(
            won,
            json!({ "written": true, "state": { "savedEdits": 5 }, "revision": 1 })
        );
    }

    #[test]
    fn the_help_menu_answers_the_star_prompt_in_the_stored_state() {
        let dir = temp();
        // No state yet (no window ever ran): the answer is the whole state.
        assert_eq!(complete_star_prompt(dir.path()).ok(), Some(true));
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "starPrompt": { "completed": true } }, "revision": 1 })
        );
        // Answered already: nothing is stored again.
        assert_eq!(complete_star_prompt(dir.path()).ok(), Some(false));
        assert_eq!(read_ok(dir.path())["revision"], json!(1));

        // A window's state keeps every other field and the prompt's counts.
        let state = json!({
            "savedEdits": 21,
            "starPrompt": { "completed": false, "askedCount": 1, "nextThreshold": 2 },
        });
        let other = temp();
        update_ok(other.path(), 0, &state);
        assert_eq!(complete_star_prompt(other.path()).ok(), Some(true));
        assert_eq!(
            read_ok(other.path()),
            json!({
                "state": {
                    "savedEdits": 21,
                    "starPrompt": { "completed": true, "askedCount": 1, "nextThreshold": 2 },
                },
                "revision": 2,
            })
        );

        // A broken prompt member is replaced.
        let broken = temp();
        update_ok(broken.path(), 0, &json!({ "starPrompt": 3 }));
        assert_eq!(complete_star_prompt(broken.path()).ok(), Some(true));
        assert_eq!(
            read_ok(broken.path())["state"],
            json!({ "starPrompt": { "completed": true } })
        );
    }

    #[test]
    fn the_help_menu_answer_waits_for_another_process_and_keeps_its_change() {
        let dir = temp();
        update_ok(dir.path(), 0, &json!({ "savedEdits": 1 }));
        let held = lock(dir.path(), LOCK_WAIT).unwrap_or_else(|err| panic!("{err}"));
        let path = dir.path().to_owned();
        let answer = std::thread::spawn(move || complete_star_prompt(&path).ok());
        std::thread::sleep(Duration::from_millis(50));
        // Another process stores its change (revision 2) while it holds the lock.
        let written = write_atomically(
            &state_file(dir.path()),
            br#"{ "savedEdits": 2, "revision": 2 }"#,
        );
        assert!(written.is_ok());
        drop(held);
        assert_eq!(answer.join().ok().flatten(), Some(true));
        assert_eq!(
            read_ok(dir.path()),
            json!({ "state": { "savedEdits": 2, "starPrompt": { "completed": true } }, "revision": 3 })
        );
    }

    #[test]
    fn a_session_id_carries_its_start() {
        let parsed = parse_session("1766220000000-4242").unwrap_or_else(|| panic!("no session"));
        assert_eq!(
            parsed,
            Session {
                id: "1766220000000-4242".to_owned(),
                started_at: 1_766_220_000_000
            }
        );
        for broken in [
            "",
            "-",
            "1766220000000",
            "1766220000000-",
            "soon-4242",
            "1-x",
        ] {
            assert_eq!(parse_session(broken), None, "{broken}");
        }
        let ours = session();
        assert_eq!(parse_session(&ours.id).as_ref(), Some(ours));
        assert_eq!(
            session_json(),
            json!({ "id": ours.id, "startedAt": ours.started_at })
        );
    }

    #[test]
    fn refuses_a_state_that_is_not_an_object() {
        let dir = temp();
        assert!(update(dir.path(), Some(0), None).is_err());
        assert!(update(dir.path(), Some(0), Some(&json!([1]))).is_err());
        assert!(!dir.path().join(STATE_FILE).exists());
    }

    #[test]
    fn refuses_a_change_that_names_no_revision() {
        let dir = temp();
        assert!(update(dir.path(), None, Some(&json!({}))).is_err());
        assert!(!dir.path().join(STATE_FILE).exists());
    }

    #[test]
    fn a_held_file_lock_holds_a_change_back() {
        let dir = temp();
        let held = lock(dir.path(), LOCK_WAIT).unwrap_or_else(|err| panic!("{err}"));
        let busy = lock(dir.path(), Duration::from_millis(30));
        assert_eq!(
            busy.map(|_| ()).map_err(|error| error.kind()),
            Err(io::ErrorKind::WouldBlock)
        );
        drop(held);
        assert!(lock(dir.path(), Duration::from_millis(30)).is_ok());
    }

    /// Two writers that each retry a lost swap, as two windows do, through
    /// the file lock alone (not the in-process mutex): no change is lost.
    #[test]
    fn concurrent_writers_lose_no_change() {
        const CHANGES_EACH: u64 = 40;
        let dir = temp();
        let writers: Vec<_> = (0..2)
            .map(|writer| {
                let path = dir.path().to_path_buf();
                std::thread::spawn(move || {
                    let key = format!("writer{writer}");
                    for _ in 0..CHANGES_EACH {
                        let mut current = read(&path).unwrap_or_else(|err| panic!("{err}"));
                        loop {
                            let mut next =
                                current["state"].as_object().cloned().unwrap_or_default();
                            let count = next.get("count").and_then(Value::as_u64).unwrap_or(0);
                            let mine = next.get(&key).and_then(Value::as_u64).unwrap_or(0);
                            next.insert("count".to_owned(), json!(count + 1));
                            next.insert(key.clone(), json!(mine + 1));
                            let expected = current["revision"].as_u64().unwrap_or(0);
                            let answer =
                                swap(&path, expected, &next).unwrap_or_else(|err| panic!("{err}"));
                            if answer["written"] == json!(true) {
                                break;
                            }
                            current = answer;
                        }
                    }
                })
            })
            .collect();
        for writer in writers {
            writer
                .join()
                .unwrap_or_else(|_| panic!("a writer panicked"));
        }
        let stored = read_ok(dir.path());
        assert_eq!(stored["revision"], json!(2 * CHANGES_EACH));
        assert_eq!(stored["state"]["count"], json!(2 * CHANGES_EACH));
        assert_eq!(stored["state"]["writer0"], json!(CHANGES_EACH));
        assert_eq!(stored["state"]["writer1"], json!(CHANGES_EACH));
    }
}
