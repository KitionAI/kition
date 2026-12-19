// Copied from kition-sdk crates/kition-kit/src/comments/quote.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Experimental: an anchor named by the text it quotes (KitCommon CM-C3, "Experimental: an anchor
//! named by its quoted text"). The names and the rules below may change, without an alias, until
//! the form graduates.
//!
//! An agent that has read a document names a place by the words it holds, `{ quote, prefix?,
//! suffix?, occurrence?, ids?, field?, page? }` with no `range`. [`resolve`] finds that place in the
//! kit's text and answers the canonical anchor (`ids`, `field`, `range`, `quote`, `page`), the one a
//! person's selection makes; `prefix`, `suffix` and `occurrence` are only read here and never
//! stored.
//!
//! The rules:
//!
//! 1. The kit gives its text in document order as [`Segment`]s (a paragraph, a cell, a shape's
//!    text). `ids`, `field` and `page` keep the search to the segments they name; none of them
//!    searches all. A match lies inside one segment.
//! 2. `quote` matches exactly, Unicode scalar for scalar. `prefix` is the text right before the
//!    match and `suffix` the text right after it; they are compared without the white space at
//!    their ends, a run of white space compares as one space, and they may reach into the
//!    neighbouring segments, whose boundary counts as white space.
//! 3. Exactly one match: that place.
//! 4. Several: with `occurrence` (from 1, in document order, counted among the matches that also
//!    satisfy `prefix` and `suffix`) that one; an `occurrence` beyond them is refused with their
//!    count (`invalid-value`). Without it the call is refused (`invalid-value`, KHP A44: an
//!    ambiguous reference lists the candidates and is never guessed): each candidate's
//!    `occurrence`, the object's `id`, its `page`, and about [`AROUND`] scalars of text `before`
//!    and `after` it, at most [`MAX_CANDIDATES`] of them, with the `total`.
//! 5. None: refused (`not-found`). When the quote occurs but not with that `prefix` or `suffix`,
//!    the refusal lists those places as in rule 4. When it occurs only once white space is left
//!    out (a run of another length, a space more or less), full-width forms of ASCII are read as
//!    ASCII and curly quote marks as straight ones, the refusal gives the document's own text for
//!    those places ([`Near`], at most [`MAX_CANDIDATES`]) to copy and retry; it is never used by
//!    itself.
//! 6. With a `range`, the anchor is not this form: the kit's own check reads it.
//!
//! A `quote` that is empty or blank, longer than [`MAX_QUOTE`] scalars, a `prefix` or `suffix`
//! longer than [`MAX_CONTEXT`], an `occurrence` that is not a positive integer, and `prefix`,
//! `suffix` or `occurrence` without a `quote` (or beside a `range`) are `invalid-params`.
//!
//! Offsets are Unicode scalar values (Rust `char`s) of the segment's text, as the anchor's `range`
//! counts them; not bytes, not UTF-16 units.

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::kdm::comment::{AnchorRange, CommentAnchor};
use crate::session::KitError;

/// The longest `quote`, in Unicode scalar values: a sentence or a paragraph, never a page.
pub const MAX_QUOTE: usize = 1_000;
/// The longest `prefix` or `suffix`, in Unicode scalar values.
pub const MAX_CONTEXT: usize = 200;
/// The most candidates a refusal lists; it gives the total beside them.
pub const MAX_CANDIDATES: usize = 10;
/// About how many scalars of text before and after a candidate a refusal shows.
pub const AROUND: usize = 30;

/// The members of the quoted-text form of an anchor.
pub const MEMBERS: [&str; 7] = ["quote", "prefix", "suffix", "occurrence", "ids", "field", "page"];
/// The members only read to find the place, never stored.
pub const INPUT_ONLY: [&str; 3] = ["prefix", "suffix", "occurrence"];
/// The input-only members as a kit's anchor notation writes them, to put beside its own members
/// (`{ range?: …, quote?: string, prefix?: string, suffix?: string, occurrence?: integer }`).
pub const NOTATION: &str = "prefix?: string, suffix?: string, occurrence?: integer";

/// One run of the kit's text, in document order: a paragraph, a cell, the text of a shape.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    /// The object the text is in, by the id its anchors name (`ids`).
    pub id: String,
    /// The field of the object that holds the text (`field`, `"text"`).
    pub field: String,
    /// The page, slide or sheet the object is on, by id; `None` for a kit without pages.
    pub page: Option<String>,
    /// The text.
    pub text: String,
}

/// What names a place by its quoted text ([`parse`] reads it from an anchor).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// The text of the place, exactly.
    pub quote: String,
    /// The text right before it.
    pub prefix: Option<String>,
    /// The text right after it.
    pub suffix: Option<String>,
    /// Which match, from 1, in document order.
    pub occurrence: Option<usize>,
    /// Only in these objects (none: all).
    pub ids: Vec<String>,
    /// Only in this field.
    pub field: Option<String>,
    /// Only on this page.
    pub page: Option<String>,
}

