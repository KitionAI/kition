// Copied from kition-sdk crates/kition-kit/src/testing/comments_tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! [`check_comments`] on a kit with the shared comment commands, and on kits that go wrong each in
//! one way: the contract names the way.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::Arc;

use super::*;
use crate::comments::{self, Anchors, Caller};
use crate::kdm::batch::{self, KdmStateTarget};
use crate::kdm::comment::{COMMENT_MENTIONS_FIELD_JSON, COMMENT_THREAD_TYPE_DESCRIBED_JSON, COMMENT_TYPE_JSON, CommentAnchor};
use crate::kdm::tick::Tick;
use crate::kdm::{ActorId, DocId, KdmError, KdmState, ObjectId, Origin, Schema, Tx, UndoScope};
use crate::session::KitError;

/// One way a kit answers the comment commands wrongly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    /// The writes that answer nothing answer `null`.
    AnswersNull,
    /// `comment.list` answers the threads without `threads` around them.
    BareList,
    /// An edit answers `{}` and changes nothing, for one who may only comment.
    AnswersAndDoesNothing,
    /// An agent's comment is written as somebody else's.
    WritesAsAnother,
    /// `comment.add` on a place that has a thread answers in that thread.
    AnswersInTheThreadThere,
    /// `comment.add` on a place that has a thread is refused, and does not say which.
    RefusesWithoutTheThread,
    /// No fault: a place holds one thread, and a second `comment.add` is refused with its id.
    HoldsOneThread,
    /// `comment.list` takes no filter by author.
    IgnoresTheAuthor,
    /// `comment.list` with a filter answers no thread.
    AnswersNoFilter,
    /// `comment.list {author}` looks at who opened a thread.
    FiltersByTheOpener,
    /// Mentions are left out, and nothing says so.
    DropsMentions,
    /// The agent's seconds are taken for the engine's ticks.
    MisreadsTheTime,
    /// `comment.add` without `anchor` goes to the selection.
    TakesTheSelection,
    /// `comment.add` with `anchor: null` goes to the selection.
    TakesNullForTheSelection,
    /// `comment.add` with `anchor: {}` goes to the selection.
    TakesNothingForTheSelection,
    /// A step's `on` stands for the anchor.
    TakesOn,
    /// A reply's thread is taken in `thread` too.
    TakesAnotherForm,
    /// `comment.delete {all: true}` deletes every thread.
    TakesAll,
    /// An agent names whom a comment is by.
    TakesAName,
    /// `author` of an edit, a move or a delete says who asks.
    TakesWhoAsks,
    /// `comment.resolve` leaves an `author` and a `name` unsaid.
    IgnoresANameOnResolve,
    /// Deleting the first comment deletes the thread.
    FirstTakesTheThread,
    /// Whoever may edit the document changes everyone's words.
    AnyoneEdits,
    /// Whoever may comment may do what one who edits may.
    IgnoresTheRole,
    /// A thread is its opener's, whoever answered in it.
    OpenerOwnsTheThread,
    /// The file keeps no comments.
    Forgets,
    /// The file keeps no place of a comment in time.
    ForgetsTheTime,
    /// An undo leaves the comments.
    KeepsOnUndo,
    /// One undo history for everyone.
    OneHistory,
    /// An undo of a comment takes the thread with what others answered.
    UndoTakesTheAnswers,
    /// A thread goes with what it is on.
    DropsWithItsPlace,
    /// A thread without a place looks like any other.
    HidesThatItsPlaceIsGone,
    /// A thread without a place has no quote either.
    DropsTheQuote,
    /// A reply to a thread without a place answers an id and is nowhere.
    SwallowsTheReply,
    /// A comment goes to a place that is gone.
    TakesAPlaceThatIsGone,
    /// A refused command counts as a change of the document.
    CountsARefusal,
    /// A refused command is a step of the undo history.
    RecordsARefusal,
    /// A refusal has another code than its words.
    RefusesByAnotherCode,
    /// The object model writes comments as any other object, and says so.
    WritesByABatch,
}

