//! Computers for the tests: each has a database of its own and a folder with the workspace, which
//! is one folder for all of them (a shared drive) or a copy each (a sync client).
#![allow(dead_code)]

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kition_store::rows::{self, AgentSession};
use kition_store::{Db, chats};
use kition_workspace::AssetStore;
use kition_workspacestorage::StateMirror;
use kition_workspacestorage::history::{ChatId, History, Mark};
use rusqlite::params;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

pub const ANN: &str = "aaaaaaaaaaaaaaaa";
pub const BEN: &str = "bbbbbbbbbbbbbbbb";
pub const CAT: &str = "cccccccccccccccc";

pub fn ok<T, E: Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("{error}"))
}

/// The id of the `number`th chat of a test.
pub fn id(number: u64) -> String {
    format!("{number:032x}")
}

pub fn chat_id(text: &str) -> ChatId {
    ChatId::parse(text).unwrap_or_else(|| panic!("{text} is no id"))
}

/// A chat as the history shows it: its name, its pin and what was said in it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Shown {
    pub name: String,
    pub pinned: bool,
    pub said: Vec<String>,
}

/// A history without a chat.
pub const EMPTY: [Shown; 0] = [];

pub fn shown(name: &str, said: &[&str]) -> Shown {
    Shown {
        name: name.into(),
        pinned: false,
        said: said.iter().map(|text| (*text).to_owned()).collect(),
    }
}

pub fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Something that is done once.
type Work = Box<dyn FnOnce() + Send>;

pub struct Computer {
    pub name: String,
    pub workspace: PathBuf,
    pub db: Db,
    pub mirror: StateMirror,
    /// The rows whose chat has a turn that runs.
    pub answering: Arc<Mutex<BTreeSet<i64>>>,
    /// What happens in the middle of the next look: after the files were read, when a chat is to
    /// be added to.
    pub meanwhile: Arc<Mutex<Option<Work>>>,
}

/// `user/message` as the runtime logs it.
pub fn message(text: &str) -> Value {
    json!({ "type": "user/message", "id": format!("m-{text}"), "source": { "kind": "user" },
        "content": [{ "type": "text", "text": text }] })
}

impl Computer {
    /// Kition started on the computer `name`, with a new database, on the workspace.
    pub fn start(name: &str, workspace: &Path) -> Self {
        Self::start_with(name, workspace, ok(Db::open_in_memory()))
    }

    pub fn start_with(name: &str, workspace: &Path, db: Db) -> Self {
        let assets = ok(AssetStore::new(workspace, None));
        let computer = Self {
            name: name.into(),
            workspace: workspace.into(),
            mirror: ok(StateMirror::open(db.clone(), &assets, name)),
            db,
            answering: Arc::default(),
            meanwhile: Arc::default(),
        };
        let (answering, meanwhile) = (computer.answering.clone(), computer.meanwhile.clone());
        computer.mirror.set_turns(move |chat| {
            let work = locked(&meanwhile).take();
            work.into_iter().for_each(|work| work());
            let free = !locked(&answering).contains(&chat);
            free.then(|| Box::new(()) as Box<dyn Any>)
        });
        computer
    }

    /// Kition started again on another folder, or again on this one.
    pub fn restart_on(&self, workspace: &Path) -> Self {
        Self::start_with(&self.name, workspace, self.db.clone())
    }

    pub fn look(&self) {
        ok(self.mirror.look());
    }

    pub fn conn(&self) -> impl std::ops::Deref<Target = rusqlite::Connection> {
        ok(self.db.conn())
    }

    /// A new chat, as the runtime makes one; its row's number.
    pub fn chat(&self, number: u64, title: &str) -> i64 {
        let session = AgentSession {
            user_id: 1,
            title: title.into(),
            workspace_root: self.workspace.to_string_lossy().into_owned(),
            agent: "kition".into(),
            chat_id: id(number),
            created_at: 1_000 + i64::try_from(number).unwrap_or_default(),
            updated_at: 1_000,
            ..Default::default()
        };
        ok(rows::insert(&self.conn(), &session))
    }

