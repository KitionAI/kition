// Copied from kition-sdk crates/kition-kdm/src/named.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Stored values read by their members' names, never by position.
//!
//! serde's derived `Deserialize` of a struct also takes a JSON array and fills the fields in
//! declaration order, so `[10, 20, 30, 40]` reads as margins `{top: 10, bottom: 20, ...}` whatever
//! order the array was written in, and a value whose members were reordered reads wrong without an
//! error. A kit reading its stored values (its KDM model's readers) puts this on each field whose
//! type is a struct, so such an array is refused with an error that says the value is read by name:
//!
//! ```
//! #[derive(serde::Deserialize)]
//! struct Margins { top: f64, bottom: f64 }
//!
//! #[derive(serde::Deserialize)]
//! struct Page {
//!     #[serde(deserialize_with = "kition_kdm::named::deserialize")]
//!     margins: Margins,
//!     #[serde(default, deserialize_with = "kition_kdm::named::option")]
//!     bleed: Option<Margins>,
//! }
//!
//! let page: Page = serde_json::from_str(r#"{"margins":{"top":1,"bottom":2}}"#).unwrap();
//! assert_eq!(page.margins.bottom, 2.0);
//! assert!(serde_json::from_str::<Page>(r#"{"margins":[1,2]}"#).is_err());
//! ```
//!
//! [`Named`] does the same as a wrapper type (`Vec<Named<Margins>>`), and [`from_value`] for a
//! value read by hand. Each applies to the value it reads: a struct nested inside it takes its own
//! attribute. They read through `serde_json::Value`, so the format is JSON (a kit's `content.json`
//! and its commands' parameters). A file that already holds such an array is then refused where it
//! was read by position: a kit migrates those files first.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Reads `value` as `T` by its members' names: refused when it is an array (serde's derive would
/// read a struct from it by position), saying so; otherwise as `serde_json::from_value` reads it.
pub fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    if let Value::Array(items) = &value {
        return Err(format!(
            "expects an object with named members (`{}`), not an array of {} value{}: a stored value is read by its members' names, never by position",
            type_name::<T>(),
            items.len(),
            if items.len() == 1 { "" } else { "s" }
        ));
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// `#[serde(deserialize_with = "kition_kdm::named::deserialize")]` on a field whose type is a struct:
/// [`from_value`].
pub fn deserialize<'de, D: Deserializer<'de>, T: DeserializeOwned>(deserializer: D) -> Result<T, D::Error> {
    from_value(Value::deserialize(deserializer)?).map_err(D::Error::custom)
}

/// `#[serde(default, deserialize_with = "kition_kdm::named::option")]` on an `Option` of a struct:
/// `null` is `None`, anything else [`from_value`].
pub fn option<'de, D: Deserializer<'de>, T: DeserializeOwned>(deserializer: D) -> Result<Option<T>, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        value => from_value(value).map(Some).map_err(D::Error::custom),
    }
}

/// A `T` read by its members' names ([`from_value`]), written as `T` is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Named<T>(pub T);

impl<T> std::ops::Deref for Named<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Named<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Named<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize(deserializer).map(Named)
    }
}

impl<T: Serialize> Serialize for Named<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// `T`'s name without its module path.
fn type_name<T>() -> &'static str {
    let full = std::any::type_name::<T>();
    let base = full.split('<').next().unwrap_or(full);
    base.rsplit("::").next().unwrap_or(base)
}
