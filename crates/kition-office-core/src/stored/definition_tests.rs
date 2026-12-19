// Copied from kition-sdk crates/kition-office-core/src/stored/definition_tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The shared types' definitions (`definitions.rs`, `KitModel` M31) against the types' serde,
//! which stays the authority: every exact JSON example of this module's tests conforms to its
//! type's definition ([`conforms`], called by each test file's `same`), a value the type refuses
//! fails validation where a definition can state the rule, and `schemas/shared-types.json` is the
//! document the definitions make.

use std::any::type_name;
use std::sync::OnceLock;

use kition_kdm::conformance::{SharedTypes, shared_types_document};
use serde::de::DeserializeOwned;
use serde_json::Value;

use kition_kdm::color::Color;

use super::*;

/// Where the definitions are published, from the repository's root.
const PUBLISHED: &str = "schemas/shared-types.json";

/// The definitions, with the KDM's own.
fn shared() -> &'static SharedTypes {
    static SHARED: OnceLock<SharedTypes> = OnceLock::new();
    SHARED.get_or_init(|| SharedTypes::parse(&shared_types_document(shared_type_definitions())).unwrap())
}

/// The definition each stored type has, by the type's Rust name.
const DEFINED: &[(&str, &str)] = &[
    ("Color", "kdm.Color"),
    ("Fill", "office.Fill"),
    ("Gradient", "office.Gradient"),
    ("PatternFill", "office.Fill.Pattern"),
    ("PictureFill", "office.Picture"),
    ("PictureMode", "office.Picture.Mode"),
    ("PictureAdjust", "office.Picture.Adjust"),
    ("KeptRel", "office.Picture.KeptRel"),
    ("Line", "office.Stroke"),
    ("LineEnd", "office.Stroke.End"),
    ("Dash", "office.Stroke.Dash"),
    ("Effects", "office.Effects"),
    ("Shadow", "office.Shadow"),
    ("Glow", "office.Glow"),
    ("Reflection", "office.Reflection"),
    ("Theme", "office.Theme"),
    ("ColorScheme", "office.Theme.ColorScheme"),
    ("FontScheme", "office.Theme.FontScheme"),
    ("FontSet", "office.Theme.FontSet"),
    ("FormatScheme", "office.Theme.FormatScheme"),
    ("ColorMap", "office.ColorMap"),
    ("ShapeStyle", "office.ShapeStyle"),
    ("StyleRef", "office.ShapeStyle.Ref"),
    ("FontRef", "office.ShapeStyle.FontRef"),
    ("Xfrm", "office.Frame"),
    ("Geom", "office.Geometry"),
    ("CustomPath", "office.Geometry.Path"),
    ("DocProps", "office.DocProps"),
    ("TextBody", "office.TextBody"),
    ("Paragraph", "office.Paragraph"),
    ("ParaProps", "office.Paragraph.Props"),
    ("Run", "office.Run"),
    ("RunProps", "office.Run.Marks"),
    ("Hyperlink", "office.Hyperlink"),
    ("Spacing", "office.Paragraph.Spacing"),
    ("Bullet", "office.Paragraph.Bullet"),
    ("TabStop", "office.Paragraph.Tab"),
    ("ListStyle", "office.TextBody.ListStyle"),
    ("LevelStyle", "office.TextBody.Level"),
    ("Warp", "office.TextBody.Warp"),
    ("Chart", "office.Chart"),
    ("ChartKind", "office.Chart.Kind"),
    ("Series", "office.Chart.Series"),
    ("Axis", "office.Chart.Axis"),
    ("CellRef", "office.Chart.CellRef"),
    ("NumberData", "office.Chart.Numbers"),
    ("ChartText", "office.Chart.Text"),
    ("ManualLayout", "office.Chart.Layout"),
    ("ElementFormat", "office.Chart.ElementFormat"),
    ("Area", "office.Chart.Area"),
    ("LabelFormat", "office.Chart.LabelFormat"),
    ("DataLabels", "office.Chart.DataLabels"),
    ("PointLabels", "office.Chart.PointLabels"),
    ("Trendline", "office.Chart.Trendline"),
    ("ErrorBars", "office.Chart.ErrorBars"),
    ("DataPoint", "office.Chart.DataPoint"),
    ("UpDownBars", "office.Chart.UpDownBars"),
    ("DataTable", "office.Chart.DataTable"),
    ("View3d", "office.Chart.View3D"),
    ("ChartKept", "office.Chart.Kept"),
    ("InkStroke", "office.InkStroke"),
    ("Math", "office.Math"),
    ("MNode", "office.Math.Node"),
];

