//! The chats of a workspace, kept in its folder, so that the folder brings them along: to another
//! computer through a sync client, to another place, or back after the database was lost.
//!
//! ```text
//! .kition/agents/<chat id>/<computer>.jsonl     the chat as this computer has it
//! .kition/agents/<chat id>/<computer>.deleted   the chat was deleted; no title, no text
//! ```
//!
//! # Several computers
//!
//! A computer writes and replaces only the files that carry its name, and removes no other but the
//! logs of a chat the person deletes on it. So whatever a sync client brings, in whatever order,
//! half or not at all, no file loses what somebody wrote. What a chat holds is worked out from all
//! its logs and this computer's rows ([`crate::history`]): events are the same when they say the
//! same; a history that goes on from another is the same chat; two that part are two chats, and
//! every computer gives the second one the same id. The person's own title and the pin have a time
//! each, and the later one counts.
//!
//! A computer writes its log only when no other whole log in the folder says the same, so one that
//! only read a chat leaves no copy behind. A log or a mark is written whole beside itself and then
//! renamed, when the file in its place still is the one that was read. No link is followed.
//!
//! # Files that are not whole
//!
//! A log that cannot be read whole counts as far as it can be read, and nobody removes it but the
//! computer that wrote it, with a chat that was deleted there. One that has not come to the event
//! that parts its chat from another looks like that other one, and does not count until it has.
//! What contradicts itself is left out: a first line of another chat, lines beyond the number the
//! first one says, a file larger than a chat can be. A mark counts word for word or not at all, and
//! until it can be read its folder is left as it is.
//!
//! # Deleting
//!
//! A mark covers every history that goes through its chat, unless it goes on into a chat the
//! person kept (`kept`). A computer that finds its chat covered empties the row, writes a mark of
//! its own and removes its log. What another computer had added meanwhile goes too: the person
//! deleted the chat. The computer the person deletes it on also removes the other computers' logs
//! in the chat's folder that it read whole and that its mark covers: theirs may never look again.
//!
//! # A running turn
//!
//! It goes on from the log it read when it began. So a look adds nothing to its chat before it has
//! ended ([`StateMirror::set_turns`]); then the two histories are one chat, or two that parted. The
//! chats that parted from it wait with it, for they get their ids together; only what the person
//! deleted is told meanwhile.
//!
//! # A look
//!
//! [`StateMirror::look`] does all of it: the database first, in one transaction for each chat,
//! then the logs, then the marks, then what is to go. Every step is worked out again from what is
//! there, so a crash between two of them leaves nothing that the next look does not finish. A look
//! runs at start, after a change, and every minute; folders and rows that did not change since the
//! last one are not read again. It first sees whether the folder still is the workspace that was
//! opened; when another one is at its path, or none, it does nothing.
//!
//! # The workspace, a move and a copy
//!
//! A row belongs to the workspace whose id the manifest (`.kition/workspace.json`) has, not to a
//! path. A copy of the folder carries the original's id, so the id alone cannot tell a copy from a
//! move. What tells them apart is the path the chats were last opened at:
//!
//! * A folder with the same id is still there: this one is a copy. It gets an id of its own, and
//!   its chats come from its own files, as on another computer.
//! * It is not: the workspace was moved, or its folder or one above it was renamed. Its rows
//!   follow it.
//!
//! A copy that is opened while the original's drive is away looks like a move and takes the rows.
//! The original, opened again, is then the copy, and reads its chats from its own files. That is
//! the harmless way round: taking a move for a copy would leave the chats that are in no file, and
//! would do so to everybody who renames a folder.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use kition_core::{AppError, AppResult, now_millis};
use kition_store::rows::{self, AgentSession};
use kition_store::{Db, chats as store, users};
use kition_workspace::{AssetStore, workspace_id_in};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Map, Value};

use crate::files::{self, About, Digest, Event, Folder, Held, Log, OwnTitle, Pinned, Session};
use crate::history::{self, ChatId, History, Mark};

/// Tables whose changes are mirrored into workspace files.
pub const MIRRORED_TABLES: [&str; 2] = ["agent_sessions", "agent_session_events"];

/// Where the chats are, relative to the workspace.
const AGENTS: &str = ".kition/agents";

/// Gives the rows at a path that have no workspace yet the one that is there.
const NAME_ROWS: &str = "UPDATE agent_sessions SET workspace_id = ?1 \
    WHERE workspace_root = ?2 AND COALESCE(workspace_id, '') = ''";

/// Keeps a row's chat from beginning a turn for as long as the answer lives; `None` while one runs.
type Turns = Box<dyn Fn(i64) -> Option<Box<dyn Any>> + Send + Sync>;

/// Keeps the chats of one workspace in its folder and in the database.
#[derive(Clone)]
pub struct StateMirror {
    pub(crate) db: Db,
    folder: PathBuf,
    workspace_id: String,
    /// The name this computer's files carry.
    computer: String,
    turns: Arc<OnceLock<Turns>>,
    seen: Arc<Mutex<Seen>>,
}

