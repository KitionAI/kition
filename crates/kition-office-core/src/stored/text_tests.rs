// Copied from kition-sdk crates/kition-office-core/src/stored/text_tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The stored text of a shape (T12, `office.TextBody`): each value below is written as the JSON
//! written out by hand next to it (`KitDrawing` DR8 where it names a member, `KitModel` M28 and
//! M29 elsewhere), and that JSON reads back as the same value; a described text body reads as the
//! stored type and is written back unchanged; the run marks are the run properties' members.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use serde::Serialize;
use serde::de::DeserializeOwned;

use kition_kdm::color::{Color, ColorMod, Rgb, SchemeSlot};

use super::*;
use crate::model;

/// `value` is written as exactly `json`, and `json` reads back as `value`.
#[track_caller]
fn same<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T, json: &str) {
    let written = serde_json::to_string(value).unwrap();
    assert_eq!(written, json);
    // KitModel M31: the example conforms to its type's definition (definition_tests.rs).
    super::definition_tests::conforms::<T>(json);
    assert!(!written.contains("null"), "M28(d): no null in {written}");
    let read: T = serde_json::from_str(json).unwrap();
    assert_eq!(&read, value);
}

/// What `drawing.describe` writes of `described` reads as the stored type and is written back
/// unchanged (as JSON values: key order aside).
#[track_caller]
fn described_reads_as_stored<D: Serialize>(described: &D) {
    let json = serde_json::to_string(described).unwrap();
    let stored: TextBody = serde_json::from_str(&json).unwrap();
    let back = serde_json::to_string(&stored).unwrap();
    super::definition_tests::conforms::<TextBody>(&back);
    assert!(!back.contains("null"), "M28(d): no null in {back}");
    let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    assert_eq!(read(&back), read(&json), "{back} is not {json}");
}

fn black() -> Color {
    Color::rgb(Rgb(0, 0, 0))
}

fn two_stops() -> Vec<GradientStop> {
    vec![GradientStop { pos: 0.0, color: Color::rgb(Rgb(0xFF, 0xFF, 0xFF)) }, GradientStop { pos: 1.0, color: Color::theme(SchemeSlot::Accent1) }]
}

/// A body of two paragraphs with mixed runs: the example of `KitDrawing` section 10.8.
pub(super) fn two_paragraphs() -> TextBody {
    TextBody {
        paragraphs: vec![
            Paragraph {
                props: ParaProps {
                    align: Some(Align::Left),
                    margin_left: Some(18.0),
                    indent: Some(-18.0),
                    line_spacing: Some(Spacing::Lines { value: 1.2 }),
                    space_after: Some(Spacing::Points { value: 6.0 }),
                    bullet: Some(Bullet::Char { char: "•".into() }),
                    ..Default::default()
                },
                runs: vec![
                    Run::with(
                        "Revenue ",
                        RunProps {
                            font_size: Some(18.0),
                            bold: Some(true),
                            fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent1))),
                            ..Default::default()
                        },
                    ),
                    Run::with(
                        "up 12%",
                        RunProps {
                            font_size: Some(18.0),
                            italic: Some(true),
                            underline: Some(Underline::Double),
                            fill: Some(Fill::Gradient(Gradient::linear(two_stops(), 90.0))),
                            ..Default::default()
                        },
                    ),
                ],
                end_props: RunProps { font_size: Some(18.0), ..Default::default() },
                ..Default::default()
            },
            Paragraph {
                props: ParaProps { align: Some(Align::Center), ..Default::default() },
                level: 1,
                runs: vec![
                    Run { text: "3".into(), kind: RunKind::Field { field: "slideNumber".into(), format: None }, props: RunProps::default() },
                    Run::line_break(),
                    Run::with(
                        "Q3",
                        RunProps {
                            link: Some(Hyperlink { tooltip: "Kition".into(), ..Hyperlink::url("https://kition.ai") }),
                            lang: Some("en-US".into()),
                            ..Default::default()
                        },
                    ),
                ],
                ..Default::default()
            },
        ],
        vertical_align: Some(VerticalAlign::Center),
        insets: [Some(7.2), None, Some(7.2), None],
        wrap: Some(true),
        autofit: Some(Autofit::Shrink { font_scale: 0.9, line_spacing_reduction: 0.1 }),
        warp: Some(Warp { preset: "textArchUp".into(), adjust: BTreeMap::from([("adj".to_string(), 10_800_000.0)]) }),
        direction: Some(TextDirection::EastAsianVertical),
        columns: Some(2),
        column_spacing: Some(9.0),
        ..Default::default()
    }
}

pub(super) const TWO_PARAGRAPHS: &str = r##"{"paragraphs":[{"align":"left","indentLeft":18.0,"indentFirstLine":-18.0,"lineSpacing":1.2,"spaceAfter":{"points":6.0},"bullet":{"kind":"character","character":"•"},"runs":[{"text":"Revenue ","fontSize":18.0,"bold":true,"color":{"theme":"accent1"}},{"text":"up 12%","fontSize":18.0,"italic":true,"underline":"double","fill":{"gradient":{"stops":[{"position":0.0,"color":{"rgb":"#FFFFFF"}},{"position":1.0,"color":{"theme":"accent1"}}],"angle":90.0}}}],"endMarks":{"fontSize":18.0}},{"align":"center","level":1,"runs":[{"text":"3","kind":"field","field":"slideNumber"},{"text":"","kind":"break"},{"text":"Q3","link":{"kind":"url","url":"https://kition.ai","tooltip":"Kition"},"language":"en-US"}]}],"verticalAlign":"center","insets":{"left":7.2,"right":7.2},"wrap":true,"autofit":{"kind":"shrink","fontScale":0.9,"lineSpacingReduction":0.1},"warp":{"preset":"textArchUp","adjust":{"adj":10800000.0}},"textDirection":"eastAsianVertical","columns":2,"columnSpacing":9.0}"##;

