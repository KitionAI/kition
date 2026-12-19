// Copied from kition-sdk crates/kition-office-core/src/drawingml.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! DrawingML colours the Office kits read alike (charts, smart graphics, shapes): a colour element with
//! its modifiers applied, its opacity, and the paint of a fill or line (solid, the first stop of
//! a gradient, a pattern's foreground) or a gradient's stops. Generic over the kit's XML tree
//! ([`crate::xml::Xml`]).
//!
//! It is also where a colour's stored words meet DrawingML's spelling: the theme slots
//! ([`scheme_slot_ooxml`], `dark1` is `dk1`) and the preset colour names
//! ([`preset_color_ooxml`], `lightGray` is `ltGray`). The other stored enums give their DrawingML
//! words with their own `ooxml` and `from_ooxml` (`DashPreset::ooxml`, `RectAlign::ooxml`…), and
//! a paragraph spacing its `a:spcPct` or `a:spcPts` element ([`spacing_ooxml`]), and a paragraph's
//! `align`, `alignLast` and `justifyBy` together their `algn` ([`paragraph_align_ooxml`]).

use kition_kdm::color::{Rgb, SchemeSlot};

use crate::stored::{Align, AlignLast, JustifyBy, Spacing, quant};
use crate::xml::Xml;

/// The default Office theme's colours by slot: dk1, lt1, dk2, lt2, accent1..6, hlink, folHlink.
pub const THEME: [Rgb; 12] = [
    Rgb(0x00, 0x00, 0x00),
    Rgb(0xFF, 0xFF, 0xFF),
    Rgb(0x0E, 0x28, 0x41),
    Rgb(0xE8, 0xE8, 0xE8),
    Rgb(0x15, 0x60, 0x82),
    Rgb(0xE9, 0x71, 0x32),
    Rgb(0x19, 0x6B, 0x24),
    Rgb(0x0F, 0x9E, 0xD5),
    Rgb(0xA0, 0x2B, 0x93),
    Rgb(0x4E, 0xA7, 0x2E),
    Rgb(0x46, 0x78, 0x86),
    Rgb(0x96, 0x60, 0x7D),
];

/// An integer attribute (a whole or decimal number, rounded).
fn int(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() || t.len() > 40 {
        return None;
    }
    if let Ok(v) = t.parse::<i64>() {
        return Some(v);
    }
    let v: f64 = t.parse().ok()?;
    v.is_finite().then(|| v.round().clamp(i64::MIN as f64, i64::MAX as f64) as i64)
}

/// Theme colour `i` (0 dk1, 1 lt1, 2 dk2, 3 lt2, 4..9 accent1..6, 10 hlink, 11 folHlink), falling
/// back to the default theme.
pub fn slot(theme: &[Rgb], i: usize) -> Rgb {
    theme.get(i).or_else(|| THEME.get(i)).copied().unwrap_or(Rgb(0, 0, 0))
}

/// The colour of a fill or line element: a solid colour, the first stop of a gradient, or the
/// foreground of a pattern. `None` for no fill and picture fills.
pub fn paint<E: Xml>(e: &E, theme: &[Rgb]) -> Option<Rgb> {
    match e.qname() {
        "a:gradFill" => e.qchild("a:gsLst").and_then(|l| l.qchild("a:gs")).and_then(|g| color(g, theme)),
        "a:pattFill" => e.qchild("a:fgClr").and_then(|c| color(c, theme)),
        "a:noFill" | "a:blipFill" => None,
        _ => color(e, theme),
    }
}

/// The fill of a `…Pr` or `a:ln` element (its first solid, gradient or pattern fill), as [`paint`].
pub fn fill_colour<E: Xml>(e: &E, theme: &[Rgb]) -> Option<Rgb> {
    let f = e.qels().find(|c| matches!(c.qname(), "a:solidFill" | "a:gradFill" | "a:pattFill"))?;
    paint(f, theme)
}

/// A gradient fill (`a:gradFill`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// (position 0..1, colour), at least two, in order.
    pub stops: Vec<(f32, Rgb)>,
    /// The `a:lin` angle, degrees clockwise.
    pub angle: f32,
    /// The `a:path` shape (`circle`, `rect`, `shape`) of a path gradient.
    pub path: Option<String>,
}

/// A gradient fill's stops (at most ten), its `a:lin` angle or `a:path` shape.
pub fn gradient<E: Xml>(e: &E, theme: &[Rgb]) -> Option<Gradient> {
    let mut stops: Vec<(f32, Rgb)> = e
        .qchild("a:gsLst")?
        .qels()
        .filter(|g| g.qname() == "a:gs")
        .take(10)
        .filter_map(|g| Some(((g.qattr("pos").and_then(int)? as f32 / 100_000.0).clamp(0.0, 1.0), color(g, theme)?)))
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if stops.len() < 2 {
        return None;
    }
    let angle = e.qchild("a:lin").and_then(|l| l.qattr("ang")).and_then(int).map_or(0.0, |a| (a as f32 / 60_000.0).rem_euclid(360.0));
    let path = e.qchild("a:path").and_then(|p| p.qattr("path")).filter(|p| matches!(*p, "circle" | "rect" | "shape")).map(str::to_string);
    Some(Gradient { stops, angle, path })
}

fn is_color<E: Xml>(e: &E) -> bool {
    matches!(e.qname(), "a:srgbClr" | "a:schemeClr" | "a:sysClr")
}

/// A colour element (`a:srgbClr`, `a:schemeClr`, `a:sysClr`), or the one inside `e`, with its
/// `lumMod` / `lumOff` / `tint` / `shade` applied in document order.
pub fn color<E: Xml>(e: &E, theme: &[Rgb]) -> Option<Rgb> {
    let c = if is_color(e) { e } else { e.qels().find(|c| is_color(*c))? };
    let base = match c.qname() {
        "a:srgbClr" => Rgb::parse(c.qattr("val")?)?,
        "a:schemeClr" => *theme.get(scheme_slot(c.qattr("val")?)?)?,
        "a:sysClr" => Rgb::parse(c.qattr("lastClr")?)?,
        _ => return None,
    };
    let val = |m: &E| m.qattr("val").and_then(int).map_or(0.0, |v| (v as f64 / 100_000.0).clamp(-10.0, 10.0));
    let mut rgb = base;
    for m in c.qels() {
        rgb = match m.qname() {
            "a:lumMod" => adjust_lum(rgb, |l| l * val(m)),
            "a:lumOff" => adjust_lum(rgb, |l| l + val(m)),
            "a:tint" => mix(rgb, 255.0, val(m)),
            "a:shade" => mix(rgb, 0.0, val(m)),
            _ => rgb,
        };
    }
    Some(rgb)
}