/// What the last look read, so that the next one reads only what changed.
#[derive(Default)]
struct Seen {
    folders: HashMap<ChatId, (Folder, ChatId)>,
    families: HashMap<ChatId, Family>,
    /// Of the earlier layout.
    numbered: HashMap<PathBuf, Row>,
    /// Those a look failed on, to say it once.
    failed: HashSet<ChatId>,
    /// The files that were left alone, and why; said once too.
    left: HashSet<(PathBuf, &'static str)>,
}

/// The chats of one origin: the one it began as and those that parted from it.
#[derive(Default, Clone, PartialEq)]
struct Family {
    folders: Vec<Folder>,
    rows: Vec<Row>,
}

impl Family {
    /// Whether the folders have a chat that has no row yet, or a deletion.
    fn brings_news(&self) -> bool {
        self.folders.iter().any(|folder| {
            let chat = folder.chat.to_string();
            let known = |row: &Row| row.session.chat_id == chat && row.session.deleted_at.is_none();
            folder.has_mark() || !self.rows.iter().any(known)
        })
    }
}

/// A chat's row, and how far its log goes.
#[derive(Clone, PartialEq)]
struct Row {
    session: AgentSession,
    last_event: Option<i64>,
}

/// The folders of one origin as a look read them.
struct Files {
    origin: ChatId,
    held: Vec<Held>,
    /// The deletions the folders and this computer's rows tell of.
    marks: BTreeSet<Mark>,
    /// Folders with a mark that has not come whole: their logs are left until it has.
    unsure: BTreeSet<ChatId>,
    /// This computer's marks, by the chat.
    mine: BTreeMap<ChatId, Mark>,
    /// The chats the person deleted on this computer.
    deleted_here: BTreeSet<ChatId>,
}

impl Files {
    fn folder(&self, chat: ChatId) -> Option<&Held> {
        self.held.iter().find(|folder| folder.chat == chat)
    }

    /// Whether a log may be written for the chat.
    fn open(&self, chat: ChatId) -> bool {
        !self.unsure.contains(&chat) && self.folder(chat).is_none_or(|folder| !folder.closed)
    }

    /// Whether the person deleted the chat of this history on this computer.
    fn is_deleted_here(&self, history: &History) -> bool {
        self.mine
            .values()
            .any(|mark| self.deleted_here.contains(&mark.chat) && mark.covers(history))
    }

    /// What a file held when it was read; `None` when it was not there.
    fn before(&self, chat: ChatId, name: &str) -> Option<&Digest> {
        self.folder(chat)?.digests.get(name)
    }
}

/// One history a look works with: a row's, or a log's.
struct Known {
    history: History,
    events: Vec<Event>,
    about: About,
    /// Whether the history is all there was: a cut log may go on into another chat than it seems.
    whole: bool,
}

/// The rows as a look leaves them.
#[derive(Default)]
struct Rows {
    settled: Vec<Settled>,
    /// Whether a chat waits for its turn to end; then nothing was done to any row.
    waits: bool,
    /// The chats that are added to begin no turn before the rows are written.
    held: Vec<Box<dyn Any>>,
}

/// One chat, as the look leaves it in its row.
struct Settled {
    chat: ChatId,
    history: History,
    events: Vec<Event>,
    about: About,
}

/// Where a chat's words are after a look at its folder.
enum Place {
    /// In this computer's log; whether it had to be written.
    Here { written: bool },
    /// In another computer's.
    There,
    /// Not in its folder as the chat is now: that cannot be written, or not yet.
    Nowhere,
}

impl StateMirror {
    /// The chats of the workspace in `assets`' folder. `computer` is the name of this computer's
    /// files (16 hex digits, `kition_desktop::instance::computer_name`).
    ///
    /// Decides which rows of the database are this workspace's (the module's comment says how).
    pub fn open(db: Db, assets: &AssetStore, computer: &str) -> AppResult<Self> {
        let folder = assets.workspace_dir().to_path_buf();
        let path = path_text(&folder);
        let mut workspace_id = assets.ensure_manifest()?.workspace_id;
        {
            let conn = db.conn()?;
            let elsewhere = text_rows(
                &conn,
                "SELECT DISTINCT workspace_root FROM agent_sessions \
                 WHERE workspace_id = ?1 AND COALESCE(workspace_root, '') NOT IN ('', ?2)",
                [&workspace_id, &path],
            )?;
            // Where the workspace was that chats still wait for ([`part_from_others`]).
            let waited = text_rows(
                &conn,
                "SELECT DISTINCT substr(workspace_root, length(?1) + 1) FROM agent_sessions \
                 WHERE substr(workspace_root, 1, length(?1)) = ?1",
                [&waiting_root(&workspace_id)],
            )?;
            let mut others = elsewhere.iter().chain(&waited).map(Path::new);
            let original = others.find(|other| {
                workspace_id_in(other).as_ref() == Some(&workspace_id)
                    && !same_folder(other, &folder)
            });
            if let Some(original) = original {
                tracing::info!(original = %original.display(), "a copy of a workspace gets its own id");
                workspace_id = assets.renew_manifest()?.workspace_id;
            } else {
                // Chats made just before it was moved have no workspace yet, only its path.
                for before in &elsewhere {
                    conn.execute(NAME_ROWS, [&workspace_id, before])?;
                }
                // The chats that it still waits for wait where it is now.
                conn.execute(
                    "UPDATE agent_sessions SET workspace_root = ?1 || ?2 \
                     WHERE substr(workspace_root, 1, length(?1)) = ?1",
                    [&waiting_root(&workspace_id), &path],
                )?;
            }
            conn.execute(
                "UPDATE agent_sessions SET workspace_root = ?2 \
                 WHERE workspace_id = ?1 AND workspace_root <> ?2",
                [&workspace_id, &path],
            )?;
            part_from_others(&conn, &folder, &path, &workspace_id)?;
        }
        Ok(Self {
            db,
            folder,
            workspace_id,
            computer: computer.to_owned(),
            turns: Arc::default(),
            seen: Arc::default(),
        })
    }

