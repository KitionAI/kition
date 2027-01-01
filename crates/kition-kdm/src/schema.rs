// Copied from kition-sdk crates/kition-kdm/src/schema.rs by scripts/sync-kit-host.mjs; change it there, not here.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::comment::is_comment_type;
use crate::{KdmError, Result};

/// The KDM schema format version this build reads.
pub const KDM_VERSION: u32 = 1;

/// The largest integer magnitude an `integer` field holds: every KDM implementation, including
/// JavaScript's doubles, represents integers up to ±2^53 exactly.
const MAX_SAFE_INTEGER: u64 = 1 << 53;

/// What a field holds. Registers hold one value (last writer wins); containers merge their
/// contents (text characters, list items, tree nodes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum FieldKind {
    String,
    Number,
    /// A whole number within ±2^53.
    Integer,
    Boolean,
    Enum,
    /// Any JSON value, replaced as a whole: use it for coupled values (a transform).
    Json,
    /// An asset reference (M30): `{ "asset": "kition-asset:<sha256>", "mime": "...", "name"?, "size"? }`
    /// ([`crate::asset::AssetRef`]).
    Blob,
    /// The id of another object of type `of`.
    Ref,
    Text,
    /// An ordered list of ids of objects of type `of`, with moves.
    List,
    /// A movable tree whose nodes name objects of type `of`.
    Tree,
    /// String keys to JSON values; each key is its own register (sheet cells by row and column).
    Map,
}

impl FieldKind {
    pub fn is_container(self) -> bool {
        matches!(self, Self::Text | Self::List | Self::Tree | Self::Map)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub kind: FieldKind,
    /// The field's wording in generated instructions (a boolean's positive state).
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub minimum: Option<serde_json::Number>,
    #[serde(default)]
    pub maximum: Option<serde_json::Number>,
    #[serde(default, rename = "multipleOf")]
    pub multiple_of: Option<serde_json::Number>,
    /// Numeric limits and descriptions at JSON paths (`a.b`, `a[]`, `a[].b`) of a `json` or `map`
    /// value (M31). A member with limits, or with neither `type` nor `values`, requires a number.
    #[serde(default)]
    pub members: BTreeMap<String, NumberLimits>,
    /// The shared type a `json` value, or every value of a `map`, has (M31): one of
    /// [`SHARED_TYPES`]. Changes no stored representation and no value's validity.
    #[serde(default, rename = "type")]
    pub value_type: Option<String>,
    /// The keys a `map` holds, each described as a member is (M31).
    #[serde(default)]
    pub entries: BTreeMap<String, NumberLimits>,
    /// The keys of a `map`, or the members of a `json` object, that start with a prefix, each
    /// prefix's description describing every key it starts (`"stroke:"` for `stroke:<digest>:<n>`,
    /// M31). A key named in `entries` takes that description instead; of several prefixes a key
    /// starts with, the longest describes it.
    #[serde(default)]
    pub prefixes: BTreeMap<String, NumberLimits>,
    /// The shared type, or the schema's definition, whose members a `map`'s entries are (M31): the
    /// map read as one object is a value of that type (`"entriesType": "office.Chart"`).
    #[serde(default, rename = "entriesType")]
    pub entries_type: Option<String>,
    /// The kind of a `json` field's whole value, as a member's `kind` (M31; the field's own `kind`
    /// is `json`).
    #[serde(default, rename = "valueKind")]
    pub value_kind: Option<ValueKind>,
    /// The one value a `json` field holds, as a member's `const`.
    #[serde(default, rename = "const")]
    pub constant: Option<Value>,
    /// The form of a `json` field's string value, as a member's `format`.
    #[serde(default)]
    pub format: Option<ValueFormat>,
    /// The fewest characters of a `json` field's string value, as a member's `minLength`.
    #[serde(default, rename = "minLength")]
    pub min_length: Option<u64>,
    /// The most characters of a `json` field's string value, as a member's `maxLength`.
    #[serde(default, rename = "maxLength")]
    pub max_length: Option<u64>,
    /// The unit of a `number` or `integer` field's value, or of a `json` field's value as a
    /// member's `unit` (M29, M31): one of [`UNITS`] or a unit of the schema's own
    /// ([`Schema::units`]). Documentation: no value's validity changes.
    #[serde(default)]
    pub unit: Option<String>,
    /// Every item of a `json` field's array value, as a member's `items`.
    #[serde(default)]
    pub items: Option<Box<NumberLimits>>,
    /// A `json` field's array value of exactly these items, as a member's `tuple`.
    #[serde(default)]
    pub tuple: Vec<NumberLimits>,
    /// Alternatives of a `json` field's value, as a member's `oneOf`.
    #[serde(default, rename = "oneOf")]
    pub one_of: Vec<NumberLimits>,
    /// The member whose word names a `json` field's variant, as a member's `tag`.
    #[serde(default)]
    pub tag: Option<String>,
    /// The shapes a `json` field's value takes, as a member's `variants`.
    #[serde(default)]
    pub variants: BTreeMap<String, NumberLimits>,
    /// What the field holds, for a person (the format page).
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub of: Option<String>,
    /// The words of an `enum` field; on a `json` field, the words its string value takes (M31).
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    /// The marks a `text` field takes (rich-text run properties), by key. A field without marks
    /// reads as a plain string in the canonical state; one with marks reads as its runs.
    #[serde(default)]
    pub marks: BTreeMap<String, MarkDef>,
    /// Content the kit keeps verbatim but does not model (rule OM8): the object model reads the
    /// field and never writes it. The kit's own transactions and commands still do.
    #[serde(default, rename = "readOnly")]
    pub read_only: bool,
    /// A `ref` field whose object is part of the object holding it (a shape's text body), as the
    /// items of a `list` or `tree` field always are; a ref without it only points (a picture's
    /// shared media). A `map` field declared `owns` holds, under each key, the objects its value
    /// names ([`FieldDef::map_held`]): a table's cells, each value naming the cell's text body. Change sets attribute a change of an object without a tool id to the
    /// nearest object holding it, through `list` and `tree` fields and the refs and maps that own
    /// ([`crate::diff::StateDiff::with_tool_ids`]).
    #[serde(default)]
    pub owns: bool,
    /// Batch deletion of a node in this tree also deletes its descendants, child-first.
    #[serde(default)]
    pub cascade: bool,
    /// A field that says where its object is rather than what it is: a clip's `start` and
    /// `duration` on its track, a row's index. Agent tools treat its change as a move of the
    /// object (`relocated`), never as a change of its content, and a command declared
    /// position-independent is not refused for it.
    #[serde(default)]
    pub position: bool,
    /// How a person reads the field's value: `{ "kind": "time", "perSecond": <units in
    /// a second>, "fps"?: <frames a second> }` shows a tick count as a timecode (`00:00:05:00`,
    /// with `fps`) or a clock time (`00:00:05.000`). Training environments (`kition-env`) word
    /// their instructions with it; values in change sets and scores stay as stored.
    #[serde(default)]
    pub display: Option<Display>,
    /// Whether a training environment (`kition-env`) may sample an edit of the field:
    /// `false` for a field whose write is not what it says (an item's `kind`, whose change remakes
    /// the item). Every field may be when left out.
    #[serde(default)]
    pub sample: Option<bool>,
    /// A field the kit keeps for its own records rather than as what a write did: a time the
    /// kit stamps on every write (`updatedAt`), a counter of its own that only grows (M4d). It is
    /// stored, synced, undone and saved like any other field, but change sets leave it out
    /// ([`crate::diff::StateDiff::without_bookkeeping`]), and a merge or two live editors that wrote
    /// it both keep the later value. Only fields that hold a value take it:
    /// not `list` or `tree` fields, nor a `ref` or `map` declared `owns`.
    #[serde(default)]
    pub bookkeeping: bool,
    /// A `map` whose every key is one writer's own entry, written only by that writer: the
    /// register of the ids each session's range has issued (`keys.<slot>`, the next id the slot
    /// mints). Two writers never write one entry, so no update is lost there; Kition's agent guard
    /// never counts an entry's change as a change of the object's content (M4e). Only a `map`
    /// that owns nothing takes it.
    #[serde(default, rename = "perWriter")]
    pub per_writer: bool,
}

/// One member of a `json` value or one entry of a `map` (M31): numeric limits (1.1), and what the
/// member is. Only the limits are checked against values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct NumberLimits {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nullable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<serde_json::Number>,
    #[serde(default, rename = "multipleOf", skip_serializing_if = "Option::is_none")]
    pub multiple_of: Option<serde_json::Number>,
    /// The shared type of the member's value, one of [`SHARED_TYPES`].
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
    /// The member's unit (M29), one of [`UNITS`] or a unit the schema declares ([`Schema::units`]).
    /// Beside a `type` (a point `[x, y]`), the unit is that of the numbers the value holds, and the
    /// member is not taken for a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The words a member that is one of a fixed set takes (M28(b)); a word may be empty (a
    /// member that is `""` when not one of the others), except a mark's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// The member may be left out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// The value a member left out has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The kind of JSON value the member holds. Left out, it follows from the description
    /// ([`NumberLimits::implied_kind`]): a number when nothing else says (1.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ValueKind>,
    /// The one value the member holds (`{"none": true}`'s `true`).
    #[serde(default, rename = "const", skip_serializing_if = "Option::is_none")]
    pub constant: Option<Value>,
    /// The form of a string ([`ValueFormat`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ValueFormat>,
    /// The fewest characters (Unicode scalar values) a string holds.
    #[serde(default, rename = "minLength", skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u64>,
    /// The most characters (Unicode scalar values) a string holds (`16` for 16 hexadecimal digits
    /// with `minLength` 16).
    #[serde(default, rename = "maxLength", skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u64>,
    /// An object's members by name, each described as this member is; `*` describes every member
    /// and admits names not listed. A description that lists members is closed: a member it does
    /// not name is not allowed unless `*` is listed. (A field's own `members` are keyed by path.)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub members: BTreeMap<String, NumberLimits>,
    /// An object's members whose names start with a prefix, by prefix, each described as this
    /// member is: a member `members` does not name takes the description of the longest prefix
    /// its name starts with. A description with prefixes is closed as one with `members` is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prefixes: BTreeMap<String, NumberLimits>,
    /// Every item of an array.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<NumberLimits>>,
    /// An array of exactly these items, in order (`[left, top, right, bottom]`, `["lumMod", 0.75]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tuple: Vec<NumberLimits>,
    /// Alternatives of different kinds of value (a string or an object, numbers or a reference):
    /// the value's kind picks the one it is checked against.
    #[serde(default, rename = "oneOf", skip_serializing_if = "Vec::is_empty")]
    pub one_of: Vec<NumberLimits>,
    /// The member whose word names an object's variant (`kind`), with [`NumberLimits::variants`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The shapes a value takes, by name, each described as this member is and checked together
    /// with it. With `tag`, the tag member's word names the variant; without it, an object holds
    /// exactly one member named by a variant (`{"color": …}`, `{"gradient": …}`), and an array's
    /// first item is the variant's name (`["lumMod", 0.75]`). The variant `*` is the value that
    /// names none (no tag member, none of the members).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, NumberLimits>,
}

