// Copied from kition-sdk crates/kition-kit/src/comments.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The comment commands (`KitCommon 1.0` CM-C) in one implementation, for every kit: what they
//! take, what they answer, who a comment is written as and when, and how they refuse. A kit gives
//! only its anchor ([`Anchors`]): the anchor parameter's schema and the check of an anchor against
//! its document. Opt-in: nothing here runs until a kit lists [`commands`] in its catalogue and
//! sends the comment commands to [`write`] and [`list`]; a kit that does not keeps its own.
//!
//! One way for each thing (the agent interface standard, R1, R3):
//!
//! - A thread is `thread:<identity>` and a comment `comment:<identity>`, in what [`list`] reads,
//!   in every parameter and in every answer; the identity is the object's id in the KDM state.
//! - A command that makes an object answers `{ id }`: `comment.add` the new thread's, `comment.reply`
//!   the new comment's. The other writes answer `{}`; the call's receipt says what changed.
//! - One parameter names the object a command acts on, `id`: a thread for `comment.reply`,
//!   `comment.resolve` and `comment.move`, a comment for `comment.edit`, and either for
//!   `comment.delete` (a comment, or the whole thread).
//! - `comment.add` and `comment.move` name their place in `anchor`. An agent's without one is refused:
//!   the selection is a person's, and only the kit's own editor leaves `anchor` out to mean it.
//! - A comment is written as its caller and dated now ([`Caller`]). `author`, `name` and `created`
//!   are for the host's own person (an import, the editor naming its person): any other caller that
//!   gives one is refused, whatever its value, and Kition's agent tools close the three to agents.
//! - One permission rule, by the caller's [`Role`] (the host's permission for the person: `edit`,
//!   `comment` or `view`): both who may edit and who may comment write, reply, resolve and reopen;
//!   each changes the text of their own comments only; one
//!   who may edit deletes or moves any comment or thread, one who may comment only their own (a
//!   thread only when every comment in it is theirs); one who may only view changes nothing
//!   (`read-only`). Refusals of someone else's comment are `invalid-params: … only its author …`.
//!   A comment whose author is only a name (read from a file that keeps names, not user ids:
//!   [`is_own`]) is a person's own when that name is their display name ([`Caller::name`]). An agent
//!   and the person it acts for are two authors ([`author_of`]): neither changes the other's words.
//! - `comment.add`, `comment.reply` and `comment.edit` take the people the text mentions
//!   (`mentions`, `kdm.CommentMentions`: `{person, name, start, length}` in UTF-16 units of `body`),
//!   checked (inside the body, between characters, not overlapping, covering `@` and the name) and
//!   stored, for a kit whose `Comment` declares the field
//!   ([`crate::kdm::comment::COMMENT_MENTIONS_FIELD_JSON`]); [`list`] gives them back.
//!
//! The threads are the shared `CommentThread` and `Comment` objects ([`crate::kdm::comment`]):
//! a kit adds [`crate::kdm::comment::COMMENT_THREAD_TYPE_DESCRIBED_JSON`] and
//! [`crate::kdm::comment::COMMENT_TYPE_JSON`] to its schema, each with its tool id
//! ([`crate::kdm::comment::COMMENT_THREAD_TOOL_ID_JSON`], [`crate::kdm::comment::COMMENT_TOOL_ID_JSON`]
//! as the type's `"toolId"`), so that receipts, premises and queries name a thread and a comment by
//! the same `thread:…` and `comment:…` ids as these commands. Every write is one transaction, one
//! undo step of its caller.

use serde_json::{Map, Value, json};

use crate::KitCommand;
use crate::clock::{self, Civil};
use crate::kdm::comment::{self, CommentAnchor, NewComment};
use crate::kdm::comments_part::{CommentsRole, KitionComment, KitionComments};
use crate::kdm::{KdmState, ObjectId, Origin, OriginKind, Tx};
use crate::session::{KitError, Result};

pub mod quote;

/// The comment commands, in the order the catalogue lists them.
pub const COMMANDS: [&str; 7] = ["comment.list", "comment.add", "comment.reply", "comment.edit", "comment.resolve", "comment.move", "comment.delete"];

/// The comment commands that write (all but `comment.list`): what a kit lists in `kit.json`
/// `collaboration.comments.commands`.
pub const WRITES: [&str; 6] = ["comment.add", "comment.reply", "comment.edit", "comment.resolve", "comment.move", "comment.delete"];

/// The prefix of a thread's id: `thread:<identity>`.
pub const THREAD: &str = "thread:";
/// The prefix of a comment's id: `comment:<identity>`.
pub const COMMENT: &str = "comment:";

/// The longest comment, in characters.
pub const MAX_BODY: usize = 10_000;
/// The longest display name, in characters.
pub const MAX_NAME: usize = 200;

/// What a kit gives the comment commands: where a thread may be anchored in its documents.
pub trait Anchors {
    /// The `anchor` parameter's schema, as a [`KitCommand::schema`] property: the members of
    /// `kdm.CommentAnchor` the kit takes, each with its meaning in the kit (`page` the slide's id,
    /// `point` in points from its top-left corner), marked `"x-khp-type": "kdm.CommentAnchor"`.
    fn schema(&self) -> Value;
    /// The anchor as the parameter notation writes it, `{ page: string, point: { x, y } }`.
    fn notation(&self) -> String;
    /// The anchor `value` names in the document, as it is stored; refused (`invalid-params`, or
    /// `not-found` for an object or page the document does not have) with the one form the kit
    /// takes, which a caller can copy. `Null` is a person's `comment.add` without an anchor: the
    /// selection of the kit's own editor, or refused where the kit's editor always gives one. An
    /// agent's without one is refused before it comes here.
    fn check(&self, tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor>;
    /// Experimental ([`quote`]): the document's text in document order, one [`quote::Segment`] for
    /// each run of text an anchor's `range` can lie in (a paragraph, a cell, a shape's text), so
    /// that `comment.add` and `comment.move` take an anchor named by the text it quotes. [`write`]
    /// resolves such an anchor to `{ ids, field, range, quote, page? }` and gives that to
    /// [`Anchors::check`]. `None`, the default: the kit has no text to quote, and that form is
    /// refused with the forms the kit takes ([`Anchors::notation`]); an anchor that names its place
    /// by a member of its own (`ids`, a page's point, …) and has no `prefix`, `suffix` or
    /// `occurrence` is the kit's own (its `quote` the
    /// stored words of the place) and goes to [`Anchors::check`]. A kit that gives its text
    /// adds the form's members to its schema ([`quote::with_quote`]) and notation
    /// ([`quote::NOTATION`]).
    fn segments(&self, tx: &Tx<'_>) -> Result<Option<Vec<quote::Segment>>> {
        let _ = tx;
        Ok(None)
    }
}

/// The anchor of `comment.add` and `comment.move`: one named by the text it quotes resolved
/// through [`Anchors::segments`] (experimental, [`quote`]), then checked by the kit. Only a person's
/// may be missing (the kit's editor means the selection by it); an agent names the place.
fn anchor_of(tx: &Tx<'_>, command: &str, params: &Value, caller: &Caller, anchors: &dyn Anchors) -> Result<CommentAnchor> {
    let value = params.get("anchor").unwrap_or(&Value::Null);
    // `{}` and `{ "ids": null }` name no place either.
    let empty = value.is_null() || value.as_object().is_some_and(|members| members.values().all(Value::is_null));
    if empty && !caller.person {
        return Err(invalid(format!("{command} needs `anchor`, the place of the thread: {}. The selection is not used", anchors.notation())));
    }
    if !quote::is_quoted(value) {
        // Refuses `prefix`, `suffix` or `occurrence` beside a `range`.
        quote::parse(value)?;
        return anchors.check(tx, value);
    }
    let Some(segments) = anchors.segments(tx)? else {
        // A kit without text: an anchor that names its place by a member of its own (`ids`, a
        // page's point) and has none of the members
        // only this form reads is the kit's own, whose `quote` is the stored words of its place
        // (CM-C3; a table's cell quoted without a range); the kit's check reads it.
        if names_its_place(value) {
            return anchors.check(tx, value);
        }
        return Err(invalid(format!(
            "`anchor` names its place by quoted text (`quote` without `range`), which this kit's anchor does not take; it takes {}",
            anchors.notation()
        )));
    };
    let Some(query) = quote::parse(value)? else { return anchors.check(tx, value) };
    let found = quote::resolve(&segments, &query)?;
    anchors.check(tx, &found.value())
}

/// Whether `anchor` names its place by a member of its own beside its `quote` (`ids`, at least
/// one; a page and a point; any member the kit's anchor has but `quote` and `label`) and has none
/// of [`quote::INPUT_ONLY`]: the anchor of a kit without text, not the quoted-text form.
fn names_its_place(anchor: &Value) -> bool {
    let Some(members) = anchor.as_object() else { return false };
    let place = |(key, value): (&String, &Value)| match key.as_str() {
        "quote" | "label" => false,
        "ids" => value.as_array().is_some_and(|ids| !ids.is_empty()),
        _ => !value.is_null(),
    };
    members.iter().any(place) && quote::INPUT_ONLY.iter().all(|key| anchor.get(*key).is_none_or(Value::is_null))
}

/// What the caller may do with comments: the host's permission for the person the session serves
/// (`edit`, `comment`, `view`; the Kit UI protocol's `document.readOnly` and
/// `document.comments.canComment`, an embedding page's `identity.permissions`). An agent acting for
/// that person has their role. [`write`] applies the one rule (module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Role {
    /// May edit the document: writes, replies, resolves; edits their own comments; deletes and
    /// moves any comment or thread.
    #[default]
    Edit,
    /// May only comment: writes, replies, resolves; edits, deletes and moves only their own comments
    /// (a thread only when every comment in it is theirs).
    Comment,
    /// May only view: no comment write runs.
    View,
}

impl Role {
    /// The role named `edit`, `comment` or `view`; `None` for anything else.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "edit" => Some(Self::Edit),
            "comment" => Some(Self::Comment),
            "view" => Some(Self::View),
            _ => None,
        }
    }

    /// The role a module member names (`setCommentRole(role)`), refused in one sentence when it is
    /// not `edit`, `comment` or `view`.
    pub fn named(name: &str) -> std::result::Result<Self, String> {
        Self::parse(name).ok_or_else(|| format!("{name:?} is not a comment role: edit, comment or view"))
    }

    /// Its name: `edit`, `comment` or `view`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Comment => "comment",
            Self::View => "view",
        }
    }
}

/// Who runs a comment command, and now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The principal a comment is written as.
    pub principal: String,
    /// Whether the caller is a person who may name the author (an import, the host's own person
    /// writing as the principal the host knows them by). Agents and the system may not, and in a session
    /// nobody but the host's own person ([`Caller::serving`]).
    pub person: bool,
    /// Now, ISO 8601 UTC: the time of a comment written without `created`.
    pub now: String,
    /// The display name of a comment written without `name`: an agent's own name, the label of
    /// its origin (`claude-code-x3k9`, the host's `originLabel`, Kit Process Protocol section 6);
    /// a person's, the name the host gives them (`document.comments.name`, [`Caller::with_person_name`]).
    /// A comment whose author is only a name is a person's own when it is this name, never an
    /// agent's ([`is_own`]).
    pub name: Option<String>,
    /// What the caller may do with comments ([`Role`]): [`Role::Edit`] unless the session says
    /// otherwise ([`Caller::with_role`], [`crate::session::KitSession::comment_caller`]).
    pub role: Role,
}

impl Caller {
    /// The caller of a command run with `origin`, at [`now`].
    pub fn of(origin: &Origin) -> Self {
        Self::at(origin, now())
    }

    /// The caller of a command run with `origin`, at `now` (ISO 8601 UTC). An agent runs for the
    /// person the host serves (KHP A11: origin `agent`, principal `person:local` or the host's own id
    /// of them, `u_42`), but what it writes is its own: its comments are written as the agent of that
    /// person ([`author_of`]), whether or not the host names it (the name is only its display name,
    /// [`Caller::name`]).
    pub fn at(origin: &Origin, now: impl Into<String>) -> Self {
        Self {
            principal: author_of(origin),
            person: origin.kind == OriginKind::Person,
            now: now.into(),
            name: (origin.kind == OriginKind::Agent)
                .then(|| origin.label.clone())
                .flatten()
                .filter(|label| !label.trim().is_empty() && label != RUN_LABEL),
            role: Role::Edit,
        }
    }

    /// The same caller with the role `role`: what the host lets the person the session serves do.
    pub fn with_role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// The same caller with the display name `name` when the caller is a person (the name the host
    /// gives the person the session serves, `document.comments.name`); an agent keeps its own name.
    pub fn with_person_name(mut self, name: Option<&str>) -> Self {
        if self.person
            && let Some(name) = name.filter(|name| !name.trim().is_empty())
        {
            self.name = Some(name.to_owned());
        }
        self
    }

    /// The caller of a command run with `origin` in a session that serves the person named `name`
    /// (`document.comments.name`), with `role`: a person's comments carry that name, and so do
    /// those of an agent step the kit editor runs for the person (an `ai/run` step, [`RUN_LABEL`]:
    /// the page running commands as the person's agent names no agent); any other agent keeps its
    /// own name. What [`crate::session::KitSession::comment_caller`] answers.
    ///
    /// Only the host's own person, who runs the page (`person:local`), names the author of what they write
    /// (KitCommon CM-C5). One whose origin says who they are writes as that.
    pub fn serving(origin: &Origin, role: Role, name: Option<&str>) -> Self {
        let mut caller = Self::of(origin).with_role(role).with_person_name(name);
        caller.person &= origin.principal == LOCAL_PERSON;
        let run_for_person = origin.kind == OriginKind::Agent && origin.label.as_deref() == Some(RUN_LABEL);
        match name.filter(|name| run_for_person && !name.trim().is_empty()) {
            Some(name) => Self { name: Some(name.to_owned()), ..caller },
            None => caller,
        }
    }
}

/// The person who runs the page, as the origin of a command that names nobody else says them.
const LOCAL_PERSON: &str = "person:local";

/// The label of the origin the kit editor gives an agent's `ai/run` step (`useKitSession`): it
/// names no agent, so it is never a comment's display name; the comment takes the name of the
/// person the step runs for ([`Caller::serving`]).
pub const RUN_LABEL: &str = "ai/run";

/// The principal a comment by `origin` is written as ([`Caller::at`]). An agent's origin names the
/// person it acts for (KHP A11), and a comment it writes is not that person's: the agent of
/// `person:<p>` writes as `agent:<p>`, and that of any other id a host has for its person (`u_42`)
/// as `agent:<id>`. An agent named itself (`agent:helper`) writes as that, and one whose host names
/// nobody as `agent`. Any other origin writes as its principal. The one place that says so: a kit
/// with comment commands of its own asks it too.
pub fn author_of(origin: &Origin) -> String {
    let principal = origin.principal.as_str();
    if origin.kind != OriginKind::Agent || is_agent(principal) {
        return principal.to_owned();
    }
    match principal.strip_prefix("person:").unwrap_or(principal) {
        "" => AGENT.to_owned(),
        person => format!("{AGENT}:{person}"),
    }
}

/// The agent of a host that names nobody it acts for (`agentPort` without an identity).
const AGENT: &str = "agent";

/// Whether `principal` is an agent's ([`author_of`]): `agent`, or `agent:<id>`.
fn is_agent(principal: &str) -> bool {
    principal.strip_prefix(AGENT).is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

/// Now, ISO 8601 UTC to the second (`2026-12-10T09:30:00Z`), by the kits' one clock
/// ([`crate::clock::now`]).
pub fn now() -> String {
    iso(clock::now())
}

/// The time `millis` after 1970-01-01T00:00Z as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso(millis: i64) -> String {
    let at = Civil::of(millis);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", at.year, at.month, at.day, at.hour, at.minute, at.second)
}

/// A thread's id as callers read and write it: `thread:<identity>`.
pub fn thread_id(id: &ObjectId) -> String {
    format!("{THREAD}{}", id.as_str())
}