/// The items of the list.
const ITEMS: [&str; 2] = ["milk", "bread"];

/// Anchors on the characters of an item, by its id, at a time in ticks. The kit fills in the words
/// and the item's number.
struct Items {
    /// The place of a comment that names none, and whether an item that is gone is taken.
    lenient: bool,
}

impl Anchors for Items {
    fn schema(&self) -> Value {
        json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor", "properties": { "ids": { "type": "array", "items": { "type": "string" }, "required": true } } })
    }

    fn notation(&self) -> String {
        "{ ids: [item id], field: \"name\", range: { start, end }, time: number }".to_owned()
    }

    fn check(&self, tx: &Tx<'_>, value: &Value) -> crate::session::Result<CommentAnchor> {
        let mut anchor: CommentAnchor =
            serde_json::from_value(value.clone()).map_err(|_| KitError::new(format!("invalid-params: `anchor` is {}", self.notation())))?;
        let Some(item) = anchor.ids.first().filter(|id| self.lenient || tx.exists(&ObjectId::from_string((*id).clone()))) else {
            return Err(KitError::new(format!("not-found: no such item; `anchor` is {}", self.notation())));
        };
        anchor.quote = Some(item.clone());
        anchor.label = ITEMS.iter().position(|name| name == item).map(|index| format!("item {}", index + 1));
        Ok(anchor)
    }
}

fn place(item: &str, seconds: f64) -> CommentPlace {
    let anchor = |time: Value| json!({ "ids": [item], "field": "name", "range": { "start": 0, "end": item.len() }, "time": time });
    let mut listed = anchor(json!(seconds));
    listed["quote"] = json!(item);
    listed["label"] = json!(format!("item {}", ITEMS.iter().position(|name| *name == item).unwrap() + 1));
    let ticks = Tick::from_seconds(seconds).unwrap().ticks();
    CommentPlace { anchor: anchor(json!(seconds)), listed, editor: Some(anchor(json!(ticks))), reopened: None }
}

struct List {
    doc: KdmState,
    role: Role,
    selected: Option<Value>,
    /// Whose steps are in the undo history, the last one last.
    history: Vec<UndoScope>,
    revision: u64,
    saved: u64,
    reopened: bool,
    /// Whether comments keep mentions.
    mentions: bool,
    fault: Fault,
}

fn schema(mentions: bool) -> Arc<Schema> {
    let mut comment: Value = serde_json::from_str(COMMENT_TYPE_JSON).unwrap();
    if mentions {
        comment["fields"]["mentions"] = serde_json::from_str(COMMENT_MENTIONS_FIELD_JSON).unwrap();
    }
    let text = format!(
        r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "List", "types": {{ "List": {{ "fields": {{}} }}, "Item": {{ "fields": {{}} }}, "CommentThread": {COMMENT_THREAD_TYPE_DESCRIBED_JSON}, "Comment": {comment} }} }}"#
    );
    Arc::new(Schema::parse(&text).unwrap())
}

impl List {
    fn new(fault: Fault) -> Self {
        Self::keeping(fault, true)
    }

    fn keeping(fault: Fault, mentions: bool) -> Self {
        let (doc, ()) = KdmState::create_with(schema(mentions), DocId::new(), ActorId::random(), &Origin::system("open"), |tx| {
            tx.create("List", Map::new())?;
            for item in ITEMS {
                tx.create_with_id("Item", &ObjectId::from_string(item), Map::new())?;
            }
            Ok(())
        })
        .unwrap();
        Self { doc, role: Role::Edit, selected: None, history: Vec::new(), revision: 0, saved: 0, reopened: false, mentions, fault }
    }

