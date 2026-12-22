// Copied from kition-sdk crates/kition-kit/src/diagnostics.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Diagnostics (Kit Harness Protocol (KHP) Verify, A21): what a kit finds wrong with a document, so an agent
//! can check its own output and a host can show it. [`KitDocument::check`](crate::KitDocument::check)
//! answers them; hosts reach it as `<prefix>_check`, the Kit Process Protocol's `file.check`, and the
//! Kit UI protocol's `document/check`, which all answer the same JSON.
//!
//! ```
//! use kition_kit::diagnostics::{Diagnostic, Severity, Target};
//! let found = Diagnostic::new("slide.text-overflow", Severity::Warning, "The text does not fit its box.")
//!     .on(Target { slide: Some(2), object_id: Some("shape-7".into()), ..Target::default() });
//! assert_eq!(serde_json::to_value(&found).unwrap()["target"]["slide"], 2);
//! // An id of the type the kit's objects have: an integer stays an integer.
//! let numbered = Target { object_id: Some(7.into()), ..Target::default() };
//! assert_eq!(serde_json::to_value(&numbered).unwrap()["objectId"], 7);
//! // A timeline kit says when, in ticks; an agent reads seconds.
//! let at = Target { object_id: Some("layer:3".into()), time: Some(254_016_000_000), ..Target::default() };
//! assert_eq!(serde_json::to_value(&at).unwrap()["time"], 254_016_000_000_i64);
//! ```

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How much a diagnostic matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The document is broken or will not show as meant (a formula error, a missing picture).
    Error,
    /// Probably not what the author meant (text that overflows its box, a substituted font).
    Warning,
    /// Worth knowing, nothing to fix (an empty placeholder that does not show in the show).
    Info,
}

/// An object's id as the kit's object model gives it (`model.describe`, `inspect`): an integer
/// for a kit whose objects are numbered, else a string. It is written as given, so an agent passes
/// back the same value it read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ObjectRef {
    Integer(i64),
    Text(String),
}

impl ObjectRef {
    /// The id as text: a string as it is, an integer's digits.
    #[must_use]
    pub fn text(&self) -> String {
        self.to_string()
    }

    /// The string id, when the id is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            ObjectRef::Text(text) => Some(text),
            ObjectRef::Integer(_) => None,
        }
    }
}

impl std::fmt::Display for ObjectRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ObjectRef::Integer(number) => write!(f, "{number}"),
            ObjectRef::Text(text) => f.write_str(text),
        }
    }
}

impl From<&str> for ObjectRef {
    fn from(text: &str) -> Self {
        ObjectRef::Text(text.to_owned())
    }
}

impl From<String> for ObjectRef {
    fn from(text: String) -> Self {
        ObjectRef::Text(text)
    }
}

impl From<&String> for ObjectRef {
    fn from(text: &String) -> Self {
        ObjectRef::Text(text.clone())
    }
}

macro_rules! integer_ref {
    ($($t:ty),*) => {$(
        impl From<$t> for ObjectRef {
            fn from(number: $t) -> Self {
                ObjectRef::Integer(i64::from(number))
            }
        }
    )*};
}
integer_ref!(i32, u32, i64);

impl TryFrom<u64> for ObjectRef {
    type Error = std::num::TryFromIntError;
    fn try_from(number: u64) -> Result<Self, Self::Error> {
        i64::try_from(number).map(ObjectRef::Integer)
    }
}

impl PartialEq<str> for ObjectRef {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }
}

impl PartialEq<&str> for ObjectRef {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == Some(*other)
    }
}

impl PartialEq<i64> for ObjectRef {
    fn eq(&self, other: &i64) -> bool {
        matches!(self, ObjectRef::Integer(number) if number == other)
    }
}

/// What a diagnostic is about. Every field is optional; none set means the whole document.
/// Numbers count from 1, as people see them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    /// The object's id in the kit's object model (`model.describe`), when it has one, of the
    /// type the kit's ids have ([`ObjectRef`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_id: Option<ObjectRef>,
    /// A path inside the document: a part (`ppt/slides/slide3.xml`), a layer path, or a field
    /// path from the root (`slides.2.shapes.4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The part it is on by the part's id (`slide:257`, `page:p12`, `sheet:2`), as a kit that
    /// names its parts by id (`agent.partIds`) gives it; such a kit gives no `page` or `slide`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The page, counted from 1, for a kit that names parts by their place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// The slide, counted from 1, for a kit that names parts by their place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<u32>,
    /// The sheet's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// A cell or range in A1 notation (`B7`, `A1:C4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// The time it is at on the composition's or sequence's time, in ticks (`kdm.Tick`, as the kit
    /// stores times): an agent reads it in seconds (Kition converts it, as every time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
}

