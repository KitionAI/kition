// Copied from kition-sdk crates/kition-office-core/src/stored/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The stored format's specification: each value below is written as the JSON written out by
//! hand next to it (`KitDrawing`'s description where it names a member, rules N1 to N3
//! elsewhere; `docs/platform/office-types.md`), and that JSON reads back as the same value.

use std::collections::BTreeMap;
use std::fmt::Debug;

use serde::Serialize;
use serde::de::DeserializeOwned;

use kition_kdm::color::{Color, ColorMod, Rgb, SchemeSlot};

use super::*;
use crate::model;
use crate::preset::FillMode;

/// `value` is written as exactly `json`, and `json` reads back as `value`.
#[track_caller]
fn same<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T, json: &str) {
    let written = serde_json::to_string(value).unwrap();
    assert_eq!(written, json);
    // KitModel M31: the example conforms to its type's definition (definition_tests.rs).
    super::definition_tests::conforms::<T>(json);
    assert!(!written.contains("null"), "N2: no null in {written}");
    let read: T = serde_json::from_str(json).unwrap();
    assert_eq!(&read, value);
}

/// What `drawing.describe` writes of `described` reads as the stored type `S` and is written
/// back unchanged: the same members and values. Key order is not compared (the description
/// writes some objects with sorted keys; in a file the KDM sorts every object's keys, C4).
#[track_caller]
fn described_reads_as_stored<D: Serialize, S: Serialize + DeserializeOwned>(described: &D) {
    let json = serde_json::to_string(described).unwrap();
    let stored: S = serde_json::from_str(&json).unwrap();
    let back = serde_json::to_string(&stored).unwrap();
    super::definition_tests::conforms::<S>(&back);
    assert!(!back.contains("null"), "N2: no null in {back}");
    let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    assert_eq!(read(&back), read(&json), "{back} is not {json}");
}

