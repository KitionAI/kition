//! The files of a chat's folder: `<computer>.jsonl`, the chat as that computer has it, and
//! `<computer>.deleted`, the mark of a deletion. `crate::state` says who writes which.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kition_core::AppResult;
use kition_harness::events::EventBody;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::history::{ChatId, History, Mark, sorted_json};

/// The format of the files. A folder with a file of a newer one is not read and not written.
pub const FORMAT: i64 = 4;

const LOG: &str = "jsonl";
const MARK: &str = "deleted";
const UNFINISHED: &str = "tmp";

/// The largest file that is read, and written: some ten million words. Images and prompts are not
/// in it, so no chat a person had is near it, and a computer can hold it in memory.
pub const LARGEST: u64 = 64 * 1024 * 1024;

/// Numbers above it are not exact in every reader of JSON. No event has such a number, and no
/// time is one.
const LAST_NUMBER: i64 = (1 << 53) - 1;

fn in_range(number: i64) -> bool {
    (0..=LAST_NUMBER).contains(&number)
}

/// What an exported image block becomes: inline image data would bloat the
/// workspace file.
const OMITTED_IMAGE: &str = "[image omitted]";

/// What a chat is besides its events, as line 1 of its log says it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub session: Session,
    pub own_title: OwnTitle,
    pub pinned: Pinned,
}

/// The chat's row, without what is this computer's own (its number, its paths, its person).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub title: String,
    pub agent: String,
    pub agent_session_id: String,
    pub model_id: String,
    pub active_document_path: String,
    #[serde(deserialize_with = "object_or_null")]
    pub extra_data: Value,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Anything else is nothing that Kition wrote, and the database's column would make a number of a
/// text that looks like one.
fn object_or_null<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(if value.is_object() {
        value
    } else {
        Value::Null
    })
}

/// The title the person gave the chat, and when. Of two the later one counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnTitle {
    pub at: i64,
    pub text: String,
}

/// Whether the person pinned the chat, and when.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Pinned {
    pub at: i64,
    pub on: bool,
}

impl About {
    /// The same whatever the order of the fields.
    pub fn text(&self) -> String {
        sorted_json(&json!(self))
    }

    /// Whether its times can be: of two the later one counts, and a new one is later still.
    fn is_timed(&self) -> bool {
        let session = &self.session;
        let times = [session.created_at, session.updated_at];
        times.into_iter().all(in_range) && in_range(self.own_title.at) && in_range(self.pinned.at)
    }
}

/// One event: what it says (with its `type`), its number and its time.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: i64,
    pub at: i64,
    pub said: Map<String, Value>,
}

impl Event {
    pub fn kind(&self) -> &str {
        self.said
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// A logged event as the workspace keeps it: without the provider-native `rawItems` of
    /// `assistant/message` and with inline images omitted. `None` for `system/message`, which
    /// every turn rebuilds.
    pub fn exported(seq: i64, at: i64, body: &str) -> AppResult<Option<Self>> {
        let mut said: Map<String, Value> = serde_json::from_str(body)?;
        match said.get("type").and_then(Value::as_str) {
            Some("system/message") => return Ok(None),
            Some("assistant/message") => {
                said.remove("rawItems");
            }
            Some("user/message" | "tool/result") => {
                if let Some(content) = said.get_mut("content") {
                    omit_inline_images(content);
                }
            }
            // The same message, while it waited for its turn.
            Some("agent/inbox/spliced") => {
                let queued = said.get_mut("inserted").and_then(Value::as_array_mut);
                for content in queued
                    .into_iter()
                    .flatten()
                    .filter_map(|message| message.get_mut("content"))
                {
                    omit_inline_images(content);
                }
            }
            _ => {}
        }
        Ok(Some(Self { seq, at, said }))
    }

    /// The event of one line of a log, when it is one this version knows.
    fn read(line: &[u8]) -> Option<Self> {
        let mut said: Map<String, Value> = serde_json::from_slice(line).ok()?;
        let known: EventBody = serde_json::from_value(Value::Object(said.clone())).ok()?;
        if matches!(known, EventBody::SystemMessage { .. }) {
            return None;
        }
        let number = |value: Value| value.as_i64().filter(|number| in_range(*number));
        Some(Self {
            seq: number(said.shift_remove("seq")?)?,
            at: number(said.shift_remove("at")?)?,
            said,
        })
    }

    fn write(&self, text: &mut String) {
        let mut line = Map::new();
        line.insert("seq".into(), self.seq.into());
        line.insert("at".into(), self.at.into());
        line.extend(self.said.clone());
        text.push_str(&Value::Object(line).to_string());
        text.push('\n');
    }
}

/// Replaces inline (`data:`) image blocks in `content` with a text block.
fn omit_inline_images(content: &mut Value) {
    let Some(blocks) = content.as_array_mut() else {
        return;
    };
    for block in blocks {
        let inline = block.get("type").and_then(Value::as_str) == Some("image")
            && block
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|url| url.starts_with("data:"));
        if inline {
            *block = json!({ "type": "text", "text": OMITTED_IMAGE });
        }
    }
}