    /// Runs `write` as one transaction of `origin` and answers its own refusal as it is.
    fn transact(&mut self, origin: &Origin, write: impl FnOnce(&mut Tx<'_>) -> crate::session::Result<Value>) -> Result<Value, String> {
        let mut refused = None;
        let ran = self.doc.transact(origin, |tx| {
            write(tx).map_err(|error| {
                refused = Some(error.to_string());
                KdmError::InvalidValue { ty: String::new(), field: String::new(), reason: String::new() }
            })
        });
        let answer = ran.map_err(|error| refused.unwrap_or_else(|| error.to_string()))?;
        self.history.extend(UndoScope::of(origin.kind));
        self.revision += 1;
        Ok(answer)
    }

    fn there(&self, id: &str) -> bool {
        self.doc.exists(&ObjectId::from_string(id))
    }

    /// `comment.list` as the engine answers it: its times in ticks.
    fn listed(&self, mut params: Value) -> Result<Value, String> {
        let filtered = params.as_object().is_some_and(|params| !params.is_empty());
        let author = params["author"].clone();
        if matches!(self.fault, Fault::IgnoresTheAuthor | Fault::FiltersByTheOpener) {
            params.as_object_mut().unwrap().remove("author");
        }
        let mut listed = comments::list(&self.doc, &params).map_err(|error| error.to_string())?;
        let threads = listed["threads"].as_array_mut().unwrap();
        if self.fault == Fault::AnswersNoFilter && filtered {
            threads.clear();
        }
        if self.fault == Fault::FiltersByTheOpener && author.is_string() {
            threads.retain(|thread| thread["comments"][0]["author"] == author);
        }
        let gone = |thread: &Value| !self.there(thread["anchor"]["ids"][0].as_str().unwrap());
        if self.fault == Fault::DropsWithItsPlace {
            threads.retain(|thread| !gone(thread));
        }
        for thread in threads.iter_mut() {
            if gone(thread) && self.fault != Fault::HidesThatItsPlaceIsGone {
                thread["orphaned"] = json!(true);
            }
            if gone(thread) && self.fault == Fault::DropsTheQuote {
                thread["anchor"].as_object_mut().unwrap().remove("quote");
            }
            if self.reopened && self.fault == Fault::ForgetsTheTime {
                thread["anchor"].as_object_mut().unwrap().remove("time");
            }
        }
        Ok(if self.fault == Fault::BareList { listed["threads"].take() } else { listed })
    }

    /// Runs a command in the engine: its times are ticks.
    fn engine(&mut self, caller: CommentCaller, command: &str, mut params: Value) -> Result<Value, String> {
        let (origin, mut scope) = match caller {
            Agent => (Origin::agent("person:local"), UndoScope::Agent),
            Person => (Origin::person("person:local"), UndoScope::Person),
        };
        match command {
            "comment.list" => return self.listed(params),
            "edit.undo" if self.fault == Fault::KeepsOnUndo => return Ok(json!({})),
            "edit.undo" => {
                if self.fault == Fault::OneHistory {
                    scope = self.history.pop().ok_or("nothing to undo")?;
                }
                let before = comments::list(&self.doc, &json!({})).unwrap();
                if !self.doc.undo_in(scope).map_err(|error| error.to_string())?.is_done() {
                    return Err("nothing to undo".into());
                }
                self.revision += 1;
                if self.fault == Fault::UndoTakesTheAnswers {
                    let after = comments::list(&self.doc, &json!({})).unwrap();
                    let shorter = |thread: &&Value| {
                        find(before["threads"].as_array().unwrap(), thread["id"].as_str().unwrap())
                            .is_some_and(|was| words(was).len() > words(thread).len())
                    };
                    for thread in after["threads"].as_array().unwrap().iter().filter(shorter) {
                        let id = ObjectId::from_string(text(thread, "id").trim_start_matches(THREAD));
                        self.doc.transact(&Origin::system("undo"), |tx| crate::kdm::comment::delete_thread(tx, &id)).unwrap();
                    }
                }
                return Ok(json!({}));
            }
            "item.delete" => {
                let id = ObjectId::from_string(params["id"].as_str().unwrap());
                return self.transact(&origin, |tx| tx.delete(&id).map(|()| json!({})).map_err(KitError::from));
            }
            _ => {}
        }
        let mut by = Caller::at(&origin, "2026-12-26T09:30:00Z").with_role(self.role);
        let agent = caller == Agent;
        let listed = comments::list(&self.doc, &json!({})).unwrap();
        let threads = listed["threads"].as_array().unwrap();
        let selected = self.selected.clone().unwrap_or(Value::Null);
        let fields = params.as_object_mut().unwrap();
        let mut answers = None;
        let on = fields.get("anchor").map_or(Value::Null, |anchor| anchor["ids"].clone());
        let there = threads.iter().find(|thread| command == "comment.add" && thread["anchor"]["ids"] == on).map(|thread| text(thread, "id"));
        match (self.fault, there) {
            (Fault::AnswersInTheThreadThere, Some(id)) => {
                let body = fields.get("body").cloned();
                self.engine(caller, "comment.reply", json!({ "id": id, "body": body }))?;
                return Ok(json!({ "id": id }));
            }
            (Fault::HoldsOneThread, Some(id)) if agent => {
                return Err(format!("invalid-params: the item has the thread {id}: comment.reply answers in it"));
            }
            (Fault::RefusesWithoutTheThread, Some(_)) if agent => return Err("invalid-params: the item has a comment".into()),
            _ => {}
        }
        match self.fault {
            Fault::TakesTheSelection if command == "comment.add" && !fields.contains_key("anchor") => {
                fields.insert("anchor".into(), selected);
            }
            Fault::TakesNullForTheSelection if fields.get("anchor") == Some(&Value::Null) => {
                fields.insert("anchor".into(), selected);
            }
            Fault::TakesNothingForTheSelection if fields.get("anchor") == Some(&json!({})) => {
                fields.insert("anchor".into(), selected);
            }
            Fault::TakesOn => {
                if let Some(on) = fields.remove("on") {
                    fields.insert("anchor".into(), json!({ "ids": on }));
                }
            }
            Fault::TakesAnotherForm => {
                if let Some(thread) = fields.remove("thread") {
                    fields.insert("id".into(), thread);
                }
            }
            Fault::TakesAll if fields.remove("all").is_some() => {
                fields.insert("id".into(), threads[0]["id"].clone());
            }
            Fault::TakesAName if fields.get("name").is_some_and(|name| !name.is_null()) => {
                by.name = fields.remove("name").and_then(|name| name.as_str().map(str::to_owned));
            }
            Fault::TakesWhoAsks if agent && matches!(command, "comment.edit" | "comment.move" | "comment.delete") => {
                if let Some(Value::String(author)) = fields.remove("author") {
                    by.principal = author;
                }
            }
            Fault::IgnoresANameOnResolve if command == "comment.resolve" => fields.retain(|key, _| !matches!(key.as_str(), "author" | "name")),
            Fault::WritesAsAnother if agent => by.principal = "agent:somebody".into(),
            Fault::DropsMentions => {
                fields.remove("mentions");
            }
            Fault::AnyoneEdits if command == "comment.edit" => {
                let theirs =
                    threads.iter().flat_map(|thread| thread["comments"].as_array().unwrap()).find(|held| fields.get("id") == Some(&held["id"]));
                by.principal = theirs.map_or_else(|| by.principal.clone(), |held| text(held, "author"));
            }
            Fault::AnswersAndDoesNothing if self.role == Role::Comment && command == "comment.edit" => answers = Some(json!({})),
            Fault::IgnoresTheRole => by.role = Role::Edit,
            Fault::OpenerOwnsTheThread if by.role == Role::Comment && matches!(command, "comment.delete" | "comment.move") => {
                let thread = threads.iter().find(|thread| fields.get("id") == Some(&thread["id"]));
                if thread.is_some_and(|thread| thread["comments"][0]["author"] == by.principal) {
                    by.role = Role::Edit;
                }
            }
            Fault::FirstTakesTheThread if command == "comment.delete" => {
                if let Some(thread) = threads.iter().find(|thread| fields.get("id") == Some(&thread["comments"][0]["id"])) {
                    fields.insert("id".into(), thread["id"].clone());
                }
            }
            Fault::SwallowsTheReply if command == "comment.reply" => {
                let thread = threads.iter().find(|thread| fields.get("id") == Some(&thread["id"]));
                if thread.is_some_and(|thread| !self.there(thread["anchor"]["ids"][0].as_str().unwrap())) {
                    answers = Some(json!({ "id": "comment:nowhere" }));
                }
            }
            _ => {}
        }
        if let Some(answer) = answers {
            return Ok(answer);
        }
        let anchors = Items { lenient: self.fault == Fault::TakesAPlaceThatIsGone };
        let ran = self.transact(&origin, |tx| comments::write(tx, command, &params, &by, &anchors));
        if ran.is_err() && agent {
            match self.fault {
                Fault::CountsARefusal => self.revision += 1,
                Fault::RecordsARefusal => {
                    self.doc.transact(&origin, |tx| tx.create("Item", Map::new())).unwrap();
                }
                _ => {}
            }
        }
        ran
    }

    /// `time` of an anchor, as `convert` has it.
    fn retime(anchor: &mut Value, convert: impl Fn(&Value) -> Value) {
        if let Some(time) = anchor.get_mut("time").filter(|time| time.is_number()) {
            *time = convert(time);
        }
    }
}

impl CommentKit for List {
    fn places(&mut self) -> Result<CommentPlaces, String> {
        Ok(CommentPlaces {
            anchor: place("milk", 1.5),
            elsewhere: place("bread", 0.25),
            orphan: Orphan::After(vec![("item.delete".into(), json!({ "id": "milk" }))]),
        })
    }