    /// Who runs the turns of the chats: `hold` keeps a row's chat from beginning one for as long
    /// as its answer lives, and answers `None` while one runs. The first call counts.
    pub fn set_turns(&self, hold: impl Fn(i64) -> Option<Box<dyn Any>> + Send + Sync + 'static) {
        let _ = self.turns.set(Box::new(hold));
    }

    /// The id of the workspace, after a copy got its own.
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    /// Brings the database and the folder up to date with each other, for every chat whose files
    /// or rows changed since the last look. A chat that fails is logged and tried again at the
    /// next look; the others go on.
    pub fn look(&self) -> AppResult<()> {
        self.look_at(false)
    }

    /// The part of a look that the first list of chats needs: those that have no row yet, and
    /// those that were deleted. It does not read the chats that are known.
    pub fn look_for_news(&self) -> AppResult<()> {
        self.look_at(true)
    }

    fn look_at(&self, only_news: bool) -> AppResult<()> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if workspace_id_in(&self.folder).as_ref() != Some(&self.workspace_id) {
            return Err(AppError::conflict(
                "the workspace that was opened is not in its place any more",
            ));
        }
        let mut conn = self.db.conn()?;
        self.name_rows(&conn)?;
        let (folders, numbered) = files::folders(&self.folder.join(AGENTS))?;
        if !folders.is_empty() {
            let tx = conn.transaction()?;
            take_waiting_rows(&tx, &folders, &path_text(&self.folder), &self.workspace_id)?;
            tx.commit()?;
        }
        let mut families: BTreeMap<ChatId, Family> = BTreeMap::new();
        let mut origins: HashMap<ChatId, ChatId> = HashMap::new();
        for row in self.rows(&conn)? {
            let Some(chat) = ChatId::parse(&row.session.chat_id) else {
                continue;
            };
            let origin = origin_of(&row.session, chat);
            origins.insert(chat, origin);
            families.entry(origin).or_default().rows.push(row);
        }
        for folder in folders {
            let known = seen.folders.remove(&folder.chat);
            // What the database knows of a chat, no file changes.
            let read = match (origins.get(&folder.chat), known) {
                (Some(origin), _) => Some(*origin),
                (None, Some((before, origin))) if before == folder => Some(origin),
                _ => folder.origin(),
            };
            if let Some(origin) = read {
                seen.folders.insert(folder.chat, (folder.clone(), origin));
            }
            let origin = read.unwrap_or(folder.chat);
            families.entry(origin).or_default().folders.push(folder);
        }
        for (origin, family) in families {
            if seen.families.get(&origin) == Some(&family) || (only_news && !family.brings_news()) {
                continue;
            }
            seen.families.remove(&origin);
            match self.settle(&mut conn, origin, &family.folders, &mut seen.left) {
                Ok(at_rest) => {
                    seen.failed.remove(&origin);
                    if at_rest {
                        seen.families.insert(origin, family);
                    }
                }
                Err(error) if seen.failed.insert(origin) => {
                    tracing::warn!(chat = %origin, %error, "a chat was not kept in the workspace");
                }
                Err(error) => {
                    tracing::debug!(chat = %origin, %error, "a chat was not kept in the workspace");
                }
            }
        }
        for path in numbered.into_iter().filter(|_| !only_news) {
            if let Err(error) = self.remove_numbered(&conn, &path, &mut seen.numbered) {
                tracing::debug!(path = %path.display(), %error, "an earlier version's chat stays");
            }
        }
        Ok(())
    }

    /// Gives the rows made at this path since the last look their workspace, and the rows of an
    /// earlier version a chat id. That one comes from the row's number and time of creation, so
    /// that two computers that have the same old chat agree.
    fn name_rows(&self, conn: &Connection) -> AppResult<()> {
        conn.execute(NAME_ROWS, [&self.workspace_id, &path_text(&self.folder)])?;
        conn.execute(
            "UPDATE agent_sessions SET chat_id = printf('%016x%016x', COALESCE(created_at, 0), id) \
             WHERE workspace_id = ?1 AND COALESCE(chat_id, '') = ''",
            [&self.workspace_id],
        )?;
        Ok(())
    }

    fn sessions(&self, conn: &Connection) -> AppResult<Vec<AgentSession>> {
        Ok(rows::select(
            conn,
            "workspace_id = ?1",
            &[SqlValue::Text(self.workspace_id.clone())],
            "id ASC",
        )?)
    }

    fn rows(&self, conn: &Connection) -> AppResult<Vec<Row>> {
        let last = store::last_events(conn, &self.workspace_id)?;
        let sessions = self.sessions(conn)?.into_iter();
        Ok(sessions
            .map(|session| Row {
                last_event: last.get(&session.id).copied(),
                session,
            })
            .collect())
    }