/// The definition of the stored type `T`.
fn definition_of<T>() -> &'static str {
    let full = type_name::<T>();
    let short = full.rsplit("::").next().unwrap_or(full);
    DEFINED.iter().find(|(rust, _)| *rust == short).map(|(_, name)| *name).unwrap_or_else(|| panic!("no shared type definition for {full}"))
}

/// `json`, a value of the stored type `T`, conforms to `T`'s definition.
#[track_caller]
pub(super) fn conforms<T>(json: &str) {
    let name = definition_of::<T>();
    let value: Value = serde_json::from_str(json).unwrap();
    let violations = shared().check_type(name, &value);
    assert!(violations.is_empty(), "{json} as {name}: {violations:?}");
}

/// `json` is refused by `T`'s serde and by `T`'s definition.
#[track_caller]
fn refused<T: DeserializeOwned>(json: &str) {
    assert!(serde_json::from_str::<T>(json).is_err(), "serde reads {json}");
    let value: Value = serde_json::from_str(json).unwrap();
    assert!(!shared().check_type(definition_of::<T>(), &value).is_empty(), "the definition admits {json}");
}

#[test]
fn every_shared_type_is_defined_and_well_formed() {
    let shared = shared();
    assert!(shared.missing().is_empty(), "not defined: {:?}", shared.missing());
    for (_, name) in DEFINED {
        assert!(shared.get(name).is_some(), "{name}");
    }
    // Every part a definition names is defined (`SharedTypes::new` refuses one that is not), and
    // every name is a shared type or a part of one, which a kit's schema may name.
    for name in shared.types().keys() {
        assert!(kition_kdm::is_shared_type_name(name), "{name}");
    }
}

#[test]
fn the_published_shared_types_are_the_definitions() {
    let path = format!("{}/../../{PUBLISHED}", env!("CARGO_MANIFEST_DIR"));
    let document = shared_types_document(shared_type_definitions());
    let published = std::fs::read_to_string(&path).unwrap_or_default();
    if published != document {
        // The document as it should be, for the person who regenerates it.
        let actual = format!("{}/../../target/shared-types.json", env!("CARGO_MANIFEST_DIR"));
        let _ = std::fs::write(&actual, &document);
        panic!(
            "{PUBLISHED} is out of date (the definitions are in {actual}): run `cargo run -p kition-office-core --example shared-types > {PUBLISHED}`"
        );
    }
    assert_eq!(SharedTypes::published().unwrap(), *shared());
}