/// The kinds of JSON value a description names (M31 `kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ValueKind {
    String,
    Number,
    /// A whole number within ±2^53.
    Integer,
    Boolean,
    Object,
    Array,
    /// Any value.
    Any,
}

impl ValueKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::Object => "object",
            Self::Array => "array",
            Self::Any => "any",
        }
    }

    /// The kind of `value`: `integer` for a whole number, `any` for `null`.
    pub fn of(value: &Value) -> ValueKind {
        match value {
            Value::String(_) => Self::String,
            Value::Number(number) if number.is_i64() || number.is_u64() || number.as_f64().is_some_and(|n| n.fract() == 0.0) => Self::Integer,
            Value::Number(_) => Self::Number,
            Value::Bool(_) => Self::Boolean,
            Value::Object(_) => Self::Object,
            Value::Array(_) => Self::Array,
            Value::Null => Self::Any,
        }
    }

    /// Whether a value of kind `self` (from [`ValueKind::of`]) is one this kind admits.
    pub fn admits(self, kind: ValueKind) -> bool {
        self == kind || self == Self::Any || (self == Self::Number && kind == Self::Integer)
    }
}

/// The forms of string a description names (M31 `format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ValueFormat {
    /// `#RRGGBB`: `#` and six hexadecimal digits.
    Rgb,
    /// `kition-asset:` and 64 lower-case hexadecimal characters (M30).
    AssetUrl,
    /// One character.
    Char,
    /// A string of at least one character.
    NonEmpty,
    /// Hexadecimal digits (`0`-`9`, `a`-`f`, `A`-`F`), at least one: a digest, a fingerprint, bytes
    /// written as text. `minLength` and `maxLength` give how many.
    Hex,
    /// A date as M29 writes one, in ISO 8601 UTC: `2026-12-06`, or a date and time ending in `Z`
    /// (`2026-12-06T10:00:00Z`, `2026-12-06T10:00:00.250Z`).
    Date,
}

impl ValueFormat {
    /// Whether `text` has this form.
    pub fn admits(self, text: &str) -> bool {
        match self {
            Self::Rgb => text.len() == 7 && text.starts_with('#') && text.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit()),
            Self::AssetUrl => crate::asset::asset_hash_of(text).is_some(),
            Self::Char => text.chars().count() == 1,
            Self::NonEmpty => !text.is_empty(),
            Self::Hex => !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit()),
            Self::Date => is_utc_date(text),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::AssetUrl => "assetUrl",
            Self::Char => "char",
            Self::NonEmpty => "nonEmpty",
            Self::Hex => "hex",
            Self::Date => "date",
        }
    }
}

/// Whether `text` is an ISO 8601 UTC date as M29 writes one: `YYYY-MM-DD`, or that, `T`, `hh:mm:ss`,
/// an optional fraction of a second and `Z`, each part in its range (a leap second's `60` too).
fn is_utc_date(text: &str) -> bool {
    let number = |from: usize, to: usize| {
        text.get(from..to).filter(|part| part.bytes().all(|byte| byte.is_ascii_digit())).and_then(|part| part.parse::<u32>().ok())
    };
    let at = |index: usize| text.as_bytes().get(index).copied();
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else { return false };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if at(4) != Some(b'-') || at(7) != Some(b'-') || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
        return false;
    }
    if text.len() == 10 {
        return true;
    }
    let (Some(hour), Some(minute), Some(second)) = (number(11, 13), number(14, 16), number(17, 19)) else { return false };
    if at(10) != Some(b'T') || at(13) != Some(b':') || at(16) != Some(b':') || hour > 23 || minute > 59 || second > 60 {
        return false;
    }
    let rest = text.get(19..).unwrap_or_default();
    let rest = match rest.strip_prefix('.') {
        Some(fraction) => {
            let after = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
            if after.len() == fraction.len() {
                return false;
            }
            after
        }
        None => rest,
    };
    rest == "Z"
}

/// The shared type names a `type` annotation may give (M31): the KDM's own and those of the sets
/// that define stored types (`KitDrawing` section 10, `KitCommon` CM-P1, `KitLinks` LR-S1).
pub const SHARED_TYPES: &[&str] = &[
    "kdm.AssetRef",
    "kdm.Beat",
    "kdm.BlendMode",
    "kdm.Color",
    "kdm.ColorSpace",
    "kdm.CommentAnchor",
    "kdm.CommentMentions",
    "kdm.Easing",
    "kdm.FrameRate",
    "kdm.Keys",
    "kdm.Link",
    "kdm.MusicMap",
    "kdm.Tick",
    "kdm.TimeRange",
    "office.Chart",
    "office.ColorMap",
    "office.Crop",
    "office.DocProps",
    "office.Effects",
    "office.Fill",
    "office.Frame",
    "office.Geometry",
    "office.Glow",
    "office.Gradient",
    "office.Hyperlink",
    "office.InkStroke",
    "office.Math",
    "office.Paragraph",
    "office.Picture",
    "office.Reflection",
    "office.Run",
    "office.Shadow",
    "office.ShapeStyle",
    "office.Sides",
    "office.Stroke",
    "office.Table",
    "office.TextBody",
    "office.Theme",
];

/// The units a `unit` annotation may give in every schema (M29, M31). A schema may declare more,
/// its domain's own, in its `units` ([`Schema::units`]).
pub const UNITS: &[&str] = &["pt", "deg", "ratio", "ms", "tick", "beat", "px", "m"];

/// One unit a schema declares for its domain (M29, M31): `"du": { "description": "a drawing unit" }`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnitDef {
    /// What the unit is, for a person (the format page's units table).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// How a person reads a field's value ([`FieldDef::display`]).
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Display {
    /// `time`: a count of `per_second` units a second.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_second: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<serde_json::Number>,
}

impl FieldDef {
    /// Whether the field's value, or each value of a map, is the id of an object: a `ref` field, or a
    /// `map` that says of what type its objects are.
    pub(crate) fn holds_ids(&self) -> bool {
        self.kind == FieldKind::Ref || (self.kind == FieldKind::Map && self.of.is_some())
    }

    /// Whether the objects the field holds are parts of its object: a `list` or `tree` field, or a
    /// `ref` or `map` declared `owns`.
    pub fn owning(&self) -> bool {
        matches!(self.kind, FieldKind::List | FieldKind::Tree) || (matches!(self.kind, FieldKind::Ref | FieldKind::Map) && self.owns)
    }

    /// The objects a `map` field's value `map` holds when it owns them, each with its place in the
    /// map: the value under a key when it is a string naming an object (place `<key>`), else each
    /// member of an object value that is one (`<key>.<member>`), keys and members in order.
    /// `exists` answers whether an id names an object of the document.
    pub fn map_held(map: &Value, exists: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        let names = |value: &Value| value.as_str().filter(|id| !id.is_empty() && exists(id)).map(str::to_owned);
        let mut out = Vec::new();
        let Some(entries) = map.as_object() else { return out };
        let mut keys: Vec<(&String, &Value)> = entries.iter().collect();
        keys.sort_by(|a, b| a.0.cmp(b.0));
        for (key, value) in keys {
            if let Some(id) = names(value) {
                out.push((id, key.clone()));
            } else if let Some(members) = value.as_object() {
                let mut members: Vec<(&String, &Value)> = members.iter().collect();
                members.sort_by(|a, b| a.0.cmp(b.0));
                for (member, value) in members {
                    if let Some(id) = names(value) {
                        out.push((id, format!("{key}.{member}")));
                    }
                }
            }
        }
        out
    }

    /// Whether this is a `text` field that declares marks.
    pub fn has_marks(&self) -> bool {
        self.kind == FieldKind::Text && !self.marks.is_empty()
    }

    /// The description a `json` field gives of its whole value with a member's keys (M31):
    /// `valueKind` as `kind`, `const`, `format`, `minLength`, `maxLength`, `unit`, `values`,
    /// `items`, `tuple`, `oneOf`, `tag`, `variants`, `prefixes` and `description`. Its `type` and
    /// its path-keyed `members` are apart ([`FieldDef::value_type`], [`FieldDef::members`]). Empty
    /// for a field of another kind.
    pub fn value_description(&self) -> NumberLimits {
        if self.kind != FieldKind::Json {
            return NumberLimits::default();
        }
        NumberLimits {
            kind: self.value_kind,
            constant: self.constant.clone(),
            format: self.format,
            min_length: self.min_length,
            max_length: self.max_length,
            unit: self.unit.clone(),
            values: self.values.clone(),
            items: self.items.clone(),
            tuple: self.tuple.clone(),
            one_of: self.one_of.clone(),
            tag: self.tag.clone(),
            variants: self.variants.clone(),
            prefixes: self.prefixes.clone(),
            description: self.description.clone(),
            ..NumberLimits::default()
        }
    }

    /// Whether the field says what its value is (M31): a `json` field's `type`, `members` or a
    /// description of its whole value ([`FieldDef::value_description`]); a `map` field's `type`,
    /// `entries`, `prefixes`, `entriesType` or `members`. Every other field kind says it by its kind.
    pub fn is_described(&self) -> bool {
        match self.kind {
            FieldKind::Json => self.value_type.is_some() || !self.members.is_empty() || self.value_description().says_what(),
            FieldKind::Map => {
                self.value_type.is_some()
                    || !self.members.is_empty()
                    || !self.entries.is_empty()
                    || !self.prefixes.is_empty()
                    || self.entries_type.is_some()
            }
            _ => true,
        }
    }
}

/// How a mark grows when text is inserted at one of its ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Expand {
    /// Text typed right after the marked range takes the mark (bold, italic).
    After,
    /// Text typed right before the marked range takes the mark.
    Before,
    /// Text typed at either end takes the mark.
    Both,
    /// Text typed at either end does not take the mark (links, object anchors).
    None,
}