/// The one place a [`Query`] names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The index of its segment in the segments given.
    pub segment: usize,
    /// The segment's object.
    pub id: String,
    /// The segment's field.
    pub field: String,
    /// The segment's page.
    pub page: Option<String>,
    /// Where the quote starts in the segment's text, in Unicode scalar values.
    pub start: usize,
    /// Where it ends (exclusive), in Unicode scalar values.
    pub end: usize,
    /// The text there: the query's `quote`.
    pub quote: String,
}

impl Found {
    /// The canonical anchor of the place: `{ ids: [id], field, range: { start, end }, quote,
    /// page? }`, what a kit's [`super::Anchors::check`] reads as a person's selection.
    #[must_use]
    pub fn value(&self) -> Value {
        let mut anchor = json!({
            "ids": [self.id],
            "field": self.field,
            "range": { "start": self.start, "end": self.end },
            "quote": self.quote,
        });
        if let (Some(page), Some(members)) = (&self.page, anchor.as_object_mut()) {
            members.insert("page".into(), json!(page));
        }
        anchor
    }

    /// The same anchor as the stored structure.
    #[must_use]
    pub fn anchor(&self) -> CommentAnchor {
        CommentAnchor {
            ids: vec![self.id.clone()],
            field: Some(self.field.clone()),
            range: Some(AnchorRange { start: self.start as u64, end: self.end as u64 }),
            page: self.page.clone(),
            quote: Some(self.quote.clone()),
            ..CommentAnchor::default()
        }
    }
}

/// A place a refusal lists, to tell it from the others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Candidate {
    /// Its number, from 1, in document order: the `occurrence` that names it.
    pub occurrence: usize,
    /// Its object.
    pub id: String,
    /// Its page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// About [`AROUND`] scalars of the text right before it (white space runs as one space).
    pub before: String,
    /// About [`AROUND`] scalars of the text right after it.
    pub after: String,
}

/// The document's own text where the quote matches once white space, full-width forms and quote
/// marks are made plain: what to quote instead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Near {
    /// Its object.
    pub id: String,
    /// Its page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The text as the document has it.
    pub text: String,
}

/// Why a [`Query`] names no one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The query itself is wrong (`invalid-params`).
    Invalid(String),
    /// `ids`, `field` or `page` name no text (`not-found`).
    Outside(String),
    /// Several places match and no `occurrence` picks one (`invalid-value`).
    Ambiguous {
        /// How many places match.
        total: usize,
        /// The first [`MAX_CANDIDATES`] of them.
        candidates: Vec<Candidate>,
    },
    /// `occurrence` is beyond the places that match (`invalid-value`).
    Beyond {
        /// The `occurrence` asked for.
        occurrence: usize,
        /// How many places match.
        total: usize,
    },
    /// No place matches (`not-found`).
    NotFound {
        /// The quote's own text, as asked.
        quote: String,
        /// How many places hold the quote but not the `prefix` or `suffix` given.
        total: usize,
        /// The first [`MAX_CANDIDATES`] of those.
        candidates: Vec<Candidate>,
        /// Where the quote matches once made plain (only when it occurs nowhere as it is).
        near: Vec<Near>,
    },
}