/// The opacity of a colour element (or the one inside `e`): its last `a:alpha`, 1 without one.
pub fn opacity<E: Xml>(e: &E) -> f64 {
    let Some(c) = (if is_color(e) { Some(e) } else { e.qels().find(|c| is_color(*c)) }) else { return 1.0 };
    c.qchildren("a:alpha").last().and_then(|a| a.qattr("val")).and_then(int).map_or(1.0, |v| (v as f64 / 100_000.0).clamp(0.0, 1.0))
}

/// `c` at `opacity` over a white page: how a translucent colour shows there.
pub fn over_white(c: Rgb, opacity: f64) -> Rgb {
    mix(c, 255.0, opacity)
}

/// Index into `Document::settings.theme_colors` (dk1, lt1, dk2, lt2, accent1..6, hlink, folHlink).
fn scheme_slot(name: &str) -> Option<usize> {
    Some(match name {
        "dk1" | "tx1" => 0,
        "lt1" | "bg1" => 1,
        "dk2" | "tx2" => 2,
        "lt2" | "bg2" => 3,
        "accent1" => 4,
        "accent2" => 5,
        "accent3" => 6,
        "accent4" => 7,
        "accent5" => 8,
        "accent6" => 9,
        "hlink" => 10,
        "folHlink" => 11,
        _ => return None,
    })
}

/// `tint` (towards `to` = 255) and `shade` (towards 0): `v` is the share of the original colour kept.
fn mix(c: Rgb, to: f64, v: f64) -> Rgb {
    let f = |x: u8| (x as f64 * v + to * (1.0 - v)).round().clamp(0.0, 255.0) as u8;
    Rgb(f(c.0), f(c.1), f(c.2))
}

fn adjust_lum(c: Rgb, f: impl Fn(f64) -> f64) -> Rgb {
    let (h, s, l) = to_hsl(c);
    from_hsl(h, s, f(l).clamp(0.0, 1.0))
}

