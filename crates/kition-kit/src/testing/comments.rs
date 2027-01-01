// Copied from kition-sdk crates/kition-kit/src/testing/comments.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! [`check_comments`]: the seven comment commands as an agent runs them, in every kit alike
//! (KitCommon CM-C2a, CM-C4, CM-C5, CM-C12, CM-C13).

use serde_json::{Map, Value, json};

use crate::comments::{COMMENT, Role, THREAD};
use crate::kdm::comment::{COMMENT_THREAD_TYPE, COMMENT_TYPE, is_comment_type};

/// Who runs a command in [`check_comments`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentCaller {
    /// An agent, as Kition's tools run its steps: its times are seconds.
    Agent,
    /// The person the document is open for, through the kit's own editor: another author than the
    /// agent, and the engine's own units.
    Person,
}

/// A command that was refused, as its caller gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentRefusal {
    /// Its code: `invalid-params`, `not-found`, `read-only`.
    pub code: String,
    /// Every word the caller reads.
    pub words: String,
}

/// The codes a comment command's refusal begins with (`read-only: …`).
const CODES: [&str; 5] = ["invalid-params", "invalid-value", "not-found", "read-only", "conflict"];

impl CommentRefusal {
    /// The refusal that says `words`: with the code they begin with (`read-only: …`), else `code`,
    /// the one it was answered with.
    pub fn new(words: impl Into<String>, code: &str) -> Self {
        let words = words.into();
        let named = words.split_once(": ").and_then(|(code, _)| CODES.into_iter().find(|known| *known == code));
        Self { code: named.unwrap_or(code).to_owned(), words }
    }
}

impl std::fmt::Display for CommentRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.words)
    }
}

/// How what an anchor is on goes from the document.
#[derive(Clone, Debug)]
pub enum Orphan {
    /// These commands of an agent delete it, in order: the thread is then `orphaned` (CM-C4). A page,
    /// a row or a cell that is deleted takes no comment with it.
    After(Vec<(String, Value)>),
    /// Nothing a comment can be on is ever removed (a point of an image that has one size).
    Never {
        /// Why.
        why: &'static str,
        /// The commands of an agent that delete what is there (the layer under the point), in order:
        /// the thread is then where it was.
        after: Vec<(String, Value)>,
    },
}

/// A place in the document, as each side writes it.
#[derive(Clone, Debug)]
pub struct CommentPlace {
    /// The anchor as an agent writes it, its times in seconds.
    pub anchor: Value,
    /// The anchor `comment.list` gives an agent for it, whole: what the kit fills in (a quote, a
    /// label) too.
    pub listed: Value,
    /// The anchor as the kit's own editor sends it, where that is another form (ticks for seconds, a
    /// number for a typed id). `None`: the same.
    pub editor: Option<Value>,
    /// The members of `listed` that are the same after a save and an open, where the file numbers its
    /// objects anew (a time, a cell, a quote). `None`: all.
    pub reopened: Option<Value>,
}

impl CommentPlace {
    /// A place every side writes and reads alike.
    pub fn new(anchor: Value) -> Self {
        Self { listed: anchor.clone(), anchor, editor: None, reopened: None }
    }

    /// The anchor as the kit's editor sends it.
    pub fn for_editor(&self) -> Value {
        self.editor.clone().unwrap_or_else(|| self.anchor.clone())
    }
}

/// Where [`check_comments`] puts its threads in the document.
#[derive(Clone, Debug)]
pub struct CommentPlaces {
    /// A place. A kit with times takes one that is no whole second (1.5).
    pub anchor: CommentPlace,
    /// Another place, which `comment.move` gives the thread.
    pub elsewhere: CommentPlace,
    /// How what `anchor` is on goes.
    pub orphan: Orphan,
}

/// What [`CommentKit::select`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selected {
    /// What the anchor is on is selected.
    Yes,
    /// The kit has no selection a comment could go to: why.
    Never(&'static str),
}

/// A document of a kit, as [`check_comments`] drives it.
pub trait CommentKit {
    /// The places of this document, made first where it has none.
    fn places(&mut self) -> Result<CommentPlaces, String>;
    /// Runs a command: its answer as the caller gets it (`null` for none), or the refusal.
    fn run(&mut self, caller: CommentCaller, command: &str, params: Value) -> Result<Value, CommentRefusal>;
    /// What `model.describe` answers. `None`: the kit serves no object model.
    fn describe(&mut self) -> Result<Option<Value>, String>;
    /// Runs `ops` as one `model.batch` of the agent: its answer, or the refusal with the operation's
    /// code. Asked only where [`CommentKit::describe`] answers.
    fn batch(&mut self, ops: Value) -> Result<Value, CommentRefusal>;
    /// What the document says of itself that a refused command leaves as it is: its revision, whether
    /// it has unsaved changes, what can be undone.
    fn state(&mut self) -> Result<Value, String>;
    /// What the person may do with comments from now on, and so their agent.
    fn set_role(&mut self, role: Role) -> Result<(), String>;
    /// Selects what `place` is on, as a person does in the editor: the object, the characters, the
    /// cells. An error where it cannot: an agent's `comment.add` must not use the selection, and
    /// without one nothing is shown.
    fn select(&mut self, place: &CommentPlace) -> Result<Selected, String>;
    /// Saves the document and opens its file again, with the comments the host keeps beside it.
    fn reopen(&mut self) -> Result<(), String>;
    /// The author `comment.list` gives a comment of `caller`.
    fn author(&self, caller: CommentCaller) -> String {
        match caller {
            CommentCaller::Agent => "agent:local".to_owned(),
            CommentCaller::Person => "person:local".to_owned(),
        }
    }
    /// Whether a comment write is a step an undo takes back. `false`: the kit keeps its comments out
    /// of the undo history, and an undo leaves them.
    fn undoes(&self) -> bool {
        true
    }
}