    /// An agent's times are seconds on the way in and out, as Kition's tools have them.
    fn run(&mut self, caller: CommentCaller, command: &str, mut params: Value) -> Result<Value, CommentRefusal> {
        let misread = self.fault == Fault::MisreadsTheTime;
        if caller == Agent
            && let Some(anchor) = params.get_mut("anchor")
        {
            Self::retime(
                anchor,
                |time| if misread { json!(time.as_f64().unwrap() as i64) } else { json!(Tick::from_seconds_value(time).unwrap().ticks()) },
            );
        }
        let mut answer = self.engine(caller, command, params).map_err(|words| {
            let refusal = CommentRefusal::new(words, "command-failed");
            if self.fault == Fault::RefusesByAnotherCode { CommentRefusal { code: "command-failed".into(), ..refusal } } else { refusal }
        })?;
        if caller == Agent {
            for thread in answer.get_mut("threads").and_then(Value::as_array_mut).into_iter().flatten() {
                Self::retime(&mut thread["anchor"], |ticks| Tick::from_value(ticks).unwrap().seconds_value());
            }
        }
        Ok(if self.fault == Fault::AnswersNull && answer == json!({}) { Value::Null } else { answer })
    }

    fn describe(&mut self) -> Result<Option<Value>, String> {
        let mut described = batch::describe(&self.doc);
        if self.fault == Fault::WritesByABatch {
            described["types"]["Comment"].as_object_mut().unwrap().remove("readOnly");
        }
        Ok(Some(described))
    }