/// A command that would fix the diagnostic: a hint for the agent, never run by the host on its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    /// An engine command id, as `<prefix>_run` takes it.
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// One thing a kit found in a document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Stable across versions, `<kit>.<name>` in lowercase with hyphens
    /// (`sheet.formula-error`): agents and tests match on it, never on the message.
    pub code: String,
    pub severity: Severity,
    #[serde(default)]
    pub target: Target,
    /// One English sentence for people and models.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

impl Diagnostic {
    /// A diagnostic about the whole document; add a target with [`Diagnostic::on`].
    pub fn new(code: impl Into<String>, severity: Severity, message: impl Into<String>) -> Self {
        Self { code: code.into(), severity, target: Target::default(), message: message.into(), fix: None }
    }

    #[must_use]
    pub fn on(mut self, target: Target) -> Self {
        self.target = target;
        self
    }

    #[must_use]
    pub fn fix(mut self, command: impl Into<String>, params: Option<Value>) -> Self {
        self.fix = Some(Fix { command: command.into(), params });
        self
    }
}

/// The name of the code every kit reports for a stored value its schema does not allow
/// (`slide.invalid-value`, rule A21a): the SDK finds those values itself ([`invalid_values`]), so no kit
/// writes a check for them, nor uses the name for another.
pub const INVALID_VALUE: &str = "invalid-value";

/// The stored values listed one by one ([`invalid_values`]).
pub const INVALID_VALUES_LISTED: usize = 20;

/// Whether `code` is the code of a stored value the schema does not allow, of any kit.
pub fn is_invalid_value(code: &str) -> bool {
    code.rsplit_once('.').is_some_and(|(_, name)| name == INVALID_VALUE)
}

/// The stored values a document's schema does not allow
/// ([`KdmState::invalid_values`](kition_kdm::KdmState::invalid_values)) as diagnostics: a warning for
/// each one listed, on its object at the path of its field, then one for the whole document saying
/// how many more there are.
#[cfg(feature = "session")]
pub fn invalid_values(found: &kition_kdm::InvalidValues) -> Vec<Diagnostic> {
    let code = format!("{}.{INVALID_VALUE}", found.kit.strip_prefix("kit.").unwrap_or(&found.kit));
    let mut out: Vec<Diagnostic> = found
        .listed
        .iter()
        .map(|value| {
            let message = format!(
                "`{}` stores {}, which its schema does not allow ({}): the file keeps the value, but it may be read as absent or as the default.",
                value.path, value.stored, value.reason
            );
            let object_id = serde_json::from_value(value.target.clone()).ok();
            Diagnostic::new(&code, Severity::Warning, message).on(Target { object_id, path: Some(value.path.clone()), ..Target::default() })
        })
        .collect();
    if found.more > 0 {
        let message = format!(
            "{} more stored values are not what the schema allows: the file keeps them, but they may be read as absent or as the default.",
            found.more
        );
        out.push(Diagnostic::new(&code, Severity::Warning, message));
    }
    out
}

/// The diagnostics as the JSON every host answers: `{ "diagnostics": [...] }`, errors first.
pub fn report(diagnostics: &[Diagnostic]) -> Value {
    let mut sorted = diagnostics.to_vec();
    sorted.sort_by_key(|diagnostic| diagnostic.severity);
    serde_json::json!({ "diagnostics": sorted })
}

