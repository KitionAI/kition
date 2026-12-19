// Copied from kition-sdk crates/kition-office-core/src/stored/props.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T10: document properties, as `KitCommon` CM-P1 stores them.

use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A document's properties (`KitCommon` CM-P1): the `properties` register of a document's root
/// object, and what `file.inspect` answers under `properties` (CM-P2). Every member is optional:
/// a text member left empty, a `revision` of 0 and an empty `custom` are left out. Times are
/// ISO 8601 UTC (`2026-12-05T09:30:00Z`).
///
/// What a file format types more finely than these members (OOXML's `filetime` beside `lpwstr`,
/// a custom property that is a vector or a blob) is the kit's own kept member, not one of these.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DocProps {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    /// The author (OOXML `dc:creator`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub keywords: String,
    /// The description or comments (OOXML `dc:description`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// The company (OOXML's extended properties' `Company`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub company: String,
    /// Who saved the document last.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_modified_by: String,
    /// When the document was made, ISO 8601 UTC; empty, and left out, when it is not known.
    #[serde(skip_serializing_if = "String::is_empty", deserialize_with = "date")]
    pub created: String,
    /// When the document was last saved, ISO 8601 UTC; empty, and left out, when it is not known.
    #[serde(skip_serializing_if = "String::is_empty", deserialize_with = "date")]
    pub modified: String,
    /// The revision number; 0 when the document has none.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub revision: u32,
    /// The custom properties, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, PropValue>,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// The value of a custom property: a string, a number, a boolean, or a date written
/// `{"date":"2026-12-05T09:30:00Z"}` (ISO 8601 UTC).
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Text(String),
    Number(f64),
    Bool(bool),
    /// ISO 8601 UTC.
    Date(String),
}

impl Serialize for PropValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PropValue::Text(text) => s.serialize_str(text),
            PropValue::Number(n) => s.serialize_f64(*n),
            PropValue::Bool(b) => s.serialize_bool(*b),
            PropValue::Date(date) => {
                let mut m = s.serialize_map(Some(1))?;
                m.serialize_entry("date", date)?;
                m.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for PropValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let shape = || D::Error::custom("a custom property is a string, a number, a boolean or {\"date\": \"<ISO 8601 UTC>\"}");
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(text) => Ok(PropValue::Text(text)),
            serde_json::Value::Number(n) => n.as_f64().filter(|n| n.is_finite()).map(PropValue::Number).ok_or_else(shape),
            serde_json::Value::Bool(b) => Ok(PropValue::Bool(b)),
            serde_json::Value::Object(o) => match (o.len(), o.get("date")) {
                (1, Some(serde_json::Value::String(date))) => Ok(PropValue::Date(date.clone())),
                _ => Err(shape()),
            },
            _ => Err(shape()),
        }
    }
}

/// Reads a time: a date written is not empty (a time not known is left out).
fn date<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let text = String::deserialize(d)?;
    if text.trim().is_empty() {
        return Err(D::Error::custom("a time not known is left out, not written as an empty string"));
    }
    Ok(text)
}