    /// One look at the chats of `origin`. Whether all their files could be read and are as they
    /// were: then the next look need not read them again.
    fn settle(
        &self,
        conn: &mut Connection,
        origin: ChatId,
        folders: &[Folder],
        left: &mut HashSet<(PathBuf, &'static str)>,
    ) -> AppResult<bool> {
        let held: Vec<Held> = folders
            .iter()
            .map(|folder| folder.read(origin, &self.computer))
            .collect();
        for folder in &held {
            for (name, why) in &folder.left {
                let path = folder.path.join(name);
                if left.insert((path.clone(), *why)) {
                    tracing::warn!(path = %path.display(), why, "a file of a chat is left alone");
                }
            }
        }
        // Nobody else may add an event between the reading of a row's log and what is added to it.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut marks: BTreeSet<Mark> = held
            .iter()
            .filter(|folder| !folder.closed)
            .flat_map(|folder| folder.marks.iter().cloned())
            .collect();
        let mut mine: BTreeMap<ChatId, Mark> = BTreeMap::new();
        let mut deleted_here = BTreeSet::new();
        let mut untold = Vec::new();
        let mut live = Vec::new();
        let sessions = rows::select::<AgentSession>(
            &tx,
            &format!("workspace_id = ?1 AND {} = ?2", store::ORIGIN),
            &[
                SqlValue::Text(self.workspace_id.clone()),
                SqlValue::Text(origin.to_string()),
            ],
            "id ASC",
        )?;
        for session in sessions {
            let Some(chat) = ChatId::parse(&session.chat_id) else {
                continue;
            };
            if session.deleted_at.is_none() {
                live.push((chat, session));
                continue;
            }
            // `null` is a chat this computer had nothing of.
            let Ok(kept) = serde_json::from_str::<Option<Vec<String>>>(&session.kept_chats) else {
                untold.push(chat);
                continue;
            };
            let mark = Mark {
                chat,
                kept: ids(kept.iter().flatten()),
            };
            marks.insert(mark.clone());
            if kept.is_some() || held.iter().any(|folder| folder.chat == chat) {
                mine.entry(chat).or_insert(mark);
                deleted_here.extend(session.deleted_here.then_some(chat));
            }
        }
        // An earlier version kept nothing about a deletion. Nobody else is told of it: they may have
        // gone on with the chat. And what is still here, the person kept.
        let here: BTreeSet<ChatId> = live.iter().map(|(chat, _)| *chat).collect();
        marks.extend(untold.into_iter().map(|chat| Mark {
            chat,
            kept: here.clone(),
        }));
        let deleted = mine.clone();

        // This computer's own mark is written again from its row, when it has one.
        let own_mark = files::own_mark(&self.computer);
        let unsure: BTreeSet<ChatId> = held
            .iter()
            .filter(|folder| {
                let mut cut = folder.cut_marks.iter();
                cut.any(|name| *name != own_mark || !mine.contains_key(&folder.chat))
            })
            .map(|folder| folder.chat)
            .collect();
        let mut given: BTreeSet<ChatId> = held.iter().map(|folder| folder.chat).collect();
        given.extend(marks.iter().flat_map(|mark| mark.kept.iter()));
        given.extend(marks.iter().map(|mark| mark.chat));
        let mut known: Vec<Known> = Vec::new();
        let mut open: Vec<(usize, ChatId, AgentSession)> = Vec::new();
        for (chat, session) in live {
            let events = logged(&tx, session.id)?;
            let history = History::new(origin, events.iter().map(|event| &event.said));
            if let Some(mark) = covering(&marks, &history) {
                tx.execute(
                    "UPDATE agent_sessions SET chat_id = ?2, origin_id = ?3 WHERE id = ?1",
                    params![
                        session.id,
                        mark.chat.to_string(),
                        second_of(mark.chat, origin)
                    ],
                )?;
                let kept: Vec<String> = mark.kept.iter().map(ChatId::to_string).collect();
                store::empty(
                    &tx,
                    session.id,
                    &Value::from(kept).to_string(),
                    false,
                    now_millis(),
                )?;
                mine.entry(mark.chat).or_insert_with(|| mark.clone());
                continue;
            }
            given.insert(chat);
            open.push((known.len(), chat, session.clone()));
            known.push(Known {
                history,
                events,
                about: about(&session),
                whole: true,
            });
        }
        for folder in held
            .iter()
            .filter(|folder| !folder.closed && !unsure.contains(&folder.chat))
        {
            for log in &folder.logs {
                let Some(about) = &log.about else { continue };
                if covering(&marks, &log.history).is_none() {
                    known.push(Known {
                        history: log.history.clone(),
                        events: log.events.clone(),
                        about: about.clone(),
                        whole: log.whole,
                    });
                }
            }
        }
        let rows = self.settle_rows(&tx, origin, &known, open, &given)?;
        if rows.waits {
            tx.rollback()?;
            let files = Files {
                origin,
                held,
                marks: deleted.values().cloned().collect(),
                unsure,
                mine: deleted,
                deleted_here,
            };
            self.settle_files(&files, &[])?;
            return Ok(false);
        }
        tx.commit()?;
        drop(rows.held);
        let files = Files {
            origin,
            held,
            marks,
            unsure,
            mine,
            deleted_here,
        };
        let changed = self.settle_files(&files, &rows.settled)?;
        let all_read = files.unsure.is_empty() && files.held.iter().all(|folder| !folder.unread);
        Ok(all_read && !changed)
    }

    /// Brings the rows up to what is known of the chats, and makes those that are missing.
    fn settle_rows(
        &self,
        conn: &Connection,
        origin: ChatId,
        known: &[Known],
        mut open: Vec<(usize, ChatId, AgentSession)>,
        given: &BTreeSet<ChatId>,
    ) -> AppResult<Rows> {
        let histories: Vec<History> = known.iter().map(|known| known.history.clone()).collect();
        let chats = history::chats(&histories, given);
        // A row goes with the chat it begins, the one it is named by before another; the row with
        // the longest log chooses first.
        open.sort_by_key(|(place, _, session)| {
            let events = known.get(*place).map(|known| known.history.events());
            (std::cmp::Reverse(events), session.id)
        });
        let mut row_of: BTreeMap<ChatId, (usize, AgentSession)> = BTreeMap::new();
        for (place, chat, session) in open {
            let free = |candidate: &&history::Chat| {
                candidate.parts.contains(&place) && !row_of.contains_key(&candidate.id)
            };
            let chosen = chats
                .iter()
                .filter(free)
                .min_by_key(|candidate| (candidate.id != chat, candidate.id));
            match chosen.map(|chosen| chosen.id) {
                Some(id) => {
                    row_of.insert(id, (place, session));
                }
                None => tracing::debug!(chat = %chat, "two rows of one chat"),
            }
        }
        let events_of = |place: usize| -> &[Event] {
            let known = known.get(place).map(|known| known.events.as_slice());
            known.unwrap_or_default()
        };
        let mut done = Rows::default();
        for chat in &chats {
            let Some((place, session)) = row_of.get(&chat.id) else {
                continue;
            };
            if events_of(chat.whole).len() > events_of(*place).len() {
                match self.turns.get().map(|hold| hold(session.id)) {
                    Some(None) => {
                        return Ok(Rows {
                            waits: true,
                            ..Rows::default()
                        });
                    }
                    held => done.held.extend(held.flatten()),
                }
            }
        }
        let user_id = users::find_local_user(conn)?.map_or(1, |user| user.id);
        let mut made = Vec::new();
        for chat in &chats {
            let Some(whole) = known.get(chat.whole) else {
                continue;
            };
            let about = said_of(known, chat);
            let Some((place, session)) = row_of.remove(&chat.id) else {
                made.push((about, chat, whole));
                continue;
            };
            let mut events = events_of(place).to_vec();
            let missing = whole.events.get(events.len()..).unwrap_or_default();
            events.extend(append(conn, session.id, missing)?);
            let mut row = with_about(&session, &about);
            row.chat_id = chat.id.to_string();
            row.origin_id = second_of(chat.id, origin);
            if row != session {
                update(conn, &row)?;
            }
            done.settled.push(Settled {
                chat: chat.id,
                history: whole.history.clone(),
                events,
                about,
            });
        }
        // New rows count up as the chats were made.
        made.sort_by_key(|(about, chat, _)| (about.session.created_at, chat.id));
        for (about, chat, whole) in made {
            let row = AgentSession {
                user_id,
                workspace_root: path_text(&self.folder),
                workspace_id: self.workspace_id.clone(),
                chat_id: chat.id.to_string(),
                origin_id: second_of(chat.id, origin),
                ..with_about(&AgentSession::default(), &about)
            };
            let id = rows::insert(conn, &row)?;
            done.settled.push(Settled {
                chat: chat.id,
                history: whole.history.clone(),
                events: append(conn, id, &whole.events)?,
                about,
            });
        }
        // A chat that parted is written before the log it was in is written over.
        done.settled.sort_by_key(|settled| {
            let depth = settled.history.depth(settled.chat);
            (std::cmp::Reverse(depth), settled.chat)
        });
        Ok(done)
    }

    /// Writes this computer's logs, then its marks, then removes what is to go. Whether anything
    /// changed.
    fn settle_files(&self, files: &Files, settled: &[Settled]) -> AppResult<bool> {
        let own_log = files::own_log(&self.computer);
        let mut changed = false;
        let mut current = BTreeSet::new();
        // The chats that have all their words in their own folder.
        let mut placed = BTreeSet::new();
        for chat in settled {
            let place = self.write_log(files, chat, settled, &placed)?;
            if let Place::Here { written } = place {
                changed |= written;
                current.insert(chat.chat);
            }
            if !matches!(place, Place::Nowhere) {
                placed.insert(chat.chat);
            }
        }
        let own_mark = files::own_mark(&self.computer);
        for (chat, mark) in &files.mine {
            if files.folder(*chat).is_some_and(|folder| folder.closed) {
                continue;
            }
            let text = files::mark_text(files.origin, mark);
            changed |= self.write(*chat, &own_mark, files.before(*chat, &own_mark), &text)?;
        }
        for folder in files.held.iter().filter(|folder| !folder.closed) {
            let new = current.contains(&folder.chat).then_some(&own_log);
            // Who deleted the chat clears its folder of everybody's words; the others answer for
            // their own.
            let deleting = Some(&folder.chat)
                .filter(|chat| files.deleted_here.contains(chat))
                .and_then(|chat| files.mine.get(chat));
            let old = |log: &&Log| Some(&log.name) != new;
            let mut gone = folder.unfinished.len();
            for name in &folder.unfinished {
                std::fs::remove_file(folder.path.join(name))?;
            }
            for log in folder.logs.iter().filter(old) {
                let goes = match (log.whole, log.own) {
                    (true, true) => {
                        covering(&files.marks, &log.history).is_some()
                            || has_moved(folder.chat, log, settled, &placed)
                    }
                    (true, false) => deleting.is_some_and(|mark| mark.covers(&log.history)),
                    // This computer wrote it from its rows, and what the person kept is in one. Nobody
                    // knows what else another computer's says, or whole lines that cannot be read.
                    (false, true) if log.read && !log.torn => match log.about {
                        Some(_) => files.is_deleted_here(&log.history),
                        None => deleting.is_some(),
                    },
                    (false, _) => false,
                };
                if goes {
                    files::remove(&folder.path, &log.name, folder.digests.get(&log.name))?;
                    gone += 1;
                }
            }
            if gone > 0 {
                changed = true;
                // Only an empty one goes; the others' files stay in theirs.
                let _ = std::fs::remove_dir(&folder.path);
            }
        }
        Ok(changed)
    }

    fn path_of(&self, chat: ChatId) -> PathBuf {
        self.folder.join(AGENTS).join(chat.to_string())
    }

    /// Writes one of this computer's files, unless it says so already. Whether it did. `before` is
    /// what was read of it.
    fn write(
        &self,
        chat: ChatId,
        name: &str,
        before: Option<&Digest>,
        text: &str,
    ) -> AppResult<bool> {
        if before == Some(&files::digest(text.as_bytes())) {
            return Ok(false);
        }
        files::write(&self.path_of(chat), &self.computer, name, before, text)?;
        Ok(true)
    }

    /// Writes this computer's log of a chat, unless another computer's says all of it. `placed` are
    /// the chats of `settled` that were written before it.
    fn write_log(
        &self,
        files: &Files,
        chat: &Settled,
        settled: &[Settled],
        placed: &BTreeSet<ChatId>,
    ) -> AppResult<Place> {
        if !writes(chat) || !files.open(chat.chat) {
            return Ok(Place::Nowhere);
        }
        let name = files::own_log(&self.computer);
        let mut before = files.before(chat.chat, &name);
        let mut aside = None;
        if let Some(folder) = files.folder(chat.chat) {
            let own = folder.logs.iter().find(|log| log.name == name);
            // One that cannot be opened now is looked at again before it is written over.
            if own.is_some_and(|log| !log.read) {
                return Ok(Place::Nowhere);
            }
            // It is of another chat, or is cut.
            let wrong = own.filter(|log| !log.whole || !log.history.begins(&chat.history));
            let about = chat.about.text();
            let said_by_another = folder.logs.iter().any(|log| {
                !log.own
                    && log.whole
                    && log.about.as_ref().is_some_and(|log| log.text() == about)
                    && log.history == chat.history
            });
            if said_by_another && wrong.is_none() {
                return Ok(Place::There);
            }
            aside = wrong
                .filter(|log| {
                    log.torn
                        || (!log.history.begins(&chat.history)
                            && covering(&files.marks, &log.history).is_none()
                            && !is_placed(log, settled, placed))
                })
                .map(|_| &folder.path);
        }
        let text = files::log_text(chat.chat, files.origin, &chat.about, &chat.events);
        if u64::try_from(text.len()).is_ok_and(|len| len > files::LARGEST) {
            tracing::warn!(chat = %chat.chat, "a chat grew too large to be kept in the workspace");
            return Ok(Place::Nowhere);
        }
        if let Some(folder) = aside {
            files::put_aside(folder, &self.computer)?;
            before = None;
        }
        let written = self.write(chat.chat, &name, before, &text)?;
        Ok(Place::Here { written })
    }

    /// Removes the folder an earlier version kept a chat in (`<number>/`, one log for every
    /// computer), once the database holds all of it and the chat's own folder says it. Any other
    /// one stays, a deleted chat's too: another computer may have gone on with it.
    fn remove_numbered(
        &self,
        conn: &Connection,
        folder: &Path,
        seen: &mut HashMap<PathBuf, Row>,
    ) -> AppResult<()> {
        let number = folder
            .file_name()
            .and_then(|name| name.to_str()?.parse().ok());
        let Some(session) = number
            .map(|number: i64| rows::find::<AgentSession>(conn, number))
            .transpose()?
            .flatten()
            .filter(|session| session.workspace_id == self.workspace_id)
        else {
            return Ok(());
        };
        let row = Row {
            last_event: store::last_event(conn, session.id)?,
            session,
        };
        if seen.get(folder) == Some(&row) {
            return Ok(());
        }
        if let Some(read) = self.holds_numbered(conn, folder, &row.session)? {
            for (name, digest) in &read {
                files::remove(folder, name, Some(digest))?;
            }
            std::fs::remove_dir(folder)?;
        }
        seen.insert(folder.to_path_buf(), row);
        Ok(())
    }

    /// The files of the folder, all read, when the database holds what they say.
    fn holds_numbered(
        &self,
        conn: &Connection,
        folder: &Path,
        session: &AgentSession,
    ) -> AppResult<Option<Vec<(String, Digest)>>> {
        let (mut about, mut log) = (Vec::new(), Vec::new());
        let mut read = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !["session.json", "session-events.jsonl", ".DS_Store"].contains(&name.as_str()) {
                return Ok(None);
            }
            let bytes = files::read_file(&entry.path())?;
            let digest = files::digest(&bytes);
            match name.as_str() {
                "session.json" => about = bytes,
                "session-events.jsonl" => log = bytes,
                _ => {}
            }
            read.push((name, digest));
        }
        // It goes last: what is left after a crash is still known by it.
        read.sort_by_key(|(name, _)| name == "session.json");
        let about: Value = serde_json::from_slice(&about)?;
        let kept = |name: &str| about.pointer(name).and_then(Value::as_i64);
        if kept("/schema_version") != Some(3)
            || kept("/session/id") != Some(session.id)
            || kept("/session/created_at") != Some(session.created_at)
            || session.deleted_at.is_some()
        {
            return Ok(None);
        }
        let Some(chat) = ChatId::parse(&session.chat_id) else {
            return Ok(None);
        };
        let mut events = Vec::new();
        for line in log
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            let mut event: Map<String, Value> = serde_json::from_slice(line)?;
            event.remove("seq");
            event.remove("at");
            events.push(event);
        }
        let origin = origin_of(session, chat);
        let old = History::new(origin, &events);
        let rows = logged(conn, session.id)?;
        let here = History::new(origin, rows.iter().map(|event| &event.said));
        let new = Folder::at(self.path_of(chat), chat).read(origin, &self.computer);
        let mut whole = new.logs.iter().filter(|log| log.whole);
        let told = events.is_empty() || whole.any(|log| old.begins(&log.history));
        Ok((old.begins(&here) && told).then_some(read))
    }
}