/// A comment's id as callers read and write it: `comment:<identity>`.
pub fn comment_id(id: &ObjectId) -> String {
    format!("{COMMENT}{}", id.as_str())
}

fn invalid(message: impl Into<String>) -> KitError {
    KitError::new(format!("invalid-params: {}", message.into()))
}

fn not_found(message: impl Into<String>) -> KitError {
    KitError::new(format!("not-found: {}", message.into()))
}

fn read_only(message: impl Into<String>) -> KitError {
    KitError::new(format!("read-only: {}", message.into()))
}

/// The author written on `comment` (empty when none is) and its display name, if any.
fn author_of_comment(tx: &Tx<'_>, comment: &ObjectId) -> (String, Option<String>) {
    let text = |field: &str| tx.get(comment, field).ok().and_then(|value| value.as_str().map(str::to_owned));
    (text("author").unwrap_or_default(), text("name").filter(|name| !name.is_empty()))
}

/// Whether a comment written by `author` with the display name `name` is the own comment of the
/// caller who writes as `who` with the display name `who_name` (KitCommon CM-C12, the document data
/// standard's name-only authors). An author that is a principal id (not empty, and not the comment's
/// name) is matched by id. An author that is only a name, as a file that keeps names and no user
/// ids gives it (empty, the same as `name`, or a comment without `name`), is matched by that name
/// (`name`, else `author`): the caller's own when it is `who_name`, or `who` itself. That is how a
/// person's own comments of an imported file are found; an agent ([`author_of`]) is matched by id
/// alone, whatever it is called: a name is no proof, and it may be the person's.
pub fn is_own(author: &str, name: Option<&str>, who: &str, who_name: Option<&str>) -> bool {
    if author == who {
        return true;
    }
    if is_agent(who) {
        return false;
    }
    let shown = name.filter(|name| !name.is_empty()).unwrap_or(author);
    let principal = !author.is_empty() && author != shown;
    !principal && !shown.is_empty() && (shown == who || who_name.is_some_and(|who_name| who_name == shown))
}

/// Refuses `comment` to a caller who is not its author ([`is_own`]): `does` is what they tried
/// (`changes`, `deletes`).
fn own(tx: &Tx<'_>, comment: &ObjectId, caller: &Caller, who: &str, does: &str) -> Result<()> {
    let (written, name) = author_of_comment(tx, comment);
    if !is_own(&written, name.as_deref(), who, caller.name.as_deref()) {
        return Err(invalid(format!("{} is {written:?}'s: only its author {does} it; comment.reply answers it", comment_id(comment))));
    }
    Ok(())
}

/// Refuses `thread` to a caller who may only comment, unless every comment in it is theirs: `does`
/// is what they tried (`deletes`, `moves`).
fn own_thread(tx: &Tx<'_>, thread: &ObjectId, caller: &Caller, who: &str, does: &str) -> Result<()> {
    if caller.role == Role::Edit {
        return Ok(());
    }
    for comment in tx.list_items(thread, "comments")? {
        if !tx.exists(&comment) {
            continue;
        }
        let (written, name) = author_of_comment(tx, &comment);
        if !is_own(&written, name.as_deref(), who, caller.name.as_deref()) {
            return Err(invalid(format!(
                "{} holds {}, {written:?}'s: one who may only comment {does} a thread only when its every comment is their own; only its author deletes that comment",
                thread_id(thread),
                comment_id(&comment)
            )));
        }
    }
    Ok(())
}

/// `params.mentions` (`kdm.CommentMentions`), or `None` when left out.
fn mentions_param(params: &Value) -> Result<Option<Vec<comment::CommentMention>>> {
    match params.get("mentions") {
        None | Some(Value::Null) => Ok(None),
        Some(value @ Value::Array(_)) => serde_json::from_value(value.clone()).map(Some).map_err(|error| {
            invalid(format!("`mentions` is a list of {{person, name, start, length}} (start and length in UTF-16 units of `body`): {error}"))
        }),
        Some(other) => Err(invalid(format!("`mentions` is {other}: a list of {{person, name, start, length}}"))),
    }
}

/// Why `mentions` are not the mentions of `body`, or `None`: each lies inside the body between
/// characters, none overlaps another ([`comment::CommentMention::problem`]), and each covers `@`
/// followed by its `name` (letter case aside, as the panel finds a typed mention).
pub fn mentions_problem(body: &str, mentions: &[comment::CommentMention]) -> Option<String> {
    comment::CommentMention::problem(body, mentions).or_else(|| comment::CommentMention::name_problem(body, mentions))
}

/// Stores the people `comment`'s text mentions, checked against its body ([`mentions_problem`]);
/// an empty list takes them out.
fn store_mentions(tx: &mut Tx<'_>, comment: &ObjectId, mentions: &[comment::CommentMention]) -> Result<()> {
    if let Some(problem) = mentions_problem(&tx.text(comment, "body")?, mentions) {
        return Err(invalid(format!("`mentions`: {problem}")));
    }
    if mentions.is_empty() && tx.get(comment, "mentions").ok().is_none_or(|value| value.is_null()) {
        return Ok(());
    }
    comment::set_mentions(tx, comment, mentions).map_err(|error| {
        invalid(format!("`mentions`: {error} (a kit keeps mentions when its `Comment` type declares the field `mentions`, `kdm.CommentMentions`)"))
    })
}

fn text<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(other) => Err(invalid(format!("`{key}` is {other}: a string"))),
    }
}

/// The parameters of a command that only the host's own person gives: who a comment is by, and when;
/// each with what is so without it.
const PERSONS: [(&str, &str); 3] = [
    ("name", "a comment carries its writer's own name"),
    ("author", "the caller is who writes, changes, moves or deletes"),
    ("created", "a comment is dated when it is written"),
];

/// The object `id` names in `command`, as its refusals say it.
fn id_of(command: &str) -> &'static str {
    match command {
        "comment.edit" => "the comment's, `comment:…`",
        "comment.delete" => "a comment's, `comment:…`, or a whole thread's, `thread:…`",
        _ => "the thread's, `thread:…`",
    }
}

/// Refuses a parameter `command` does not take, naming the ones it does. A caller who is not a
/// person gives none of those only a person gives ([`PERSONS`]), whatever the value: neither their
/// own name nor `null`. (`author` of `comment.list` is a filter: a read is anyone's.)
fn only(command: &str, params: &Value, takes: &[&str], person: bool) -> Result<()> {
    let named = || {
        let said = |take: &&str| if *take == "id" { format!("`id` ({})", id_of(command)) } else { format!("`{take}`") };
        takes.iter().filter(|take| person || persons(take).is_none()).map(said).collect::<Vec<_>>().join(", ")
    };
    let Some(fields) = params.as_object() else {
        return Err(invalid(format!("{command} takes an object of parameters ({})", named())));
    };
    if let Some(key) = fields.keys().find(|key| !takes.contains(&key.as_str())) {
        return Err(invalid(format!("{command} takes no `{key}`; it takes {}", named())));
    }
    if !person && let Some((key, so)) = fields.keys().find_map(|key| persons(key).map(|so| (key, so))) {
        return Err(invalid(format!("`{key}` is not yours to give, whatever its value: leave it out, {so}")));
    }
    Ok(())
}

/// What is so without `key`, for one of [`PERSONS`].
fn persons(key: &str) -> Option<&'static str> {
    PERSONS.iter().find(|(name, _)| *name == key).map(|(_, so)| *so)
}

/// The object `id` names, of the type `ty` (`CommentThread` or `Comment`), spelled `<prefix><identity>`.
fn named(tx: &Tx<'_>, params: &Value, prefix: &str, ty: &str) -> Result<ObjectId> {
    let what = if prefix == THREAD { "thread" } else { "comment" };
    let Some(id) = text(params, "id")? else {
        return Err(invalid(format!("`id` is the {what}'s id, `{prefix}…` as comment.list gives it")));
    };
    let Some(identity) = id.strip_prefix(prefix).filter(|identity| !identity.is_empty()) else {
        return Err(invalid(format!("`id` is {id:?}: a {what}'s id starts with `{prefix}` (`{{\"id\": \"{prefix}…\"}}`, as comment.list gives it)")));
    };
    let object = ObjectId::from_string(identity);
    // A thread whose every comment is gone (undone, each by its writer) is in no list, and so is no
    // thread to answer.
    let live = |object: &ObjectId| {
        ty != comment::COMMENT_THREAD_TYPE
            || tx.list_items(object, "comments").is_ok_and(|comments| comments.iter().any(|comment| tx.exists(comment)))
    };
    if !tx.exists(&object) || tx.object_type(&object).ok().as_deref() != Some(ty) || !live(&object) {
        return Err(not_found(format!("no {what} {id}; comment.list gives the ids")));
    }
    Ok(object)
}

/// The thread holding `comment`.
fn thread_of(tx: &Tx<'_>, comment: &ObjectId) -> Result<ObjectId> {
    for thread in tx.objects_of_type(comment::COMMENT_THREAD_TYPE) {
        if tx.list_items(&thread, "comments")?.contains(comment) {
            return Ok(thread);
        }
    }
    Err(not_found(format!("no thread holds {}; comment.list gives the ids", comment_id(comment))))
}

/// A comment's text: not blank, at most [`MAX_BODY`] characters.
fn body(params: &Value) -> Result<String> {
    let body = text(params, "body")?.ok_or_else(|| invalid("`body` is the comment's text, a string"))?;
    if body.trim().is_empty() {
        return Err(invalid("`body` is empty: write the comment's text"));
    }
    if body.chars().count() > MAX_BODY {
        return Err(invalid(format!("`body` is longer than {MAX_BODY} characters")));
    }
    Ok(body.to_owned())
}

/// What a shared comment write ([`WRITES`]) that names a thread or a comment by `id` reads of it,
/// by the same typed id the guard reads in others' changes: a thread's `resolved` and `anchor`
/// (`comment.reply`, `comment.resolve`, `comment.move`, `comment.delete` of a thread), and for the
/// delete, which takes every comment of the thread with it, its `comments` and what is in them, so
/// a reply the caller has not read is refused and not deleted; a comment's `body` (`comment.edit`,
/// `comment.delete` of a comment); never where it is. `None` for
/// `comment.add` (it makes a new thread and holds nothing), another command, or an id of
/// neither form. Kition states it for every kit with the shared commands
/// ([`with_premise`]), so a reply over another writer's resolve is refused, not written over it. Whom a
/// comment of the shared type mentions the host's guard adds, for the document's schema tells whether
/// it keeps that.
pub fn premise(command: &str, params: &Value) -> Option<crate::Premise> {
    if !WRITES.contains(&command) || command == "comment.add" {
        return None;
    }
    let id = params.get("id").and_then(Value::as_str)?;
    let fields: &[&str] = if id.starts_with(COMMENT) {
        &["body"]
    } else if id.starts_with(THREAD) && command == "comment.delete" {
        &["resolved", "anchor", "comments"]
    } else if id.starts_with(THREAD) {
        &["resolved", "anchor"]
    } else {
        return None;
    };
    Some(crate::Premise::on(json!(id)).fields(fields.iter().copied()).positions(Vec::<String>::new()))
}

/// `under`, the kit's answer for `command`, with the premise of a shared comment write
/// ([`premise`]) added unless the kit states one on the same object itself; `None` stays `None`
/// for every other command.
pub fn with_premise(command: &str, params: &Value, under: Option<crate::Under>) -> Option<crate::Under> {
    let Some(premise) = premise(command, params) else { return under };
    let mut under = under.unwrap_or_default();
    if !under.premises.iter().any(|stated| stated.id == premise.id) {
        under.premises.push(premise);
    }
    Some(under)
}

/// Whom a comment is written as: the caller. A person may name the principal they write as
/// ([`only`] refuses it from anyone else).
fn author(params: &Value, caller: &Caller) -> Result<String> {
    Ok(text(params, "author")?.map_or_else(|| caller.principal.clone(), str::to_owned))
}

/// Whether `text` is a time as comments keep it, `YYYY-MM-DDTHH:MM:SS` with optional fractions and
/// `Z` (ISO 8601 UTC). A kit with comment commands of its own asks it too.
pub fn is_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| bytes.get(range).is_some_and(|part| part.iter().all(u8::is_ascii_digit));
    let at = |index: usize, byte: u8| bytes.get(index) == Some(&byte);
    let fraction = bytes
        .get(19..bytes.len().saturating_sub(1))
        .is_some_and(|rest| rest.is_empty() || (rest.len() > 1 && rest.first() == Some(&b'.') && rest.iter().skip(1).all(u8::is_ascii_digit)));
    bytes.len() >= 20
        && digits(0..4)
        && at(4, b'-')
        && digits(5..7)
        && at(7, b'-')
        && digits(8..10)
        && at(10, b'T')
        && digits(11..13)
        && at(13, b':')
        && digits(14..16)
        && at(16, b':')
        && digits(17..19)
        && fraction
        && bytes.last() == Some(&b'Z')
}

fn new_comment(params: &Value, caller: &Caller) -> Result<NewComment> {
    let body = body(params)?;
    let author = author(params, caller)?;
    let name = match text(params, "name")? {
        Some(name) if name.chars().count() > MAX_NAME => return Err(invalid(format!("`name` is longer than {MAX_NAME} characters"))),
        Some(name) if !name.trim().is_empty() => Some(name.to_owned()),
        _ => caller.name.clone(),
    };
    let created = match text(params, "created")? {
        Some(created) if !is_time(created) => return Err(invalid(format!("`created` is {created:?}: ISO 8601 UTC, `2026-12-10T09:30:00Z`"))),
        Some(created) => created.to_owned(),
        None => caller.now.clone(),
    };
    Ok(NewComment { author, name, body, created: Some(created) })
}

fn resolved_flag(params: &Value) -> Result<bool> {
    match params.get("resolved") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(other) => Err(invalid(format!("`resolved` is {other}: true, or false to open the thread again"))),
    }
}

/// Runs the comment write `command` (one of [`WRITES`]) in the transaction, as `caller`.
pub fn write(tx: &mut Tx<'_>, command: &str, params: &Value, caller: &Caller, anchors: &dyn Anchors) -> Result<Value> {
    let failed = |error: crate::kdm::KdmError| invalid(error.to_string());
    if caller.role == Role::View && WRITES.contains(&command) {
        return Err(read_only(format!("{command} changes comments, and this document is open to view only")));
    }
    match command {
        "comment.add" => {
            only(command, params, &["anchor", "body", "name", "author", "created", "mentions"], caller.person)?;
            let anchor = anchor_of(tx, command, params, caller, anchors)?;
            let first = new_comment(params, caller)?;
            let mentions = mentions_param(params)?;
            let (thread, written) = comment::add_thread(tx, &anchor, &first).map_err(failed)?;
            if let Some(mentions) = mentions {
                store_mentions(tx, &written, &mentions)?;
            }
            Ok(json!({ "id": thread_id(&thread) }))
        }
        "comment.reply" => {
            only(command, params, &["id", "body", "name", "author", "created", "mentions"], caller.person)?;
            let thread = named(tx, params, THREAD, comment::COMMENT_THREAD_TYPE)?;
            let reply = new_comment(params, caller)?;
            let mentions = mentions_param(params)?;
            let id = comment::reply(tx, &thread, &reply).map_err(failed)?;
            if let Some(mentions) = mentions {
                store_mentions(tx, &id, &mentions)?;
            }
            Ok(json!({ "id": comment_id(&id) }))
        }
        "comment.edit" => {
            only(command, params, &["id", "body", "author", "mentions"], caller.person)?;
            let comment = named(tx, params, COMMENT, comment::COMMENT_TYPE)?;
            let body = body(params)?;
            let who = author(params, caller)?;
            // Whoever may edit the document changes only their own comments' text, as does a commenter.
            own(tx, &comment, caller, &who, "changes")?;
            let mentions = mentions_param(params)?;
            let length = tx.text_len(&comment, "body")?;
            if length > 0 {
                tx.text_delete(&comment, "body", 0, length)?;
            }
            tx.text_insert(&comment, "body", 0, &body)?;
            // The new text's mentions replace the old ones, whose places were in the old text: none
            // when left out.
            store_mentions(tx, &comment, &mentions.unwrap_or_default())?;
            Ok(json!({}))
        }
        "comment.resolve" => {
            only(command, params, &["id", "resolved"], caller.person)?;
            let thread = named(tx, params, THREAD, comment::COMMENT_THREAD_TYPE)?;
            comment::set_resolved(tx, &thread, resolved_flag(params)?).map_err(failed)?;
            Ok(json!({}))
        }
        "comment.move" => {
            only(command, params, &["id", "anchor", "author"], caller.person)?;
            let thread = named(tx, params, THREAD, comment::COMMENT_THREAD_TYPE)?;
            let who = author(params, caller)?;
            own_thread(tx, &thread, caller, &who, "moves")?;
            let anchor = anchor_of(tx, command, params, caller, anchors)?;
            tx.set(&thread, "anchor", serde_json::to_value(&anchor).map_err(|error| invalid(error.to_string()))?)?;
            Ok(json!({}))
        }
        "comment.delete" => {
            only(command, params, &["id", "author"], caller.person)?;
            let who = author(params, caller)?;
            match text(params, "id")? {
                Some(id) if id.starts_with(COMMENT) => {
                    let comment = named(tx, params, COMMENT, comment::COMMENT_TYPE)?;
                    if caller.role != Role::Edit {
                        own(tx, &comment, caller, &who, "deletes")?;
                    }
                    let thread = thread_of(tx, &comment)?;
                    comment::delete_comment(tx, &thread, &comment).map_err(failed)?;
                }
                Some(id) if id.starts_with(THREAD) => {
                    let thread = named(tx, params, THREAD, comment::COMMENT_THREAD_TYPE)?;
                    own_thread(tx, &thread, caller, &who, "deletes")?;
                    comment::delete_thread(tx, &thread).map_err(failed)?;
                }
                other => {
                    let got = other.map_or_else(|| "missing".to_owned(), |id| format!("{id:?}"));
                    return Err(invalid(format!(
                        "`id` is {got}: a comment (`comment:…`) or a whole thread (`thread:…`), as comment.list gives them"
                    )));
                }
            }
            Ok(json!({}))
        }
        other => Err(invalid(format!("{other} is not a comment write ({})", WRITES.join(", ")))),
    }
}