impl Refusal {
    /// The error code (KHP A18): `invalid-params`, `invalid-value` or `not-found`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid-params",
            Self::Ambiguous { .. } | Self::Beyond { .. } => "invalid-value",
            Self::Outside(_) | Self::NotFound { .. } => "not-found",
        }
    }

    /// What is wrong and how to go on, without the code.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Invalid(message) | Self::Outside(message) => message.clone(),
            Self::Ambiguous { total, candidates } => format!(
                "the quote occurs at {total} places; name one with `occurrence` (1 to {total}, in document order), or tell them apart with `prefix` (the text right before it) or `suffix` (the text right after it): {}",
                listed(candidates, *total)
            ),
            Self::Beyond { occurrence, total } => {
                format!("`occurrence` is {occurrence}, but the quote occurs at {total} place{}: 1 to {total}", if *total == 1 { "" } else { "s" })
            }
            Self::NotFound { quote, total, candidates, near } => {
                if *total > 0 {
                    format!(
                        "the quote occurs at {total} place{}, none with that `prefix` and `suffix`: correct them, or leave them out and name the place with `occurrence`: {}",
                        if *total == 1 { "" } else { "s" },
                        listed(candidates, *total)
                    )
                } else if near.is_empty() {
                    format!("the text {quote:?} does not occur in the document; quote the document's text exactly, as a read of it gives it")
                } else {
                    let places: Vec<String> = near
                        .iter()
                        .map(|near| {
                            format!("{:?} in {}{}", near.text, near.id, near.page.as_ref().map(|page| format!(" on {page}")).unwrap_or_default())
                        })
                        .collect();
                    format!(
                        "the text {quote:?} does not occur in the document as written; it has {} (other white space, full-width or quote marks): quote that text exactly",
                        places.join(", ")
                    )
                }
            }
        }
    }

    /// The refusal as data: `{ code, message, total?, candidates?, occurrence?, near? }`, with each
    /// candidate `{ occurrence, id, page?, before, after }` and each near place `{ id, page?, text }`.
    #[must_use]
    pub fn data(&self) -> Value {
        let mut data = json!({ "code": self.code(), "message": self.message() });
        let Some(members) = data.as_object_mut() else { return data };
        match self {
            Self::Invalid(_) | Self::Outside(_) => {}
            Self::Ambiguous { total, candidates } => {
                members.insert("total".into(), json!(total));
                members.insert("candidates".into(), json!(candidates));
            }
            Self::Beyond { occurrence, total } => {
                members.insert("occurrence".into(), json!(occurrence));
                members.insert("total".into(), json!(total));
            }
            Self::NotFound { total, candidates, near, .. } => {
                members.insert("total".into(), json!(total));
                if !candidates.is_empty() {
                    members.insert("candidates".into(), json!(candidates));
                }
                if !near.is_empty() {
                    members.insert("near".into(), json!(near));
                }
            }
        }
        data
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for Refusal {}

impl From<Refusal> for KitError {
    fn from(refusal: Refusal) -> Self {
        Self::new(refusal.to_string())
    }
}

/// The candidates as a refusal's message lists them.
fn listed(candidates: &[Candidate], total: usize) -> String {
    let mut parts: Vec<String> = candidates
        .iter()
        .map(|candidate| {
            format!(
                "{}. {}{}: after {:?}, before {:?}",
                candidate.occurrence,
                candidate.id,
                candidate.page.as_ref().map(|page| format!(" on {page}")).unwrap_or_default(),
                candidate.before,
                candidate.after
            )
        })
        .collect();
    if total > candidates.len() {
        parts.push(format!("(the first {} of {total})", candidates.len()));
    }
    parts.join("; ")
}

fn invalid(message: impl Into<String>) -> Refusal {
    Refusal::Invalid(message.into())
}

const FORM: &str = "`{ quote, prefix?, suffix?, occurrence?, ids?, field?, page? }`";

/// Whether `anchor` is the quoted-text form: an object with a `quote`, `prefix`, `suffix` or
/// `occurrence` and no `range`.
#[must_use]
pub fn is_quoted(anchor: &Value) -> bool {
    anchor.as_object().is_some_and(|members| {
        !members.contains_key("range")
            && ["quote", "prefix", "suffix", "occurrence"].iter().any(|key| members.get(*key).is_some_and(|value| !value.is_null()))
    })
}

/// The [`Query`] of an anchor in the quoted-text form ([`is_quoted`]); `None` for any other anchor,
/// which the kit's check reads. Refused (`invalid-params`): `prefix`, `suffix` or `occurrence`
/// without a `quote` or beside a `range`, a member the form does not take, a member of the wrong
/// type, and a query [`check`] refuses.
pub fn parse(anchor: &Value) -> Result<Option<Query>, Refusal> {
    let Some(members) = anchor.as_object() else { return Ok(None) };
    let given = |key: &str| members.get(key).is_some_and(|value| !value.is_null());
    let input_only = INPUT_ONLY.into_iter().find(|key| given(key));
    if members.contains_key("range") {
        if let Some(key) = input_only {
            return Err(invalid(format!("`anchor.{key}` finds the place of a `quote` given without `range`; beside a `range`, leave it out")));
        }
        return Ok(None);
    }
    if !given("quote") {
        if let Some(key) = input_only {
            return Err(invalid(format!("`anchor.{key}` goes with a `quote`: {FORM}, with the text of the place in `quote`")));
        }
        return Ok(None);
    }
    if let Some(other) = members.keys().find(|key| !MEMBERS.contains(&key.as_str())) {
        return Err(invalid(format!("`anchor` names its place by `quote`, which takes {FORM}; it has `{other}`")));
    }
    let string = |key: &str| -> Result<Option<String>, Refusal> {
        match members.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(invalid(format!("`anchor.{key}` is {other}: a string"))),
        }
    };
    let occurrence = match members.get("occurrence") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64().and_then(|number| usize::try_from(number).ok()).filter(|number| *number >= 1) {
            Some(number) => Some(number),
            None => return Err(invalid(format!("`anchor.occurrence` is {value}: which place, a whole number from 1 (1 for the first)"))),
        },
    };
    let ids = match members.get("ids") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned).ok_or_else(|| invalid(format!("`anchor.ids` holds {item}: object ids, strings"))))
            .collect::<Result<_, _>>()?,
        Some(other) => return Err(invalid(format!("`anchor.ids` is {other}: a list of object ids"))),
    };
    let query = Query {
        quote: string("quote")?.unwrap_or_default(),
        prefix: string("prefix")?,
        suffix: string("suffix")?,
        occurrence,
        ids,
        field: string("field")?,
        page: string("page")?,
    };
    check(&query)?;
    Ok(Some(query))
}