fn to_hsl(c: Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let byte = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    if s == 0.0 {
        return Rgb(byte(l), byte(l), byte(l));
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |t: f64| {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        byte(v)
    };
    Rgb(channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
}

/// The DrawingML name of a theme colour slot (`ST_SchemeColorVal`): `dk1` for `dark1`,
/// `folHlink` for `followedHyperlink`, `phClr` for `placeholder`.
pub fn scheme_slot_ooxml(slot: SchemeSlot) -> &'static str {
    match slot {
        SchemeSlot::Dark1 => "dk1",
        SchemeSlot::Light1 => "lt1",
        SchemeSlot::Dark2 => "dk2",
        SchemeSlot::Light2 => "lt2",
        SchemeSlot::Accent1 => "accent1",
        SchemeSlot::Accent2 => "accent2",
        SchemeSlot::Accent3 => "accent3",
        SchemeSlot::Accent4 => "accent4",
        SchemeSlot::Accent5 => "accent5",
        SchemeSlot::Accent6 => "accent6",
        SchemeSlot::Hyperlink => "hlink",
        SchemeSlot::FollowedHyperlink => "folHlink",
        SchemeSlot::Background1 => "bg1",
        SchemeSlot::Text1 => "tx1",
        SchemeSlot::Background2 => "bg2",
        SchemeSlot::Text2 => "tx2",
        SchemeSlot::Placeholder => "phClr",
    }
}

/// The theme colour slot a DrawingML `val` names (`dk1`, `accent1`, `phClr`).
pub fn scheme_slot_from_ooxml(name: &str) -> Option<SchemeSlot> {
    SchemeSlot::ALL.into_iter().find(|slot| scheme_slot_ooxml(*slot) == name)
}

/// The pattern fill presets: each one's plain word and its DrawingML code
/// (`ST_PresetPatternVal`). The stored and described value is the word; the code is only read
/// and written by the Office codecs ([`pattern_preset_ooxml`], [`pattern_preset_from_ooxml`]).
pub const PATTERN_PRESETS: [(&str, &str); 54] = [
    ("percent5", "pct5"),
    ("percent10", "pct10"),
    ("percent20", "pct20"),
    ("percent25", "pct25"),
    ("percent30", "pct30"),
    ("percent40", "pct40"),
    ("percent50", "pct50"),
    ("percent60", "pct60"),
    ("percent70", "pct70"),
    ("percent75", "pct75"),
    ("percent80", "pct80"),
    ("percent90", "pct90"),
    ("horizontal", "horz"),
    ("vertical", "vert"),
    ("lightHorizontal", "ltHorz"),
    ("lightVertical", "ltVert"),
    ("darkHorizontal", "dkHorz"),
    ("darkVertical", "dkVert"),
    ("narrowHorizontal", "narHorz"),
    ("narrowVertical", "narVert"),
    ("dashedHorizontal", "dashHorz"),
    ("dashedVertical", "dashVert"),
    ("cross", "cross"),
    ("downwardDiagonal", "dnDiag"),
    ("upwardDiagonal", "upDiag"),
    ("lightDownwardDiagonal", "ltDnDiag"),
    ("lightUpwardDiagonal", "ltUpDiag"),
    ("darkDownwardDiagonal", "dkDnDiag"),
    ("darkUpwardDiagonal", "dkUpDiag"),
    ("wideDownwardDiagonal", "wdDnDiag"),
    ("wideUpwardDiagonal", "wdUpDiag"),
    ("dashedDownwardDiagonal", "dashDnDiag"),
    ("dashedUpwardDiagonal", "dashUpDiag"),
    ("diagonalCross", "diagCross"),
    ("smallCheck", "smCheck"),
    ("largeCheck", "lgCheck"),
    ("smallGrid", "smGrid"),
    ("largeGrid", "lgGrid"),
    ("dottedGrid", "dotGrid"),
    ("smallConfetti", "smConfetti"),
    ("largeConfetti", "lgConfetti"),
    ("horizontalBrick", "horzBrick"),
    ("diagonalBrick", "diagBrick"),
    ("solidDiamond", "solidDmnd"),
    ("outlinedDiamond", "openDmnd"),
    ("dottedDiamond", "dotDmnd"),
    ("plaid", "plaid"),
    ("sphere", "sphere"),
    ("weave", "weave"),
    ("divot", "divot"),
    ("shingle", "shingle"),
    ("wave", "wave"),
    ("trellis", "trellis"),
    ("zigZag", "zigZag"),
];

/// The automatic numbering styles: each one's plain word and its DrawingML code
/// (`ST_TextAutonumberScheme`). The stored and described value is the word; the code is only
/// read and written by the Office codecs ([`numbering_style_ooxml`],
/// [`numbering_style_from_ooxml`]).
pub const NUMBERING_STYLES: [(&str, &str); 41] = [
    ("lowerLetterParenBoth", "alphaLcParenBoth"),
    ("upperLetterParenBoth", "alphaUcParenBoth"),
    ("lowerLetterParenRight", "alphaLcParenR"),
    ("upperLetterParenRight", "alphaUcParenR"),
    ("lowerLetterPeriod", "alphaLcPeriod"),
    ("upperLetterPeriod", "alphaUcPeriod"),
    ("arabicParenBoth", "arabicParenBoth"),
    ("arabicParenRight", "arabicParenR"),
    ("arabicPeriod", "arabicPeriod"),
    ("arabicPlain", "arabicPlain"),
    ("lowerRomanParenBoth", "romanLcParenBoth"),
    ("upperRomanParenBoth", "romanUcParenBoth"),
    ("lowerRomanParenRight", "romanLcParenR"),
    ("upperRomanParenRight", "romanUcParenR"),
    ("lowerRomanPeriod", "romanLcPeriod"),
    ("upperRomanPeriod", "romanUcPeriod"),
    ("circledNumberDoubleBytePlain", "circleNumDbPlain"),
    ("circledNumberWingdingsBlackPlain", "circleNumWdBlackPlain"),
    ("circledNumberWingdingsWhitePlain", "circleNumWdWhitePlain"),
    ("arabicDoubleBytePeriod", "arabicDbPeriod"),
    ("arabicDoubleBytePlain", "arabicDbPlain"),
    ("simplifiedChinesePeriod", "ea1ChsPeriod"),
    ("simplifiedChinesePlain", "ea1ChsPlain"),
    ("traditionalChinesePeriod", "ea1ChtPeriod"),
    ("traditionalChinesePlain", "ea1ChtPlain"),
    ("japaneseDoubleBytePeriod", "ea1JpnChsDbPeriod"),
    ("japaneseKoreanPlain", "ea1JpnKorPlain"),
    ("japaneseKoreanPeriod", "ea1JpnKorPeriod"),
    ("arabicAlphabetMinus", "arabic1Minus"),
    ("arabicAbjadMinus", "arabic2Minus"),
    ("hebrewAlphabetMinus", "hebrew2Minus"),
    ("thaiLetterPeriod", "thaiAlphaPeriod"),
    ("thaiLetterParenRight", "thaiAlphaParenR"),
    ("thaiLetterParenBoth", "thaiAlphaParenBoth"),
    ("thaiNumberPeriod", "thaiNumPeriod"),
    ("thaiNumberParenRight", "thaiNumParenR"),
    ("thaiNumberParenBoth", "thaiNumParenBoth"),
    ("hindiVowelPeriod", "hindiAlphaPeriod"),
    ("hindiNumberPeriod", "hindiNumPeriod"),
    ("hindiNumberParenRight", "hindiNumParenR"),
    ("hindiConsonantPeriod", "hindiAlpha1Period"),
];

/// The two grey patterns a spreadsheet's cell fill has beside DrawingML's (12.5% and 6.25% grey),
/// each with its SpreadsheetML code (`patternType`). A DrawingML writer writes the nearest preset
/// ([`pattern_preset_ooxml`]: `pct10`, `pct5`).
pub const SPREADSHEET_PATTERNS: [(&str, &str); 2] = [("percent12", "gray125"), ("percent6", "gray0625")];

/// Whether `word` is a pattern preset: one of [`PATTERN_PRESETS`] or [`SPREADSHEET_PATTERNS`].
pub fn is_pattern_preset(word: &str) -> bool {
    PATTERN_PRESETS.iter().chain(&SPREADSHEET_PATTERNS).any(|(w, _)| *w == word)
}

/// Every pattern preset word: [`PATTERN_PRESETS`]' and [`SPREADSHEET_PATTERNS`]'.
pub fn pattern_preset_words() -> Vec<&'static str> {
    PATTERN_PRESETS.iter().chain(&SPREADSHEET_PATTERNS).map(|(word, _)| *word).collect()
}

/// The DrawingML code of the pattern preset `word` (`dkDnDiag` for `darkDownwardDiagonal`); a
/// spreadsheet's grey pattern is written as the nearest DrawingML one (`pct10` for `percent12`,
/// `pct5` for `percent6`).
pub fn pattern_preset_ooxml(word: &str) -> Option<&'static str> {
    match word {
        "percent12" => Some("pct10"),
        "percent6" => Some("pct5"),
        _ => PATTERN_PRESETS.iter().find(|(w, _)| *w == word).map(|(_, code)| *code),
    }
}

/// The pattern preset the DrawingML code `code` names (`darkDownwardDiagonal` for `dkDnDiag`).
pub fn pattern_preset_from_ooxml(code: &str) -> Option<&'static str> {
    PATTERN_PRESETS.iter().find(|(_, c)| *c == code).map(|(word, _)| *word)
}

/// The DrawingML code of the numbering style `word` (`romanUcPeriod` for `upperRomanPeriod`).
pub fn numbering_style_ooxml(word: &str) -> Option<&'static str> {
    NUMBERING_STYLES.iter().find(|(w, _)| *w == word).map(|(_, code)| *code)
}