/// `comment.list { resolved?, author? }` → `{ threads }`, oldest first: each thread's `id`,
/// `anchor` as stored, `resolved`, and its comments in order (`id`, `author`, `name?`, `body`,
/// `created?`, `mentions?`: the people its text mentions, `kdm.CommentMentions`, for a kit that keeps
/// them). Its threads are what the comments part holds ([`crate::kdm::comments_part`]). A kit adds
/// `orphaned: true` to a thread whose place is gone from the document (CM-C4), which only it can tell.
pub fn list(kdm_state: &KdmState, params: &Value) -> Result<Value> {
    only("comment.list", params, &["resolved", "author"], true)?;
    let resolved = match params.get("resolved") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(other) => return Err(invalid(format!("`resolved` is {other}: true for resolved threads, false for open ones"))),
    };
    let author = text(params, "author")?;
    let threads: Vec<Value> = comment::threads(kdm_state)?
        .iter()
        .filter(|thread| resolved.is_none_or(|wanted| thread.resolved == wanted))
        .filter(|thread| author.is_none_or(|author| thread.comments.iter().any(|comment| comment.author == author)))
        .map(|thread| {
            let comments: Vec<Value> = thread
                .comments
                .iter()
                .map(|comment| {
                    let mut out = Map::new();
                    out.insert("id".into(), json!(comment_id(&comment.id)));
                    out.insert("author".into(), json!(comment.author));
                    if let Some(name) = &comment.name {
                        out.insert("name".into(), json!(name));
                    }
                    out.insert("body".into(), json!(comment.body));
                    // A comment whose time is not known has no `created` (left out, not null).
                    if let Some(created) = &comment.created {
                        out.insert("created".into(), json!(created));
                    }
                    // The people it mentions, for a kit that keeps them; left out when none.
                    if !comment.mentions.is_empty() {
                        out.insert("mentions".into(), json!(comment.mentions));
                    }
                    Value::Object(out)
                })
                .collect();
            json!({ "id": thread_id(&thread.id), "anchor": thread.anchor, "resolved": thread.resolved, "comments": comments })
        })
        .collect();
    Ok(json!({ "threads": threads }))
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn required(mut node: Value) -> Value {
    if let Some(object) = node.as_object_mut() {
        object.insert("required".into(), json!(true));
    }
    node
}

/// Editor navigation for kits whose canvas is positioned by the editor. These are reads,
/// separate from the seven commands that work with the KDM state.
pub const NAVIGATION: [&str; 3] = ["comment.goto", "comment.next", "comment.previous"];

/// The editor selects the returned thread and shows its live anchor. An agent already has
/// those anchors in comment.list, so kits keep these commands in agent.editorOnly.
pub fn navigation_commands() -> Vec<KitCommand> {
    let descriptions = [
        ("Go to Comment", "Show the thread named by id, including a resolved thread."),
        ("Next Comment", "Show the next open thread after id, or the first if omitted. Wraps at the end."),
        ("Previous Comment", "Show the previous open thread before id, or the last if omitted. Wraps at the start."),
    ];
    NAVIGATION
        .into_iter()
        .zip(descriptions)
        .map(|(id, (title, action))| {
            let direct = id == "comment.goto";
            let thread = string("The thread id from comment.list");
            KitCommand {
                id: id.into(),
                title: title.into(),
                description: format!(
                    "{action} Returns its id and anchor in comment.list order, skipping missing anchors. An empty traversal returns {{}}."
                ),
                params: Some(if direct { "{ id: string }" } else { "{ id?: string }" }.into()),
                schema: Some(json!({"id": if direct { required(thread) } else { thread }})),
                output_schema: Some(json!({"type":"object", "additionalProperties":false, "properties":{
                    "id": {"type":"string", "description":"The selected thread's id"},
                    "anchor": {"type":"json", "description":"The selected thread's current anchor"}
                }})),
                enabled: true,
                mutates: false,
                ..Default::default()
            }
        })
        .collect()
}

/// Resolve a visit against the kit's full comment.list answer, including its own orphan
/// check and relocated anchors. The editor keeps the selection. No history or shared state
/// changes. A known resolved or orphaned thread is still a valid starting point.
pub fn navigate(command: &str, params: &Value, listed: &Value) -> Result<Value> {
    only(command, params, &["id"], true)?;
    let threads = listed.get("threads").and_then(Value::as_array).ok_or_else(|| invalid("comment.list must answer with threads"))?;
    let start = text(params, "id")?
        .map(|id| {
            threads
                .iter()
                .position(|thread| thread.get("id").and_then(Value::as_str) == Some(id))
                .ok_or_else(|| not_found(format!("no thread {id}; comment.list gives the ids")))
        })
        .transpose()?;
    let live = |thread: &Value| thread.get("orphaned") != Some(&Value::Bool(true)) && thread.get("anchor").is_some_and(Value::is_object);
    let open = |thread: &&Value| live(thread) && thread.get("resolved") != Some(&Value::Bool(true));
    let selected = match command {
        "comment.goto" => {
            let index = start.ok_or_else(|| invalid("comment.goto needs the thread's `id` from comment.list"))?;
            Some(threads.get(index).filter(|t| live(t)).ok_or_else(|| not_found("the thread's anchor is gone"))?)
        }
        "comment.next" => {
            let (before, after) = threads.split_at(start.map_or(0, |index| index + 1));
            after.iter().chain(before).find(open)
        }
        "comment.previous" => {
            let (before, after) = threads.split_at(start.unwrap_or(threads.len()));
            before.iter().rev().chain(after.iter().rev()).find(open)
        }
        _ => return Err(invalid(format!("unknown comment navigation command {command}"))),
    };
    Ok(match selected {
        Some(thread) => json!({"id": thread.get("id"), "anchor": thread.get("anchor")}),
        None => json!({}),
    })
}

/// The comment commands as a kit's catalogue lists them ([`COMMANDS`]): what each does, its
/// parameters (the anchor's from `anchors`) and its answer.
pub fn commands(anchors: &dyn Anchors) -> Vec<KitCommand> {
    let anchor = anchors.notation();
    // Whether an anchor holds a time: `comment.list` then marks its anchors as the parameters are
    // marked, so an agent reads back the seconds it wrote.
    let timed = anchors.schema().pointer("/properties/time").is_some();
    let thread = || required(string("The thread's id, `thread:…` as comment.list gives it"));
    let author = || string("The principal it is written as: the caller. Only the host's own person names it");
    let created = || string("When it was written, ISO 8601 UTC: now. Only the host's own person names it");
    let acting = || string("The principal acting: the caller. Only the host's own person names it");
    let mentions = || {
        json!({ "type": "array", "x-khp-type": "kdm.CommentMentions", "description": "The people `body` mentions, in the order they appear: each one's `person` id (the host's), `name`, and the `@Name` it covers in `body` (`start`, `length`, in UTF-16 code units, inside the body, not overlapping)", "items": { "type": "object", "additionalProperties": false, "properties": {
            "person": { "type": "string", "required": true },
            "name": { "type": "string", "required": true },
            "start": { "type": "integer", "required": true },
            "length": { "type": "integer", "required": true },
        } } })
    };
    let rows: [(&str, &str, &str, String, Value); 7] = [
        (
            "comment.list",
            "List comment threads",
            "Lists the comment threads with their anchors, resolved state and comments (with the people each mentions), oldest first: the `thread:…` and `comment:…` ids the other comment commands take. Changes nothing.",
            "{ resolved?: boolean, author?: string }".to_owned(),
            json!({
                "resolved": { "type": "boolean", "description": "Only resolved threads (true) or only open ones (false)" },
                "author": string("Only threads with a comment by this principal"),
            }),
        ),
        (
            "comment.add",
            "Add a comment",
            "Starts a comment thread at `anchor` with its first comment and answers the thread's id, `{id: \"thread:…\"}`.",
            format!("{{ anchor: {anchor}, body: string, name?: string, author?: string, created?: string, mentions?: CommentMentions }}"),
            json!({
                "anchor": required(anchors.schema()),
                "body": required(string("The comment's text")),
                "name": string("The author's display name: the caller's own. Only the host's own person gives it"),
                "author": author(),
                "created": created(),
                "mentions": mentions(),
            }),
        ),
        (
            "comment.reply",
            "Reply to a comment",
            "Adds a comment at the end of the thread `id` and answers its id, `{id: \"comment:…\"}`.",
            "{ id: string, body: string, name?: string, author?: string, created?: string, mentions?: CommentMentions }".to_owned(),
            json!({
                "id": thread(),
                "body": required(string("The reply's text")),
                "name": string("The author's display name: the caller's own. Only the host's own person gives it"),
                "author": author(),
                "created": created(),
                "mentions": mentions(),
            }),
        ),
        (
            "comment.edit",
            "Edit a comment",
            "Changes the text of the comment `id` (`comment:…`) and the people it mentions (none when `mentions` is left out); only its author changes it.",
            "{ id: string, body: string, author?: string, mentions?: CommentMentions }".to_owned(),
            json!({
                "id": required(string("The comment's id, `comment:…` as comment.list gives it")),
                "body": required(string("The comment's new text")),
                "author": author(),
                "mentions": mentions(),
            }),
        ),
        (
            "comment.resolve",
            "Resolve a comment thread",
            "Marks the thread `id` resolved, or open again with `resolved: false`.",
            "{ id: string, resolved?: boolean }".to_owned(),
            json!({
                "id": thread(),
                "resolved": { "type": "boolean", "description": "false opens the thread again (true by default)" },
            }),
        ),
        (
            "comment.move",
            "Move a comment thread",
            "Anchors the thread `id` at another place. One who may only comment moves only a thread whose every comment is their own.",
            format!("{{ id: string, anchor: {anchor}, author?: string }}"),
            json!({ "id": thread(), "anchor": required(anchors.schema()), "author": acting() }),
        ),
        (
            "comment.delete",
            "Delete a comment",
            "Deletes the comment `id` (`comment:…`; deleting a thread's last comment deletes the thread) or the whole thread (`thread:…`). One who may edit the document deletes any; one who may only comment deletes their own comments, and a thread only when its every comment is their own.",
            "{ id: string, author?: string }".to_owned(),
            json!({ "id": required(string("A comment's id (`comment:…`), or a thread's (`thread:…`) to delete it whole")), "author": acting() }),
        ),
    ];
    rows.into_iter()
        .map(|(id, title, description, params, schema)| KitCommand {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            output_schema: Some(output_schema(id, timed)),
            mutates: id != "comment.list",
            enabled: true,
            params: Some(params),
            schema: Some(schema),
            ..Default::default()
        })
        .collect()
}

/// What a comment command answers; `timed`: the kit's anchors hold a time.
fn output_schema(id: &str, timed: bool) -> Value {
    let mut anchor = json!({ "type": "json", "required": true, "description": "Where it is, as comment.add and comment.move take it" });
    if timed && let Some(anchor) = anchor.as_object_mut() {
        anchor.insert("x-khp-type".into(), json!("kdm.CommentAnchor"));
    }
    let comment = json!({ "type": "object", "additionalProperties": false, "properties": {
        "id": { "type": "string", "required": true, "description": "`comment:…`" },
        "author": { "type": "string", "required": true, "description": "The principal who wrote it" },
        "name": { "type": "string", "description": "Their display name then" },
        "body": { "type": "string", "required": true },
        "created": { "type": "string", "description": "When it was written, ISO 8601 UTC; left out when not known" },
        "mentions": { "type": "array", "x-khp-type": "kdm.CommentMentions", "description": "The people its text mentions, in the order they appear: each one's `person` id, `name`, and the `@Name` it covers in `body` (`start`, `length`, in UTF-16 code units); left out when it mentions nobody", "items": { "type": "object", "additionalProperties": false, "properties": {
            "person": { "type": "string", "required": true },
            "name": { "type": "string", "required": true },
            "start": { "type": "integer", "required": true },
            "length": { "type": "integer", "required": true },
        } } },
    } });
    match id {
        "comment.list" => json!({ "type": "object", "additionalProperties": false, "properties": {
            "threads": { "type": "array", "required": true, "description": "The threads, oldest first", "items": { "type": "object", "additionalProperties": false, "properties": {
                "id": { "type": "string", "required": true, "description": "`thread:…`" },
                "anchor": anchor,
                "resolved": { "type": "boolean", "required": true },
                "orphaned": { "type": "boolean", "description": "true when its place is gone from the document" },
                "comments": { "type": "array", "required": true, "description": "Its comments in order; the first opened it", "items": comment },
            } } },
        } }),
        "comment.add" => json!({ "type": "object", "additionalProperties": false, "properties": {
            "id": { "type": "string", "required": true, "description": "The new thread's id, `thread:…`" },
        } }),
        "comment.reply" => json!({ "type": "object", "additionalProperties": false, "properties": {
            "id": { "type": "string", "required": true, "description": "The new comment's id, `comment:…`" },
        } }),
        _ => json!({ "type": "object", "additionalProperties": false, "properties": {} }),
    }
}