/// Checks the seven comment commands from an agent's side, on a fresh document for each part:
///
/// - **answers**: `comment.list` answers `{ "threads": [...] }`, `comment.add` and `comment.reply`
///   `{ "id": … }`, the other four `{}`, and nothing else; every id is `thread:…` or `comment:…`; an
///   anchor reads as the kit gives it ([`CommentPlace::listed`]), a comment is its caller's, and each
///   write does what it says;
/// - **a second thread**: `comment.add` on a place that has a thread starts another, or, where the
///   place holds one, is refused with that thread's id and `comment.reply`; it never writes into it;
/// - **filters**: `comment.list` by `resolved` and by `author` lists the threads that are so (an
///   author of a reply too) and no other;
/// - **mentions**: they are kept with the comment, or refused; never dropped without a word;
/// - **refusals**: `comment.add` and `comment.move` without `anchor` (left out, `null`, `{}`), also
///   with something selected; another form of a command (`comment` beside `id`, `thread`, `ids`, `cell`,
///   `on`, `all`, no `id`, an id without its prefix), each naming the right one; and `author`, `name`
///   and `created`, which are a person's, on every command and whatever their value;
/// - **delete**: a comment by its own id leaves the others, the first one too; the thread goes with its
///   last comment, or whole by its own id;
/// - **rights** (CM-C12): whoever may edit changes no other author's words, and may delete them; one
///   who may only comment deletes and moves a thread only when its every comment is their own, whoever
///   opened it; one who may only view writes nothing;
/// - **a batch** (KitObjectModel OM8): the object model is told read-only for comments, for threads and
///   for the document's own list of them, and no operation of a batch writes one: not a text, an author,
///   a new thread or answer, nor a deletion or a place in a list;
/// - **reopen**: the threads are there after a save and an open, where they were, and take a reply;
/// - **undo**: an agent's undo takes back the agent's own comment, and nothing a person wrote, after it
///   or in answer to it; it brings back what the agent deleted;
/// - **orphan**: a thread whose place is gone is listed with its comments and the words of its place,
///   `orphaned`, and answered; nothing new goes there.
///
/// Every refusal has its code (`invalid-params`, `read-only`) and leaves the threads and
/// [`CommentKit::state`] as they were.
///
/// `kition_headless::comments_ready::check` runs it on a kit's headless executable: a kit calls that
/// one. Returns every failure, each with the part it is of.
pub fn check_comments<K: CommentKit>(mut fresh: impl FnMut() -> Result<K, String>) -> Result<(), Vec<String>> {
    type Part<K> = fn(&mut Talk<K>) -> Result<(), String>;
    let parts: [(&str, Part<K>); 15] = [
        ("answers", Talk::answers),
        ("a second thread", Talk::second_thread),
        ("filters", Talk::filters),
        ("mentions", Talk::mentions),
        ("refusals", Talk::refusals),
        ("delete", Talk::delete),
        ("rights of an editor", Talk::rights_of_an_editor),
        ("rights of a commenter", Talk::rights_of_a_commenter),
        ("rights of a commenter over their own", Talk::own_threads_of_a_commenter),
        ("rights of a commenter over an answered thread", Talk::answered_threads_of_a_commenter),
        ("rights of a viewer", Talk::rights_of_a_viewer),
        ("a batch", Talk::writes_of_a_batch),
        ("reopen", Talk::reopen),
        ("undo", Talk::undo),
        ("orphan", Talk::orphan),
    ];
    let mut failures = Vec::new();
    for (name, part) in parts {
        let run = fresh().and_then(|mut kit| {
            let places = kit.places().map_err(|error| format!("no place for a comment: {error}"))?;
            let mut talk = Talk { kit, places, failures: Vec::new() };
            let stopped = part(&mut talk).err();
            Ok(talk.failures.into_iter().chain(stopped).collect::<Vec<_>>())
        });
        let found = run.unwrap_or_else(|error| vec![error]);
        failures.extend(found.into_iter().map(|failure| format!("{name}: {failure}")));
    }
    if failures.is_empty() { Ok(()) } else { Err(failures) }
}

/// The code of a call that names what it may not, or names it wrongly.
const INVALID: &[&str] = &["invalid-params"];
/// The code of an anchor whose place is not in the document: an object of no such id, or a wrong anchor.
const NO_PLACE: &[&str] = &["not-found", "invalid-params", "invalid-value"];
/// The code of every write of one who may only view.
const READ_ONLY: &[&str] = &["read-only"];
/// The words of CM-C12's refusal of someone else's comment.
const ONLY_ITS_AUTHOR: &str = "only its author";

use CommentCaller::{Agent, Person};

/// One document, its places, and what was wrong so far.
struct Talk<K> {
    kit: K,
    places: CommentPlaces,
    failures: Vec<String>,
}

impl<K: CommentKit> Talk<K> {
    fn answers(&mut self) -> Result<(), String> {
        let (at, to) = (self.places.anchor.clone(), self.places.elsewhere.clone());
        self.expect(!same(&at.listed, &to.listed), || format!("the two places are one: {}", at.listed));
        let thread = self.made("comment.add", json!({ "anchor": at.anchor, "body": "First words" }), THREAD)?;
        let first = self.thread(&thread)?;
        self.expect(words(&first) == ["First words"], || format!("the new thread holds {first}, not its one comment"));
        self.expect(first["resolved"] == false, || format!("a new thread is not open: {first}"));
        self.expect(first.get("orphaned").is_none_or(|orphaned| orphaned == false), || format!("a new thread is orphaned: {first}"));
        self.at(&first, &at.listed, "comment.add");

        let reply = self.made("comment.reply", json!({ "id": thread, "body": "An answer" }), COMMENT)?;
        let replied = self.thread(&thread)?;
        self.expect(words(&replied) == ["First words", "An answer"], || format!("after the reply the thread holds {replied}"));
        self.expect(replied["comments"][1]["id"] == json!(reply), || format!("comment.reply answered {reply}, which is not the reply of {replied}"));
        self.wrote(&replied, &[Agent, Agent]);

        self.does_as_it_says(&thread, &reply)?;
        self.done("comment.resolve", json!({ "id": thread, "resolved": false }))?;
        let again = self.thread(&thread)?;
        self.expect(again["resolved"] == false, || format!("comment.resolve {{resolved: false}} left the thread resolved: {again}"));

        self.done("comment.delete", json!({ "id": thread }))?;
        let left = self.list(json!({}))?;
        self.expect(find(&left, &thread).is_none(), || "comment.delete left the thread".into());
        Ok(())
    }