/// The bytes of a log.
pub fn log_text(chat: ChatId, origin: ChatId, about: &About, events: &[Event]) -> String {
    let mut head = json!({
        "format": FORMAT, "chat": chat.to_string(), "origin": origin.to_string(), "events": events.len(),
    });
    if let (Value::Object(head), Value::Object(about)) = (&mut head, json!(about)) {
        head.extend(about);
    }
    let mut text = head.to_string();
    text.push('\n');
    for event in events {
        event.write(&mut text);
    }
    text
}

/// The bytes of a mark.
pub fn mark_text(origin: ChatId, mark: &Mark) -> String {
    let kept: Vec<String> = mark.kept.iter().map(ChatId::to_string).collect();
    let mark = json!({
        "format": FORMAT, "chat": mark.chat.to_string(), "origin": origin.to_string(), "kept": kept,
    });
    format!("{mark}\n")
}

/// What a file held when it was read, to see whether it still does.
pub type Digest = [u8; 32];

pub fn digest(bytes: &[u8]) -> Digest {
    Sha256::digest(bytes).into()
}

/// The bytes of a file that is no larger than one of Kition's can be.
pub fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > LARGEST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    file.take(LARGEST).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// A file as the folder lists it; one that is written again differs in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Log,
    Mark,
    /// Of a write that did not come to its end: `.<computer>-<random>.tmp`.
    Unfinished,
}

/// What a file is by its name. One with a dot in front is a sync client's or the system's.
fn kind(name: &str) -> Option<Kind> {
    let (stem, extension) = name.rsplit_once('.')?;
    match (extension, stem.strip_prefix('.')) {
        (LOG, None) => Some(Kind::Log),
        (MARK, None) => Some(Kind::Mark),
        (UNFINISHED, Some(stem)) => computer_of(stem).map(|_| Kind::Unfinished),
        _ => None,
    }
}

/// The computer a file is named by: its own name, or a longer one that a sync client or a repair
/// made of it.
fn computer_of(name: &str) -> Option<&str> {
    let (computer, rest) = name.split_at_checked(16)?;
    let digits = computer
        .bytes()
        .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'));
    (digits && !rest.starts_with(|next: char| next.is_ascii_alphanumeric())).then_some(computer)
}

/// The folder of a chat.
#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub chat: ChatId,
    pub path: PathBuf,
    /// In order of name; `None` when the folder cannot be listed now.
    pub files: Option<Vec<Listed>>,
}