#[test]
fn t1_colors() {
    same(&Color::rgb(Rgb(0x15, 0x60, 0x82)), r##"{"rgb":"#156082"}"##);
    same(
        &Color::theme(SchemeSlot::Accent1).with(ColorMod::LumMod(75_000)).with(ColorMod::LumOff(25_000)),
        r#"{"theme":"accent1","mods":[{"kind":"luminanceMultiply","amount":0.75},{"kind":"luminanceOffset","amount":0.25}]}"#,
    );
    same(
        &Color::theme(SchemeSlot::Accent1).with_alpha(0.5).with(ColorMod::LumMod(75_000)),
        r#"{"theme":"accent1","alpha":0.5,"mods":[{"kind":"luminanceMultiply","amount":0.75}]}"#,
    );
    same(&Color::theme(SchemeSlot::FollowedHyperlink), r#"{"theme":"followedHyperlink"}"#);
    same(&Color::theme(SchemeSlot::Placeholder), r#"{"theme":"placeholder"}"#);
    same(&Color::preset("red"), r#"{"preset":"red"}"#);
    same(&Color::system("windowText", Rgb(0, 0, 0)), r##"{"system":"windowText","last":"#000000"}"##);
    // A floating-point colour: values outside 0 to 1 are kept.
    same(&Color::rgb_float(1.5, 0.25, -0.125), r#"{"rgbFloat":[1.5,0.25,-0.125]}"#);
    // The automatic colour: alone, no opacity, no transforms.
    same(&Color::auto(), r#"{"auto":true}"#);
    assert!(Color::auto().is_auto() && !Color::rgb(Rgb(0, 0, 0)).is_auto());
    assert_eq!(serde_json::to_string(&Color::auto().with_alpha(0.5).with(ColorMod::LumMod(75_000))).unwrap(), r#"{"auto":true}"#);
    same(
        &Color::rgb(Rgb(0xFF, 0, 0)).with(ColorMod::Comp).with(ColorMod::HueOff(-1_800_000)),
        r##"{"rgb":"#FF0000","mods":[{"kind":"complement"},{"kind":"hueOffset","amount":-30.0}]}"##,
    );
    assert_eq!(Color::rgb(Rgb(0, 0, 0)).with_alpha(0.4).opacity(), 0.4);
    assert_eq!(Color::rgb(Rgb(0, 0, 0)).opacity(), 1.0);
    // DR-S2: amounts are fractions; a multiplier may exceed 1 (a theme's `satMod` of 350%).
    same(
        &Color::theme(SchemeSlot::Placeholder).with(ColorMod::SatMod(350_000)),
        r#"{"theme":"placeholder","mods":[{"kind":"saturationMultiply","amount":3.5}]}"#,
    );
    // DR-S3: an opaque colour has no `alpha`; one written as 1 reads as none.
    same(&Color::rgb(Rgb(0, 0, 0)).with_alpha(1.0), r##"{"rgb":"#000000"}"##);
    assert_eq!(serde_json::from_str::<Color>(r##"{"rgb":"#000000","alpha":1.0}"##).unwrap(), Color::rgb(Rgb(0, 0, 0)));
}

#[test]
fn t1_a_colour_has_exactly_one_base_and_one_opacity() {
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
        r#"{"theme":"phClr"}"#,
        r#"null"#,
        r##"{"rgb":"#000000","alpha":1.5}"##,
        r##"{"rgb":"#000000","alpha":2.0}"##,
        r##"{"rgb":"#000000","alpha":-0.1}"##,
        r##"{"rgb":"#000000","alpha":"0.5"}"##,
        r#"{"auto":true,"alpha":1.0}"#,
        r##"{"rgb":"#000000","alpha":0.5,"mods":[{"kind":"opacity","amount":0.4}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"tint","amount":1.5}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"luminanceMultiply","amount":-0.5}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"hue","amount":360.0}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"opacity","amount":0.5}]}"##,
        r##"{"rgb":"#000000","mods":[["lighten",0.5]]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"luminanceMultiply","amount":75000}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"luminanceOffset","amount":1.5}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"hueOffset","amount":-1800000}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"complement","amount":0}]}"##,
        r##"{"rgb":"#000000","mods":[{"kind":"shade"}]}"##,
        r##"{"rgb":"#000000","mods":[{"op":"lumMod","val":0.5}]}"##,
    ] {
        assert!(serde_json::from_str::<Color>(bad).is_err(), "{bad}");
    }
    for slot in SchemeSlot::ALL {
        assert_eq!(SchemeSlot::parse(slot.name()), Some(slot));
        assert_eq!(serde_json::to_string(&slot).unwrap(), format!("\"{}\"", slot.name()));
    }
}

fn two_stops() -> Vec<GradientStop> {
    vec![GradientStop { pos: 0.0, color: Color::rgb(Rgb(0xFF, 0xFF, 0xFF)) }, GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Accent1) }]
}

#[test]
fn t2_fills() {
    same(&Fill::None, r#"{"none":true}"#);
    same(&Fill::Group, r#"{"group":true}"#);
    same(&Fill::Background, r#"{"background":true}"#);
    same(&Fill::Solid(Color::theme(SchemeSlot::Accent2)), r#"{"color":{"theme":"accent2"}}"#);
    same(
        &Fill::Gradient(Gradient::linear(two_stops(), 90.0)),
        r##"{"gradient":{"stops":[{"position":0.0,"color":{"rgb":"#FFFFFF"}},{"position":1.0,"color":{"theme":"accent1"}}],"angle":90.0}}"##,
    );
    same(
        &Fill::Gradient(Gradient::along(two_stops(), GradientPath::Rectangle)),
        r##"{"gradient":{"stops":[{"position":0.0,"color":{"rgb":"#FFFFFF"}},{"position":1.0,"color":{"theme":"accent1"}}],"angle":0.0,"path":"rectangle"}}"##,
    );
    same(
        &Fill::Gradient(Gradient {
            focus: [0.0, 0.0, 1.0, 1.0],
            tile_rect: Some([0.0, 0.0, -0.5, 0.0]),
            rotate_with_shape: false,
            ..Gradient::along(two_stops(), GradientPath::Circle)
        }),
        r##"{"gradient":{"stops":[{"position":0.0,"color":{"rgb":"#FFFFFF"}},{"position":1.0,"color":{"theme":"accent1"}}],"angle":0.0,"path":"circle","focus":{"right":1.0,"bottom":1.0},"tileRect":{"right":-0.5},"rotateWithShape":false}}"##,
    );
    same(&Fill::Gradient(Gradient { scaled: true, ..Gradient::linear(Vec::new(), 45.0) }), r#"{"gradient":{"stops":[],"angle":45.0,"scaled":true}}"#);
    same(
        &Fill::Pattern(PatternFill {
            preset: "darkDownwardDiagonal".into(),
            fg: Color::theme(SchemeSlot::Accent1),
            bg: Color::rgb(Rgb(0xFF, 0xFF, 0xFF)),
        }),
        r##"{"pattern":{"preset":"darkDownwardDiagonal","fg":{"theme":"accent1"},"bg":{"rgb":"#FFFFFF"}}}"##,
    );
    for bad in [r#"{}"#, r#"{"none":false}"#, r##"{"none":true,"color":{"rgb":"#000000"}}"##, r#"{"kind":"picture"}"#, r#""none""#] {
        assert!(serde_json::from_str::<Fill>(bad).is_err(), "{bad}");
    }
}

#[test]
fn t2_t8_picture_fills() {
    same(&Fill::Picture(Box::new(PictureFill::new("7"))), r#"{"picture":{"media":"7"}}"#);
    let full = PictureFill {
        media: "7".into(),
        crop: [0.1, 0.0, 0.1, 0.0],
        mode: PictureMode::Tile { tx: 0.0, ty: 0.0, sx: 0.5, sy: 0.5, flip: TileFlip::Both, align: RectAlign::Center },
        adjust: PictureAdjust { brightness: 0.2, contrast: -0.1, grayscale: true, opacity: 0.5, ..Default::default() },
        rotate_with_shape: false,
        ext: Some("<a:extLst/>".into()),
        ext_rels: vec![KeptRel {
            id: "rId3".into(),
            rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image".into(),
            media: "8".into(),
            rels: Vec::new(),
        }],
    };
    same(
        &Fill::Picture(Box::new(full)),
        r#"{"picture":{"media":"7","crop":{"left":0.1,"right":0.1},"mode":{"kind":"tile","scaleX":0.5,"scaleY":0.5,"flip":"both","align":"center"},"adjust":{"brightness":0.2,"contrast":-0.1,"grayscale":true,"opacity":0.5},"rotateWithShape":false,"ext":"<a:extLst/>","extRels":[{"id":"rId3","relationshipType":"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image","media":"8"}]}}"#,
    );
}

/// vocab-1218: a kept relationship's type is written as the word, `relationshipType`; the
/// abbreviated member is refused.
#[test]
fn a_kept_relationship_writes_its_type_as_a_word() {
    let rel = KeptRel {
        id: "rId3".into(),
        rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image".into(),
        media: "8".into(),
        rels: Vec::new(),
    };
    same(&rel, r#"{"id":"rId3","relationshipType":"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image","media":"8"}"#);
    assert!(serde_json::from_str::<KeptRel>(r#"{"id":"rId3","relType":"x","media":"8"}"#).is_err());
}

#[test]
fn t3_lines() {
    same(&Line::default(), "{}");
    same(&Line::none(), r#"{"none":true}"#);
    same(
        &Line::solid(Color::theme(SchemeSlot::Accent1).with(ColorMod::Shade(50_000)), 1.5),
        r#"{"color":{"theme":"accent1","mods":[{"kind":"shade","amount":0.5}]},"width":1.5}"#,
    );
    same(
        &Line {
            fill: Some(Fill::Gradient(Gradient::linear(Vec::new(), 0.0))),
            width: Some(0.75),
            dash: Some(Dash::Preset(DashPreset::ShortDot)),
            cap: Some(LineCap::Round),
            join: Some(LineJoin::Miter),
            compound: Some(Compound::Double),
            head: Some(LineEnd { kind: LineEndKind::Triangle, width: LineEndSize::Large, length: LineEndSize::Medium }),
            tail: Some(LineEnd { kind: LineEndKind::Oval, width: LineEndSize::Small, length: LineEndSize::Small }),
            pen_align: Some(PenAlign::Inside),
            miter_limit: Some(8.0),
        },
        r#"{"fill":{"gradient":{"stops":[],"angle":0.0}},"width":0.75,"dash":"shortDot","cap":"round","join":"miter","compound":"double","head":{"kind":"triangle","width":"large"},"tail":{"kind":"oval","width":"small","length":"small"},"penAlign":"inside","miterLimit":8.0}"#,
    );
    same(
        &Line { dash: Some(Dash::Custom(vec![[4.0, 3.0], [1.0, 3.0]])), ..Default::default() },
        r#"{"dash":[{"dash":4.0,"space":3.0},{"dash":1.0,"space":3.0}]}"#,
    );
    for bad in [
        r##"{"none":true,"color":{"rgb":"#000000"}}"##,
        r##"{"fill":{"color":{"rgb":"#000000"}}}"##,
        r#"{"fill":{"none":true}}"#,
        r#"{"dash":"wavy"}"#,
        r#"{"cap":"rnd"}"#,
    ] {
        assert!(serde_json::from_str::<Line>(bad).is_err(), "{bad}");
    }
    assert_eq!(Dash::Preset(DashPreset::DashDot).pattern(), vec![4.0, 3.0, 1.0, 3.0]);
    for d in DashPreset::ALL {
        assert_eq!(DashPreset::parse(d.name()), Some(d));
        assert_eq!(serde_json::to_string(&d).unwrap(), format!("\"{}\"", d.name()));
    }
    let mut child = Line { width: Some(2.0), ..Default::default() };
    child.inherit(&Line::solid(Color::theme(SchemeSlot::Text1), 1.0));
    assert_eq!(child, Line::solid(Color::theme(SchemeSlot::Text1), 2.0));
}

#[test]
fn t4_effects() {
    same(&Effects::default(), "{}");
    let black = Color::rgb(Rgb(0, 0, 0));
    let effects = Effects {
        shadow: Some(Shadow { blur: 6.0, distance: 3.0, angle: 90.0, rotate_with_shape: false, ..Shadow::new(black.clone().with_alpha(0.4)) }),
        inner_shadow: Some(Shadow { blur: 2.0, ..Shadow::new(black.clone()) }),
        glow: Some(Glow { color: Color::theme(SchemeSlot::Accent1).with_alpha(0.6), size: 5.0 }),
        soft_edge: Some(2.5),
        reflection: Some(Reflection { end_pos: 0.5, distance: 1.0, ..Default::default() }),
        bevel: Some("circle".into()),
        raw3d: None,
    };
    same(
        &effects,
        r##"{"shadow":{"color":{"rgb":"#000000","alpha":0.4},"blur":6.0,"distance":3.0,"angle":90.0,"rotateWithShape":false},"innerShadow":{"color":{"rgb":"#000000"},"blur":2.0,"distance":0.0,"angle":0.0},"glow":{"color":{"theme":"accent1","alpha":0.6},"size":5.0},"softEdge":2.5,"reflection":{"endPosition":0.5,"distance":1.0},"bevel":"circle"}"##,
    );
    same(
        &Shadow { distance: 2.0, angle: 45.0, sy: 0.23, kx: -20.0, align: Some(RectAlign::BottomLeft), ..Shadow::new(black) },
        r##"{"color":{"rgb":"#000000"},"blur":0.0,"distance":2.0,"angle":45.0,"scaleY":0.23,"skewX":-20.0,"align":"bottomLeft"}"##,
    );
    same(&Reflection::default(), "{}");
    same(
        &Reflection {
            blur: 0.5,
            start_alpha: 0.6,
            start_pos: 0.1,
            end_alpha: 0.2,
            end_pos: 0.9,
            distance: 4.0,
            sx: 0.5,
            sy: -0.5,
            angle: 0.0,
            fade_angle: 270.0,
            kx: 10.0,
            ky: -10.0,
            align: RectAlign::TopLeft,
            rotate_with_shape: true,
        },
        r#"{"blur":0.5,"startOpacity":0.6,"startPosition":0.1,"endOpacity":0.2,"endPosition":0.9,"distance":4.0,"scaleX":0.5,"scaleY":-0.5,"angle":0.0,"fadeAngle":270.0,"skewX":10.0,"skewY":-10.0,"align":"topLeft","rotateWithShape":true}"#,
    );
    same(&Effects { raw3d: Some("<a:sp3d/>".into()), ..Default::default() }, r#"{"raw3d":"<a:sp3d/>"}"#);
}

#[test]
fn t5_themes() {
    let ph = || Color::theme(SchemeSlot::Placeholder);
    let theme = Theme {
        name: "Kition".into(),
        colors: ColorScheme { name: "Kition".into(), dark1: Color::system("windowText", Rgb(0, 0, 0)), ..Default::default() },
        fonts: FontScheme {
            name: "Kition".into(),
            major: FontSet { latin: "Inter".into(), east_asian: "Noto Sans SC".into(), ..Default::default() },
            minor: FontSet {
                latin: "Inter".into(),
                scripts: vec![ScriptFont { script: "Arab".into(), font_family: "Noto Naskh Arabic".into() }],
                ..Default::default()
            },
        },
        format: FormatScheme {
            name: String::new(),
            fills: vec![Fill::Solid(ph())],
            lines: vec![Line::solid(ph(), 0.75)],
            effects: vec![Effects::default()],
            bg_fills: Vec::new(),
        },
        raw_extra: None,
    };
    same(
        &theme,
        r##"{"name":"Kition","colors":{"name":"Kition","dark1":{"system":"windowText","last":"#000000"},"light1":{"rgb":"#FFFFFF"},"dark2":{"rgb":"#1E2B3C"},"light2":{"rgb":"#EDEBE7"},"accent1":{"rgb":"#2E6FD8"},"accent2":{"rgb":"#F26B1D"},"accent3":{"rgb":"#2EA36F"},"accent4":{"rgb":"#8A5CD8"},"accent5":{"rgb":"#D83F6B"},"accent6":{"rgb":"#E3B21C"},"hyperlink":{"rgb":"#2E6FD8"},"followedHyperlink":{"rgb":"#7A5BA6"}},"fonts":{"name":"Kition","major":{"latin":"Inter","eastAsian":"Noto Sans SC"},"minor":{"latin":"Inter","scripts":[{"script":"Arab","fontFamily":"Noto Naskh Arabic"}]}},"format":{"fills":[{"color":{"theme":"placeholder"}}],"strokes":[{"color":{"theme":"placeholder"},"width":0.75}],"effects":[{}]}}"##,
    );
    // A system colour shows as the value it had when the file was saved.
    assert_eq!(theme.colors.rgb(SchemeSlot::Dark1), Some(Rgb(0, 0, 0)));
    assert_eq!(theme.fonts.minor.script("arab"), Some("Noto Naskh Arabic"));
    same(
        &Theme::default(),
        r##"{"colors":{"dark1":{"rgb":"#000000"},"light1":{"rgb":"#FFFFFF"},"dark2":{"rgb":"#1E2B3C"},"light2":{"rgb":"#EDEBE7"},"accent1":{"rgb":"#2E6FD8"},"accent2":{"rgb":"#F26B1D"},"accent3":{"rgb":"#2EA36F"},"accent4":{"rgb":"#8A5CD8"},"accent5":{"rgb":"#D83F6B"},"accent6":{"rgb":"#E3B21C"},"hyperlink":{"rgb":"#2E6FD8"},"followedHyperlink":{"rgb":"#7A5BA6"}},"fonts":{"major":{},"minor":{}}}"##,
    );
    // A colour left out takes the default scheme's.
    let partial: ColorScheme = serde_json::from_str(r##"{"accent1":{"rgb":"#102030"}}"##).unwrap();
    assert_eq!(partial, ColorScheme { accent1: Color::rgb(Rgb(0x10, 0x20, 0x30)), ..Default::default() });
    // A colour is an object: the bare string of an earlier format is refused.
    assert!(serde_json::from_str::<ColorScheme>(r##"{"accent1":"#102030"}"##).is_err());
}

/// A scheme colour is kept as written, whatever its base, opacity and transforms (vocabulary
/// 7.1-51): written, read back and written again it is the same, and each shows as its sRGB.
#[test]
fn t5_scheme_colours_keep_every_base() {
    let mut scheme = ColorScheme { name: "Print".into(), ..Default::default() };
    scheme.set(SchemeSlot::Dark1, Color::system("windowText", Rgb(0x10, 0x10, 0x10)));
    scheme.set(SchemeSlot::Light1, Color::system("window", Rgb(0xFF, 0xFF, 0xFF)));
    scheme.set(SchemeSlot::Accent1, Color::cmyk(0.0, 0.5, 1.0, 0.0));
    scheme.set(SchemeSlot::Accent2, Color::rgb(Rgb(0x80, 0x80, 0x80)).with(ColorMod::LumMod(50_000)));
    scheme.set(SchemeSlot::Accent3, Color::rgb(Rgb(0x2E, 0xA3, 0x6F)).with_alpha(0.5));
    scheme.set(SchemeSlot::Accent4, Color::gray(0.5));
    scheme.set(SchemeSlot::Accent5, Color::rgb_float(1.5, 0.25, -0.1));
    scheme.set(SchemeSlot::Accent6, Color::preset("lightGray"));
    scheme.set(SchemeSlot::Hyperlink, Color::spot("PANTONE 185 C", Color::rgb(Rgb(0xE4, 0x00, 0x2B))));
    scheme.set(SchemeSlot::FollowedHyperlink, Color::lab(50.0, 20.0, -30.0));
    scheme.set(SchemeSlot::Dark2, Color::auto());
    scheme.set(SchemeSlot::Placeholder, Color::rgb(Rgb(1, 2, 3)));
    same(
        &scheme,
        r##"{"name":"Print","dark1":{"system":"windowText","last":"#101010"},"light1":{"system":"window","last":"#FFFFFF"},"dark2":{"auto":true},"light2":{"rgb":"#EDEBE7"},"accent1":{"cmyk":[0.0,0.5,1.0,0.0]},"accent2":{"rgb":"#808080","mods":[{"kind":"luminanceMultiply","amount":0.5}]},"accent3":{"rgb":"#2EA36F","alpha":0.5},"accent4":{"gray":0.5},"accent5":{"rgbFloat":[1.5,0.25,-0.1]},"accent6":{"preset":"lightGray"},"hyperlink":{"spot":"PANTONE 185 C","fallback":{"rgb":"#E4002B"}},"followedHyperlink":{"lab":[50.0,20.0,-30.0]}}"##,
    );
    let written = serde_json::to_value(&scheme).unwrap();
    let read: ColorScheme = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(read, scheme);
    assert_eq!(serde_json::to_value(&read).unwrap(), written);
    // Each slot reads back what was set in it.
    assert_eq!(scheme.get(SchemeSlot::Accent1), Some(&Color::cmyk(0.0, 0.5, 1.0, 0.0)));
    assert_eq!(scheme.get(SchemeSlot::Text1), None, "a mapped slot has no colour of its own");
    // What each shows as.
    assert_eq!(scheme.rgb(SchemeSlot::Dark1), Some(Rgb(0x10, 0x10, 0x10)));
    assert_eq!(scheme.rgb(SchemeSlot::Accent1), Some(Rgb(0xFF, 0x80, 0x00)));
    assert_eq!(scheme.rgb(SchemeSlot::Accent4), Some(Rgb(0x80, 0x80, 0x80)));
    assert_eq!(scheme.rgb(SchemeSlot::Accent5), Some(Rgb(0xFF, 0x40, 0x00)));
    assert_eq!(scheme.rgb(SchemeSlot::Hyperlink), Some(Rgb(0xE4, 0x00, 0x2B)));
    assert_eq!(scheme.rgb(SchemeSlot::Dark2), None, "automatic has no sRGB of its own");
    // A slot with no sRGB of its own resolves to the default scheme's colour.
    assert_eq!(scheme.resolve(SchemeSlot::Text2, &ColorMap::default(), None), Rgb(0x1E, 0x2B, 0x3C));
    assert_eq!(scheme.resolve(SchemeSlot::Text1, &ColorMap::default(), None), Rgb(0x10, 0x10, 0x10));
    // A theme slot inside the scheme does not refer to the scheme.
    scheme.set(SchemeSlot::Accent6, Color::theme(SchemeSlot::Accent1));
    assert_eq!(scheme.rgb(SchemeSlot::Accent6), None);
    assert_eq!(scheme.resolve(SchemeSlot::Accent6, &ColorMap::default(), None), Rgb(0xE3, 0xB2, 0x1C));
}

#[test]
fn t5_colour_maps() {
    same(&ColorMap::default(), "{}");
    let dark = ColorMap {
        background1: SchemeSlot::Dark1,
        text1: SchemeSlot::Light1,
        background2: SchemeSlot::Dark2,
        text2: SchemeSlot::Light2,
        ..Default::default()
    };
    same(&dark, r#"{"background1":"dark1","text1":"light1","background2":"dark2","text2":"light2"}"#);
    assert_eq!(dark.map(SchemeSlot::Background1), SchemeSlot::Dark1);
    assert_eq!(dark.map(SchemeSlot::Accent3), SchemeSlot::Accent3);
    assert_eq!(dark.map(SchemeSlot::Dark1), SchemeSlot::Dark1);
    let scheme = ColorScheme::default();
    assert_eq!(scheme.resolve(SchemeSlot::Text1, &ColorMap::default(), None), Rgb(0, 0, 0));
    assert_eq!(scheme.resolve(SchemeSlot::Text1, &dark, None), Rgb(0xFF, 0xFF, 0xFF));
    assert_eq!(scheme.resolve(SchemeSlot::Placeholder, &dark, Some(Rgb(1, 2, 3))), Rgb(1, 2, 3));
    for bad in [r#"{"dark1":"light1"}"#, r#"{"placeholder":"light1"}"#, r#"{"background1":"accent9"}"#, r#"{"background1":null}"#, r#"{"bg1":"dk1"}"#]
    {
        assert!(serde_json::from_str::<ColorMap>(bad).is_err(), "{bad}");
    }
}

#[test]
fn t5_shape_styles() {
    let accent = || Color::theme(SchemeSlot::Accent1);
    same(
        &ShapeStyle {
            line_ref: StyleRef { idx: 2, color: accent().with(ColorMod::Shade(50_000)) },
            fill_ref: StyleRef { idx: 1, color: accent() },
            effect_ref: StyleRef { idx: 0, color: accent() },
            font_ref: FontRef { idx: FontCollection::Minor, color: Some(Color::theme(SchemeSlot::Light1)) },
        },
        r#"{"strokeRef":{"index":2,"color":{"theme":"accent1","mods":[{"kind":"shade","amount":0.5}]}},"fillRef":{"index":1,"color":{"theme":"accent1"}},"effectRef":{"index":0,"color":{"theme":"accent1"}},"fontRef":{"index":"minor","color":{"theme":"light1"}}}"#,
    );
    same(&FontRef { idx: FontCollection::None, color: None }, r#"{"index":"none"}"#);
}

#[test]
fn t6_frames() {
    same(&Xfrm::new(72.0, 144.0, 216.0, 108.0), r#"{"x":72.0,"y":144.0,"width":216.0,"height":108.0}"#);
    same(
        &Xfrm { rotation: 30.0, flip_h: true, flip_v: true, ..Xfrm::new(0.5, 0.0, 10.0, 20.0) },
        r#"{"x":0.5,"y":0.0,"width":10.0,"height":20.0,"rotation":30.0,"flipH":true,"flipV":true}"#,
    );
}

#[test]
fn t7_geometry() {
    same(&Geom::default(), r#"{"preset":"rect","adjust":{}}"#);
    same(
        &Geom::Preset { preset: "roundRect".into(), adjust: BTreeMap::from([("adj".to_string(), 16667.0)]) },
        r#"{"preset":"roundRect","adjust":{"adj":16667.0}}"#,
    );
    same(
        &Geom::Custom {
            paths: vec![
                CustomPath::with_fill_mode(100.0, 50.0, "M 0 0 L 100 0 L 50 50 Z", FillMode::Norm, true),
                CustomPath::with_fill_mode(100.0, 50.0, "M 0 0 L 100 50", FillMode::None, true),
                CustomPath::with_fill_mode(100.0, 50.0, "M 0 0 L 100 50", FillMode::DarkenLess, false),
            ],
            source: Some("<a:custGeom/>".into()),
        },
        r#"{"paths":[{"width":100.0,"height":50.0,"d":"M 0 0 L 100 0 L 50 50 Z","filled":true,"stroked":true},{"width":100.0,"height":50.0,"d":"M 0 0 L 100 50","filled":false,"stroked":true},{"width":100.0,"height":50.0,"d":"M 0 0 L 100 50","filled":true,"stroked":false,"shade":"darkenLess"}],"source":"<a:custGeom/>"}"#,
    );
    for mode in [FillMode::Norm, FillMode::None, FillMode::Lighten, FillMode::LightenLess, FillMode::Darken, FillMode::DarkenLess] {
        assert_eq!(CustomPath::with_fill_mode(1.0, 1.0, "M 0 0", mode, true).fill_mode(), mode);
    }
    // A guide left out takes the preset's default.
    let g = Geom::Preset { preset: "rightArrow".into(), adjust: BTreeMap::from([("adj2".to_string(), 40000.0)]) };
    let defaults = crate::preset::info("rightArrow").unwrap().defaults;
    assert_eq!(g.adjust_values(), vec![defaults[0], 40000.0]);
    assert_eq!(g.preset_name(), Some("rightArrow"));
}

#[test]
fn t8_picture_adjustments() {
    same(&PictureAdjust::default(), "{}");
    same(
        &PictureAdjust {
            brightness: 0.1,
            contrast: 0.2,
            saturation: Some(0.0),
            grayscale: true,
            bi_level: Some(0.5),
            duotone: Some([Color::theme(SchemeSlot::Text1), Color::rgb(Rgb(0xFF, 0xFF, 0xFF))]),
            clear_color: Some(Color::rgb(Rgb(0xFF, 0x00, 0xFF))),
            sharpen: -0.25,
            opacity: 0.75,
        },
        r##"{"brightness":0.1,"contrast":0.2,"saturation":0.0,"grayscale":true,"biLevel":0.5,"duotone":{"dark":{"theme":"text1"},"light":{"rgb":"#FFFFFF"}},"clearColor":{"rgb":"#FF00FF"},"sharpen":-0.25,"opacity":0.75}"##,
    );
    same(&PictureMode::default(), r#"{"kind":"stretch"}"#);
    same(
        &PictureMode::Stretch { fill_rect: [0.1, 0.1, 0.1, 0.1] },
        r#"{"kind":"stretch","fillRect":{"left":0.1,"top":0.1,"right":0.1,"bottom":0.1}}"#,
    );
    same(&PictureMode::Tile { tx: 0.0, ty: 0.0, sx: 1.0, sy: 1.0, flip: TileFlip::None, align: RectAlign::TopLeft }, r#"{"kind":"tile"}"#);
    same(
        &PictureMode::Tile { tx: 2.5, ty: -1.0, sx: 1.0, sy: 1.0, flip: TileFlip::Vertical, align: RectAlign::BottomRight },
        r#"{"kind":"tile","offsetX":2.5,"offsetY":-1.0,"flip":"vertical","align":"bottomRight"}"#,
    );
}

#[test]
fn t10_document_properties() {
    same(&DocProps::default(), "{}");
    same(
        &DocProps {
            title: "Q3 review".into(),
            subject: "Sales".into(),
            author: "Ada".into(),
            keywords: "q3, sales".into(),
            description: "Draft".into(),
            category: "Report".into(),
            company: "Kition".into(),
            last_modified_by: "Grace".into(),
            created: "2026-12-01T09:00:00Z".into(),
            modified: "2026-12-05T10:30:00Z".into(),
            revision: 3,
            custom: BTreeMap::from([
                ("Approved".to_string(), PropValue::Bool(true)),
                ("Client".to_string(), PropValue::Text("Acme".into())),
                ("Due".to_string(), PropValue::Date("2026-12-15T00:00:00Z".into())),
                ("Budget".to_string(), PropValue::Number(1250.5)),
            ]),
        },
        r#"{"title":"Q3 review","subject":"Sales","author":"Ada","keywords":"q3, sales","description":"Draft","category":"Report","company":"Kition","lastModifiedBy":"Grace","created":"2026-12-01T09:00:00Z","modified":"2026-12-05T10:30:00Z","revision":3,"custom":{"Approved":true,"Budget":1250.5,"Client":"Acme","Due":{"date":"2026-12-15T00:00:00Z"}}}"#,
    );
    for bad in [
        r#"{"custom":{"x":null}}"#,
        r#"{"custom":{"x":[1]}}"#,
        r#"{"custom":{"x":{"date":1}}}"#,
        r#"{"custom":{"x":{"date":"d","kind":"filetime"}}}"#,
    ] {
        assert!(serde_json::from_str::<DocProps>(bad).is_err(), "{bad}");
    }
}

#[test]
fn n2_members_left_out_read_as_their_defaults() {
    assert_eq!(serde_json::from_str::<Line>("{}").unwrap(), Line::default());
    assert_eq!(serde_json::from_str::<Effects>("{}").unwrap(), Effects::default());
    assert_eq!(serde_json::from_str::<Reflection>("{}").unwrap(), Reflection::default());
    assert_eq!(serde_json::from_str::<PictureAdjust>("{}").unwrap(), PictureAdjust::default());
    assert_eq!(serde_json::from_str::<Theme>("{}").unwrap(), Theme::default());
    assert_eq!(serde_json::from_str::<DocProps>("{}").unwrap(), DocProps::default());
    assert_eq!(serde_json::from_str::<FontSet>("{}").unwrap(), FontSet::default());
    assert_eq!(serde_json::from_str::<ColorMap>("{}").unwrap(), ColorMap::default());
    let shadow: Shadow = serde_json::from_str(r#"{"color":{"theme":"text1"},"blur":0.0,"distance":0.0,"angle":0.0}"#).unwrap();
    assert_eq!(shadow, Shadow::new(Color::theme(SchemeSlot::Text1)));
    let end: LineEnd = serde_json::from_str(r#"{"kind":"arrow"}"#).unwrap();
    assert_eq!(end, LineEnd { kind: LineEndKind::Arrow, width: LineEndSize::Medium, length: LineEndSize::Medium });
    let geom: Geom = serde_json::from_str(r#"{"preset":"ellipse"}"#).unwrap();
    assert_eq!(geom, Geom::preset("ellipse"));
    let fill: Fill = serde_json::from_str(r#"{"gradient":{"stops":[]}}"#).unwrap();
    assert_eq!(fill, Fill::Gradient(Gradient::linear(Vec::new(), 0.0)));
    let fill: Fill = serde_json::from_str(r#"{"picture":{"media":"7"}}"#).unwrap();
    assert_eq!(fill, Fill::Picture(Box::new(PictureFill::new("7"))));
    assert!(serde_json::from_str::<Fill>(r#"{"color":null}"#).is_err());
    assert!(serde_json::from_str::<PictureMode>(r#"{"kind":"Tile"}"#).is_err(), "N1: lower camel case");
}

#[test]
fn n3_values_lie_on_the_grid() {
    assert_eq!(quant::length(93.599_999_999_999_98), 93.6);
    assert_eq!(quant::length(71.999_999_999_999_99), 72.0);
    assert_eq!(quant::length(61.111), 776_110.0 / 12_700.0);
    assert_eq!(quant::length_units(1.0), 12_700);
    assert_eq!(quant::extent(-3.0), 0.0);
    assert_eq!(quant::length(f64::NAN), 0.0);
    assert_eq!(quant::length_units(1.0e30), quant::MAX_EMU);
    assert_eq!(quant::angle(12.345_000_000_000_027), 12.345);
    assert_eq!(quant::angle(-10.0), 350.0);
    assert_eq!(quant::angle(360.0), 0.0);
    assert_eq!(quant::angle_units(90.0), 5_400_000);
    assert_eq!(quant::angle_offset(-10.0), -10.0);
    assert_eq!(quant::angle_offset_units(-12.5), -750_000);
    assert_eq!(quant::angle_offset(f64::INFINITY), 0.0);
    assert_eq!(quant::fraction(0.967_919_921_875_000_1), 0.96792);
    assert_eq!(quant::fraction(0.025_664_062_499_999_93), 0.02566);
    assert_eq!(quant::fraction_units(0.75), 75_000);
    assert_eq!(quant::fraction(f64::NAN), 0.0);
    // Stored values are fixed points.
    for v in [0.0, 1.0, 93.6, 72.0, 776_110.0 / 12_700.0] {
        assert!(quant::is_length(v));
        assert_eq!(quant::length(quant::length(v)), quant::length(v));
    }
    assert!(!quant::is_length(61.111));
    assert_eq!(quant::angle(quant::angle(359.999_999_9)), quant::angle(359.999_999_9));
    // Colour transforms: their values as a file writes them, their amounts in N3's units.
    assert_eq!(ColorMod::parse("luminanceMultiply", Some(0.75)), Ok(ColorMod::LumMod(75_000)));
    assert_eq!(ColorMod::parse("luminanceMultiply", Some(0.123_456)), Ok(ColorMod::LumMod(12_346)));
    assert_eq!(ColorMod::parse("hueOffset", Some(90.0)), Ok(ColorMod::HueOff(5_400_000)));
    assert_eq!(ColorMod::parse("complement", None), Ok(ColorMod::Comp));
    assert!(ColorMod::parse("alpha", Some(0.5)).is_err());
    assert_eq!(ColorMod::from_units("bogus", 1), None);
    assert_eq!(ColorMod::LumMod(75_000).amount(), Some(0.75));
    assert_eq!(ColorMod::HueOff(-5_400_000).amount(), Some(-90.0));
    assert_eq!(ColorMod::Gray.units(), None);
    // A value read from a file is clamped to the transform's range.
    assert_eq!(ColorMod::from_units("satMod", 350_000), Some(ColorMod::SatMod(350_000)));
    assert_eq!(ColorMod::from_units("satMod", 2_000_000), Some(ColorMod::SatMod(1_000_000)));
    assert_eq!(ColorMod::from_units("tint", 120_000), Some(ColorMod::Tint(100_000)));
    assert_eq!(ColorMod::from_units("hue", 21_600_000), Some(ColorMod::Hue(21_599_999)));
    assert_eq!(Color::theme(SchemeSlot::Accent1).with_alpha(0.333_333).alpha, Some(0.33333));
}

#[test]
fn described_values_read_as_stored_values_unchanged() {
    let accent = Color { alpha: Some(0.5), mods: vec![ColorMod::LumMod(75_000)], ..Color::theme(SchemeSlot::Accent1) };
    for c in [Color::rgb(Rgb(0x56, 0x45, 0xD4)), Color::theme(SchemeSlot::Background1), accent.clone()] {
        described_reads_as_stored::<_, Color>(&c);
    }
    let stops =
        vec![model::GradientStop { pos: 0.0, color: accent.clone() }, model::GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Text1) }];
    for f in [
        model::Fill::None,
        model::Fill::Solid(accent.clone()),
        model::Fill::Gradient(model::Gradient { stops: stops.clone(), angle: 45.0, path: None }),
        model::Fill::Gradient(model::Gradient { stops, angle: 0.0, path: Some("shape".into()) }),
    ] {
        described_reads_as_stored::<_, Fill>(&f);
    }
    for s in [
        model::Stroke::default(),
        model::Stroke { none: true, ..Default::default() },
        model::Stroke { color: Some(accent.clone()), width: Some(1.0), dash: Some("longDashDot".into()), ..Default::default() },
    ] {
        described_reads_as_stored::<_, Line>(&s);
    }
    for e in [
        model::Effects::default(),
        model::Effects {
            shadow: Some(model::Shadow { color: accent.clone(), blur: 4.0, distance: 3.0, angle: 45.0 }),
            glow: Some(model::Glow { color: Color::rgb(Rgb(0xFF, 0xC0, 0)), size: 5.0 }),
            ..Default::default()
        },
        model::Effects {
            soft_edge: Some(4.0),
            reflection: Some(crate::stored::Reflection { blur: 2.0, end_pos: 0.5, ..Default::default() }),
            ..Default::default()
        },
    ] {
        described_reads_as_stored::<_, Effects>(&e);
    }
    for g in [
        model::Geometry::preset("ellipse"),
        model::Geometry::Preset { preset: "roundRect".into(), adjust: BTreeMap::from([("adj".to_string(), 25000.0)]) },
        model::Geometry::Custom {
            paths: vec![model::CustomPath { width: 10.0, height: 10.0, d: "M 0 0 L 10 10".into(), filled: false, stroked: true }],
        },
    ] {
        described_reads_as_stored::<_, Geom>(&g);
    }
    described_reads_as_stored::<_, Xfrm>(&Xfrm { rotation: 15.0, flip_v: true, ..Xfrm::new(1.0, 2.0, 3.0, 4.0) });
    // The example of `KitDrawing` DR1, as `drawing.describe` writes it.
    let example: model::DrawingObject = serde_json::from_value(serde_json::json!({
        "frame": { "x": 72, "y": 144, "width": 216, "height": 108 },
        "geometry": { "preset": "ellipse", "adjust": {} },
        "fill": { "color": { "rgb": "#5645D4" } },
        "stroke": { "color": { "theme": "accent1", "mods": [{"kind":"luminanceMultiply","amount":0.75}] }, "width": 1 }
    }))
    .unwrap();
    described_reads_as_stored::<_, Xfrm>(&example.frame);
    described_reads_as_stored::<_, Geom>(&example.geometry);
    described_reads_as_stored::<_, Fill>(&example.fill.unwrap());
    described_reads_as_stored::<_, Line>(&example.stroke.unwrap());
}

#[test]
fn model_colours_convert_both_ways() {
    let described = Color { alpha: Some(0.5), mods: vec![ColorMod::LumMod(75_000)], ..Color::theme(SchemeSlot::Accent1) };
    let stored = stored_colour(&described).unwrap();
    assert_eq!(stored, Color::theme(SchemeSlot::Accent1).with_alpha(0.5).with(ColorMod::LumMod(75_000)));
    assert_eq!(described_colour(&stored).unwrap(), described);
    // An `alpha` transform becomes the opacity.
    let transform = model::color_from_value(&serde_json::json!({ "rgb": "#000000", "mods": [{ "kind": "opacity","amount":0.4 }] })).unwrap();
    assert_eq!(stored_colour(&transform).unwrap(), Color::rgb(Rgb(0, 0, 0)).with_alpha(0.4));
    assert!(model::color_from_value(&serde_json::json!({ "rgb": "#000000", "alpha": 0.5, "mods": [{ "kind": "opacity","amount":0.4 }] })).is_none());
    assert!(model::color_from_value(&serde_json::json!({ "theme": "accent9" })).is_none());
    // An opacity outside 0 to 1 is refused both ways, not dropped; 1 is no opacity.
    assert!(stored_colour(&Color { alpha: Some(2.0), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert!(stored_colour(&Color { alpha: Some(-0.5), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert!(stored_colour(&Color { alpha: Some(f64::NAN), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert!(described_colour(&Color { alpha: Some(2.0), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert!(described_colour(&Color { alpha: Some(-0.5), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert!(described_colour(&Color { alpha: Some(f64::NAN), ..Color::rgb(Rgb(0, 0, 0)) }).is_err());
    assert_eq!(described_colour(&Color { alpha: Some(1.0), ..Color::rgb(Rgb(0, 0, 0)) }).unwrap(), Color::rgb(Rgb(0, 0, 0)));
    assert_eq!(stored_colour(&Color { alpha: Some(1.0), ..Color::rgb(Rgb(0, 0, 0)) }).unwrap(), Color::rgb(Rgb(0, 0, 0)));
    assert!(model::color_from_value(&serde_json::json!({ "rgb": "#000000", "mods": [["glow", 0.5]] })).is_none());
    // Every other base is described as it is stored, nothing rounded or replaced (vocabulary 7.1-51):
    // a preset, a floating-point colour with its opacity and transforms, a system colour, a spot
    // colour with its fallback, a theme's placeholder slot.
    for kept in [
        Color::preset("red"),
        Color::preset("chartreuse"),
        Color::rgb_float(4.5, -0.25, 0.5).with_alpha(0.5).with(ColorMod::LumMod(75_000)),
        Color::system("window", Rgb(0xFF, 0xFF, 0xFE)),
        Color::cmyk(0.1, 0.2, 0.3, 0.4),
        Color::gray(0.25),
        Color::lab(50.0, 10.0, -20.0),
        Color::spot("PANTONE 185 C", Color::rgb(Rgb(0xE4, 0x00, 0x2B))).with(ColorMod::Tint(50_000)),
        Color::index(3),
        Color::theme(SchemeSlot::Placeholder),
    ] {
        assert_eq!(described_colour(&kept).unwrap(), kept);
        assert_eq!(stored_colour(&kept).unwrap(), kept);
    }
    // An automatic colour has no described value; a line in it is described without its colour.
    assert!(described_colour(&Color::auto()).is_err());
    assert_eq!(model::Stroke::try_from(&Line::solid(Color::auto(), 1.0)).unwrap(), model::Stroke { width: Some(1.0), ..Default::default() });
}

/// Every base a drawing's colour has is written and read back as it is, alone and in one drawing
/// with every member coloured in a different base, through the description, the stored form and
/// a command (vocabulary 7.1-51).
#[test]
fn every_colour_base_round_trips_through_a_drawing() {
    let forms = [
        (Color::rgb(Rgb(0x15, 0x60, 0x82)), r##"{"rgb":"#156082"}"##),
        (Color::rgb_float(1.5, -0.25, 0.5).with_alpha(0.5), r#"{"rgbFloat":[1.5,-0.25,0.5],"alpha":0.5}"#),
        (Color::gray(0.25), r#"{"gray":0.25}"#),
        (Color::cmyk(0.1, 0.2, 0.3, 0.4), r#"{"cmyk":[0.1,0.2,0.3,0.4]}"#),
        (
            Color::theme(SchemeSlot::Accent1).with_alpha(0.4).with(ColorMod::LumMod(75_000)),
            r#"{"theme":"accent1","alpha":0.4,"mods":[{"kind":"luminanceMultiply","amount":0.75}]}"#,
        ),
        (Color::lab(50.0, 10.0, -20.0), r#"{"lab":[50.0,10.0,-20.0]}"#),
        (Color::preset("lightGray"), r#"{"preset":"lightGray"}"#),
        (Color::system("windowText", Rgb(0, 0, 0)), r##"{"system":"windowText","last":"#000000"}"##),
        (
            Color::spot("PANTONE 185 C", Color::cmyk(0.0, 0.9, 0.8, 0.0)).with(ColorMod::Tint(50_000)),
            r#"{"spot":"PANTONE 185 C","fallback":{"cmyk":[0.0,0.9,0.8,0.0]},"mods":[{"kind":"tint","amount":0.5}]}"#,
        ),
        (Color::index(3), r#"{"index":3}"#),
    ];
    for (color, json) in &forms {
        same(color, json);
        let described: Color = serde_json::from_str(json).unwrap();
        assert_eq!(&described, color, "{json} reads as the described colour");
        assert_eq!(model::color_param(&serde_json::from_str(json).unwrap()).unwrap(), *color, "{json} as a command gives it");
        described_reads_as_stored::<_, Color>(&described);
        assert_eq!(described_colour(&stored_colour(&described).unwrap()).unwrap(), *color, "{json}");
    }
    // One drawing in every base at once.
    let colours: Vec<Color> = forms.iter().map(|(c, _)| c.clone()).collect();
    let o = model::DrawingObject {
        id: "7".into(),
        fill: Some(model::Fill::Gradient(model::Gradient {
            stops: colours.iter().enumerate().map(|(i, c)| model::GradientStop { pos: i as f64 / 9.0, color: c.clone() }).collect(),
            angle: 90.0,
            path: None,
        })),
        stroke: Some(model::Stroke { color: Some(colours[3].clone()), width: Some(2.0), ..Default::default() }),
        effects: Some(model::Effects {
            shadow: Some(model::Shadow { color: colours[1].clone(), blur: 4.0, distance: 3.0, angle: 45.0 }),
            glow: Some(model::Glow { color: colours[4].clone(), size: 5.0 }),
            ..Default::default()
        }),
        text: Some(model::TextBody {
            paragraphs: vec![model::Paragraph {
                runs: colours.iter().map(|c| model::Run { text: "x".into(), color: Some(c.clone()), ..Default::default() }).collect(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let written = serde_json::to_value(&o).unwrap();
    let read: model::DrawingObject = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(read, o, "{written}");
    assert_eq!(serde_json::to_value(&read).unwrap(), written);
    let fill = o.fill.as_ref().unwrap();
    assert_eq!(model::Fill::try_from(&Fill::try_from(fill).unwrap()).unwrap(), *fill, "the gradient through its stored form");
    let stroke = o.stroke.as_ref().unwrap();
    assert_eq!(model::Stroke::try_from(&Line::try_from(stroke).unwrap()).unwrap(), *stroke, "the outline through its stored form");
}

#[test]
fn model_fills_convert_both_ways() {
    let solid = model::Fill::Solid(Color::theme(SchemeSlot::Accent2));
    assert_eq!(Fill::try_from(&solid).unwrap(), Fill::Solid(Color::theme(SchemeSlot::Accent2)));
    assert_eq!(model::Fill::try_from(&Fill::try_from(&solid).unwrap()).unwrap(), solid);
    assert_eq!(Fill::try_from(&model::Fill::None).unwrap(), Fill::None);
    let stops = vec![
        model::GradientStop { pos: 0.0, color: Color::rgb(Rgb(0, 0, 0)) },
        model::GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Accent1) },
    ];
    let linear = model::Fill::Gradient(model::Gradient { stops: stops.clone(), angle: 45.0, path: None });
    let Fill::Gradient(g) = Fill::try_from(&linear).unwrap() else { panic!("not a gradient") };
    assert_eq!((g.angle, g.path), (45.0, None));
    assert_eq!(g.stops[1].color, Color::theme(SchemeSlot::Accent1));
    assert_eq!(model::Fill::try_from(&Fill::Gradient(g)).unwrap(), linear);
    let radial = model::Fill::Gradient(model::Gradient { stops, angle: 0.0, path: Some("circle".into()) });
    let Fill::Gradient(g) = Fill::try_from(&radial).unwrap() else { panic!("not a gradient") };
    assert_eq!((g.path, g.focus), (Some(GradientPath::Circle), CENTRE));
    assert_eq!(model::Fill::try_from(&Fill::Gradient(g)).unwrap(), radial);
    // A path gradient's rectangle is `rectangle` described and stored alike (vocabulary 7.1-57);
    // DrawingML's `rect` is neither.
    let rectangle = model::Gradient { stops: radial_stops(), angle: 0.0, path: Some("rectangle".into()) };
    assert!(rectangle.is_valid());
    let Fill::Gradient(g) = Fill::try_from(&model::Fill::Gradient(rectangle.clone())).unwrap() else { panic!("not a gradient") };
    assert_eq!(g.path, Some(GradientPath::Rectangle));
    assert_eq!(model::Fill::try_from(&Fill::Gradient(g)).unwrap(), model::Fill::Gradient(rectangle.clone()));
    let rect = model::Gradient { path: Some("rect".into()), ..rectangle };
    assert!(!rect.is_valid());
    let error = Fill::try_from(&model::Fill::Gradient(rect)).unwrap_err().to_string();
    assert!(error.contains("a gradient's `path` is one of circle, rectangle, shape, not `rect`"), "{error}");
    let error = serde_json::from_str::<Gradient>(r#"{"stops":[],"path":"rect"}"#).unwrap_err().to_string();
    assert!(error.contains("a gradient's `path` is one of circle, rectangle, shape, not `rect`"), "{error}");
    assert!(Fill::try_from(&model::Fill::Other("picture".into())).is_err());
    assert_eq!(model::Fill::try_from(&Fill::Picture(Box::new(PictureFill::new("7")))).unwrap(), model::Fill::Other("picture".into()));
    assert_eq!(model::Fill::try_from(&Fill::Group).unwrap(), model::Fill::Other("group".into()));
    assert_eq!(model::Fill::try_from(&Fill::Background).unwrap(), model::Fill::Background);
}

/// A pattern or background fill and a line's caps, joins and arrowheads are described in the
/// stored words and convert both ways unchanged.
#[test]
fn pattern_fills_and_line_ends_are_described_in_the_stored_words() {
    use crate::ops::DrawingOp;
    let op = DrawingOp::parse(
        "drawing.insert",
        &serde_json::json!({
            "fill": { "pattern": { "preset": "percent50", "fg": { "rgb": "#112233" }, "bg": { "rgb": "#FFFFFF" } } },
            "stroke": { "color": { "rgb": "#000000" }, "width": 2, "cap": "round", "join": "miter", "head": { "kind": "oval" }, "tail": { "kind": "triangle", "width": "large" } }
        }),
    )
    .unwrap_or_else(|error| panic!("{}", error.message));
    let DrawingOp::Insert(o) = op else { panic!("an insert") };
    let fill = o.fill.clone().unwrap_or_else(|| panic!("a fill"));
    assert!(matches!(&fill, model::Fill::Pattern(p) if p.preset == "percent50"));
    assert_eq!(model::Fill::try_from(&Fill::try_from(&fill).unwrap()).unwrap(), fill);
    let stroke = o.stroke.clone().unwrap_or_else(|| panic!("a stroke"));
    assert_eq!(model::Stroke::try_from(&Line::try_from(&stroke).unwrap()).unwrap(), stroke);
    let described = serde_json::to_value(&*o).unwrap();
    assert_eq!(described["stroke"]["tail"], serde_json::json!({ "kind": "triangle", "width": "large" }));
    assert_eq!(described["fill"]["pattern"]["preset"], "percent50");
    let background = model::Fill::Background;
    assert_eq!(serde_json::to_value(&background).unwrap(), serde_json::json!({ "background": true }));
    assert_eq!(model::Fill::try_from(&Fill::try_from(&background).unwrap()).unwrap(), background);
    for bad in [
        serde_json::json!({ "fill": { "pattern": { "preset": "checkers", "fg": { "rgb": "#000000" }, "bg": { "rgb": "#FFFFFF" } } } }),
        serde_json::json!({ "stroke": { "cap": "rnd" } }),
        serde_json::json!({ "stroke": { "head": { "kind": "arrowhead" } } }),
    ] {
        assert!(DrawingOp::parse("drawing.insert", &bad).is_err(), "{bad}");
    }
}

#[test]
fn model_strokes_convert_both_ways() {
    let stroke = model::Stroke {
        none: false,
        color: Some(Color::rgb(Rgb(0x11, 0x22, 0x33))),
        width: Some(2.0),
        dash: Some("dash".into()),
        ..Default::default()
    };
    let line = Line::try_from(&stroke).unwrap();
    assert_eq!(line, Line { dash: Some(Dash::Preset(DashPreset::Dash)), ..Line::solid(Color::rgb(Rgb(0x11, 0x22, 0x33)), 2.0) });
    assert_eq!(model::Stroke::try_from(&line).unwrap(), stroke);
    let none = model::Stroke { none: true, ..Default::default() };
    assert_eq!(Line::try_from(&none).unwrap(), Line::none());
    assert_eq!(model::Stroke::try_from(&Line::none()).unwrap(), none);
    assert!(Line::try_from(&model::Stroke { dash: Some("wavy".into()), ..Default::default() }).is_err());
    let custom = Line { dash: Some(Dash::Custom(vec![[2.0, 1.0]])), ..Default::default() };
    assert_eq!(model::Stroke::try_from(&custom).unwrap(), model::Stroke::default());
}

#[test]
fn model_effects_convert_both_ways() {
    let described = model::Effects {
        shadow: Some(model::Shadow { color: Color::rgb(Rgb(0, 0, 0)), blur: 4.0, distance: 3.0, angle: 45.0 }),
        glow: Some(model::Glow { color: Color::theme(SchemeSlot::Accent1), size: 5.0 }),
        ..Default::default()
    };
    let stored = Effects::try_from(&described).unwrap();
    assert_eq!(
        stored,
        Effects {
            shadow: Some(Shadow { blur: 4.0, distance: 3.0, angle: 45.0, ..Shadow::new(Color::rgb(Rgb(0, 0, 0))) }),
            glow: Some(Glow { color: Color::theme(SchemeSlot::Accent1), size: 5.0 }),
            ..Default::default()
        }
    );
    assert_eq!(model::Effects::try_from(&stored).unwrap(), described);
    let inner = Effects { inner_shadow: Some(Shadow::new(Color::rgb(Rgb(0, 0, 0)))), soft_edge: Some(2.0), ..Default::default() };
    // An inner shadow is not described; soft edges are (`effects.softEdge`).
    assert_eq!(model::Effects::try_from(&inner).unwrap(), model::Effects { soft_edge: Some(2.0), ..Default::default() });
}

#[test]
fn model_geometry_converts_both_ways() {
    let preset = model::Geometry::Preset { preset: "roundRect".into(), adjust: BTreeMap::from([("adj".to_string(), 25000.0)]) };
    let geom = Geom::from(&preset);
    assert_eq!(geom, Geom::Preset { preset: "roundRect".into(), adjust: BTreeMap::from([("adj".to_string(), 25000.0)]) });
    assert_eq!(model::Geometry::from(&geom), preset);
    let custom = model::Geometry::Custom {
        paths: vec![model::CustomPath { width: 10.0, height: 10.0, d: "M 0 0 L 10 10".into(), filled: false, stroked: true }],
    };
    let geom = Geom::from(&custom);
    assert_eq!(geom, Geom::Custom { paths: vec![CustomPath::with_fill_mode(10.0, 10.0, "M 0 0 L 10 10", FillMode::None, true)], source: None });
    assert_eq!(model::Geometry::from(&geom), custom);
}

fn radial_stops() -> Vec<model::GradientStop> {
    vec![
        model::GradientStop { pos: 0.0, color: Color::rgb(Rgb(0, 0, 0)) },
        model::GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Accent1) },
    ]
}

/// Four sides, a duotone, a custom dash and a table cell are stored by name: the positional
/// arrays they were once written as are refused (one way per thing, 2026-12-09).
#[test]
fn positional_tuples_are_refused() {
    for json in [
        r#"{"picture":{"media":"7","crop":[0.1,0.0,0.1,0.0]}}"#,
        r##"{"gradient":{"stops":[],"angle":0.0,"path":"circle","focus":[0.0,0.0,1.0,1.0]}}"##,
        r##"{"gradient":{"stops":[],"angle":0.0,"tileRect":[0.0,0.0,-0.5,0.0]}}"##,
        r#"{"picture":{"media":"7","mode":{"kind":"stretch","fillRect":[0.1,0.1,0.1,0.1]}}}"#,
    ] {
        assert!(serde_json::from_str::<Fill>(json).is_err(), "{json}");
    }
    assert!(serde_json::from_str::<Line>(r#"{"dash":[[4.0,3.0]]}"#).is_err());
    assert!(serde_json::from_str::<PictureAdjust>(r##"{"duotone":[{"theme":"text1"},{"rgb":"#FFFFFF"}]}"##).is_err());
    assert!(serde_json::from_str::<PictureAdjust>(r##"{"clearColor":"#FF00FF"}"##).is_err());
    assert!(serde_json::from_str::<crate::table::CellFill>(r##"{"cell":[1,1],"fill":{"none":true}}"##).is_err());
    let named: crate::table::CellFill = serde_json::from_str(r#"{"cell":{"row":1,"column":2},"fill":{"none":true}}"#).unwrap();
    assert_eq!((named.cell.row, named.cell.column), (1, 2));
}

/// One way per thing (2026-12-09): an equation's alignment is `align`, a time not known is left
/// out, and a spreadsheet's two grey patterns are pattern words like the others.
#[test]
fn equations_times_and_spreadsheet_patterns_have_one_form() {
    let math = crate::math::Math { jc: crate::math::MathJc::Left, ..Default::default() };
    same(&math, r#"{"align":"left"}"#);
    let value = serde_json::to_value(crate::math::Math { jc: crate::math::MathJc::Center, ..Default::default() }).unwrap();
    assert_eq!(value, serde_json::json!({ "align": "center" }));
    assert_eq!(serde_json::from_str::<crate::math::Math>("{}").unwrap().jc, crate::math::MathJc::CenterGroup);
    for bad in [r#"{"jc":"left"}"#, r#"{"align":"centerGroup"}"#] {
        assert!(serde_json::from_str::<crate::math::Math>(bad).is_err(), "{bad}");
    }
    for bad in [r#"{"created":""}"#, r#"{"modified":" "}"#] {
        assert!(serde_json::from_str::<DocProps>(bad).is_err(), "{bad}");
    }
    same(
        &Fill::Pattern(PatternFill { preset: "percent12".into(), fg: Color::rgb(Rgb(0, 0, 0)), bg: Color::rgb(Rgb(0xFF, 0xFF, 0xFF)) }),
        r##"{"pattern":{"preset":"percent12","fg":{"rgb":"#000000"},"bg":{"rgb":"#FFFFFF"}}}"##,
    );
    assert_eq!(
        (crate::drawingml::pattern_preset_ooxml("percent12"), crate::drawingml::pattern_preset_ooxml("percent6")),
        (Some("pct10"), Some("pct5"))
    );
    let error =
        serde_json::from_str::<Fill>(r##"{"pattern":{"preset":"gray125","fg":{"rgb":"#000000"},"bg":{"rgb":"#FFFFFF"}}}"##).unwrap_err().to_string();
    assert!(error.contains("write `percent12`"), "{error}");
}