/// Parts the rows of another workspace that were opened at this path before from this one's.
///
/// The manifest may have got another id in place, though: a damaged one is made anew, and one
/// that another folder of this computer syncs with is a copy's there. Then the folder still holds
/// the chats, and none has the new id yet.
fn part_from_others(
    conn: &Connection,
    folder: &Path,
    path: &str,
    workspace_id: &str,
) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    let here: Vec<AgentSession> = rows::select(
        &tx,
        "workspace_root = ?1 AND COALESCE(workspace_id, '') <> ''",
        &[SqlValue::Text(path.to_owned())],
        "id ASC",
    )?;
    if here.iter().all(|row| row.workspace_id == workspace_id) {
        return Ok(());
    }
    if !here.iter().any(|row| row.workspace_id == workspace_id) {
        // A folder identifies only its own chat. When several earlier workspaces have
        // that chat, let the files speak for it instead of choosing one of the rows.
        let mut candidates: HashMap<ChatId, Vec<i64>> = HashMap::new();
        for row in &here {
            if let Some(chat) = ChatId::parse(&row.chat_id) {
                candidates.entry(chat).or_default().push(row.id);
            }
        }
        let folders = files::folders(&folder.join(AGENTS));
        // Keep each candidate off the path until its folder arrives. Only this
        // manifest can claim it, and its old workspace can still take it back. The path
        // tells a copy of the workspace from the one that waits.
        for ids in candidates.values() {
            if let [id] = ids.as_slice() {
                tx.execute(
                    "UPDATE agent_sessions SET workspace_root = ?2 WHERE id = ?1",
                    params![id, waiting_root(workspace_id) + path],
                )?;
            }
        }
        match folders {
            Ok((folders, _)) => take_waiting_rows(&tx, &folders, path, workspace_id)?,
            Err(error) => {
                tracing::warn!(%error, "the workspace's chats could not be listed");
            }
        }
    }
    // The rest wait until their own workspace is opened again.
    tx.execute(
        "UPDATE agent_sessions SET workspace_root = 'workspace:' || workspace_id \
         WHERE workspace_root = ?1 AND COALESCE(workspace_id, '') NOT IN ('', ?2)",
        [path, workspace_id],
    )?;
    tx.commit()?;
    Ok(())
}