/// The numbering style the DrawingML code `code` names (`upperRomanPeriod` for `romanUcPeriod`).
pub fn numbering_style_from_ooxml(code: &str) -> Option<&'static str> {
    NUMBERING_STYLES.iter().find(|(_, c)| *c == code).map(|(word, _)| *word)
}

/// A paragraph spacing as DrawingML writes it inside `a:lnSpc`, `a:spcBef` or `a:spcAft`: the
/// element and its `val`, `("spcPct", 125_000)` for 1.25 lines (1/100,000 of a line) and
/// `("spcPts", 1_800)` for exactly 18 points (1/100 point). DrawingML has no least size, so
/// `{"atLeast": n}` is written as exactly n points; a kit that writes a format with a least size
/// (WordprocessingML's `w:lineRule="atLeast"`) keeps it there. DrawingML has no automatic space
/// before or after a paragraph either, so `{"auto": true}` is written as no space (`spcPts` 0); a
/// kit that writes a format with one (WordprocessingML's `w:beforeAutospacing`) keeps it there.
pub fn spacing_ooxml(spacing: Spacing) -> (&'static str, i64) {
    match spacing {
        Spacing::Lines { value } => ("spcPct", quant::fraction_units(value)),
        Spacing::Points { value } | Spacing::AtLeast { value } => ("spcPts", quant::text_points_units(value)),
        Spacing::Auto => ("spcPts", 0),
    }
}

/// The paragraph spacing a DrawingML `a:spcPct` or `a:spcPts` element with `val` gives; `None`
/// for another element.
pub fn spacing_from_ooxml(element: &str, val: i64) -> Option<Spacing> {
    match element {
        "spcPct" => Some(Spacing::Lines { value: val as f64 / 100_000.0 }),
        "spcPts" => Some(Spacing::Points { value: val as f64 / 100.0 }),
        _ => None,
    }
}

/// A paragraph's alignment as DrawingML writes it in `algn` (`ST_TextAlignType`), from the
/// paragraph's `align`, `alignLast`, `justifyBy` and `rtl`: `auto` is `r` in a right-to-left
/// paragraph and `l` otherwise; `justify` is `justLow` by kashida, `dist` when its last line is
/// justified or it spreads by character (DrawingML has no justified last line by spaces, nor a
/// character spread with a last line of its own), and `just` otherwise. `None` when `align` is
/// left out. WordprocessingML's `w:jc` has more words; a kit that writes it maps the same members.
pub fn paragraph_align_ooxml(align: Option<Align>, align_last: Option<AlignLast>, justify_by: Option<JustifyBy>, rtl: bool) -> Option<&'static str> {
    Some(match align? {
        Align::Auto if rtl => "r",
        Align::Auto | Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
        Align::Justify => match (justify_by, align_last) {
            (Some(JustifyBy::Kashida), _) => "justLow",
            (Some(JustifyBy::Character), _) | (_, Some(AlignLast::Justify)) => "dist",
            _ => "just",
        },
    })
}

/// The `align`, `alignLast` and `justifyBy` a DrawingML `algn` gives: `dist` is `justify` with
/// its last line justified, spread by character; `justLow` is `justify` by kashida. `None` for a
/// word DrawingML does not have, and for `thaiDist`.
pub fn paragraph_align_from_ooxml(algn: &str) -> Option<(Align, Option<AlignLast>, Option<JustifyBy>)> {
    Some(match algn {
        "l" => (Align::Left, None, None),
        "ctr" => (Align::Center, None, None),
        "r" => (Align::Right, None, None),
        "just" => (Align::Justify, None, None),
        "justLow" => (Align::Justify, None, Some(JustifyBy::Kashida)),
        "dist" => (Align::Justify, Some(AlignLast::Justify), Some(JustifyBy::Character)),
        _ => return None,
    })
}

/// The date patterns DrawingML's date fields `datetime1`…`datetime13` stand for in US English,
/// in code order, as Unicode date patterns. `datetime1` is the short date.
pub const DATE_FORMATS_EN_US: [&str; 13] = [
    "M/d/yyyy",
    "EEEE, MMMM d, yyyy",
    "d MMMM yyyy",
    "MMMM d, yyyy",
    "d-MMM-yy",
    "MMMM yy",
    "MMM-yy",
    "M/d/yyyy h:mm a",
    "M/d/yyyy h:mm:ss a",
    "H:mm",
    "H:mm:ss",
    "h:mm a",
    "h:mm:ss a",
];

/// The date patterns of `datetime1`…`datetime13` in Chinese (a `lang` of `zh` or `zh-…`), in code
/// order. `datetime1` is the short date.
pub const DATE_FORMATS_ZH: [&str; 13] = [
    "yyyy/M/d",
    "yyyy年M月d日EEEE",
    "yyyy年M月d日",
    "yyyy年M月",
    "yyyy-M-d",
    "M月d日",
    "yy年M月",
    "yyyy/M/d H:mm",
    "yyyy/M/d H:mm:ss",
    "H:mm",
    "H:mm:ss",
    "ah:mm",
    "ah:mm:ss",
];

/// The table of date patterns for a run's language: Chinese for `zh` and `zh-…`, US English for
/// every other language and for none.
pub fn date_formats(lang: Option<&str>) -> &'static [&'static str; 13] {
    match lang {
        Some(l) if l == "zh" || l.starts_with("zh-") => &DATE_FORMATS_ZH,
        _ => &DATE_FORMATS_EN_US,
    }
}

/// Whether `field` is one of DrawingML's field codes the stored form names in words: a date field
/// (`datetime`, `datetime1`…`datetime13`), stored as `dateTime` with a `format`, or the slide
/// number (`slidenum`), stored as `slideNumber`.
pub fn is_date_field_code(field: &str) -> bool {
    field == "datetime" || field == "slidenum" || date_field_number(field).is_some()
}

/// The stored words of DrawingML's field types and their codes; a type not listed is kept as the
/// file names it.
const FIELD_WORDS: [(&str, &str); 1] = [("slideNumber", "slidenum")];

fn date_field_number(field: &str) -> Option<usize> {
    let n: usize = field.strip_prefix("datetime")?.parse().ok()?;
    (1..=13).contains(&n).then_some(n)
}