impl Expand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::After => "after",
            Self::Before => "before",
            Self::Both => "both",
            Self::None => "none",
        }
    }
}

/// One mark a `text` field declares: `{ "expand": "after" | "before" | "both" | "none", "type"?, ... }`,
/// the other keys describing its value as a member's do (M4c, M31): `unit`, `values`, numeric
/// limits, `default`, `description`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkDef {
    pub expand: Expand,
    /// The shared type of the mark's value (M31), one of [`SHARED_TYPES`].
    pub value_type: Option<String>,
    /// The rest of the description of the mark's value (M31), as a member's; its `value_type` is
    /// always `None` (the mark's `type` is [`MarkDef::value_type`]). Empty when the mark says only
    /// how it grows.
    pub value: NumberLimits,
}

impl<'de> Deserialize<'de> for MarkDef {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let mut raw = serde_json::Map::<String, Value>::deserialize(deserializer)?;
        let expand = raw.remove("expand").ok_or_else(|| D::Error::missing_field("expand"))?;
        let expand = Expand::deserialize(expand).map_err(D::Error::custom)?;
        let value_type = match raw.remove("type") {
            None | Some(Value::Null) => None,
            Some(name) => Some(String::deserialize(name).map_err(D::Error::custom)?),
        };
        let value = NumberLimits::deserialize(Value::Object(raw)).map_err(D::Error::custom)?;
        Ok(MarkDef { expand, value_type, value })
    }
}

impl MarkDef {
    /// The whole description of the mark's value: [`MarkDef::value`] with its `type`.
    pub fn value_description(&self) -> NumberLimits {
        NumberLimits { value_type: self.value_type.clone(), ..self.value.clone() }
    }

    /// Whether the definition says what the mark's value is (M31): a `type`, or a description of
    /// its own (a unit, words, numeric limits).
    pub fn is_described(&self) -> bool {
        self.value_type.is_some() || self.value.says_what()
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StructuralConsequence {
    pub container: String,
    pub on: Vec<String>,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeDef {
    pub fields: BTreeMap<String, FieldDef>,
    /// Computed by the kit for each document state, never created in a KDM state.
    #[serde(default)]
    pub projected: bool,
    /// Object-model operations routed through kit commands. A key may include a field (`set.text`).
    #[serde(default, rename = "projectedOps")]
    pub projected_ops: BTreeMap<String, ProjectedCommand>,
    /// Premise contract for stored batch operations, keyed by operation or operation.field.
    #[serde(default, rename = "batchOps")]
    pub batch_ops: BTreeMap<String, BatchOperation>,
    /// A valid creation seed and, optionally, a kit command that ingests its fixture bytes.
    #[serde(default)]
    pub creation: Option<Creation>,
    /// Position field paths regenerated by a move, including on owned descendants.
    #[serde(default, rename = "moveConsequences")]
    pub move_consequences: Vec<String>,
    /// Stored field consequences of an edit within a particular ancestor/container instance.
    #[serde(default, rename = "structuralConsequences")]
    pub structural_consequences: Vec<StructuralConsequence>,
    /// Raw field writes depend only on identity and the written fields, not placement.
    #[serde(default, rename = "batchIndependent")]
    pub batch_independent: bool,
    /// Every object of the type is read-only through the object model (rule OM8): content the
    /// kit preserves without modelling it.
    #[serde(default, rename = "readOnly")]
    pub read_only: bool,
    /// The objects of the type whose enum field holds one of `values` are read-only through the
    /// object model (rule OM8), such as a shape of kind `opaque`.
    #[serde(default, rename = "readOnlyWhen")]
    pub read_only_when: Option<ReadOnlyWhen>,
    /// The type's tool id (rule OM9): the field holding the id the kit's own tools give its
    /// objects, which the object model then answers and takes as their `id`.
    #[serde(default, rename = "toolId")]
    pub tool_id: Option<ToolIdDef>,
    /// How an object of the type is named in a path, as the kit's commands name it: a
    /// field (`"name"`), or a member of a json field (`"meta.match"`), whose text names the object
    /// among the items of its list. Change sets then give each edit inside a held object `named`
    /// besides its positional `field` (`transform/opacity.value` beside
    /// `props.children.2.children.7.value`, [`crate::tool_ids::ToolIds::named_path`]).
    #[serde(default, rename = "pathName")]
    pub path_name: Option<String>,
    /// What names an object of the type to a person: a field (`"name"`) or a member of a
    /// json field (`"props.name"`) holding its text. Training environments (`kition-env`) quote
    /// it; without it they guess from the field names.
    #[serde(default)]
    pub label: Option<String>,
    /// Values the kit computes for an object of the type on request and never stores:
    /// a mesh's topology, its local bounds. Change sets name a derived value `~<name>`
    /// (`~topology`) beside the stored fields, and a premise may name it; it is no field of the
    /// KDM state, the file or a load.
    #[serde(default)]
    pub derived: BTreeMap<String, DerivedDef>,
    /// A field or JSON member path containing this object's displayed text.
    #[serde(default)]
    pub text: Option<String>,
    /// The names an agent reads and writes for stored members of the type, where they differ
    /// ([`AgentName`]): a member under another name (`"start": "a"`), several stored members as one
    /// object (`"frame": { "x": "position.x", "width": "size.width", … }`) or as one list
    /// (`"at": ["insert.x", "insert.y", "insert.z"]`). Kition's agent tools read and write the
    /// agent names (queries, receipts, a batch's `set`) and its guard compares the stored paths
    /// (KitObjectModel OM10). Storage and the file do not change.
    #[serde(default, rename = "agentNames")]
    pub agent_names: BTreeMap<String, AgentName>,
    /// The precision a stored number keeps, by its stored path (a `number` field, or a `json`
    /// field or member path whose every fractional number keeps it): Kition's agent tools show
    /// each as the shortest decimal that is stored as the same value (`0.85`, never
    /// `0.8509804010391235`), and its guard compares the stored values (KitObjectModel OM10).
    #[serde(default, rename = "agentPrecision")]
    pub agent_precision: BTreeMap<String, Precision>,
    /// Agent names for only the objects whose `member` holds a word ([`AgentNamesBy`]): a line's
    /// `kind.start` is its stored `kind.a`, while an arc's `kind.start` is its own angle.
    #[serde(default, rename = "agentNamesBy")]
    pub agent_names_by: Option<AgentNamesBy>,
}

/// `{ "member": "<field>" | "<json field>.<member>", "names": { <word>: { <name>: <AgentName> } } }`
/// ([`TypeDef::agent_names_by`]): the names an object whose member holds the word reads and is
/// told in, beside the type's `agentNames`. A premise that names one holds the name too, since
/// another object of the type may store a member of that name.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentNamesBy {
    pub member: String,
    pub names: BTreeMap<String, BTreeMap<String, AgentName>>,
}

/// How a stored number is kept ([`TypeDef::agent_precision`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Precision {
    /// A 32-bit float.
    F32,
    /// A fraction from 0 to 1 in one byte (`round(v × 255) / 255`, as a 32-bit float), as a PSD
    /// keeps a layer's opacity; a value that is no such byte is shown as its `f32`.
    Byte,
}

/// What one agent name of a type stands for ([`TypeDef::agent_names`]): stored paths of the
/// object, a field (`rotation`) or a member of a json field (`position.x`, `kind.a`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum AgentName {
    /// One stored member under another name.
    Path(String),
    /// An object whose members are stored members.
    Members(BTreeMap<String, String>),
    /// A list whose items are stored members, in order.
    Items(Vec<String>),
}

impl AgentName {
    /// The stored paths it stands for, each with the place it has in the agent's value (`None` for
    /// the whole value, a member's name, or an item's index).
    pub fn stored(&self) -> Vec<(Option<String>, &str)> {
        match self {
            Self::Path(path) => vec![(None, path.as_str())],
            Self::Members(members) => members.iter().map(|(member, path)| (Some(member.clone()), path.as_str())).collect(),
            Self::Items(items) => items.iter().enumerate().map(|(index, path)| (Some(index.to_string()), path.as_str())).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BatchOperation {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Creation {
    #[serde(default)]
    pub fields: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<ProjectedCommand>,
    #[serde(default)]
    pub fixtures: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectedCommand {
    pub command: String,
    /// Command parameter names mapped to paths in the object-model operation.
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

/// One derived value a type declares ([`TypeDef::derived`]): what it says, for the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerivedDef {
    #[serde(default)]
    pub description: Option<String>,
    /// Comparable by the guard, omitted from public changes and snapshots.
    #[serde(default, rename = "premiseOnly")]
    pub premise_only: bool,
    /// Compare only pending holds via the kit's content callback and a retained basis model.
    #[serde(default, rename = "onDemand")]
    pub on_demand: bool,
}

/// `{ "field", "prefix"?, "parent"? }`: an object of the type is named at the tool interface by
/// `prefix` and the value of its read-only `integer` or `string` `field` (`item:` and `10` give
/// `item:10`), after its `parent`'s tool id and a `/` when the type's values are unique only
/// within a parent (`story:11/table:2`). The rendered id is unique in the document: types that
/// share a prefix and a parent type share one domain of values (rule OM9, [`crate::tool_ids`]).
/// `field` [`OWN_ID`] (`"$id"`) names the object by its own object id (`thread:` and the thread's
/// id): for a type whose objects have no number of their own, such as the shared comment types
/// ([`crate::comment::COMMENT_THREAD_TOOL_ID_JSON`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolIdDef {
    pub field: String,
    #[serde(default)]
    pub prefix: String,
    /// The type whose object holds an object of this type in a `list`, `tree`, or `ref` field.
    #[serde(default)]
    pub parent: Option<String>,
    /// A prefix chosen by a word the object holds ([`PrefixBy`]): a vector document's `Node` is a
    /// `layer:` where its `data.kind` is `layer`, and a `shape:` (`prefix`) otherwise.
    #[serde(default, rename = "prefixBy")]
    pub prefix_by: Option<PrefixBy>,
}

/// `{ "member": "<field>" | "<json field>.<member>", "prefixes": { <word>: <prefix> } }`: an object
/// whose `member` holds one of the words is named with that word's prefix, every other one with the
/// type's `prefix`. The values stay one domain (an id is unique among the type's objects whatever
/// its prefix), and an object is named by its own prefix only: `layer:7` names the layer 7, and
/// `shape:7` names nothing when 7 is a layer.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefixBy {
    pub member: String,
    pub prefixes: BTreeMap<String, String>,
}

/// The `toolId` field that is the object's own object id, not a field of its type.
pub const OWN_ID: &str = "$id";

impl ToolIdDef {
    /// Whether an object is named by its own object id ([`OWN_ID`]).
    pub fn own_id(&self) -> bool {
        self.field == OWN_ID
    }

    /// Every prefix an object of the type may be named with: `prefix`, then those of
    /// [`PrefixBy`], without repeats or the empty one.
    pub fn prefixes(&self) -> Vec<&str> {
        let mut all: Vec<&str> = Vec::new();
        for prefix in std::iter::once(self.prefix.as_str()).chain(self.prefix_by.iter().flat_map(|by| by.prefixes.values().map(String::as_str))) {
            if !prefix.is_empty() && !all.contains(&prefix) {
                all.push(prefix);
            }
        }
        all
    }

    /// The prefix of one object, whose field `register` reads (`null` for none): the prefix its
    /// [`PrefixBy`] member's word chooses, else the type's.
    pub fn prefix_of(&self, register: impl Fn(&str) -> Value) -> &str {
        let Some(by) = &self.prefix_by else { return &self.prefix };
        let (field, path) = by.member.split_once('.').map_or((by.member.as_str(), None), |(field, path)| (field, Some(path)));
        let mut value = register(field);
        for member in path.into_iter().flat_map(|path| path.split('.')) {
            value = value.get(member).cloned().unwrap_or(Value::Null);
        }
        value.as_str().and_then(|word| by.prefixes.get(word)).map_or(&self.prefix, String::as_str)
    }
}

/// The longest tool-id prefix a schema declares.
const MAX_PREFIX: usize = 32;

/// Why `prefix` cannot start a tool id, or `None` when it can: ASCII letters, digits, `_`, `-`,
/// `:`, and `/`, at most [`MAX_PREFIX`] of them, starting with a letter. A `.` would split a
/// batch's `in` (`<target>.<field>`); a `$` names a batch's references.
fn bad_prefix(prefix: &str) -> Option<&'static str> {
    if prefix.is_empty() {
        return None;
    }
    if prefix.len() > MAX_PREFIX {
        return Some("a prefix has at most 32 characters");
    }
    if !prefix.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Some("a prefix starts with a letter");
    }
    if !prefix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '/')) {
        return Some("a prefix holds ASCII letters, digits, `_`, `-`, `:`, and `/` only");
    }
    None
}