    /// Edits the agent's own `comment` of `thread`, resolves the thread and moves it `elsewhere`, each
    /// seen in the list: an answer of `{}` alone says nothing of it.
    fn does_as_it_says(&mut self, thread: &str, comment: &str) -> Result<(), String> {
        let to = self.places.elsewhere.clone();
        let before = self.thread(thread)?;
        self.done("comment.edit", json!({ "id": comment, "body": "A better answer" }))?;
        let edited = self.thread(thread)?;
        let mut expected = before.clone();
        for held in expected["comments"].as_array_mut().into_iter().flatten().filter(|held| held["id"] == comment) {
            held["body"] = json!("A better answer");
        }
        self.expect(words(&edited) == words(&expected), || format!("after the edit of {comment} the thread holds {edited}"));
        self.expect(authors(&edited) == authors(&expected), || format!("the edit of {comment} changed whose a comment is: {edited}"));

        self.done("comment.resolve", json!({ "id": thread }))?;
        let resolved = self.thread(thread)?;
        self.expect(resolved["resolved"] == true, || format!("comment.resolve left the thread open: {resolved}"));

        self.done("comment.move", json!({ "id": thread, "anchor": to.anchor }))?;
        let moved = self.thread(thread)?;
        self.at(&moved, &to.listed, "comment.move");
        self.expect(moved["comments"] == edited["comments"], || format!("comment.move changed the comments: {moved}"));
        Ok(())
    }

    fn second_thread(&mut self) -> Result<(), String> {
        let theirs = self.persons_thread("The person's words")?;
        let (first, anchor) = (text(&theirs, "id"), self.places.anchor.anchor.clone());
        let state = self.kit.state()?;
        match self.kit.run(Agent, "comment.add", json!({ "anchor": anchor, "body": "The agent's words" })) {
            Ok(answer) => {
                let second =
                    id_of(&answer, THREAD).ok_or_else(|| format!("comment.add answers {}, not {{\"id\": \"{THREAD}…\"}}", short(&answer)))?;
                self.expect(second != first, || format!("comment.add on a place that has a thread answered {first}, the thread that was there"));
                let made = self.thread(&second)?;
                self.expect(second == first || words(&made) == ["The agent's words"], || format!("the second thread of a place holds {made}"));
            }
            Err(refusal) => {
                let told = names(&refusal.words, &first) && names(&refusal.words, "comment.reply");
                self.expect(INVALID.contains(&refusal.code.as_str()) && told, || {
                    format!("the place holds one thread, and comment.add is refused without naming {first} and comment.reply: {refusal}")
                });
                let after = self.kit.state()?;
                self.expect(after == state, || format!("the refused comment.add left the document {after}, which was {state}"));
            }
        }
        let after = self.thread(&first)?;
        self.expect(after == theirs, || format!("comment.add on a place that has a thread changed that thread: {after}, which was {theirs}"));
        Ok(())
    }

    fn filters(&mut self) -> Result<(), String> {
        let (at, to) = (self.places.anchor.anchor.clone(), self.places.elsewhere.anchor.clone());
        let answered = self.made("comment.add", json!({ "anchor": at, "body": "The agent's question" }), THREAD)?;
        self.reply_as_person(&answered, "The person's answer")?;
        let alone = self.made("comment.add", json!({ "anchor": to, "body": "The agent's note" }), THREAD)?;
        self.done("comment.resolve", json!({ "id": alone }))?;
        let (agent, person) = (self.kit.author(Agent), self.kit.author(Person));
        for (params, expected) in [
            (json!({}), &[&answered, &alone][..]),
            (json!({ "resolved": true }), &[&alone]),
            (json!({ "resolved": false }), &[&answered]),
            (json!({ "author": agent }), &[&answered, &alone]),
            // The thread is not theirs: a comment in it is.
            (json!({ "author": person }), &[&answered]),
            (json!({ "author": person, "resolved": true }), &[]),
            (json!({ "author": agent, "resolved": true }), &[&alone]),
            (json!({ "author": "person:nobody" }), &[]),
        ] {
            let threads = self.list(params.clone())?;
            let mut ids: Vec<&str> = threads.iter().filter_map(|thread| thread["id"].as_str()).collect();
            let mut expected: Vec<&str> = expected.iter().map(|id| id.as_str()).collect();
            ids.sort_unstable();
            expected.sort_unstable();
            self.expect(ids == expected, || format!("comment.list {params} lists {ids:?}, not {expected:?}"));
        }
        Ok(())
    }

    fn mentions(&mut self) -> Result<(), String> {
        let anchor = self.places.anchor.anchor.clone();
        let ann = |start: u64| json!([{ "person": "u_ann", "name": "Ann", "start": start, "length": 4 }]);
        let asked = json!({ "anchor": anchor, "body": "Ask @Ann today", "mentions": ann(4) });
        let added = match self.kit.run(Agent, "comment.add", asked) {
            Ok(answer) => id_of(&answer, THREAD).ok_or_else(|| format!("comment.add with mentions answers {}", short(&answer)))?,
            // A kit whose comments keep no mentions says so.
            Err(refusal) => {
                self.expect(INVALID.contains(&refusal.code.as_str()) && names(&refusal.words, "mentions"), || {
                    format!("comment.add with `mentions` is refused without saying that the kit keeps none: {refusal}")
                });
                return Ok(());
            }
        };
        let thread = self.thread(&added)?;
        let kept = |thread: &Value, index: usize| thread["comments"][index]["mentions"].clone();
        self.expect(kept(&thread, 0) == ann(4), || format!("the mentions of comment.add were dropped without a word: {thread}"));
        let reply = self.made("comment.reply", json!({ "id": added, "body": "@Ann, please", "mentions": ann(0) }), COMMENT)?;
        let thread = self.thread(&added)?;
        self.expect(kept(&thread, 1) == ann(0), || format!("the mentions of comment.reply were dropped without a word: {thread}"));
        self.done("comment.edit", json!({ "id": reply, "body": "Today, @Ann", "mentions": ann(7) }))?;
        let thread = self.thread(&added)?;
        self.expect(kept(&thread, 1) == ann(7), || format!("comment.edit did not put the new mentions in place of the old: {thread}"));
        self.done("comment.edit", json!({ "id": reply, "body": "Today" }))?;
        let thread = self.thread(&added)?;
        self.expect(kept(&thread, 1).as_array().is_none_or(Vec::is_empty), || format!("a text without a mention still has one: {thread}"));
        for (command, params) in [
            ("comment.reply", json!({ "id": added, "body": "@Ann", "mentions": ann(1) })),
            ("comment.edit", json!({ "id": reply, "body": "Nobody here", "mentions": ann(0) })),
        ] {
            self.refused(command, params, INVALID, "mentions")?;
        }
        Ok(())
    }