/// What stands before the path of the workspace `workspace_id` in the rows that wait for the folders
/// of their chats there.
fn waiting_root(workspace_id: &str) -> String {
    format!("workspace:{workspace_id}:")
}

/// Find a chat's row before reading its logs, even if its folder came after the
/// manifest. A chat that already has a row here keeps it.
fn take_waiting_rows(
    conn: &Connection,
    folders: &[Folder],
    path: &str,
    workspace_id: &str,
) -> AppResult<()> {
    let waiting = conn
        .prepare(
            "SELECT chat_id, MIN(id) FROM agent_sessions \
             WHERE substr(workspace_root, 1, length(?2)) = ?2 AND workspace_id <> ?1 \
               AND chat_id NOT IN (SELECT chat_id FROM agent_sessions \
                 WHERE workspace_id = ?1 AND chat_id IS NOT NULL) \
             GROUP BY chat_id HAVING COUNT(*) = 1",
        )?
        .query_map([workspace_id, &waiting_root(workspace_id)], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<HashMap<String, i64>, _>>()?;
    if waiting.is_empty() {
        return Ok(());
    }
    for folder in folders {
        if let Some(id) = waiting.get(&folder.chat.to_string()) {
            conn.execute(
                "UPDATE agent_sessions SET workspace_root = ?1, workspace_id = ?2 WHERE id = ?3",
                params![path, workspace_id, id],
            )?;
        }
    }
    Ok(())
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether two paths lead to one folder: a link, or another spelling.
fn same_folder(one: &Path, other: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(one), Ok(other)) = (one.metadata(), other.metadata()) {
            return (one.dev(), one.ino()) == (other.dev(), other.ino());
        }
    }
    matches!((one.canonicalize(), other.canonicalize()), (Ok(one), Ok(other)) if one == other)
}