/// Whether `code` is a well-formed diagnostic code: two or more dot-separated words of lowercase
/// ASCII letters, digits, and inner hyphens.
pub fn valid_code(code: &str) -> bool {
    let words: Vec<&str> = code.split('.').collect();
    words.len() >= 2
        && words.iter().all(|word| {
            !word.is_empty()
                && !word.starts_with('-')
                && !word.ends_with('-')
                && word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// Checks diagnostics against the rules above: a valid code, a message, a fix naming a command,
/// numbers counted from 1.
pub fn check_diagnostics(diagnostics: &[Diagnostic]) -> Result<(), String> {
    for diagnostic in diagnostics {
        let code = &diagnostic.code;
        if !valid_code(code) {
            return Err(format!("diagnostic code `{code}` is not `<kit>.<name>` in lowercase with hyphens"));
        }
        if diagnostic.message.trim().is_empty() {
            return Err(format!("diagnostic `{code}` has no message"));
        }
        if diagnostic.fix.as_ref().is_some_and(|fix| fix.command.trim().is_empty()) {
            return Err(format!("diagnostic `{code}` has a fix without a command"));
        }
        let target = &diagnostic.target;
        if target.page == Some(0) || target.slide == Some(0) {
            return Err(format!("diagnostic `{code}` counts pages or slides from 0; they count from 1"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An object id keeps the type the kit gave it, both ways: an integer is no string.
    #[test]
    fn an_object_id_keeps_its_type() {
        for (id, json) in [(ObjectRef::from(4), serde_json::json!(4)), (ObjectRef::from("shape:4"), serde_json::json!("shape:4"))] {
            let target = Target { object_id: Some(id.clone()), ..Target::default() };
            let written = serde_json::to_value(&target).unwrap();
            assert_eq!(written, serde_json::json!({ "objectId": json }));
            assert_eq!(serde_json::from_value::<Target>(written).unwrap(), target);
        }
        let read: Target = serde_json::from_value(serde_json::json!({ "objectId": 4 })).unwrap();
        assert_eq!(read.object_id, Some(ObjectRef::Integer(4)));
        assert_ne!(read.object_id, Some(ObjectRef::from("4")), "the number 4 is not the string \"4\"");
    }

    #[test]
    fn codes_are_dotted_lowercase_words() {
        for good in ["sheet.formula-error", "slide.text-overflow", "kit.a1.b-2"] {
            assert!(valid_code(good), "{good}");
        }
        for bad in ["overflow", "Slide.overflow", "slide..x", "slide.-x", "slide.x-", "slide.x_y", ""] {
            assert!(!valid_code(bad), "{bad}");
        }
    }

    #[test]
    fn the_report_puts_errors_first_and_omits_empty_fields() {
        let found = [
            Diagnostic::new("slide.empty-placeholder", Severity::Info, "An empty placeholder."),
            Diagnostic::new("slide.missing-media", Severity::Error, "A picture is missing.")
                .on(Target { slide: Some(3), ..Target::default() })
                .fix("shape.delete", Some(serde_json::json!({ "id": "p1" }))),
        ];
        let report = report(&found);
        let first = &report["diagnostics"][0];
        assert_eq!(first["code"], "slide.missing-media");
        assert_eq!(first["severity"], "error");
        assert_eq!(first["target"], serde_json::json!({ "slide": 3 }));
        assert_eq!(first["fix"]["command"], "shape.delete");
        assert_eq!(report["diagnostics"][1]["target"], serde_json::json!({}));
        assert!(report["diagnostics"][1].get("fix").is_none());
    }

    #[cfg(feature = "session")]
    #[test]
    fn a_stored_value_the_schema_does_not_allow_is_a_warning_on_its_object() {
        let value = kition_kdm::InvalidValue {
            target: serde_json::json!("clip:4"),
            path: "speed".into(),
            stored: "\"fast\"".into(),
            reason: "expects a number, not a string".into(),
        };
        let found = invalid_values(&kition_kdm::InvalidValues { kit: "kit.film".into(), listed: vec![value], more: 3 });
        assert!(check_diagnostics(&found).is_ok());
        assert_eq!(
            report(&found),
            serde_json::json!({ "diagnostics": [
                {
                    "code": "film.invalid-value", "severity": "warning", "target": { "objectId": "clip:4", "path": "speed" },
                    "message": "`speed` stores \"fast\", which its schema does not allow (expects a number, not a string): the file keeps the value, but it may be read as absent or as the default."
                },
                {
                    "code": "film.invalid-value", "severity": "warning", "target": {},
                    "message": "3 more stored values are not what the schema allows: the file keeps them, but they may be read as absent or as the default."
                }
            ] })
        );
        assert!(found.iter().all(|diagnostic| is_invalid_value(&diagnostic.code)));
        assert!(!is_invalid_value("film.missing-media") && !is_invalid_value("invalid-value"));
        assert_eq!(invalid_values(&kition_kdm::InvalidValues { kit: "kit.film".into(), ..Default::default() }), []);
    }

    #[test]
    fn diagnostics_round_trip_and_are_checked() {
        let found = Diagnostic::new("sheet.formula-error", Severity::Error, "B2 is #REF!.").on(Target {
            sheet: Some("Sheet1".into()),
            cell: Some("B2".into()),
            ..Target::default()
        });
        let back: Diagnostic = serde_json::from_value(serde_json::to_value(&found).unwrap_or_default()).unwrap_or_else(|_| found.clone());
        assert_eq!(back, found);
        assert!(check_diagnostics(std::slice::from_ref(&found)).is_ok());
        let zero = Diagnostic::new("slide.x", Severity::Info, "x").on(Target { slide: Some(0), ..Target::default() });
        assert!(check_diagnostics(&[zero]).is_err());
        assert!(check_diagnostics(&[Diagnostic::new("slide.x", Severity::Info, " ")]).is_err());
        assert!(check_diagnostics(&[Diagnostic::new("slide.x", Severity::Info, "x").fix("", None)]).is_err());
    }
}