    fn refusals(&mut self) -> Result<(), String> {
        let (at, to) = (self.places.anchor.clone(), self.places.elsewhere.clone());
        self.select(&at)?;
        // On the document as it was opened: a refusal leaves nothing to save.
        self.no_place(&json!({ "body": "Where?" }), "comment.add", &at)?;

        let thread = self.made("comment.add", json!({ "anchor": at.anchor, "body": "First words" }), THREAD)?;
        let reply = self.made("comment.reply", json!({ "id": thread, "body": "An answer" }), COMMENT)?;
        self.select(&to)?;
        self.no_place(&json!({ "body": "Where?" }), "comment.add", &to)?;
        self.no_place(&json!({ "id": thread }), "comment.move", &to)?;
        // The object a command acts on is `id`, always given and spelled with its type.
        for (command, params) in [
            ("comment.reply", json!({ "body": "x" })),
            ("comment.reply", json!({ "thread": thread, "body": "x" })),
            ("comment.reply", json!({ "cell": "A1", "body": "x" })),
            ("comment.edit", json!({ "id": thread, "comment": reply, "body": "x" })),
            ("comment.edit", json!({ "comment": reply, "body": "x" })),
            ("comment.edit", json!({ "body": "x" })),
            ("comment.resolve", json!({})),
            ("comment.resolve", json!({ "thread": thread })),
            ("comment.resolve", json!({ "cell": "A1" })),
            ("comment.move", json!({ "anchor": to.anchor })),
            ("comment.delete", json!({})),
            ("comment.delete", json!({ "all": true })),
            ("comment.delete", json!({ "ids": [reply] })),
            ("comment.delete", json!({ "range": "A1:B2" })),
            ("comment.delete", json!({ "id": thread, "comment": reply })),
        ] {
            self.refused(command, params, INVALID, "id")?;
        }
        let bare = |id: &str| id.split_once(':').map_or(id, |(_, bare)| bare).to_owned();
        for (command, params, prefix) in [
            ("comment.reply", json!({ "id": bare(&thread), "body": "x" }), THREAD),
            ("comment.reply", json!({ "id": reply, "body": "x" }), THREAD),
            ("comment.resolve", json!({ "id": bare(&thread) }), THREAD),
            ("comment.move", json!({ "id": bare(&thread), "anchor": to.anchor }), THREAD),
            ("comment.edit", json!({ "id": bare(&reply), "body": "x" }), COMMENT),
            ("comment.edit", json!({ "id": thread, "body": "x" }), COMMENT),
            ("comment.delete", json!({ "id": bare(&reply) }), COMMENT),
        ] {
            self.refused(command, params, INVALID, prefix)?;
        }
        self.gives_nothing_of_a_persons(&thread, &reply)?;
        // None of it is a step of the agent's: an undo takes back the reply, the last thing it did.
        if self.kit.undoes() {
            self.kit.run(Agent, "edit.undo", json!({})).map_err(|error| format!("edit.undo after comment.reply: {error}"))?;
            let left = self.thread(&thread)?;
            self.expect(words(&left) == ["First words"], || {
                format!("an undo after refused commands did not take back the reply before them: a refusal is a step of the undo history ({left})")
            });
        }
        Ok(())
    }

    /// `command` with `params` names no place, or names it another way than in `anchor`, while `place`
    /// is selected.
    fn no_place(&mut self, params: &Value, command: &str, place: &CommentPlace) -> Result<(), String> {
        let with = |members: &Map<String, Value>| {
            let mut params = params.clone();
            if let Some(params) = params.as_object_mut() {
                params.extend(members.clone());
            }
            params
        };
        let member = |key: &str, value: Value| Map::from_iter([(key.to_owned(), value)]);
        let mut calls = vec![params.clone(), with(&member("anchor", Value::Null)), with(&member("anchor", json!({})))];
        // The step's own `on`, a cell or a range, and the anchor's members beside it.
        let on = place.anchor.get("ids").cloned().unwrap_or_else(|| json!(["A1"]));
        calls.extend([with(&member("on", on)), with(&member("cell", json!("A1"))), with(&member("range", json!("A1:B2")))]);
        calls.extend(place.anchor.as_object().map(with));
        for params in calls {
            self.refused(command, params, INVALID, "anchor")?;
        }
        Ok(())
    }

    /// Who a comment is by, who acts, and when are not an agent's to say (CM-C5): not another's, not
    /// its own, not `null`.
    fn gives_nothing_of_a_persons(&mut self, thread: &str, comment: &str) -> Result<(), String> {
        let (at, to) = (self.places.anchor.anchor.clone(), self.places.elsewhere.anchor.clone());
        let own = self.kit.author(Agent);
        let person = self.kit.author(Person);
        for (command, params, keys) in [
            ("comment.add", json!({ "anchor": to, "body": "x" }), &["author", "name", "created"][..]),
            ("comment.reply", json!({ "id": thread, "body": "x" }), &["author", "name", "created"]),
            ("comment.edit", json!({ "id": comment, "body": "x" }), &["author", "name"]),
            ("comment.resolve", json!({ "id": thread }), &["author", "name"]),
            ("comment.move", json!({ "id": thread, "anchor": at }), &["author", "name"]),
            ("comment.delete", json!({ "id": comment }), &["author", "name"]),
        ] {
            for key in keys {
                let given = match *key {
                    "created" => [json!("2020-01-01T00:00:00Z"), Value::Null, json!("")],
                    "name" => [json!("Somebody Else"), Value::Null, json!("")],
                    _ => [json!(person), Value::Null, json!(own)],
                };
                for value in given {
                    let mut params = params.clone();
                    params[*key] = value;
                    self.refused(command, params, INVALID, key)?;
                }
            }
        }
        Ok(())
    }

    fn delete(&mut self) -> Result<(), String> {
        let theirs = self.persons_thread("The person's words")?;
        let thread = text(&theirs, "id");
        let reply = self.made("comment.reply", json!({ "id": thread, "body": "The agent's answer" }), COMMENT)?;
        self.done("comment.delete", json!({ "id": theirs["comments"][0]["id"] }))?;
        let left = self.thread(&thread).map_err(|error| format!("deleting the first comment took the thread with its replies: {error}"))?;
        self.expect(words(&left) == ["The agent's answer"], || format!("deleting the first comment by its own id left {left}, not the reply alone"));
        self.done("comment.delete", json!({ "id": reply }))?;
        let none = self.list(json!({}))?;
        self.expect(find(&none, &thread).is_none(), || "a thread without a comment is still listed after its last one was deleted".into());
        Ok(())
    }

