// Copied from kition-sdk crates/kition-kdm/tests/named.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `kition_kdm::named`: a struct read by its members' names refuses a JSON array, which serde's
//! derive would read by position.
use kition_kdm::named::{self, Named};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize, PartialEq)]
struct Margins {
    top: f64,
    bottom: f64,
    inside: f64,
    outside: f64,
}

#[derive(Debug, Deserialize)]
struct Page {
    #[serde(deserialize_with = "named::deserialize")]
    margins: Margins,
    #[serde(default, deserialize_with = "named::option")]
    bleed: Option<Margins>,
}

#[derive(Debug, Deserialize)]
struct Positional {
    margins: Margins,
}

const MARGINS: Margins = Margins { top: 10.0, bottom: 20.0, inside: 30.0, outside: 40.0 };

#[test]
fn serdes_derive_reads_an_array_by_position() {
    // The reason for the helper: the derive takes the array and fills the fields in order.
    let page: Positional = serde_json::from_value(json!({"margins":[10,20,30,40]})).unwrap();
    assert_eq!(page.margins, MARGINS);
}

#[test]
fn a_field_read_by_name_refuses_an_array() {
    let error = serde_json::from_value::<Page>(json!({"margins":[10,20,30,40]})).unwrap_err().to_string();
    assert!(error.contains("expects an object with named members (`Margins`), not an array of 4 values"), "{error}");
    let page: Page = serde_json::from_value(json!({"margins":{"top":10,"bottom":20,"inside":30,"outside":40}})).unwrap();
    assert_eq!(page.margins, MARGINS);
    assert_eq!(page.bleed, None);
}

#[test]
fn an_optional_field_read_by_name_takes_null_and_refuses_an_array() {
    let page: Page = serde_json::from_value(json!({"margins":{"top":10,"bottom":20,"inside":30,"outside":40},"bleed":null})).unwrap();
    assert_eq!(page.bleed, None);
    let error =
        serde_json::from_value::<Page>(json!({"margins":{"top":10,"bottom":20,"inside":30,"outside":40},"bleed":[1,2,3,4]})).unwrap_err().to_string();
    assert!(error.contains("not an array"), "{error}");
}

#[test]
fn the_wrapper_and_from_value_read_by_name() {
    let list: Vec<Named<Margins>> = serde_json::from_value(json!([{"top":10,"bottom":20,"inside":30,"outside":40}])).unwrap();
    assert_eq!(*list[0], MARGINS);
    assert!(serde_json::from_value::<Vec<Named<Margins>>>(json!([[10, 20, 30, 40]])).is_err());
    assert!(named::from_value::<Margins>(json!([10, 20, 30, 40])).is_err());
    assert_eq!(named::from_value::<Margins>(json!({"top":10,"bottom":20,"inside":30,"outside":40})), Ok(MARGINS));
    assert_eq!(serde_json::to_value(Named(json!({"a":1}))).unwrap(), json!({"a":1}));
}