#[test]
fn values_the_types_refuse_fail_their_definitions() {
    for bad in [
        r##"{"rgb":"#000000","theme":"accent1"}"##,
        r#"{"system":"window"}"#,
        r##"{"rgb":"#000000","last":"#000000"}"##,
        r#"{}"#,
        r#"{"theme":"accent9"}"#,
        r#"{"auto":false}"#,
        r#"{"auto":true,"alpha":0.5}"#,
        r#"{"auto":true,"mods":[{"kind":"luminanceMultiply","amount":0.5}]}"#,
        r##"{"auto":true,"rgb":"#000000"}"##,
        r#"{"theme":"dk1"}"#,
        r#"{"theme":"lt1"}"#,
        r#"{"theme":"phClr"}"#,
        r#"{"preset":"red","theme":"accent1"}"#,
        r#"{"cmyk":[0,0,0,2]}"#,
        r#"{"rgbFloat":[1,0]}"#,
        r#"{"rgbFloat":[1,"0",0]}"#,
        r##"{"rgbFloat":[1,0,0],"rgb":"#FF0000"}"##,
        r#"{"spot":"Ink"}"#,
        r#"{"index":0}"#,
        r#"{"byLayer":true,"alpha":0.5}"#,
        r#"null"#,
        r##"{"rgb":"#000000","alpha":1.5}"##,
        r##"{"rgb":"#000000","alpha":-0.1}"##,
        r##"{"rgb":"#000000","alpha":"0.5"}"##,
        r#"{"auto":true,"alpha":1.0}"#,
        r##"{"rgb":"#000000","alpha":0.5,"mods":[{"kind":"opacity","amount":0.4}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"tint","amount":1.5}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"luminanceMultiply","amount":-0.5}]}"##,
        r##"{"rgb":"#000000","mods":[["lighten",0.5]]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"luminanceMultiply","amount":75000}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"hueOffset","amount":-1800000}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"complement","amount":0}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"shade"}]}"##,
        r##"{"rgb":"#000000","mods":[{"op":"lumMod","val":0.5}]}"##,
        r#"{"rgb":"red"}"#,
    ] {
        refused::<Color>(bad);
    }
    for bad in
        [r#"{}"#, r#"{"none":false}"#, r##"{"none":true,"color":{"rgb":"#000000"}}"##, r#"{"kind":"picture"}"#, r#""none""#, r#"{"color":null}"#]
    {
        refused::<Fill>(bad);
    }
    for bad in [
        r##"{"none":true,"color":{"rgb":"#000000"}}"##,
        r##"{"fill":{"color":{"rgb":"#000000"}}}"##,
        r#"{"fill":{"none":true}}"#,
        r#"{"dash":"wavy"}"#,
        r#"{"cap":"rnd"}"#,
        r#"{"dash":"sysDot"}"#,
        r#"{"dash":"lgDash"}"#,
        r#"{"penAlign":"ctr"}"#,
        r#"{"head":{"kind":"arrow","width":"lg"}}"#,
    ] {
        refused::<Line>(bad);
    }
    for bad in [
        r#"{"dark1":"light1"}"#,
        r#"{"placeholder":"light1"}"#,
        r#"{"background1":"accent9"}"#,
        r#"{"background1":null}"#,
        r#"{"bg1":"dk1"}"#,
        r#"{"background1":"dk1"}"#,
    ] {
        refused::<ColorMap>(bad);
    }
    for bad in [
        r#"{"custom":{"x":null}}"#,
        r#"{"custom":{"x":[1]}}"#,
        r#"{"custom":{"x":{"date":1}}}"#,
        r#"{"custom":{"x":{"date":"d","kind":"filetime"}}}"#,
    ] {
        refused::<DocProps>(bad);
    }
    refused::<PictureMode>(r#"{"kind":"Tile"}"#);
    for bad in [
        r#"{"series":[{"lineWidth":1.0,"stroke":{"width":2.0}}]}"#,
        r#"{"series":[{"stroke":{"width":2.0}}]}"#,
        r##"{"series":[{"fill":{"color":{"rgb":"#000000"}}}]}"##,
        r##"{"series":[{"color":{"rgb":"#000000"},"fill":{"none":true}}]}"##,
        r#"{"series":[{"values":{"ref":"A1:A3","cached":[1]}}]}"#,
        r#"{"series":[{"values":["a"]}]}"#,
        r#"{"series":[{"name":3}]}"#,
        r#"{"labels":{"position":"middle"}}"#,
        r#"{"labels":{"position":"outEnd"}}"#,
        r#"{"legend":"b"}"#,
        r#"{"kind":"columnClustered"}"#,
        r#"{"kind":"stackedColumn"}"#,
        r#"{"dataLabels":true}"#,
        r#"{"axes":[{"id":1,"position":"b"}]}"#,
        r#"{"axes":[{"id":1,"majorTick":"outside"}]}"#,
        r#"{"axes":[{"id":1,"crossBetween":"midCat"}]}"#,
        r#"{"series":[{"errorBars":{"kind":"fixedValue","direction":"both ways"}}]}"#,
        r#"{"series":[{"errorBars":{"kind":"stdDev"}}]}"#,
        r#"{"series":[{"trendline":{"kind":"poly"}}]}"#,
        r#"{"series":[{"marker":"heart"}]}"#,
        r#"{"splitType":"pos"}"#,
    ] {
        refused::<Chart>(bad);
    }
    for bad in [
        r#"{"underline":true}"#,
        r#"{"underline":false}"#,
        r#"{"underline":"dbl"}"#,
        r#"{"underline":"wavy double"}"#,
        r#"{"themeFont":"+mj-lt"}"#,
        r##"{"color":{"rgb":"#000000"},"fill":{"none":true}}"##,
        r##"{"fill":{"color":{"rgb":"#000000"}}}"##,
        r#"{"strikethrough":true}"#,
        r#"{"caps":"smallCaps"}"#,
        r#"{"link":{"url":"https://kition.ai"}}"#,
    ] {
        refused::<RunProps>(bad);
    }
    for bad in
        [r#"{"text":"x","field":"slidenum"}"#, r#"{"text":"x","kind":"field"}"#, r#"{"text":"x","kind":"math"}"#, r#"{"text":"x","kind":"picture"}"#]
    {
        refused::<Run>(bad);
    }
    for bad in [
        r#"{"paragraphs":[],"fontScale":0.9}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"none","fontScale":0.9}}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"resize","lineSpacingReduction":0.1}}"#,
        r#"{"paragraphs":[],"autofit":"shrink"}"#,
        r#"{"paragraphs":[],"autofit":{}}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shrink","fontScale":0}}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shrink","fontScale":1.5}}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shrink","lineSpacingReduction":-0.1}}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shrink","lineReduction":0.1}}"#,
        r#"{"paragraphs":[],"insets":{"inside":2}}"#,
        r#"{"paragraphs":[],"verticalAlign":"ctr"}"#,
        r#"{"paragraphs":[],"verticalAlign":"middle"}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shape"}}"#,
        r#"{"paragraphs":[],"listStyle":{"levels":{"10":{}}}}"#,
        r#"{"paragraphs":[{"lineSpacing":{"kind":"pct","v":1.0},"runs":[]}]}"#,
        r#"{"paragraphs":[{"lineSpacing":{"atLeast":"14"},"runs":[]}]}"#,
        r#"{"paragraphs":[{"lineSpacing":{"atLeast":14,"points":14},"runs":[]}]}"#,
    ] {
        refused::<TextBody>(bad);
    }
    for bad in [r##"{"accent1":"#102030"}"##, r##"{"dark1":{"rgb":"#000000","theme":"accent1"}}"##] {
        refused::<ColorScheme>(bad);
    }
}

/// The rules a definition cannot state, which only the types' serde enforces: they are listed
/// here so that a change to the description language that can state one shows up.
#[test]
fn rules_the_definitions_do_not_state() {
    for (bad, rule) in [
        (r##"{"rgb":"#000000","mods":[{"kind":"hue","amount":360.0}]}"##, "`hue` excludes 360: limits are inclusive"),
        (r#"{"fontFamily":"Arial","themeFont":"major"}"#, "a font family or a theme font, not both"),
        (r#"{"fontFamily":"+mj-lt"}"#, "a theme font is `themeFont`, never a font family's code"),
        (r#"{"paragraphs":[],"insets":{}}"#, "insets with no side set are left out"),
        (r#"{"paragraphs":[{"spaceBefore":{"atLeast":6},"runs":[]}]}"#, "a space before a paragraph is not `{atLeast}`"),
    ] {
        let value: Value = serde_json::from_str(bad).unwrap();
        let (refused_by_serde, name) = match value.get("paragraphs") {
            Some(_) => (serde_json::from_str::<TextBody>(bad).is_err(), "office.TextBody"),
            None if value.get("rgb").is_some() => (serde_json::from_str::<Color>(bad).is_err(), "kdm.Color"),
            None => (serde_json::from_str::<RunProps>(bad).is_err(), "office.Run.Marks"),
        };
        assert!(refused_by_serde, "{bad}");
        assert!(shared().check_type(name, &value).is_empty(), "{rule}: the definition now states it; move {bad} to the refused values");
    }
}

/// A kit's member beside a shared type is described beside its `type`, and a member nobody
/// describes is reported with its path.
#[test]
fn a_shared_type_with_a_kits_members_and_the_paths_of_violations() {
    let asset = kition_kdm::NumberLimits {
        value_type: Some("kdm.AssetRef".into()),
        members: serde_json::from_value(serde_json::json!({ "width": { "kind": "integer", "unit": "px", "optional": true } })).unwrap(),
        ..Default::default()
    };
    let hash = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    let picture = serde_json::json!({ "asset": format!("kition-asset:{hash}"), "mime": "image/png", "width": 640 });
    assert!(shared().check(&asset, &picture).is_empty());
    let wrong = serde_json::json!({ "asset": hash, "mime": "", "height": 480 });
    let found = shared().check(&asset, &wrong);
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["asset", "height", "mime"], "{found:?}");
    let fill = serde_json::json!({ "gradient": { "stops": [{ "position": "0", "color": { "rgb": "#FFFFFF" } }], "angle": 90.0 } });
    let found = shared().check_type("office.Fill", &fill);
    assert_eq!(found, [("gradient.stops[0].position".to_owned(), "expects a number, not a string".to_owned())]);
}