/// The stored `field` and `format` of a DrawingML field `type`, by the run's language: a date
/// field `datetimeN` (and `datetime`) is `dateTime` with the language's pattern for N (left out
/// for `datetime1`, the short date); `slidenum` is `slideNumber`; any other type is kept as it is,
/// without a format.
pub fn field_from_ooxml(field_type: &str, lang: Option<&str>) -> (String, Option<String>) {
    if field_type == "datetime" {
        return ("dateTime".into(), None);
    }
    match date_field_number(field_type) {
        Some(1) => ("dateTime".into(), None),
        Some(n) => ("dateTime".into(), Some(date_formats(lang)[n - 1].into())),
        None => match FIELD_WORDS.iter().find(|(_, code)| *code == field_type) {
            Some((word, _)) => ((*word).into(), None),
            None => (field_type.into(), None),
        },
    }
}

/// The DrawingML field `type` of a stored `field` and `format`, by the run's language. A
/// `datetime` field is written as the code whose pattern in the language's table is `format`
/// (`datetime1` when `format` is left out); a pattern the table does not have is written as the
/// nearest code, the one that shows the most of the same parts (a date and a time counting most,
/// then seconds, then a 12-hour clock, the weekday, the month's name and the year), so the field still updates in the file but its
/// pattern may change: DrawingML stores no pattern of its own. Other fields are written as they are.
pub fn field_ooxml(field: &str, format: Option<&str>, lang: Option<&str>) -> String {
    if field != "dateTime" {
        return FIELD_WORDS.iter().find(|(word, _)| *word == field).map_or(field, |(_, code)| code).into();
    }
    let Some(format) = format else { return "datetime1".into() };
    let table = date_formats(lang);
    let n = match table.iter().position(|p| *p == format) {
        Some(i) => i + 1,
        None => {
            let want = date_parts(format);
            let score =
                |p: &str| date_parts(p).iter().zip(want.iter()).zip(DATE_PART_WEIGHTS).filter(|((a, b), _)| a == b).map(|(_, w)| w).sum::<u32>();
            // The first code of the highest score.
            let mut best = (0, 0);
            for (i, p) in table.iter().enumerate() {
                let s = score(p);
                if s > best.1 {
                    best = (i, s);
                }
            }
            best.0 + 1
        }
    };
    format!("datetime{n}")
}

/// How much each part of [`date_parts`] counts when the nearest code is chosen: showing a date or
/// a time at all counts most, then seconds.
const DATE_PART_WEIGHTS: [u32; 7] = [4, 4, 2, 1, 1, 1, 1];

/// What a date pattern shows: a date, a time, seconds, a 12-hour clock, the weekday, the month's
/// name, the year.
fn date_parts(pattern: &str) -> [bool; 7] {
    let has = |c: char| pattern.contains(c);
    [has('d') || has('M') || has('y'), has('H') || has('h'), has('s'), has('a') || has('h'), has('E'), pattern.contains("MMM"), has('y')]
}

/// Reads one of `table`'s words, refusing anything else with every word listed; a file format's
/// code names the word it stands for.
fn word_of<'de, D: serde::Deserializer<'de>>(d: D, what: &str, table: &[(&str, &str)]) -> Result<String, D::Error> {
    use serde::Deserialize as _;
    use serde::de::Error as _;
    let given = String::deserialize(d)?;
    if table.iter().any(|(word, _)| *word == given) {
        return Ok(given);
    }
    let words: Vec<&str> = table.iter().map(|(word, _)| *word).collect();
    let instead = table.iter().find(|(_, code)| *code == given).map(|(word, _)| format!(" (write `{word}`)")).unwrap_or_default();
    Err(D::Error::custom(format!("`{given}` is not a {what}{instead}: one of {}", words.join(", "))))
}

/// Reads a pattern fill preset ([`PATTERN_PRESETS`], [`SPREADSHEET_PATTERNS`]).
pub fn pattern_preset<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let all: Vec<(&str, &str)> = PATTERN_PRESETS.iter().chain(&SPREADSHEET_PATTERNS).copied().collect();
    word_of(d, "pattern preset", &all)
}

/// Reads a numbering style ([`NUMBERING_STYLES`]).
pub fn numbering_style<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    word_of(d, "numbering style", &NUMBERING_STYLES)
}

/// The prefixes DrawingML shortens in preset colour names (`ST_PresetColorVal`): `ltGray`,
/// `dkBlue`, `medOrchid`.
const PRESET_PREFIXES: [(&str, &str); 3] = [("light", "lt"), ("dark", "dk"), ("medium", "med")];

/// The stored name of a DrawingML preset colour: `lightGray` for `ltGray`, `darkBlue` for
/// `dkBlue`, `mediumOrchid` for `medOrchid`; other names as they are.
pub fn preset_color_from_ooxml(name: &str) -> String {
    for (word, short) in PRESET_PREFIXES {
        if let Some(rest) = name.strip_prefix(short).filter(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase())) {
            return format!("{word}{rest}");
        }
    }
    name.to_owned()
}