#[test]
fn t12_text_bodies() {
    same(&TextBody::default(), r#"{"paragraphs":[]}"#);
    same(&TextBody::plain("a\nb"), r#"{"paragraphs":[{"runs":[{"text":"a"}]},{"runs":[{"text":"b"}]}]}"#);
    same(&TextBody::plain(""), r#"{"paragraphs":[{"runs":[]}]}"#);
    same(&two_paragraphs(), TWO_PARAGRAPHS);
    assert_eq!(two_paragraphs().text(), "Revenue up 12%\n3\u{b}Q3");
    // All four insets are an array; a shrink without a scale or a reduction is its kind alone.
    same(
        &TextBody {
            vertical_align: Some(VerticalAlign::Top),
            insets: [Some(7.2), Some(3.6), Some(7.2), Some(3.6)],
            wrap: Some(true),
            autofit: Some(Autofit::SHRINK),
            ..Default::default()
        },
        r#"{"paragraphs":[],"verticalAlign":"top","insets":{"left":7.2,"top":3.6,"right":7.2,"bottom":3.6},"wrap":true,"autofit":{"kind":"shrink"}}"#,
    );
    let mut list_style = ListStyle::default();
    list_style.set(
        0,
        LevelStyle {
            para: ParaProps {
                align: Some(Align::Left),
                bullet: Some(Bullet::AutoNum { scheme: "arabicPeriod".into(), start_at: 3 }),
                ..Default::default()
            },
            run: RunProps { font_size: Some(28.0), ..Default::default() },
        },
    );
    list_style.set(2, LevelStyle { run: RunProps { bold: Some(true), ..Default::default() }, ..Default::default() });
    list_style.default_level =
        Some(Box::new(LevelStyle { run: RunProps { lang: Some("en-US".into()), ..Default::default() }, ..Default::default() }));
    same(
        &TextBody {
            wrap: Some(false),
            autofit: Some(Autofit::Resize),
            horizontal_center: Some(true),
            direction: Some(TextDirection::Vertical270),
            rotation: Some(90.0),
            upright: Some(true),
            columns: Some(2),
            column_spacing: Some(9.0),
            rtl_columns: Some(false),
            list_style,
            raw_scene3d: Some("<a:scene3d/>".into()),
            raw_text3d: Some("<a:flatTx/>".into()),
            ..Default::default()
        },
        r#"{"paragraphs":[],"wrap":false,"autofit":{"kind":"resize"},"horizontalCenter":true,"textDirection":"vertical270","rotation":90.0,"upright":true,"columns":2,"columnSpacing":9.0,"rightToLeftColumns":false,"listStyle":{"levels":{"1":{"paragraph":{"align":"left","bullet":{"kind":"numbered","scheme":"arabicPeriod","startAt":3}},"marks":{"fontSize":28.0}},"3":{"marks":{"bold":true}}},"defaultLevel":{"marks":{"language":"en-US"}}},"rawScene3d":"<a:scene3d/>","rawText3d":"<a:flatTx/>"}"#,
    );
    for d in [
        TextDirection::Horizontal,
        TextDirection::Vertical,
        TextDirection::Vertical270,
        TextDirection::Stacked,
        TextDirection::StackedRtl,
        TextDirection::EastAsianVertical,
        TextDirection::MongolianVertical,
    ] {
        let name = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<TextDirection>(&name).unwrap(), d);
    }
    assert_eq!(serde_json::to_string(&VerticalAlign::Distributed).unwrap(), r#""distributed""#);
}

#[test]
fn t12_paragraphs() {
    same(&Paragraph::default(), r#"{"runs":[]}"#);
    same(
        &Paragraph {
            props: ParaProps {
                align: Some(Align::Justify),
                align_last: Some(AlignLast::Center),
                justify_by: Some(JustifyBy::Kashida),
                margin_left: Some(36.0),
                margin_right: Some(0.0),
                indent: Some(-18.0),
                line_spacing: Some(Spacing::Lines { value: 1.0 }),
                space_before: Some(Spacing::Points { value: 12.0 }),
                space_after: Some(Spacing::Lines { value: 0.5 }),
                bullet: Some(Bullet::Picture { media: "4".into() }),
                bullet_font_family: Some("Wingdings".into()),
                bullet_color: Some(Color::theme(SchemeSlot::Accent1)),
                bullet_size: Some(0.8),
                tabs: Some(vec![TabStop { pos: 72.0, align: TabAlign::Left }, TabStop { pos: 144.0, align: TabAlign::Decimal }]),
                default_tab: Some(36.0),
                rtl: Some(true),
                font_align: Some(FontAlign::Baseline),
                east_asian_line_break: Some(false),
                latin_line_break: Some(true),
                hanging_punct: Some(true),
            },
            ..Default::default()
        },
        r#"{"align":"justify","alignLast":"center","justifyBy":"kashida","indentLeft":36.0,"indentRight":0.0,"indentFirstLine":-18.0,"lineSpacing":1.0,"spaceBefore":{"points":12.0},"spaceAfter":0.5,"bullet":{"kind":"picture","media":"4"},"bulletFontFamily":"Wingdings","bulletColor":{"theme":"accent1"},"bulletSize":0.8,"tabs":[{"position":72.0},{"position":144.0,"align":"decimal"}],"defaultTab":36.0,"rightToLeft":true,"characterAlign":"baseline","eastAsianLineBreak":false,"latinLineBreak":true,"hangingPunctuation":true,"runs":[]}"#,
    );
    same(&Bullet::None, r#"{"kind":"none"}"#);
    same(&Bullet::AutoNum { scheme: "upperRomanPeriod".into(), start_at: 1 }, r#"{"kind":"numbered","scheme":"upperRomanPeriod"}"#);
    same(&ParaProps { tabs: Some(Vec::new()), ..Default::default() }, r#"{"tabs":[]}"#);
    let p = Paragraph { level: 2, runs: vec![Run::new("x")], ..Default::default() };
    same(&p.without_runs(), r#"{"level":2,"runs":[]}"#);
}

#[test]
fn t12_runs() {
    same(&Run::new("Q3"), r#"{"text":"Q3"}"#);
    same(&Run::line_break(), r#"{"text":"","kind":"break"}"#);
    let math = Run { text: "x^2".into(), kind: RunKind::Math(Box::default()), props: RunProps::default() };
    let math_json = format!(r#"{{"text":"x^2","kind":"math","math":{}}}"#, serde_json::to_string(&crate::math::Math::default()).unwrap());
    assert_eq!(serde_json::to_string(&math).unwrap(), math_json);
    assert_eq!(serde_json::from_str::<Run>(&math_json).unwrap(), math);
    let all = RunProps {
        font_family: Some("Inter".into()),
        font_family_east_asian: Some("Noto Sans SC".into()),
        font_family_complex_script: Some("Noto Naskh Arabic".into()),
        font_family_symbol: Some("Wingdings".into()),
        font_size: Some(12.5),
        bold: Some(true),
        italic: Some(false),
        underline: Some(Underline::Wavy),
        underline_color: Some(Color::theme(SchemeSlot::Accent2)),
        strikethrough: Some(Strikethrough::Double),
        baseline: Some(0.3),
        caps: Some(Caps::Small),
        spacing: Some(1.5),
        kern: Some(12.0),
        fill: Some(Fill::None),
        stroke: Some(Line::solid(black(), 0.5)),
        highlight: Some(Color::rgb(Rgb(0xFF, 0xFF, 0))),
        link: Some(Hyperlink { action: Action::Slide { slide: "slide:3".into() }, tooltip: String::new(), highlight_click: true }),
        lang: Some("zh-CN".into()),
        effects: Some(Effects { glow: Some(Glow { color: Color::theme(SchemeSlot::Accent1).with_alpha(0.6), size: 5.0 }), ..Default::default() }),
        no_proof: Some(true),
    };
    same(
        &all,
        r##"{"fontFamily":"Inter","fontFamilyEastAsian":"Noto Sans SC","fontFamilyComplexScript":"Noto Naskh Arabic","fontFamilySymbol":"Wingdings","fontSize":12.5,"bold":true,"italic":false,"underline":"wavy","underlineColor":{"theme":"accent2"},"strikethrough":"double","baseline":0.3,"caps":"small","spacing":1.5,"kerningFrom":12.0,"fill":{"none":true},"stroke":{"color":{"rgb":"#000000"},"width":0.5},"highlight":{"rgb":"#FFFF00"},"link":{"kind":"slide","slide":"slide:3","highlightClick":true},"language":"zh-CN","effects":{"glow":{"color":{"theme":"accent1","alpha":0.6},"size":5.0}},"proofing":false}"##,
    );
    // An underline is one word: `none` overrides an inherited one.
    same(&RunProps { underline: Some(Underline::None), ..Default::default() }, r#"{"underline":"none"}"#);
    same(&RunProps { underline: Some(Underline::Single), ..Default::default() }, r#"{"underline":"single"}"#);
    // A theme font is `themeFont…`, by script; in memory it is the Office codecs' font family code.
    same(
        &RunProps {
            font_family: Some("+mj-lt".into()),
            font_family_east_asian: Some("+mn-ea".into()),
            font_family_complex_script: Some("+mj-cs".into()),
            ..Default::default()
        },
        r#"{"themeFont":"major","themeFontEastAsian":"minor","themeFontComplexScript":"major"}"#,
    );
    same(&RunProps { effects: Some(Effects::default()), ..Default::default() }, r#"{"effects":{}}"#);
    for u in Underline::ALL {
        assert_eq!(Underline::parse(u.name()), Some(u));
        let props = RunProps { underline: Some(u), ..Default::default() };
        assert_eq!(serde_json::from_str::<RunProps>(&serde_json::to_string(&props).unwrap()).unwrap(), props);
    }
    for (action, json) in [
        (Action::NextSlide, r#"{"kind":"nextSlide"}"#),
        (Action::EndShow, r#"{"kind":"endShow"}"#),
        (Action::CustomShow { name: "Short".into() }, r#"{"kind":"customShow","name":"Short"}"#),
        (Action::Program { path: "calc.exe".into() }, r#"{"kind":"program","path":"calc.exe"}"#),
        (Action::PlayMedia, r#"{"kind":"playMedia"}"#),
    ] {
        same(&Hyperlink { action, tooltip: String::new(), highlight_click: false }, json);
    }
    assert_eq!(quant::text_points(12.345), 12.35);
    assert_eq!(quant::text_points_units(18.0), 1800);
}

/// A script's text set in another script's theme font (`<a:cs typeface="+mn-ea"/>`,
/// `<a:latin typeface="+mj-ea"/>`, as real decks write them) is that theme font by its script's
/// word, and reads back as the same code: what a kit stores of a file's run is a run it reads.
#[test]
fn t12_another_scripts_theme_font_is_stored_by_its_word() {
    same(
        &RunProps {
            font_family: Some("+mj-ea".into()),
            font_family_east_asian: Some("+mn-lt".into()),
            font_family_complex_script: Some("+mn-ea".into()),
            ..Default::default()
        },
        r#"{"themeFont":"majorEastAsian","themeFontEastAsian":"minorLatin","themeFontComplexScript":"minorEastAsian"}"#,
    );
    same(
        &RunProps { font_family: Some("+mn-cs".into()), font_family_complex_script: Some("+mj-lt".into()), ..Default::default() },
        r#"{"themeFont":"minorComplexScript","themeFontComplexScript":"majorLatin"}"#,
    );
    // Every code of every script, in every member, reads back as itself.
    for code in ["+mj-lt", "+mn-lt", "+mj-ea", "+mn-ea", "+mj-cs", "+mn-cs"] {
        for props in [
            RunProps { font_family: Some(code.into()), ..Default::default() },
            RunProps { font_family_east_asian: Some(code.into()), ..Default::default() },
            RunProps { font_family_complex_script: Some(code.into()), ..Default::default() },
        ] {
            let json = serde_json::to_string(&props).unwrap();
            assert!(!json.contains('+'), "{json}");
            assert_eq!(serde_json::from_str::<RunProps>(&json).unwrap(), props, "{json}");
        }
    }
    // The member's own script is `major` or `minor` only: one word for one theme font.
    for bad in [
        r#"{"themeFont":"minorLatin"}"#,
        r#"{"themeFontEastAsian":"majorEastAsian"}"#,
        r#"{"themeFontComplexScript":"minorComplexScript"}"#,
        r#"{"fontFamilyComplexScript":"+mn-ea"}"#,
    ] {
        assert!(serde_json::from_str::<RunProps>(bad).is_err(), "{bad}");
    }
    let refused = serde_json::from_str::<RunProps>(r#"{"themeFontEastAsian":"minorEastAsian"}"#).unwrap_err().to_string();
    assert!(refused.contains("`themeFontEastAsian` is `minor`, not `minorEastAsian`"), "{refused}");
}

#[test]
fn t12_malformed_text_is_refused() {
    for bad in [
        r#"{"underlineStyle":"double"}"#,
        r#"{"underline":false,"underlineStyle":"double"}"#,
        r#"{"underline":true,"underlineStyle":"single"}"#,
        r#"{"underline":true,"underlineStyle":"none"}"#,
        r#"{"underline":true}"#,
        r#"{"underline":true,"underlineStyle":"dbl"}"#,
        r#"{"underline":"dbl"}"#,
        r#"{"lang":"en-US"}"#,
        r#"{"altLang":"en-US"}"#,
        r#"{"kern":12}"#,
        r#"{"noProof":true}"#,
        r#"{"dirty":true}"#,
        r#"{"smtClean":false}"#,
        r#"{"fontFamily":"+mj-lt"}"#,
        r#"{"fontFamily":"Inter","themeFont":"major"}"#,
        r#"{"strikethrough":"sngStrike"}"#,
        r##"{"color":{"rgb":"#000000"},"fill":{"none":true}}"##,
        r##"{"fill":{"color":{"rgb":"#000000"}}}"##,
        r#"{"strikethrough":true}"#,
        r#"{"caps":"smallCaps"}"#,
        r#"{"link":{"url":"https://kition.ai"}}"#,
    ] {
        assert!(serde_json::from_str::<RunProps>(bad).is_err(), "{bad}");
    }
    for bad in
        [r#"{"text":"x","field":"slidenum"}"#, r#"{"text":"x","kind":"field"}"#, r#"{"text":"x","kind":"math"}"#, r#"{"text":"x","kind":"picture"}"#]
    {
        assert!(serde_json::from_str::<Run>(bad).is_err(), "{bad}");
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
        r#"{"paragraphs":[],"insets":[1,2,3,4]}"#,
        r#"{"paragraphs":[],"insets":{}}"#,
        r#"{"paragraphs":[],"insets":{"inside":2}}"#,
        r#"{"paragraphs":[],"verticalAlign":"ctr"}"#,
        r#"{"paragraphs":[],"verticalAlign":"middle"}"#,
        r#"{"paragraphs":[],"autofit":{"kind":"shape"}}"#,
        r#"{"paragraphs":[],"listStyle":{"levels":{"10":{}}}}"#,
        r#"{"paragraphs":[{"lineSpacing":{"kind":"pct","v":1.0},"runs":[]}]}"#,
    ] {
        assert!(serde_json::from_str::<TextBody>(bad).is_err(), "{bad}");
    }
}

#[test]
fn t12_members_left_out_read_as_their_defaults() {
    assert_eq!(serde_json::from_str::<TextBody>("{}").unwrap(), TextBody::default());
    assert_eq!(serde_json::from_str::<Paragraph>("{}").unwrap(), Paragraph::default());
    assert_eq!(serde_json::from_str::<Run>("{}").unwrap(), Run::default());
    assert_eq!(serde_json::from_str::<RunProps>("{}").unwrap(), RunProps::default());
    assert_eq!(serde_json::from_str::<ListStyle>("{}").unwrap(), ListStyle::default());
    assert_eq!(serde_json::from_str::<Run>(r#"{"text":"a","kind":"text"}"#).unwrap(), Run::new("a"));
    assert_eq!(serde_json::from_str::<TabStop>(r#"{"position":10}"#).unwrap(), TabStop { pos: 10.0, align: TabAlign::Left });
    let body: TextBody = serde_json::from_str(r#"{"autofit":{"kind":"shrink","fontScale":0.8}}"#).unwrap();
    assert_eq!(body.autofit, Some(Autofit::Shrink { font_scale: 0.8, line_spacing_reduction: 0.0 }));
    assert_eq!(body.resolved_insets(), TextBody::DEFAULT_INSETS);
}

#[test]
fn t12_frames_paragraphs_and_runs_inherit() {
    let master = TextBody {
        vertical_align: Some(VerticalAlign::Bottom),
        insets: [Some(1.0), Some(2.0), Some(3.0), Some(4.0)],
        wrap: Some(true),
        raw_scene3d: Some("<a:scene3d/>".into()),
        ..Default::default()
    };
    let mut own = TextBody { insets: [None, Some(9.0), None, None], paragraphs: vec![Paragraph::plain("x")], ..Default::default() };
    own.inherit(&master);
    assert_eq!((own.vertical_align, own.insets, own.wrap), (Some(VerticalAlign::Bottom), [Some(1.0), Some(9.0), Some(3.0), Some(4.0)], Some(true)));
    assert_eq!(own.raw_scene3d.as_deref(), Some("<a:scene3d/>"));
    assert_eq!(own.paragraphs, vec![Paragraph::plain("x")], "paragraphs are not inherited");
    assert!(own.frame().paragraphs.is_empty());
    let mut run = RunProps { bold: Some(true), ..Default::default() };
    run.inherit(&RunProps { bold: Some(false), font_size: Some(18.0), ..Default::default() });
    assert_eq!(run, RunProps { bold: Some(true), font_size: Some(18.0), ..Default::default() });
    let mut para = ParaProps { indent: Some(0.0), ..Default::default() };
    para.inherit(&ParaProps { indent: Some(-18.0), margin_left: Some(18.0), ..Default::default() });
    assert_eq!((para.indent, para.margin_left), (Some(0.0), Some(18.0)));
}

#[test]
fn t12_run_marks_are_the_run_properties() {
    // Every member a run's properties write is a mark of the same name, and every mark is one.
    let all: RunProps = serde_json::from_str(
        r##"{"fontFamily":"a","fontFamilyEastAsian":"a","fontFamilyComplexScript":"a","fontFamilySymbol":"a","fontSize":1,"bold":true,"italic":true,"underline":"double","underlineColor":{"theme":"text1"},"strikethrough":"single","baseline":0.3,"caps":"all","spacing":1,"kerningFrom":1,"fill":{"none":true},"stroke":{"none":true},"highlight":{"theme":"text1"},"link":{"kind":"url","url":"u"},"language":"en","effects":{},"proofing":false}"##,
    )
    .unwrap();
    let mut written: BTreeSet<String> = all.to_marks().into_keys().collect();
    written.insert("color".into());
    // A theme font is the other form of the three font families.
    let themed: RunProps = serde_json::from_str(r#"{"themeFont":"major","themeFontEastAsian":"minor","themeFontComplexScript":"major"}"#).unwrap();
    written.extend(themed.to_marks().into_keys());
    let marks: BTreeSet<String> = RUN_MARKS.iter().map(|m| m.name.to_string()).collect();
    assert_eq!(written, marks);
    assert_eq!(RUN_MARKS.len(), marks.len(), "one entry per mark");
    // The marks doc, sheet and slide all declare (plan 2026-12-05, section 3, and the underline's
    // style).
    let shared: Vec<&str> = RUN_MARKS.iter().filter(|m| m.shared).map(|m| m.name).collect();
    assert_eq!(
        shared,
        [
            "fontFamily",
            "fontFamilyEastAsian",
            "fontFamilyComplexScript",
            "themeFont",
            "themeFontEastAsian",
            "themeFontComplexScript",
            "fontSize",
            "bold",
            "italic",
            "underline",
            "strikethrough",
            "baseline",
            "color",
            "highlight",
            "link",
            "language"
        ]
    );
    assert_eq!(run_mark("color").unwrap().definition(), serde_json::json!({ "expand": "after", "type": "kdm.Color" }));
    assert_eq!(run_mark("link").unwrap().definition(), serde_json::json!({ "expand": "none", "type": "office.Hyperlink" }));
    assert_eq!(run_mark("bold").unwrap().definition(), serde_json::json!({ "expand": "after" }));
    assert_eq!(run_mark("fontSize").unwrap().value, MarkValue::Number("pt"));
    assert!(run_mark("seg").is_none());
    // Properties to marks and back; a kit's own marks are ignored; a mark that does not read is
    // refused, by name.
    let props = RunProps {
        bold: Some(true),
        font_size: Some(18.0),
        underline: Some(Underline::Double),
        fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent1))),
        link: Some(Hyperlink::url("https://kition.ai")),
        ..Default::default()
    };
    let marks = props.to_marks();
    assert_eq!(
        serde_json::to_value(&marks).unwrap(),
        serde_json::json!({ "bold": true, "color": { "theme": "accent1" }, "link": { "kind": "url", "url": "https://kition.ai" }, "fontSize": 18.0, "underline": "double" })
    );
    let mut with_own = marks.clone();
    with_own.insert("seg".into(), serde_json::json!(1));
    assert_eq!(RunProps::from_marks(with_own.iter().map(|(k, v)| (k.as_str(), v))).unwrap(), props);
    let bad = BTreeMap::from([("bold".to_string(), serde_json::json!(true)), ("fontSize".to_string(), serde_json::json!("big"))]);
    let error = RunProps::from_marks(bad.iter().map(|(k, v)| (k.as_str(), v))).unwrap_err();
    assert!(error.0.contains("`fontSize`"), "{error}");
}

#[test]
fn t12_described_text_reads_as_stored_text_unchanged() {
    described_reads_as_stored(&model::TextBody::default());
    described_reads_as_stored(&model::TextBody::plain("one\ntwo"));
    let accent = model::Color { mods: vec![ColorMod::LumMod(75_000)], ..model::Color::theme(SchemeSlot::Accent1) };
    let full = model::TextBody {
        paragraphs: vec![
            model::Paragraph {
                align: Some(model::Align::Justify),
                align_last: Some(model::AlignLast::Center),
                justify_by: Some(model::JustifyBy::Kashida),
                runs: vec![
                    model::Run { text: "Q3".into(), font_size: Some(18.0), bold: Some(true), ..Default::default() },
                    model::Run {
                        text: " up".into(),
                        font_family: Some("Inter".into()),
                        italic: Some(false),
                        underline: Some(Underline::Single),
                        color: Some(accent),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            model::Paragraph {
                align: Some(model::Align::Auto),
                runs: vec![model::Run { text: "x".into(), underline: Some(Underline::None), ..Default::default() }],
                ..Default::default()
            },
            model::Paragraph { align: None, runs: vec![model::Run { text: "y".into(), ..Default::default() }], ..Default::default() },
        ],
        vertical_align: model::VerticalAlign::Bottom,
        insets: [0.0, 1.5, 0.0, 1.5],
        wrap: false,
        autofit: model::Autofit::Shrink { font_scale: 0.75, line_spacing_reduction: 0.2 },
        warp: Some(Warp { preset: "textWave1".into(), adjust: BTreeMap::from([("adj1".to_string(), 12500.0)]) }),
        ..Default::default()
    };
    described_reads_as_stored(&full);
    // A paragraph in full: indents, spacing, a bullet or a number, and its level.
    let listed = model::TextBody {
        paragraphs: vec![
            model::Paragraph {
                indent_left: Some(18.0),
                indent_right: Some(6.0),
                indent_first_line: Some(-18.0),
                line_spacing: Some(model::Spacing::Lines { value: 1.25 }),
                space_before: Some(model::Spacing::Points { value: 6.0 }),
                space_after: Some(model::Spacing::Auto),
                bullet: Some(model::Bullet::Char { char: "•".into() }),
                level: Some(1),
                runs: vec![model::Run { text: "first".into(), ..Default::default() }],
                ..Default::default()
            },
            model::Paragraph {
                bullet: Some(model::Bullet::AutoNum { scheme: "arabicPeriod".into(), start_at: 3 }),
                line_spacing: Some(model::Spacing::AtLeast { value: 14.0 }),
                runs: vec![model::Run { text: "second".into(), ..Default::default() }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    described_reads_as_stored(&listed);
    // The example of `KitDrawing` DR1, as `drawing.describe` writes it.
    let example: model::DrawingObject = serde_json::from_value(serde_json::json!({
        "frame": { "x": 72, "y": 144, "width": 216, "height": 108 },
        "geometry": { "preset": "ellipse", "adjust": {} },
        "text": {
            "paragraphs": [{ "align": "center", "runs": [{ "text": "Q3", "fontSize": 18, "bold": true }] }],
            "verticalAlign": "center",
            "insets": { "left": 7.2, "top": 3.6, "right": 7.2, "bottom": 3.6 }
        }
    }))
    .unwrap();
    described_reads_as_stored(&example.text.unwrap());
}

#[test]
fn t12_model_text_converts_both_ways() {
    let described = model::TextBody {
        paragraphs: vec![model::Paragraph {
            align: Some(model::Align::Right),
            align_last: None,
            justify_by: None,
            runs: vec![model::Run {
                text: "Q3".into(),
                font_family: Some("Inter".into()),
                font_size: Some(18.0),
                bold: Some(true),
                italic: Some(true),
                underline: Some(Underline::Single),
                color: Some(model::Color::theme(SchemeSlot::Accent2)),
                ..Default::default()
            }],
            ..Default::default()
        }],
        vertical_align: model::VerticalAlign::Center,
        insets: [1.0, 2.0, 3.0, 4.0],
        wrap: false,
        autofit: model::Autofit::Resize,
        warp: None,
        ..Default::default()
    };
    let stored = TextBody::try_from(&described).unwrap();
    assert_eq!(stored.paragraphs[0].runs[0].props.fill, Some(Fill::Solid(Color::theme(SchemeSlot::Accent2))));
    assert_eq!(stored.paragraphs[0].runs[0].props.underline, Some(Underline::Single));
    assert_eq!(
        (stored.vertical_align, stored.insets, stored.wrap),
        (Some(VerticalAlign::Center), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)], Some(false))
    );
    assert_eq!(model::TextBody::try_from(&stored).unwrap(), described);
    // Described from the stored text: defaults for what is not set, a break as U+000B, what the
    // description has no word for left out.
    let described = model::TextBody::try_from(&two_paragraphs()).unwrap();
    assert_eq!((described.vertical_align, described.insets, described.wrap), (model::VerticalAlign::Center, [7.2, 3.6, 7.2, 3.6], true));
    assert_eq!(described.autofit, model::Autofit::Shrink { font_scale: 0.9, line_spacing_reduction: 0.1 });
    assert_eq!(described.text(), "Revenue up 12%\n3\u{b}Q3");
    let up = &described.paragraphs[0].runs[1];
    assert_eq!((up.underline, up.italic, up.color.as_ref()), (Some(Underline::Double), Some(true), None), "a gradient paint has no described colour");
    assert_eq!(described.paragraphs[0].runs[0].color, Some(model::Color::theme(SchemeSlot::Accent1)));
    let auto = TextBody {
        paragraphs: vec![Paragraph {
            props: ParaProps {
                align: Some(Align::Justify),
                align_last: Some(AlignLast::Justify),
                justify_by: Some(JustifyBy::Character),
                ..Default::default()
            },
            runs: vec![Run::with("a", RunProps { fill: Some(Fill::Solid(Color::auto())), underline: Some(Underline::None), ..Default::default() })],
            ..Default::default()
        }],
        vertical_align: Some(VerticalAlign::Justified),
        ..Default::default()
    };
    let described = model::TextBody::try_from(&auto).unwrap();
    let p = &described.paragraphs[0];
    assert_eq!((p.align, p.align_last, p.justify_by), (Some(Align::Justify), Some(AlignLast::Justify), Some(JustifyBy::Character)), "as stored");
    assert_eq!(described.vertical_align, model::VerticalAlign::Top);
    assert_eq!((described.paragraphs[0].runs[0].color.as_ref(), described.paragraphs[0].runs[0].underline), (None, Some(Underline::None)));
    // A theme slot no theme has is no colour: the description refuses it where it is read.
    assert!(serde_json::from_value::<model::Run>(serde_json::json!({ "text": "", "color": { "theme": "accent9" } })).is_err());
}

/// A written run takes the fonts of every script in the members and words the stored run reads
/// them in (one way per thing, 2026-12-10): `fontFamilyEastAsian`, `fontFamilyComplexScript`,
/// `themeFontEastAsian` and `themeFontComplexScript` store as the stored run holds them and are
/// described back the same; a family and a theme font of one script together, or a script's own
/// theme font named by script, are refused.
#[test]
fn t12_a_written_run_takes_the_fonts_of_every_script_as_stored() {
    let written: model::Run = serde_json::from_value(serde_json::json!({
        "text": "季度",
        "fontFamily": "Inter",
        "fontFamilyEastAsian": "Noto Sans SC",
        "themeFontComplexScript": "minorEastAsian"
    }))
    .unwrap();
    let body = model::TextBody { paragraphs: vec![model::Paragraph { runs: vec![written.clone()], ..Default::default() }], ..Default::default() };
    let stored = TextBody::try_from(&body).unwrap();
    let props = &stored.paragraphs[0].runs[0].props;
    assert_eq!(
        (props.font_family.as_deref(), props.font_family_east_asian.as_deref(), props.font_family_complex_script.as_deref()),
        (Some("Inter"), Some("Noto Sans SC"), Some("+mn-ea"))
    );
    let marks = serde_json::to_value(props).unwrap();
    assert_eq!((marks["fontFamilyEastAsian"].as_str(), marks["themeFontComplexScript"].as_str()), (Some("Noto Sans SC"), Some("minorEastAsian")));
    assert_eq!(model::TextBody::try_from(&stored).unwrap().paragraphs[0].runs[0], written, "described back as written");
    // A run read with theme fonts of the East Asian script is described in the stored words.
    let themed = TextBody {
        paragraphs: vec![Paragraph {
            runs: vec![Run::with(
                "x",
                RunProps { font_family: Some("+mn-lt".into()), font_family_east_asian: Some("+mn-ea".into()), ..Default::default() },
            )],
            ..Default::default()
        }],
        ..Default::default()
    };
    let run = &model::TextBody::try_from(&themed).unwrap().paragraphs[0].runs[0];
    let run = serde_json::to_value(run).unwrap();
    assert_eq!((run["themeFont"].as_str(), run["themeFontEastAsian"].as_str()), (Some("minor"), Some("minor")), "{run}");
    for wrong in [
        serde_json::json!({ "text": "a", "fontFamilyEastAsian": "Noto Sans SC", "themeFontEastAsian": "minor" }),
        serde_json::json!({ "text": "a", "themeFontEastAsian": "minorEastAsian" }),
        serde_json::json!({ "text": "a", "fontFamilyEastAsian": "+mn-ea" }),
    ] {
        let run: model::Run = serde_json::from_value(wrong.clone()).unwrap();
        let body = model::TextBody { paragraphs: vec![model::Paragraph { runs: vec![run], ..Default::default() }], ..Default::default() };
        assert!(TextBody::try_from(&body).is_err(), "{wrong}");
    }
}

/// `KitModel` M31: a run mark's definition says what its value is, so a schema built from
/// `RUN_MARKS` describes its numbers (with their unit) and its words as well as its shared types.
#[test]
fn t12_run_mark_definitions_describe_numbers_and_words() {
    assert_eq!(run_mark("fontSize").unwrap().definition(), serde_json::json!({ "expand": "after", "unit": "pt" }));
    assert_eq!(run_mark("baseline").unwrap().definition(), serde_json::json!({ "expand": "after", "unit": "ratio" }));
    assert_eq!(run_mark("strikethrough").unwrap().definition(), serde_json::json!({ "expand": "after", "values": ["none", "single", "double"] }));
    let words: Vec<&str> = Underline::WORDS.to_vec();
    assert_eq!(run_mark("underline").unwrap().definition(), serde_json::json!({ "expand": "after", "values": words }));
    for mark in RUN_MARKS {
        let def = mark.definition();
        match mark.value {
            MarkValue::Number(unit) => assert_eq!(def["unit"], unit, "{}", mark.name),
            MarkValue::Words(words) => assert_eq!(def["values"], serde_json::json!(words), "{}", mark.name),
            MarkValue::Type(name) => assert_eq!(def["type"], name, "{}", mark.name),
            MarkValue::Bool | MarkValue::Text => assert_eq!(def.as_object().map(serde_json::Map::len), Some(1), "{}", mark.name),
        }
    }
}

/// `RunMark::complete_definition` describes every run mark, the booleans and strings too.
#[test]
fn t12_complete_run_mark_definitions_describe_every_mark() {
    assert_eq!(run_mark("bold").unwrap().complete_definition(), serde_json::json!({ "expand": "after", "kind": "boolean" }));
    assert_eq!(run_mark("fontFamily").unwrap().complete_definition(), serde_json::json!({ "expand": "after", "kind": "string" }));
    assert_eq!(run_mark("fontSize").unwrap().complete_definition(), run_mark("fontSize").unwrap().definition());
    let marks: serde_json::Map<String, serde_json::Value> = RUN_MARKS.iter().map(|m| (m.name.to_owned(), m.complete_definition())).collect();
    let schema = serde_json::json!({ "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "A", "types": { "A": { "fields": { "text": { "kind": "text", "marks": marks } } } } });
    let schema = kition_kdm::Schema::parse(&schema.to_string()).unwrap();
    assert!(schema.undescribed().is_empty(), "{:?}", schema.undescribed());
}

/// Line spacing is a number of lines, `{"points": n}` (exactly) or `{"atLeast": n}` (vocabulary
/// 7.1-54, 7.1-59); the tagged form is no longer read, and an error lists the three forms.
#[test]
fn spacing_is_a_number_of_lines_points_or_at_least() {
    same(&Spacing::Lines { value: 1.25 }, "1.25");
    same(&Spacing::Points { value: 18.0 }, r#"{"points":18.0}"#);
    same(&Spacing::AtLeast { value: 14.0 }, r#"{"atLeast":14.0}"#);
    for bad in [
        r#"{"kind":"lines","value":1.2}"#,
        r#"{"points":"18"}"#,
        r#"{"points":18,"lines":1}"#,
        r#""1.25""#,
        r#"{"atLeast":"14"}"#,
        r#"{"atLeast":14,"points":14}"#,
        r#"{"atleast":14}"#,
    ] {
        let error = serde_json::from_str::<Spacing>(bad).unwrap_err().to_string();
        assert!(
            error.contains(r#"a number of lines (1.25; 1 is single), {"points": n} (exactly n pt) or {"atLeast": n} (at least n pt)"#),
            "{bad}: {error}"
        );
    }
}

/// A paragraph's line spacing takes lines, points or a least size; its space before and after
/// take lines, points or the automatic space, and `{"atLeast": n}` there is refused with the forms
/// it takes. Each reads back as written.
#[test]
fn paragraph_spacing_reads_back_as_written() {
    let props = ParaProps {
        line_spacing: Some(Spacing::AtLeast { value: 14.0 }),
        space_before: Some(Spacing::Points { value: 6.0 }),
        space_after: Some(Spacing::Lines { value: 0.5 }),
        ..Default::default()
    };
    same(&props, r#"{"lineSpacing":{"atLeast":14.0},"spaceBefore":{"points":6.0},"spaceAfter":0.5}"#);
    let written = serde_json::to_value(&props).unwrap();
    let read: ParaProps = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), written);
    for member in ["spaceBefore", "spaceAfter"] {
        let error = serde_json::from_str::<ParaProps>(&format!(r#"{{"{member}":{{"atLeast":6}}}}"#)).unwrap_err().to_string();
        assert!(
            error.contains(
                r#"a space before or after a paragraph is a number of lines (0.5), {"points": n} (exactly n pt) or {"auto": true} (the application's automatic space), not {"atLeast":6}"#
            ),
            "{error}"
        );
    }
    let cleared: ParaProps = serde_json::from_str(r#"{"spaceBefore":null}"#).unwrap();
    assert_eq!(cleared.space_before, None);
}

/// A numbering style and a pattern preset are plain words (vocabulary 7.1-55): a DrawingML code is
/// refused with the word it stands for and every word listed, and each code maps to one word.
#[test]
fn numbering_styles_and_pattern_presets_are_words() {
    use crate::drawingml::{
        NUMBERING_STYLES, PATTERN_PRESETS, numbering_style_from_ooxml, numbering_style_ooxml, pattern_preset_from_ooxml, pattern_preset_ooxml,
    };
    for (word, code) in NUMBERING_STYLES {
        assert_eq!((numbering_style_ooxml(word), numbering_style_from_ooxml(code)), (Some(code), Some(word)));
        same(&Bullet::AutoNum { scheme: word.into(), start_at: 1 }, &format!(r#"{{"kind":"numbered","scheme":"{word}"}}"#));
    }
    for (word, code) in PATTERN_PRESETS {
        assert_eq!((pattern_preset_ooxml(word), pattern_preset_from_ooxml(code)), (Some(code), Some(word)));
        let fill: super::fill::Fill =
            serde_json::from_str(&format!(r##"{{"pattern":{{"preset":"{word}","fg":{{"rgb":"#000000"}},"bg":{{"rgb":"#FFFFFF"}}}}}}"##)).unwrap();
        assert!(matches!(fill, super::fill::Fill::Pattern(ref p) if p.preset == word));
    }
    let words = |table: &[(&str, &str)]| table.iter().map(|(w, _)| *w).collect::<std::collections::BTreeSet<_>>().len();
    assert_eq!((words(&NUMBERING_STYLES), words(&PATTERN_PRESETS)), (NUMBERING_STYLES.len(), PATTERN_PRESETS.len()), "one word each");
    let error = serde_json::from_str::<Bullet>(r#"{"kind":"numbered","scheme":"romanUcPeriod"}"#).unwrap_err().to_string();
    assert!(error.starts_with("`romanUcPeriod` is not a numbering style (write `upperRomanPeriod`): one of lowerLetterParenBoth, "), "{error}");
    let error = serde_json::from_str::<super::fill::Fill>(r##"{"pattern":{"preset":"pct50","fg":{"rgb":"#000000"},"bg":{"rgb":"#FFFFFF"}}}"##)
        .unwrap_err()
        .to_string();
    assert!(error.contains("`pct50` is not a pattern preset (write `percent50`): one of percent5, "), "{error}");
}

/// A paragraph's alignment (vocabulary 7.1-60, 7.1-63): `align` is one of five words, a justified
/// paragraph's last line is `alignLast` and its means `justifyBy`; each reads back as written,
/// the three are inherited together, `auto` is described as drawn, and a word that is not one of
/// them is refused with the words listed (the old `justifyLow` and `distributed` with how to
/// write them now).
#[test]
fn paragraph_alignment_reads_back_as_written() {
    for align in Align::ALL {
        same(&ParaProps { align: Some(align), ..Default::default() }, &format!(r#"{{"align":"{}"}}"#, align.name()));
    }
    for last in AlignLast::ALL {
        let props = ParaProps { align: Some(Align::Justify), align_last: Some(last), ..Default::default() };
        same(&props, &format!(r#"{{"align":"justify","alignLast":"{}"}}"#, last.name()));
    }
    for by in JustifyBy::ALL {
        let props = ParaProps { align: Some(Align::Justify), justify_by: Some(by), ..Default::default() };
        same(&props, &format!(r#"{{"align":"justify","justifyBy":"{}"}}"#, by.name()));
    }
    let every =
        ParaProps { align: Some(Align::Justify), align_last: Some(AlignLast::Justify), justify_by: Some(JustifyBy::Character), ..Default::default() };
    let written = serde_json::to_value(&every).unwrap();
    let read: ParaProps = serde_json::from_value(written.clone()).unwrap();
    assert_eq!((serde_json::to_value(&read).unwrap(), &read), (written, &every));

    // Inherited together: a paragraph that sets `align` keeps its own last line and means.
    let mut own = ParaProps { align: Some(Align::Center), ..Default::default() };
    own.inherit(&every);
    assert_eq!((own.align, own.align_last, own.justify_by), (Some(Align::Center), None, None));
    let mut bare = ParaProps::default();
    bare.inherit(&every);
    assert_eq!((bare.align, bare.align_last, bare.justify_by), (every.align, every.align_last, every.justify_by));

    // The description gives the three as stored, and a description written back changes nothing.
    for props in [
        every.clone(),
        ParaProps { align: Some(Align::Auto), rtl: Some(true), ..Default::default() },
        ParaProps { align: Some(Align::Justify), justify_by: Some(JustifyBy::Kashida), ..Default::default() },
        ParaProps { align: Some(Align::Center), ..Default::default() },
    ] {
        let stored =
            TextBody { paragraphs: vec![Paragraph { props: props.clone(), runs: vec![Run::new("a")], ..Default::default() }], ..Default::default() };
        let described = model::TextBody::try_from(&stored).unwrap();
        let p = &described.paragraphs[0];
        assert_eq!((p.align, p.align_last, p.justify_by), (props.align, props.align_last, props.justify_by));
        let json = serde_json::to_value(&described).unwrap();
        let read: model::TextBody = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(read, described);
        let back = TextBody::try_from(&read).unwrap();
        let again = model::TextBody::try_from(&back).unwrap();
        assert_eq!(serde_json::to_value(&again).unwrap(), json, "written back unchanged");
        let b = &back.paragraphs[0].props;
        assert_eq!((b.align, b.align_last, b.justify_by), (props.align, props.align_last, props.justify_by));
    }

    for (bad, member) in [
        (r#"{"align":"justifyLow"}"#, "align"),
        (r#"{"align":"distributed"}"#, "align"),
        (r#"{"align":"just"}"#, "align"),
        (r#"{"align":"centre"}"#, "align"),
        (r#"{"alignLast":"auto"}"#, "alignLast"),
        (r#"{"alignLast":"dist"}"#, "alignLast"),
        (r#"{"justifyBy":"distribute"}"#, "justifyBy"),
        (r#"{"justifyBy":"interWord"}"#, "justifyBy"),
    ] {
        let error = serde_json::from_str::<ParaProps>(bad).unwrap_err().to_string();
        assert!(error.contains(&format!("a paragraph's `{member}` is one of ")), "{bad}: {error}");
    }
    let error = serde_json::from_str::<ParaProps>(r#"{"align":"distributed"}"#).unwrap_err().to_string();
    assert!(
        error.contains(
            r#"a paragraph's `align` is one of auto, left, center, right, justify (every line justified, the last one too: {"align": "justify", "alignLast": "justify", "justifyBy": "character"}; with kashida: {"align": "justify", "justifyBy": "kashida"}), not `distributed`"#
        ),
        "{error}"
    );
    let error = serde_json::from_str::<ParaProps>(r#"{"justifyBy":"distribute"}"#).unwrap_err().to_string();
    assert!(error.contains("a paragraph's `justifyBy` is one of space (the default), character, kashida, not `distribute`"), "{error}");
    let error = serde_json::from_str::<ParaProps>(r#"{"alignLast":"auto"}"#).unwrap_err().to_string();
    assert!(error.contains("a paragraph's `alignLast` is one of left, center, right, justify, not `auto`"), "{error}");
}

/// A date field (vocabulary 7.1-65, 7.1-67) is `"field": "dateTime"` with a Unicode date pattern
/// in `format`, left out for the language's short date; each reads back as written. A file
/// format's code as the field type, a `format` on another field, an empty pattern and a `format`
/// outside a field are refused, saying how to write it.
#[test]
fn date_fields_read_back_as_written() {
    let field = |format: Option<&str>| Run {
        text: "March 3, 2025".into(),
        kind: RunKind::Field { field: "dateTime".into(), format: format.map(str::to_owned) },
        props: RunProps { lang: Some("en-US".into()), ..Default::default() },
    };
    same(&field(None), r#"{"text":"March 3, 2025","kind":"field","field":"dateTime","language":"en-US"}"#);
    same(&field(Some("MMMM d, yyyy")), r#"{"text":"March 3, 2025","kind":"field","field":"dateTime","format":"MMMM d, yyyy","language":"en-US"}"#);
    let written = serde_json::to_value(field(Some("yyyy年M月d日"))).unwrap();
    let read: Run = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), written);
    for (bad, says) in [
        (r#"{"text":"x","kind":"field","field":"datetime4"}"#, r#"a date field {"field": "dateTime", "format": "#),
        (r#"{"text":"x","kind":"field","field":"datetime"}"#, r#"a date field {"field": "dateTime", "format": "#),
        (r#"{"text":"x","kind":"field","field":"slidenum"}"#, r#"the slide number is {"field": "slideNumber"}"#),
        (
            r#"{"text":"x","kind":"field","field":"slideNumber","format":"M/d/yyyy"}"#,
            r#"a run's `format` goes with `"field": "dateTime"`, not `slideNumber`"#,
        ),
        (r#"{"text":"x","kind":"field","field":"dateTime","format":" "}"#, "a date field's `format` is a Unicode date pattern"),
        (r#"{"text":"x","format":"M/d/yyyy"}"#, "go with `\"kind\": \"field\"`"),
    ] {
        let error = serde_json::from_str::<Run>(bad).unwrap_err().to_string();
        assert!(error.contains(says), "{bad}: {error}");
    }
}

/// One way per thing (2026-12-09): a text body, a paragraph and a run are stored in full words,
/// a hyperlink to a page or a place in a workbook is one of `office.Hyperlink`'s kinds, and the
/// file formats' names they were once written in are refused.
#[test]
fn text_members_are_stored_in_full_words() {
    same(
        &Hyperlink { action: Action::Page { page: "page:2".into() }, tooltip: String::new(), highlight_click: false },
        r#"{"kind":"page","page":"page:2"}"#,
    );
    same(
        &Hyperlink { action: Action::Place { sheet: "sheet:1".into(), range: Some("B2:C5".into()) }, tooltip: String::new(), highlight_click: false },
        r#"{"kind":"place","sheet":"sheet:1","range":"B2:C5"}"#,
    );
    same(
        &Hyperlink { action: Action::Place { sheet: "sheet:1".into(), range: None }, tooltip: String::new(), highlight_click: false },
        r#"{"kind":"place","sheet":"sheet:1"}"#,
    );
    // A link names a slide, a page or a sheet by its part id, one form: a bare number is refused.
    for bare in [r#"{"kind":"slide","slide":"3"}"#, r#"{"kind":"page","page":"2"}"#, r#"{"kind":"place","sheet":"1"}"#] {
        assert!(serde_json::from_str::<Hyperlink>(bare).is_err(), "{bare}");
    }
    same(&ParaProps { space_before: Some(Spacing::Auto), ..Default::default() }, r#"{"spaceBefore":{"auto":true}}"#);
    same(&TextBody { vertical_align: Some(VerticalAlign::Justified), ..Default::default() }, r#"{"paragraphs":[],"verticalAlign":"justify"}"#);
    same(&TextBody { direction: Some(TextDirection::StackedRtl), ..Default::default() }, r#"{"paragraphs":[],"textDirection":"stackedRightToLeft"}"#);
    for bad in [
        r#"{"paragraphs":[],"verticalAlign":"justified"}"#,
        r#"{"paragraphs":[],"direction":"vertical"}"#,
        r#"{"paragraphs":[],"textDirection":"stackedRtl"}"#,
        r#"{"paragraphs":[],"rtlColumns":true}"#,
        r#"{"paragraphs":[],"compatLineSpacing":true}"#,
        r#"{"paragraphs":[{"lineSpacing":{"auto":true},"runs":[]}]}"#,
        r#"{"paragraphs":[],"listStyle":{"levels":{"1":{"para":{"align":"left"}}}}}"#,
        r#"{"paragraphs":[],"listStyle":{"defaultLevel":{"run":{"bold":true}}}}"#,
    ] {
        assert!(serde_json::from_str::<TextBody>(bad).is_err(), "{bad}");
    }
    // A paragraph's properties under their old names are refused.
    for old in [r#"{"marginLeft":18}"#, r#"{"indent":-18}"#, r#"{"rtl":true}"#, r#"{"fontAlign":"top"}"#, r#"{"hangingPunct":true}"#] {
        assert!(serde_json::from_str::<ParaProps>(old).is_err(), "{old}");
    }
}