fn text_rows<const N: usize>(
    conn: &Connection,
    sql: &str,
    params: [&String; N],
) -> AppResult<Vec<String>> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params), |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn ids<'a>(texts: impl Iterator<Item = &'a String>) -> BTreeSet<ChatId> {
    texts.filter_map(|text| ChatId::parse(text)).collect()
}

/// The chat a row's chat began as.
fn origin_of(session: &AgentSession, chat: ChatId) -> ChatId {
    ChatId::parse(&session.origin_id).unwrap_or(chat)
}

/// `origin` as a row keeps it: nothing for a chat that did not part from another.
fn second_of(chat: ChatId, origin: ChatId) -> String {
    if chat == origin {
        String::new()
    } else {
        origin.to_string()
    }
}

/// The mark that says the chat of this history was deleted; of several the one that covers most.
fn covering<'a>(marks: &'a BTreeSet<Mark>, history: &History) -> Option<&'a Mark> {
    marks
        .iter()
        .filter(|mark| mark.covers(history))
        .min_by_key(|mark| history.depth(mark.chat))
}

/// The chats that begin with what the log says.
fn chats_of<'a>(log: &'a Log, settled: &'a [Settled]) -> impl Iterator<Item = &'a Settled> {
    let chats = settled.iter();
    chats.filter(move |chat| log.history.begins(&chat.history))
}