/// Refuses a query no text can answer (`invalid-params`): an empty or blank `quote`, one over
/// [`MAX_QUOTE`] scalars, a `prefix` or `suffix` over [`MAX_CONTEXT`], an `occurrence` of 0.
pub fn check(query: &Query) -> Result<(), Refusal> {
    if query.quote.trim().is_empty() {
        return Err(invalid("`anchor.quote` is empty: the text of the place, exactly as the document has it"));
    }
    if query.quote.chars().count() > MAX_QUOTE {
        return Err(invalid(format!(
            "`anchor.quote` is longer than {MAX_QUOTE} characters: quote a shorter part of the place, with `prefix` or `suffix` if it occurs more than once"
        )));
    }
    for (key, text) in [("prefix", &query.prefix), ("suffix", &query.suffix)] {
        if text.as_ref().is_some_and(|text| text.chars().count() > MAX_CONTEXT) {
            return Err(invalid(format!("`anchor.{key}` is longer than {MAX_CONTEXT} characters: a few words are enough")));
        }
    }
    if query.occurrence == Some(0) {
        return Err(invalid("`anchor.occurrence` is 0: which place, a whole number from 1 (1 for the first)"));
    }
    Ok(())
}

/// The schema members a kit adds to its `anchor` parameter for this form: `prefix`, `suffix`,
/// `occurrence`, each described as experimental.
#[must_use]
pub fn schema_members() -> Map<String, Value> {
    let mut members = Map::new();
    members.insert(
        "prefix".into(),
        json!({ "type": "string", "description": "Experimental: with `quote` and no `range`, the text right before the quoted text, to tell apart places where it occurs more than once. White space at its ends does not count; it may reach into the text before. Not stored." }),
    );
    members.insert(
        "suffix".into(),
        json!({ "type": "string", "description": "Experimental: with `quote` and no `range`, the text right after the quoted text, to tell apart places where it occurs more than once. White space at its ends does not count; it may reach into the text after. Not stored." }),
    );
    members.insert(
        "occurrence".into(),
        json!({ "type": "integer", "minimum": 1, "description": "Experimental: with `quote` and no `range`, which place the quote names when it occurs more than once: 1 for the first, in document order, counted among the places that also match `prefix` and `suffix`. Not stored." }),
    );
    members
}

/// The description of `quote` for a kit whose anchor has none of its own.
pub const QUOTE_DESCRIPTION: &str = "The text the thread is on, as comment.list reads it. Experimental: given without `range`, it names the place itself, the one place in the document's text that holds it exactly; `prefix`, `suffix` or `occurrence` pick one when it occurs more than once.";

/// `schema`, a kit's `anchor` parameter schema, with the members of this form added to its
/// `properties` ([`schema_members`], and `quote` when it has none).
#[must_use]
pub fn with_quote(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        let properties = object.entry("properties").or_insert_with(|| json!({}));
        if let Some(properties) = properties.as_object_mut() {
            properties.entry("quote").or_insert_with(|| json!({ "type": "string", "description": QUOTE_DESCRIPTION }));
            for (key, member) in schema_members() {
                properties.insert(key, member);
            }
        }
    }
    schema
}

/// The one place in `segments` that `query` names, or why there is none (the module's rules).
pub fn resolve(segments: &[Segment], query: &Query) -> Result<Found, Refusal> {
    check(query)?;
    let in_scope = |segment: &Segment| {
        (query.ids.is_empty() || query.ids.contains(&segment.id))
            && query.field.as_ref().is_none_or(|field| *field == segment.field)
            && query.page.as_ref().is_none_or(|page| segment.page.as_ref() == Some(page))
    };
    if !segments.iter().any(in_scope) {
        let mut named = Vec::new();
        if !query.ids.is_empty() {
            named.push(format!("`ids` {:?}", query.ids));
        }
        if let Some(field) = &query.field {
            named.push(format!("`field` {field:?}"));
        }
        if let Some(page) = &query.page {
            named.push(format!("`page` {page:?}"));
        }
        return Err(Refusal::Outside(if named.is_empty() {
            "the document has no text to quote".to_owned()
        } else {
            format!("{} name no text of the document; leave them out to search all of it", named.join(" and "))
        }));
    }

    // The whole text, the segments joined by a line break: what `prefix`, `suffix` and the
    // candidates' context read across segments.
    let mut document: Vec<char> = Vec::new();
    let mut starts = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            document.push('\n');
        }
        starts.push(document.len());
        document.extend(segment.text.chars());
    }
    let start_of = |segment: usize| starts.get(segment).copied().unwrap_or(0);

    let length = query.quote.chars().count();
    let prefix: Vec<char> = query.prefix.as_deref().map(plain_context).unwrap_or_default();
    let suffix: Vec<char> = query.suffix.as_deref().map(plain_context).unwrap_or_default();
    let mut exact: Vec<(usize, usize)> = Vec::new();
    for (index, segment) in segments.iter().enumerate().filter(|(_, segment)| in_scope(segment)) {
        exact.extend(occurrences(&segment.text, &query.quote).into_iter().map(|start| (index, start)));
    }
    let fits = |(segment, start): &(usize, usize)| {
        let at = start_of(*segment) + start;
        ends_before(&document, at, &prefix) && starts_after(&document, at + length, &suffix)
    };
    let matched: Vec<(usize, usize)> = exact.iter().copied().filter(fits).collect();
    let candidates = |places: &[(usize, usize)]| -> Vec<Candidate> {
        places
            .iter()
            .take(MAX_CANDIDATES)
            .enumerate()
            .map(|(number, (segment, start))| {
                let at = start_of(*segment) + start;
                let owner = segments.get(*segment);
                Candidate {
                    occurrence: number + 1,
                    id: owner.map(|owner| owner.id.clone()).unwrap_or_default(),
                    page: owner.and_then(|owner| owner.page.clone()),
                    before: shown(document.get(at.saturating_sub(AROUND)..at).unwrap_or_default()),
                    after: shown(document.get(at + length..(at + length + AROUND).min(document.len())).unwrap_or_default()),
                }
            })
            .collect()
    };
    let found = |(segment, start): (usize, usize)| {
        let owner = segments.get(segment).cloned().unwrap_or_default();
        Found { segment, id: owner.id, field: owner.field, page: owner.page, start, end: start + length, quote: query.quote.clone() }
    };
    match (matched.len(), query.occurrence) {
        (0, _) => {
            let near = if exact.is_empty() { near(segments, &in_scope, &query.quote) } else { Vec::new() };
            Err(Refusal::NotFound { quote: query.quote.clone(), total: exact.len(), candidates: candidates(&exact), near })
        }
        (total, Some(occurrence)) => matched.get(occurrence - 1).copied().map(found).ok_or(Refusal::Beyond { occurrence, total }),
        (1, None) => Ok(found(matched.first().copied().unwrap_or_default())),
        (total, None) => Err(Refusal::Ambiguous { total, candidates: candidates(&matched) }),
    }
}