/// Checks one of a type's agent names ([`TypeDef::agent_names`]): each stored path is a field of
/// the type, or a member path inside one of its `json` fields, no stored path is named twice, and
/// the name is no field of the type unless it is a member path inside that field whose stored
/// paths are all in the same field (`kind.start` for `kind.a`).
fn check_agent_name(ty: &str, def: &TypeDef, name: &str, agent: &AgentName) -> Result<()> {
    let bad = |reason: String| Err(KdmError::Schema(format!("type `{ty}`: agent name `{name}` {reason}")));
    let stored = agent.stored();
    if stored.is_empty() {
        return bad("stands for no stored member".to_owned());
    }
    let word = |text: &str| !text.is_empty() && text.split('.').all(|part| !part.is_empty() && !part.starts_with('$') && !part.starts_with('~'));
    if !word(name) {
        return bad("is no path of names".to_owned());
    }
    let mut seen = BTreeSet::new();
    for (_, path) in &stored {
        let (field, member) = path.split_once('.').map_or((*path, None), |(field, member)| (field, Some(member)));
        let Some(field_def) = def.fields.get(field) else { return bad(format!("names `{path}`, and the type has no field `{field}`")) };
        if !word(path) || (member.is_some() && field_def.kind != FieldKind::Json) {
            return bad(format!("names `{path}`: a field of the type, or a member path inside one of its json fields"));
        }
        if !seen.insert(*path) {
            return bad(format!("names `{path}` twice"));
        }
    }
    let root = name.split('.').next().unwrap_or(name);
    if def.fields.contains_key(root) {
        let inside = name.contains('.') && stored.iter().all(|(_, path)| path.split('.').next() == Some(root) && path.contains('.'));
        if !inside {
            return bad(format!("is the type's field `{root}`: an agent name is a name of its own, or a member path inside the field it renames in"));
        }
    }
    Ok(())
}

/// `{ "field": "<an enum field of the type>", "values": [...] }`: the objects holding one of the
/// values in the field are read-only through the object model.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadOnlyWhen {
    pub field: String,
    pub values: Vec<String>,
}

impl FieldDef {
    /// Whether the field is what holds comments or their threads (a document's list of threads), not
    /// one that names one.
    pub fn holds_comments(&self) -> bool {
        self.of.as_deref().is_some_and(is_comment_type) && (self.kind.is_container() || self.owns)
    }
}

impl TypeDef {
    /// Whether the object model may write an object of this type whose fields read `field`.
    /// `field` answers a register's value (for [`ReadOnlyWhen`]).
    pub fn object_read_only(&self, field: impl FnOnce(&str) -> Option<Value>) -> bool {
        if self.read_only {
            return true;
        }
        self.read_only_when
            .as_ref()
            .is_some_and(|when| field(&when.field).as_ref().and_then(Value::as_str).is_some_and(|value| when.values.iter().any(|kept| kept == value)))
    }
}

/// A kit's document schema (`model/schema.json` in its package). Built only by [`Schema::parse`]
/// or by deserializing one with serde, and both check it; its fields are readable.
///
/// ```compile_fail
/// let schema = kition_kdm::Schema { kdm: 1, kit: "k".into(), schema_version: 1, root: "A".into(), types: Default::default() };
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "RawSchema")]
#[non_exhaustive]
pub struct Schema {
    pub kdm: u32,
    pub kit: String,
    pub schema_version: u32,
    pub root: String,
    pub types: BTreeMap<String, TypeDef>,
    /// The kit's own value shapes (M31), by name, each a description in a member's language that a
    /// `type` anywhere in the schema (a field's, a member's, an entry's, a mark's, another
    /// definition's, itself for a recursive value) may name. A name has no `.`, or starts with the
    /// kit's name and a `.`; it is never a shared type's (`office.`, `kdm.`) nor an object type's.
    pub definitions: BTreeMap<String, NumberLimits>,
    /// The units of the kit's domain (M29, M31), by name, that a `unit` anywhere in the schema may
    /// name beside [`UNITS`] (`"du"`, `"pulse"`). A name is a word of ASCII letters, digits and `_`
    /// starting with a letter, and never one of [`UNITS`].
    pub units: BTreeMap<String, UnitDef>,
}

/// The schema file as written, before [`Schema::check`].
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSchema {
    kdm: u32,
    kit: String,
    schema_version: u32,
    root: String,
    types: BTreeMap<String, TypeDef>,
    #[serde(default)]
    definitions: BTreeMap<String, NumberLimits>,
    #[serde(default)]
    units: BTreeMap<String, UnitDef>,
}

impl TryFrom<RawSchema> for Schema {
    type Error = KdmError;

    fn try_from(raw: RawSchema) -> Result<Self> {
        let mut schema = Schema {
            kdm: raw.kdm,
            kit: raw.kit,
            schema_version: raw.schema_version,
            root: raw.root,
            types: raw.types,
            definitions: raw.definitions,
            units: raw.units,
        };
        schema.check()?;
        schema.keep_comments();
        Ok(schema)
    }
}

impl Schema {
    pub fn parse(json: &str) -> Result<Self> {
        let raw: RawSchema = serde_json::from_str(json).map_err(|error| KdmError::Schema(error.to_string()))?;
        Schema::try_from(raw)
    }

    /// Makes the comment types read-only for the object model, and every list of them in another type
    /// (rule OM8): one place for a batch, a projection, `model.describe` and what reads it. A kit's
    /// schema says the same or nothing.
    fn keep_comments(&mut self) {
        for (ty, def) in &mut self.types {
            if is_comment_type(ty) {
                def.read_only = true;
                def.read_only_when = None;
                def.batch_ops.clear();
                continue;
            }
            for field in def.fields.values_mut().filter(|field| field.holds_comments()) {
                field.read_only = true;
            }
        }
    }

