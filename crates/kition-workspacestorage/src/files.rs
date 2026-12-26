//! The files of a chat's folder: `<computer>.jsonl`, the chat as that computer has it, and
//! `<computer>.deleted`, the mark of a deletion. `crate::state` says who writes which.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kition_core::AppResult;
use kition_harness::events::EventBody;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::history::{ChatId, History, Mark, sorted_json};

/// The format of the files. A folder with a file of a newer one is not read and not written.
pub const FORMAT: i64 = 4;

const LOG: &str = "jsonl";
const MARK: &str = "deleted";
const UNFINISHED: &str = "tmp";

/// More than any first line, and little enough to read of every file at start.
const FIRST_LINE: u64 = 16 * 1024 * 1024;

/// Numbers above it are not exact in every reader of JSON.
const LAST_NUMBER: i64 = (1 << 53) - 1;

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
    pub extra_data: Value,
    pub created_at: i64,
    pub updated_at: i64,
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
        let number = |value: Value| {
            value
                .as_i64()
                .filter(|number| (0..=LAST_NUMBER).contains(number))
        };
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

/// A file as the folder lists it; one that is written again differs in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    len: u64,
    modified: Option<SystemTime>,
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

fn list(folder: &Path) -> io::Result<Vec<Listed>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // A name with a dot in front is a sync client's or the system's.
        if name.starts_with('.') || extension(&name).is_none() {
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

fn extension(name: &str) -> Option<&str> {
    let (_, extension) = name.rsplit_once('.')?;
    [LOG, MARK, UNFINISHED]
        .into_iter()
        .find(|known| *known == extension)
}

/// Line 1 of a log, or the whole of a mark.
#[derive(Deserialize)]
struct Head {
    chat: String,
    origin: String,
    /// How many lines follow: a log that is cut between two of them looks whole without it.
    #[serde(default)]
    events: usize,
    #[serde(default)]
    kept: Vec<String>,
    #[serde(flatten)]
    about: About,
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
        files.any(|file| extension(&file.name) == Some(MARK))
    }

    /// The chat this one parted from (itself, when it did not), as one of its files says it.
    pub fn origin(&self) -> Option<ChatId> {
        let files = self.files.iter().flatten();
        let mut readable = files.filter(|file| extension(&file.name) != Some(UNFINISHED));
        readable.find_map(|file| {
            let mut line = Vec::new();
            BufReader::new(File::open(self.path.join(&file.name)).ok()?)
                .take(FIRST_LINE)
                .read_until(b'\n', &mut line)
                .ok()?;
            match First::read(&line) {
                First::Known(chat, origin, _) if chat == self.chat => Some(origin),
                _ => None,
            }
        })
    }

    /// Reads all of it.
    pub fn read(&self, origin: ChatId, computer: &str) -> Held {
        let mut held = Held {
            chat: self.chat,
            path: self.path.clone(),
            closed: false,
            unread: false,
            logs: Vec::new(),
            marks: Vec::new(),
            cut_marks: Vec::new(),
            unfinished: None,
        };
        let Some(files) = &self.files else {
            held.closed = true;
            held.unread = true;
            return held;
        };
        for file in files {
            let own = file.name.starts_with(computer);
            let kind = extension(&file.name).unwrap_or_default();
            if kind == UNFINISHED {
                held.unfinished = held.unfinished.or(own.then(|| file.name.clone()));
                continue;
            }
            let bytes = match fs::read(self.path.join(&file.name)) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    held.unread = true;
                    None
                }
            };
            let text = bytes.as_deref().unwrap_or_default();
            let mut lines = text.split_inclusive(|byte| *byte == b'\n');
            let first = match First::read(lines.next().unwrap_or_default()) {
                First::Newer => {
                    held.closed = true;
                    return held;
                }
                First::Known(chat, from, head) if chat == self.chat && from == origin => Some(head),
                _ => None,
            };
            if kind == MARK {
                match first {
                    Some(head) => held.marks.push(Mark {
                        chat: self.chat,
                        kept: head
                            .kept
                            .iter()
                            .filter_map(|id| ChatId::parse(id))
                            .collect(),
                    }),
                    None => held.cut_marks.push(file.name.clone()),
                }
                continue;
            }
            let lines: Vec<&[u8]> = lines.collect();
            let events: Vec<Event> = match &first {
                Some(_) => lines.iter().map_while(|line| Event::read(line)).collect(),
                None => Vec::new(),
            };
            let said = first.as_ref().map(|head| head.events);
            held.logs.push(Log {
                name: file.name.clone(),
                own,
                read: bytes.is_some(),
                whole: said == Some(events.len()) && events.len() == lines.len(),
                lines: lines.len(),
                about: first.map(|head| head.about),
                history: History::new(origin, events.iter().map(|event| &event.said)),
                events,
            });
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
    pub unfinished: Option<String>,
}

/// A log as far as it can be read.
#[derive(Debug)]
pub struct Log {
    pub name: String,
    /// It carries this computer's name: its log, or what a sync client or a repair made of it.
    pub own: bool,
    /// Whether it could be opened.
    pub read: bool,
    /// Whether all of it is read.
    pub whole: bool,
    /// How many lines follow the first one, read or not.
    pub lines: usize,
    /// `None` when line 1 cannot be read: then nothing is known of it.
    pub about: Option<About>,
    pub events: Vec<Event>,
    pub history: History,
}

pub fn own_log(computer: &str) -> String {
    format!("{computer}.{LOG}")
}

pub fn own_mark(computer: &str) -> String {
    format!("{computer}.{MARK}")
}

/// Puts this computer's own log aside: it holds lines that cannot be read and may be the only
/// ones there are.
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

/// Writes one of this computer's own files whole: beside it first, then in its place.
pub fn write(folder: &Path, computer: &str, name: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let unfinished = folder.join(format!("{computer}.{UNFINISHED}"));
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&unfinished)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&unfinished, folder.join(name))
}

/// Removes one of this computer's own files.
pub fn remove(folder: &Path, name: &str) -> io::Result<()> {
    match fs::remove_file(folder.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}