/// The state `before` (a KDM state's objects, [`crate::session::state`]) with its comment threads
/// brought in line with the comments part `part` (document-data standard section 5, "以谁为准";
/// plan decision A3), for [`crate::session::KitSession::reconcile_comments`], which writes the
/// difference as one `system` change labelled `comments`. Nothing but `CommentThread` and `Comment`
/// objects changes, and only in a schema that declares both (else `before` comes back as it is).
///
/// - [`CommentsRole::Home`] (the file's format has no place for comments): the part is
///   authoritative. A thread or comment of the part is made under its own id (`thread:<identity>`
///   and `comment:<identity>` name the object `<identity>`) when the state lacks it, and its
///   fields are written where they differ (`anchor`, `resolved`, the comments in order; `author`,
///   `name`, `body`, `created`, and `mentions` where the schema declares it); a thread or comment
///   the part does not hold is deleted. Fields of a kit's own on these objects stay as they are.
///   When the stored KDM state did not open (the file opened alone), this makes every thread again
///   from the part: its anchor holds enough to find its place (standard section 5), and the kit
///   shows one it cannot place as orphaned.
/// - [`CommentsRole::Mirror`] (the file holds the comments): the file is authoritative, and no
///   thread or comment is made, deleted or moved. A comment of the state with the id of a comment
///   of the part only gets back what a file holds no place for: the `author`'s user id, where the
///   state holds the display name the file gave (the author is empty, its `name`, or the part's
///   `name`), and, when its body is the part's, the mentioned people's ids (all the part's mentions
///   when the state has none; else each mention at the same place with the same name whose person
///   is empty or its name).
///
/// Refuses a part whose ids name objects of other types, or are not of the shared form (a kit with
/// its own comment commands and ids reconciles with [`reconcile_own`]).
pub fn reconciled(before: &crate::session::State, schema: &crate::kdm::Schema, part: &KitionComments) -> Result<crate::session::State> {
    let types = &schema.types;
    let (Some(thread_def), Some(comment_def)) = (types.get(comment::COMMENT_THREAD_TYPE), types.get(comment::COMMENT_TYPE)) else {
        return Ok(before.clone());
    };
    let identity = |id: &str, prefix: &str, ty: &str| -> Result<String> {
        let identity = id
            .strip_prefix(prefix)
            .filter(|identity| !identity.is_empty())
            .ok_or_else(|| invalid(format!("the comments part names {id:?}: not a `{prefix}…` id")))?;
        match before.get(identity).and_then(|object| object.get("$type")).and_then(Value::as_str) {
            Some(found) if found != ty => Err(invalid(format!("the comments part names {id:?}, which is a {found}, not a {ty}"))),
            _ => Ok(identity.to_owned()),
        }
    };
    let declared = |def: &crate::kdm::TypeDef, field: &str| def.fields.contains_key(field);
    let mut after = before.clone();
    match part.role {
        CommentsRole::Home => {
            after.retain(|_, object| !comment::is_comment_type(object.get("$type").and_then(Value::as_str).unwrap_or_default()));
            for thread in &part.threads {
                let id = identity(&thread.id, THREAD, comment::COMMENT_THREAD_TYPE)?;
                let mut object = blank(before.get(&id), comment::COMMENT_THREAD_TYPE, thread_def);
                object.insert("anchor".into(), thread.anchor.clone());
                if declared(thread_def, "resolved") {
                    object.insert("resolved".into(), Value::Bool(thread.resolved));
                }
                let mut items = Vec::new();
                for written in &thread.comments {
                    let comment_identity = identity(&written.id, COMMENT, comment::COMMENT_TYPE)?;
                    let mut comment = blank(before.get(&comment_identity), comment::COMMENT_TYPE, comment_def);
                    comment.insert("author".into(), json!(written.author));
                    for (field, value) in [("name", &written.name), ("created", &written.created)] {
                        if declared(comment_def, field) {
                            comment.insert(field.into(), value.as_ref().map_or(Value::Null, |text| json!(text)));
                        }
                    }
                    if declared(comment_def, "mentions") {
                        comment.insert("mentions".into(), if written.mentions.is_empty() { Value::Null } else { json!(written.mentions) });
                    }
                    let body = comment.get("body").cloned().unwrap_or(Value::Null);
                    match body {
                        // A body with marks keeps them when its text is the part's.
                        Value::Array(_) if plain_text(&body) == written.body => {}
                        Value::Array(_) => {
                            comment.insert("body".into(), json!([{ "insert": written.body }]));
                        }
                        _ => {
                            comment.insert("body".into(), json!(written.body));
                        }
                    }
                    items.push(json!(comment_identity));
                    after.insert(comment_identity, Value::Object(comment));
                }
                object.insert("comments".into(), Value::Array(items));
                after.insert(id, Value::Object(object));
            }
        }
        CommentsRole::Mirror => {
            for written in part.threads.iter().flat_map(|thread| &thread.comments) {
                let Some(identity) = written.id.strip_prefix(COMMENT) else { continue };
                let Some(Value::Object(comment)) = after.get_mut(identity) else { continue };
                if comment.get("$type").and_then(Value::as_str) != Some(comment::COMMENT_TYPE) {
                    continue;
                }
                let text = |field: &str| comment.get(field).and_then(Value::as_str).map(str::to_owned);
                let held = Held {
                    author: text("author").unwrap_or_default(),
                    name: text("name"),
                    body: comment.get("body").map(plain_text).unwrap_or_default(),
                    mentions: comment
                        .get("mentions")
                        .filter(|value| !value.is_null())
                        .and_then(|value| serde_json::from_value(value.clone()).ok())
                        .unwrap_or_default(),
                };
                let restored = restoration(written.id.clone(), &held, written);
                if let Some(author) = restored.author {
                    comment.insert("author".into(), json!(author));
                }
                if let Some(mentions) = restored.mentions.filter(|_| declared(comment_def, "mentions")) {
                    comment.insert("mentions".into(), json!(mentions));
                }
            }
        }
    }
    Ok(after)
}

/// A comment as the document holds it, what a `mirror` part's comment is compared with.
struct Held {
    author: String,
    name: Option<String>,
    body: String,
    mentions: Vec<comment::CommentMention>,
}

/// The comment members of a kit's module, `setCommentRole(role)` and `reconcileComments(part)`,
/// for a kit whose document `export_kit_session!` does not export (its own session type, or members
/// of its own beside the session's): the kit implements this on its document and exports both with
/// [`export_comment_members!`](crate::export_comment_members) instead of writing them by hand. A
/// kit on [`crate::session::KitSessionDocument`] answers with its session (`reconcile_comments`,
/// `session_mut().set_comment_role(role)`).
pub trait CommentMembers {
    /// Brings the comments part the host stored (already read and checked) into the opened
    /// document once, as one `system` change labelled `comments` that no undo takes back: with
    /// [`reconciled`] for a KDM state with the shared comment types, with [`reconcile_own`] for a
    /// kit's own comment ids. Answers the damage as the kit's other members answer it.
    fn reconcile_comments(&mut self, part: &KitionComments) -> std::result::Result<Value, String>;
    /// Keeps what the person the editor serves may do with comments ([`Role`]), for the kit's
    /// comment commands' one permission rule.
    fn set_comment_role(&mut self, role: Role);
    /// Keeps the display name of the person the editor serves (`document.comments.name`; empty
    /// clears it), by which a comment whose author is only a name is theirs ([`is_own`],
    /// [`Caller::with_person_name`]; a kit on a session: `session_mut().set_comment_name(name)`).
    fn set_comment_name(&mut self, name: &str);
}

/// `reconcileComments(part)` of [`export_comment_members!`](crate::export_comment_members): reads
/// and checks the part (`kition_kdm::comments_part::parse`), then [`CommentMembers::reconcile_comments`];
/// the damage as JSON text.
#[doc(hidden)]
pub fn __reconcile_comments_member<D: CommentMembers + ?Sized>(document: &mut D, part: &str) -> std::result::Result<String, String> {
    let part = crate::kdm::comments_part::parse(part.as_bytes())?;
    document.reconcile_comments(&part).map(|damage| damage.to_string())
}

/// `setCommentRole(role)` of [`export_comment_members!`](crate::export_comment_members).
#[doc(hidden)]
pub fn __set_comment_role_member<D: CommentMembers + ?Sized>(document: &mut D, role: &str) -> std::result::Result<(), String> {
    document.set_comment_role(Role::named(role)?);
    Ok(())
}

/// What a `mirror` part's comment `written` gives back to the comment the document holds (`held`),
/// the one rule of [`reconciled`] and [`restorations`]: the `author`'s user id where the document
/// holds the display name the file gave (its author is empty, its `name`, or `written`'s `name`)
/// and that name is `written`'s (an id a kit reuses, a sheet's `thread#2` after a reply was
/// deleted, may name another person's comment now: its author is not given another's id; a comment
/// with no name at all has nothing to tell them apart and takes it); and, when the body is `written`'s, the mentioned people's ids (all of `written`'s mentions when
/// the document has none; else each mention at the same place with the same name whose person is
/// empty or its name). `None` where nothing changes.
fn restoration(id: String, held: &Held, written: &KitionComment) -> Restoration {
    let held_names: Vec<&str> = [held.name.as_deref(), Some(held.author.as_str())].into_iter().flatten().filter(|name| !name.is_empty()).collect();
    let same_person = held_names.is_empty() || written.name.as_deref().is_some_and(|name| held_names.contains(&name));
    let author = (!written.author.is_empty()
        && held.author != written.author
        && same_person
        && (held.author.is_empty() || Some(&held.author) == held.name.as_ref() || Some(held.author.as_str()) == written.name.as_deref()))
    .then(|| written.author.clone());
    let mentions = if written.mentions.is_empty() || held.body != written.body {
        None
    } else if held.mentions.is_empty() {
        Some(written.mentions.clone())
    } else {
        let filled: Vec<comment::CommentMention> = held
            .mentions
            .iter()
            .map(|mention| {
                let given = written
                    .mentions
                    .iter()
                    .find(|given| given.start == mention.start && given.length == mention.length && given.name == mention.name);
                match given {
                    Some(given) if mention.person.is_empty() || mention.person == mention.name => {
                        comment::CommentMention { person: given.person.clone(), ..mention.clone() }
                    }
                    _ => mention.clone(),
                }
            })
            .collect();
        (filled != held.mentions).then_some(filled)
    };
    Restoration { id, author, mentions }
}

/// What a `mirror` comments part gives back to one comment of a kit with its own comment commands
/// ([`restorations`]): what its file holds no place for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restoration {
    /// The comment's id as the kit's `comment.list` gives it: the kit's own, an opaque token here.
    pub id: String,
    /// The author's user id, to write in place of the display name the file gave; `None`: as it is.
    pub author: Option<String>,
    /// The comment's mentions with the people's user ids filled in, to write in place of its own;
    /// `None`: as they are. A kit that keeps no mentions leaves it.
    pub mentions: Option<Vec<comment::CommentMention>>,
}

/// The comments of a kit with its own comment commands and ids (film, motion, layout, design,
/// PDF), for [`reconcile_own`].
pub trait OwnComments {
    /// The kit's `comment.list {}` answer: `{ threads: [{ comments: [{ id, author, name?, body,
    /// mentions? }] }] }`, each comment's `id` the kit's own (a string, or a number).
    fn comment_list(&self) -> Result<Value>;
    /// Writes `restorations` (none empty, each naming a comment `comment_list` gave) as one
    /// `system` change labelled `comments` that no undo takes back, as
    /// [`crate::session::KitSession::reconcile_comments`] writes its own.
    fn restore_comments(&mut self, restorations: &[Restoration]) -> Result<()>;
}

/// [`reconciled`] for a kit with its own comment commands and ids: brings the user ids of a
/// `mirror` comments part `part` (the file wins; nothing is made, deleted or moved) into the
/// comments the kit's `comment.list` gives, by the same rule, matching a part's comment to the
/// kit's by its id, compared as an opaque token. Answers whether anything was written. The kit's
/// `reconcileComments(part)` member reads the part (`kition_kdm::comments_part::parse`) and calls it.
/// A `home` part is refused: a kit with its own comment ids keeps its comments in its file.
pub fn reconcile_own(kit: &mut dyn OwnComments, part: &KitionComments) -> Result<bool> {
    let restored = restorations(&kit.comment_list()?, part)?;
    if restored.is_empty() {
        return Ok(false);
    }
    kit.restore_comments(&restored)?;
    Ok(true)
}

/// What a `mirror` comments part `part` gives back to the comments of `listed`, a kit's own
/// `comment.list` answer ([`reconcile_own`]): one [`Restoration`] for each comment of both, by id,
/// that gets something back, in the list's order. Ids are opaque tokens (a number reads as its
/// digits); a comment of one and not the other is left alone.
pub fn restorations(listed: &Value, part: &KitionComments) -> Result<Vec<Restoration>> {
    if part.role != CommentsRole::Mirror {
        return Err(invalid(
            "a `home` comments part is reconciled by the shared comment commands (`reconciled`): a kit with its own comment ids keeps its comments in its file (`mirror`)",
        ));
    }
    let threads = listed.get("threads").and_then(Value::as_array).ok_or_else(|| invalid("a comment.list answer has `threads`, a list"))?;
    let written: std::collections::BTreeMap<&str, &KitionComment> =
        part.threads.iter().flat_map(|thread| &thread.comments).map(|comment| (comment.id.as_str(), comment)).collect();
    let text = |value: &Value, field: &str| value.get(field).and_then(Value::as_str).map(str::to_owned);
    let mut out = Vec::new();
    for comment in threads.iter().filter_map(|thread| thread.get("comments").and_then(Value::as_array)).flatten() {
        let id = match comment.get("id") {
            Some(Value::String(id)) => id.clone(),
            Some(Value::Number(id)) => id.to_string(),
            _ => continue,
        };
        let Some(written) = written.get(id.as_str()) else { continue };
        let mentions = match comment.get("mentions") {
            None | Some(Value::Null) => Vec::new(),
            Some(value) => {
                serde_json::from_value(value.clone()).map_err(|error| invalid(format!("comment {id:?}: its `mentions` do not read: {error}")))?
            }
        };
        let held = Held {
            author: text(comment, "author").unwrap_or_default(),
            name: text(comment, "name"),
            body: text(comment, "body").unwrap_or_default(),
            mentions,
        };
        let restored = restoration(id, &held, written);
        if restored.author.is_some() || restored.mentions.is_some() {
            out.push(restored);
        }
    }
    Ok(out)
}

/// The object `existing` (cloned) or a new one of type `ty` with every field of `def` empty, as a
/// KDM state's canonical state writes it: registers `null`, text `""`, lists `[]`, maps `{}`.
fn blank(existing: Option<&Value>, ty: &str, def: &crate::kdm::TypeDef) -> Map<String, Value> {
    if let Some(Value::Object(object)) = existing {
        return object.clone();
    }
    let mut object = Map::new();
    object.insert("$type".into(), json!(ty));
    for (name, field) in &def.fields {
        let empty = match field.kind {
            crate::kdm::FieldKind::Text => json!(""),
            crate::kdm::FieldKind::List | crate::kdm::FieldKind::Tree => json!([]),
            crate::kdm::FieldKind::Map => json!({}),
            _ => Value::Null,
        };
        object.insert(name.clone(), empty);
    }
    object
}