    /// A new chat with something said in it, looked at.
    pub fn chat_with(&self, number: u64, title: &str, said: &[&str]) -> i64 {
        let chat = self.chat(number, title);
        self.say(chat, said);
        self.look();
        chat
    }

    /// Logs events, as a running turn does.
    pub fn log(&self, chat: i64, events: &[Value]) {
        let conn = self.conn();
        for event in events {
            ok(conn.execute(
                "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
                 SELECT ?1, COALESCE(MAX(seq), -1) + 1, ?2, ?3, 100 + COALESCE(MAX(seq), -1) + 1 \
                 FROM agent_session_events WHERE session_key = ?1",
                params![
                    chats::log_key(chat),
                    event["type"].as_str().unwrap_or_default(),
                    event.to_string()
                ],
            ));
        }
    }

    pub fn say(&self, chat: i64, said: &[&str]) {
        let events: Vec<Value> = said.iter().map(|text| message(text)).collect();
        self.log(chat, &events);
    }

    pub fn rename(&self, chat: i64, title: &str, at: i64) {
        ok(chats::set_own_title(&self.conn(), chat, title, at));
    }

    pub fn pin(&self, chat: i64, pinned: bool, at: i64) {
        ok(chats::set_pinned(&self.conn(), chat, pinned, at));
    }

    pub fn delete(&self, chat: i64) {
        ok(chats::delete(&self.conn(), chat, 9_000));
    }

    pub fn row(&self, chat: i64) -> AgentSession {
        ok(rows::find(&self.conn(), chat)).unwrap_or_else(|| panic!("no row {chat}"))
    }

    /// The rows of the workspace's chats, the deleted ones left out.
    pub fn rows(&self) -> Vec<AgentSession> {
        ok(rows::select(
            &self.conn(),
            "deleted_at IS NULL AND workspace_root = ?1",
            &[self.workspace.to_string_lossy().into_owned().into()],
            "id ASC",
        ))
    }

    /// The number of the chat's row; `chat` is its id.
    pub fn number(&self, chat: &str) -> i64 {
        let rows = self.rows();
        let row = rows.iter().find(|row| row.chat_id == chat);
        row.unwrap_or_else(|| panic!("no chat {chat}")).id
    }

    /// What the person deleted with the chat, when they did so on this computer.
    pub fn deletion(&self, chat: &str) -> Option<Mark> {
        let rows: Vec<AgentSession> = ok(rows::select(
            &self.conn(),
            "deleted_here = 1 AND chat_id = ?1",
            &[chat.to_owned().into()],
            "id",
        ));
        let row = rows.into_iter().next()?;
        let kept: Option<Vec<String>> = ok(serde_json::from_str(&row.kept_chats));
        Some(Mark {
            chat: chat_id(chat),
            kept: kept.iter().flatten().map(|id| chat_id(id)).collect(),
        })
    }

    /// The row's events, with their numbers and times.
    pub fn logged(&self, chat: i64) -> Vec<(i64, i64, Value)> {
        let conn = self.conn();
        let mut statement = ok(conn.prepare(
            "SELECT seq, created_at, body FROM agent_session_events WHERE session_key = ?1 ORDER BY seq",
        ));
        let rows = ok(statement.query_map([chats::log_key(chat)], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, Value>(2)?))
        }));
        ok(rows.collect::<Result<Vec<_>, _>>())
    }

    pub fn said(&self, chat: i64) -> Vec<String> {
        said(self.logged(chat).iter().map(|(_, _, event)| event))
    }

    /// What the history shows, in no order.
    pub fn history(&self) -> Vec<Shown> {
        let mut shown: Vec<Shown> = self
            .rows()
            .into_iter()
            .map(|row| Shown {
                said: self.said(row.id),
                name: if row.own_title.is_empty() {
                    row.title
                } else {
                    row.own_title
                },
                pinned: row.pinned,
            })
            .collect();
        shown.sort();
        shown
    }

    /// Whether the database holds `text` anywhere in its chats.
    pub fn database_holds(&self, text: &str) -> bool {
        let found: i64 = ok(self.conn().query_row(
            "SELECT (SELECT COUNT(*) FROM agent_session_events WHERE instr(body, ?1)) \
             + (SELECT COUNT(*) FROM agent_sessions WHERE instr(COALESCE(title, '') || COALESCE(own_title, '') \
               || COALESCE(active_document_path, '') || COALESCE(extra_data, ''), ?1))",
            [text],
            |row| row.get(0),
        ));
        found > 0
    }

    pub fn files(&self) -> BTreeMap<String, String> {
        files(&self.workspace)
    }

    pub fn workspace_id(&self) -> &str {
        self.mirror.workspace_id()
    }

    pub fn path(&self, file: &str) -> PathBuf {
        agents(&self.workspace).join(file)
    }

    /// Puts a file there as a sync client does.
    pub fn put(&self, file: &str, text: &str) {
        put(&self.workspace, file, text);
    }
}