    fn rights_of_an_editor(&mut self) -> Result<(), String> {
        let theirs = self.persons_thread("The person's words")?;
        let (thread, comment) = (text(&theirs, "id"), theirs["comments"][0]["id"].clone());
        self.wrote(&theirs, &[Person]);
        let reply = self.made("comment.reply", json!({ "id": thread, "body": "The agent's answer" }), COMMENT)?;
        self.refused("comment.edit", json!({ "id": comment, "body": "Not what they wrote" }), INVALID, ONLY_ITS_AUTHOR)?;
        // Naming the author does not make the caller them.
        let author = theirs["comments"][0]["author"].clone();
        self.refused("comment.edit", json!({ "id": comment, "body": "Not what they wrote", "author": author }), INVALID, "author")?;
        self.does_as_it_says(&thread, &reply)?;
        self.done("comment.delete", json!({ "id": thread }))?;
        let left = self.list(json!({}))?;
        self.expect(find(&left, &thread).is_none(), || "comment.delete left the person's thread, which one who may edit deletes".into());
        Ok(())
    }

    fn rights_of_a_commenter(&mut self) -> Result<(), String> {
        let to = self.places.elsewhere.anchor.clone();
        let theirs = self.persons_thread("The person's words")?;
        let (thread, comment) = (text(&theirs, "id"), theirs["comments"][0]["id"].clone());
        self.kit.set_role(Role::Comment)?;
        let reply = self.made("comment.reply", json!({ "id": thread, "body": "The agent's answer" }), COMMENT)?;
        self.done("comment.edit", json!({ "id": reply, "body": "A better answer" }))?;
        self.done("comment.resolve", json!({ "id": thread }))?;
        let answered = self.thread(&thread)?;
        self.expect(words(&answered) == ["The person's words", "A better answer"], || {
            format!("a commenter's edit of their own reply left {answered}")
        });
        self.expect(answered["resolved"] == true, || format!("comment.resolve of a commenter left the thread open: {answered}"));
        let author = &theirs["comments"][0]["author"];
        for (command, params) in [
            ("comment.edit", json!({ "id": comment, "body": "Not what they wrote" })),
            ("comment.delete", json!({ "id": comment })),
            ("comment.delete", json!({ "id": thread })),
            ("comment.move", json!({ "id": thread, "anchor": to })),
        ] {
            self.refused(command, params.clone(), INVALID, ONLY_ITS_AUTHOR)?;
            let mut as_them = params;
            as_them["author"] = author.clone();
            self.refused(command, as_them, INVALID, "author")?;
        }
        self.done("comment.delete", json!({ "id": reply }))?;
        let left = self.thread(&thread)?;
        self.expect(words(&left) == ["The person's words"], || format!("a commenter's own reply is deleted alone: {left}"));
        Ok(())
    }

    fn own_threads_of_a_commenter(&mut self) -> Result<(), String> {
        let anchor = self.places.anchor.anchor.clone();
        self.kit.set_role(Role::Comment)?;
        let thread = self.made("comment.add", json!({ "anchor": anchor, "body": "The agent's words" }), THREAD)?;
        let first = text(&self.thread(&thread)?["comments"][0], "id");
        self.does_as_it_says(&thread, &first)?;
        self.done("comment.delete", json!({ "id": thread }))?;
        let left = self.list(json!({}))?;
        self.expect(find(&left, &thread).is_none(), || "comment.delete left the commenter's own thread".into());
        Ok(())
    }

    /// The agent opened the thread, and somebody answered in it: it is no longer the agent's alone.
    fn answered_threads_of_a_commenter(&mut self) -> Result<(), String> {
        let (anchor, to) = (self.places.anchor.anchor.clone(), self.places.elsewhere.anchor.clone());
        self.kit.set_role(Role::Comment)?;
        let thread = self.made("comment.add", json!({ "anchor": anchor, "body": "The agent's words" }), THREAD)?;
        self.reply_as_person(&thread, "The person's answer")?;
        let answered = self.thread(&thread)?;
        self.wrote(&answered, &[Agent, Person]);
        let answer = answered["comments"][1].clone();
        let whole = [("comment.move", json!({ "id": thread, "anchor": to })), ("comment.delete", json!({ "id": thread }))];
        for (command, params) in whole.clone() {
            self.refused(command, params, INVALID, ONLY_ITS_AUTHOR)?;
        }
        self.done("comment.delete", json!({ "id": answered["comments"][0]["id"] }))?;
        let left = self.thread(&thread).map_err(|error| format!("deleting the agent's own first comment took the person's answer: {error}"))?;
        self.expect(left["comments"] == json!([answer]), || {
            format!("deleting the agent's own first comment left {left}, not the person's answer as it was")
        });
        for (command, params) in whole.into_iter().chain([("comment.delete", json!({ "id": answer["id"] }))]) {
            self.refused(command, params, INVALID, ONLY_ITS_AUTHOR)?;
        }
        Ok(())
    }

    fn rights_of_a_viewer(&mut self) -> Result<(), String> {
        let (anchor, elsewhere) = (self.places.anchor.anchor.clone(), self.places.elsewhere.anchor.clone());
        let thread = self.made("comment.add", json!({ "anchor": anchor, "body": "The agent's words" }), THREAD)?;
        let comment = self.thread(&thread)?["comments"][0]["id"].clone();
        self.kit.set_role(Role::View)?;
        for (command, params) in [
            ("comment.add", json!({ "anchor": elsewhere, "body": "x" })),
            ("comment.reply", json!({ "id": thread, "body": "x" })),
            ("comment.edit", json!({ "id": comment, "body": "x" })),
            ("comment.resolve", json!({ "id": thread })),
            ("comment.move", json!({ "id": thread, "anchor": elsewhere })),
            ("comment.delete", json!({ "id": thread })),
            ("comment.delete", json!({ "id": comment })),
        ] {
            self.refused(command, params, READ_ONLY, "")?;
        }
        Ok(())
    }