/// The DrawingML name of a stored preset colour: `ltGray` for `lightGray`, `dkBlue` for
/// `darkBlue`, `medOrchid` for `mediumOrchid` (the spelling every edition of `ST_PresetColorVal`
/// has); other names as they are.
pub fn preset_color_ooxml(name: &str) -> String {
    for (word, short) in PRESET_PREFIXES {
        if let Some(rest) = name.strip_prefix(word).filter(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase())) {
            return format!("{short}{rest}");
        }
    }
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stored::{
        Align, AlignLast, Compound, DashPreset, FontAlign, GradientPath, JustifyBy, LabelPos, LineCap, LineEndSize, PenAlign, RectAlign,
        Strikethrough, TextDirection, TileFlip, Underline, VerticalAlign,
    };

    /// Every stored word maps to one DrawingML word and back, and the DrawingML word is not a
    /// stored word of another value (a file's spelling never reads as a stored value by accident).
    macro_rules! round_trip {
        ($ty:ty, [$(($value:expr, $ooxml:expr)),* $(,)?]) => {{
            let pairs: &[($ty, &str)] = &[$(($value, $ooxml)),*];
            assert_eq!(pairs.len(), <$ty>::ALL.len(), "every {} is listed", stringify!($ty));
            for &(value, ooxml) in pairs {
                assert_eq!(value.ooxml(), ooxml);
                assert_eq!(<$ty>::from_ooxml(ooxml), Some(value));
            }
        }};
    }

    #[test]
    fn stored_words_and_drawingml_words_round_trip() {
        round_trip!(
            DashPreset,
            [
                (DashPreset::Solid, "solid"),
                (DashPreset::Dot, "dot"),
                (DashPreset::Dash, "dash"),
                (DashPreset::LongDash, "lgDash"),
                (DashPreset::DashDot, "dashDot"),
                (DashPreset::LongDashDot, "lgDashDot"),
                (DashPreset::LongDashDotDot, "lgDashDotDot"),
                (DashPreset::ShortDash, "sysDash"),
                (DashPreset::ShortDot, "sysDot"),
                (DashPreset::ShortDashDot, "sysDashDot"),
                (DashPreset::ShortDashDotDot, "sysDashDotDot"),
            ]
        );
        round_trip!(LineEndSize, [(LineEndSize::Small, "sm"), (LineEndSize::Medium, "med"), (LineEndSize::Large, "lg")]);
        round_trip!(PenAlign, [(PenAlign::Center, "ctr"), (PenAlign::Inside, "in")]);
        round_trip!(LineCap, [(LineCap::Flat, "flat"), (LineCap::Round, "rnd"), (LineCap::Square, "sq")]);
        round_trip!(
            Compound,
            [
                (Compound::Single, "sng"),
                (Compound::Double, "dbl"),
                (Compound::ThickThin, "thickThin"),
                (Compound::ThinThick, "thinThick"),
                (Compound::Triple, "tri"),
            ]
        );
        round_trip!(
            RectAlign,
            [
                (RectAlign::TopLeft, "tl"),
                (RectAlign::Top, "t"),
                (RectAlign::TopRight, "tr"),
                (RectAlign::Left, "l"),
                (RectAlign::Center, "ctr"),
                (RectAlign::Right, "r"),
                (RectAlign::BottomLeft, "bl"),
                (RectAlign::Bottom, "b"),
                (RectAlign::BottomRight, "br"),
            ]
        );
        round_trip!(TileFlip, [(TileFlip::None, "none"), (TileFlip::Horizontal, "x"), (TileFlip::Vertical, "y"), (TileFlip::Both, "xy")]);
        round_trip!(
            LabelPos,
            [
                (LabelPos::BestFit, "bestFit"),
                (LabelPos::Bottom, "b"),
                (LabelPos::Center, "ctr"),
                (LabelPos::InsideBase, "inBase"),
                (LabelPos::InsideEnd, "inEnd"),
                (LabelPos::Left, "l"),
                (LabelPos::OutsideEnd, "outEnd"),
                (LabelPos::Right, "r"),
                (LabelPos::Top, "t"),
            ]
        );
        round_trip!(
            VerticalAlign,
            [
                (VerticalAlign::Top, "t"),
                (VerticalAlign::Center, "ctr"),
                (VerticalAlign::Bottom, "b"),
                (VerticalAlign::Justified, "just"),
                (VerticalAlign::Distributed, "dist"),
            ]
        );
        round_trip!(GradientPath, [(GradientPath::Circle, "circle"), (GradientPath::Rectangle, "rect"), (GradientPath::Shape, "shape")]);
        round_trip!(
            FontAlign,
            [(FontAlign::Auto, "auto"), (FontAlign::Top, "t"), (FontAlign::Center, "ctr"), (FontAlign::Baseline, "base"), (FontAlign::Bottom, "b")]
        );
        round_trip!(
            TextDirection,
            [
                (TextDirection::Horizontal, "horz"),
                (TextDirection::Vertical, "vert"),
                (TextDirection::Vertical270, "vert270"),
                (TextDirection::Stacked, "wordArtVert"),
                (TextDirection::StackedRtl, "wordArtVertRtl"),
                (TextDirection::EastAsianVertical, "eaVert"),
                (TextDirection::MongolianVertical, "mongolianVert"),
            ]
        );
        round_trip!(Strikethrough, [(Strikethrough::None, "noStrike"), (Strikethrough::Single, "sngStrike"), (Strikethrough::Double, "dblStrike")]);
        round_trip!(
            Underline,
            [
                (Underline::None, "none"),
                (Underline::Single, "sng"),
                (Underline::Words, "words"),
                (Underline::Double, "dbl"),
                (Underline::Thick, "heavy"),
                (Underline::Dotted, "dotted"),
                (Underline::DottedThick, "dottedHeavy"),
                (Underline::Dashed, "dash"),
                (Underline::DashedThick, "dashHeavy"),
                (Underline::LongDashed, "dashLong"),
                (Underline::LongDashedThick, "dashLongHeavy"),
                (Underline::DotDash, "dotDash"),
                (Underline::DotDashThick, "dotDashHeavy"),
                (Underline::DotDotDash, "dotDotDash"),
                (Underline::DotDotDashThick, "dotDotDashHeavy"),
                (Underline::Wavy, "wavy"),
                (Underline::WavyThick, "wavyHeavy"),
                (Underline::WavyDouble, "wavyDbl"),
            ]
        );
        // The stored words are plain: no DrawingML abbreviation reads as one.
        for short in ["lgDash", "sysDot"] {
            assert!(serde_json::from_value::<DashPreset>(serde_json::json!(short)).is_err(), "{short}");
        }
        for short in ["sm", "med", "lg"] {
            assert!(serde_json::from_value::<LineEndSize>(serde_json::json!(short)).is_err(), "{short}");
        }
        for short in ["tl", "ctr", "bl"] {
            assert!(serde_json::from_value::<RectAlign>(serde_json::json!(short)).is_err(), "{short}");
        }
        assert_eq!(GradientPath::parse("rect"), None);
        assert!(serde_json::from_value::<GradientPath>(serde_json::json!("rect")).is_err());
        assert_eq!(Underline::parse("dbl"), None);
        assert_eq!(LabelPos::parse("outEnd"), None);
    }

    /// A paragraph's `align`, `alignLast` and `justifyBy` meet DrawingML's one `algn`: each
    /// DrawingML word reads as the members that write it again, `dist` and `justLow` are spelled
    /// out in the members, `auto` is written by the paragraph's direction, and the stored words
    /// are not DrawingML's.
    #[test]
    fn paragraph_alignments_and_drawingml_words_round_trip() {
        let read = [
            ("l", (Align::Left, None, None)),
            ("ctr", (Align::Center, None, None)),
            ("r", (Align::Right, None, None)),
            ("just", (Align::Justify, None, None)),
            ("justLow", (Align::Justify, None, Some(JustifyBy::Kashida))),
            ("dist", (Align::Justify, Some(AlignLast::Justify), Some(JustifyBy::Character))),
        ];
        for (algn, members) in read {
            assert_eq!(paragraph_align_from_ooxml(algn), Some(members), "{algn}");
            let (align, last, by) = members;
            for rtl in [false, true] {
                assert_eq!(paragraph_align_ooxml(Some(align), last, by, rtl), Some(algn), "{algn}, rtl {rtl}");
            }
        }
        assert_eq!(paragraph_align_ooxml(Some(Align::Auto), None, None, false), Some("l"));
        assert_eq!(paragraph_align_ooxml(Some(Align::Auto), None, None, true), Some("r"));
        assert_eq!(paragraph_align_ooxml(None, Some(AlignLast::Justify), Some(JustifyBy::Kashida), false), None);
        // What DrawingML cannot say is written as its nearest word.
        assert_eq!(paragraph_align_ooxml(Some(Align::Justify), Some(AlignLast::Justify), None, false), Some("dist"));
        assert_eq!(paragraph_align_ooxml(Some(Align::Justify), Some(AlignLast::Center), Some(JustifyBy::Space), false), Some("just"));
        assert_eq!(paragraph_align_ooxml(Some(Align::Center), Some(AlignLast::Justify), Some(JustifyBy::Kashida), false), Some("ctr"));
        for word in ["auto", "left", "justify", "justifyLow", "distributed", "thaiDist", "both"] {
            assert_eq!(paragraph_align_from_ooxml(word), None, "{word}");
        }
    }

    /// A date field's pattern meets DrawingML's `datetime1`…`datetime13` by the run's language:
    /// every code reads as the language's pattern and is written back as the same code; the short
    /// date is the field without a format; another language reads as US English; a pattern the
    /// language's table does not have is written as the nearest code (the field still updates, its
    /// pattern may change: DrawingML stores none), and other fields pass through.
    #[test]
    fn date_fields_and_drawingml_codes_round_trip() {
        for lang in [Some("en-US"), Some("zh-CN"), Some("zh"), Some("fr-FR"), None] {
            for n in 1..=13 {
                let code = format!("datetime{n}");
                let (field, format) = field_from_ooxml(&code, lang);
                assert_eq!(field, "dateTime");
                assert_eq!(format.is_none(), n == 1, "{code}");
                assert_eq!(field_ooxml(&field, format.as_deref(), lang), code, "{code} in {lang:?}");
            }
        }
        assert_eq!(field_from_ooxml("datetime4", Some("en-US")), ("dateTime".into(), Some("MMMM d, yyyy".into())));
        assert_eq!(field_from_ooxml("datetime3", Some("zh-CN")), ("dateTime".into(), Some("yyyy年M月d日".into())));
        assert_eq!(field_from_ooxml("datetime4", Some("de-DE")), field_from_ooxml("datetime4", Some("en-US")));
        assert_eq!(field_ooxml("dateTime", None, Some("zh-CN")), "datetime1");
        // The same pattern in another language's table is that table's code.
        assert_eq!(field_ooxml("dateTime", Some("yyyy年M月d日"), Some("zh-TW")), "datetime3");
        // Not in the table: the nearest code (a date with a 24-hour time is the date and time,
        // a date with the month's name in Chinese the short date).
        assert_eq!(field_ooxml("dateTime", Some("MMMM d, yyyy"), Some("zh-CN")), "datetime1");
        assert_eq!(field_ooxml("dateTime", Some("yyyy-MM-dd HH:mm"), Some("en-US")), "datetime8");
        assert_eq!(field_ooxml("dateTime", Some("HH:mm:ss"), Some("en-US")), "datetime11");
        assert_eq!(field_ooxml("dateTime", Some("EEE d MMM"), None), "datetime2");
        for other in ["datetime14", "datetime0", "datetimeFigureOut"] {
            assert_eq!(field_from_ooxml(other, Some("en-US")), (other.into(), None), "{other}");
        }
        assert_eq!(field_from_ooxml("slidenum", None), ("slideNumber".into(), None));
        assert_eq!(field_from_ooxml("datetime", None), ("dateTime".into(), None));
        assert_eq!(field_ooxml("slideNumber", None, None), "slidenum");
    }

    #[test]
    fn theme_slots_and_preset_colours_round_trip() {
        let expected = [
            (SchemeSlot::Dark1, "dk1"),
            (SchemeSlot::Light1, "lt1"),
            (SchemeSlot::Dark2, "dk2"),
            (SchemeSlot::Light2, "lt2"),
            (SchemeSlot::Accent1, "accent1"),
            (SchemeSlot::Accent6, "accent6"),
            (SchemeSlot::Hyperlink, "hlink"),
            (SchemeSlot::FollowedHyperlink, "folHlink"),
            (SchemeSlot::Background1, "bg1"),
            (SchemeSlot::Text1, "tx1"),
            (SchemeSlot::Background2, "bg2"),
            (SchemeSlot::Text2, "tx2"),
            (SchemeSlot::Placeholder, "phClr"),
        ];
        for (slot, ooxml) in expected {
            assert_eq!(scheme_slot_ooxml(slot), ooxml);
        }
        for slot in SchemeSlot::ALL {
            assert_eq!(scheme_slot_from_ooxml(scheme_slot_ooxml(slot)), Some(slot));
        }
        assert_eq!(scheme_slot_from_ooxml("dark1"), None, "a stored name is not a DrawingML one");
        for (ooxml, stored) in [("ltGray", "lightGray"), ("dkBlue", "darkBlue"), ("medOrchid", "mediumOrchid"), ("red", "red"), ("lime", "lime")] {
            assert_eq!(preset_color_from_ooxml(ooxml), stored);
            assert_eq!(preset_color_ooxml(stored), ooxml);
        }
        // `lightGray` read from a file is stored as itself and written in the short spelling.
        assert_eq!(preset_color_ooxml(&preset_color_from_ooxml("lightGray")), "ltGray");
    }

    /// An autofit's stored form and its DrawingML element round-trip: the kind is the element,
    /// a shrink's ratios are `normAutofit`'s thousandths of a percent (left out at their
    /// defaults), a percentage string reads too, values out of range are kept within it, and an
    /// element that is no autofit names none.
    #[test]
    fn autofits_and_their_drawingml_elements_round_trip() {
        use crate::model::Autofit;
        for (autofit, element, attributes) in [
            (Autofit::None, "noAutofit", vec![]),
            (Autofit::Resize, "spAutoFit", vec![]),
            (Autofit::SHRINK, "normAutofit", vec![]),
            (
                Autofit::Shrink { font_scale: 0.625, line_spacing_reduction: 0.2 },
                "normAutofit",
                vec![("fontScale", 62_500), ("lnSpcReduction", 20_000)],
            ),
            (Autofit::Shrink { font_scale: 0.9, line_spacing_reduction: 0.0 }, "normAutofit", vec![("fontScale", 90_000)]),
            (Autofit::Shrink { font_scale: 1.0, line_spacing_reduction: 0.1 }, "normAutofit", vec![("lnSpcReduction", 10_000)]),
        ] {
            assert_eq!(autofit.ooxml(), (element, attributes.clone()), "{autofit:?}");
            let written: Vec<(&str, String)> = attributes.iter().map(|(name, value)| (*name, value.to_string())).collect();
            let back = Autofit::from_ooxml(element, |name| written.iter().find(|(key, _)| *key == name).map(|(_, value)| value.as_str()));
            assert_eq!(back, Some(autofit), "{element} {attributes:?}");
        }
        let given =
            |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
        assert_eq!(
            Autofit::from_ooxml("normAutofit", given(&[("fontScale", "62.5%"), ("lnSpcReduction", "20%")])),
            Some(Autofit::Shrink { font_scale: 0.625, line_spacing_reduction: 0.2 })
        );
        assert_eq!(
            Autofit::from_ooxml("normAutofit", given(&[("fontScale", "0"), ("lnSpcReduction", "150000")])),
            Some(Autofit::Shrink { font_scale: Autofit::MIN_FONT_SCALE, line_spacing_reduction: 1.0 })
        );
        assert_eq!(Autofit::from_ooxml("normAutofit", given(&[("fontScale", "big")])), Some(Autofit::SHRINK));
        assert_eq!(Autofit::from_ooxml("prstTxWarp", given(&[])), None);
        assert_eq!(Autofit::from_ooxml("shrink", given(&[])), None, "a stored word is not a DrawingML element");
        // A value out of range is written within it.
        assert_eq!(
            Autofit::Shrink { font_scale: 0.0, line_spacing_reduction: 2.0 }.ooxml(),
            ("normAutofit", vec![("fontScale", 1_000), ("lnSpcReduction", 100_000)])
        );
    }

    const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

    /// The element `name` with `attrs` and `body`, parsed.
    fn el(name: &str, attrs: &str, body: &str) -> crate::xml::Element {
        crate::xml::parse(&format!(r#"<{name} {NS} {attrs}>{body}</{name}>"#)).unwrap().root
    }

    #[test]
    fn gradient_and_pattern_fills_take_their_first_colour() {
        let theme = THEME.to_vec();
        let grad = el("a:gradFill", "", r#"<a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs></a:gsLst>"#);
        assert_eq!(paint(&grad, &theme), Some(Rgb(255, 0, 0)));
        let patt =
            el("a:pattFill", r#"prst="dkDnDiag""#, r#"<a:fgClr><a:srgbClr val="00FF00"/></a:fgClr><a:bgClr><a:srgbClr val="0000FF"/></a:bgClr>"#);
        assert_eq!(paint(&patt, &theme), Some(Rgb(0, 255, 0)));
        let ln = el("a:ln", "", r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs></a:gsLst></a:gradFill>"#);
        assert_eq!(fill_colour(&ln, &theme), Some(Rgb(255, 0, 0)));
        assert_eq!(fill_colour(&el("a:ln", "", "<a:noFill/>"), &theme), None);
    }

    #[test]
    fn tint_and_shade_move_towards_white_and_black() {
        let theme = THEME.to_vec();
        let near = |c: Option<Rgb>| c.is_some_and(|Rgb(r, g, b)| [r, g, b].iter().all(|x| x.abs_diff(128) <= 1));
        assert!(near(color(&el("a:srgbClr", r#"val="000000""#, r#"<a:tint val="50000"/>"#), &theme)));
        assert!(near(color(&el("a:srgbClr", r#"val="FFFFFF""#, r#"<a:shade val="50000"/>"#), &theme)));
    }

    #[test]
    fn modifiers_apply_in_the_order_written() {
        let theme = THEME.to_vec();
        let a = el("a:srgbClr", r#"val="808080""#, r#"<a:lumMod val="50000"/><a:lumOff val="50000"/>"#);
        let b = el("a:srgbClr", r#"val="808080""#, r#"<a:lumOff val="50000"/><a:lumMod val="50000"/>"#);
        assert_ne!(color(&a, &theme), color(&b, &theme));
    }

    #[test]
    fn paragraph_spacing_maps_to_drawingml_and_back() {
        for (spacing, element, val) in [
            (Spacing::Lines { value: 1.25 }, "spcPct", 125_000),
            (Spacing::Lines { value: 0.9 }, "spcPct", 90_000),
            (Spacing::Points { value: 18.0 }, "spcPts", 1_800),
        ] {
            assert_eq!(spacing_ooxml(spacing), (element, val));
            assert_eq!(spacing_from_ooxml(element, val), Some(spacing));
        }
        // DrawingML has no least size: at least 14 points is written as exactly 14 points.
        assert_eq!(spacing_ooxml(Spacing::AtLeast { value: 14.0 }), ("spcPts", 1_400));
        assert_eq!(spacing_from_ooxml("spcPts", 1_400), Some(Spacing::Points { value: 14.0 }));
        assert_eq!(spacing_from_ooxml("spcAuto", 0), None);
    }
}