/// The folders under `agents` that are named by a chat's id, and the paths of those of the
/// earlier layout, which are named by a number.
pub fn folders(agents: &Path) -> io::Result<(Vec<Folder>, Vec<PathBuf>)> {
    for folder in agents.parent().into_iter().chain([agents]) {
        real_folder(folder)?;
    }
    let entries = match fs::read_dir(agents) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        entries => entries?,
    };
    let (mut chats, mut numbered) = (Vec::new(), Vec::new());
    for entry in entries.filter_map(Result::ok) {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(chat) = ChatId::parse(&name) {
            chats.push(Folder::at(entry.path(), chat));
        } else if name.parse::<i64>().is_ok_and(|number| number > 0) {
            numbered.push(entry.path());
        }
    }
    chats.sort_by_key(|folder| folder.chat);
    numbered.sort();
    Ok((chats, numbered))
}

/// Whether there is a folder at `path`; an error when a link or a file is in its place, for what is
/// written there would go somewhere else.
fn real_folder(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(there) if there.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other(
            "a link or a file is where a folder of chats belongs",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn list(folder: &Path) -> io::Result<Vec<Listed>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind(&name).is_none() {
            continue;
        }
        // One that a sync client took away meanwhile is as one that never came.
        let Ok(kept) = entry.metadata() else { continue };
        if kept.is_file() {
            files.push(Listed {
                name,
                len: kept.len(),
                modified: kept.modified().ok(),
            });
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// Line 1 of a log.
#[derive(Deserialize)]
struct Head {
    chat: String,
    origin: String,
    /// How many lines follow: a log that is cut between two of them looks whole without it.
    #[serde(default)]
    events: usize,
    #[serde(flatten)]
    about: About,
}

/// The whole of a mark. It tells every computer to forget a chat, so it is taken word for word or
/// not at all.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkText {
    format: i64,
    chat: String,
    origin: String,
    kept: Vec<String>,
}

/// The mark of `chat` that the bytes are: an object, for a list of the same four would do for the
/// decoder.
fn read_mark(bytes: &[u8], chat: ChatId, origin: ChatId) -> Option<Mark> {
    let object = bytes.trim_ascii_start().starts_with(b"{");
    let text: MarkText = serde_json::from_slice(object.then_some(bytes)?).ok()?;
    let kept: Option<BTreeSet<ChatId>> = text.kept.iter().map(|id| ChatId::parse(id)).collect();
    let right = text.format == FORMAT
        && ChatId::parse(&text.chat) == Some(chat)
        && ChatId::parse(&text.origin) == Some(origin);
    kept.filter(|_| right).map(|kept| Mark { chat, kept })
}

enum First {
    /// Not there, or cut.
    Unreadable,
    /// Of a newer version of Kition.
    Newer,
    Known(ChatId, ChatId, Box<Head>),
}

impl First {
    fn read(line: &[u8]) -> Self {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return Self::Unreadable;
        };
        match value.get("format").and_then(Value::as_i64) {
            Some(FORMAT) => {}
            Some(format) if format > FORMAT => return Self::Newer,
            _ => return Self::Unreadable,
        }
        let Ok(head) = serde_json::from_value::<Head>(value) else {
            return Self::Unreadable;
        };
        match (ChatId::parse(&head.chat), ChatId::parse(&head.origin)) {
            (Some(chat), Some(origin)) => Self::Known(chat, origin, Box::new(head)),
            _ => Self::Unreadable,
        }
    }
}

impl Folder {
    pub fn at(path: PathBuf, chat: ChatId) -> Self {
        Self {
            chat,
            files: list(&path).ok(),
            path,
        }
    }

    /// Whether somebody deleted the chat.
    pub fn has_mark(&self) -> bool {
        let mut files = self.files.iter().flatten();
        files.any(|file| kind(&file.name) == Some(Kind::Mark))
    }

    /// The chat this one parted from (itself, when it did not), as one of its files says it.
    pub fn origin(&self) -> Option<ChatId> {
        let files = self.files.iter().flatten();
        let mut readable =
            files.filter(|file| file.len <= LARGEST && kind(&file.name) != Some(Kind::Unfinished));
        readable.find_map(|file| {
            let mut line = Vec::new();
            BufReader::new(File::open(self.path.join(&file.name)).ok()?)
                .take(LARGEST)
                .read_until(b'\n', &mut line)
                .ok()?;
            match First::read(&line) {
                First::Known(chat, origin, _) if chat == self.chat => Some(origin),
                _ => None,
            }
        })
    }

    /// Reads all of it, as a folder of the chat that parted from `origin`.
    pub fn read(&self, origin: ChatId, computer: &str) -> Held {
        let mut held = Held {
            chat: self.chat,
            path: self.path.clone(),
            closed: false,
            unread: false,
            logs: Vec::new(),
            marks: Vec::new(),
            cut_marks: Vec::new(),
            unfinished: Vec::new(),
            digests: BTreeMap::new(),
            left: Vec::new(),
        };
        let Some(files) = &self.files else {
            held.closed = true;
            held.unread = true;
            return held;
        };
        for file in files {
            let kind = kind(&file.name);
            let own = computer_of(file.name.trim_start_matches('.')) == Some(computer);
            if kind == Some(Kind::Unfinished) {
                held.unfinished.extend(own.then(|| file.name.clone()));
                continue;
            }
            let bytes = match read_file(&self.path.join(&file.name)) {
                Ok(bytes) => {
                    held.digests.insert(file.name.clone(), digest(&bytes));
                    Some(bytes)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                    held.leave(&file.name, "it is larger than a chat can be");
                    None
                }
                Err(_) => {
                    held.unread = true;
                    None
                }
            };
            let text = bytes.as_deref().unwrap_or_default();
            let mut lines = text.split_inclusive(|byte| *byte == b'\n');
            let first = First::read(lines.next().unwrap_or_default());
            if matches!(first, First::Newer) {
                held.closed = true;
                return held;
            }
            if kind == Some(Kind::Mark) {
                let named = computer_of(&file.name).is_some();
                match read_mark(text, self.chat, origin).filter(|_| named) {
                    Some(mark) => held.marks.push(mark),
                    None => {
                        held.cut_marks.push(file.name.clone());
                        held.leave(&file.name, "it says a chat was deleted, but not which yet");
                    }
                }
                continue;
            }
            let lines: Vec<&[u8]> = lines.collect();
            let mut log = Log {
                name: file.name.clone(),
                own,
                read: bytes.is_some(),
                whole: false,
                torn: !lines.is_empty(),
                about: None,
                events: Vec::new(),
                history: History::new(origin, []),
            };
            match first {
                First::Known(chat, from, head) if chat == self.chat && from == origin => {
                    if let Err(why) = log.take(*head, &lines, self.chat, origin) {
                        held.leave(&file.name, why);
                    }
                }
                First::Known(..) => held.leave(&file.name, "its first line is of another chat"),
                First::Unreadable | First::Newer => {}
            }
            held.logs.push(log);
        }
        held
    }
}

/// A chat's folder as it was read.
#[derive(Debug)]
pub struct Held {
    pub chat: ChatId,
    pub path: PathBuf,
    /// Of a newer version, or it cannot be listed: neither read nor written.
    pub closed: bool,
    /// Something in it could not be opened now.
    pub unread: bool,
    pub logs: Vec<Log>,
    pub marks: Vec<Mark>,
    /// Marks that have not come whole: somebody deleted the chat, and which others were kept is
    /// not known.
    pub cut_marks: Vec<String>,
    /// What a crash of this computer left.
    pub unfinished: Vec<String>,
    /// Of every file that was read.
    pub digests: BTreeMap<String, Digest>,
    /// The files that are left alone, in part or whole, and why.
    pub left: Vec<(String, &'static str)>,
}

impl Held {
    fn leave(&mut self, name: &str, why: &'static str) {
        self.left.push((name.to_owned(), why));
    }
}

/// A log as far as it can be read.
#[derive(Debug)]
pub struct Log {
    pub name: String,
    /// It carries this computer's name: its log, or what a sync client or a repair made of it.
    pub own: bool,
    /// Whether it could be opened.
    pub read: bool,
    /// Whether all of it is read, and it is what its first line says.
    pub whole: bool,
    /// Whether it has whole lines that are not read. One that is cut at the end is none.
    pub torn: bool,
    /// `None` when nothing in it counts: line 1 cannot be read or is another chat's, or the event
    /// that parts the chat from its origin has not come, so that it looks like that one.
    pub about: Option<About>,
    pub events: Vec<Event>,
    pub history: History,
}

impl Log {
    /// Takes what the lines after the first one say; an error when they contradict it, or it cannot
    /// be true.
    fn take(
        &mut self,
        head: Head,
        lines: &[&[u8]],
        chat: ChatId,
        origin: ChatId,
    ) -> Result<(), &'static str> {
        if !head.about.is_timed() {
            return Err("its first line has a time that cannot be");
        }
        let events: Vec<Event> = lines
            .iter()
            .take(head.events)
            .map_while(|line| Event::read(line))
            .collect();
        let all = events.len() == head.events;
        let history = History::new(origin, events.iter().map(|event| &event.said));
        let parted = history.depth(chat).is_some();
        if all && !parted {
            return Err("its events are another chat's than its first line says");
        }
        let unread = lines.get(events.len()..).unwrap_or_default();
        self.torn = unread.iter().any(|line| is_whole_line(line));
        if !parted {
            return Ok(());
        }
        self.whole = all && lines.len() == head.events;
        self.about = Some(head.about);
        self.events = events;
        self.history = history;
        if lines.len() > head.events {
            return Err("it has more lines than its first one says, which are not read");
        }
        Ok(())
    }
}

/// Whether a line of a log is all there: it has its end, or says something without.
fn is_whole_line(line: &[u8]) -> bool {
    line.ends_with(b"\n") || serde_json::from_slice::<IgnoredAny>(line).is_ok()
}

pub fn own_log(computer: &str) -> String {
    format!("{computer}.{LOG}")
}

pub fn own_mark(computer: &str) -> String {
    format!("{computer}.{MARK}")
}

/// Puts this computer's own log aside, for what it says may be nowhere else: lines that cannot be
/// read, or a chat that has no place of its own.
pub fn put_aside(folder: &Path, computer: &str) -> io::Result<()> {
    let names = std::iter::once(format!("{computer}.damaged.{LOG}"))
        .chain((2..).map(|count| format!("{computer}.damaged-{count}.{LOG}")));
    for name in names {
        let aside = folder.join(name);
        if !aside.exists() {
            return fs::rename(folder.join(own_log(computer)), aside);
        }
    }
    Ok(())
}

/// Writes one of this computer's own files whole: beside it first, under a name that nobody can
/// know before, then in its place. `before` is what the look read there (`None`: there was
/// none); another file that came meanwhile stays, and the next look reads it.
pub fn write(
    folder: &Path,
    computer: &str,
    name: &str,
    before: Option<&Digest>,
    text: &str,
) -> io::Result<()> {
    for folder in folder.parent().into_iter().chain([folder]) {
        if !real_folder(folder)? {
            fs::create_dir(folder)?;
        }
    }
    let target = folder.join(name);
    let mut beside = tempfile::Builder::new()
        .prefix(&format!(".{computer}-"))
        .suffix(&format!(".{UNFINISHED}"))
        .tempfile_in(folder)?;
    beside.write_all(text.as_bytes())?;
    beside.as_file().sync_all()?;
    still(&target, before)?;
    beside.persist(target)?;
    Ok(())
}

/// Removes a file, when it still is what the look read.
pub fn remove(folder: &Path, name: &str, before: Option<&Digest>) -> io::Result<()> {
    let path = folder.join(name);
    still(&path, before)?;
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

fn still(path: &Path, before: Option<&Digest>) -> io::Result<()> {
    let now = match fs::symlink_metadata(path) {
        Ok(there) if there.is_file() => Some(digest(&read_file(path)?)),
        Ok(_) => {
            return Err(io::Error::other(
                "a link or a folder is where a file belongs",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if now.as_ref() == before {
        Ok(())
    } else {
        Err(io::Error::other("a file changed while it was looked at"))
    }
}