    fn writes_of_a_batch(&mut self) -> Result<(), String> {
        let Some(described) = self.kit.describe()? else { return Ok(()) };
        let types = described["types"].as_object().cloned().unwrap_or_default();
        // A kit whose document holds no comment objects has none a batch could name.
        if !types.contains_key(COMMENT_THREAD_TYPE) {
            return Ok(());
        }
        // The document has the person's thread first, and one of the agent's with two comments.
        let theirs = self.persons_thread("The person's words")?;
        let anchor = self.places.elsewhere.anchor.clone();
        let thread = self.made("comment.add", json!({ "anchor": anchor, "body": "First words" }), THREAD)?;
        let reply = self.made("comment.reply", json!({ "id": thread, "body": "An answer" }), COMMENT)?;

        // A type without tool ids is named by object ids, as the object model shows them.
        let named = |ty: &str, id: &str| {
            let bare = id.split_once(':').map_or(id, |(_, bare)| bare);
            if types.get(ty).is_some_and(|def| def["toolId"].is_object()) { id.to_owned() } else { bare.to_owned() }
        };
        let of_person = named(COMMENT_TYPE, theirs["comments"][0]["id"].as_str().unwrap_or_default());
        let (thread, reply) = (named(COMMENT_THREAD_TYPE, &thread), named(COMMENT_TYPE, &reply));
        let mut writes = vec![
            json!([{ "op": "text.set", "target": of_person, "field": "body", "text": "Not the person's words" }]),
            json!([{ "op": "text.insert", "target": reply, "field": "body", "index": 0, "text": "Not " }]),
            json!([{ "op": "set", "target": reply, "field": "author", "value": "person:nobody" }]),
            json!([{ "op": "set", "target": thread, "field": "resolved", "value": true }]),
            json!([{ "op": "create", "type": COMMENT_THREAD_TYPE, "fields": { "anchor": self.places.elsewhere.for_editor() } }]),
            json!([
                { "op": "create", "type": COMMENT_TYPE, "ref": "$new", "fields": { "author": "person:nobody" } },
                { "op": "list.insert", "target": thread, "field": "comments", "index": 0, "item": "$new" }
            ]),
            json!([{ "op": "list.insert", "target": thread, "field": "comments", "index": 0, "item": of_person }]),
            json!([{ "op": "list.move", "target": thread, "field": "comments", "from": 0, "to": 2 }]),
            json!([{ "op": "list.remove", "target": thread, "field": "comments", "index": 1 }]),
            json!([{ "op": "delete", "target": reply }]),
            json!([{ "op": "delete", "target": thread }]),
        ];
        for (ty, def) in &types {
            if is_comment_type(ty) {
                self.expect(def["readOnly"] == true, || format!("`model.describe` does not say that `{ty}` is read-only"));
                continue;
            }
            for (field, def) in def["fields"].as_object().into_iter().flatten() {
                if !matches!(def["kind"].as_str(), Some("list" | "tree")) || !def["of"].as_str().is_some_and(is_comment_type) {
                    continue;
                }
                self.expect(def["readOnly"] == true, || format!("`model.describe` does not say that `{ty}.{field}` is read-only"));
                if described["root"] == json!(ty) && def["kind"] == "list" {
                    writes.extend([
                        json!([{ "op": "list.insert", "target": "root", "field": field, "index": 0, "item": thread }]),
                        json!([{ "op": "list.move", "target": "root", "field": field, "from": 0, "to": 2 }]),
                        json!([{ "op": "list.remove", "target": "root", "field": field, "index": 0 }]),
                    ]);
                }
            }
        }
        for ops in writes {
            self.leaves(&format!("the batch {ops}"), READ_ONLY, "comment.add", |kit| kit.batch(ops))?;
        }
        Ok(())
    }

    fn reopen(&mut self) -> Result<(), String> {
        let (at, to) = (self.places.anchor.clone(), self.places.elsewhere.clone());
        // One is where a move put it, the other where it was made.
        let resolved = self.made("comment.add", json!({ "anchor": to.anchor, "body": "A resolved thread" }), THREAD)?;
        self.made("comment.reply", json!({ "id": resolved, "body": "Its answer" }), COMMENT)?;
        self.done("comment.resolve", json!({ "id": resolved }))?;
        self.done("comment.move", json!({ "id": resolved, "anchor": at.anchor }))?;
        self.made("comment.add", json!({ "anchor": to.anchor, "body": "An open thread" }), THREAD)?;
        self.kit.reopen().map_err(|error| format!("cannot save and open again: {error}"))?;
        // A file may number its threads anew: they are found by their words.
        let threads = self.list(json!({}))?;
        for (said, resolved, place) in [(&["A resolved thread", "Its answer"][..], true, &at), (&["An open thread"][..], false, &to)] {
            let Some(thread) = threads.iter().find(|thread| words(thread) == said) else {
                self.failures.push(format!("the thread {said:?} is not there after a save and an open: {}", json!(threads)));
                continue;
            };
            self.expect(thread["resolved"] == resolved, || {
                format!("the thread {said:?} was resolved: {resolved}, and is not after an open: {thread}")
            });
            self.expect(thread.get("orphaned").is_none_or(|orphaned| orphaned == false), || format!("the thread {said:?} lost its place: {thread}"));
            match &place.reopened {
                None => self.at(thread, &place.listed, "a save and an open"),
                Some(members) => {
                    let kept = members.as_object().is_some_and(|members| {
                        !members.is_empty() && members.iter().all(|(key, value)| same(value, thread["anchor"].get(key).unwrap_or(&Value::Null)))
                    });
                    self.expect(kept, || format!("after a save and an open the anchor of {said:?} is {}, without {members}", thread["anchor"]));
                }
            }
            // On the document as it was opened: a refusal leaves nothing to save.
            self.refused("comment.reply", json!({ "id": thread["id"], "body": "x", "author": "person:somebody" }), INVALID, "author")?;
            self.made("comment.reply", json!({ "id": thread["id"], "body": "Later" }), COMMENT)?;
            let answered = self.thread(&text(thread, "id"))?;
            self.expect(words(&answered).last() == Some(&"Later"), || format!("the reply after an open is not there: {answered}"));
        }
        Ok(())
    }