    fn check(&self) -> Result<()> {
        if self.kdm != KDM_VERSION {
            return Err(KdmError::Schema(format!("kdm {} is not supported; this build reads {KDM_VERSION}", self.kdm)));
        }
        if !self.types.contains_key(&self.root) {
            return Err(KdmError::Schema(format!("root type `{}` is not declared", self.root)));
        }
        if self.types.get(&self.root).is_some_and(|def| def.projected) {
            return Err(KdmError::Schema("the root type cannot be projected".into()));
        }
        let known = |name: &str| self.knows_type(name);
        let units = |unit: &str| self.knows_unit(unit);
        for name in self.units.keys() {
            if UNITS.contains(&name.as_str()) {
                return Err(KdmError::Schema(format!("unit `{name}`: an M29 unit is every schema's; `units` declares the kit's own")));
            }
            if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(KdmError::Schema(format!(
                    "unit `{name}`: a unit's name is a word of ASCII letters, digits and `_` starting with a letter"
                )));
            }
        }
        for (name, def) in &self.definitions {
            if let Some(reason) = bad_definition_name(name, &self.kit) {
                return Err(KdmError::Schema(format!("definition `{name}`: {reason}")));
            }
            if self.types.contains_key(name) {
                return Err(KdmError::Schema(format!("definition `{name}`: an object type has that name; a value shape takes another")));
            }
            if let Some(reason) = bad_member(def, &known, &units) {
                return Err(KdmError::Schema(format!("definition `{name}`: {reason}")));
            }
        }
        let mut expands: BTreeMap<&str, Expand> = BTreeMap::new();
        for (ty, def) in &self.types {
            for (op, mapping) in &def.batch_ops {
                if op.is_empty()
                    || mapping.direct == mapping.command.is_some()
                    || mapping.command.as_ref().is_some_and(String::is_empty)
                    || mapping.direct && !mapping.params.is_empty()
                    || mapping.params.iter().any(|(name, path)| name.is_empty() || path.split('.').any(str::is_empty))
                {
                    return Err(KdmError::Schema(format!("`{ty}`: batchOps needs direct:true or a command and parameter paths")));
                }
            }
            if !def.projected && !def.projected_ops.is_empty() {
                return Err(KdmError::Schema(format!("`{ty}`: projectedOps requires projected:true")));
            }
            for (op, mapping) in &def.projected_ops {
                if op.is_empty()
                    || mapping.command.is_empty()
                    || mapping.params.iter().any(|(name, path)| name.is_empty() || path.split('.').any(str::is_empty))
                {
                    return Err(KdmError::Schema(format!("`{ty}`: projectedOps needs an operation, command and parameter paths")));
                }
            }
            for rule in &def.structural_consequences {
                if !self.types.contains_key(&rule.container)
                    || rule.on.is_empty()
                    || rule.on.iter().any(|action| {
                        !matches!(action.as_str(), "create" | "delete" | "move" | "rename")
                            && !(action == "set" && self.types.values().any(|def| def.projected))
                    })
                    || rule.fields.is_empty()
                    || rule.fields.iter().any(|path| {
                        path.split('.').any(str::is_empty)
                            || !def
                                .fields
                                .get(path.split('.').next().unwrap_or_default())
                                .is_some_and(|field| !path.contains('.') || matches!(field.kind, FieldKind::Json | FieldKind::Map))
                    })
                {
                    return Err(KdmError::Schema(format!(
                        "type `{ty}`: structuralConsequences needs a declared container, structural actions and stored field paths"
                    )));
                }
            }
            for path in &def.move_consequences {
                let root = path.split('.').next().unwrap_or_default();
                let valid = !path.split('.').any(str::is_empty)
                    && def.fields.get(root).is_some_and(|field| field.position && (!path.contains('.') || field.kind == FieldKind::Json));
                if !valid {
                    return Err(KdmError::Schema(format!("type `{ty}`: moveConsequences `{path}` must name a position field or its JSON member")));
                }
            }
            if ty.starts_with('$') {
                return Err(KdmError::Schema(format!("type `{ty}`: names starting with `$` are reserved")));
            }
            if let Some(when) = &def.read_only_when {
                if def.read_only {
                    return Err(KdmError::Schema(format!("type `{ty}`: `readOnly` and `readOnlyWhen` exclude each other")));
                }
                let Some(field) = def.fields.get(&when.field) else {
                    return Err(KdmError::Schema(format!("type `{ty}`: `readOnlyWhen` names undeclared field `{}`", when.field)));
                };
                if field.kind != FieldKind::Enum {
                    return Err(KdmError::Schema(format!("type `{ty}`: `readOnlyWhen` names `{}`, which is not an enum", when.field)));
                }
                if when.values.is_empty() {
                    return Err(KdmError::Schema(format!("type `{ty}`: `readOnlyWhen` needs `values`")));
                }
                if let Some(value) = when.values.iter().find(|value| !field.values.contains(value)) {
                    return Err(KdmError::Schema(format!("type `{ty}`: `readOnlyWhen` value `{value}` is not a value of `{ty}.{}`", when.field)));
                }
            }
            if let Some(tool) = &def.tool_id {
                self.check_tool_id(ty, tool)?;
            }
            for (name, agent) in &def.agent_names {
                check_agent_name(ty, def, name, agent)?;
            }
            if let Some(by) = &def.agent_names_by {
                let field = by.member.split('.').next().unwrap_or_default();
                let fits = def.fields.get(field).is_some_and(|field| {
                    if by.member.contains('.') { field.kind == FieldKind::Json } else { matches!(field.kind, FieldKind::Enum | FieldKind::String) }
                });
                if !fits || by.names.is_empty() {
                    return Err(KdmError::Schema(format!(
                        "type `{ty}`: `agentNamesBy.member` `{}` names no enum or string field of the type, nor a member of one of its json fields, or it gives no names",
                        by.member
                    )));
                }
                for names in by.names.values() {
                    for (name, agent) in names {
                        check_agent_name(ty, def, name, agent)?;
                    }
                }
            }
            for path in def.agent_precision.keys() {
                let (field, member) = path.split_once('.').map_or((path.as_str(), None), |(field, member)| (field, Some(member)));
                let fits = def.fields.get(field).is_some_and(|field| match member {
                    None => matches!(field.kind, FieldKind::Number | FieldKind::Json),
                    Some(member) => field.kind == FieldKind::Json && member.split('.').all(|part| !part.is_empty()),
                });
                if !fits {
                    return Err(KdmError::Schema(format!(
                        "type `{ty}`: `agentPrecision` `{path}` names no number or json field of the type, nor a member path inside a json field"
                    )));
                }
            }
            if let Some(path) = &def.path_name {
                let field = path.split('.').next().unwrap_or_default();
                let kind = def.fields.get(field).map(|field| field.kind);
                let fits = match kind {
                    Some(FieldKind::String | FieldKind::Enum) => !path.contains('.'),
                    Some(FieldKind::Json) => true,
                    _ => false,
                };
                if !fits {
                    return Err(KdmError::Schema(format!(
                        "type `{ty}`: `pathName` `{path}` names no string or enum field, nor a member of a json field"
                    )));
                }
            }
            for (name, path) in
                [("label", &def.label), ("text", &def.text)].into_iter().filter_map(|(name, path)| path.as_ref().map(|path| (name, path)))
            {
                let field = path.split('.').next().unwrap_or_default();
                let fits = match def.fields.get(field).map(|field| field.kind) {
                    Some(FieldKind::String | FieldKind::Text | FieldKind::Enum) => !path.contains('.'),
                    Some(FieldKind::Json) => true,
                    _ => false,
                };
                if !fits {
                    return Err(KdmError::Schema(format!(
                        "type `{ty}`: `{name}` `{path}` names no string, text or enum field, nor a member of a json field"
                    )));
                }
            }
            if let Some((name, display)) = def.fields.iter().find_map(|(name, field)| field.display.as_ref().map(|display| (name, display))) {
                let fits = display.kind == "time"
                    && display.per_second.as_ref().and_then(serde_json::Number::as_f64).is_some_and(|units| units.is_finite() && units > 0.0)
                    && display.fps.as_ref().is_none_or(|fps| fps.as_f64().is_some_and(|fps| fps.is_finite() && fps > 0.0));
                if !fits {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: `display` is {{ kind: \"time\", perSecond, fps? }} with positive numbers")));
                }
            }
            if let Some(name) =
                def.derived.keys().find(|name| name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
            {
                return Err(KdmError::Schema(format!("type `{ty}`: derived `{name}` is no name (ASCII letters, digits and `_`)")));
            }
            if def.derived.values().any(|fact| fact.on_demand && !fact.premise_only) {
                return Err(KdmError::Schema(format!("type `{ty}`: onDemand derived facts require premiseOnly")));
            }
            for (name, field) in &def.fields {
                if (field.minimum.is_some() || field.maximum.is_some() || field.multiple_of.is_some())
                    && (!matches!(field.kind, FieldKind::Number | FieldKind::Integer | FieldKind::Json)
                        || field.minimum.as_ref().zip(field.maximum.as_ref()).is_some_and(|(min, max)| min.as_f64() > max.as_f64())
                        || field.multiple_of.as_ref().is_some_and(|step| step.as_f64().is_none_or(|step| !step.is_finite() || step <= 0.0)))
                {
                    return Err(KdmError::Schema(format!(
                        "`{ty}.{name}`: numeric limits require a number or integer, minimum <= maximum, and positive multipleOf"
                    )));
                }
                if !field.members.is_empty() && !matches!(field.kind, FieldKind::Json | FieldKind::Map) {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: members requires json or map")));
                }
                for (path, limits) in &field.members {
                    if path.split('.').any(|segment| {
                        let mut name = segment;
                        while let Some(rest) = name.strip_suffix("[]") {
                            name = rest;
                        }
                        name.is_empty() || name.contains(['[', ']'])
                    }) {
                        return Err(KdmError::Schema(format!("`{ty}.{name}`: invalid member path `{path}`")));
                    }
                    if limits.minimum.as_ref().zip(limits.maximum.as_ref()).is_some_and(|(min, max)| min.as_f64() > max.as_f64())
                        || limits.multiple_of.as_ref().is_some_and(|step| step.as_f64().is_none_or(|step| !step.is_finite() || step <= 0.0))
                    {
                        return Err(KdmError::Schema(format!("`{ty}.{name}`: members require minimum <= maximum and positive multipleOf")));
                    }
                }
                if let Some(reason) = bad_description(field, &known, &units) {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: {reason}")));
                }
                if name.starts_with('$') || name.starts_with('~') {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: names starting with `$` or `~` are reserved")));
                }
                let takes_of =
                    matches!(field.kind, FieldKind::Ref | FieldKind::List | FieldKind::Tree) || (field.kind == FieldKind::Map && field.owns);
                if field.of.is_some() && !takes_of {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: only ref, list, and tree fields take `of`")));
                }
                if field.owns && matches!(field.kind, FieldKind::List | FieldKind::Tree) {
                    return Err(KdmError::Schema(format!(
                        "`{ty}.{name}`: only ref fields take `owns` (list and tree fields always own their items)"
                    )));
                }
                if field.owns && !matches!(field.kind, FieldKind::Ref | FieldKind::Map) {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: only ref and map fields take `owns`")));
                }
                if field.cascade && field.kind != FieldKind::Tree {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: cascade requires a tree")));
                }
                if field.bookkeeping && field.owning() {
                    return Err(KdmError::Schema(format!(
                        "`{ty}.{name}`: only fields that hold a value take `bookkeeping` (not list or tree fields, nor a ref or map declared `owns`)"
                    )));
                }

                if field.per_writer && (field.kind != FieldKind::Map || field.owns) {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: only a map that owns nothing takes `perWriter`")));
                }

                if !field.values.is_empty() && !matches!(field.kind, FieldKind::Enum | FieldKind::Json) {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: only enum fields take `values` (and json fields, for a word value)")));
                }
                match field.kind {
                    FieldKind::Enum if field.values.is_empty() => {
                        return Err(KdmError::Schema(format!("`{ty}.{name}`: an enum needs `values`")));
                    }
                    FieldKind::Ref | FieldKind::List | FieldKind::Tree => match &field.of {
                        Some(of) if self.types.contains_key(of) => {}
                        Some(of) => return Err(KdmError::Schema(format!("`{ty}.{name}` refers to undeclared type `{of}`"))),
                        None => return Err(KdmError::Schema(format!("`{ty}.{name}` needs `of`"))),
                    },
                    FieldKind::Map => {
                        if let Some(of) = &field.of
                            && !self.types.contains_key(of)
                        {
                            return Err(KdmError::Schema(format!("`{ty}.{name}` refers to undeclared type `{of}`")));
                        }
                    }
                    _ => {}
                }
                if !field.marks.is_empty() && field.kind != FieldKind::Text {
                    return Err(KdmError::Schema(format!("`{ty}.{name}`: only text fields take `marks`")));
                }
                for (key, mark) in &field.marks {
                    if let Some(reason) = bad_mark_key(key) {
                        return Err(KdmError::Schema(format!("`{ty}.{name}` mark `{key}`: {reason}")));
                    }
                    match expands.get(key.as_str()) {
                        Some(&other) if other != mark.expand => {
                            return Err(KdmError::Schema(format!(
                                "`{ty}.{name}` mark `{key}` expands `{}`, but it is declared elsewhere expanding `{}`; a mark key has one expand in a schema",
                                mark.expand.as_str(),
                                other.as_str()
                            )));
                        }
                        _ => {
                            expands.insert(key.as_str(), mark.expand);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Checks a type's `toolId` (rule OM9): a read-only `integer` or `string` field of the type,
    /// a prefix [`bad_prefix`] accepts, and a parent type that declares a tool id itself, holds
    /// this type in a `list`, `tree`, or `ref` field, and is not this type or one of its children.
    fn check_tool_id(&self, ty: &str, tool: &ToolIdDef) -> Result<()> {
        let bad = |reason: String| Err(KdmError::Schema(format!("type `{ty}`: `toolId` {reason}")));
        // `$id`: the object's own id, which no one writes.
        if !tool.own_id() {
            let Some(field) = self.types.get(ty).and_then(|def| def.fields.get(&tool.field)) else {
                return bad(format!("names undeclared field `{}`", tool.field));
            };
            if !matches!(field.kind, FieldKind::Integer | FieldKind::String) {
                return bad(format!("names `{}`, which is not an integer or a string", tool.field));
            }
            if !field.read_only {
                return bad(format!("names `{}`, which is not `readOnly`: only the kit writes an object's tool id", tool.field));
            }
        }
        if let Some(reason) = bad_prefix(&tool.prefix) {
            return bad(format!("prefix `{}`: {reason}", tool.prefix));
        }
        if let Some(by) = &tool.prefix_by {
            let field = by.member.split('.').next().unwrap_or_default();
            let def = self.types.get(ty).and_then(|def| def.fields.get(field));
            let path = by.member.contains('.');
            if !def.is_some_and(|def| if path { def.kind == FieldKind::Json } else { matches!(def.kind, FieldKind::Enum | FieldKind::String) }) {
                return bad(format!(
                    "`prefixBy.member` `{}` names no enum or string field of the type, nor a member of one of its json fields",
                    by.member
                ));
            }
            if by.prefixes.is_empty() {
                return bad("`prefixBy.prefixes` names no word".to_owned());
            }
            for (word, prefix) in &by.prefixes {
                if prefix.is_empty() || *prefix == tool.prefix {
                    return bad(format!("`prefixBy` gives `{word}` the prefix `{prefix}`: a prefix of its own, not the type's"));
                }
                if let Some(reason) = bad_prefix(prefix) {
                    return bad(format!("prefix `{prefix}`: {reason}"));
                }
            }
            if tool.parent.is_some() {
                return bad("takes `prefixBy` or `parent`, not both".to_owned());
            }
        }
        let Some(parent) = &tool.parent else { return Ok(()) };
        let Some(parent_def) = self.types.get(parent) else {
            return bad(format!("names undeclared parent type `{parent}`"));
        };
        if parent_def.tool_id.is_none() {
            return bad(format!("names parent `{parent}`, which declares no `toolId`"));
        }
        let holds = parent_def.fields.values().any(|field| {
            (matches!(field.kind, FieldKind::List | FieldKind::Tree | FieldKind::Ref) || (field.kind == FieldKind::Map && field.owns))
                && field.of.as_deref() == Some(ty)
        });
        if !holds {
            return bad(format!("names parent `{parent}`, which has no list, tree, or ref field of `{ty}`"));
        }
        // A chain of parents that comes back to this type; a loop elsewhere is its own types' error.
        let mut seen: Vec<&str> = Vec::new();
        let mut next = Some(parent.as_str());
        while let Some(current) = next {
            if current == ty {
                return bad(format!("parent `{parent}` leads back to `{ty}`: parents form no cycle"));
            }
            if seen.contains(&current) {
                break;
            }
            seen.push(current);
            next = self.types.get(current).and_then(|def| def.tool_id.as_ref()).and_then(|tool| tool.parent.as_deref());
        }
        Ok(())
    }

    /// Whether any type declares a tool id (rule OM9). A schema without one answers object-model
    /// ids everywhere, as before the rule.
    pub fn has_tool_ids(&self) -> bool {
        self.types.values().any(|def| def.tool_id.is_some())
    }

    /// Whether any field of the schema is declared `bookkeeping` (M4d).
    pub fn has_bookkeeping(&self) -> bool {
        self.types.values().any(|def| def.fields.values().any(|field| field.bookkeeping))
    }

    /// Whether the field of `ty` that `path` names, or whose value `path` is inside
    /// (`attrs.stretch`), is declared `bookkeeping` (M4d). An undeclared type or field is not.
    pub fn is_bookkeeping(&self, ty: &str, path: &str) -> bool {
        let Some(fields) = self.types.get(ty).map(|def| &def.fields) else { return false };
        fields.get(path).or_else(|| path.split_once('.').and_then(|(field, _)| fields.get(field))).is_some_and(|field| field.bookkeeping)
    }

    /// Whether `name` may be a `type` in this schema (M31): a shared type's name or a part of one
    /// ([`is_shared_type_name`]), or one of the schema's [`Schema::definitions`].
    pub fn knows_type(&self, name: &str) -> bool {
        is_shared_type_name(name) || self.definitions.contains_key(name)
    }

    /// Whether `unit` may be a `unit` in this schema (M29, M31): one of [`UNITS`], or one of the
    /// schema's own [`Schema::units`].
    pub fn knows_unit(&self, unit: &str) -> bool {
        UNITS.contains(&unit) || self.units.contains_key(unit)
    }

    /// The values whose shape the schema does not describe (M31), as `Type.field` (a `json` or
    /// `map` field that says nothing of its value, [`FieldDef::is_described`]) and
    /// `Type.field mark key` (a mark that says neither its `type` nor what its value is,
    /// [`MarkDef::is_described`]), in order. A report, not an error: a kit's schema is complete
    /// when it is empty.
    pub fn undescribed(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (ty, def) in &self.types {
            for (name, field) in &def.fields {
                if !field.is_described() {
                    out.push(format!("{ty}.{name}"));
                }
                for (key, mark) in &field.marks {
                    if !mark.is_described() {
                        out.push(format!("{ty}.{name} mark {key}"));
                    }
                }
            }
        }
        out
    }

    /// Every mark key the schema declares with its expand: each key has one expand in a schema.
    pub fn mark_expands(&self) -> BTreeMap<&str, Expand> {
        let mut out = BTreeMap::new();
        for def in self.types.values() {
            for field in def.fields.values() {
                for (key, mark) in &field.marks {
                    out.insert(key.as_str(), mark.expand);
                }
            }
        }
        out
    }

    pub fn type_def(&self, ty: &str) -> Result<&TypeDef> {
        self.types.get(ty).ok_or_else(|| KdmError::UnknownType(ty.to_owned()))
    }

    pub fn field(&self, ty: &str, field: &str) -> Result<&FieldDef> {
        self.type_def(ty)?.fields.get(field).ok_or_else(|| self.unknown_field(ty, field))
    }

    /// The error for `field`, which `ty` does not have, naming the fields it has.
    pub fn unknown_field(&self, ty: &str, field: &str) -> KdmError {
        let names: Vec<&str> = self.types.get(ty).map(|def| def.fields.keys().map(String::as_str).collect()).unwrap_or_default();
        let mut hint = String::new();
        if field.contains('.') || field.contains('/') {
            hint.push_str("; a field is one name, not a path: load the nested object and set its own fields");
        }
        if !names.is_empty() {
            let shown: Vec<&str> = names.iter().copied().take(40).collect();
            hint.push_str(&format!("; its fields: {}{}", shown.join(", "), if names.len() > shown.len() { ", …" } else { "" }));
        }
        KdmError::UnknownField { ty: ty.to_owned(), field: field.to_owned(), hint }
    }

    /// Checks a value `set` writes to a field ([`crate::Tx::set`]): a text field takes its whole
    /// text as a string (`null`: no text), which replaces the characters it holds; any other field
    /// takes what [`Schema::check_value`] accepts. A receipt reports a text field's value before
    /// and after as such a string, so `set` writes it back.
    pub fn check_set_value(&self, ty: &str, field: &str, value: &Value) -> Result<()> {
        let def = self.field(ty, field)?;
        if def.kind != FieldKind::Text {
            return self.check_value(ty, field, value);
        }
        if value.is_string() || value.is_null() {
            return Ok(());
        }
        let excerpt = value.as_object().is_some_and(|object| object.contains_key("excerpt") && object.contains_key("length"));
        let reason = if excerpt {
            "is a text: `{ excerpt, length }` is an excerpt of a long text, not the text; give `set` the whole text as a string".to_owned()
        } else {
            let got = match value {
                Value::Bool(_) => "a boolean",
                Value::Number(_) => "a number",
                Value::Array(_) => "an array",
                _ => "an object",
            };
            format!(
                "is a text: `set` takes its whole text as a string (got {got}); change part of it or its marks with text.insert, text.delete, text.mark, text.unmark"
            )
        };
        Err(KdmError::InvalidValue { ty: ty.to_owned(), field: field.to_owned(), reason })
    }

    /// Checks a value for a register field. Container fields take no value; use their operations
    /// (a text field also takes a string from `set`, [`Schema::check_set_value`]).
    pub fn check_value(&self, ty: &str, field: &str, value: &Value) -> Result<()> {
        let def = self.field(ty, field)?;
        let invalid = |reason: String| KdmError::InvalidValue { ty: ty.to_owned(), field: field.to_owned(), reason };
        if def.kind.is_container() {
            let ops = match def.kind {
                FieldKind::Text => "text.insert, text.delete, text.set, text.mark, text.unmark",
                FieldKind::List => "list.insert, list.move, list.remove",
                FieldKind::Tree => "tree.insert, tree.move",
                FieldKind::Map => "map.set, map.delete",
                _ => "its operations",
            };
            return Err(invalid(format!("is a container, not a value: change it with {ops}, or set the fields of the objects it holds")));
        }
        if value.is_null() {
            return if def.optional { Ok(()) } else { Err(invalid("is required".into())) };
        }
        if let Some(reason) = unportable(value) {
            return Err(invalid(reason.into()));
        }
        let ok = match def.kind {
            FieldKind::String | FieldKind::Ref => value.is_string(),
            FieldKind::Number => value.is_number(),
            FieldKind::Integer => value.as_i64().is_some_and(|integer| integer.unsigned_abs() <= MAX_SAFE_INTEGER),
            FieldKind::Boolean => value.is_boolean(),
            FieldKind::Enum => value.as_str().is_some_and(|text| def.values.iter().any(|allowed| allowed == text)),
            FieldKind::Json => true,
            FieldKind::Blob => crate::asset::is_asset_ref_value(value),
            FieldKind::Text | FieldKind::List | FieldKind::Tree | FieldKind::Map => false,
        };
        let has_limits = def.minimum.is_some() || def.maximum.is_some() || def.multiple_of.is_some();
        let bad_number = has_limits && value.as_f64().is_some_and(|number| !def.accepts_number(number));
        let bad_members = def.members.iter().any(|(path, limits)| member_values(value, path).iter().any(|value| !limits.accepts_value(value)));
        if ok && (bad_number || bad_members) {
            Err(invalid("is outside minimum/maximum or is not a multipleOf the declared step".into()))
        } else if ok {
            Ok(())
        } else if def.kind == FieldKind::Enum {
            Err(invalid(enum_refusal(&def.values, value)))
        } else if def.kind == FieldKind::Blob {
            Err(invalid("expects an asset reference: { \"asset\": \"kition-asset:<sha256>\", \"mime\", \"name\"?, \"size\"? }".into()))
        } else {
            let kind = format!("{:?}", def.kind).to_lowercase();
            let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
            Err(invalid(format!("expects {article} {kind} value")))
        }
    }
}

impl NumberLimits {
    /// Whether the description says what the value is (M31): a `type`, a `unit`, words, or
    /// numeric limits. A `description`, `optional` or `default` alone does not.
    pub fn says_what(&self) -> bool {
        self.value_type.is_some()
            || self.unit.is_some()
            || !self.values.is_empty()
            || self.minimum.is_some()
            || self.maximum.is_some()
            || self.multiple_of.is_some()
            || self.shapes()
    }

    /// Whether the description gives a shape beyond numeric limits: a non-numeric `kind`, a
    /// `const`, a `format`, members, items, a tuple, alternatives or variants.
    fn shapes(&self) -> bool {
        self.kind.is_some_and(|kind| !matches!(kind, ValueKind::Number | ValueKind::Integer))
            || self.constant.is_some()
            || self.format.is_some()
            || self.min_length.is_some()
            || self.max_length.is_some()
            || !self.members.is_empty()
            || !self.prefixes.is_empty()
            || self.items.is_some()
            || !self.tuple.is_empty()
            || !self.one_of.is_empty()
            || !self.variants.is_empty()
    }

    /// The kind of value the description names without resolving a `type`: its `kind`; else a
    /// `const`'s kind, a string for `values`, `format`, `minLength` or `maxLength`, an object for
    /// `members`, `prefixes` or `tag`, an array for `items` or `tuple`, an object for untagged
    /// `variants`; a number for numeric limits or `nullable` (1.1), and for a `unit` without a
    /// `type` (beside a `type` the unit is that of the numbers the type holds); `None` when only a
    /// `type` or `oneOf` says, or nothing does (`{}`, a variant without members of its own).
    pub fn implied_kind(&self) -> Option<ValueKind> {
        if let Some(kind) = self.kind {
            return Some(kind);
        }
        if let Some(constant) = &self.constant {
            return Some(ValueKind::of(constant));
        }
        if !self.values.is_empty() || self.format.is_some() || self.min_length.is_some() || self.max_length.is_some() {
            return Some(ValueKind::String);
        }
        if !self.members.is_empty() || !self.prefixes.is_empty() || self.tag.is_some() {
            return Some(ValueKind::Object);
        }
        if self.items.is_some() || !self.tuple.is_empty() {
            return Some(ValueKind::Array);
        }
        if !self.variants.is_empty() {
            return Some(ValueKind::Object);
        }
        if (self.unit.is_some() && self.value_type.is_none())
            || self.minimum.is_some()
            || self.maximum.is_some()
            || self.multiple_of.is_some()
            || self.nullable
        {
            return Some(ValueKind::Number);
        }
        None
    }

    /// Whether `value` meets the member's numeric limits. A member described by `type` or
    /// `values` and without limits is not a number: any value meets it (M31 changes no value's
    /// validity).
    pub fn accepts_value(&self, value: &Value) -> bool {
        let limited = self.nullable || self.minimum.is_some() || self.maximum.is_some() || self.multiple_of.is_some();
        if !limited && (self.value_type.is_some() || !self.values.is_empty() || self.shapes()) {
            return true;
        }
        match value {
            Value::Array(_) | Value::Object(_) => true,
            Value::Null => self.nullable,
            _ => value.as_f64().is_some_and(|number| accepts_number(number, &self.minimum, &self.maximum, &self.multiple_of)),
        }
    }
}

impl Schema {
    /// Validate just the affected map entry, without copying the rest of the map.
    pub fn check_map_entry(&self, ty: &str, field: &str, key: &str, value: &Value) -> Result<()> {
        let def = self.field(ty, field)?;
        if let Some(of) = &def.of
            && !value.as_str().is_some_and(|id| !id.is_empty())
        {
            return Err(KdmError::InvalidValue {
                ty: ty.into(),
                field: field.into(),
                reason: format!("map entry `{key}` expects the id of a `{of}`"),
            });
        }
        let entry = serde_json::json!({key: value});
        for (path, limits) in &def.members {
            if member_values(&entry, path).iter().any(|value| !limits.accepts_value(value)) {
                return Err(KdmError::InvalidValue {
                    ty: ty.into(),
                    field: field.into(),
                    reason: format!("map entry `{key}` violates numeric member limits at `{path}`"),
                });
            }
        }
        Ok(())
    }
}

fn member_values<'a>(value: &'a Value, path: &str) -> Vec<&'a Value> {
    if path.is_empty() {
        return vec![value];
    }
    let end = path.find(['.', '[']).unwrap_or(path.len());
    if end > 0 {
        if &path[..end] == "*" {
            return value.as_object().into_iter().flat_map(|map| map.values()).flat_map(|value| member_values(value, &path[end..])).collect();
        }
        return value.get(&path[..end]).map(|value| member_values(value, &path[end..])).unwrap_or_default();
    }
    if let Some(rest) = path.strip_prefix("[]") {
        return value.as_array().into_iter().flatten().flat_map(|value| member_values(value, rest)).collect();
    }
    path.strip_prefix('.').map(|rest| member_values(value, rest)).unwrap_or_default()
}

impl FieldDef {
    pub fn accepts_number(&self, value: f64) -> bool {
        accepts_number(value, &self.minimum, &self.maximum, &self.multiple_of)
    }
}

fn accepts_number(
    value: f64,
    minimum: &Option<serde_json::Number>,
    maximum: &Option<serde_json::Number>,
    multiple_of: &Option<serde_json::Number>,
) -> bool {
    value.is_finite()
        && minimum.as_ref().and_then(serde_json::Number::as_f64).is_none_or(|min| value >= min)
        && maximum.as_ref().and_then(serde_json::Number::as_f64).is_none_or(|max| value <= max)
        && multiple_of.as_ref().and_then(serde_json::Number::as_f64).is_none_or(|step| {
            let units = value / step;
            units.is_finite() && (units - units.round()).abs() <= 1e-9
        })
}

/// How many of an enum's values a refusal lists before it counts the rest.
const ENUM_VALUES_SHOWN: usize = 20;

/// Why `value` is not one of an enum's `values`, naming them (KHP A48): `takes one of `a`, `b`,
/// not `c``. `@kition/kdm`'s `enumRefusal` answers the same text.
fn enum_refusal(values: &[String], value: &Value) -> String {
    let shown: Vec<String> = values.iter().take(ENUM_VALUES_SHOWN).map(|value| format!("`{value}`")).collect();
    let more = values.len().saturating_sub(ENUM_VALUES_SHOWN);
    let rest = if more > 0 { format!(", and {more} more (`describe` lists them all)") } else { String::new() };
    let given = match value {
        Value::String(text) => format!("`{text}`"),
        Value::Number(_) => "a number".to_owned(),
        Value::Bool(_) => "a boolean".to_owned(),
        Value::Array(_) => "an array".to_owned(),
        Value::Object(_) => "an object".to_owned(),
        Value::Null => "null".to_owned(),
    };
    format!("takes one of {}{rest}, not {given}", shown.join(", "))
}

/// What is wrong with a field's M31 descriptions: a `type` or `entriesType` that `known` refuses (a
/// shared type, or a definition of the schema), a `unit` that `units` refuses (one of [`UNITS`],
/// or a unit of the schema), an empty word in a mark's `values`, `type` on a field that is not
/// `json` or `map`, `unit` on one that is not `number`, `integer` or `json`, `entries` or
/// `entriesType` on one that is not a `map`, `prefixes` on one that is neither, a whole-value key
/// (`valueKind`, `const`, `format`, `minLength`, `maxLength`, `items`, `tuple`, `oneOf`, `tag`,
/// `variants`) on one that is not `json`, a whole value that is not an object beside path-keyed
/// `members`, a description that contradicts itself.
fn bad_description(field: &FieldDef, known: &dyn Fn(&str) -> bool, units: &dyn Fn(&str) -> bool) -> Option<String> {
    let resolves = |name: &Option<String>| name.as_deref().is_none_or(known);
    let unknown = || format!("names no shared type (one of {}) nor a definition of the schema", SHARED_TYPES.join(", "));
    if field.value_type.is_some() && !matches!(field.kind, FieldKind::Json | FieldKind::Map) {
        return Some("only json and map fields take `type`".into());
    }
    if field.unit.is_some() && !matches!(field.kind, FieldKind::Number | FieldKind::Integer | FieldKind::Json) {
        return Some("only number, integer and json fields take `unit`".into());
    }
    if let Some(unit) = field.unit.as_deref().filter(|unit| !units(unit)) {
        return Some(unknown_unit(unit));
    }
    if !field.entries.is_empty() && field.kind != FieldKind::Map {
        return Some("only map fields take `entries`".into());
    }
    if field.entries_type.is_some() && field.kind != FieldKind::Map {
        return Some("only map fields take `entriesType`".into());
    }
    if !field.prefixes.is_empty() && !matches!(field.kind, FieldKind::Json | FieldKind::Map) {
        return Some("only json and map fields take `prefixes`".into());
    }
    let whole = field.value_kind.is_some()
        || field.constant.is_some()
        || field.format.is_some()
        || field.min_length.is_some()
        || field.max_length.is_some()
        || field.items.is_some()
        || !field.tuple.is_empty()
        || !field.one_of.is_empty()
        || field.tag.is_some()
        || !field.variants.is_empty();
    if whole && field.kind != FieldKind::Json {
        return Some(
            "only json fields describe their whole value (`valueKind`, `const`, `format`, `minLength`, `maxLength`, `items`, `tuple`, `oneOf`, `tag`, `variants`)"
                .into(),
        );
    }
    if !resolves(&field.value_type) {
        return Some(format!("`type` {}", unknown()));
    }
    if !resolves(&field.entries_type) {
        return Some(format!("`entriesType` {}", unknown()));
    }
    if field.prefixes.keys().any(String::is_empty) {
        return Some("a prefix in `prefixes` is not empty".into());
    }
    if field.kind == FieldKind::Json {
        // With its `type`: a `unit` beside a `type` is that of the numbers the type holds.
        let value = NumberLimits { value_type: field.value_type.clone(), ..field.value_description() };
        if let Some(reason) = bad_member(&value, known, units) {
            return Some(reason);
        }
        if !field.members.is_empty() && value.implied_kind().is_some_and(|kind| !matches!(kind, ValueKind::Object | ValueKind::Any)) {
            return Some("`members` describe an object; the value's own keys describe another kind".into());
        }
    }
    for (key, member) in field.members.iter().chain(field.entries.iter()) {
        if let Some(reason) = bad_member(member, known, units) {
            return Some(format!("member `{key}`: {reason}"));
        }
    }
    for (prefix, entry) in field.prefixes.iter().filter(|_| field.kind == FieldKind::Map) {
        if let Some(reason) = bad_member(entry, known, units) {
            return Some(format!("prefix `{prefix}`: {reason}"));
        }
    }
    for (key, entry) in field.entries.iter().chain(field.prefixes.iter().filter(|_| field.kind == FieldKind::Map)) {
        if entry.nullable || entry.minimum.is_some() || entry.maximum.is_some() || entry.multiple_of.is_some() {
            return Some(format!("entry `{key}`: `entries` describe keys; numeric limits go in `members`"));
        }
    }
    for (key, mark) in &field.marks {
        if !resolves(&mark.value_type) {
            return Some(format!("mark `{key}`: `type` {}", unknown()));
        }
        if let Some(reason) = bad_member(&mark.value, known, units) {
            return Some(format!("mark `{key}`: {reason}"));
        }
        if mark.value.values.iter().any(String::is_empty) {
            return Some(format!("mark `{key}`: a mark's `values` are words, not empty (a character without the mark has no mark)"));
        }
        if mark.value.optional || mark.value.nullable {
            return Some(format!("mark `{key}`: a mark is never `optional` or `nullable` (a character without it has no mark)"));
        }
    }
    None
}

/// Whether `name` may be a `type` in a kit's schema (M31): one of [`SHARED_TYPES`], or a part of
/// one, its name followed by one or more upper camel case segments (`office.Chart.Series`), which
/// the shared types' definitions define (`kition_kdm::describe::SharedTypes`).
pub fn is_shared_type_name(name: &str) -> bool {
    SHARED_TYPES.contains(&name)
        || SHARED_TYPES.iter().any(|shared| {
            name.strip_prefix(shared).and_then(|rest| rest.strip_prefix('.')).is_some_and(|part| {
                part.split('.')
                    .all(|segment| segment.starts_with(|c: char| c.is_ascii_uppercase()) && segment.chars().all(|c| c.is_ascii_alphanumeric()))
            })
        })
}

/// Why `name` cannot name one of a schema's definitions (M31), or `None` when it can: segments of
/// ASCII letters, digits and `_`, each starting with a letter, without a `.`, or after the kit's
/// name and a `.` (`kit.slide.Background`); never a shared type's namespace (`office.`, `kdm.`).
fn bad_definition_name(name: &str, kit: &str) -> Option<&'static str> {
    if SHARED_TYPES.iter().any(|shared| shared.split('.').next().is_some_and(|space| name.starts_with(&format!("{space}.")))) {
        return Some("a definition is not named in a shared type's namespace (`office.`, `kdm.`)");
    }
    let own = name.strip_prefix(kit).and_then(|rest| rest.strip_prefix('.')).unwrap_or(name);
    let word =
        |segment: &str| segment.starts_with(|c: char| c.is_ascii_alphabetic()) && segment.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if own.contains('.') || !word(own) {
        return Some(
            "a definition's name is a word of ASCII letters, digits and `_` starting with a letter, alone or after the kit's name and a `.`",
        );
    }
    None
}

/// Why a `unit` is refused: it is none of [`UNITS`] nor a unit the schema declares.
fn unknown_unit(unit: &str) -> String {
    format!("`unit` `{unit}` is none of {} nor a unit the schema declares in `units`", UNITS.join(", "))
}

/// What is wrong with one member, entry or mark description (M31), at any depth, or `None`: a
/// `type` that `known` refuses, a `unit` that `units` refuses (one of [`UNITS`], or a unit of the
/// schema), numeric limits with minimum above maximum or a step that is not positive, `minLength`
/// above `maxLength`, a `kind` its other keys contradict, `tag` without `variants`, `items` with
/// `tuple`, alternatives of one kind, an integer `const` beyond ±2^53. A word of `values` may be
/// empty (a mark's may not, [`bad_description`]).
pub(crate) fn bad_member(member: &NumberLimits, known: &dyn Fn(&str) -> bool, units: &dyn Fn(&str) -> bool) -> Option<String> {
    if let Some(name) = member.value_type.as_deref().filter(|name| !known(name)) {
        return Some(format!("`type` `{name}` names no shared type (one of {})", SHARED_TYPES.join(", ")));
    }
    if let Some(unit) = member.unit.as_deref().filter(|unit| !units(unit)) {
        return Some(unknown_unit(unit));
    }
    if member.minimum.as_ref().zip(member.maximum.as_ref()).is_some_and(|(min, max)| min.as_f64() > max.as_f64())
        || member.multiple_of.as_ref().is_some_and(|step| step.as_f64().is_none_or(|step| !step.is_finite() || step <= 0.0))
    {
        return Some("numeric limits need minimum <= maximum and a positive multipleOf".into());
    }
    if member.min_length.zip(member.max_length).is_some_and(|(min, max)| min > max) {
        return Some("`minLength` is at most `maxLength`".into());
    }
    if [&member.constant, &member.default].into_iter().flatten().any(|value| unportable(value).is_some()) {
        return Some("`const` and `default` are plain JSON (KitModel M4b)".into());
    }
    if member.tag.is_some() && member.variants.is_empty() {
        return Some("`tag` names the member that picks one of `variants`".into());
    }
    if member.items.is_some() && !member.tuple.is_empty() {
        return Some("an array is described by `items` or by `tuple`, not both".into());
    }
    if member.one_of.len() == 1 {
        return Some("`oneOf` lists two or more alternatives".into());
    }
    if member.prefixes.keys().any(String::is_empty) {
        return Some("a prefix in `prefixes` is not empty".into());
    }
    let objecty = !member.members.is_empty() || !member.prefixes.is_empty() || member.tag.is_some();
    let arrayish = member.items.is_some() || !member.tuple.is_empty();
    let stringy = !member.values.is_empty() || member.format.is_some() || member.min_length.is_some() || member.max_length.is_some();
    let clash = match member.kind {
        Some(ValueKind::Any) | None => (objecty as u8) + (arrayish as u8) + (stringy as u8) > 1,
        Some(ValueKind::Object) => arrayish || stringy,
        Some(ValueKind::Array) => objecty || stringy,
        Some(ValueKind::String) => objecty || arrayish,
        Some(_) => objecty || arrayish || stringy,
    };
    if clash {
        return Some("`kind`, `members`, `items`, `tuple`, `values` and `format` describe one kind of value".into());
    }
    let mut kinds = Vec::new();
    for alternative in &member.one_of {
        // An alternative given by `type` alone is told apart when the value is read.
        if let Some(kind) = alternative.implied_kind() {
            let kind = if kind == ValueKind::Integer { ValueKind::Number } else { kind };
            if kinds.contains(&kind) || kind == ValueKind::Any {
                return Some("`oneOf` alternatives are of different kinds of value".into());
            }
            kinds.push(kind);
        }
    }
    let nested = member
        .members
        .iter()
        .chain(member.prefixes.iter())
        .chain(member.variants.iter())
        .map(|(key, def)| (key.as_str(), def))
        .chain(member.items.iter().map(|def| ("[]", &**def)))
        .chain(member.tuple.iter().chain(member.one_of.iter()).map(|def| ("[]", def)));
    for (key, def) in nested {
        if let Some(reason) = bad_member(def, known, units) {
            return Some(format!("`{key}`: {reason}"));
        }
    }
    None
}

/// Why `key` cannot name a mark, or `None` when it can. The engine reserves `:` in style keys, and
/// a `__proto__` attribute is lost by the TypeScript engine's reads.
fn bad_mark_key(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        Some("a mark key is not empty")
    } else if key.starts_with('$') {
        Some("names starting with `$` are reserved")
    } else if key.contains(':') {
        Some("a mark key holds no `:`")
    } else if key == "__proto__" {
        Some("`__proto__` is not a mark key")
    } else {
        None
    }
}

/// Why `value` cannot enter a document, or `None` when every implementation reads it back exactly.
///
/// An integer beyond ±2^53, at any depth, would reach JavaScript implementations rounded; whole
/// doubles of any size are fine, as every implementation reads a double exactly. A `__proto__`
/// key, at any depth, is lost by the TypeScript engine's reads (assigning it changes a prototype).
pub(crate) fn unportable(value: &Value) -> Option<&'static str> {
    match value {
        Value::Number(number) => {
            let exact = match (number.as_i64(), number.as_u64()) {
                (Some(integer), _) => integer.unsigned_abs() <= MAX_SAFE_INTEGER,
                (None, Some(integer)) => integer <= MAX_SAFE_INTEGER,
                (None, None) => true,
            };
            (!exact).then_some("holds an integer beyond ±2^53, which not every implementation reads exactly")
        }
        Value::Array(items) => items.iter().find_map(unportable),
        Value::Object(fields) => {
            if fields.contains_key("__proto__") {
                return Some("holds a `__proto__` key, which not every implementation reads");
            }
            fields.values().find_map(unportable)
        }
        _ => None,
    }
}