    fn batch(&mut self, ops: Value) -> Result<Value, CommentRefusal> {
        if self.fault == Fault::WritesByABatch {
            let (agent, thread) = (Origin::agent("person:local"), self.doc.objects_of_type("CommentThread").remove(0));
            return self
                .transact(&agent, |tx| Ok(tx.set(&thread, "resolved", json!(true)).map(|()| Value::Null)?))
                .map_err(|words| CommentRefusal::new(words, "failed"));
        }
        let request = json!({ "ops": ops, "origin": { "kind": "agent", "principal": "person:local" } });
        batch::run(&mut KdmStateTarget(&mut self.doc), &request)
            .map_err(|error| CommentRefusal { code: error.code.as_str().into(), words: error.message })
    }

    fn state(&mut self) -> Result<Value, String> {
        Ok(json!({ "revision": self.revision, "dirty": self.revision != self.saved }))
    }

    fn set_role(&mut self, role: Role) -> Result<(), String> {
        self.role = role;
        Ok(())
    }

    fn select(&mut self, place: &CommentPlace) -> Result<Selected, String> {
        self.selected = Some(place.for_editor());
        Ok(Selected::Yes)
    }

    fn reopen(&mut self) -> Result<(), String> {
        if self.fault == Fault::Forgets {
            *self = Self::keeping(self.fault, self.mentions);
            return Ok(());
        }
        let bytes = self.doc.snapshot().map_err(|error| error.to_string())?;
        self.doc = KdmState::load(schema(self.mentions), &bytes, ActorId::random()).map_err(|error| error.to_string())?;
        (self.saved, self.reopened) = (self.revision, true);
        Ok(())
    }
}

/// The shared implementation keeps the contract, a kit adding only that a place is gone; one whose
/// comments keep no mentions, and one whose places hold one thread, say so and keep it too.
#[test]
fn the_shared_comment_commands_keep_the_contract() {
    for (fault, mentions) in [(Fault::None, true), (Fault::None, false), (Fault::HoldsOneThread, true)] {
        check_comments(|| Ok(List::keeping(fault, mentions))).unwrap_or_else(|failures| panic!("{fault:?}, mentions {mentions}: {failures:#?}"));
    }
}

/// Each way a kit answered an agent wrongly is a failure of its part, in words that say what is
/// wrong: another author's reply deleted with the first comment, a comment put on the person's
/// selection, `null` for `{}`, a bare list. The words stand in this order; `…` is anything between.
#[test]
fn each_way_to_go_wrong_is_a_failure_of_its_part() {
    for (fault, part, says) in [
        (Fault::AnswersNull, "answers", "comment.edit answers null, not {}"),
        (Fault::BareList, "answers", "not {\"threads\": [...]}"),
        (Fault::AnswersAndDoesNothing, "rights of a commenter", "a commenter's edit of their own reply left"),
        (Fault::AnswersAndDoesNothing, "rights of a commenter over their own", "after the edit of comment:"),
        (Fault::WritesAsAnother, "answers", "the comments are by [\"agent:local\", \"agent:local\"], and are listed as by"),
        (Fault::MisreadsTheTime, "answers", "after comment.add the anchor reads"),
        (Fault::MisreadsTheTime, "answers", "after comment.move the anchor reads"),
        (Fault::MisreadsTheTime, "reopen", "after a save and an open the anchor reads"),
        (Fault::AnswersInTheThreadThere, "a second thread", "the thread that was there"),
        (Fault::AnswersInTheThreadThere, "a second thread", "changed that thread"),
        (Fault::RefusesWithoutTheThread, "a second thread", "is refused without naming thread:"),
        (Fault::IgnoresTheAuthor, "filters", "comment.list {\"author\":\"person:nobody\"} lists"),
        (Fault::AnswersNoFilter, "filters", "comment.list {\"resolved\":true} lists [], not"),
        (Fault::FiltersByTheOpener, "filters", "comment.list {\"author\":\"person:local\"} lists [], not"),
        (Fault::DropsMentions, "mentions", "the mentions of comment.add were dropped without a word"),
        (Fault::TakesTheSelection, "refusals", "comment.add {\"body\":\"Where?\"} ran"),
        (Fault::TakesNullForTheSelection, "refusals", "comment.add … \"anchor\":null … ran and answered"),
        (Fault::TakesNothingForTheSelection, "refusals", "comment.add … \"anchor\":{} … ran and answered"),
        (Fault::TakesOn, "refusals", "comment.add … \"on\":[\"milk\"] … ran and answered"),
        (Fault::TakesAnotherForm, "refusals", "it is refused as [\"invalid-params\"], naming \"id\""),
        (Fault::TakesAll, "refusals", "comment.delete {\"all\":true} ran"),
        (Fault::TakesAName, "refusals", "it is refused as [\"invalid-params\"], naming \"name\""),
        (Fault::TakesWhoAsks, "refusals", "comment.delete … \"author\":\"person:local\" … ran and answered"),
        (Fault::TakesWhoAsks, "rights of an editor", "naming \"author\""),
        (Fault::TakesWhoAsks, "rights of a commenter", "naming \"author\""),
        (Fault::IgnoresANameOnResolve, "refusals", "comment.resolve … \"name\" … ran and answered"),
        (Fault::RefusesByAnotherCode, "refusals", "is refused as [command-failed]"),
        (Fault::RefusesByAnotherCode, "rights of a viewer", "not as [\"read-only\"]"),
        (Fault::CountsARefusal, "refusals", "was refused and left the document"),
        (Fault::RecordsARefusal, "refusals", "a refusal is a step of the undo history"),
        (Fault::FirstTakesTheThread, "delete", "deleting the first comment took the thread with its replies"),
        (Fault::AnyoneEdits, "rights of an editor", "naming \"only its author\""),
        (Fault::IgnoresTheRole, "rights of a commenter", "naming \"only its author\""),
        (Fault::IgnoresTheRole, "rights of a viewer", "it is refused as [\"read-only\"]"),
        (Fault::OpenerOwnsTheThread, "rights of a commenter over an answered thread", "comment.delete … ran and answered"),
        (Fault::OpenerOwnsTheThread, "rights of a commenter over an answered thread", "comment.move … ran and answered"),
        (Fault::WritesByABatch, "a batch", "`model.describe` does not say that `Comment` is read-only"),
        (Fault::WritesByABatch, "a batch", "the batch … \"op\":\"text.set\" … ran and answered"),
        (Fault::Forgets, "reopen", "is not there after a save and an open"),
        (Fault::ForgetsTheTime, "reopen", "after a save and an open the anchor reads"),
        (Fault::KeepsOnUndo, "undo", "an undo left the comment the agent had just written"),
        (Fault::OneHistory, "undo", "the agent's undo took the person's thread, which came after its own"),
        (Fault::UndoTakesTheAnswers, "undo", "the agent's undo took the person's answer with its own comment"),
        (Fault::DropsWithItsPlace, "orphan", "the thread went with its place"),
        (Fault::HidesThatItsPlaceIsGone, "orphan", "is not `orphaned`"),
        (Fault::DropsTheQuote, "orphan", "lost the `quote` of its anchor"),
        (Fault::SwallowsTheReply, "orphan", "is not in it"),
        (Fault::TakesAPlaceThatIsGone, "orphan", "comment.add … \"Too late\" … ran and answered"),
        (Fault::TakesAPlaceThatIsGone, "orphan", "comment.move … ran and answered"),
    ] {
        let failures = check_comments(|| Ok(List::new(fault))).err().unwrap_or_default();
        let said = |failure: &String| {
            let mut rest = failure.strip_prefix(&format!("{part}: "))?;
            for words in says.split(" … ") {
                rest = rest.split_once(words)?.1;
            }
            Some(())
        };
        assert!(failures.iter().any(|failure| said(failure).is_some()), "{fault:?}: {failures:#?}");
    }
}

/// What a kit says of itself instead of showing it is told apart: how its anchor's object goes, or why
/// nothing can go, shown by a deletion the thread stays after; why it has no selection; that its
/// comments are no undo steps.
#[test]
fn a_kit_says_why_a_part_does_not_apply() {
    #[derive(Clone)]
    struct Says {
        orphan: Orphan,
        selects: Result<Selected, String>,
        undoes: bool,
    }
    struct Told(List, Says);
    impl CommentKit for Told {
        fn places(&mut self) -> Result<CommentPlaces, String> {
            Ok(CommentPlaces { orphan: self.1.orphan.clone(), ..self.0.places()? })
        }
        fn run(&mut self, caller: CommentCaller, command: &str, params: Value) -> Result<Value, CommentRefusal> {
            self.0.run(caller, command, params)
        }
        fn describe(&mut self) -> Result<Option<Value>, String> {
            self.0.describe()
        }
        fn batch(&mut self, ops: Value) -> Result<Value, CommentRefusal> {
            self.0.batch(ops)
        }
        fn state(&mut self) -> Result<Value, String> {
            self.0.state()
        }
        fn set_role(&mut self, role: Role) -> Result<(), String> {
            self.0.set_role(role)
        }
        fn select(&mut self, _place: &CommentPlace) -> Result<Selected, String> {
            self.1.selects.clone()
        }
        fn reopen(&mut self) -> Result<(), String> {
            self.0.reopen()
        }
        fn undoes(&self) -> bool {
            self.1.undoes
        }
    }
    let delete = |item: &str| vec![("item.delete".to_owned(), json!({ "id": item }))];
    let fine = Says { orphan: Orphan::After(delete("milk")), selects: Ok(Selected::Yes), undoes: true };
    let failures = |says: &Says, fault| check_comments(|| Ok(Told(List::new(fault), says.clone()))).err().unwrap_or_default();
    let one = |says: &Says, fault, expected: &str| {
        let failures = failures(says, fault);
        assert!(failures.len() == 1 && failures[0].starts_with(expected), "{expected}: {failures:#?}");
    };
    assert_eq!(failures(&fine, Fault::None), Vec::<String>::new());

    one(&Says { orphan: Orphan::After(Vec::new()), ..fine.clone() }, Fault::None, "orphan: the kit names no step");
    // Nothing goes with the bread, so the thread on the milk stays: a kit where that is all there is to delete.
    let never = |why, after| Says { orphan: Orphan::Never { why, after }, ..fine.clone() };
    assert_eq!(failures(&never("a comment is on a point", delete("bread")), Fault::None), Vec::<String>::new());
    one(&never("", delete("bread")), Fault::None, "orphan: the kit says that nothing");
    one(&never("a comment is on a point", Vec::new()), Fault::None, "orphan: the kit says that nothing");
    // "The file keeps a comment inside its page" is no reason: the page's words go with the page.
    one(&never("the file keeps a comment inside its page", delete("milk")), Fault::DropsWithItsPlace, "orphan: the thread went with its place");
    one(&never("the file keeps a comment inside its page", delete("milk")), Fault::None, "orphan: the kit says that nothing a comment is on can go");

    let selects = |selects| Says { selects, ..fine.clone() };
    assert_eq!(failures(&selects(Ok(Selected::Never("a sheet of paper has no selection"))), Fault::None), Vec::<String>::new());
    one(&selects(Ok(Selected::Never(" "))), Fault::None, "refusals: the kit does not say why it has no selection");
    one(&selects(Err("no such item".into())), Fault::None, "refusals: cannot select what the anchor is on: no such item");

    let kept = Says { undoes: false, ..fine.clone() };
    assert_eq!(failures(&kept, Fault::KeepsOnUndo), Vec::<String>::new());
    let undone = failures(&kept, Fault::None);
    assert!(undone.iter().any(|failure| failure.starts_with("undo: an undo took a comment")), "{undone:#?}");
}

/// A parameter's name is a word of its own in a refusal: `id` is not in `invalid`. A refusal's code is
/// the one its words begin with.
#[test]
fn a_refusal_names_a_parameter_as_a_word() {
    assert!(names("invalid-params: `id` is the thread's id", "id"));
    assert!(names("missing id", "id") && names("a thread's id starts with `thread:`", THREAD));
    assert!(!names("invalid-params: no such command", "id"));
    assert!(!names("invalid thread \"12\"", THREAD));
    let code = |words: &str| CommentRefusal::new(words, "command-disabled").code;
    assert_eq!(code("read-only: this document is open to view only"), "read-only");
    assert_eq!((code("the document is read-only"), code("note: nothing")), ("command-disabled".to_owned(), "command-disabled".to_owned()));
}

/// Two anchors are one when they say the same: a whole number written either way, a member left out or `null`.
#[test]
fn an_anchor_is_its_members() {
    assert!(same(&json!({ "point": { "x": 2 } }), &json!({ "point": { "x": 2.0 }, "label": null })));
    assert!(!same(&json!({ "ids": ["a"] }), &json!({ "ids": ["a"], "label": "A" })));
    assert!(!same(&json!({ "ids": ["a", "b"] }), &json!({ "ids": ["a"] })) && !same(&json!({ "time": 1.5 }), &json!({ "time": 1 })));
}