/// Where `quote` starts in `text`, in scalars, every place (overlapping ones too).
fn occurrences(text: &str, quote: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let (mut from, mut counted, mut scalars) = (0, 0, 0);
    while let Some(at) = text.get(from..).and_then(|rest| rest.find(quote)) {
        let byte = from + at;
        scalars += text.get(counted..byte).map_or(0, |part| part.chars().count());
        counted = byte;
        found.push(scalars);
        from = byte + text.get(byte..).and_then(|rest| rest.chars().next()).map_or(1, char::len_utf8);
    }
    found
}

/// `text` as `prefix` and `suffix` compare: without white space at its ends, each run of white
/// space one space.
fn plain_context(text: &str) -> Vec<char> {
    let mut plain = Vec::new();
    for word in text.split_whitespace() {
        if !plain.is_empty() {
            plain.push(' ');
        }
        plain.extend(word.chars());
    }
    plain
}

/// Whether the text before `at` ends with `want` ([`plain_context`]), white space between them
/// and inside `want`'s runs of any length.
fn ends_before(document: &[char], at: usize, want: &[char]) -> bool {
    let space = |index: usize| document.get(index).is_some_and(|c| c.is_whitespace());
    let mut index = at;
    while index > 0 && space(index - 1) {
        index -= 1;
    }
    for &wanted in want.iter().rev() {
        if wanted == ' ' {
            if index == 0 || !space(index - 1) {
                return false;
            }
            while index > 0 && space(index - 1) {
                index -= 1;
            }
        } else {
            if index == 0 || document.get(index - 1) != Some(&wanted) {
                return false;
            }
            index -= 1;
        }
    }
    true
}

/// Whether the text from `at` starts with `want`, as [`ends_before`] compares.
fn starts_after(document: &[char], at: usize, want: &[char]) -> bool {
    let space = |index: usize| document.get(index).is_some_and(|c| c.is_whitespace());
    let mut index = at;
    while space(index) {
        index += 1;
    }
    for &wanted in want {
        if wanted == ' ' {
            if !space(index) {
                return false;
            }
            while space(index) {
                index += 1;
            }
        } else {
            if document.get(index) != Some(&wanted) {
                return false;
            }
            index += 1;
        }
    }
    true
}