    fn undo(&mut self) -> Result<(), String> {
        let undoes = self.kit.undoes();
        let elsewhere = self.places.elsewhere.anchor.clone();
        // What the person did after the agent's step is no step of the agent's.
        let own = self.made("comment.add", json!({ "anchor": elsewhere, "body": "The agent's words" }), THREAD)?;
        let theirs = text(&self.persons_thread("The person's words")?, "id");
        self.agent_undoes("comment.add")?;
        let left = self.list(json!({}))?;
        self.expect(find(&left, &theirs).is_some(), || "the agent's undo took the person's thread, which came after its own".into());
        self.expect(find(&left, &own).is_some() != undoes, || match undoes {
            true => "an undo left the comment the agent had just written".into(),
            false => "an undo took a comment, which the kit keeps out of the undo history".into(),
        });
        // An answer in the agent's thread is the person's too.
        let asked = if undoes { self.made("comment.add", json!({ "anchor": elsewhere, "body": "The agent's words" }), THREAD)? } else { own };
        self.reply_as_person(&asked, "The person's answer")?;
        let answer = self.thread(&asked)?["comments"][1].clone();
        self.agent_undoes("comment.add")?;
        let left = self.thread(&asked).map_err(|error| format!("the agent's undo took the person's answer with its own comment: {error}"))?;
        let kept = left["comments"].as_array().is_some_and(|comments| comments.contains(&answer) && comments.len() == if undoes { 1 } else { 2 });
        self.expect(kept, || format!("the agent's undo of its comment left {left}, not the person's answer as it was"));
        if undoes {
            self.done("comment.delete", json!({ "id": theirs }))?;
            self.agent_undoes("comment.delete")?;
            let back = self.list(json!({}))?;
            self.expect(back.iter().any(|thread| words(thread) == ["The person's words"]), || {
                format!("an undo did not bring back the thread the agent deleted: {}", json!(back))
            });
        }
        Ok(())
    }

    /// The agent's `edit.undo` after `command`. In a kit that keeps comments out of the undo history
    /// there may be nothing to undo.
    fn agent_undoes(&mut self, command: &str) -> Result<(), String> {
        match self.kit.run(Agent, "edit.undo", json!({})) {
            Err(error) if self.kit.undoes() => Err(format!("edit.undo after {command}: {error}")),
            _ => Ok(()),
        }
    }

    fn orphan(&mut self) -> Result<(), String> {
        let (at, to) = (self.places.anchor.clone(), self.places.elsewhere.clone());
        let (steps, goes) = match self.places.orphan.clone() {
            Orphan::After(steps) if !steps.is_empty() => (steps, true),
            Orphan::Never { why, after } if !why.trim().is_empty() && !after.is_empty() => (after, false),
            Orphan::Never { .. } => {
                return Err("the kit says that nothing a comment is on can go, without why, or without the commands that delete what is there".into());
            }
            Orphan::After(_) => return Err("the kit names no step that deletes what its anchor is on".into()),
        };
        let theirs = text(&self.persons_thread("The person's words")?, "id");
        self.made("comment.reply", json!({ "id": theirs, "body": "The agent's answer" }), COMMENT)?;
        let other = self.made("comment.add", json!({ "anchor": to.anchor, "body": "Another thread" }), THREAD)?;
        let before = self.thread(&theirs)?;
        for (command, params) in steps {
            self.kit.run(Agent, &command, params).map_err(|error| format!("{command}, to delete what the anchor is on: {error}"))?;
        }
        let thread = self.thread(&theirs).map_err(|error| format!("the thread went with its place: {error}"))?;
        self.expect(thread["comments"] == before["comments"], || {
            format!("a thread whose place is gone lost its words: {thread}, which was {before}")
        });
        if !goes {
            self.expect(thread.get("orphaned").is_none_or(|orphaned| orphaned == false), || {
                format!("the kit says that nothing a comment is on can go, and the thread is `orphaned`: {thread}")
            });
            self.at(&thread, &before["anchor"], "deleting what was there");
            return Ok(());
        }
        self.expect(thread["orphaned"] == true, || format!("a thread whose place is gone is not `orphaned`: {thread}"));
        for member in ["quote", "label"] {
            self.expect(same(&before["anchor"][member], &thread["anchor"][member]), || {
                format!("a thread whose place is gone lost the `{member}` of its anchor: {}, which was {}", thread["anchor"], before["anchor"])
            });
        }
        let reply = self.made("comment.reply", json!({ "id": theirs, "body": "It was on what is gone" }), COMMENT)?;
        let answered = self.thread(&theirs)?;
        self.expect(answered["comments"].as_array().is_some_and(|comments| comments.iter().any(|comment| comment["id"] == json!(reply))), || {
            format!("the reply {reply} to a thread whose place is gone is not in it: {answered}")
        });
        // Nothing new goes to a place that is gone.
        for (command, params) in
            [("comment.add", json!({ "anchor": at.anchor, "body": "Too late" })), ("comment.move", json!({ "id": other, "anchor": at.anchor }))]
        {
            self.refused(command, params, NO_PLACE, "")?;
        }
        Ok(())
    }

    /// Selects `place`, where the kit has a selection.
    fn select(&mut self, place: &CommentPlace) -> Result<(), String> {
        match self.kit.select(place) {
            Ok(Selected::Yes) => Ok(()),
            Ok(Selected::Never(why)) if !why.trim().is_empty() => Ok(()),
            Ok(Selected::Never(_)) => Err("the kit does not say why it has no selection a comment could go to".into()),
            Err(error) => Err(format!("cannot select what the anchor is on: {error}")),
        }
    }

    /// A thread the person started at `anchor`, as an agent lists it. The answer of the editor's path
    /// is the kit's own, so the thread is found by its words.
    fn persons_thread(&mut self, body: &str) -> Result<Value, String> {
        let anchor = self.places.anchor.for_editor();
        self.kit.run(Person, "comment.add", json!({ "anchor": anchor, "body": body })).map_err(|error| format!("a person's comment.add: {error}"))?;
        let threads = self.list(json!({}))?;
        let listed = threads.into_iter().find(|thread| words(thread) == [body]).ok_or("a person's comment is not listed to an agent")?;
        let expected = self.places.anchor.listed.clone();
        self.at(&listed, &expected, "a person's comment.add");
        Ok(listed)
    }

    fn reply_as_person(&mut self, thread: &str, body: &str) -> Result<(), String> {
        self.kit.run(Person, "comment.reply", json!({ "id": thread, "body": body })).map_err(|error| format!("a person's comment.reply: {error}"))?;
        Ok(())
    }

    /// That `thread` is at `expected` after `what`.
    fn at(&mut self, thread: &Value, expected: &Value, what: &str) {
        self.expect(same(expected, &thread["anchor"]), || format!("after {what} the anchor reads {}, not {expected}", thread["anchor"]));
    }

    /// That the comments of `thread` are by `callers`, in order.
    fn wrote(&mut self, thread: &Value, callers: &[CommentCaller]) {
        let expected: Vec<String> = callers.iter().map(|caller| self.kit.author(*caller)).collect();
        self.expect(authors(thread) == expected, || format!("the comments are by {expected:?}, and are listed as by {:?}", authors(thread)));
    }