/// The texts of messages, in order.
pub fn said<'a>(events: impl Iterator<Item = &'a Value>) -> Vec<String> {
    events
        .filter_map(|event| event["content"][0]["text"].as_str().map(str::to_owned))
        .collect()
}

pub fn agents(workspace: &Path) -> PathBuf {
    workspace.join(".kition/agents")
}

pub fn put(workspace: &Path, file: &str, text: &str) {
    let path = agents(workspace).join(file);
    ok(std::fs::create_dir_all(path.parent().unwrap_or(workspace)));
    ok(std::fs::write(path, text));
}

/// Every file of the chats, by its path under `.kition/agents`.
pub fn files(workspace: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let folders = std::fs::read_dir(agents(workspace)).into_iter().flatten();
    for folder in folders.filter_map(Result::ok).map(|entry| entry.path()) {
        for file in std::fs::read_dir(&folder).into_iter().flatten() {
            let file = ok(file).path();
            let name = ok(file.strip_prefix(agents(workspace)))
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = ok(std::fs::read(&file));
            found.insert(name, String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    found
}

/// What was said in a whole log.
fn history_of(log: &str) -> History {
    let mut lines = lines(log).into_iter();
    let head = lines.next().unwrap_or_default();
    let events: Vec<Map<String, Value>> = lines
        .filter_map(|line| {
            let Value::Object(mut event) = line else {
                return None;
            };
            event.remove("seq");
            event.remove("at");
            Some(event)
        })
        .collect();
    let origin = head["origin"].as_str().unwrap_or_default();
    History::new(chat_id(origin), &events)
}

/// Whether a log is all there, as its first line counts it.
pub fn is_whole(log: &str) -> bool {
    let (first, rest) = log.split_once('\n').unwrap_or((log, ""));
    let head: Value = serde_json::from_str(first).unwrap_or_default();
    let events: Result<Vec<Value>, _> = rest.lines().map(serde_json::from_str).collect();
    events.is_ok_and(|events| head["events"].as_u64() == u64::try_from(events.len()).ok())
}

/// What is said as a warning while `work` runs.
pub fn warnings(work: impl FnOnce()) -> Vec<String> {
    let heard = Heard::default();
    tracing::subscriber::with_default(heard.clone(), work);
    std::mem::take(&mut *locked(&heard.0))
}

#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Heard {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = Fields(String::new());
        event.record(&mut text);
        locked(&self.0).push(text.0);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

/// The lines of a log as JSON.
pub fn lines(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| ok(serde_json::from_str(line)))
        .collect()
}

/// Copies a folder with everything in it.
pub fn copy(from: &Path, to: &Path) {
    ok(std::fs::create_dir_all(to));
    for entry in ok(std::fs::read_dir(from)) {
        let entry = ok(entry);
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            ok(std::fs::copy(entry.path(), target));
        }
    }
}

/// Numbers that look random and are the same for the same seed.
pub struct Random(pub u64);

impl Random {
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// One of 0, 1 ... `count` - 1.
    pub fn below(&mut self, count: usize) -> usize {
        let count = u64::try_from(count).unwrap_or(1).max(1);
        usize::try_from(self.draw() % count).unwrap_or_default()
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.draw() % 100 < percent
    }
}

/// A workspace that several computers have a copy of each, and the sync client between them. It
/// takes and brings one file at a time, sometimes half of it. Of a computer's own it brings only that
/// another one removed it.
pub struct Shared {
    pub computers: Vec<Computer>,
    pub random: Random,
    folders: Vec<TempDir>,
    /// The files as the client's server has them.
    pub cloud: BTreeMap<String, String>,
    /// What it brought to each computer.
    brought: Vec<BTreeMap<String, String>>,
    /// The files of these that the computer removed, as it may.
    removed: Vec<Mutex<BTreeSet<String>>>,
    /// What it took from each computer.
    taken: Vec<BTreeMap<String, String>>,
    /// Files get a time each, so that two never have the same by chance.
    clock: u64,
}

impl Shared {
    pub fn new(names: &[&str]) -> Self {
        let mut shared = Self {
            computers: Vec::new(),
            random: Random(0),
            folders: Vec::new(),
            cloud: BTreeMap::new(),
            brought: Vec::new(),
            removed: Vec::new(),
            taken: Vec::new(),
            clock: 0,
        };
        for name in names {
            let folder = ok(tempfile::tempdir());
            if let Some(first) = shared.folders.first() {
                copy(first.path(), folder.path());
            }
            shared.computers.push(Computer::start(name, folder.path()));
            shared.folders.push(folder);
            shared.brought.push(BTreeMap::new());
            shared.removed.push(Mutex::default());
            shared.taken.push(BTreeMap::new());
        }
        shared
    }

    pub fn restart(&mut self, place: usize) {
        let computer = &self.computers[place];
        self.computers[place] = computer.restart_on(&computer.workspace);
    }

    /// The computer starts again with an empty database.
    pub fn lose_database(&mut self, place: usize) {
        let lost = &self.computers[place];
        self.computers[place] = Computer::start(&lost.name, &lost.workspace);
    }

    /// The computer's own files.
    pub fn own_files(&self, place: usize) -> BTreeMap<String, String> {
        let computer = &self.computers[place];
        let mut files = computer.files();
        files.retain(|file, _| is_of(file, &computer.name));
        files
    }

    /// Puts a file there, or takes it away.
    pub fn place(&mut self, place: usize, file: &str, text: Option<&str>) {
        let workspace = self.computers[place].workspace.clone();
        let path = agents(&workspace).join(file);
        let Some(text) = text else {
            if path.exists() {
                ok(std::fs::remove_file(path));
            }
            return;
        };
        put(&workspace, file, text);
        self.clock += 1;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + self.clock);
        ok(ok(std::fs::File::options().write(true).open(path)).set_modified(time));
    }

    /// The client takes what the computer changed; each file with a chance of `percent`.
    pub fn push(&mut self, place: usize, percent: u64) {
        let own = self.own_files(place);
        let name = self.computers[place].name.clone();
        let mut files: BTreeSet<String> = own.keys().cloned().collect();
        files.extend(self.cloud.keys().filter(|file| is_of(file, &name)).cloned());
        for file in files {
            // One that another computer removed is not taken again before it changes.
            let removed = !self.cloud.contains_key(&file)
                && own.contains_key(&file)
                && own.get(&file) == self.taken[place].get(&file);
            if !removed && self.random.chance(percent) {
                match own.get(&file) {
                    Some(text) => {
                        self.taken[place].insert(file.clone(), text.clone());
                        self.cloud.insert(file, text.clone())
                    }
                    None => {
                        self.taken[place].remove(&file);
                        self.cloud.remove(&file)
                    }
                };
            }
        }
        let there = self.computers[place].files();
        let brought = self.brought[place].clone();
        for (file, text) in brought {
            if !there.contains_key(&file) && self.random.chance(percent) {
                self.brought[place].remove(&file);
                locked(&self.removed[place]).remove(&file);
                // A newer one that its computer wrote meanwhile stays, and comes again.
                if self.cloud.get(&file) == Some(&text) {
                    self.cloud.remove(&file);
                }
            }
        }
    }

    /// The client brings what the others changed; each file with a chance of `percent`, and one
    /// that comes with a chance of `cut` in part.
    pub fn pull(&mut self, place: usize, percent: u64, cut: u64) {
        let name = self.computers[place].name.clone();
        let mut files: BTreeSet<String> = self.brought[place].keys().cloned().collect();
        files.extend(
            self.cloud
                .keys()
                .filter(|file| !is_of(file, &name))
                .cloned(),
        );
        for file in files {
            if !self.random.chance(percent) {
                continue;
            }
            let mut text = self.cloud.get(&file).cloned();
            if let Some(text) = &mut text
                && self.random.chance(cut)
            {
                text.truncate(self.random.below(text.len()));
            }
            self.place(place, &file, text.as_deref());
            locked(&self.removed[place]).remove(&file);
            match text {
                Some(text) => self.brought[place].insert(file, text),
                None => self.brought[place].remove(&file),
            };
        }
        let own = self.own_files(place);
        for (file, text) in self.taken[place].clone() {
            if !self.cloud.contains_key(&file) && self.random.chance(percent) {
                self.taken[place].remove(&file);
                if own.get(&file) == Some(&text) {
                    self.place(place, &file, None);
                }
            }
        }
    }

    /// The files the client brought to the computer, without those that went as they may.
    fn others(&self, place: usize) -> BTreeMap<String, String> {
        let mut files = self.brought[place].clone();
        let removed = locked(&self.removed[place]);
        files.retain(|file, _| !removed.contains(file));
        files
    }

    /// The computer looks. No row loses an event or comes back, a chat that answers is not added
    /// to, and nobody else's file changes: at most a whole log goes that says nothing but what the
    /// person deleted on this computer.
    pub fn look(&self, place: usize) {
        let computer = &self.computers[place];
        let logs = |computer: &Computer| -> BTreeMap<i64, Vec<(i64, i64, Value)>> {
            let rows = computer.rows().into_iter();
            rows.map(|row| (row.id, computer.logged(row.id))).collect()
        };
        let deleted = || -> BTreeSet<i64> {
            let deleted: Vec<AgentSession> = ok(rows::select(
                &computer.conn(),
                "deleted_at IS NOT NULL",
                &[],
                "id ASC",
            ));
            deleted.into_iter().map(|row| row.id).collect()
        };
        let there = || {
            let mut files = computer.files();
            files.retain(|file, _| !is_of(file, &computer.name));
            files
        };
        assert_eq!(there(), self.others(place), "changed without a look");
        let (before, gone) = (logs(computer), deleted());
        computer.look();
        let (after, gone_now) = (logs(computer), deleted());
        assert!(gone.is_subset(&gone_now), "a deleted row came back");
        let answering = locked(&computer.answering).clone();
        for (id, log) in before {
            match after.get(&id) {
                Some(now) if answering.contains(&id) => assert_eq!(now, &log),
                Some(now) => assert!(now.starts_with(&log), "{log:?} became {now:?}"),
                None => assert!(gone_now.contains(&id), "the row {id} is gone"),
            }
        }
        let left = there();
        for (file, text) in self.others(place) {
            if !left.contains_key(&file) {
                let (chat, _) = file.split_once('/').unwrap_or_default();
                let deletion = computer.deletion(chat);
                let (name, whole) = (&computer.name, is_whole(&text));
                assert!(whole, "{name} removed {file}, which is cut");
                assert!(
                    deletion.is_some_and(|mark| mark.covers(&history_of(&text))),
                    "{name} removed {file}, which nobody deleted there"
                );
                locked(&self.removed[place]).insert(file);
            }
        }
        let name = &computer.name;
        assert_eq!(
            left,
            self.others(place),
            "{name} changed another computer's file"
        );
    }

    /// Everybody looks and the client brings everything, until nothing changes any more.
    pub fn rest(&mut self) {
        let places = 0..self.computers.len();
        let mut before = Vec::new();
        for _ in 0..12 {
            for place in places.clone() {
                self.pull(place, 100, 0);
            }
            for place in places.clone() {
                self.look(place);
                self.push(place, 100);
            }
            let now: Vec<_> = self.computers.iter().map(Computer::files).collect();
            if now == before {
                return;
            }
            before = now;
        }
        panic!("the computers never come to rest: {before:#?}");
    }
}

/// Whether a file of the chats carries the computer's name.
pub fn is_of(file: &str, computer: &str) -> bool {
    file.rsplit('/')
        .next()
        .is_some_and(|name| name.trim_start_matches('.').starts_with(computer))
}