/// A candidate's context as a refusal shows it: each run of white space (a segment boundary too)
/// one space.
fn shown(text: &[char]) -> String {
    let mut out = String::new();
    let mut space = false;
    for &c in text {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

/// A scalar made plain: full-width ASCII forms and the ideographic space as ASCII, curly quote
/// marks as straight ones, every white space as a space.
fn plain(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

/// `text` made plain ([`plain`], without its white space, so that a run of another length or a
/// missing space still matches), with where each plain scalar starts and ends in `text`, in
/// scalars.
fn plain_text(text: &str) -> (Vec<char>, Vec<(usize, usize)>) {
    let mut chars = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (index, c) in text.chars().enumerate() {
        let c = plain(c);
        if c != ' ' {
            chars.push(c);
            spans.push((index, index + 1));
        }
    }
    (chars, spans)
}

/// The document's own text wherever `quote` matches once both are made plain, at most
/// [`MAX_CANDIDATES`] places.
fn near(segments: &[Segment], in_scope: &dyn Fn(&Segment) -> bool, quote: &str) -> Vec<Near> {
    let (wanted, _) = plain_text(quote);
    let mut places = Vec::new();
    if wanted.is_empty() {
        return places;
    }
    for segment in segments.iter().filter(|segment| in_scope(segment)) {
        let (chars, spans) = plain_text(&segment.text);
        if chars.len() < wanted.len() {
            continue;
        }
        let original: Vec<char> = segment.text.chars().collect();
        for start in 0..=chars.len() - wanted.len() {
            if chars.get(start..start + wanted.len()) != Some(wanted.as_slice()) {
                continue;
            }
            let (Some(first), Some(last)) = (spans.get(start), spans.get(start + wanted.len() - 1)) else { continue };
            let text: String = original.get(first.0..last.1).unwrap_or_default().iter().collect();
            places.push(Near { id: segment.id.clone(), page: segment.page.clone(), text });
            if places.len() == MAX_CANDIDATES {
                return places;
            }
        }
    }
    places
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn segment(id: &str, page: Option<&str>, text: &str) -> Segment {
        Segment { id: id.into(), field: "text".into(), page: page.map(str::to_owned), text: text.into() }
    }

    fn query(quote: &str) -> Query {
        Query { quote: quote.into(), ..Query::default() }
    }

    fn scalars(text: &str, start: usize, end: usize) -> String {
        text.chars().skip(start).take(end - start).collect()
    }

    /// One match: its segment, and its range in Unicode scalars, not bytes or UTF-16 units, with
    /// CJK text and an emoji (two UTF-16 units, four bytes) before it.
    #[test]
    fn a_single_match_is_found_in_scalars() {
        let text = "甲方👍乙方：交付日期为 3 月 1 日。";
        let segments = [segment("para:0", Some("page:1"), "Intro"), segment("para:1", Some("page:1"), text)];
        let found = resolve(&segments, &query("交付日期为 3 月 1 日")).unwrap();
        assert_eq!((found.segment, found.id.as_str(), found.start, found.end), (1, "para:1", 6, 19));
        assert_eq!(scalars(text, found.start, found.end), "交付日期为 3 月 1 日");
        assert_ne!(found.start, text.find('交').unwrap(), "not a byte offset");
        assert_ne!(found.start, text[..text.find('交').unwrap()].encode_utf16().count(), "not UTF-16 units");
        assert_eq!(
            found.value(),
            json!({ "ids": ["para:1"], "field": "text", "range": { "start": 6, "end": 19 }, "quote": "交付日期为 3 月 1 日", "page": "page:1" })
        );
        let anchor = found.anchor();
        assert_eq!((anchor.range.unwrap().start, anchor.range.unwrap().end, anchor.page.as_deref()), (6, 19, Some("page:1")));
    }

    /// A match lies in one segment: a quote across a boundary does not match.
    #[test]
    fn a_match_does_not_cross_segments() {
        let segments = [segment("a", None, "one two"), segment("b", None, "three")];
        let refused = resolve(&segments, &query("two three")).unwrap_err();
        assert!(matches!(&refused, Refusal::NotFound { total: 0, .. }), "{refused:?}");
        assert_eq!(refused.code(), "not-found");
    }

    /// A quote at the start of a segment is told apart by a prefix that lies in the segment before
    /// (the boundary counts as white space; white space at the prefix's ends does not count).
    #[test]
    fn a_prefix_reaches_into_the_previous_segment() {
        let segments =
            [segment("a", None, "Section one"), segment("b", None, "Price: 10"), segment("c", None, "Section two"), segment("d", None, "Price: 20")];
        let found = resolve(&segments, &Query { prefix: Some("  two ".into()), ..query("Price") }).unwrap();
        assert_eq!((found.id.as_str(), found.start, found.end), ("d", 0, 5));
        let found = resolve(&segments, &Query { prefix: Some("Section one".into()), ..query("Price") }).unwrap();
        assert_eq!(found.id, "b");
        // A run of white space in the prefix stands for the boundary.
        let found = resolve(&segments, &Query { prefix: Some("10 Section two".into()), ..query("Price") }).unwrap();
        assert_eq!(found.id, "d");
    }

    /// Two matches told apart by prefix, by suffix, and by occurrence.
    #[test]
    fn two_matches_are_told_apart_by_prefix_suffix_or_occurrence() {
        let text = "甲方交付日期为周一，乙方交付日期为周五";
        let segments = [segment("p", None, text)];
        let by_prefix = resolve(&segments, &Query { prefix: Some("乙方".into()), ..query("交付日期") }).unwrap();
        assert_eq!((by_prefix.start, by_prefix.end), (12, 16));
        let by_suffix = resolve(&segments, &Query { suffix: Some(" 为周一 ".into()), ..query("交付日期") }).unwrap();
        assert_eq!((by_suffix.start, by_suffix.end), (2, 6));
        let second = resolve(&segments, &Query { occurrence: Some(2), ..query("交付日期") }).unwrap();
        assert_eq!(second.start, 12);
        // `occurrence` counts among the matches that also fit the prefix.
        let segments = [segment("p", None, "a x; b x; a x")];
        let counted = resolve(&segments, &Query { prefix: Some("a".into()), occurrence: Some(2), ..query("x") }).unwrap();
        assert_eq!(counted.start, 12);
        let beyond = resolve(&segments, &Query { prefix: Some("a".into()), occurrence: Some(3), ..query("x") }).unwrap_err();
        assert_eq!(beyond, Refusal::Beyond { occurrence: 3, total: 2 });
        assert_eq!(beyond.code(), "invalid-value");
        assert!(beyond.message().contains("1 to 2"), "{beyond}");
    }

    /// Without `occurrence`, several matches are refused with each candidate's occurrence, object,
    /// page and about 30 scalars around it; never guessed.
    #[test]
    fn several_matches_are_refused_with_the_candidates() {
        let segments = [
            segment("para:a", Some("page:1"), "The supplier delivers the goods by March 1."),
            segment("para:b", Some("page:2"), "If the goods are late, the supplier pays a fee."),
        ];
        let refused = resolve(&segments, &query("the goods")).unwrap_err();
        assert_eq!(refused.code(), "invalid-value");
        let Refusal::Ambiguous { total, candidates } = &refused else { panic!("{refused:?}") };
        assert_eq!(*total, 2);
        assert_eq!(
            candidates[0],
            Candidate {
                occurrence: 1,
                id: "para:a".into(),
                page: Some("page:1".into()),
                before: "The supplier delivers ".into(),
                after: " by March 1. If the goods are ".into()
            }
        );
        assert_eq!((candidates[1].occurrence, candidates[1].id.as_str(), candidates[1].page.as_deref()), (2, "para:b", Some("page:2")));
        assert_eq!(candidates[1].before, "vers the goods by March 1. If ");
        assert_eq!(candidates[1].before.chars().count(), AROUND, "30 scalars, the boundary shown as a space");
        assert_eq!(
            refused.data(),
            json!({
                "code": "invalid-value",
                "message": refused.message(),
                "total": 2,
                "candidates": [
                    { "occurrence": 1, "id": "para:a", "page": "page:1", "before": "The supplier delivers ", "after": " by March 1. If the goods are " },
                    { "occurrence": 2, "id": "para:b", "page": "page:2", "before": candidates[1].before, "after": " are late, the supplier pays a" },
                ],
            })
        );
        let message = refused.to_string();
        assert!(message.starts_with("invalid-value: the quote occurs at 2 places; name one with `occurrence`"), "{message}");
        assert!(message.contains("1. para:a on page:1") && message.contains("2. para:b on page:2"), "{message}");
    }

    /// At most ten candidates are listed, with the total.
    #[test]
    fn the_candidate_list_is_capped_with_the_total() {
        let segments: Vec<Segment> = (0..12).map(|index| segment(&format!("cell:{index}"), None, "TODO")).collect();
        let Refusal::Ambiguous { total, candidates } = resolve(&segments, &query("TODO")).unwrap_err() else { panic!() };
        assert_eq!((total, candidates.len()), (12, MAX_CANDIDATES));
        assert_eq!(candidates.iter().map(|candidate| candidate.occurrence).collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
        let message = Refusal::Ambiguous { total, candidates }.message();
        assert!(message.ends_with("(the first 10 of 12)"), "{message}");
        // Overlapping matches count.
        assert!(matches!(resolve(&[segment("a", None, "aaa")], &query("aa")), Err(Refusal::Ambiguous { total: 2, .. })));
    }

    /// No match: refused; when the quote is found only with other white space, full-width forms or
    /// quote marks, the document's own text is given, not used.
    #[test]
    fn no_match_gives_the_documents_own_text_when_it_is_near() {
        let segments = [segment("p1", Some("page:3"), "He said \u{201C}ship it\u{201D}  by\tFriday (ＡＢＣ)．")];
        let refused = resolve(&segments, &query("said \"ship it\" by Friday (ABC).")).unwrap_err();
        assert_eq!(refused.code(), "not-found");
        let Refusal::NotFound { total: 0, near, .. } = &refused else { panic!("{refused:?}") };
        assert_eq!(
            near,
            &[Near { id: "p1".into(), page: Some("page:3".into()), text: "said \u{201C}ship it\u{201D}  by\tFriday (ＡＢＣ)．".into() }]
        );
        assert!(refused.message().contains("quote that text exactly"), "{refused}");
        assert_eq!(refused.data()["near"][0]["text"], json!(near[0].text));
        // The near text is the document's: quoting it finds the place.
        let found = resolve(&segments, &query(&near[0].text)).unwrap();
        assert_eq!((found.start, found.end), (3, 3 + near[0].text.chars().count()));
        // Nothing near: refused without a hint.
        let refused = resolve(&segments, &query("Monday")).unwrap_err();
        assert!(matches!(&refused, Refusal::NotFound { total: 0, near, .. } if near.is_empty()), "{refused:?}");
        // Found, but not with that prefix: those places are listed.
        let refused = resolve(&segments, &Query { prefix: Some("She said".into()), ..query("ship it") }).unwrap_err();
        let Refusal::NotFound { total: 1, candidates, near, .. } = &refused else { panic!("{refused:?}") };
        assert!(near.is_empty() && candidates[0].before == "He said \u{201C}", "{refused:?}");
        assert!(refused.message().contains("leave them out and name the place with `occurrence`: 1. p1 on page:3"), "{refused}");
    }

    /// `ids`, `field` and `page` keep the search to the segments they name.
    #[test]
    fn ids_field_and_page_keep_the_search_in_scope() {
        let segments = [segment("a", Some("page:1"), "Total"), segment("b", Some("page:2"), "Total")];
        assert_eq!(resolve(&segments, &Query { page: Some("page:2".into()), ..query("Total") }).unwrap().id, "b");
        assert_eq!(resolve(&segments, &Query { ids: vec!["a".into()], ..query("Total") }).unwrap().id, "a");
        let refused = resolve(&segments, &Query { ids: vec!["z".into()], ..query("Total") }).unwrap_err();
        assert_eq!(refused.code(), "not-found");
        assert!(refused.message().contains("`ids` [\"z\"]"), "{refused}");
        assert!(resolve(&segments, &Query { field: Some("title".into()), ..query("Total") }).is_err());
    }

    /// An empty or blank quote, one over the limit, a long prefix and occurrence 0 are
    /// `invalid-params`.
    #[test]
    fn a_quote_no_text_can_answer_is_invalid() {
        let segments = [segment("a", None, "text")];
        for bad in [
            query(""),
            query("  \n"),
            query(&"x".repeat(MAX_QUOTE + 1)),
            Query { prefix: Some("y".repeat(MAX_CONTEXT + 1)), ..query("t") },
            Query { occurrence: Some(0), ..query("t") },
        ] {
            let refused = resolve(&segments, &bad).unwrap_err();
            assert_eq!(refused.code(), "invalid-params", "{bad:?}: {refused}");
        }
        assert!(resolve(&[segment("a", None, &"x".repeat(MAX_QUOTE))], &query(&"x".repeat(MAX_QUOTE))).is_ok());
    }

    /// Which anchors are this form, and what of them is refused.
    #[test]
    fn the_quoted_form_is_parsed_and_its_slips_refused() {
        let parsed =
            parse(&json!({ "quote": "x", "prefix": "a", "suffix": "b", "occurrence": 2, "ids": ["p"], "page": "page:1", "field": "text" })).unwrap();
        assert_eq!(
            parsed,
            Some(Query {
                quote: "x".into(),
                prefix: Some("a".into()),
                suffix: Some("b".into()),
                occurrence: Some(2),
                ids: vec!["p".into()],
                field: Some("text".into()),
                page: Some("page:1".into())
            })
        );
        // Not this form: the kit's check reads it.
        for other in [json!({ "range": { "start": 0, "end": 1 }, "quote": "x" }), json!({ "ids": ["p"] }), json!(null), json!("x")] {
            assert_eq!(parse(&other).unwrap(), None, "{other}");
            assert!(!is_quoted(&other), "{other}");
        }
        assert!(is_quoted(&json!({ "quote": "x" })) && is_quoted(&json!({ "occurrence": 1 })));
        for (bad, says) in [
            (json!({ "prefix": "a" }), "goes with a `quote`"),
            (json!({ "occurrence": 1, "ids": ["p"] }), "goes with a `quote`"),
            (json!({ "range": { "start": 0, "end": 1 }, "quote": "x", "suffix": "b" }), "beside a `range`"),
            (json!({ "quote": "x", "occurrence": 0 }), "from 1"),
            (json!({ "quote": "x", "occurrence": -1 }), "from 1"),
            (json!({ "quote": "x", "occurrence": 1.5 }), "from 1"),
            (json!({ "quote": "x", "occurrence": "2" }), "from 1"),
            (json!({ "quote": "x", "label": "B4" }), "it has `label`"),
            (json!({ "quote": 3 }), "a string"),
            (json!({ "quote": "" }), "is empty"),
            (json!({ "quote": "x", "ids": "p" }), "a list of object ids"),
        ] {
            let refused = parse(&bad).unwrap_err();
            assert_eq!(refused.code(), "invalid-params", "{bad}");
            assert!(refused.message().contains(says), "{bad}: {refused}");
        }
    }

    /// The members a kit merges into its anchor schema, each experimental; the kit's own `quote`
    /// description stays.
    #[test]
    fn the_schema_members_are_marked_experimental() {
        let members = schema_members();
        assert_eq!(members.keys().collect::<Vec<_>>(), ["occurrence", "prefix", "suffix"]);
        assert!(members.values().all(|member| member["description"].as_str().unwrap().starts_with("Experimental:")));
        assert_eq!(members["occurrence"]["minimum"], 1);
        let merged = with_quote(
            json!({ "type": "object", "additionalProperties": false, "properties": { "quote": { "type": "string", "description": "Mine" } } }),
        );
        assert_eq!(merged["properties"]["quote"]["description"], "Mine");
        assert!(merged["properties"]["prefix"].is_object());
        let added = with_quote(json!({ "type": "object" }));
        assert_eq!(added["properties"]["quote"]["description"], QUOTE_DESCRIPTION);
        crate::schema::validate(&json!({ "anchor": merged })).unwrap();
        assert!(NOTATION.contains("occurrence?: integer"));
    }
}