/// The characters of a text field as the canonical state writes it: a string, or runs (`insert`).
fn plain_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(runs) => runs.iter().filter_map(|run| run.get("insert").and_then(Value::as_str)).collect(),
        _ => String::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::kdm::comment::{AnchorPoint, COMMENT_THREAD_TYPE_DESCRIBED_JSON, COMMENT_TYPE_JSON};
    use crate::kdm::{ActorId, DocId, Schema, UndoScope};

    /// A test kit's anchor: a point on its one page, `page`.
    struct Page;

    impl Anchors for Page {
        fn schema(&self) -> Value {
            json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor", "properties": { "point": { "type": "object", "required": true } } })
        }
        fn notation(&self) -> String {
            "{ point: { x: number, y: number } }".to_owned()
        }
        fn check(&self, _tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor> {
            let point = value.get("point").ok_or_else(|| invalid("`anchor` is { point: { x, y } }"))?;
            let (Some(x), Some(y)) = (point["x"].as_f64(), point["y"].as_f64()) else {
                return Err(invalid("`anchor.point` is { x, y }"));
            };
            Ok(CommentAnchor { page: Some("page".into()), point: Some(AnchorPoint { x, y }), ..CommentAnchor::default() })
        }
    }

    fn document() -> KdmState {
        let text = format!(
            r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {{ "Doc": {{ "fields": {{ "title": {{ "kind": "string" }} }} }}, "CommentThread": {COMMENT_THREAD_TYPE_DESCRIBED_JSON}, "Comment": {COMMENT_TYPE_JSON} }} }}"#
        );
        KdmState::create(Arc::new(Schema::parse(&text).unwrap()), DocId::new(), ActorId::random()).unwrap()
    }

    fn run(doc: &mut KdmState, origin: &Origin, command: &str, params: Value) -> Result<Value> {
        run_by(doc, origin, &Caller::at(origin, "2026-12-10T09:30:00Z"), command, params)
    }

    /// Runs `command` in one transaction and answers the command's own error as it is (a KDM
    /// error only when the transaction itself failed), so a test asserts the text a caller sees.
    fn run_by(doc: &mut KdmState, origin: &Origin, caller: &Caller, command: &str, params: Value) -> Result<Value> {
        let mut refused = None;
        let ran = doc.transact(origin, |tx| {
            write(tx, command, &params, caller, &Page).map_err(|error| {
                refused = Some(error);
                crate::kdm::KdmError::InvalidValue { ty: String::new(), field: String::new(), reason: String::new() }
            })
        });
        match (ran, refused) {
            (_, Some(error)) => Err(error),
            (Ok(value), None) => Ok(value),
            (Err(error), None) => Err(KitError::new(error.to_string())),
        }
    }

    /// A kit without text takes its own anchor beside a `quote` when the anchor names its place
    /// by a member of its own: `ids`, or a page's point (html's `{ page, point, quote, label }`);
    /// a quote with only a label, or with the quoted-text form's members, is not the kit's own.
    #[test]
    fn an_anchor_names_its_place_by_ids_or_by_a_member_of_its_own() {
        assert!(names_its_place(&json!({ "ids": ["a"], "quote": "Total" })));
        assert!(names_its_place(&json!({ "page": "index.html", "point": [10, 20], "quote": "Welcome", "label": "h1" })));
        assert!(!names_its_place(&json!({ "ids": [], "quote": "Total" })));
        assert!(!names_its_place(&json!({ "quote": "Total", "label": "A1" })));
        assert!(!names_its_place(&json!({ "page": "index.html", "quote": "Welcome", "prefix": "Say " })));
        assert!(!names_its_place(&json!("Total")));
    }

    /// Every id is `thread:…` or `comment:…` in reads, parameters and answers; a creating command
    /// answers `{id}`, the other writes `{}`; a comment is edited by its own id.
    #[test]
    fn threads_and_comments_are_named_one_way() {
        let mut doc = document();
        let ann = Origin::person("person:ann");
        let added = run(&mut doc, &ann, "comment.add", json!({ "anchor": { "point": { "x": 10, "y": 20 } }, "body": "Why here?" })).unwrap();
        let thread = added["id"].as_str().unwrap().to_owned();
        assert!(thread.starts_with(THREAD) && added.as_object().unwrap().len() == 1, "{added}");
        let replied = run(&mut doc, &ann, "comment.reply", json!({ "id": thread, "body": "Because." })).unwrap();
        let reply = replied["id"].as_str().unwrap().to_owned();
        assert!(reply.starts_with(COMMENT) && replied.as_object().unwrap().len() == 1, "{replied}");
        let listed = list(&doc, &json!({})).unwrap();
        let read = &listed["threads"][0];
        assert_eq!(read["id"], json!(thread));
        assert_eq!(read["comments"][1], json!({ "id": reply, "author": "person:ann", "body": "Because.", "created": "2026-12-10T09:30:00Z" }));
        // The anchor reads as it was written.
        assert_eq!(read["anchor"], json!({ "page": "page", "point": { "x": 10, "y": 20 } }));
        assert_eq!(run(&mut doc, &ann, "comment.edit", json!({ "id": reply, "body": "Because it fits." })).unwrap(), json!({}));
        assert_eq!(run(&mut doc, &ann, "comment.resolve", json!({ "id": thread })).unwrap(), json!({}));
        assert_eq!(run(&mut doc, &ann, "comment.move", json!({ "id": thread, "anchor": { "point": { "x": 1, "y": 2 } } })).unwrap(), json!({}));
        let read = list(&doc, &json!({ "resolved": true })).unwrap();
        assert_eq!(read["threads"][0]["comments"][1]["body"], "Because it fits.");
        assert_eq!(read["threads"][0]["anchor"]["point"], json!({ "x": 1, "y": 2 }));
        // A comment of the thread, then the whole thread, by the one `id`.
        assert_eq!(run(&mut doc, &ann, "comment.delete", json!({ "id": reply })).unwrap(), json!({}));
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"][0]["comments"].as_array().map(Vec::len), Some(1));
        assert_eq!(run(&mut doc, &ann, "comment.delete", json!({ "id": thread })).unwrap(), json!({}));
        assert_eq!(list(&doc, &json!({})).unwrap(), json!({ "threads": [] }));
    }

    /// A raw identity, a thread's id where a comment's is taken, a second way to name the comment
    /// (`comment` beside `id`) and a missing object are refused, each naming the one form.
    #[test]
    fn other_spellings_are_refused_with_the_one_form() {
        let mut doc = document();
        let ann = Origin::person("person:ann");
        let thread = run(&mut doc, &ann, "comment.add", json!({ "anchor": { "point": { "x": 0, "y": 0 } }, "body": "A" })).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let raw = thread.trim_start_matches(THREAD).to_owned();
        let refused = run(&mut doc, &ann, "comment.reply", json!({ "id": raw, "body": "B" })).unwrap_err().to_string();
        assert!(refused.contains("starts with `thread:`") && refused.contains("comment.list"), "{refused}");
        let refused = run(&mut doc, &ann, "comment.edit", json!({ "id": thread, "body": "B" })).unwrap_err().to_string();
        assert!(refused.contains("starts with `comment:`"), "{refused}");
        let refused = run(&mut doc, &ann, "comment.edit", json!({ "id": "comment:x", "comment": "comment:x", "body": "B" })).unwrap_err().to_string();
        assert!(refused.contains("takes no `comment`"), "{refused}");
        let refused = run(&mut doc, &ann, "comment.delete", json!({ "id": raw })).unwrap_err().to_string();
        assert!(refused.contains("`comment:…`") && refused.contains("`thread:…`"), "{refused}");
        let refused = run(&mut doc, &ann, "comment.resolve", json!({ "id": "thread:gone" })).unwrap_err().to_string();
        assert!(refused.contains("not-found: no thread thread:gone"), "{refused}");
    }

    /// A thread whose comments were all taken back, each by its writer's own undo, is listed no more
    /// and takes no command: nobody resolves or answers what no list shows.
    #[test]
    fn a_thread_without_a_comment_is_no_thread() {
        let mut doc = document();
        let (agent, ann) = (Origin::agent("person:local"), Origin::person("person:ann"));
        let thread = run(&mut doc, &agent, "comment.add", json!({ "anchor": { "point": { "x": 0, "y": 0 } }, "body": "A" })).unwrap();
        run(&mut doc, &ann, "comment.reply", json!({ "id": thread["id"], "body": "B" })).unwrap();
        doc.undo_in(UndoScope::Agent).unwrap();
        let left = list(&doc, &json!({})).unwrap();
        assert_eq!(left["threads"][0]["comments"].as_array().map(Vec::len), Some(1), "the reply stays: {left}");
        doc.undo_in(UndoScope::Person).unwrap();
        assert_eq!(list(&doc, &json!({})).unwrap(), json!({ "threads": [] }));
        for (command, params) in [
            ("comment.reply", json!({ "id": thread["id"], "body": "C" })),
            ("comment.resolve", json!({ "id": thread["id"] })),
            ("comment.move", json!({ "id": thread["id"], "anchor": { "point": { "x": 1, "y": 1 } } })),
            ("comment.delete", json!({ "id": thread["id"] })),
        ] {
            let refused = run(&mut doc, &agent, command, params).unwrap_err().to_string();
            assert!(refused.contains("not-found: no thread"), "{command}: {refused}");
        }
    }

    /// A comment is written as its caller and dated now; only a person names another author or a
    /// time, and only its author edits it.
    #[test]
    fn a_comment_is_written_as_its_caller_now() {
        let mut doc = document();
        let agent = Origin::agent("person:local");
        let thread =
            run(&mut doc, &agent, "comment.add", json!({ "anchor": { "point": { "x": 0, "y": 0 } }, "body": "From the agent" })).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let first = &list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0];
        assert_eq!((first["author"].clone(), first["created"].clone()), (json!("agent:local"), json!("2026-12-10T09:30:00Z")));
        for params in
            [json!({ "id": thread, "body": "x", "author": "person:bob" }), json!({ "id": thread, "body": "x", "created": "2020-01-01T00:00:00Z" })]
        {
            let refused = run(&mut doc, &agent, "comment.reply", params.clone()).unwrap_err().to_string();
            assert!(refused.contains("leave it out"), "{params}: {refused}");
        }
        let imported = Origin::person("person:host");
        let reply = run(
            &mut doc,
            &imported,
            "comment.reply",
            json!({ "id": thread, "body": "Old", "author": "person:bob", "created": "2020-01-01T00:00:00Z" }),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let refused =
            run(&mut doc, &imported, "comment.reply", json!({ "id": thread, "body": "x", "created": "yesterday" })).unwrap_err().to_string();
        assert!(refused.contains("ISO 8601 UTC"), "{refused}");
        let refused = run(&mut doc, &agent, "comment.edit", json!({ "id": reply, "body": "Mine now" })).unwrap_err().to_string();
        assert!(refused.contains("only its author changes it"), "{refused}");
        let read = &list(&doc, &json!({ "author": "person:bob" })).unwrap()["threads"][0]["comments"][1];
        assert_eq!((read["author"].clone(), read["created"].clone()), (json!("person:bob"), json!("2020-01-01T00:00:00Z")));
    }

    /// An agent the host names (its origin's label, `originLabel`) writes its comments under that
    /// display name; one it does not name writes none, and a person's label is no name. Named or
    /// not, an agent's comment is the agent's (`agent:local`, the agent of the person it acts
    /// for), never the person's.
    #[test]
    fn an_agents_comment_carries_the_agents_own_name() {
        let mut doc = document();
        let named = Origin::agent("person:local").with_label("claude-code-x3k9");
        let thread = run(&mut doc, &named, "comment.add", json!({ "anchor": { "point": { "x": 0, "y": 0 } }, "body": "Named" })).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        run(&mut doc, &Origin::agent("person:local"), "comment.reply", json!({ "id": thread, "body": "Unnamed" })).unwrap();
        run(&mut doc, &Origin::person("person:local").with_label("editor"), "comment.reply", json!({ "id": thread, "body": "Person" })).unwrap();
        let comments = list(&doc, &json!({})).unwrap()["threads"][0]["comments"].clone();
        assert_eq!((comments[0]["author"].clone(), comments[0]["name"].clone()), (json!("agent:local"), json!("claude-code-x3k9")));
        assert!(comments[1].get("name").is_none() && comments[2].get("name").is_none(), "{comments}");
        let authors: Vec<&Value> = comments.as_array().unwrap().iter().map(|comment| &comment["author"]).collect();
        assert_eq!(authors, [&json!("agent:local"), &json!("agent:local"), &json!("person:local")], "with or without its name");
        assert_eq!(author_of(&Origin::agent("agent:helper")), "agent:helper");
        assert_eq!(author_of(&Origin::system("host")), Origin::system("host").principal);
        assert_eq!(Caller::at(&named, "2026-12-10T09:30:00Z").name.as_deref(), Some("claude-code-x3k9"));
    }

    /// An agent's comment says where it goes: without `anchor` it is refused with the forms the kit
    /// takes, and the kit is never asked, so it cannot take the person's selection. A host's step is
    /// refused alike. A person's reaches the kit, whose editor means the selection by it.
    #[test]
    fn an_agents_comment_without_an_anchor_is_refused_before_the_kit_is_asked() {
        struct Selection(std::cell::Cell<usize>);
        impl Anchors for Selection {
            fn schema(&self) -> Value {
                Page.schema()
            }
            fn notation(&self) -> String {
                Page.notation()
            }
            fn check(&self, tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor> {
                self.0.set(self.0.get() + 1);
                let selected = json!({ "point": { "x": 7, "y": 7 } });
                Page.check(tx, if value.is_null() { &selected } else { value })
            }
        }
        let mut doc = document();
        let kit = Selection(std::cell::Cell::new(0));
        let mut run = |origin: &Origin, command: &str, params: Value| {
            let mut refused = None;
            let caller = Caller::at(origin, "2026-12-26T09:30:00Z");
            let ran = doc.transact(origin, |tx| {
                write(tx, command, &params, &caller, &kit).map_err(|error| {
                    refused = Some(error.to_string());
                    crate::kdm::KdmError::InvalidValue { ty: String::new(), field: String::new(), reason: String::new() }
                })
            });
            ran.map_err(|error| refused.unwrap_or_else(|| error.to_string()))
        };
        let thread =
            run(&Origin::agent("person:local"), "comment.add", json!({ "anchor": { "point": { "x": 1, "y": 1 } }, "body": "Here" })).unwrap();
        assert_eq!(kit.0.get(), 1);
        for origin in [Origin::agent("person:local"), Origin::system("host")] {
            for (command, params) in [
                ("comment.add", json!({ "body": "Where?" })),
                ("comment.add", json!({ "anchor": null, "body": "Where?" })),
                ("comment.add", json!({ "anchor": {}, "body": "Where?" })),
                ("comment.move", json!({ "id": thread["id"] })),
                ("comment.move", json!({ "id": thread["id"], "anchor": { "point": null } })),
            ] {
                let refused = run(&origin, command, params).unwrap_err();
                assert!(refused.contains(&format!("invalid-params: {command} needs `anchor`")), "{refused}");
                assert!(refused.contains(&Page.notation()) && refused.contains("The selection is not used"), "{refused}");
            }
        }
        assert_eq!(kit.0.get(), 1, "the kit was not asked");
        run(&Origin::person("person:local"), "comment.add", json!({ "body": "On what I selected" })).unwrap();
        assert_eq!(kit.0.get(), 2);
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"][1]["anchor"]["point"], json!({ "x": 7, "y": 7 }));
    }

    /// Who a comment is by, and when, is not an agent's or the host's step's to say, whatever the
    /// value: another's name, their own and `null` are refused alike, on every command that takes the
    /// key from a person, and nothing is written. What an agent is told a command takes leaves them out.
    #[test]
    fn an_agent_gives_nothing_that_is_a_persons_to_give() {
        let mut doc = document();
        let agent = Origin::agent("person:local").with_label("agent-x3k9");
        let anchor = json!({ "point": { "x": 0, "y": 0 } });
        let thread = run(&mut doc, &agent, "comment.add", json!({ "anchor": anchor, "body": "x" })).unwrap();
        run(&mut doc, &Origin::person("person:ann"), "comment.reply", json!({ "id": thread["id"], "body": "x", "name": "Ann" })).unwrap();
        let comments = list(&doc, &json!({})).unwrap()["threads"][0]["comments"].clone();
        assert_eq!((comments[0]["name"].clone(), comments[1]["name"].clone()), (json!("agent-x3k9"), json!("Ann")));
        let before = list(&doc, &json!({})).unwrap();
        let calls = [
            ("comment.add", json!({ "anchor": anchor, "body": "x" }), &["name", "author", "created"][..]),
            ("comment.reply", json!({ "id": thread["id"], "body": "x" }), &["name", "author", "created"]),
            ("comment.edit", json!({ "id": comments[0]["id"], "body": "y" }), &["author"]),
            ("comment.move", json!({ "id": thread["id"], "anchor": { "point": { "x": 5, "y": 5 } } }), &["author"]),
            ("comment.delete", json!({ "id": thread["id"] }), &["author"]),
        ];
        let own = Caller::at(&agent, "2026-12-26T09:30:00Z");
        for origin in [&agent, &Origin::system("host")] {
            for (command, params, keys) in &calls {
                for key in *keys {
                    let mine = match *key {
                        "name" => json!(own.name),
                        "author" => json!(own.principal),
                        _ => json!(own.now),
                    };
                    for value in [json!("person:ann"), mine, json!(""), Value::Null] {
                        let mut given = params.clone();
                        given[*key] = value;
                        let refused = run(&mut doc, origin, command, given.clone()).unwrap_err().to_string();
                        assert!(refused.starts_with(&format!("invalid-params: `{key}` ")) && refused.contains("leave it out"), "{given}: {refused}");
                    }
                }
            }
        }
        // A filter names whose comments are read: anyone's.
        assert_eq!(list(&doc, &json!({ "author": "agent:local" })).unwrap(), before);
        assert_eq!(list(&doc, &json!({})).unwrap(), before);

        let refused = run(&mut doc, &agent, "comment.add", json!({ "at": 3, "body": "x" })).unwrap_err().to_string();
        assert!(refused.ends_with("comment.add takes no `at`; it takes `anchor`, `body`, `mentions`"), "{refused}");
        let refused = run(&mut doc, &Origin::person("person:ann"), "comment.add", json!({ "at": 3, "body": "x" })).unwrap_err().to_string();
        assert!(refused.ends_with("it takes `anchor`, `body`, `name`, `author`, `created`, `mentions`"), "{refused}");
        // A form with the thread and the comment apart is told what the one `id` is.
        let refused = run(&mut doc, &agent, "comment.edit", json!({ "id": thread["id"], "comment": comments[0]["id"], "body": "y" }));
        let refused = refused.unwrap_err().to_string();
        assert!(refused.ends_with("comment.edit takes no `comment`; it takes `id` (the comment's, `comment:…`), `body`, `mentions`"), "{refused}");
    }

    /// The catalogue lists the seven commands with the kit's anchor, the one form of each id, and
    /// answers of `{id}` for the two that make an object.
    #[test]
    fn navigation_returns_live_anchors_and_wraps_between_open_threads() {
        let listed = json!({"threads": [
            {"id":"first","anchor":{"page":"a"}},
            {"id":"gone","anchor":{"page":"old"},"orphaned":true},
            {"id":"done","anchor":{"page":"b"},"resolved":true},
            {"id":"last","anchor":{"page":"c"}}
        ]});
        let run = |cmd, params: Value| navigate(cmd, &params, &listed);
        assert_eq!(run("comment.goto", json!({"id":"done"})).unwrap(), json!({"id":"done","anchor":{"page":"b"}}));
        assert_eq!(run("comment.next", json!({})).unwrap()["id"], "first");
        assert_eq!(run("comment.previous", json!({})).unwrap()["id"], "last");
        for (from, to) in [("first", "last"), ("last", "first")] {
            for cmd in ["comment.next", "comment.previous"] {
                assert_eq!(run(cmd, json!({"id":from})).unwrap()["id"], to);
            }
        }
        assert_eq!(run("comment.previous", json!({"id":"gone"})).unwrap()["id"], "first");
        assert_eq!(run("comment.next", json!({"id":"done"})).unwrap()["id"], "last");
        assert_eq!(navigate("comment.previous", &json!({}), &json!({"threads":[]})).unwrap(), json!({}));
        assert_eq!(navigate("comment.next", &json!({}), &json!({"threads":[{"id":"done","anchor":{},"resolved":true}]})).unwrap(), json!({}));
        for params in [json!({}), json!({"id":"gone"}), json!({"id":"missing"}), json!({"id":true}), json!({"id":"last","extra":0})] {
            assert!(run("comment.goto", params).is_err());
        }
        assert!(run("comment.next", json!({"id":"missing"})).is_err());
        let catalogue = navigation_commands();
        assert_eq!(catalogue.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), NAVIGATION);
        for cmd in catalogue {
            assert!(!cmd.mutates && cmd.enabled);
            assert_eq!(cmd.schema.unwrap()["id"]["required"] == true, cmd.id == "comment.goto");
            assert_eq!(cmd.output_schema.unwrap()["properties"]["anchor"]["type"], "json");
        }
    }

    /// A test kit with text: two paragraphs on one page. Its check takes `{ids, field, range,
    /// quote?, page?}` and keeps the value it was given.
    struct Text(std::cell::RefCell<Vec<Value>>);

    const PARAGRAPHS: [(&str, &str); 2] = [("para:1", "甲方👍：交付日期为 3 月 1 日。"), ("para:2", "乙方：交付日期为 3 月 1 日。")];

    impl Anchors for Text {
        fn schema(&self) -> Value {
            quote::with_quote(json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor", "properties": { "range": { "type": "object" } } }))
        }
        fn notation(&self) -> String {
            format!("{{ ids: [string], field: \"text\", range: {{ start, end }}, quote?: string, {} }}", quote::NOTATION)
        }
        fn check(&self, _tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor> {
            self.0.borrow_mut().push(value.clone());
            serde_json::from_value(value.clone()).map_err(|error| invalid(error.to_string()))
        }
        fn segments(&self, _tx: &Tx<'_>) -> Result<Option<Vec<quote::Segment>>> {
            Ok(Some(
                PARAGRAPHS
                    .iter()
                    .map(|(id, text)| quote::Segment { id: (*id).into(), field: "text".into(), page: Some("page:1".into()), text: (*text).into() })
                    .collect(),
            ))
        }
    }

    fn run_with(doc: &mut KdmState, anchors: &dyn Anchors, command: &str, params: Value) -> Result<Value> {
        let origin = Origin::agent("person:local");
        let caller = Caller::at(&origin, "2026-12-15T09:30:00Z");
        doc.transact(&origin, |tx| {
            write(tx, command, &params, &caller, anchors).map_err(|error| crate::kdm::KdmError::InvalidValue {
                ty: String::new(),
                field: String::new(),
                reason: error.to_string(),
            })
        })
        .map_err(|error| KitError::new(error.to_string()))
    }

    /// Experimental: `comment.add` and `comment.move` take an anchor named by its quoted text; it is
    /// resolved before the kit's check, and the stored thread holds the canonical anchor a
    /// person's selection makes, never `prefix`, `suffix` or `occurrence`.
    #[test]
    fn a_quoted_anchor_is_stored_as_a_selection_is() {
        let mut doc = document();
        let kit = Text(std::cell::RefCell::default());
        let added = run_with(
            &mut doc,
            &kit,
            "comment.add",
            json!({ "anchor": { "quote": "交付日期为 3 月 1 日", "prefix": "乙方：" }, "body": "Which year?" }),
        )
        .unwrap();
        let selection =
            json!({ "ids": ["para:2"], "field": "text", "range": { "start": 3, "end": 16 }, "quote": "交付日期为 3 月 1 日", "page": "page:1" });
        assert_eq!(kit.0.borrow().last(), Some(&selection), "the kit checks the canonical anchor");
        let listed = list(&doc, &json!({})).unwrap();
        assert_eq!(listed["threads"][0]["anchor"], selection);
        let thread = added["id"].as_str().unwrap().to_owned();
        run_with(&mut doc, &kit, "comment.move", json!({ "id": thread, "anchor": { "quote": "交付日期为 3 月 1 日", "occurrence": 1 } })).unwrap();
        let moved = &list(&doc, &json!({})).unwrap()["threads"][0]["anchor"];
        assert_eq!(
            moved,
            &json!({ "ids": ["para:1"], "field": "text", "range": { "start": 4, "end": 17 }, "quote": "交付日期为 3 月 1 日", "page": "page:1" })
        );
        for stored in [&listed["threads"][0]["anchor"], moved] {
            assert!(quote::INPUT_ONLY.iter().all(|key| stored.get(key).is_none()), "{stored}");
        }
        // An anchor with a range is the kit's, as before.
        let range = json!({ "ids": ["para:1"], "field": "text", "range": { "start": 0, "end": 2 } });
        run_with(&mut doc, &kit, "comment.add", json!({ "anchor": range, "body": "Who?" })).unwrap();
        assert_eq!(kit.0.borrow().last(), Some(&range));
    }

    /// The resolver's refusals reach the caller with their codes; nothing is written.
    #[test]
    fn a_quoted_anchor_is_refused_with_the_candidates() {
        let mut doc = document();
        let kit = Text(std::cell::RefCell::default());
        let refused = run_with(&mut doc, &kit, "comment.add", json!({ "anchor": { "quote": "交付日期" }, "body": "?" })).unwrap_err().to_string();
        assert!(refused.contains("invalid-value: the quote occurs at 2 places") && refused.contains("1. para:1 on page:1"), "{refused}");
        let refused = run_with(&mut doc, &kit, "comment.add", json!({ "anchor": { "quote": "交付日期", "occurrence": 3 }, "body": "?" }))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("invalid-value: `occurrence` is 3"), "{refused}");
        let refused =
            run_with(&mut doc, &kit, "comment.add", json!({ "anchor": { "quote": "交付日期为3月1日" }, "body": "?" })).unwrap_err().to_string();
        assert!(refused.contains("not-found: ") && refused.contains("交付日期为 3 月 1 日"), "{refused}");
        let refused = run_with(&mut doc, &kit, "comment.add", json!({ "anchor": { "prefix": "乙方" }, "body": "?" })).unwrap_err().to_string();
        assert!(refused.contains("invalid-params: `anchor.prefix` goes with a `quote`"), "{refused}");
        let refused = run_with(
            &mut doc,
            &kit,
            "comment.add",
            json!({ "anchor": { "ids": ["para:1"], "field": "text", "range": { "start": 0, "end": 2 }, "occurrence": 1 }, "body": "?" }),
        )
        .unwrap_err()
        .to_string();
        assert!(refused.contains("beside a `range`"), "{refused}");
        assert!(kit.0.borrow().is_empty(), "nothing reached the kit's check");
        assert_eq!(list(&doc, &json!({})).unwrap(), json!({ "threads": [] }));
    }

    /// A kit that gives no text refuses the quoted-text form with the forms it takes.
    #[test]
    fn a_kit_without_text_refuses_the_quoted_form() {
        let mut doc = document();
        for anchor in [json!({ "quote": "x" }), json!({ "quote": "x", "occurrence": 0 })] {
            let refused = run_with(&mut doc, &Page, "comment.add", json!({ "anchor": anchor, "body": "?" })).unwrap_err().to_string();
            assert!(refused.contains("invalid-params: `anchor` names its place by quoted text"), "{refused}");
            assert!(refused.contains(&Page.notation()), "{refused}");
        }
    }

    /// A kit without text whose anchor holds the words of its place (`quote` beside `ids`, no
    /// `range`, as a table's cell): the kit's own anchor, checked and stored by the kit; the
    /// members only the quoted-text form reads are still refused.
    #[test]
    fn a_kit_without_text_checks_its_own_quote_beside_ids() {
        struct Cells(std::cell::RefCell<Vec<Value>>);
        impl Anchors for Cells {
            fn schema(&self) -> Value {
                json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor" })
            }
            fn notation(&self) -> String {
                "{ ids: string[], field?: string, quote?: string }".to_owned()
            }
            fn check(&self, _tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor> {
                self.0.borrow_mut().push(value.clone());
                let ids = value["ids"].as_array().map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
                Ok(CommentAnchor { ids, field: text("field"), quote: text("quote"), ..CommentAnchor::default() })
            }
        }
        let mut doc = document();
        let kit = Cells(std::cell::RefCell::default());
        let anchor = json!({ "ids": ["record:1"], "field": "field:1", "quote": "Ven" });
        run_with(&mut doc, &kit, "comment.add", json!({ "anchor": anchor, "body": "Which venue?" })).unwrap();
        assert_eq!(kit.0.borrow().last(), Some(&anchor));
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"][0]["anchor"]["quote"], "Ven");
        for refused in
            [json!({ "quote": "Ven" }), json!({ "ids": [], "quote": "Ven" }), json!({ "ids": ["record:1"], "quote": "Ven", "occurrence": 1 })]
        {
            let error = run_with(&mut doc, &kit, "comment.add", json!({ "anchor": refused, "body": "?" })).unwrap_err().to_string();
            assert!(error.contains("names its place by quoted text"), "{refused}: {error}");
        }
        assert_eq!(kit.0.borrow().len(), 1, "nothing else reached the kit's check");
    }

    /// Where a kit's anchors hold a time, `comment.list` marks its anchors as the parameters are
    /// marked: an agent reads back the seconds it wrote, not the ticks the kit keeps.
    #[test]
    fn the_list_of_a_kit_with_times_marks_its_anchors() {
        struct Timeline;
        impl Anchors for Timeline {
            fn schema(&self) -> Value {
                json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor", "properties": { "time": { "type": "integer", "unit": "tick" } } })
            }
            fn notation(&self) -> String {
                "{ time: number }".to_owned()
            }
            fn check(&self, _tx: &Tx<'_>, _value: &Value) -> Result<CommentAnchor> {
                Ok(CommentAnchor::default())
            }
        }
        let marked = |anchors: &dyn Anchors| {
            let list = commands(anchors).remove(0).output_schema.unwrap();
            list.pointer("/properties/threads/items/properties/anchor/x-khp-type").cloned()
        };
        assert_eq!(marked(&Timeline), Some(json!("kdm.CommentAnchor")));
        assert_eq!(marked(&Page), None);
    }

    #[test]
    fn the_catalogue_lists_the_seven_commands_with_the_kits_anchor() {
        let listed = commands(&Page);
        assert_eq!(listed.iter().map(|command| command.id.as_str()).collect::<Vec<_>>(), COMMANDS);
        let add = &listed[1];
        assert_eq!(add.schema.as_ref().unwrap()["anchor"]["x-khp-type"], "kdm.CommentAnchor");
        assert!(add.params.as_deref().unwrap().starts_with("{ anchor: { point: { x: number, y: number } }"));
        assert_eq!(add.output_schema.as_ref().unwrap()["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["id"]);
        assert!(listed.iter().all(|command| command.mutates == (command.id != "comment.list")));
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(951_782_400_000 + 3_723_000), "2000-02-29T01:02:03Z");
        assert_eq!(iso(1_764_720_000_000), "2025-12-03T00:00:00Z");
        assert!(is_time("2026-12-10T09:30:00Z") && is_time("2026-12-10T09:30:00.250Z"));
        assert!(!is_time("2026-12-10") && !is_time("2026-12-10T09:30:00+01:00") && !is_time("2026-12-10T09:30:00.Z"));
    }

    /// A test kit whose comments keep mentions.
    fn mentioning() -> KdmState {
        let mut comment: Value = serde_json::from_str(COMMENT_TYPE_JSON).unwrap();
        comment["fields"]["mentions"] = serde_json::from_str(crate::kdm::comment::COMMENT_MENTIONS_FIELD_JSON).unwrap();
        let text = format!(
            r#"{{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {{ "Doc": {{ "fields": {{ "title": {{ "kind": "string" }} }} }}, "CommentThread": {COMMENT_THREAD_TYPE_DESCRIBED_JSON}, "Comment": {comment} }} }}"#
        );
        KdmState::create(Arc::new(Schema::parse(&text).unwrap()), DocId::new(), ActorId::random()).unwrap()
    }

    fn mention(person: &str, name: &str, start: u64, length: u64) -> crate::kdm::comment::CommentMention {
        crate::kdm::comment::CommentMention { person: person.into(), name: name.into(), start, length }
    }

    /// Adds a thread whose first comment mentions `@Bo` as `person`, as `ann`; answers the thread's and the comment's ids.
    fn mentioned(doc: &mut KdmState, person: &str) -> (String, String) {
        let ann = Origin::person("person:ann");
        let thread = run(doc, &ann, "comment.add", json!({ "anchor": { "point": { "x": 1, "y": 2 } }, "body": "@Bo right?" })).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let comment = list(doc, &json!({})).unwrap()["threads"][0]["comments"][0]["id"].as_str().unwrap().to_owned();
        let object = ObjectId::from_string(comment.strip_prefix(COMMENT).unwrap());
        doc.transact(&ann, |tx| comment::set_mentions(tx, &object, &[mention(person, "Bo", 0, 3)])).unwrap();
        (thread, comment)
    }

    /// `comment.list` gives each comment's mentions (`kdm.CommentMentions`), and leaves them out
    /// for a comment that mentions nobody (document-data-1218 phase 5A).
    #[test]
    fn the_list_gives_mentions() {
        let mut doc = mentioning();
        mentioned(&mut doc, "u_7");
        let listed = list(&doc, &json!({})).unwrap();
        assert_eq!(listed["threads"][0]["comments"][0]["mentions"], json!([{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }]));
        let ann = Origin::person("person:ann");
        let thread = listed["threads"][0]["id"].clone();
        run(&mut doc, &ann, "comment.reply", json!({ "id": thread, "body": "Yes." })).unwrap();
        assert!(list(&doc, &json!({})).unwrap()["threads"][0]["comments"][1].get("mentions").is_none());
        // The list's threads are a comments part's.
        let part = KitionComments::from_list(CommentsRole::Home, &"a".repeat(64), &list(&doc, &json!({})).unwrap()).unwrap();
        assert_eq!(part.threads[0].comments[0].mentions, vec![mention("u_7", "Bo", 0, 3)]);
    }

    fn reconcile(doc: &mut KdmState, part: &KitionComments) {
        let before = crate::session::state(doc).unwrap();
        let after = reconciled(&before, doc.schema(), part).unwrap();
        let schema = doc.schema().clone();
        doc.transact(&Origin::system("comments"), |tx| {
            crate::session::write_state(tx, &schema, &before, &after).map_err(|error| crate::kdm::KdmError::Engine(error.to_string()))
        })
        .unwrap();
    }

    fn part_of(doc: &KdmState, role: CommentsRole) -> KitionComments {
        KitionComments::from_list(role, &"a".repeat(64), &list(doc, &json!({})).unwrap()).unwrap()
    }

    /// `home`: the part is authoritative. A thread it holds and the state lacks is made under its
    /// own id, a changed comment is written, a thread it lacks is deleted; a state with no threads
    /// (its snapshot did not open) gets them all back (document-data-1218 phase 5A, A3).
    #[test]
    fn a_home_part_makes_the_threads_its_own() {
        let mut doc = mentioning();
        let ann = Origin::person("person:ann");
        let (kept, first) = mentioned(&mut doc, "u_7");
        let gone = run(&mut doc, &ann, "comment.add", json!({ "anchor": { "point": { "x": 5, "y": 5 } }, "body": "Drop me" })).unwrap()["id"].clone();
        let mut part = part_of(&doc, CommentsRole::Home);
        part.threads.retain(|thread| json!(thread.id) != gone);
        part.threads[0].resolved = true;
        part.threads[0].comments[0].body = "@Bo really?".into();
        let mut made = part.threads[0].clone();
        made.id = "thread:t-new".into();
        made.comments[0].id = "comment:c-new".into();
        made.comments[0].mentions.clear();
        part.threads.push(made);
        reconcile(&mut doc, &part);
        let listed = list(&doc, &json!({})).unwrap();
        let ids: Vec<&str> = listed["threads"].as_array().unwrap().iter().map(|thread| thread["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), 2, "{listed}");
        assert!(ids.contains(&kept.as_str()) && ids.contains(&"thread:t-new"));
        let thread = listed["threads"].as_array().unwrap().iter().find(|thread| thread["id"] == json!(kept)).unwrap();
        assert_eq!(
            (thread["resolved"].clone(), thread["comments"][0]["id"].clone(), thread["comments"][0]["body"].clone()),
            (json!(true), json!(first), json!("@Bo really?"))
        );
        assert_eq!(part_of(&doc, CommentsRole::Home), part, "the state now reads as the part");
        // Again: nothing to change.
        let before = crate::session::state(&doc).unwrap();
        assert_eq!(reconciled(&before, doc.schema(), &part).unwrap(), before);
        // A state that lost its threads (the snapshot did not open) gets them back from the part.
        let mut fresh = mentioning();
        reconcile(&mut fresh, &part);
        assert_eq!(part_of(&fresh, CommentsRole::Home), part);
    }

    /// `mirror`: the file is authoritative. No thread or comment is made or deleted; a comment the
    /// file gave with only a name gets its author's id back, and a mention its person's, matched by
    /// the comment's id (document-data-1218 phase 5A, A3).
    #[test]
    fn a_mirror_part_only_gives_back_user_ids() {
        let mut doc = mentioning();
        let (_thread, first) = mentioned(&mut doc, "Bo");
        let mut part = part_of(&doc, CommentsRole::Mirror);
        part.threads[0].comments[0].author = "u_42".into();
        part.threads[0].comments[0].name = Some("person:ann".into());
        part.threads[0].comments[0].mentions = vec![mention("u_7", "Bo", 0, 3)];
        let mut extra = part.threads[0].clone();
        extra.id = "thread:t-extra".into();
        extra.comments[0].id = "comment:c-extra".into();
        part.threads.push(extra);
        reconcile(&mut doc, &part);
        let listed = list(&doc, &json!({})).unwrap();
        assert_eq!(listed["threads"].as_array().unwrap().len(), 1, "a mirror makes no thread");
        let comment = &listed["threads"][0]["comments"][0];
        assert_eq!((comment["id"].clone(), comment["author"].clone()), (json!(first), json!("u_42")));
        assert_eq!(comment["mentions"], json!([{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }]));
        // A part whose ids name objects of another type is refused.
        let mut wrong = part_of(&doc, CommentsRole::Home);
        wrong.threads[0].comments[0].id = wrong.threads[0].id.replace(THREAD, COMMENT);
        assert!(reconciled(&crate::session::state(&doc).unwrap(), doc.schema(), &wrong).is_err());
    }

    /// A kit with its own comment commands and ids (film's `c7`, design's numbers) gets back the
    /// user ids of a `mirror` part by the same rule, matched by its own ids as opaque tokens; a
    /// comment of one and not the other, and one whose author is a user's already, is left alone; a
    /// `home` part is refused (document-data-1218 follow-up).
    #[test]
    fn a_kit_with_its_own_comment_ids_gets_user_ids_back() {
        struct Own {
            listed: Value,
            written: Vec<Restoration>,
        }
        impl OwnComments for Own {
            fn comment_list(&self) -> Result<Value> {
                Ok(self.listed.clone())
            }
            fn restore_comments(&mut self, restorations: &[Restoration]) -> Result<()> {
                self.written.extend_from_slice(restorations);
                Ok(())
            }
        }
        let listed = json!({ "threads": [
            { "id": "t1", "anchor": { "page": "sequence:1" }, "resolved": false, "comments": [
                { "id": "c7", "author": "Ann", "name": "Ann", "body": "@Bo look", "mentions": [{ "person": "Bo", "name": "Bo", "start": 0, "length": 3 }] },
                { "id": 42, "author": "u_9", "name": "Cy", "body": "Fine" },
                { "id": "c-only-here", "author": "Dee", "body": "New" },
            ] },
        ] });
        let mut own = Own { listed: listed.clone(), written: Vec::new() };
        let mut part = KitionComments::from_list(CommentsRole::Mirror, &"a".repeat(64), &json!({ "threads": [
            { "id": "t1", "anchor": { "page": "sequence:1" }, "resolved": false, "comments": [
                { "id": "c7", "author": "u_1", "name": "Ann", "body": "@Bo look", "mentions": [{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }] },
                { "id": "42", "author": "u_2", "name": "Cy", "body": "Fine" },
                { "id": "c-only-in-part", "author": "u_3", "body": "Gone" },
            ] },
        ] }))
        .unwrap();
        assert!(reconcile_own(&mut own, &part).unwrap());
        assert_eq!(
            own.written,
            [Restoration { id: "c7".into(), author: Some("u_1".into()), mentions: Some(vec![mention("u_7", "Bo", 0, 3)]) }],
            "42 is a user's already; the others are in one of them only"
        );
        // A comment with no mentions of its own takes the part's, when its body is the part's.
        own.listed["threads"][0]["comments"][0].as_object_mut().unwrap().remove("mentions");
        own.written.clear();
        assert!(reconcile_own(&mut own, &part).unwrap());
        assert_eq!(own.written[0].mentions, Some(vec![mention("u_7", "Bo", 0, 3)]));
        // Once the ids are back, nothing more is written.
        own.listed = json!({ "threads": [{ "id": "t1", "comments": [
            { "id": "c7", "author": "u_1", "name": "Ann", "body": "@Bo look", "mentions": [{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }] },
        ] }] });
        own.written.clear();
        assert!(!reconcile_own(&mut own, &part).unwrap());
        assert!(own.written.is_empty());
        part.role = CommentsRole::Home;
        assert!(reconcile_own(&mut own, &part).is_err(), "a kit with its own ids keeps its comments in its file");
        assert!(restorations(&json!({}), &KitionComments { role: CommentsRole::Mirror, ..part }).is_err(), "a list has threads");
    }

    /// An id a kit reuses (a sheet's `thread#2` once the second reply was deleted and another
    /// written) names another person's comment now: the part's user id goes back only to a comment
    /// whose name is the one the part wrote with it (document-data-1218 review fix #11).
    #[test]
    fn a_user_id_goes_back_only_to_the_same_name() {
        struct Own {
            listed: Value,
            written: Vec<Restoration>,
        }
        impl OwnComments for Own {
            fn comment_list(&self) -> Result<Value> {
                Ok(self.listed.clone())
            }
            fn restore_comments(&mut self, restorations: &[Restoration]) -> Result<()> {
                self.written.extend_from_slice(restorations);
                Ok(())
            }
        }
        let mut own = Own {
            listed: json!({ "threads": [{ "id": "A1", "comments": [
                { "id": "A1#1", "author": "Ann", "name": "Ann", "body": "First" },
                { "id": "A1#2", "author": "Bob", "name": "Bob", "body": "Bob's reply" },
                { "id": "A1#3", "author": "", "body": "No name" },
            ] }] }),
            written: Vec::new(),
        };
        let part = KitionComments::from_list(
            CommentsRole::Mirror,
            &"a".repeat(64),
            &json!({ "threads": [
            { "id": "A1", "anchor": { "page": "sheet:1" }, "resolved": false, "comments": [
                { "id": "A1#1", "author": "u_ann", "name": "Ann", "body": "First" },
                { "id": "A1#2", "author": "u_cy", "name": "Cy", "body": "Cy's deleted reply" },
                { "id": "A1#3", "author": "u_dee", "name": "Dee", "body": "No name" },
            ] },
        ] }),
        )
        .unwrap();
        assert!(reconcile_own(&mut own, &part).unwrap());
        let authors: Vec<(String, Option<String>)> = own.written.iter().map(|restored| (restored.id.clone(), restored.author.clone())).collect();
        assert_eq!(
            authors,
            [("A1#1".to_owned(), Some("u_ann".to_owned())), ("A1#3".to_owned(), Some("u_dee".to_owned()))],
            "Bob's is not given Cy's id"
        );
    }

    /// `export_comment_members!`'s two members: the role is one of three words, refused otherwise
    /// with nothing kept; the part is read and checked before the kit sees it, and the kit's damage
    /// comes back as JSON text (document-data-1218 follow-up).
    #[test]
    fn the_comment_members_read_what_the_page_gives() {
        #[derive(Default)]
        struct Kit {
            role: Role,
            name: String,
            parts: Vec<KitionComments>,
        }
        impl CommentMembers for Kit {
            fn reconcile_comments(&mut self, part: &KitionComments) -> std::result::Result<Value, String> {
                self.parts.push(part.clone());
                Ok(json!({ "kind": "full" }))
            }
            fn set_comment_role(&mut self, role: Role) {
                self.role = role;
            }
            fn set_comment_name(&mut self, name: &str) {
                self.name = name.to_owned();
            }
        }
        let mut kit = Kit::default();
        kit.set_comment_name("Robin");
        assert_eq!(kit.name, "Robin");
        __set_comment_role_member(&mut kit, "comment").unwrap();
        assert_eq!(kit.role, Role::Comment);
        let refused = __set_comment_role_member(&mut kit, "owner").unwrap_err();
        assert!(refused.contains("edit, comment or view"), "{refused}");
        assert_eq!(kit.role, Role::Comment, "a refused role keeps the one before");
        let part = KitionComments::from_list(CommentsRole::Mirror, &"a".repeat(64), &json!({ "threads": [] })).unwrap();
        let text = String::from_utf8(part.to_json()).unwrap();
        assert_eq!(__reconcile_comments_member(&mut kit, &text).unwrap(), r#"{"kind":"full"}"#);
        assert_eq!(kit.parts, [part]);
        assert!(__reconcile_comments_member(&mut kit, r#"{"format":"other"}"#).is_err());
        assert_eq!(kit.parts.len(), 1, "a part that does not read never reaches the kit");
    }

    fn run_as(doc: &mut KdmState, origin: &Origin, role: Role, command: &str, params: Value) -> Result<Value> {
        run_by(doc, origin, &Caller::at(origin, "2026-12-10T09:30:00Z").with_role(role), command, params)
    }

    fn id_of(answer: Result<Value>) -> String {
        answer.unwrap()["id"].as_str().unwrap().to_owned()
    }

    /// One permission rule for every kit (document-data-1218 phase 7, plan 04 section 5): who may
    /// edit and who may comment both write, reply, resolve and reopen, and change only their own
    /// comments' text; who may edit deletes any comment or thread; who may comment deletes only
    /// their own, and a thread only when every comment in it is theirs; who may view changes nothing.
    #[test]
    fn one_permission_rule_by_role() {
        let mut doc = document();
        let ann = Origin::person("person:ann");
        let bob = Origin::person("person:bob");
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let thread = id_of(run_as(&mut doc, &ann, Role::Comment, "comment.add", json!({ "anchor": at, "body": "Ann's" })));
        let bobs = id_of(run_as(&mut doc, &bob, Role::Comment, "comment.reply", json!({ "id": thread, "body": "Bob's" })));
        let anns = list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0]["id"].as_str().unwrap().to_owned();
        // Resolve and reopen: both roles.
        run_as(&mut doc, &bob, Role::Comment, "comment.resolve", json!({ "id": thread })).unwrap();
        run_as(&mut doc, &ann, Role::Edit, "comment.resolve", json!({ "id": thread, "resolved": false })).unwrap();
        // Text: only its author, whatever the role.
        for role in [Role::Edit, Role::Comment] {
            let refused = run_as(&mut doc, &ann, role, "comment.edit", json!({ "id": bobs, "body": "Not mine" })).unwrap_err().to_string();
            assert!(refused.starts_with("invalid-params:") && refused.contains("only its author changes it"), "{role:?}: {refused}");
        }
        run_as(&mut doc, &bob, Role::Comment, "comment.edit", json!({ "id": bobs, "body": "Bob's, edited" })).unwrap();
        // A commenter deletes their own comment, not another's, and not a thread holding another's.
        let refused = run_as(&mut doc, &bob, Role::Comment, "comment.delete", json!({ "id": anns })).unwrap_err().to_string();
        assert!(refused.starts_with("invalid-params:") && refused.contains("only its author deletes it"), "{refused}");
        let refused = run_as(&mut doc, &bob, Role::Comment, "comment.delete", json!({ "id": thread })).unwrap_err().to_string();
        assert!(refused.starts_with("invalid-params:") && refused.contains("only its author"), "{refused}");
        let refused = run_as(&mut doc, &bob, Role::Comment, "comment.move", json!({ "id": thread, "anchor": { "point": { "x": 1, "y": 1 } } }))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("only its author"), "{refused}");
        run_as(&mut doc, &bob, Role::Comment, "comment.delete", json!({ "id": bobs })).unwrap();
        // Now every comment in the thread is Ann's: she deletes it whole as a commenter.
        let second = id_of(run_as(&mut doc, &ann, Role::Comment, "comment.add", json!({ "anchor": at, "body": "Another" })));
        run_as(&mut doc, &ann, Role::Comment, "comment.delete", json!({ "id": thread })).unwrap();
        // One who may edit deletes another's comment and another's thread.
        let carls =
            id_of(run_as(&mut doc, &Origin::person("person:carl"), Role::Comment, "comment.reply", json!({ "id": second, "body": "Carl's" })));
        run_as(&mut doc, &bob, Role::Edit, "comment.delete", json!({ "id": carls })).unwrap();
        run_as(&mut doc, &bob, Role::Edit, "comment.move", json!({ "id": second, "anchor": { "point": { "x": 2, "y": 2 } } })).unwrap();
        run_as(&mut doc, &bob, Role::Edit, "comment.delete", json!({ "id": second })).unwrap();
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"], json!([]));
        // One who may only view: every write is refused as read-only, and reading still works.
        for (command, params) in [
            ("comment.add", json!({ "anchor": at, "body": "x" })),
            ("comment.reply", json!({ "id": "thread:x", "body": "x" })),
            ("comment.resolve", json!({ "id": "thread:x" })),
            ("comment.delete", json!({ "id": "thread:x" })),
        ] {
            let refused = run_as(&mut doc, &ann, Role::View, command, params).unwrap_err().to_string();
            assert!(refused.starts_with("read-only:"), "{command}: {refused}");
        }
        assert!(list(&doc, &json!({})).is_ok());
        assert_eq!(Role::parse("comment"), Some(Role::Comment));
        assert_eq!(Role::parse("owner"), None);
        assert_eq!(Caller::at(&ann, "2026-12-10T09:30:00Z").role, Role::Edit);
    }

    /// An `ai/run` step the kit editor runs (the page's `editor.commands.run`, as the person's
    /// agent) writes the person's display name, not the label `ai/run`; a named agent keeps its
    /// own, and without the person's name the comment has none (document-data-1218 review R6).
    #[test]
    fn a_step_the_page_runs_writes_the_persons_name() {
        let run = Origin::agent("person:robin").with_label(RUN_LABEL);
        let caller = Caller::serving(&run, Role::Edit, Some("Robin"));
        assert_eq!((caller.principal.as_str(), caller.name.as_deref(), caller.person), ("agent:robin", Some("Robin"), false));
        assert_eq!(Caller::serving(&run, Role::Edit, None).name, None, "never `ai/run`");
        assert_eq!(Caller::at(&run, "2026-12-10T09:30:00Z").name, None);
        let named = Origin::agent("person:robin").with_label("claude-code-x3k9");
        assert_eq!(Caller::serving(&named, Role::Edit, Some("Robin")).name.as_deref(), Some("claude-code-x3k9"));
        let person = Origin::person("person:robin");
        assert_eq!(Caller::serving(&person, Role::Comment, Some("Robin")).name.as_deref(), Some("Robin"));
        assert_eq!(Caller::serving(&person, Role::Comment, Some("Robin")).role, Role::Comment);
        // Written through the shared commands, the comment carries the name.
        let mut doc = document();
        let caller = Caller::serving(&run, Role::Edit, Some("Robin"));
        let at = json!({ "point": { "x": 0, "y": 0 } });
        doc.transact(&run, |tx| {
            write(tx, "comment.add", &json!({ "anchor": at, "body": "From the page" }), &caller, &Page)
                .map_err(|error| crate::kdm::KdmError::InvalidValue { ty: String::new(), field: String::new(), reason: error.to_string() })
        })
        .unwrap();
        let comment = &list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0];
        assert_eq!((comment["author"].clone(), comment["name"].clone()), (json!("agent:robin"), json!("Robin")));
    }

    /// Case sdk.agent.comment-author/two-authors: one person cannot write, edit or delete as another by
    /// naming them: only the page's own person names the author, since the host tells the page who they are.
    #[test]
    fn a_person_named_by_the_origin_writes_as_nobody_else() {
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let mut doc = document();
        let ann = Origin::person("person:ann");
        let thread = id_of(run_by(&mut doc, &ann, &Caller::serving(&ann, Role::Edit, None), "comment.add", json!({ "anchor": at, "body": "Mine" })));
        let bob = Origin::person("person:bob");
        let caller = Caller::serving(&bob, Role::Edit, None);
        for (command, params) in [
            ("comment.add", json!({ "anchor": at, "body": "x", "author": "person:ann" })),
            ("comment.reply", json!({ "id": thread, "body": "x", "author": "person:ann" })),
            ("comment.reply", json!({ "id": thread, "body": "x", "name": "Ann" })),
        ] {
            let refused = run_by(&mut doc, &bob, &caller, command, params.clone()).unwrap_err().to_string();
            assert!(refused.contains("not yours to give"), "{command} {params}: {refused}");
        }
        run_by(&mut doc, &bob, &caller, "comment.reply", json!({ "id": thread, "body": "Bob's" })).unwrap();
        // The page's own person says who the host knows them as.
        let local = Origin::person(LOCAL_PERSON);
        let caller = Caller::serving(&local, Role::Edit, Some("Carol"));
        run_by(&mut doc, &local, &caller, "comment.reply", json!({ "id": thread, "body": "Carol's", "author": "u_7" })).unwrap();
        let listed = list(&doc, &json!({})).unwrap();
        let authors: Vec<_> = listed["threads"][0]["comments"].as_array().unwrap().iter().map(|comment| comment["author"].clone()).collect();
        assert_eq!(authors, [json!("person:ann"), json!("person:bob"), json!("u_7")]);
    }

    /// A comment whose author is only a name (as a file that keeps names, not user ids, gives it:
    /// author empty, the same as its name, or no name) is the caller's own when that name is the
    /// caller's display name; an author that is a principal id is matched by id alone (the document
    /// data standard's name-only authors, KitCommon CM-C12).
    #[test]
    fn a_name_only_author_is_matched_by_the_callers_name() {
        assert!(is_own("Robin", Some("Robin"), "person:robin", Some("Robin")));
        assert!(is_own("", Some("Robin"), "person:robin", Some("Robin")));
        assert!(is_own("Robin", None, "person:robin", Some("Robin")));
        assert!(!is_own("Robin", Some("Robin"), "person:kai", Some("Kai")));
        assert!(!is_own("Robin", Some("Robin"), "person:robin", None), "a caller without a name owns no name-only comment");
        assert!(!is_own("person:ann", Some("Robin"), "person:bob", Some("Robin")), "a principal id is never matched by name");
        assert!(is_own("person:ann", Some("Ann"), "person:ann", None));
        assert!(!is_own("", None, "person:robin", Some("Robin")), "no author and no name is no one's");

        let mut doc = document();
        let import = Origin::person("person:import");
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let thread = id_of(run_as(
            &mut doc,
            &import,
            Role::Edit,
            "comment.add",
            json!({ "anchor": at, "author": "Robin", "name": "Robin", "body": "From the file" }),
        ));
        let comment = list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0]["id"].as_str().unwrap().to_owned();
        let named = |doc: &mut KdmState, principal: &str, name: Option<&str>, command: &str, params: Value| {
            let origin = Origin::person(principal);
            let caller = Caller::at(&origin, "2026-12-10T09:30:00Z").with_role(Role::Comment).with_person_name(name);
            doc.transact(&origin, |tx| {
                write(tx, command, &params, &caller, &Page).map_err(|error| crate::kdm::KdmError::InvalidValue {
                    ty: String::new(),
                    field: String::new(),
                    reason: error.to_string(),
                })
            })
            .map_err(|error| KitError::new(error.to_string()))
        };
        for (principal, name) in [("person:kai", Some("Kai")), ("person:robin", None)] {
            let refused = named(&mut doc, principal, name, "comment.edit", json!({ "id": comment, "body": "x" })).unwrap_err().to_string();
            assert!(refused.contains("only its author changes it"), "{principal}: {refused}");
            let refused = named(&mut doc, principal, name, "comment.move", json!({ "id": thread, "anchor": { "point": { "x": 1, "y": 1 } } }))
                .unwrap_err()
                .to_string();
            assert!(refused.contains("only its author"), "{principal}: {refused}");
        }
        named(&mut doc, "person:robin", Some("Robin"), "comment.edit", json!({ "id": comment, "body": "Edited by Robin" })).unwrap();
        named(&mut doc, "person:robin", Some("Robin"), "comment.move", json!({ "id": thread, "anchor": { "point": { "x": 1, "y": 1 } } })).unwrap();
        named(&mut doc, "person:robin", Some("Robin"), "comment.delete", json!({ "id": thread })).unwrap();
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"], json!([]));
        // An agent keeps its own name; the person's is for a person.
        let agent = Origin { kind: OriginKind::Agent, principal: "person:robin".into(), label: Some("claude-code-x3k9".into()) };
        assert_eq!(Caller::at(&agent, "2026-12-10T09:30:00Z").with_person_name(Some("Robin")).name.as_deref(), Some("claude-code-x3k9"));
    }

    /// Case sdk.agent.comment-author/two-authors: an agent and the person it acts for are two
    /// authors, whatever the host's ids look like. Neither changes the other's words, and an agent
    /// open to comment alone neither deletes nor moves them.
    #[test]
    fn an_agent_and_its_person_are_two_authors_whatever_their_id() {
        for (person, agent) in [
            ("u_42", "agent:u_42"),
            ("person:u_42", "agent:u_42"),
            ("user:ann@example.org", "agent:user:ann@example.org"),
            ("agent:helper", "agent:helper"),
            ("agent", "agent"),
            ("", "agent"),
            ("agentur", "agent:agentur"),
        ] {
            assert_eq!(author_of(&Origin::agent(person)), agent, "the agent of {person:?}");
            assert_eq!(author_of(&Origin::person(person)), person, "a person is who they are");
        }

        let mut doc = document();
        let (robin, agent) = (Origin::person("u_42"), Origin::agent("u_42").with_label("claude-code-x3k9"));
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let thread = id_of(run(&mut doc, &robin, "comment.add", json!({ "anchor": at, "body": "Robin's words" })));
        let reply = id_of(run(&mut doc, &agent, "comment.reply", json!({ "id": thread, "body": "The agent's words" })));
        let read = |doc: &KdmState| -> Vec<(Value, Value)> {
            let comments = list(doc, &json!({})).unwrap()["threads"][0]["comments"].clone();
            comments.as_array().unwrap().iter().map(|comment| (comment["author"].clone(), comment["body"].clone())).collect()
        };
        let written = [(json!("u_42"), json!("Robin's words")), (json!("agent:u_42"), json!("The agent's words"))];
        assert_eq!(read(&doc), written);
        let first = list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0]["id"].clone();
        for (origin, role, command, params) in [
            (&agent, Role::Edit, "comment.edit", json!({ "id": first, "body": "x" })),
            (&robin, Role::Edit, "comment.edit", json!({ "id": reply, "body": "x" })),
            (&agent, Role::Comment, "comment.delete", json!({ "id": first })),
            (&agent, Role::Comment, "comment.delete", json!({ "id": thread })),
            (&agent, Role::Comment, "comment.move", json!({ "id": thread, "anchor": at })),
        ] {
            let refused = run_as(&mut doc, origin, role, command, params.clone()).unwrap_err().to_string();
            assert!(refused.contains("only its author"), "{command} {params}: {refused}");
        }
        assert_eq!(read(&doc), written, "a refusal changes nothing");
        run(&mut doc, &agent, "comment.edit", json!({ "id": reply, "body": "The agent's own" })).unwrap();
        assert_eq!(read(&doc)[1], (json!("agent:u_42"), json!("The agent's own")));
    }

    /// Case sdk.agent.comment-author/two-authors: a comment whose author is only a name (read from a
    /// file) is the person's who has it, never an agent's, whatever the agent is called: by its
    /// person's name (a step the page runs for them) or by a label it chose.
    #[test]
    fn an_agent_owns_no_comment_by_its_name() {
        for (author, name) in [("Robin", Some("Robin")), ("", Some("Robin")), ("Robin", None)] {
            assert!(!is_own(author, name, "agent:robin", Some("Robin")), "{author:?} {name:?}");
            assert!(!is_own(author, name, "agent", Some("Robin")), "{author:?} {name:?}");
            assert!(is_own(author, name, "u_42", Some("Robin")), "the person's own: {author:?} {name:?}");
        }
        assert!(is_own("agent:robin", None, "agent:robin", None) && is_own("agent:robin", Some("Robin"), "agent:robin", Some("Other")));

        let mut doc = document();
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let read = json!({ "anchor": at, "author": "Robin", "name": "Robin", "body": "From the file" });
        let thread = id_of(run(&mut doc, &Origin::person("person:import"), "comment.add", read));
        let comment = list(&doc, &json!({})).unwrap()["threads"][0]["comments"][0]["id"].clone();
        let mut serving = |origin: &Origin, role: Role, command: &str, params: Value| {
            run_by(&mut doc, origin, &Caller::serving(origin, role, Some("Robin")), command, params).map_err(|error| error.to_string())
        };
        for label in [RUN_LABEL, "Robin"] {
            let agent = Origin::agent("person:robin").with_label(label);
            for (role, command, params) in [
                (Role::Edit, "comment.edit", json!({ "id": comment, "body": "x" })),
                (Role::Comment, "comment.delete", json!({ "id": comment })),
                (Role::Comment, "comment.move", json!({ "id": thread, "anchor": at })),
            ] {
                let refused = serving(&agent, role, command, params).unwrap_err();
                assert!(refused.contains("only its author"), "{label} {command}: {refused}");
            }
        }
        serving(&Origin::person("u_42"), Role::Comment, "comment.edit", json!({ "id": comment, "body": "Edited by Robin" })).unwrap();
    }

    /// `comment.add`, `comment.reply` and `comment.edit` take the people the text mentions, check
    /// them (inside the body, not overlapping, covering `@` and the name) and keep them, so
    /// `comment.list` and the comments part give them back; an edit replaces them.
    #[test]
    fn the_shared_commands_keep_mentions() {
        let mut doc = mentioning();
        let ann = Origin::person("person:ann");
        let at = json!({ "point": { "x": 0, "y": 0 } });
        let bo = json!({ "person": "u_7", "name": "Bo Chen", "start": 0, "length": 8 });
        let thread = id_of(run(&mut doc, &ann, "comment.add", json!({ "anchor": at, "body": "@Bo Chen is this right?", "mentions": [bo] })));
        let reply = id_of(run(
            &mut doc,
            &ann,
            "comment.reply",
            json!({ "id": thread, "body": "and 😀 @ada", "mentions": [{ "person": "u_9", "name": "Ada", "start": 7, "length": 4 }] }),
        ));
        let comments = list(&doc, &json!({})).unwrap()["threads"][0]["comments"].clone();
        assert_eq!(comments[0]["mentions"], json!([bo]));
        assert_eq!(comments[1]["mentions"], json!([{ "person": "u_9", "name": "Ada", "start": 7, "length": 4 }]), "UTF-16 units, any letter case");
        for (mentions, why) in [
            (json!([{ "person": "u_7", "name": "Bo Chen", "start": 0, "length": 40 }]), "past the body"),
            (
                json!([{ "person": "u_7", "name": "Bo", "start": 0, "length": 3 }, { "person": "u_8", "name": "Bo Chen", "start": 0, "length": 8 }]),
                "covers another",
            ),
            (json!([{ "person": "u_7", "name": "Ada", "start": 0, "length": 8 }]), "not \"@Ada\""),
            (json!([{ "person": "u_7", "name": "Bo Chen", "start": "0", "length": 8 }]), "a list of"),
        ] {
            let refused = run(&mut doc, &ann, "comment.reply", json!({ "id": thread, "body": "@Bo Chen again", "mentions": mentions }))
                .unwrap_err()
                .to_string();
            assert!(refused.starts_with("invalid-params:") && refused.contains(why), "{why}: {refused}");
        }
        run(&mut doc, &ann, "comment.edit", json!({ "id": reply, "body": "@Bo Chen instead", "mentions": [bo] })).unwrap();
        assert_eq!(list(&doc, &json!({})).unwrap()["threads"][0]["comments"][1]["mentions"], json!([bo]));
        run(&mut doc, &ann, "comment.edit", json!({ "id": reply, "body": "Nobody now" })).unwrap();
        assert!(list(&doc, &json!({})).unwrap()["threads"][0]["comments"][1].get("mentions").is_none(), "an edit without mentions takes them out");
        // The comments part keeps them with the person ids.
        let part = part_of(&doc, CommentsRole::Mirror);
        assert_eq!(part.threads[0].comments[0].mentions, vec![mention("u_7", "Bo Chen", 0, 8)]);
        // A kit whose Comment declares no `mentions` refuses them by name, and takes a comment without.
        let mut plain = document();
        let refused = run(&mut plain, &ann, "comment.add", json!({ "anchor": at, "body": "@Bo Chen", "mentions": [bo] })).unwrap_err().to_string();
        assert!(refused.contains("declares the field `mentions`"), "{refused}");
        run(&mut plain, &ann, "comment.add", json!({ "anchor": at, "body": "@Bo Chen", "mentions": [] })).unwrap();
    }
}