    /// The threads `comment.list` answers, each of the one shape. Another shape ends the part: an
    /// empty list read from it would pass what follows.
    fn list(&mut self, params: Value) -> Result<Vec<Value>, String> {
        let answer = self.kit.run(Agent, "comment.list", params.clone()).map_err(|error| format!("comment.list {params}: {error}"))?;
        let only = answer.as_object().is_some_and(|members| members.len() == 1);
        let Some(threads) = answer["threads"].as_array().filter(|_| only) else {
            return Err(format!("comment.list answers {}, not {{\"threads\": [...]}}", short(&answer)));
        };
        for thread in threads {
            let is = |value: &Value, prefix: &str| value.as_str().is_some_and(|id| id.len() > prefix.len() && id.starts_with(prefix));
            let comments = thread["comments"].as_array().filter(|comments| !comments.is_empty());
            let right = is(&thread["id"], THREAD)
                && thread["anchor"].is_object()
                && thread["resolved"].is_boolean()
                && thread.get("orphaned").is_none_or(Value::is_boolean)
                && comments.is_some_and(|comments| {
                    comments.iter().all(|comment| is(&comment["id"], COMMENT) && comment["author"].is_string() && comment["body"].is_string())
                });
            if !right {
                return Err(format!(
                    "comment.list answers the thread {}, not {{id: \"thread:…\", anchor, resolved, comments: [{{id: \"comment:…\", author, body}}]}}",
                    short(thread)
                ));
            }
        }
        Ok(threads.clone())
    }

    fn thread(&mut self, id: &str) -> Result<Value, String> {
        find(&self.list(json!({}))?, id).cloned().ok_or_else(|| format!("{id} is not listed"))
    }

    /// Runs a command that makes a thread or a comment and answers its id: `{ "id": "<prefix>…" }`.
    fn made(&mut self, command: &str, params: Value, prefix: &str) -> Result<String, String> {
        let answer = self.kit.run(Agent, command, params.clone()).map_err(|error| format!("{command} {params}: {error}"))?;
        id_of(&answer, prefix).ok_or_else(|| format!("{command} answers {}, not {{\"id\": \"{prefix}…\"}}", short(&answer)))
    }

    /// Runs a command that answers `{}`.
    fn done(&mut self, command: &str, params: Value) -> Result<(), String> {
        let answer = self.kit.run(Agent, command, params.clone()).map_err(|error| format!("{command} {params}: {error}"))?;
        self.expect(answer == json!({}), || format!("{command} answers {}, not {{}}", short(&answer)));
        Ok(())
    }

    /// Runs a command that is refused with one of `codes`, in words that hold `says`, and leaves every
    /// thread and the document as they were.
    fn refused(&mut self, command: &str, params: Value, codes: &[&str], says: &str) -> Result<(), String> {
        self.leaves(&format!("{command} {params}"), codes, says, |kit| kit.run(Agent, command, params))
    }

    /// [`Talk::refused`] for any `call` of the agent, named `what`.
    fn leaves(&mut self, what: &str, codes: &[&str], says: &str, call: impl FnOnce(&mut K) -> Result<Value, CommentRefusal>) -> Result<(), String> {
        let before = (self.list(json!({}))?, self.kit.state()?);
        match call(&mut self.kit) {
            Ok(answer) => self.failures.push(format!("{what} ran and answered {}: it is refused as {codes:?}, naming {says:?}", short(&answer))),
            Err(refusal) => {
                self.expect(codes.contains(&refusal.code.as_str()), || format!("{what} is refused as {refusal}: not as {codes:?}"));
                self.expect(says.is_empty() || names(&refusal.words, says), || format!("{what} is refused without naming {says:?}: {refusal}"));
            }
        }
        let after = (self.list(json!({}))?, self.kit.state()?);
        self.expect(before.0 == after.0, || format!("{what} left {}, which was {}", short(&json!(after.0)), short(&json!(before.0))));
        self.expect(before.1 == after.1, || format!("{what} was refused and left the document {}, which was {}", after.1, before.1));
        Ok(())
    }

    fn expect(&mut self, holds: bool, otherwise: impl FnOnce() -> String) {
        if !holds {
            self.failures.push(otherwise());
        }
    }
}

/// Whether the refusal's `words` hold `says`; a parameter's name as a word of its own (`id`, not
/// `invalid`).
fn names(words: &str, says: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    words.match_indices(says).any(|(at, _)| {
        let (before, after) = (words[..at].chars().next_back(), words[at + says.len()..].chars().next());
        !(word(says.chars().next()) && word(before)) && !(word(says.chars().next_back()) && word(after))
    })
}

/// Whether two anchors are one: a number is its value (`2` and `2.0`), and a member that is `null` is
/// a member left out.
fn same(expected: &Value, read: &Value) -> bool {
    match (expected, read) {
        (Value::Object(expected), Value::Object(read)) => {
            let member = |members: &Map<String, Value>, key: &str| members.get(key).cloned().unwrap_or(Value::Null);
            expected.keys().chain(read.keys()).all(|key| same(&member(expected, key), &member(read, key)))
        }
        (Value::Array(expected), Value::Array(read)) => {
            expected.len() == read.len() && expected.iter().zip(read).all(|(expected, read)| same(expected, read))
        }
        (Value::Number(expected), Value::Number(read)) => expected == read || expected.as_f64() == read.as_f64(),
        _ => expected == read,
    }
}

/// The id of an answer `{ "id": "<prefix>…" }`, which has no other member.
fn id_of(answer: &Value, prefix: &str) -> Option<String> {
    let only = answer.as_object().is_some_and(|members| members.len() == 1);
    answer["id"].as_str().filter(|id| only && id.len() > prefix.len() && id.starts_with(prefix)).map(str::to_owned)
}

fn find<'a>(threads: &'a [Value], id: &str) -> Option<&'a Value> {
    threads.iter().find(|thread| thread["id"] == id)
}

/// A member of each of a thread's comments, in order.
fn of_comments<'a>(thread: &'a Value, member: &str) -> Vec<&'a str> {
    thread["comments"].as_array().into_iter().flatten().filter_map(|comment| comment[member].as_str()).collect()
}

/// The texts of a thread's comments, in order.
fn words(thread: &Value) -> Vec<&str> {
    of_comments(thread, "body")
}

/// Whose a thread's comments are, in order.
fn authors(thread: &Value) -> Vec<&str> {
    of_comments(thread, "author")
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// `value` as it reads in a failure: its beginning.
fn short(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(400) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

#[cfg(test)]
#[path = "comments_tests.rs"]
mod tests;