/// Whether every chat that begins with what the log says has all its words in its own folder.
fn is_placed(log: &Log, settled: &[Settled], placed: &BTreeSet<ChatId>) -> bool {
    chats_of(log, settled).next().is_some()
        && chats_of(log, settled).all(|chat| placed.contains(&chat.chat))
}

/// Whether a whole log of this computer in the folder of `folder` is of a chat that has another
/// one now, and is in it.
fn has_moved(folder: ChatId, log: &Log, settled: &[Settled], placed: &BTreeSet<ChatId>) -> bool {
    is_placed(log, settled, placed) && chats_of(log, settled).all(|chat| chat.chat != folder)
}

/// Whether there is anything to keep of a chat in the folder yet.
fn writes(chat: &Settled) -> bool {
    !chat.events.is_empty()
        || chat.about.own_title.at > 0
        || chat.about.pinned.at > 0
        || !chat.about.session.agent_session_id.is_empty()
}

fn about(session: &AgentSession) -> About {
    About {
        session: Session {
            title: session.title.clone(),
            agent: session.agent.clone(),
            agent_session_id: session.agent_session_id.clone(),
            model_id: session.model_id.clone(),
            active_document_path: session.active_document_path.clone(),
            extra_data: session.extra_data.clone(),
            created_at: session.created_at,
            updated_at: session.updated_at,
        },
        own_title: OwnTitle {
            at: session.own_title_at,
            text: session.own_title.clone(),
        },
        pinned: Pinned {
            at: session.pinned_at,
            on: session.pinned,
        },
    }
}

fn with_about(row: &AgentSession, about: &About) -> AgentSession {
    let (session, own_title, pinned) = (&about.session, &about.own_title, &about.pinned);
    AgentSession {
        title: session.title.clone(),
        agent: session.agent.clone(),
        agent_session_id: session.agent_session_id.clone(),
        model_id: session.model_id.clone(),
        active_document_path: session.active_document_path.clone(),
        extra_data: session.extra_data.clone(),
        created_at: session.created_at,
        updated_at: session.updated_at,
        own_title: own_title.text.clone(),
        own_title_at: own_title.at,
        pinned: pinned.on,
        pinned_at: pinned.at,
        ..row.clone()
    }
}

/// What is known of a chat besides its events: the title and the pin given last, by anybody who
/// had the chat or its beginning, and the rest from the one who has most of it, or changed it last.
/// The beginning of a cut log is not enough to give its names to a chat that goes on from there.
fn said_of(known: &[Known], chat: &history::Chat) -> About {
    let parts = || {
        chat.parts
            .iter()
            .filter_map(|place| known.get(*place).map(|part| (*place, part)))
            .filter(|(place, part)| part.whole || *place == chat.whole)
            .map(|(_, part)| part)
    };
    About {
        session: parts()
            .max_by_key(|part| {
                let session = &part.about.session;
                (part.history.events(), session.updated_at, part.about.text())
            })
            .map(|part| part.about.session.clone())
            .unwrap_or_default(),
        own_title: parts()
            .map(|part| part.about.own_title.clone())
            .max()
            .unwrap_or_default(),
        pinned: parts()
            .map(|part| part.about.pinned.clone())
            .max()
            .unwrap_or_default(),
    }
}

/// A row's events as the workspace keeps them, in order.
fn logged(conn: &Connection, session_id: i64) -> AppResult<Vec<Event>> {
    let mut statement = conn.prepare(
        "SELECT seq, created_at, body FROM agent_session_events WHERE session_key = ?1 ORDER BY seq",
    )?;
    let rows = statement
        .query_map([store::log_key(session_id)], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut events = Vec::with_capacity(rows.len());
    for (seq, at, body) in rows {
        events.extend(Event::exported(seq, at, &body)?);
    }
    Ok(events)
}

/// Adds events to a row's log, numbered on from its last one without a hole (who reads the log
/// waits for a number that is missing), and returns them so.
fn append(conn: &Connection, session_id: i64, events: &[Event]) -> AppResult<Vec<Event>> {
    let next = store::last_event(conn, session_id)?.map_or(0, |last| last + 1);
    let mut added = Vec::with_capacity(events.len());
    for (seq, event) in (next..).zip(events) {
        let event = Event {
            seq,
            ..event.clone()
        };
        conn.execute(
            "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                store::log_key(session_id),
                event.seq,
                event.kind(),
                Value::Object(event.said.clone()).to_string(),
                event.at
            ],
        )?;
        added.push(event);
    }
    Ok(added)
}

fn update(conn: &Connection, row: &AgentSession) -> AppResult<()> {
    let extra_data = Some(&row.extra_data).filter(|data| !data.is_null());
    conn.execute(
        "UPDATE agent_sessions SET title = ?2, agent = ?3, agent_session_id = ?4, model_id = ?5, \
         active_document_path = ?6, extra_data = ?7, created_at = ?8, updated_at = ?9, own_title = ?10, \
         own_title_at = ?11, pinned = ?12, pinned_at = ?13, chat_id = ?14, origin_id = ?15 WHERE id = ?1",
        params![
            row.id,
            row.title,
            row.agent,
            row.agent_session_id,
            row.model_id,
            row.active_document_path,
            extra_data.map(Value::to_string),
            row.created_at,
            row.updated_at,
            row.own_title,
            row.own_title_at,
            row.pinned,
            row.pinned_at,
            row.chat_id,
            row.origin_id,
        ],
    )?;
    Ok(())
}
