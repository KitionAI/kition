// Copied from kition-sdk crates/kition-office-core/src/math/layout.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Equation layout: the [`kition_office_core::math`] tree → positioned glyphs and rules.
//!
//! Follows the OpenType `MATH` model (the one Word's own math engine and Cambria Math were built
//! around): font constants for script shifts, fraction and radical gaps, limits and rules; size
//! variants and glyph assemblies for stretchy delimiters, radicals, big operators and wide
//! accents; atom classes with TeX/Word inter-atom spacing. Without a math font the layout uses
//! fixed proportions of the em.
//!
//! Coordinates: x right from the equation's left edge, y *up* from its baseline.
//!
//! The kit lends its fonts through [`MathFonts`]: which face sets math and normal text, glyph
//! ids, advances, ink bounds and shaping. Layout keeps nothing else of a kit.

use std::cell::{OnceCell, RefCell};
use std::sync::Arc;

use super::table::{C, Construction, MathTable};
use super::{
    Arg, BrkBin, BrkBinSub, ColJc, FracKind, LimLoc, MAX_DEPTH, MClass, MNode, MRun, MScr, MSty, MathProps, ScriptKind, is_integral, is_letter,
    math_alnum, parse_linear, plain_letter,
};
use kition_kdm::color::Rgb;

/// What equation layout needs from a kit's fonts. Font units are the face's own (see
/// [`MathFonts::upem`]); bounds are y up.
pub trait MathFonts {
    /// A face, cheap to clone.
    type Face: Clone + std::fmt::Debug;
    /// The face to set math in for `family` (when it isn't installed or has no `MATH` table, the
    /// first installed of [`super::table::MATH_SUBSTITUTES`] that has one), and its `MATH` table.
    fn math_face(&self, family: &str) -> (Self::Face, Option<Arc<MathTable>>);
    /// The face for normal text in `family`, with the bold and italic it must synthesise.
    fn text_face(&self, family: &str, bold: bool, italic: bool) -> TextFace<Self::Face>;
    /// A face that has `c`, when `face` lacks it.
    fn fallback(&self, c: char, face: &Self::Face) -> Option<Self::Face>;
    /// The face a math face without a `MATH` table takes its signs from: those it lacks, and tall
    /// brackets and roots, big operators and wide accents, which are made of its glyphs. Letters stay in
    /// the math face.
    fn signs(&self) -> Option<Self::Face> {
        None
    }
    /// The `MATH` table of [`MathFonts::signs`]. A kit whose file for it is still to come asks for it and
    /// answers none: the equation is set again when it came.
    fn sign_table(&self, face: &Self::Face) -> Option<Arc<MathTable>> {
        let _ = face;
        None
    }
    /// Whether two faces are the same face.
    fn same(&self, a: &Self::Face, b: &Self::Face) -> bool;
    fn covers(&self, face: &Self::Face, c: char) -> bool;
    /// The glyph for `c` (0 when the face lacks it).
    fn glyph(&self, face: &Self::Face, c: char) -> u32;
    fn upem(&self, face: &Self::Face) -> f32;
    fn advance(&self, face: &Self::Face, gid: u32) -> f32;
    /// Ink bounds (x_min, y_min, x_max, y_max), y up; `None` for a blank glyph.
    fn bounds(&self, face: &Self::Face, gid: u32) -> Option<(f32, f32, f32, f32)>;
    /// The face's weight (400 regular, 700 bold).
    fn weight(&self, face: &Self::Face) -> f32;
    /// `text` shaped in `face`; a `script_level` above 0 asks for script-size forms (`ssty`).
    fn shape(&self, face: &Self::Face, text: &str, script_level: u8) -> Vec<Shaped>;
    /// Whether `family` is missing, so that another face sets its equations. An equation set in a
    /// missing Cambria Math keeps that font's spacing (see [`stand_in`]): only its glyphs come from
    /// the face standing in.
    fn stands_in(&self, family: &str) -> bool {
        let _ = family;
        false
    }
    /// How far a line of `face`'s text reaches above and below the baseline, in em, for a letter `c` an
    /// equation in a missing Cambria Math takes from it. `None` for a math face: such a letter takes the
    /// room one of Cambria Math takes.
    fn line_box(&self, face: &Self::Face, c: char) -> Option<(f32, f32)> {
        let _ = (face, c);
        None
    }
}

/// A face for normal text and what it must synthesise.
#[derive(Clone, Copy, Debug)]
pub struct TextFace<F> {
    pub face: F,
    pub synth_bold: bool,
    pub synth_italic: bool,
}

/// A shaped glyph, font units.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shaped {
    pub gid: u32,
    /// Byte offset in the text of the character it starts.
    pub cluster: usize,
    pub x_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

/// The text an equation is set in: size (points), colour, and the family for normal text.
#[derive(Clone, Debug)]
pub struct Base {
    pub size: f32,
    pub color: Rgb,
    pub font: String,
}

/// A face as layout tracks it: an index into the faces it has used (0 is the math face).
type Fi = usize;

/// [`TextFace`] with the face as layout tracks it.
struct TextFaceIx {
    face: Fi,
    synth_bold: bool,
    synth_italic: bool,
}

/// Something to draw.
#[derive(Clone, Debug)]
pub enum MItem<F> {
    Glyphs {
        face: F,
        size: f32,
        color: Rgb,
        synth_bold: bool,
        synth_italic: bool,
        /// Glyph id, x, y (baseline, up).
        glyphs: Vec<(u32, f32, f32)>,
        text: String,
    },
    /// A filled rectangle; `y` is its bottom edge.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgb,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: Rgb,
        dotted: bool,
    },
    /// Drawn on screen only (placeholders for empty slots, the empty-equation hint).
    ScreenOnly(Box<MItem<F>>),
}

impl<F> MItem<F> {
    /// The same item with its faces mapped.
    fn map_face<G>(self, f: &impl Fn(F) -> G) -> MItem<G> {
        match self {
            MItem::Glyphs { face, size, color, synth_bold, synth_italic, glyphs, text } => {
                MItem::Glyphs { face: f(face), size, color, synth_bold, synth_italic, glyphs, text }
            }
            MItem::Rect { x, y, w, h, color } => MItem::Rect { x, y, w, h, color },
            MItem::Line { x0, y0, x1, y1, width, color, dotted } => MItem::Line { x0, y0, x1, y1, width, color, dotted },
            MItem::ScreenOnly(i) => MItem::ScreenOnly(Box::new(i.map_face(f))),
        }
    }
    pub fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            MItem::Glyphs { glyphs, .. } => {
                for g in glyphs {
                    g.1 += dx;
                    g.2 += dy;
                }
            }
            MItem::Rect { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            MItem::Line { x0, y0, x1, y1, .. } => {
                *x0 += dx;
                *x1 += dx;
                *y0 += dy;
                *y1 += dy;
            }
            MItem::ScreenOnly(i) => i.shift(dx, dy),
        }
    }
}

/// A caret position inside an equation, where it is drawn: `x`, the baseline `y` (up from the
/// equation's baseline) and the caret's extent above (`a`) and below (`d`) it.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub path: Vec<(usize, usize)>,
    pub off: usize,
    pub x: f32,
    pub y: f32,
    pub a: f32,
    pub d: f32,
}

/// A laid-out equation.
#[derive(Clone, Debug)]
pub struct MathLayout<F> {
    pub width: f32,
    /// Extent above and below the baseline, points.
    pub ascent: f32,
    pub descent: f32,
    /// The text size its structures (fractions, scripts, radicals…) are spaced by, points: the largest,
    /// and the base size of an equation without any.
    pub em: f32,
    pub items: Vec<MItem<F>>,
    /// Every caret position, for drawing the caret and hit testing.
    pub slots: Vec<Slot>,
}

impl<F> MathLayout<F> {
    /// Where the caret at (`path`, `off`) is drawn.
    pub fn slot(&self, path: &[(usize, usize)], off: usize) -> Option<&Slot> {
        self.slots
            .iter()
            .find(|s| s.path == path && s.off == off)
            .or_else(|| self.slots.iter().filter(|s| s.path == path).min_by_key(|s| s.off.abs_diff(off)))
    }
    /// The caret position nearest to (`x`, `y`) (y up from the baseline).
    pub fn hit(&self, x: f32, y: f32) -> Option<&Slot> {
        self.slots.iter().min_by(|a, b| slot_dist(a, x, y).total_cmp(&slot_dist(b, x, y)))
    }
}

fn slot_dist(s: &Slot, x: f32, y: f32) -> f32 {
    let (top, bottom) = (s.y + s.a, s.y - s.d);
    let dy = if y > top {
        y - top
    } else if y < bottom {
        bottom - y
    } else {
        0.0
    };
    // Inside a slot's height, prefer the innermost (shortest) argument.
    let h = (s.a + s.d).max(0.1);
    (s.x - x).abs() + dy * 3.0 + if dy == 0.0 { h * 0.05 } else { 0.0 }
}

/// Numbered rows (`#`) in an equation: they advance the automatic numbering.
pub fn auto_numbers(math: &super::Math, display: bool) -> u32 {
    if !display {
        return 0;
    }
    match math.nodes.as_slice() {
        [MNode::EqArr { rows }] => rows.iter().filter(|r| split_number(r).is_some()).count() as u32,
        _ => 0,
    }
}

/// A row's equation and number parts around its top-level `#`, and the units before the `#`.
fn split_number(row: &[MNode]) -> Option<(Arg, Arg, usize)> {
    let mut eq = Vec::new();
    let mut units = 0usize;
    for (i, n) in row.iter().enumerate() {
        if let MNode::Run(r) = n
            && !r.lit
            && let Some(b) = r.text.find('#')
        {
            let mut left = r.clone();
            left.text = r.text.get(..b).unwrap_or("").to_string();
            let mut right = r.clone();
            right.text = r.text.get(b + 1..).unwrap_or("").to_string();
            units += left.text.chars().count();
            if !left.text.is_empty() {
                eq.push(MNode::Run(left));
            }
            let mut num = Vec::new();
            if !right.text.is_empty() {
                num.push(MNode::Run(right));
            }
            num.extend(row.get(i + 1..).unwrap_or(&[]).iter().cloned());
            return Some((eq, num, units));
        }
        units += match n {
            MNode::Run(r) => r.text.chars().count(),
            _ => 1,
        };
        eq.push(n.clone());
    }
    None
}

/// Lay out an equation set at the size and colour of `rc`. `display`: an equation on a line of
/// its own (bigger operators, limits above and below, full-size fractions).
/// `avail` is the width of the line (numbered display equations fill it, wider display equations
/// wrap to it as `props` says); `counter` counts the document's automatic equation numbers so far
/// and advances past this equation's.
#[allow(clippy::too_many_arguments)]
pub fn layout_equation<F: MathFonts>(
    fonts: &F,
    math: &super::Math,
    linear: &str,
    text: &Base,
    display: bool,
    avail: f32,
    props: &MathProps,
    counter: &mut u32,
) -> MathLayout<F::Face> {
    let parsed;
    let nodes: &Arg = if math.nodes.is_empty() && !math.linear {
        parsed = parse_linear(linear);
        &parsed
    } else {
        &math.nodes
    };
    let (face, table) = fonts.math_face("Cambria Math");
    let color = text.color;
    let base = if text.size.is_finite() { text.size.clamp(1.0, 1638.0) } else { 11.0 };
    let stand_in = fonts.stands_in("Cambria Math");
    let plain = if stand_in && table.is_some() { Some(fonts.text_face("Cambria Math", false, false).face) } else { None };
    let plain = plain.filter(|plain| !fonts.same(plain, &face));
    let mut cx = Ctx {
        fonts,
        plain: usize::from(plain.is_some()),
        faces: RefCell::new(std::iter::once(face.clone()).chain(plain).collect()),
        face: 0,
        t: table,
        signs: OnceCell::new(),
        stand_in,
        upem: fonts.upem(&face).max(1.0),
        base,
        color,
        text_font: text.font.clone(),
        nodes: 0,
        path: Vec::new(),
        node_stack: Vec::new(),
    };
    let st = St { level: 0, display, cramped: false, upright: false, full: display && stand_in, base, stand_in };
    let avail = if avail.is_finite() { avail.clamp(0.0, 1e5) } else { 0.0 };
    let structures = nodes.iter().enumerate().filter(|(_, node)| !matches!(node, MNode::Run(_)));
    let spaced = structures.map(|(i, _)| cx.structure_base(nodes, i, st)).reduce(f32::max).unwrap_or(base);
    let b = match nodes.as_slice() {
        [] => cx.hint(st),
        [MNode::EqArr { rows }] if display && rows.iter().any(|r| split_number(r).is_some()) => cx.numbered(rows, st, avail, counter),
        _ if display => cx.wrapped(nodes, st, avail, props),
        _ => cx.arg(nodes, st, 0),
    };
    let mut slots = b.slots;
    let em = base;
    for s in &mut slots {
        if s.a <= 0.0 && s.d <= 0.0 {
            s.a = em * 0.75;
            s.d = em * 0.25;
        }
    }
    let faces = cx.faces.into_inner();
    let face_of = |i: Fi| faces.get(i).cloned().unwrap_or_else(|| face.clone());
    let items = b.items.into_iter().map(|i| i.map_face(&face_of)).collect();
    MathLayout { width: b.w.max(0.0), ascent: b.a.max(0.0), descent: b.d.max(0.0), em: spaced, items, slots }
}

/// Layout style: script level (0 = text size, 1 = script, 2 = script-script), display or inline,
/// cramped (superscripts lowered: inside radicals, denominators, subscripts).
#[derive(Clone, Copy, Debug)]
struct St {
    level: u8,
    display: bool,
    cramped: bool,
    /// Letters default to upright (function names).
    upright: bool,
    /// The text of a display equation set in a missing Cambria Math, where fractions keep the size of
    /// the text around them, a script's too, however deeply they nest (in text style past the outermost
    /// one).
    full: bool,
    /// The text size the structure being laid out is spaced by (see [`Ctx::structure_base`]).
    base: f32,
    /// Cambria Math is missing: the spaces between atoms are its own (see [`spacing_mu`]).
    stand_in: bool,
}

impl St {
    fn script(self) -> St {
        St { level: (self.level + 1).min(2), display: false, ..self }
    }
    fn cramp(self) -> St {
        St { cramped: true, ..self }
    }
    /// Numerator / denominator style.
    fn frac(self) -> St {
        if self.display || self.full { St { display: false, ..self } } else { self.script() }
    }
}

/// TeX atom classes (spacing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Cls {
    #[default]
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
}

impl Cls {
    fn idx(self) -> usize {
        self as usize
    }
}

/// Inter-atom space in mu (1/18 em): TeX's table; negative = only outside scripts.
const SPACING: [[i8; 8]; 8] = [
    // Ord  Op  Bin  Rel Open Close Punct Inner
    [0, 3, -4, -5, 0, 0, 0, -3],     // Ord
    [3, 3, 0, -5, 0, 0, 0, -3],      // Op
    [-4, -4, 0, 0, -4, 0, 0, -4],    // Bin
    [-5, -5, 0, 0, -5, 0, 0, -5],    // Rel
    [0, 0, 0, 0, 0, 0, 0, 0],        // Open
    [0, 3, -4, -5, 0, 0, 0, -3],     // Close
    [-3, -3, 0, -3, -3, -3, -3, -3], // Punct
    [-3, 3, -4, -5, -3, 0, -3, -3],  // Inner
];

/// The space between two atoms, in mu. An equation set in a missing Cambria Math has a binary
/// operator's space also after a comma.
fn spacing_mu(l: Cls, r: Cls, st: St) -> f32 {
    let v = SPACING.get(l.idx()).and_then(|row| row.get(r.idx())).copied().unwrap_or(0);
    let v = if st.stand_in && (l, r) == (Cls::Punct, Cls::Bin) { -4 } else { v };
    if v < 0 && st.level > 0 { 0.0 } else { v.unsigned_abs() as f32 }
}

/// A box under construction.
#[derive(Clone, Debug, Default)]
struct Bx {
    w: f32,
    a: f32,
    d: f32,
    items: Vec<MItem<Fi>>,
    /// Italic correction after the box (superscripts move right by it).
    ic: f32,
    first: Cls,
    last: Cls,
    /// The box is one glyph: (face, glyph, top-accent attachment x).
    glyph: Option<(Fi, u32, f32)>,
    /// Takes no part in inter-atom spacing (spaces).
    transparent: bool,
    /// Caret positions inside, relative to the box.
    slots: Vec<Slot>,
    /// Text atoms: x of each character boundary (one more than the characters).
    cuts: Vec<f32>,
    /// A manual line break before this atom (`m:brk`; the value is its `m:alnAt`).
    brk: Option<u8>,
    /// The size of its text, which the space beside it goes by (`None`: the equation's base size).
    em: Option<f32>,
}

impl Bx {
    /// The box with its first glyph run that has no text of its own (a size variant or an
    /// assembly, drawn by glyph id) standing for `c`, so the character is in the equation's text.
    fn named(mut self, c: char) -> Bx {
        for item in &mut self.items {
            if let MItem::Glyphs { text, glyphs, .. } = item
                && text.is_empty()
                && !glyphs.is_empty()
            {
                *text = c.to_string();
                break;
            }
        }
        self
    }
    fn cls(mut self, c: Cls) -> Bx {
        self.first = c;
        self.last = c;
        self
    }
    /// Draw `o` at (dx, dy) into this box (extents grow; width is the caller's business).
    fn put(&mut self, o: Bx, dx: f32, dy: f32) {
        self.a = self.a.max(o.a + dy);
        self.d = self.d.max(o.d - dy);
        for mut it in o.items {
            it.shift(dx, dy);
            self.items.push(it);
        }
        for mut sl in o.slots {
            sl.x += dx;
            sl.y += dy;
            self.slots.push(sl);
        }
    }
    fn slot(&mut self, path: &[(usize, usize)], off: usize, x: f32) {
        self.slots.push(Slot { path: path.to_vec(), off, x, y: 0.0, a: 0.0, d: 0.0 });
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        if w > 0.0 && h > 0.0 {
            self.items.push(MItem::Rect { x, y, w, h, color });
            self.a = self.a.max(y + h);
            self.d = self.d.max(-y);
        }
    }
}

/// The face signs of several sizes come from: the math face, or the one lent for them
/// ([`MathFonts::signs`]).
struct Signs {
    face: Fi,
    table: Arc<MathTable>,
    upem: f32,
}

struct Ctx<'a, F: MathFonts> {
    fonts: &'a F,
    /// The faces used so far ([`Fi`] indexes them; the math face is 0).
    faces: RefCell<Vec<F::Face>>,
    face: Fi,
    t: Option<Arc<MathTable>>,
    /// Looked up when the first sign needs a size ([`Ctx::signs`]).
    signs: OnceCell<Option<Signs>>,
    /// Cambria Math is missing: its constants and glyph boxes stand in for the face's (see [`stand_in`]).
    stand_in: bool,
    /// The face of the digits, operators and upright words of an equation set in a missing Cambria Math: the
    /// one that stands in for Cambria, whose shapes they have, beside a math face with letters of its own.
    plain: Fi,
    upem: f32,
    base: f32,
    color: Rgb,
    text_font: String,
    /// Nodes laid out so far (caps work on hostile input).
    nodes: usize,
    /// The argument being laid out (for caret slots).
    path: Vec<(usize, usize)>,
    /// Index of the node being laid out in its argument, innermost last.
    node_stack: Vec<usize>,
}

const MAX_NODES: usize = 200_000;

/// The constants, in em of the equation's base size, of an equation set in a missing Cambria Math
/// (`None`: the face standing in has its own). The base is the size of the paragraph's text, not
/// the equation's runs: the gaps, shifts and rules stay the same when only the equation's text is
/// enlarged. A fraction without a bar sits where one with a bar would.
fn stand_in(c: C) -> Option<f32> {
    Some(match c {
        C::AxisHeight => 0.2856,
        C::FractionRuleThickness => 0.066,
        C::FractionNumeratorShiftUp | C::StackTopShiftUp => 0.588,
        C::FractionNumeratorDisplayStyleShiftUp | C::StackTopDisplayStyleShiftUp => 0.7536,
        C::FractionDenominatorShiftDown | C::StackBottomShiftDown => 0.5,
        C::FractionDenominatorDisplayStyleShiftDown | C::StackBottomDisplayStyleShiftDown => 0.6708,
        C::FractionNumeratorGapMin | C::FractionDenominatorGapMin => 0.068,
        C::FractionNumDisplayStyleGapMin | C::FractionDenomDisplayStyleGapMin => 0.125,
        C::SuperscriptShiftUp => 0.3672,
        C::SuperscriptShiftUpCramped => 0.305,
        C::SuperscriptBaselineDropMax => 0.2268,
        C::SuperscriptBottomMin => 0.118,
        C::SuperscriptBottomMaxWithSubscript => 0.375,
        C::SubSuperscriptGapMin => 0.15,
        C::SubscriptShiftDown => 0.2028,
        C::SubscriptTopMax => 0.3726,
        C::SubscriptBaselineDropMin => 0.161,
        C::RadicalVerticalGap => 0.08,
        C::RadicalDisplayStyleVerticalGap => 0.1254,
        C::RadicalRuleThickness => 0.066,
        C::RadicalExtraAscender => 0.063,
        C::RadicalKernBeforeDegree => 0.0,
        C::RadicalKernAfterDegree => -0.245,
        C::OverbarVerticalGap | C::UnderbarVerticalGap => 0.165,
        C::OverbarRuleThickness | C::UnderbarRuleThickness => 0.066,
        C::OverbarExtraAscender | C::UnderbarExtraDescender => 0.066,
        _ => return None,
    })
}

/// The box, in em of its size, of each letter of an equation's text set in a missing Cambria Math:
/// a letter stands 0.992 em above the baseline and 0.208 em below, whatever its ink. A digit stands
/// at least 0.674 em above it. Operators and other signs keep their ink, and so do upright words
/// (the names of functions) and normal text, which has a font of its own.
const STAND_IN_LETTER_BOX: (f32, f32) = (0.992, 0.208);
const STAND_IN_DIGIT_HEIGHT: f32 = 0.674;

/// The advances of Cambria Math's ASCII characters from `!` to `~`, in 2048ths of an em. An equation
/// set in a missing Cambria Math keeps them for its digits, operators and upright words, whatever face
/// draws them.
const STAND_IN_ADVANCES: [u16; 94] = [
    585, 805, 1268, 1036, 1822, 1408, 485, 850, 850, 875, 1530, 420, 680, 420, 1004, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 1134, 540,
    540, 1534, 1530, 1534, 865, 1813, 1276, 1252, 1152, 1355, 1178, 1099, 1251, 1406, 664, 628, 1289, 1099, 1670, 1394, 1338, 1163, 1338, 1272, 1016,
    1214, 1327, 1236, 1887, 1170, 1168, 1101, 717, 1004, 717, 1134, 759, 583, 1000, 1121, 903, 1136, 999, 620, 1012, 1130, 569, 545, 1074, 556, 1704,
    1143, 1087, 1139, 1120, 847, 880, 693, 1131, 1032, 1586, 990, 1032, 931, 793, 648, 793, 1459,
];

/// The width of a typed space in an equation set in a missing Cambria Math, in em of its size.
const STAND_IN_SPACE: f32 = 0.22;

/// The space between the columns of a matrix set in a missing Cambria Math, in em of the base size.
const STAND_IN_COLUMN_GAP: f32 = 1.0;

/// How far the subscript of an integral sign set in a missing Cambria Math is tucked under its slant,
/// in em of the base size.
const STAND_IN_INTEGRAL_SLANT: f32 = 0.2;

/// The box of a big operator set in a missing Cambria Math, in em of the base size, above and below
/// the baseline, whatever its glyph: in a display equation, then inline.
fn stand_in_operator(c: char, display: bool) -> (f32, f32) {
    match (c, display) {
        ('∑', true) => (1.031, 0.481),
        ('∑', false) => (0.8, 0.25),
        ('⋃' | '⋁' | '⨄' | '⨆', true) => (1.005, 0.477),
        ('⋃' | '⋁' | '⨄' | '⨆', false) => (0.781, 0.248),
        ('⋂' | '⋀' | '⨅', true) => (1.023, 0.455),
        ('⋂' | '⋀' | '⨅', false) => (0.799, 0.231),
        (c, true) if is_integral(c) => (1.022, 0.472),
        (c, false) if is_integral(c) => (0.825, 0.275),
        (_, true) => (1.023, 0.473),
        (_, false) => (0.799, 0.249),
    }
}

/// How far a subscript set in a missing Cambria Math drops under a base that is no run of characters, in
/// em of the base size.
const STAND_IN_SUBSCRIPT_DROP: f32 = 0.2;

/// Where the limits of a big operator set in a missing Cambria Math stand, in em of the base size:
/// the upper limit's box 0.2465 em over the operator's, the lower limit's 0.1435 em under it.
const STAND_IN_LIMITS: (f32, f32) = (0.2465, 0.1435);

/// The highest the top of a subscript beside a big operator set in a missing Cambria Math may stand, in
/// em of the base size: beside one in the size of a display equation or grown taller than its sign, then
/// inline.
const STAND_IN_OP_SUBSCRIPT_TOP: [f32; 2] = [0.16, 0.385];

/// The heights of a growing delimiter set in a missing Cambria Math, in em of the base size, of
/// brackets, then of bars; past the last it is exactly as tall as it must be. A delimiter takes the
/// first height that reaches 0.841 of twice the content's reach from the math axis, centred on the
/// axis.
const STAND_IN_DELIMITERS: [[f32; 7]; 2] = [[0.903, 1.073, 1.279, 1.523, 1.815, 2.169, 2.591], [0.845, 1.013, 1.217, 1.459, 1.751, 2.101, 2.521]];
const STAND_IN_DELIMITER_SHARE: f32 = 0.841;

/// The heights of the delimiter `c` (see [`STAND_IN_DELIMITERS`]).
fn stand_in_delimiters(c: char) -> [f32; 7] {
    let [brackets, bars] = STAND_IN_DELIMITERS;
    if matches!(c, '|' | '‖' | '∥' | '∣') { bars } else { brackets }
}

/// The height of the delimiter `c` set in a missing Cambria Math at `size`, where its content needs
/// `target` about the math axis.
fn stand_in_delimiter(c: char, target: f32, size: f32) -> f32 {
    let heights = stand_in_delimiters(c).into_iter().map(|h| h * size);
    heights.into_iter().find(|h| *h >= STAND_IN_DELIMITER_SHARE * target).unwrap_or(target)
}

/// The rows of an equation array or a matrix set in a missing Cambria Math, in em of the base size: a
/// row's baseline stands 0.3175 em plus the rows' depth and height below the last one, and at least
/// 1.172 em below it.
const STAND_IN_ROWS: (f32, f32) = (0.3175, 1.172);

/// The heights of a radical sign set in a missing Cambria Math, in em of the base size: 0.875 em,
/// then 1.107 em and 0.352 em more at each step up to 2.867 em, then exactly as tall as it must be.
/// The sign takes the first that covers its content, gap and rule; the room left over is shared above
/// and below the content.
const STAND_IN_RADICALS: (f32, f32, f32, f32) = (0.875, 1.107, 0.352, 2.867);

/// The height of a radical sign set in a missing Cambria Math at `size` over content, gap and rule
/// `target` tall (see [`STAND_IN_RADICALS`]).
fn stand_in_radical(target: f32, size: f32) -> f32 {
    let (first, second, step, last) = STAND_IN_RADICALS;
    let want = target / size - 1e-4;
    if want <= first {
        first * size
    } else if want <= last {
        (second + ((want - second) / step).max(0.0).ceil() * step) * size
    } else {
        target
    }
}

/// Limits over and under a base (`m:limUpp`, `m:limLow`) set in a missing Cambria Math, in em of
/// the base size: the upper limit stands 0.245 em over the base; the lower limit's top stands
/// 0.064 em under it, its baseline at least 0.606 em under it.
const STAND_IN_LIMIT_GAPS: (f32, f32, f32) = (0.245, 0.064, 0.606);

/// The script and script-script sizes, in percent of the text size, of an equation set in a
/// missing Cambria Math: rounded to half a point.
const STAND_IN_SCRIPT_PERCENT: (f32, f32) = (73.0, 60.0);

/// Constants as fractions of the em when there's no `MATH` table.
fn fallback(c: C) -> f32 {
    match c {
        C::MathLeading => 0.15,
        C::AxisHeight => 0.25,
        C::AccentBaseHeight => 0.45,
        C::FlattenedAccentBaseHeight => 0.66,
        C::SubscriptShiftDown => 0.2,
        C::SubscriptTopMax => 0.36,
        C::SubscriptBaselineDropMin => 0.05,
        C::SuperscriptShiftUp => 0.36,
        C::SuperscriptShiftUpCramped => 0.29,
        C::SuperscriptBottomMin => 0.11,
        C::SuperscriptBaselineDropMax => 0.25,
        C::SubSuperscriptGapMin => 0.2,
        C::SuperscriptBottomMaxWithSubscript => 0.36,
        C::SpaceAfterScript => 0.05,
        C::UpperLimitGapMin => 0.1,
        C::UpperLimitBaselineRiseMin => 0.2,
        C::LowerLimitGapMin => 0.1,
        C::LowerLimitBaselineDropMin => 0.6,
        C::StackTopShiftUp => 0.44,
        C::StackTopDisplayStyleShiftUp => 0.68,
        C::StackBottomShiftDown => 0.34,
        C::StackBottomDisplayStyleShiftDown => 0.69,
        C::StackGapMin => 0.12,
        C::StackDisplayStyleGapMin => 0.28,
        C::StretchStackTopShiftUp => 0.2,
        C::StretchStackBottomShiftDown => 0.6,
        C::StretchStackGapAboveMin => 0.1,
        C::StretchStackGapBelowMin => 0.1,
        C::FractionNumeratorShiftUp => 0.39,
        C::FractionNumeratorDisplayStyleShiftUp => 0.68,
        C::FractionDenominatorShiftDown => 0.34,
        C::FractionDenominatorDisplayStyleShiftDown => 0.69,
        C::FractionNumeratorGapMin => 0.04,
        C::FractionNumDisplayStyleGapMin => 0.12,
        C::FractionRuleThickness => 0.05,
        C::FractionDenominatorGapMin => 0.04,
        C::FractionDenomDisplayStyleGapMin => 0.12,
        C::SkewedFractionHorizontalGap => 0.35,
        C::SkewedFractionVerticalGap => 0.1,
        C::OverbarVerticalGap => 0.15,
        C::OverbarRuleThickness => 0.05,
        C::OverbarExtraAscender => 0.05,
        C::UnderbarVerticalGap => 0.15,
        C::UnderbarRuleThickness => 0.05,
        C::UnderbarExtraDescender => 0.05,
        C::RadicalVerticalGap => 0.05,
        C::RadicalDisplayStyleVerticalGap => 0.15,
        C::RadicalRuleThickness => 0.05,
        C::RadicalExtraAscender => 0.05,
        C::RadicalKernBeforeDegree => 0.28,
        C::RadicalKernAfterDegree => -0.55,
    }
}

/// Characters drawn as operators with their own spacing class.
fn class_of(c: char) -> Cls {
    match super::math_class(c) {
        MClass::Ord => Cls::Ord,
        MClass::Op => Cls::Op,
        MClass::Bin => Cls::Bin,
        MClass::Rel => Cls::Rel,
        MClass::Open => Cls::Open,
        MClass::Close => Cls::Close,
        MClass::Punct => Cls::Punct,
        MClass::Inner => Cls::Inner,
    }
}

/// [`class_of`] in an equation set in a missing Cambria Math: a colon is spaced like a comma, and a
/// middle dot like a letter. What follows an exclamation or question mark has the space a fraction has
/// beside it.
fn stand_in_class(c: char) -> Cls {
    match c {
        ':' => Cls::Punct,
        '\u{b7}' => Cls::Ord,
        '!' | '?' => Cls::Inner,
        c => class_of(c),
    }
}

/// Accents drawn across the whole base (stretched horizontally).
fn wide_accent(c: char) -> bool {
    matches!(
        c,
        '\u{20D6}'
            | '\u{20D7}'
            | '\u{20E1}'
            | '\u{20D0}'
            | '\u{20D1}'
            | '\u{2190}'
            | '\u{2192}'
            | '\u{2194}'
            | '\u{23DC}'
            | '\u{23DD}'
            | '\u{23DE}'
            | '\u{23DF}'
            | '\u{23B4}'
            | '\u{23B5}'
    )
}

impl<F: MathFonts> Ctx<'_, F> {
    /// The face behind index `i`.
    fn f(&self, i: Fi) -> F::Face {
        let faces = self.faces.borrow();
        faces.get(i).or_else(|| faces.first()).cloned().unwrap_or_else(|| self.fonts.math_face("Cambria Math").0)
    }
    /// The index of `face`, adding it when new.
    fn intern(&self, face: F::Face) -> Fi {
        let mut faces = self.faces.borrow_mut();
        if let Some(i) = faces.iter().position(|f| self.fonts.same(f, &face)) {
            return i;
        }
        faces.push(face);
        faces.len() - 1
    }
    /// Where a sign of another size comes from; `None` without a `MATH` table.
    fn signs(&self) -> Option<&Signs> {
        self.signs
            .get_or_init(|| {
                if let Some(table) = &self.t {
                    return Some(Signs { face: self.face, table: table.clone(), upem: self.upem });
                }
                let face = self.fonts.signs()?;
                let table = self.fonts.sign_table(&face)?;
                Some(Signs { upem: self.fonts.upem(&face).max(1.0), face: self.intern(face), table })
            })
            .as_ref()
    }
    /// [`Ctx::signs`] when `face` is theirs. The math face's own signs need no other face's file.
    fn signs_of(&self, face: Fi) -> Option<&Signs> {
        if face == self.face && self.t.is_none() { None } else { self.signs().filter(|signs| signs.face == face) }
    }
    /// The face that draws `c`: the math face, for a sign it lacks the one signs come from, else any
    /// other that has it.
    fn face_of(&self, c: char) -> Fi {
        let face = self.f(self.face);
        if self.fonts.covers(&face, c) {
            return self.face;
        }
        let sign = !c.is_alphabetic() || matches!(u32::from(c), 0x2100..=0x214F | 0x1D400..=0x1D7FF);
        let signs = if sign { self.fonts.signs().filter(|signs| self.fonts.covers(signs, c)) } else { None };
        signs.or_else(|| self.fonts.fallback(c, &face)).map_or(self.face, |face| self.intern(face))
    }
    fn scale(&self, level: u8) -> f32 {
        let (s1, s2) = match &self.t {
            Some(t) => (t.script_percent, t.script_script_percent),
            None => (70.0, 50.0),
        };
        let (s1, s2) = if self.stand_in { STAND_IN_SCRIPT_PERCENT } else { (s1, s2) };
        let s1 = if (30.0..=100.0).contains(&s1) { s1 } else { 70.0 };
        let s2 = if (20.0..=100.0).contains(&s2) { s2 } else { 50.0 };
        match level {
            0 => 1.0,
            1 => s1 / 100.0,
            _ => s2 / 100.0,
        }
    }
    /// The face of an ASCII character of an equation set in a missing Cambria Math: for its digits and upright
    /// words the one standing in for the text, for a sign whichever of the two has it nearer in width to
    /// its own.
    fn ascii_face(&self, c: char) -> Fi {
        let own = u32::from(c).checked_sub(0x21).and_then(|i| STAND_IN_ADVANCES.get(i as usize)).map_or(0.5, |w| f32::from(*w) / 2048.0);
        let off = |face: Fi| {
            let face = self.f(face);
            let width = self.fonts.advance(&face, self.fonts.glyph(&face, c)) / self.fonts.upem(&face).max(1.0);
            (width - own).abs()
        };
        if c.is_ascii_alphanumeric() || off(self.plain) <= off(self.face) { self.plain } else { self.face }
    }
    /// The size text of `size` has at a script level.
    fn sized(&self, size: f32, level: u8) -> f32 {
        let scaled = size * self.scale(level);
        if self.stand_in && level > 0 { ((scaled * 2.0).round() / 2.0).max(0.5) } else { scaled }
    }
    fn size(&self, st: St) -> f32 {
        self.sized(st.base, st.level)
    }
    /// A constant in points at the style's size.
    fn k(&self, c: C, st: St) -> f32 {
        let size = self.size(st);
        if self.stand_in
            && let Some(v) = stand_in(c)
        {
            return v * size;
        }
        match &self.t {
            Some(t) => t.get(c) * size / self.upem,
            None => fallback(c) * size,
        }
    }
    fn axis(&self, st: St) -> f32 {
        self.k(C::AxisHeight, st)
    }
    fn em(&self, st: St) -> f32 {
        self.size(st)
    }

    /// The text size structure `a[i]` is spaced by. A missing Cambria Math spaces a structure by its
    /// own text: the size of the run before it in its argument, else of its first run, else the
    /// size it was given. Another face spaces every structure by the equation's base size.
    fn structure_base(&self, a: &[MNode], i: usize, st: St) -> f32 {
        fn first_run(node: &MNode) -> Option<f32> {
            match node {
                MNode::Run(run) => run.size,
                node => {
                    (0..super::edit::child_count(node)).filter_map(|c| super::edit::child(node, c)).find_map(|arg| arg.iter().find_map(first_run))
                }
            }
        }
        if !self.stand_in {
            return st.base;
        }
        let before = a.get(..i).and_then(|before| before.iter().rev().find_map(|n| if let MNode::Run(r) = n { r.size } else { None }));
        before.or_else(|| a.get(i).and_then(first_run)).filter(|size| size.is_finite() && *size > 0.0).map_or(st.base, |size| size.clamp(1.0, 1638.0))
    }

    fn arg(&mut self, a: &[MNode], st: St, depth: usize) -> Bx {
        let atoms = self.row(a, st, depth, 0);
        let em = self.em(st);
        let mut b = compose(atoms.into_iter().map(|(b, _)| b).collect(), st, em);
        finalize(&mut b, &self.path, em);
        b
    }

    /// Child argument `c` of the node being laid out; an empty one shows a placeholder.
    fn sub(&mut self, c: usize, a: &[MNode], st: St, depth: usize) -> Bx {
        let me = self.node_stack.last().copied().unwrap_or(0);
        self.path.push((me, c));
        let b = if a.is_empty() { self.placeholder(st) } else { self.arg(a, st, depth) };
        self.path.pop();
        b
    }

    /// The dotted box an empty argument shows on screen.
    fn placeholder(&mut self, st: St) -> Bx {
        let em = self.em(st);
        // Where Cambria Math is missing it takes the room an empty argument has there.
        let (w, a, d, pad) = (em * if self.stand_in { 0.814 } else { 0.56 }, em * 0.7, em * 0.06, em * 0.05);
        let mut b = Bx { w: w + 2.0 * pad, a, d, ..Default::default() };
        let (x0, x1, y0, y1) = (pad, pad + w, -d, a);
        let width = (em * 0.035).max(0.4);
        for ((ax, ay), (bx, by)) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            let line = MItem::Line { x0: ax, y0: ay, x1: bx, y1: by, width, color: Rgb(0x60, 0x60, 0x60), dotted: true };
            b.items.push(MItem::ScreenOnly(Box::new(line)));
        }
        let path = self.path.clone();
        b.slot(&path, 0, pad);
        finalize(&mut b, &path, em);
        b
    }

    /// An empty equation: a grey prompt (screen only).
    fn hint(&mut self, st: St) -> Bx {
        let size = self.size(st);
        let rs = {
            let t = self.fonts.text_face(&self.text_font, false, false);
            TextFaceIx { face: self.intern(t.face), synth_bold: t.synth_bold, synth_italic: t.synth_italic }
        };
        let mut g = self.glyphs(rs.face, "Type an equation", size, 0, Rgb(0x80, 0x80, 0x80), (rs.synth_bold, rs.synth_italic));
        g.items = std::mem::take(&mut g.items).into_iter().map(|i| MItem::ScreenOnly(Box::new(i))).collect();
        g.glyph = None;
        g.cuts.clear();
        g.slots.clear();
        g.slot(&[], 0, 0.0);
        finalize(&mut g, &[], size);
        g
    }

    /// The atoms of a row with their alignment segment (`&` starts a new segment). `u0`: the
    /// unit offset of the row's first node (for caret slots).
    fn row(&mut self, a: &[MNode], st: St, depth: usize, u0: usize) -> Vec<(Bx, usize)> {
        let mut out = Vec::new();
        if depth > MAX_DEPTH {
            return out;
        }
        let mut seg = 0usize;
        let mut u = u0;
        for (i, n) in a.iter().enumerate() {
            self.nodes += 1;
            if self.nodes > MAX_NODES {
                break;
            }
            let path = self.path.clone();
            match n {
                MNode::Run(r) => {
                    let first = out.len();
                    for part in self.run_atoms(r, st, u, &path) {
                        match part {
                            RunPart::Atom(b) => out.push((b, seg)),
                            RunPart::Align(b) => {
                                seg += 1;
                                out.push((b, seg));
                            }
                        }
                    }
                    if let Some((b, _)) = out.get_mut(first) {
                        b.brk = r.brk;
                    }
                    u += r.text.chars().count();
                }
                MNode::Nary { .. } | MNode::Func { .. } => {
                    self.node_stack.push(i);
                    let st = St { base: self.structure_base(a, i, st), ..st };
                    let mut atoms = self.op_atoms(n, st, depth + 1);
                    self.node_stack.pop();
                    if let Some(f) = atoms.first_mut() {
                        f.slot(&path, u, 0.0);
                    }
                    if let Some(l) = atoms.last_mut() {
                        let w = l.w;
                        l.slot(&path, u + 1, w);
                    }
                    if let Some(l) = atoms.last_mut()
                        && self.stand_in
                    {
                        l.last = Cls::Inner;
                    }
                    for mut b in atoms {
                        b.em = Some(self.size(st));
                        out.push((b, seg));
                    }
                    u += 1;
                }
                _ => {
                    self.node_stack.push(i);
                    let st = St { base: self.structure_base(a, i, st), ..st };
                    let mut b = self.node(n, st, depth + 1);
                    self.node_stack.pop();
                    let w = b.w;
                    b.slot(&path, u, 0.0);
                    b.slot(&path, u + 1, w);
                    b.em = Some(self.size(st));
                    out.push((b, seg));
                    u += 1;
                }
            }
        }
        out
    }

    /// Glyph run for `text` in `face` at `size`: a box with ink extents.
    fn glyphs(&self, face: Fi, text: &str, size: f32, level: u8, color: Rgb, synth: (bool, bool)) -> Bx {
        self.set(face, text, size, level, color, synth, self.stand_in)
    }

    /// [`Ctx::glyphs`], with Cambria Math's advances for its digits, operators and upright words (`spaced`,
    /// see [`STAND_IN_ADVANCES`]) or the face's own.
    #[allow(clippy::too_many_arguments)]
    fn set(&self, face: Fi, text: &str, size: f32, level: u8, color: Rgb, synth: (bool, bool), spaced: bool) -> Bx {
        let mut shaped = self.fonts.shape(&self.f(face), text, level);
        let upem = self.fonts.upem(&self.f(face)).max(1.0);
        let k = size / upem;
        if spaced && synth == (false, false) {
            let starts: Vec<usize> = shaped.iter().map(|g| g.cluster).collect();
            for (i, glyph) in shaped.iter_mut().enumerate() {
                // Only a glyph that is one character and all of it: a ligature, and a letter with its
                // mark, keep the widths of their glyphs.
                let end = starts.get(i + 1).copied().unwrap_or(text.len());
                let shared = i.checked_sub(1).and_then(|p| starts.get(p)) == Some(&glyph.cluster);
                let mut cluster = text.get(glyph.cluster..end).unwrap_or("").chars();
                let alone = cluster.next().filter(|_| !shared && cluster.next().is_none());
                let own = alone.and_then(|c| u32::from(c).checked_sub(0x21)).and_then(|i| STAND_IN_ADVANCES.get(i as usize));
                if let Some(own) = own {
                    let advance = f32::from(*own) / 2048.0 * upem;
                    glyph.x_offset += (advance - glyph.x_advance) / 2.0;
                    glyph.x_advance = advance;
                }
            }
        }
        let mut x = 0.0f32;
        let mut b = Bx::default();
        let mut glyphs = Vec::with_capacity(shaped.len());
        let mut last_gid = None;
        for g in &shaped {
            let gx = x + g.x_offset * k;
            let gy = g.y_offset * k;
            if let Some((x0, y0, x1, y1)) = self.fonts.bounds(&self.f(face), g.gid) {
                b.a = b.a.max(y1 * k + gy);
                b.d = b.d.max(-y0 * k - gy);
                let _ = (x0, x1);
            }
            glyphs.push((g.gid, gx, gy));
            x += g.x_advance * k;
            last_gid = Some(g.gid);
        }
        b.w = x;
        // Character boundaries: where the first glyph of each character starts.
        let mut cuts = Vec::with_capacity(text.len() + 1);
        for (cb, _) in text.char_indices() {
            let mut gx = 0.0f32;
            let mut found = None;
            for g in &shaped {
                if g.cluster >= cb {
                    found = Some(gx);
                    break;
                }
                gx += g.x_advance * k;
            }
            cuts.push(found.unwrap_or(x));
        }
        cuts.push(x);
        b.cuts = cuts;
        if let (Some(t), Some(g)) = (&self.t, last_gid)
            && face == self.face
        {
            b.ic = t.italics.get(&g).copied().unwrap_or(0.0) * k;
        }
        if shaped.len() == 1
            && let Some(g) = last_gid
        {
            let attach = match (&self.t, self.fonts.bounds(&self.f(face), g)) {
                (Some(t), _) if face == self.face && t.top_accent.contains_key(&g) => t.top_accent.get(&g).copied().unwrap_or(0.0) * k,
                (_, Some((x0, _, x1, _))) => (x0 + x1) / 2.0 * k,
                _ => b.w / 2.0,
            };
            b.glyph = Some((face, g, attach));
        }
        if !glyphs.is_empty() {
            b.items.push(MItem::Glyphs { face, size, color, synth_bold: synth.0, synth_italic: synth.1, glyphs, text: text.to_string() });
        }
        b
    }

    /// A single glyph by id (size variants, assembly parts).
    fn glyph_id(&self, face: Fi, gid: u32, size: f32, color: Rgb) -> Bx {
        let k = size / self.fonts.upem(&self.f(face)).max(1.0);
        let mut b = Bx { w: self.fonts.advance(&self.f(face), gid) * k, ..Default::default() };
        if let Some((_, y0, _, y1)) = self.fonts.bounds(&self.f(face), gid) {
            b.a = y1 * k;
            b.d = -y0 * k;
        }
        if let Some(t) = self.signs_of(face).map(|signs| &signs.table) {
            b.ic = t.italics.get(&gid).copied().unwrap_or(0.0) * k;
        }
        b.items.push(MItem::Glyphs { face, size, color, synth_bold: false, synth_italic: false, glyphs: vec![(gid, 0.0, 0.0)], text: String::new() });
        b
    }

    /// A text atom with caret slots at its character boundaries (`k0`: the unit offset of its
    /// first character). `normal`: of normal text, set in a font of its own.
    #[allow(clippy::too_many_arguments)]
    fn text_atom(
        &self,
        face: Fi,
        text: &str,
        size: f32,
        level: u8,
        color: Rgb,
        synth: (bool, bool),
        normal: bool,
        path: &[(usize, usize)],
        k0: usize,
    ) -> Bx {
        let mut b = self.set(face, text, size, level, color, synth, self.stand_in && !normal);
        // In normal text only the partial differential and nabla take the room of a letter.
        let letter = |c: &char| match c {
            '\u{2202}' | '\u{2207}' => true,
            c => !normal && is_letter(*c) && !(c.is_ascii() && synth == (false, false)),
        };
        if let Some(c) = text.chars().find(letter).filter(|_| self.stand_in) {
            let own = if face == self.face { None } else { self.fonts.line_box(&self.f(face), c) };
            let (a, d) = own.unwrap_or(STAND_IN_LETTER_BOX);
            (b.a, b.d) = (a * size, d * size);
        } else if self.stand_in && !normal && text.chars().any(|c| c.is_ascii_digit()) {
            b.a = b.a.max(STAND_IN_DIGIT_HEIGHT * size);
        }
        let cuts = std::mem::take(&mut b.cuts);
        for (j, x) in cuts.iter().enumerate() {
            b.slot(path, k0 + j, *x);
        }
        b.em = Some(size);
        b
    }

    fn run_atoms(&self, r: &MRun, st: St, u0: usize, path: &[(usize, usize)]) -> Vec<RunPart> {
        let mut out = Vec::new();
        let size = self.sized(r.size.filter(|s| s.is_finite()).unwrap_or(self.base).clamp(1.0, 1638.0), st.level);
        // The colour as it shows: its base as sRGB with its transforms; a theme slot, which an
        // equation has no theme for, takes the equation's colour.
        let color = r.color.as_ref().and_then(|c| crate::display::shown_rgb(c, &|_| None)).unwrap_or(self.color);
        if r.nor {
            // Normal text: the text font, upright unless asked.
            let fam = r.font.clone().filter(|f| !f.eq_ignore_ascii_case("Cambria Math")).unwrap_or_else(|| self.text_font.clone());
            let (bold, italic) = match r.sty {
                Some(MSty::Bold) => (true, false),
                Some(MSty::Italic) => (false, true),
                Some(MSty::BoldItalic) => (true, true),
                _ => (false, false),
            };
            let rs = {
                let t = self.fonts.text_face(&fam, bold, italic);
                TextFaceIx { face: self.intern(t.face), synth_bold: t.synth_bold, synth_italic: t.synth_italic }
            };
            // Letters the text font lacks (Chinese in a Times New Roman placeholder) come from a
            // face that has them, run by run.
            let face_for = |c: char| {
                if self.fonts.covers(&self.f(rs.face), c) || c.is_whitespace() {
                    rs.face
                } else {
                    self.fonts.fallback(c, &self.f(rs.face)).map(|f| self.intern(f)).unwrap_or(rs.face)
                }
            };
            let mut runs: Vec<(usize, String, Fi)> = Vec::new();
            for (k, c) in r.text.chars().enumerate() {
                let face = face_for(c);
                match runs.last_mut() {
                    Some((_, text, f)) if *f == face => text.push(c),
                    _ => runs.push((k, c.to_string(), face)),
                }
            }
            for (k, text, face) in runs {
                let synth =
                    if face == rs.face { (rs.synth_bold, rs.synth_italic) } else { (bold && self.fonts.weight(&self.f(face)) < 600.0, false) };
                let mut b = self.text_atom(face, &text, size, 0, color, synth, true, path, u0 + k);
                b.glyph = None;
                out.push(RunPart::Atom(b.cls(Cls::Ord)));
            }
            return out;
        }
        // Map characters (math alphabets, operators) and split into atoms by class.
        let mut cur = String::new();
        let mut cur_k0 = 0usize;
        let mut cur_face: Option<Fi> = None;
        let mut synth = (false, false);
        let flush = |cur: &mut String, k0: usize, face: Option<Fi>, synth: (bool, bool), out: &mut Vec<RunPart>| {
            if !cur.is_empty() {
                let f = face.unwrap_or(self.face);
                let b = self.text_atom(f, cur, size, st.level, color, synth, false, path, u0 + k0);
                out.push(RunPart::Atom(b.cls(Cls::Ord)));
                cur.clear();
            }
        };
        // A zero-width (or space) atom that takes no part in spacing, with its two slots.
        let blank = |w: f32, k: usize| {
            let mut b = Bx { w, transparent: true, ..Default::default() };
            b.slot(path, u0 + k, 0.0);
            b.slot(path, u0 + k + 1, w);
            b
        };
        for (k, c) in r.text.chars().enumerate() {
            if c == '&' && !r.lit {
                flush(&mut cur, cur_k0, cur_face, synth, &mut out);
                out.push(RunPart::Align(blank(0.0, k)));
                continue;
            }
            let c = if r.lit {
                c
            } else {
                match c {
                    '-' => '−',
                    '*' => '∗',
                    '\'' => '′',
                    _ => c,
                }
            };
            // The partial differential is set like a lowercase Greek letter (italic by default).
            let is_letter = c.is_alphabetic() || c == '∂';
            let greek_cap = ('\u{391}'..='\u{3A9}').contains(&c);
            let (bold, italic) = match r.sty {
                Some(MSty::Plain) => (false, false),
                Some(MSty::Bold) => (true, false),
                Some(MSty::Italic) => (false, true),
                Some(MSty::BoldItalic) => (true, true),
                None => (false, is_letter && !greek_cap && !st.upright && r.scr == MScr::Roman && !r.lit),
            };
            let has = |face: Fi, c: char| self.fonts.covers(&self.f(face), c);
            // A letter written in a bold or italic math alphabet is set as such a letter is.
            let (c, bold, italic) = match plain_letter(c) {
                Some(plain) if !has(self.face, c) => plain,
                _ => (c, bold, italic),
            };
            let mapped = math_alnum(c, bold, italic, r.scr);
            // Without the math alphabet the plain letter is slanted and emboldened; a script, Fraktur or
            // double-struck one comes from the face signs come from.
            let lacks = mapped != c && !has(self.face, mapped) && (r.scr == MScr::Roman || !has(self.face_of(mapped), mapped));
            let (ch, asked) = if lacks { (c, (bold, italic)) } else { (mapped, (false, false)) };
            let of = if asked == (false, false) && self.plain != self.face && ch.is_ascii_graphic() { self.ascii_face(ch) } else { self.face_of(ch) };
            let face = Some(of).filter(|face| *face != self.face && !ch.is_whitespace());
            let cls = if r.lit {
                Cls::Ord
            } else if self.stand_in {
                stand_in_class(ch)
            } else {
                class_of(ch)
            };
            if ch == ' ' || ch == '\u{2061}' || ch == '\u{2062}' || ch == '\u{2063}' || ch == '\u{200B}' {
                flush(&mut cur, cur_k0, cur_face, synth, &mut out);
                // A typed space in an equation is about 0.4 em wide; a missing Cambria Math's is its own.
                let space = if self.stand_in { STAND_IN_SPACE } else { 0.4 };
                out.push(RunPart::Atom(blank(if ch == ' ' { size * space } else { 0.0 }, k)));
                continue;
            }
            let same_face = cur_face == face;
            if cls != Cls::Ord || !same_face || asked != synth {
                flush(&mut cur, cur_k0, cur_face, synth, &mut out);
            }
            if cls != Cls::Ord {
                let f = face.unwrap_or(self.face);
                let mut b = self.text_atom(f, &ch.to_string(), size, st.level, color, asked, false, path, u0 + k).cls(cls);
                if self.stand_in && matches!(ch, '!' | '?') {
                    (b.first, b.last) = (Cls::Close, Cls::Inner);
                }
                out.push(RunPart::Atom(b));
                continue;
            }
            if cur.is_empty() {
                cur_k0 = k;
            }
            cur_face = face;
            synth = asked;
            cur.push(ch);
        }
        flush(&mut cur, cur_k0, cur_face, synth, &mut out);
        out
    }

    /// N-ary operators and functions: the operator atom (class Op) then the operand.
    fn op_atoms(&mut self, n: &MNode, st: St, depth: usize) -> Vec<Bx> {
        match n {
            MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e } => {
                let e = self.sub(2, e, st, depth);
                let loc = lim_loc.unwrap_or(if is_integral(*chr) { LimLoc::SubSup } else { LimLoc::UndOvr });
                let loc = if st.display { loc } else { LimLoc::SubSup };
                let size = self.size(st);
                // It grows over what is taller than the sign itself.
                let plain = self.glyphs(self.face_of(*chr), &chr.to_string(), size, 0, self.color, (false, false));
                let plain = plain.a + plain.d;
                let content = if *grow && (st.display || e.a + e.d > plain) { e.a + e.d } else { 0.0 };
                let op = self.big_operator(*chr, st.display, *grow, content, size).unwrap_or_else(|| {
                    let gid = self.fonts.glyph(&self.f(self.face), *chr);
                    if gid != 0 {
                        self.glyph_id(self.face, gid, size, self.color)
                    } else {
                        let s = if st.display { size * 1.4 } else { size };
                        self.glyphs(self.face_of(*chr), &chr.to_string(), s, 0, self.color, (false, false))
                    }
                });
                let op = op.named(*chr);
                let large = st.display || op.a + op.d > plain + 0.01 * size;
                // Centre the operator on the math axis.
                let (above, below) = stand_in_operator(*chr, st.display);
                let own = self.stand_in && (!*grow || op.a + op.d <= (above + below + 0.01) * size);
                let axis = if own { (above - below) / 2.0 * size } else { self.axis(st) };
                let dy = axis - (op.a - op.d) / 2.0;
                let mut ob = Bx { w: op.w, ..Default::default() };
                let ic = if self.stand_in && is_integral(*chr) { STAND_IN_INTEGRAL_SLANT * size } else { op.ic };
                ob.put(op, 0.0, dy);
                if own {
                    (ob.a, ob.d) = (above * size, below * size);
                }
                let sub = if *sub_hide { None } else { Some(self.sub(0, sub, st.script().cramp(), depth)) };
                let sup = if *sup_hide { None } else { Some(self.sub(1, sup, st.script(), depth)) };
                let opb = match loc {
                    LimLoc::UndOvr => self.limits(ob, sub, sup, ic, st, true),
                    LimLoc::SubSup => {
                        ob.ic = ic;
                        self.attach_op(ob, sub, sup, st, stand_in_operator(*chr, large), large)
                    }
                };
                vec![opb.cls(Cls::Op), e]
            }
            MNode::Func { name, e } => {
                let name = self.sub(0, name, St { upright: true, ..st }, depth);
                let e = self.sub(1, e, St { upright: false, ..st }, depth);
                vec![name.cls(Cls::Op), e]
            }
            _ => Vec::new(),
        }
    }

    /// The n-ary operator `chr` in the size a display equation sets it in (`display`), or as tall as what
    /// follows it, `content` (`grow`). `None` when it needs no size of its own or no face has one.
    fn big_operator(&self, chr: char, display: bool, grow: bool, content: f32, size: f32) -> Option<Bx> {
        if !display && content <= 0.0 {
            return None;
        }
        let Signs { face, table, upem } = self.signs()?;
        let gid = Some(self.fonts.glyph(&self.f(*face), chr)).filter(|gid| *gid != 0)?;
        let least = if display { table.display_operator_min_height * size / upem } else { 0.0 };
        if grow {
            return Some(self.stretch_v(chr, least.max(content), size).unwrap_or_else(|| self.glyph_id(*face, gid, size, self.color)));
        }
        // Display operators are about 1.2 em tall, a missing Cambria Math's as tall as their box:
        // the size variant nearest that.
        let (above, below) = stand_in_operator(chr, true);
        let want = if self.stand_in { (above + below) * upem } else { least.min(size * 1.2) * upem / size };
        let near = |c: &Construction| c.variants.iter().min_by(|a, b| (a.1 - want).abs().total_cmp(&(b.1 - want).abs())).copied();
        let (gid, tall) = table.vert.get(&gid).and_then(near).unwrap_or((gid, want));
        // A font without a variant near that size: scale the nearest one.
        let by = if tall > 0.0 { (want / tall).clamp(0.6, 1.5) } else { 1.0 };
        let by = if (0.9..=1.1).contains(&by) { 1.0 } else { by };
        Some(self.glyph_id(*face, gid, size * by, self.color))
    }

    /// Limits under and over `base` (centred), spaced as for big operators (`big`) or as
    /// accents-like limits.
    fn limits(&self, base: Bx, under: Option<Bx>, over: Option<Bx>, ic: f32, st: St, big: bool) -> Bx {
        let w = base.w.max(under.as_ref().map_or(0.0, |b| b.w)).max(over.as_ref().map_or(0.0, |b| b.w));
        let mut out = Bx { w, ..Default::default() };
        let (ba, bd) = (base.a, base.d);
        let bw = base.w;
        out.put(base, (w - bw) / 2.0, 0.0);
        if let Some(o) = over {
            let rise = if big && self.stand_in {
                STAND_IN_LIMITS.0 * self.size(st) + o.d
            } else if big {
                self.k(C::UpperLimitBaselineRiseMin, st).max(self.k(C::UpperLimitGapMin, st) + o.d)
            } else if self.stand_in {
                STAND_IN_LIMIT_GAPS.0 * self.size(st) + o.d
            } else {
                self.k(C::UpperLimitGapMin, st) + o.d
            };
            let x = (w - o.w) / 2.0 + ic / 2.0;
            out.put(o, x, ba + rise);
        }
        if let Some(u) = under {
            let drop = if big && self.stand_in {
                STAND_IN_LIMITS.1 * self.size(st) + u.a
            } else if big {
                self.k(C::LowerLimitBaselineDropMin, st).max(self.k(C::LowerLimitGapMin, st) + u.a)
            } else if self.stand_in {
                (STAND_IN_LIMIT_GAPS.1 * self.size(st) + u.a).max(STAND_IN_LIMIT_GAPS.2 * self.size(st))
            } else {
                self.k(C::LowerLimitGapMin, st) + u.a
            };
            let x = (w - u.w) / 2.0 - ic / 2.0;
            out.put(u, x, -bd - drop);
        }
        out
    }

    /// Limits beside a big operator, which is taller than its sign (`large`) or not: the superscript at
    /// its advance, the subscript tucked left under the slant by the italic correction. `boxed`: the
    /// operator's box where Cambria Math is missing ([`stand_in_operator`]).
    fn attach_op(&self, base: Bx, sub: Option<Bx>, sup: Option<Bx>, st: St, boxed: (f32, f32), large: bool) -> Bx {
        let ic = base.ic;
        let mut b = base;
        b.ic = 0.0;
        let (bw, bd) = (b.w, b.d);
        if self.stand_in {
            let top = STAND_IN_OP_SUBSCRIPT_TOP[usize::from(!large)];
            let size = self.size(st);
            let (up, down) = (boxed.0 * size - self.k(C::SuperscriptBaselineDropMax, st), boxed.1 * size + self.k(C::SubscriptBaselineDropMin, st));
            let mut out = Bx { w: bw, first: b.first, last: b.last, ..Default::default() };
            out.put(b, 0.0, 0.0);
            let mut w = bw;
            if let Some(p) = sup {
                w = w.max(bw + p.w);
                out.put(p, bw, up);
            }
            if let Some(s) = sub {
                let x = (bw - ic).max(0.0);
                let v = down.max(s.a - top * size);
                w = w.max(x + s.w);
                out.put(s, x, -v);
            }
            out.w = w;
            return out;
        }
        let mut out = self.attach(b, None, sup, st, false);
        if let Some(s) = sub {
            let v = self.k(C::SubscriptShiftDown, st).max(s.a - self.k(C::SubscriptTopMax, st)).max(bd + self.k(C::SubscriptBaselineDropMin, st));
            let x = (bw - ic).max(0.0);
            let sw = s.w;
            out.put(s, x, -v);
            out.w = out.w.max(x + sw + self.k(C::SpaceAfterScript, st));
        }
        out
    }

    /// Sub/superscripts after `base`. `char_base`: the base is a single character, or stands as one (no
    /// baseline drop).
    fn attach(&self, base: Bx, sub: Option<Bx>, sup: Option<Bx>, st: St, char_base: bool) -> Bx {
        let (bw, ba, bd, ic) = (base.w, base.a, base.d, base.ic);
        let (first, last) = (base.first, base.last);
        let mut out = Bx { w: bw, ..Default::default() };
        out.put(base, 0.0, 0.0);
        let mut u = 0.0f32;
        let mut v = 0.0f32;
        if let Some(p) = &sup {
            let shift = if st.cramped { self.k(C::SuperscriptShiftUpCramped, st) } else { self.k(C::SuperscriptShiftUp, st) };
            u = shift.max(p.d + self.k(C::SuperscriptBottomMin, st));
            if !char_base {
                u = u.max(ba - self.k(C::SuperscriptBaselineDropMax, st));
            }
        }
        if let Some(b) = &sub {
            v = self.k(C::SubscriptShiftDown, st).max(b.a - self.k(C::SubscriptTopMax, st));
            if !char_base {
                v = v.max(bd + if self.stand_in { STAND_IN_SUBSCRIPT_DROP * self.size(st) } else { self.k(C::SubscriptBaselineDropMin, st) });
            }
        }
        if let (Some(p), Some(b)) = (&sup, &sub) {
            let gap = (u - p.d) - (b.a - v);
            let min = self.k(C::SubSuperscriptGapMin, st);
            if gap < min && self.stand_in {
                // Both scripts move apart, by half the shortfall each, and the upper one's foot no lower than
                // it may stand beside another.
                u = (u + (min - gap) / 2.0).max(self.k(C::SuperscriptBottomMaxWithSubscript, st) + p.d);
                v += (min - gap) / 2.0;
            } else if gap < min {
                v += min - gap;
                let lift = self.k(C::SuperscriptBottomMaxWithSubscript, st) - (u - p.d);
                if lift > 0.0 {
                    u += lift;
                    v -= lift;
                }
            }
        }
        let space = self.k(C::SpaceAfterScript, st);
        let mut w = bw;
        if let Some(p) = sup {
            let x = bw + ic;
            w = w.max(x + p.w);
            out.put(p, x, u);
        }
        if let Some(b) = sub {
            let x = bw;
            w = w.max(x + b.w);
            out.put(b, x, -v);
        }
        out.w = w + if w > bw { space } else { 0.0 };
        out.first = first;
        out.last = last;
        out
    }

    /// A vertical size variant or assembly of `c` at least `target` tall (`None` without a
    /// `MATH` table or construction for the sign). It stands for `c` in the equation's text.
    fn stretch_v(&self, c: char, target: f32, size: f32) -> Option<Bx> {
        self.stretch(c, target, size, true).map(|b| b.named(c))
    }

    fn stretch_h(&self, c: char, target: f32, size: f32) -> Option<Bx> {
        self.stretch(c, target, size, false).map(|b| b.named(c))
    }

    fn stretch(&self, c: char, target: f32, size: f32, vertical: bool) -> Option<Bx> {
        let Signs { face, table: t, upem } = self.signs()?;
        let face = *face;
        let gid = self.fonts.glyph(&self.f(face), c);
        let con = if vertical { &t.vert } else { &t.horiz }.get(&gid)?;
        let k = size / upem;
        let target_fu = target / k;
        // The first variant big enough.
        if let Some((g, _)) = con.variants.iter().find(|(_, adv)| *adv >= target_fu - 1.0) {
            return Some(self.glyph_id(face, *g, size, self.color));
        }
        if con.parts.is_empty() {
            return con.variants.last().map(|(g, _)| self.glyph_id(face, *g, size, self.color));
        }
        // Assembly: repeat extenders until the parts span the target.
        let o = t.min_connector_overlap;
        let fixed: f32 = con.parts.iter().filter(|p| !p.extender).map(|p| p.full_advance).sum();
        let ext: f32 = con.parts.iter().filter(|p| p.extender).map(|p| p.full_advance).sum();
        let n_fixed = con.parts.iter().filter(|p| !p.extender).count();
        let n_ext = con.parts.len() - n_fixed;
        let mut reps = 0usize;
        if n_ext > 0 {
            while reps < 100 {
                let n = n_fixed + n_ext * reps;
                let len = fixed + ext * reps as f32 - o * n.saturating_sub(1) as f32;
                if len >= target_fu {
                    break;
                }
                reps += 1;
            }
        }
        let seq: Vec<_> = con.parts.iter().flat_map(|p| std::iter::repeat_n(*p, if p.extender { reps } else { 1 })).collect();
        if seq.is_empty() {
            return None;
        }
        let joints = seq.len().saturating_sub(1);
        let max_len: f32 = seq.iter().map(|p| p.full_advance).sum::<f32>() - o * joints as f32;
        // Spread the excess over the joints as extra overlap (within each connector's length).
        let excess = (max_len - target_fu).max(0.0);
        let per = if joints > 0 { excess / joints as f32 } else { 0.0 };
        let mut b = Bx::default();
        let mut pos = 0.0f32;
        let mut glyphs = Vec::with_capacity(seq.len());
        for (i, p) in seq.iter().enumerate() {
            if vertical {
                let y0 = self.fonts.bounds(&self.f(face), p.gid).map(|bb| bb.1).unwrap_or(0.0);
                glyphs.push((p.gid, 0.0, (pos - y0) * k));
                b.w = b.w.max(self.fonts.advance(&self.f(face), p.gid) * k);
            } else {
                glyphs.push((p.gid, pos * k, 0.0));
                if let Some((_, y0, _, y1)) = self.fonts.bounds(&self.f(face), p.gid) {
                    b.a = b.a.max(y1 * k);
                    b.d = b.d.max(-y0 * k);
                }
            }
            if let Some(next) = seq.get(i + 1) {
                let room = p.end_connector.min(next.start_connector).max(o);
                let ov = (o + per).min(room);
                pos += p.full_advance - ov;
            } else {
                pos += p.full_advance;
            }
        }
        if vertical {
            b.a = pos * k;
            b.d = 0.0;
        } else {
            b.w = pos * k;
        }
        b.items.push(MItem::Glyphs { face, size, color: self.color, synth_bold: false, synth_italic: false, glyphs, text: String::new() });
        Some(b)
    }

    /// A delimiter (or separator) glyph covering `a`/`d` around the axis (or the content exactly
    /// with `exact`).
    fn delimiter(&self, c: char, a: f32, d: f32, st: St, grow: bool, exact: bool) -> Bx {
        let size = self.size(st);
        let axis = self.axis(st);
        let mut glyph = self.set(self.face_of(c), &c.to_string(), size, 0, self.color, (false, false), false);
        glyph.glyph = None;
        if !grow {
            return glyph;
        }
        let target = if exact { a + d } else { 2.0 * (a - axis).max(d + axis) };
        if self.stand_in && !exact {
            let heights = stand_in_delimiters(c);
            let h = stand_in_delimiter(c, target, size);
            // The least height is the plain sign's own: it takes no other face to draw it.
            let plain = if self.t.is_some() { glyph.a + glyph.d } else { (glyph.a + glyph.d).max(heights[0] * size) };
            // A sign's own sizes may differ from these by a hundredth.
            let least = if heights.iter().any(|own| own * size == h) { h * 0.985 } else { h };
            let big = if h > plain { self.stretch_v(c, least, size) } else { None };
            let g = big.unwrap_or(glyph);
            let (w, dy) = (g.w, axis - (g.a - g.d) / 2.0);
            let mut out = Bx { w, ..Default::default() };
            out.put(g, 0.0, dy);
            out.a = axis + h / 2.0;
            out.d = h / 2.0 - axis;
            return out;
        }
        // Small content keeps the plain glyph where it sits.
        if glyph.a + glyph.d >= target - size * 0.02 {
            return glyph;
        }
        let Some(big) = self.stretch_v(c, target, size) else { return glyph };
        let dy = if exact { (a - d) / 2.0 - (big.a - big.d) / 2.0 } else { axis - (big.a - big.d) / 2.0 };
        let mut out = Bx { w: big.w, ..Default::default() };
        out.put(big, 0.0, dy);
        out
    }

    fn node(&mut self, n: &MNode, st: St, depth: usize) -> Bx {
        if depth > MAX_DEPTH {
            return Bx::default();
        }
        let d = depth + 1;
        let em = self.em(st);
        match n {
            MNode::Run(r) => {
                let atoms: Vec<Bx> = self
                    .run_atoms(r, st, 0, &self.path.clone())
                    .into_iter()
                    .map(|p| match p {
                        RunPart::Atom(b) | RunPart::Align(b) => b,
                    })
                    .collect();
                compose(atoms, st, em)
            }
            MNode::Frac { kind, num, den } => {
                let b = self.frac(*kind, num, den, st, d);
                if self.stand_in { b.cls(Cls::Inner) } else { b }
            }
            MNode::Script { kind, base, sub, sup } => {
                let b = self.sub(0, base, st, d);
                // In a missing Cambria Math a script stands by a word as it does by a letter.
                let word = self.stand_in && !base.is_empty() && base.iter().all(|node| matches!(node, MNode::Run(_)));
                let char_base = b.glyph.is_some() || word;
                let sub_b = if matches!(kind, ScriptKind::Sub | ScriptKind::SubSup | ScriptKind::Pre) {
                    Some(self.sub(1, sub, st.script().cramp(), d))
                } else {
                    None
                };
                let sup_b = if matches!(kind, ScriptKind::Sup | ScriptKind::SubSup | ScriptKind::Pre) {
                    Some(self.sub(2, sup, st.script(), d))
                } else {
                    None
                };
                if *kind == ScriptKind::Pre {
                    // Pre-scripts: attach to an empty base, then put the base after them.
                    let empty = Bx::default();
                    let mut pre = self.attach(empty, sub_b, sup_b, st, false);
                    let pw = pre.w;
                    let (f, l) = (b.first, b.last);
                    pre.w = pw + b.w;
                    pre.put(b, pw, 0.0);
                    pre.first = f;
                    pre.last = l;
                    return pre;
                }
                self.attach(b, sub_b, sup_b, st, char_base)
            }
            MNode::Rad { deg, deg_hide, e } => self.radical(deg, *deg_hide, e, st, d),
            MNode::Nary { .. } | MNode::Func { .. } => {
                let atoms = self.op_atoms(n, st, d);
                compose(atoms, st, em)
            }
            MNode::Delim { beg, end, sep, grow, shp_match, elems } => {
                let parts: Vec<Bx> = elems.iter().enumerate().map(|(k, e)| self.sub(k, e, st, d)).collect();
                let a = parts.iter().map(|b| b.a).fold(0.0f32, f32::max);
                let dd = parts.iter().map(|b| b.d).fold(0.0f32, f32::max);
                let mut row: Vec<Bx> = Vec::new();
                // Where Cambria Math is missing, a fraction, a matrix or further brackets right inside them stand
                // a thin space away.
                let inner = |node: Option<&MNode>| {
                    self.stand_in && st.level == 0 && matches!(node, Some(MNode::Frac { .. } | MNode::Matrix { .. } | MNode::Delim { .. }))
                };
                let space = |wide: bool| Bx { w: if wide { em / 6.0 } else { 0.0 }, ..Default::default() };
                if let Some(c) = beg {
                    row.push(self.delimiter(*c, a, dd, st, *grow, *shp_match).cls(Cls::Open));
                    row.push(space(inner(elems.first().and_then(|e| e.first()))));
                }
                let n = parts.len();
                for (i, p) in parts.into_iter().enumerate() {
                    row.push(p.cls(Cls::Inner));
                    if i + 1 < n
                        && let Some(c) = sep
                    {
                        row.push(self.delimiter(*c, a, dd, st, *grow, *shp_match).cls(Cls::Ord));
                    }
                }
                if let Some(c) = end {
                    row.push(space(inner(elems.last().and_then(|e| e.last()))));
                    row.push(self.delimiter(*c, a, dd, st, *grow, *shp_match).cls(Cls::Close));
                }
                // No spacing inside the brackets.
                let mut out = hcat(row);
                out.first = if beg.is_some() { Cls::Open } else { Cls::Inner };
                out.last = if end.is_some() { Cls::Close } else { Cls::Inner };
                out
            }
            MNode::Lim { upper, e, lim } => {
                let base = self.sub(0, e, st, d);
                let ls = St { upright: false, ..st.script() };
                let l = self.sub(1, lim, if *upper { ls } else { ls.cramp() }, d);
                let (f, la) = (base.first, base.last);
                let mut out =
                    if *upper { self.limits(base, None, Some(l), 0.0, st, false) } else { self.limits(base, Some(l), None, 0.0, st, false) };
                out.first = f;
                out.last = la;
                out
            }
            MNode::Acc { chr, e } => self.accent(*chr, e, st, d),
            MNode::Bar { top, e } => {
                let b = self.sub(0, e, st, d);
                let (w, a, dd) = (b.w, b.a, b.d);
                let mut out = Bx { w, ..Default::default() };
                out.put(b, 0.0, 0.0);
                let color = self.color;
                if *top {
                    let t = self.k(C::OverbarRuleThickness, st).max(0.4);
                    let y = a + self.k(C::OverbarVerticalGap, st);
                    out.rect(0.0, y, w, t, color);
                    out.a = out.a.max(y + t + self.k(C::OverbarExtraAscender, st));
                } else {
                    let t = self.k(C::UnderbarRuleThickness, st).max(0.4);
                    let y = -dd - self.k(C::UnderbarVerticalGap, st) - t;
                    out.rect(0.0, y, w, t, color);
                    out.d = out.d.max(-y + self.k(C::UnderbarExtraDescender, st));
                }
                out
            }
            MNode::BorderBox { hide, strike, e } => {
                let b = self.sub(0, e, st, d);
                let t = self.k(C::FractionRuleThickness, st).max(0.4);
                let pad = em * 0.12;
                let (w, a, dd) = (b.w + 2.0 * pad, b.a + pad, b.d + pad);
                let mut out = Bx { w: w + 2.0 * t, ..Default::default() };
                out.put(b, pad + t, 0.0);
                let color = self.color;
                let [ht, hb, hl, hr] = *hide;
                let (x0, x1, y0, y1) = (0.0, w + 2.0 * t, -dd - t, a + t);
                if !ht {
                    out.rect(x0, a, x1 - x0, t, color);
                }
                if !hb {
                    out.rect(x0, y0, x1 - x0, t, color);
                }
                if !hl {
                    out.rect(x0, y0, t, y1 - y0, color);
                }
                if !hr {
                    out.rect(x1 - t, y0, t, y1 - y0, color);
                }
                let [sh, sv, bltr, tlbr] = *strike;
                let mid = (a - dd) / 2.0;
                let line = |out: &mut Bx, p: (f32, f32, f32, f32)| {
                    out.items.push(MItem::Line { x0: p.0, y0: p.1, x1: p.2, y1: p.3, width: t, color, dotted: false })
                };
                if sh {
                    line(&mut out, (x0, mid, x1, mid));
                }
                if sv {
                    line(&mut out, ((x0 + x1) / 2.0, y0, (x0 + x1) / 2.0, y1));
                }
                if bltr {
                    line(&mut out, (x0, y0, x1, y1));
                }
                if tlbr {
                    line(&mut out, (x0, y1, x1, y0));
                }
                out.a = out.a.max(y1);
                out.d = out.d.max(-y0);
                out
            }
            MNode::Boxed { e } => self.sub(0, e, st, d),
            MNode::GroupChr { chr, top, e } => {
                let b = self.sub(0, e, st, d);
                let size = self.size(st);
                let g = self
                    .stretch_h(*chr, b.w, size)
                    .unwrap_or_else(|| self.glyphs(self.face_of(*chr), &chr.to_string(), size, 0, self.color, (false, false)));
                let w = b.w.max(g.w);
                let (ba, bd, bw) = (b.a, b.d, b.w);
                let (ga, gd, gw) = (g.a, g.d, g.w);
                let mut out = Bx { w, ..Default::default() };
                out.put(b, (w - bw) / 2.0, 0.0);
                if *top {
                    let y = ba + self.k(C::StretchStackGapAboveMin, st) + gd;
                    out.put(g, (w - gw) / 2.0, y);
                } else {
                    let y = -bd - self.k(C::StretchStackGapBelowMin, st) - ga;
                    out.put(g, (w - gw) / 2.0, y);
                }
                out
            }
            MNode::EqArr { rows } => self.eq_arr(rows, st, d),
            MNode::Matrix { rows, col_jc } => self.matrix(rows, col_jc, st, d),
            MNode::Phant { show, zero_wid, zero_asc, zero_desc, e } => {
                let mut b = self.sub(0, e, st, d);
                if !show {
                    b.items.clear();
                }
                if *zero_wid {
                    b.w = 0.0;
                }
                if *zero_asc {
                    b.a = 0.0;
                }
                if *zero_desc {
                    b.d = 0.0;
                }
                b.glyph = None;
                b
            }
        }
    }

    fn frac(&mut self, kind: FracKind, num: &[MNode], den: &[MNode], st: St, d: usize) -> Bx {
        let em = self.em(st);
        match kind {
            FracKind::Linear => {
                let n = self.sub(0, num, st, d);
                let dn = self.sub(1, den, st, d);
                let slash = self.glyphs(self.face, "/", self.size(st), st.level, self.color, (false, false)).cls(Cls::Ord);
                hcat(vec![n, slash, dn])
            }
            FracKind::Skewed => {
                let n = self.sub(0, num, st.script(), d);
                let dn = self.sub(1, den, st.script().cramp(), d);
                let size = self.size(st);
                let slash = self.glyphs(self.face, "\u{2044}", size, 0, self.color, (false, false));
                let gap = self.k(C::SkewedFractionHorizontalGap, st) / 2.0;
                let (nw, sw) = (n.w, slash.w);
                let mut out = Bx { w: n.w + gap + slash.w + gap + dn.w, ..Default::default() };
                let up = self.axis(st) + self.k(C::SkewedFractionVerticalGap, st) / 2.0;
                out.put(n, 0.0, up.max(0.0));
                out.put(slash, nw + gap, 0.0);
                out.put(dn, nw + gap + sw + gap, -self.k(C::SkewedFractionVerticalGap, st) / 2.0);
                out
            }
            FracKind::Bar | FracKind::NoBar => {
                let cs = st.frac();
                let n = self.sub(0, num, St { cramped: st.cramped, ..cs }, d);
                let dn = self.sub(1, den, cs.cramp(), d);
                let axis = self.axis(st);
                let (u, v) = if kind == FracKind::Bar || self.stand_in {
                    let t = self.k(C::FractionRuleThickness, st);
                    let (su, sd, gn, gd) = if st.display {
                        (
                            self.k(C::FractionNumeratorDisplayStyleShiftUp, st),
                            self.k(C::FractionDenominatorDisplayStyleShiftDown, st),
                            self.k(C::FractionNumDisplayStyleGapMin, st),
                            self.k(C::FractionDenomDisplayStyleGapMin, st),
                        )
                    } else {
                        (
                            self.k(C::FractionNumeratorShiftUp, st),
                            self.k(C::FractionDenominatorShiftDown, st),
                            self.k(C::FractionNumeratorGapMin, st),
                            self.k(C::FractionDenominatorGapMin, st),
                        )
                    };
                    (su.max(gn + t / 2.0 + axis + n.d), sd.max(gd + t / 2.0 - axis + dn.a))
                } else {
                    let (mut su, mut sd, gap) = if st.display {
                        (
                            self.k(C::StackTopDisplayStyleShiftUp, st),
                            self.k(C::StackBottomDisplayStyleShiftDown, st),
                            self.k(C::StackDisplayStyleGapMin, st),
                        )
                    } else {
                        (self.k(C::StackTopShiftUp, st), self.k(C::StackBottomShiftDown, st), self.k(C::StackGapMin, st))
                    };
                    let g = (su - n.d) - (dn.a - sd);
                    if g < gap {
                        su += (gap - g) / 2.0;
                        sd += (gap - g) / 2.0;
                    }
                    (su, sd)
                };
                // In a missing Cambria Math the rule is as wide as the wider of the two.
                let pad = if self.stand_in { 0.0 } else { em * 0.08 };
                let w = n.w.max(dn.w) + 2.0 * pad;
                let (nw, dw) = (n.w, dn.w);
                let mut out = Bx { w, ..Default::default() };
                out.put(n, (w - nw) / 2.0, u);
                out.put(dn, (w - dw) / 2.0, -v);
                if kind == FracKind::Bar {
                    let t = self.k(C::FractionRuleThickness, st).max(0.4);
                    out.rect(pad * 0.5, axis - t / 2.0, w - pad, t, self.color);
                }
                out
            }
        }
    }

    fn radical(&mut self, deg: &[MNode], deg_hide: bool, e: &[MNode], st: St, d: usize) -> Bx {
        let b = self.sub(1, e, st.cramp(), d);
        let size = self.size(st);
        let t = self.k(C::RadicalRuleThickness, st).max(0.4);
        let mut gap = if st.display { self.k(C::RadicalDisplayStyleVerticalGap, st) } else { self.k(C::RadicalVerticalGap, st) };
        let target = b.a + b.d + gap + t;
        let g = self.stretch_v('√', if self.stand_in { stand_in_radical(target, size) } else { target }, size).unwrap_or_else(|| {
            let mut g = self.glyphs(self.face_of('√'), "√", size, 0, self.color, (false, false));
            g.glyph = None;
            g
        });
        let height = if self.stand_in { stand_in_radical(target, size) } else { g.a + g.d };
        let extra = height - target;
        if extra > 0.0 {
            gap += extra / 2.0;
        }
        // The sign's top meets the rule over the base.
        let top = b.a + gap + t;
        let dy = top - g.a;
        let (ga, gd, gw) = (g.a, g.d, g.w);
        let mut sign = Bx { w: gw, ..Default::default() };
        sign.put(g, 0.0, dy);
        // A missing Cambria Math's sign stands as tall as its own heights say, whatever glyph draws it.
        let (ga, gd) = if self.stand_in {
            sign.a = top;
            sign.d = height - top;
            // In the glyph's own terms: its bottom at the sign's, its height the sign's.
            (top - dy, dy - top + height)
        } else {
            (ga, gd)
        };
        // Degree.
        let mut x0 = 0.0f32;
        let mut out = Bx::default();
        if !deg_hide {
            let db = self.sub(0, deg, St { level: (st.level + 2).min(2), display: false, cramped: true, full: false, ..st }, d);
            let kb = self.k(C::RadicalKernBeforeDegree, st);
            let ka = self.k(C::RadicalKernAfterDegree, st);
            let raise = self.t.as_ref().map_or(60.0, |t| t.radical_degree_bottom_raise_percent) / 100.0 * (ga + gd);
            let y = (dy - gd) + raise;
            let dw = db.w;
            out.put(db, kb, y);
            x0 = (kb + dw + ka).max(0.0);
        }
        let bw = b.w;
        out.put(sign, x0, 0.0);
        out.rect(x0 + gw, top - t, bw, t, self.color);
        out.put(b, x0 + gw, 0.0);
        out.w = x0 + gw + bw;
        out.a = out.a.max(top + self.k(C::RadicalExtraAscender, st));
        out
    }

    fn accent(&mut self, chr: char, e: &[MNode], st: St, d: usize) -> Bx {
        let b = self.sub(0, e, st.cramp(), d);
        let size = self.size(st);
        let color = self.color;
        // Overline-style accents are rules.
        if matches!(chr, '\u{305}' | '\u{AF}' | '\u{304}' | '\u{203E}') {
            let (w, a) = (b.w, b.a);
            let mut out = Bx { w, ..Default::default() };
            let (f, l) = (b.first, b.last);
            out.put(b, 0.0, 0.0);
            let t = self.k(C::OverbarRuleThickness, st).max(0.4);
            let y = a + self.k(C::OverbarVerticalGap, st);
            out.rect(0.0, y, w, t, color);
            out.first = f;
            out.last = l;
            return out;
        }
        let face = self.face_of(chr);
        let upem = self.fonts.upem(&self.f(face)).max(1.0);
        let gid = self.fonts.glyph(&self.f(face), chr);
        // Combining marks have no advance: compare the base with the accent's ink.
        let ink = self.fonts.bounds(&self.f(face), gid).map(|(x0, _, x1, _)| (x1 - x0) * size / upem).unwrap_or(0.0);
        let narrow = gid != 0 && b.w <= ink * 1.2;
        let mut acc = if wide_accent(chr) && gid != 0 && !narrow {
            self.stretch_h(chr, b.w, size).unwrap_or_else(|| self.glyph_id(face, gid, size, color))
        } else if gid != 0 {
            self.glyph_id(face, gid, size, color)
        } else {
            self.glyphs(self.face, &chr.to_string(), size, 0, color, (false, false))
        }
        .named(chr);
        acc.glyph = None;
        // Horizontal: the base's attachment point under the accent's.
        let base_x = b.glyph.map(|(_, _, ax)| ax).unwrap_or(b.w / 2.0);
        let single = acc.items.first().and_then(|it| match it {
            MItem::Glyphs { face, glyphs, .. } if glyphs.len() == 1 => glyphs.first().map(|g| (*face, g.0)),
            _ => None,
        });
        // The accent's own font says where it attaches and over what height it stands.
        let acc_x = match single {
            Some((face, g)) => {
                let k = size / self.fonts.upem(&self.f(face)).max(1.0);
                match self.signs_of(face).and_then(|signs| signs.table.top_accent.get(&g).copied()) {
                    Some(v) => v * k,
                    None => self.fonts.bounds(&self.f(face), g).map(|(x0, _, x1, _)| (x0 + x1) / 2.0 * k).unwrap_or(acc.w / 2.0),
                }
            }
            None => acc.w / 2.0,
        };
        // Vertical: accents sit on an x-height base; taller bases push them up.
        let abh = match single.filter(|(face, _)| *face != self.face).and_then(|(face, _)| self.signs_of(face)) {
            Some(signs) => signs.table.get(C::AccentBaseHeight) * size / signs.upem,
            None => self.k(C::AccentBaseHeight, st),
        };
        let raise = (b.a - abh).max(0.0);
        let (f, l, w, ic) = (b.first, b.last, b.w, b.ic);
        let glyph = b.glyph;
        let mut out = Bx { w, ..Default::default() };
        out.put(b, 0.0, 0.0);
        let mut x = base_x - acc_x;
        if x < 0.0 && acc.w > w {
            x = (w - acc.w) / 2.0;
        }
        out.put(acc, x, raise);
        out.first = f;
        out.last = l;
        out.ic = ic;
        out.glyph = glyph.filter(|_| false);
        out
    }

    /// Rows stacked and centred on the math axis; `gap`: least space between rows, `min_skip`:
    /// least baseline-to-baseline distance.
    fn stack_rows(&self, rows: Vec<(Bx, f32)>, st: St, gap: f32, min_skip: f32) -> (Bx, Vec<f32>) {
        // (row box, x) → baselines going down.
        let mut ys = Vec::with_capacity(rows.len());
        let mut y = 0.0f32;
        let mut prev_d: Option<f32> = None;
        for (b, _) in &rows {
            if let Some(pd) = prev_d {
                y -= (pd + gap + b.a).max(min_skip);
            }
            ys.push(y);
            prev_d = Some(b.d);
        }
        let top = rows.first().map_or(0.0, |(b, _)| b.a);
        let bottom = rows.last().map_or(0.0, |(b, _)| b.d) - ys.last().copied().unwrap_or(0.0);
        // Centre on the axis.
        let shift = self.axis(st) + (bottom - top) / 2.0;
        let mut out = Bx::default();
        let mut bases = Vec::with_capacity(ys.len());
        for ((b, x), yy) in rows.into_iter().zip(ys) {
            out.w = out.w.max(x + b.w);
            out.put(b, x, yy + shift);
            bases.push(yy + shift);
        }
        (out, bases)
    }

    fn eq_arr(&mut self, rows: &[Arg], st: St, d: usize) -> Bx {
        self.eq_rows(rows, st, d).0
    }

    /// Equation-array rows aligned at `&`, and each row's baseline.
    fn eq_rows(&mut self, rows: &[Arg], st: St, d: usize) -> (Bx, Vec<f32>) {
        let em = self.em(st);
        let me = self.node_stack.last().copied().unwrap_or(0);
        // Each row: segments split at `&`.
        let mut segs_rows: Vec<Vec<Bx>> = Vec::new();
        let mut row_paths = Vec::new();
        for (ri, r) in rows.iter().take(1000).enumerate() {
            self.path.push((me, ri));
            row_paths.push(self.path.clone());
            let atoms = if r.is_empty() { vec![(self.placeholder(st), 0)] } else { self.row(r, st, d, 0) };
            self.path.pop();
            let n = atoms.iter().map(|(_, s)| *s + 1).max().unwrap_or(1).min(64);
            let all: Vec<Bx> = atoms.iter().map(|(b, _)| b.clone()).collect();
            let gaps = gaps_between(&all, st, em);
            let mut segs: Vec<Vec<Bx>> = vec![Vec::new(); n];
            for (i, (mut b, s)) in atoms.into_iter().enumerate() {
                // Keep the spacing before an atom with the atom.
                let g = gaps.get(i).copied().unwrap_or(0.0);
                if g > 0.0 {
                    let mut wrapped = Bx { w: g + b.w, a: b.a, d: b.d, first: b.first, last: b.last, ..Default::default() };
                    wrapped.put(b, g, 0.0);
                    b = wrapped;
                }
                if let Some(seg) = segs.get_mut(s.min(n - 1)) {
                    seg.push(b);
                }
            }
            segs_rows.push(segs.into_iter().map(hcat).collect());
        }
        let ncols = segs_rows.iter().map(|r| r.len()).max().unwrap_or(1);
        let mut col_w = vec![0.0f32; ncols];
        for r in &segs_rows {
            for (i, b) in r.iter().enumerate() {
                if let Some(c) = col_w.get_mut(i) {
                    *c = c.max(b.w);
                }
            }
        }
        let total: f32 = col_w.iter().sum();
        let mut placed = Vec::new();
        for (r, path) in segs_rows.into_iter().zip(row_paths) {
            let mut row = Bx::default();
            let mut x = 0.0f32;
            let single = r.len() == 1 && ncols > 1;
            for (i, b) in r.into_iter().enumerate() {
                let cw = col_w.get(i).copied().unwrap_or(0.0);
                let bw = b.w;
                let dx = if ncols == 1 {
                    // Rows without `&` are centred over each other.
                    (cw - bw) / 2.0
                } else if single {
                    // A row without `&` aligns with the first column's right edge.
                    cw - bw
                } else if i % 2 == 0 {
                    cw - bw
                } else {
                    0.0
                };
                row.put(b, x + dx, 0.0);
                x += cw;
                row.w = row.w.max(x);
            }
            let rx = if ncols == 1 { (total - row.w) / 2.0 } else { 0.0 };
            finalize(&mut row, &path, em);
            placed.push((row, rx.max(0.0)));
        }
        // Rows of a missing Cambria Math stand further apart (see `STAND_IN_ROWS`).
        let (gap, skip) = if self.stand_in { STAND_IN_ROWS } else { (0.1, 1.1) };
        let (mut out, bases) = self.stack_rows(placed, st, em * gap, em * skip);
        out.w = out.w.max(total);
        (out, bases)
    }

    /// A display equation with numbers (`#`): the equation centred on the line, each row's
    /// number at the right margin. Automatic numbers (`#` alone) count up from `counter`.
    fn numbered(&mut self, rows: &[Arg], st: St, avail: f32, counter: &mut u32) -> Bx {
        let em = self.em(st);
        let parts: Vec<(Arg, Arg, usize)> =
            rows.iter().take(1000).map(|r| split_number(r).unwrap_or_else(|| (r.clone(), Vec::new(), usize::MAX))).collect();
        self.node_stack.push(0);
        let eq_rows: Vec<Arg> = parts.iter().map(|(e, _, _)| e.clone()).collect();
        let (eq, bases) = self.eq_rows(&eq_rows, st, 1);
        // Numbers.
        let mut nums = Vec::new();
        for (ri, (_, num, hash)) in parts.iter().enumerate() {
            if *hash == usize::MAX {
                nums.push(None);
                continue;
            }
            self.path.push((0, ri));
            let path = self.path.clone();
            // Every numbered equation counts; `#` alone shows the count.
            *counter = counter.saturating_add(1);
            let b = if num.is_empty() {
                let r = MRun { text: format!("({counter})"), sty: Some(MSty::Plain), ..Default::default() };
                let mut b = compose(
                    self.run_atoms(&r, St { upright: true, ..st }, 0, &path)
                        .into_iter()
                        .map(|p| match p {
                            RunPart::Atom(b) | RunPart::Align(b) => b,
                        })
                        .collect(),
                    st,
                    em,
                );
                b.slots.clear();
                b.slot(&path, hash + 1, 0.0);
                b
            } else {
                let atoms = self.row(num, st, 2, hash + 1);
                let mut b = compose(atoms.into_iter().map(|(b, _)| b).collect(), st, em);
                b.slot(&path, hash + 1, 0.0);
                b
            };
            let mut b = b;
            finalize(&mut b, &path, em);
            self.path.pop();
            nums.push(Some(b));
        }
        self.node_stack.pop();
        let num_w = nums.iter().flatten().map(|b| b.w).fold(0.0f32, f32::max);
        let gap = em;
        let mut x_eq = ((avail - eq.w) / 2.0).max(0.0);
        if x_eq + eq.w + gap + num_w > avail {
            x_eq = (avail - num_w - gap - eq.w).max(0.0);
        }
        let width = avail.max(x_eq + eq.w + gap + num_w);
        let mut out = Bx { w: width, ..Default::default() };
        out.put(eq, x_eq, 0.0);
        for (b, y) in nums.into_iter().zip(bases) {
            if let Some(b) = b {
                let bw = b.w;
                out.put(b, width - bw, y);
            }
        }
        out
    }

    /// A display equation, broken into lines where it is wider than `avail` or a run asks for a
    /// manual break (`m:brk`). Breaks fall only at top-level binary operators and relations (never
    /// inside a fraction, radical, script or matrix), before or after the operator as `m:brkBin`
    /// says; lines are filled greedily and a term wider than the line overflows it. The first line
    /// starts at the left; the rest are indented by `m:wrapIndent`, set flush right with
    /// `m:wrapRight`, or aligned at an operator of the first line (`m:alnAt`).
    fn wrapped(&mut self, a: &[MNode], st: St, avail: f32, mp: &MathProps) -> Bx {
        let em = self.em(st);
        let atoms: Vec<Bx> = self.row(a, st, 0, 0).into_iter().map(|(b, _)| b).collect();
        let gaps = gaps_between(&atoms, st, em);
        let total: f32 = atoms.iter().map(|b| b.w).sum::<f32>() + gaps.iter().sum::<f32>();
        let manual = atoms.iter().skip(1).any(|b| b.brk.is_some());
        if atoms.len() < 2 || (!manual && total <= avail + 0.01) {
            let mut b = compose(atoms, st, em);
            finalize(&mut b, &self.path, em);
            return b;
        }
        let cls = classes(&atoms, self.stand_in);
        let n = atoms.len();
        let is_op = |i: usize| -> bool {
            atoms.get(i).is_some_and(|b| b.glyph.is_some() && !b.transparent)
                && cls.get(i).is_some_and(|c| matches!(c.0, Cls::Bin | Cls::Rel) && c.0 == c.1)
        };
        // Chunk starts (after the first): the atom index → forced (`Some(alnAt)`) and the
        // operator repeated at the start of the line it begins.
        let mut starts: std::collections::BTreeMap<usize, (Option<u8>, Option<usize>)> = std::collections::BTreeMap::new();
        for i in 1..n {
            let op = is_op(i);
            let at = if op && mp.brk_bin != BrkBin::Before { i + 1 } else { i };
            if at == 0 || at >= n {
                continue;
            }
            let repeat = (op && mp.brk_bin == BrkBin::Repeat).then_some(i);
            let forced = atoms.get(i).and_then(|b| b.brk);
            if op || forced.is_some() {
                let e = starts.entry(at).or_insert((None, None));
                if forced.is_some() {
                    e.0 = forced;
                }
                if repeat.is_some() {
                    e.1 = repeat;
                }
            }
        }
        // Chunks: [s, e) with their width inside and the gap before them.
        let mut bounds: Vec<usize> = vec![0];
        bounds.extend(starts.keys().copied());
        bounds.push(n);
        let width_of = |s: usize, e: usize| -> f32 {
            (s..e).map(|i| atoms.get(i).map_or(0.0, |b| b.w) + if i > s { gaps.get(i).copied().unwrap_or(0.0) } else { 0.0 }).sum()
        };
        // The operator glyphs a repeated operator shows at the end of one line and the start of
        // the next.
        let repeats: std::collections::HashMap<usize, (Option<Bx>, Bx)> = starts
            .values()
            .filter_map(|v| v.1)
            .filter_map(|i| {
                let b = atoms.get(i)?;
                let (end, start) = match op_char(b) {
                    Some('−' | '-') => match mp.brk_bin_sub {
                        BrkBinSub::MinusMinus => ('−', '−'),
                        BrkBinSub::MinusPlus => ('−', '+'),
                        BrkBinSub::PlusMinus => ('+', '−'),
                    },
                    Some(c) => (c, c),
                    None => return None,
                };
                let end = (Some(end) != op_char(b)).then(|| self.op_glyph(b, end, st)).flatten();
                Some((i, (end, self.op_glyph(b, start, st)?)))
            })
            .collect();
        let indent = if mp.wrap_indent.is_finite() { mp.wrap_indent.clamp(0.0, 1584.0) } else { 0.0 }.min(avail * 0.5);
        // Greedy fill: lines as lists of chunks (index into `bounds`).
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut cur_w = 0.0f32;
        let mut auto = false;
        for c in 0..bounds.len().saturating_sub(1) {
            let (s, e) = (bounds.get(c).copied().unwrap_or(0), bounds.get(c + 1).copied().unwrap_or(n));
            let w = width_of(s, e);
            let lead = gaps.get(s).copied().unwrap_or(0.0);
            let info = starts.get(&s).copied();
            let copy_w = info.and_then(|v| v.1).and_then(|i| repeats.get(&i)).map_or(0.0, |r| r.1.w + lead);
            let line_avail = if lines.len() <= 1 || mp.wrap_right { avail } else { avail - indent };
            match lines.last_mut() {
                Some(l) if info.is_some_and(|v| v.0.is_none()) && cur_w + lead + w <= line_avail + 0.01 => {
                    l.1 = c + 1;
                    cur_w += lead + w;
                }
                Some(_) if info.is_some_and(|v| v.0.is_none()) => {
                    auto = true;
                    lines.push((c, c + 1));
                    cur_w = copy_w + w;
                }
                _ => {
                    lines.push((c, c + 1));
                    cur_w = copy_w + w;
                }
            }
        }
        // Build each line's box.
        let ops: Vec<bool> = (0..n).map(is_op).collect();
        let path = self.path.clone();
        let mut atoms: Vec<Option<Bx>> = atoms.into_iter().map(Some).collect();
        let mut boxes: Vec<(Bx, Option<u8>)> = Vec::with_capacity(lines.len());
        let mut ops_x: Vec<f32> = Vec::new();
        for (li, &(c0, c1)) in lines.iter().enumerate() {
            let (s, e) = (bounds.get(c0).copied().unwrap_or(0), bounds.get(c1).copied().unwrap_or(n));
            let info = starts.get(&s).copied();
            let next = lines.get(li + 1).and_then(|l| bounds.get(l.0)).and_then(|s| starts.get(s)).and_then(|v| v.1);
            let mut row = Bx::default();
            let mut x = 0.0f32;
            let copy = info.and_then(|v| v.1).and_then(|i| repeats.get(&i)).map(|r| r.1.clone());
            let has_copy = copy.is_some();
            if let Some(cb) = copy {
                let w = cb.w;
                row.put(cb, 0.0, 0.0);
                x = w;
            }
            for i in s..e {
                let Some(mut b) = atoms.get_mut(i).and_then(Option::take) else { continue };
                if i > s || has_copy {
                    x += gaps.get(i).copied().unwrap_or(0.0);
                }
                if next == Some(i)
                    && let Some((Some(end), _)) = repeats.get(&i)
                {
                    let mut r = end.clone();
                    let k = if b.w > 0.0 { r.w / b.w } else { 1.0 };
                    r.slots = std::mem::take(&mut b.slots)
                        .into_iter()
                        .map(|mut sl| {
                            sl.x *= k;
                            sl
                        })
                        .collect();
                    b = r;
                }
                if li == 0 && ops.get(i).copied().unwrap_or(false) {
                    ops_x.push(x);
                }
                let w = b.w;
                row.put(b, x, 0.0);
                x += w;
            }
            row.w = x;
            finalize(&mut row, &path, em);
            boxes.push((row, info.and_then(|v| v.0)));
        }
        let widest = boxes.iter().map(|(b, _)| b.w).fold(0.0f32, f32::max);
        let right = if auto { avail.max(widest) } else { widest };
        let mut placed = Vec::with_capacity(boxes.len());
        for (li, (b, aln)) in boxes.into_iter().enumerate() {
            let x = if li == 0 {
                0.0
            } else if let Some(ax) = aln.filter(|a| *a > 0).and_then(|a| ops_x.get(a as usize - 1)) {
                *ax
            } else if mp.wrap_right {
                (right - b.w).max(0.0)
            } else {
                indent
            };
            placed.push((b, x));
        }
        // Stack the lines down from the first one's baseline.
        let (gap, skip) = (em * 0.2, em * 1.25);
        let mut out = Bx::default();
        let mut y = 0.0f32;
        let mut prev_d: Option<f32> = None;
        for (b, x) in placed {
            if let Some(pd) = prev_d {
                y -= (pd + gap + b.a).max(skip);
            }
            prev_d = Some(b.d);
            out.w = out.w.max(x + b.w);
            out.put(b, x, y);
        }
        out.w = out.w.max(right);
        out
    }

    /// Operator `c` drawn like the operator atom `like` (its face, size and colour), without
    /// caret slots.
    fn op_glyph(&self, like: &Bx, c: char, st: St) -> Option<Bx> {
        let MItem::Glyphs { face, size, color, synth_bold, synth_italic, .. } = like.items.iter().find(|i| matches!(i, MItem::Glyphs { .. }))? else {
            return None;
        };
        let face = if self.fonts.covers(&self.f(*face), c) { *face } else { self.face };
        let mut b = self.glyphs(face, &c.to_string(), *size, st.level, *color, (*synth_bold, *synth_italic));
        b.cuts.clear();
        Some(b.cls(like.first))
    }

    fn matrix(&mut self, rows: &[Vec<Arg>], col_jc: &[ColJc], st: St, d: usize) -> Bx {
        let em = self.em(st);
        let mut cells: Vec<Vec<Bx>> = Vec::new();
        let mut flat = 0usize;
        for r in rows.iter().take(1000) {
            let mut row = Vec::new();
            for (ci, c) in r.iter().enumerate() {
                if ci < 64 {
                    row.push(self.sub(flat, c, st, d));
                }
                flat += 1;
            }
            cells.push(row);
        }
        let ncols = cells.iter().map(|r| r.len()).max().unwrap_or(0);
        let mut col_w = vec![0.0f32; ncols];
        for r in &cells {
            for (i, b) in r.iter().enumerate() {
                if let Some(c) = col_w.get_mut(i) {
                    *c = c.max(b.w);
                }
            }
        }
        let gap = em * if self.stand_in { STAND_IN_COLUMN_GAP } else { 0.8 };
        let mut placed = Vec::new();
        for r in cells {
            let mut row = Bx::default();
            let mut x = 0.0f32;
            for (i, b) in r.into_iter().enumerate() {
                let cw = col_w.get(i).copied().unwrap_or(0.0);
                let bw = b.w;
                let dx = match col_jc.get(i).copied().unwrap_or_default() {
                    ColJc::Center => (cw - bw) / 2.0,
                    ColJc::Left => 0.0,
                    ColJc::Right => cw - bw,
                };
                row.put(b, x + dx, 0.0);
                x += cw + gap;
            }
            row.w = (x - gap).max(0.0);
            placed.push((row, 0.0));
        }
        let (least, skip) = if self.stand_in { STAND_IN_ROWS } else { (0.25, 1.2) };
        let (mut out, _) = self.stack_rows(placed, st, em * least, em * skip);
        out.w = col_w.iter().sum::<f32>() + gap * ncols.saturating_sub(1) as f32;
        out
    }
}

/// The character an operator atom draws.
fn op_char(b: &Bx) -> Option<char> {
    b.items.iter().find_map(|i| match i {
        MItem::Glyphs { text, .. } => {
            let mut cs = text.chars();
            let c = cs.next()?;
            cs.next().is_none().then_some(c)
        }
        _ => None,
    })
}

enum RunPart {
    Atom(Bx),
    /// An `&` alignment mark (a zero-width atom holding its caret slots).
    Align(Bx),
}

/// Give the caret slots of argument `path` in `b` the argument's height.
fn finalize(b: &mut Bx, path: &[(usize, usize)], em: f32) {
    let (a, d) = (b.a.max(em * 0.72), b.d.max(em * 0.22));
    for s in &mut b.slots {
        if s.path == path && s.a <= 0.0 && s.d <= 0.0 {
            s.a = a - s.y;
            s.d = d + s.y;
        }
    }
}

/// Spacing before each atom (TeX rules: a binary operator after nothing, an operator, a
/// relation, an opening bracket or punctuation is ordinary, as is one before a relation,
/// closing bracket or punctuation), in the size of the text it stands in; `em` where an atom has none.
fn gaps_between(atoms: &[Bx], st: St, em: f32) -> Vec<f32> {
    let cls = classes(atoms, st.stand_in);
    let solid: Vec<usize> = (0..atoms.len()).filter(|i| atoms.get(*i).is_some_and(|b| !b.transparent)).collect();
    let mut gaps = vec![0.0f32; atoms.len()];
    for k in 1..solid.len() {
        let (Some(&p), Some(&i)) = (solid.get(k - 1), solid.get(k)) else { continue };
        let (Some(l), Some(r)) = (cls.get(p), cls.get(i)) else { continue };
        let size = atoms.get(i).and_then(|b| b.em).or_else(|| atoms.get(p).and_then(|b| b.em)).unwrap_or(em);
        if let Some(g) = gaps.get_mut(i) {
            *g = spacing_mu(l.1, r.0, st) * size / 18.0;
        }
    }
    gaps
}

/// Each atom's classes (first, last) in context: a binary operator where TeX makes it ordinary
/// (a unary minus) becomes ordinary. An equation set in a missing Cambria Math (`stand_in`) keeps one
/// after a relation or a comma.
fn classes(atoms: &[Bx], stand_in: bool) -> Vec<(Cls, Cls)> {
    let mut cls: Vec<(Cls, Cls)> = atoms.iter().map(|b| (b.first, b.last)).collect();
    let solid: Vec<usize> = (0..atoms.len()).filter(|i| atoms.get(*i).is_some_and(|b| !b.transparent)).collect();
    for (k, &i) in solid.iter().enumerate() {
        let prev = k.checked_sub(1).and_then(|p| solid.get(p)).and_then(|p| cls.get(*p)).map(|c| c.1);
        let next = solid.get(k + 1).and_then(|n| cls.get(*n)).map(|c| c.0);
        if let Some(c) = cls.get_mut(i) {
            let kept = stand_in && matches!(prev, Some(Cls::Rel | Cls::Punct));
            if c.0 == Cls::Bin && !kept && matches!(prev, None | Some(Cls::Bin | Cls::Op | Cls::Rel | Cls::Open | Cls::Punct)) {
                c.0 = Cls::Ord;
                if c.1 == Cls::Bin {
                    c.1 = Cls::Ord;
                }
            }
            if c.1 == Cls::Bin && matches!(next, None | Some(Cls::Rel | Cls::Close | Cls::Punct)) {
                c.1 = Cls::Ord;
                if c.0 == Cls::Bin {
                    c.0 = Cls::Ord;
                }
            }
        }
    }
    cls
}

/// Atoms side by side with inter-atom spacing.
fn compose(mut atoms: Vec<Bx>, st: St, em: f32) -> Bx {
    if atoms.len() == 1
        && let Some(b) = atoms.pop()
    {
        return b;
    }
    let gaps = gaps_between(&atoms, st, em);
    let first = atoms.iter().find(|b| !b.transparent).map(|b| b.first).unwrap_or_default();
    let last = atoms.iter().rev().find(|b| !b.transparent).map(|b| b.last).unwrap_or_default();
    let ic = atoms.last().map(|b| b.ic).unwrap_or(0.0);
    let mut out = Bx::default();
    let mut x = 0.0f32;
    for (b, g) in atoms.into_iter().zip(gaps) {
        x += g;
        let w = b.w;
        out.put(b, x, 0.0);
        x += w;
    }
    out.w = x;
    out.first = first;
    out.last = last;
    out.ic = ic;
    out
}

/// Boxes side by side, no spacing.
fn hcat(parts: Vec<Bx>) -> Bx {
    let first = parts.first().map(|b| b.first).unwrap_or_default();
    let last = parts.last().map(|b| b.last).unwrap_or_default();
    let mut out = Bx::default();
    let mut x = 0.0f32;
    for b in parts {
        let w = b.w;
        out.put(b, x, 0.0);
        x += w;
    }
    out.w = x;
    out.first = first;
    out.last = last;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Math, MathProps, parse_linear};

    /// Boxes for letters: every character its own glyph, half an em wide, 0.7 em tall; no `MATH`
    /// table, so layout uses its fallback proportions.
    struct Boxes;

    impl MathFonts for Boxes {
        type Face = u8;
        fn math_face(&self, _: &str) -> (u8, Option<Arc<MathTable>>) {
            (0, None)
        }
        fn text_face(&self, _: &str, bold: bool, italic: bool) -> TextFace<u8> {
            TextFace { face: 1, synth_bold: bold, synth_italic: italic }
        }
        fn fallback(&self, _: char, _: &u8) -> Option<u8> {
            None
        }
        fn same(&self, a: &u8, b: &u8) -> bool {
            a == b
        }
        fn covers(&self, _: &u8, _: char) -> bool {
            true
        }
        fn glyph(&self, _: &u8, c: char) -> u32 {
            c as u32
        }
        fn upem(&self, _: &u8) -> f32 {
            1000.0
        }
        fn advance(&self, _: &u8, _: u32) -> f32 {
            500.0
        }
        fn bounds(&self, _: &u8, gid: u32) -> Option<(f32, f32, f32, f32)> {
            (gid != ' ' as u32).then_some((0.0, 0.0, 500.0, 700.0))
        }
        fn weight(&self, _: &u8) -> f32 {
            400.0
        }
        fn shape(&self, _: &u8, text: &str, _: u8) -> Vec<Shaped> {
            text.char_indices().map(|(i, c)| Shaped { gid: c as u32, cluster: i, x_advance: 500.0, ..Default::default() }).collect()
        }
    }

    /// [`Boxes`] standing in for a missing Cambria Math, with a table for mathematics or without.
    struct StandIn(bool);

    impl MathFonts for StandIn {
        type Face = u8;
        fn math_face(&self, family: &str) -> (u8, Option<Arc<MathTable>>) {
            (Boxes.math_face(family).0, self.0.then(|| Arc::new(MathTable::default())))
        }
        fn text_face(&self, family: &str, bold: bool, italic: bool) -> TextFace<u8> {
            Boxes.text_face(family, bold, italic)
        }
        fn fallback(&self, c: char, face: &u8) -> Option<u8> {
            Boxes.fallback(c, face)
        }
        fn same(&self, a: &u8, b: &u8) -> bool {
            a == b
        }
        fn covers(&self, _: &u8, _: char) -> bool {
            true
        }
        fn glyph(&self, face: &u8, c: char) -> u32 {
            Boxes.glyph(face, c)
        }
        fn upem(&self, face: &u8) -> f32 {
            Boxes.upem(face)
        }
        fn advance(&self, face: &u8, gid: u32) -> f32 {
            Boxes.advance(face, gid)
        }
        fn bounds(&self, face: &u8, gid: u32) -> Option<(f32, f32, f32, f32)> {
            // (A digit one lower than the other characters.)
            Boxes.bounds(face, gid).map(|(x0, y0, x1, y1)| (x0, y0, x1, if gid == u32::from('1') { 600.0 } else { y1 }))
        }
        fn weight(&self, face: &u8) -> f32 {
            Boxes.weight(face)
        }
        fn shape(&self, face: &u8, text: &str, level: u8) -> Vec<Shaped> {
            Boxes.shape(face, text, level)
        }
        fn stands_in(&self, family: &str) -> bool {
            family == "Cambria Math"
        }
        fn line_box(&self, face: &u8, _: char) -> Option<(f32, f32)> {
            (*face == 1).then_some((0.9, 0.3))
        }
    }

    /// `linear` with every run set at `size`, laid out in a paragraph of `base`-point text with
    /// Cambria Math missing.
    fn stand_in(linear: &str, size: f32, base: f32, display: bool) -> MathLayout<u8> {
        fn sized(nodes: &mut Arg, size: f32) {
            for node in nodes.iter_mut() {
                match node {
                    MNode::Run(run) => run.size = Some(size),
                    node => {
                        for i in 0..super::super::edit::child_count(node) {
                            if let Some(arg) = super::super::edit::child_mut(node, i) {
                                sized(arg, size);
                            }
                        }
                    }
                }
            }
        }
        let mut nodes = parse_linear(linear);
        sized(&mut nodes, size);
        let text = Base { size: base, color: Rgb(0, 0, 0), font: "Body".into() };
        layout_equation(&StandIn(false), &Math { nodes, ..Default::default() }, "", &text, display, 400.0, &MathProps::default(), &mut 0)
    }

    /// Each glyph run's size and baseline (y up).
    fn runs(m: &MathLayout<u8>) -> Vec<(String, f32, f32)> {
        m.items
            .iter()
            .filter_map(|i| if let MItem::Glyphs { size, glyphs, text, .. } = i { glyphs.first().map(|g| (text.clone(), *size, g.2)) } else { None })
            .collect()
    }

    fn rule(m: &MathLayout<u8>) -> (f32, f32) {
        m.items.iter().find_map(|i| if let MItem::Rect { y, h, .. } = i { Some((*y, *h)) } else { None }).expect("a fraction rule")
    }

    /// `nodes` laid out in a paragraph of `base`-point text with Cambria Math missing.
    fn stand_in_nodes(nodes: Arg, base: f32, display: bool) -> MathLayout<u8> {
        let text = Base { size: base, color: Rgb(0, 0, 0), font: "Body".into() };
        layout_equation(&StandIn(false), &Math { nodes, ..Default::default() }, "", &text, display, 400.0, &MathProps::default(), &mut 0)
    }

    #[test]
    fn a_missing_cambria_math_spaces_a_structure_by_its_text() {
        // Over 20 pt runs in a 10 pt paragraph, the rule is 0.066 em and centred 0.2856 em up, of 20 pt.
        let (y, h) = rule(&stand_in("a/b", 20.0, 10.0, true));
        assert!((h - 1.32).abs() < 1e-3 && (y + h / 2.0 - 5.712).abs() < 1e-3, "{y} {h}");
        // Runs without a size of their own: the paragraph's 10 pt.
        let (_, h) = rule(&stand_in_nodes(parse_linear("a/b"), 10.0, true));
        assert!((h - 0.66).abs() < 1e-3, "{h}");
        // The run before a structure sets its spacing: 10 pt `x=` before a fraction of 20 pt runs.
        let mut nodes = parse_linear("x=a/b");
        for node in nodes.iter_mut() {
            match node {
                MNode::Run(run) => run.size = Some(10.0),
                MNode::Frac { num, den, .. } => {
                    for arg in [num, den] {
                        for n in arg.iter_mut() {
                            if let MNode::Run(run) = n {
                                run.size = Some(20.0);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let (_, h) = rule(&stand_in_nodes(nodes, 10.0, true));
        assert!((h - 0.66).abs() < 1e-3, "{h}");
        // A superscript rises 0.3672 em of its base's text.
        for size in [10.0, 20.0] {
            let r = runs(&stand_in("x^2", size, 10.0, false));
            assert!((r[1].2 - r[0].2 - 0.3672 * size).abs() < 1e-3, "{size}: {r:?}");
        }
    }

    #[test]
    fn a_missing_cambria_math_gives_letters_a_full_box_digits_a_height_and_signs_their_ink() {
        let letter = stand_in("a", 10.0, 10.0, false);
        assert!((letter.ascent - 9.92).abs() < 1e-3 && (letter.descent - 2.08).abs() < 1e-3, "{} {}", letter.ascent, letter.descent);
        // A digit stands at least 0.674 em, one with more ink (0.7 em here) as tall as that; a sign keeps its ink.
        let low = stand_in("1", 10.0, 10.0, false);
        assert!((low.ascent - 6.74).abs() < 1e-3 && low.descent.abs() < 1e-3, "{} {}", low.ascent, low.descent);
        let digit = stand_in("2", 10.0, 10.0, false);
        assert!((digit.ascent - 7.0).abs() < 1e-3 && digit.descent.abs() < 1e-3, "{} {}", digit.ascent, digit.descent);
        let sign = stand_in("+", 10.0, 10.0, false);
        assert!((sign.ascent - 7.0).abs() < 1e-3 && sign.descent.abs() < 1e-3, "{} {}", sign.ascent, sign.descent);
        // So a denominator stands below the rule by its box whatever its letters' ink, and a
        // fraction without a rule sits where one with a rule would.
        let with_rule = stand_in("a/b", 10.0, 10.0, true);
        let mut without = parse_linear("a/b");
        if let Some(MNode::Frac { kind, .. }) = without.first_mut() {
            *kind = FracKind::NoBar;
        }
        let text = Base { size: 10.0, color: Rgb(0, 0, 0), font: "Body".into() };
        let without =
            layout_equation(&StandIn(false), &Math { nodes: without, ..Default::default() }, "", &text, true, 400.0, &MathProps::default(), &mut 0);
        let baselines = |m: &MathLayout<u8>| runs(m).iter().map(|r| r.2).collect::<Vec<_>>();
        assert_eq!(baselines(&without), baselines(&with_rule));
        assert!(!without.items.iter().any(|i| matches!(i, MItem::Rect { .. })));
    }

    /// A run of normal text.
    fn normal(text: &str) -> MNode {
        MNode::Run(MRun { text: text.into(), nor: true, font: Some("Body".into()), size: Some(20.0), ..Default::default() })
    }

    #[test]
    fn normal_text_keeps_its_ink_where_cambria_math_is_missing() {
        // Its letters are in a font of their own, here 0.7 em tall: no taller than that font has them.
        let letter = stand_in_nodes(vec![normal("a")], 20.0, false);
        assert!((letter.ascent - 14.0).abs() < 1e-3 && letter.descent.abs() < 1e-3, "{} {}", letter.ascent, letter.descent);
        // So a denominator of it stands closer under the rule than one of an equation's letters.
        let frac = |num: MNode, den: MNode| {
            let frac = MNode::Frac { kind: FracKind::Bar, num: vec![num], den: vec![den] };
            runs(&stand_in_nodes(vec![frac], 20.0, true)).iter().map(|r| r.2).collect::<Vec<_>>()
        };
        let own = frac(normal("a"), normal("b"));
        let letters = runs(&stand_in("a/b", 20.0, 20.0, true)).iter().map(|r| r.2).collect::<Vec<_>>();
        assert!((own[0] - letters[0]).abs() < 1e-3 && (own[1] + 0.6708 * 20.0).abs() < 1e-3 && letters[1] < own[1] - 3.0, "{own:?} {letters:?}");
    }

    #[test]
    fn a_script_stands_by_a_word_as_by_a_letter_where_cambria_math_is_missing() {
        let rise = |base: MNode| {
            let script = MNode::Script { kind: ScriptKind::Sup, base: vec![base], sub: Vec::new(), sup: vec![normal("2")] };
            let r = runs(&stand_in_nodes(vec![script], 20.0, false));
            r[1].2 - r[0].2
        };
        let sized = |text: &str| MNode::Run(MRun { text: text.into(), size: Some(20.0), ..Default::default() });
        for base in [normal("v"), normal("mv"), sized("v"), sized("mv")] {
            let of = format!("{base:?}");
            assert!((rise(base) - 0.3672 * 20.0).abs() < 1e-3, "{of}");
        }
    }

    #[test]
    fn a_fraction_is_as_wide_as_its_wider_part_where_cambria_math_is_missing() {
        let whole = stand_in("ab/c", 20.0, 20.0, false);
        let part = stand_in("ab", 20.0, 20.0, false);
        assert!((whole.width - part.width * 14.5 / 20.0).abs() < 1e-2, "{} {}", whole.width, part.width);
    }

    #[test]
    fn an_operator_grown_over_tall_text_has_its_scripts_where_a_large_one_has_them() {
        let lay = |e: MNode| {
            let arg = |text: &str| vec![MNode::Run(MRun { text: text.into(), ..Default::default() })];
            let (sub, sup, e) = (arg("1"), arg("2"), vec![e]);
            let sum = MNode::Nary { chr: '∑', lim_loc: None, grow: true, sub_hide: false, sup_hide: false, sub, sup, e };
            let text = Base { size: 20.0, color: Rgb(0, 0, 0), font: "Body".into() };
            let math = Math { nodes: vec![sum], ..Default::default() };
            let r = runs(&layout_equation(&Lent(true), &math, "", &text, false, 400.0, &MathProps::default(), &mut 0));
            let at = |t: &str| r.iter().find(|r| r.0 == t).map(|r| r.2).unwrap_or_else(|| panic!("{t} in {r:?}"));
            (at("2") - at("a"), at("a") - at("1"))
        };
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        // Normal text is 0.7 em tall here, no taller than the sign; a letter of the equation is 1.2 em.
        let low = lay(normal("a"));
        assert!(close(low, (0.5732 * 20.0, 0.411 * 20.0)), "{low:?}");
        let tall = lay(MNode::Run(MRun { text: "a".into(), ..Default::default() }));
        assert!(close(tall, (0.8042 * 20.0, 0.642 * 20.0)), "{tall:?}");
    }

    #[test]
    fn a_missing_cambria_math_places_limits_from_the_baseline() {
        // Over and under a big operator: 1.2775 em over the baseline plus the limit's depth, 0.6245 em
        // under it plus the limit's height, of the operator's text.
        for size in [10.0, 20.0] {
            let r = runs(&stand_in("∑_k^n▒a", size, 10.0, true));
            let at = |t: &str| r.iter().find(|r| r.0 == t).map(|r| (r.1, r.2)).unwrap_or_else(|| panic!("{t} in {r:?}"));
            let ((ls, over), (_, under), (_, base)) = (at("𝑛"), at("𝑘"), at("𝑎"));
            assert!((over - base - (1.2775 * size + 0.208 * ls)).abs() < 1e-3, "{size}: over {}", over - base);
            assert!((base - under - (0.6245 * size + 0.992 * ls)).abs() < 1e-3, "{size}: under {}", base - under);
        }
    }

    #[test]
    fn scripts_too_close_in_a_missing_cambria_math_move_apart_by_half_each() {
        // x_i^2 at 20 pt: the subscript's letter box comes closer to the superscript than 0.15 em,
        // so both move by half the shortfall.
        let y = |linear: &str, t: &str| runs(&stand_in(linear, 20.0, 10.0, false)).iter().find(|r| r.0 == t).map(|r| r.2).unwrap();
        let (sub, sup) = (-y("x_i^2", "𝑖"), y("x_i^2", "2"));
        let (alone_sub, alone_sup) = (-y("x_i", "𝑖"), y("x^2", "2"));
        // The digit's ink starts at the baseline; the letter stands 0.992 em of its 14.5 pt.
        let short = 3.0 - (alone_sup - (0.992 * 14.5 - alone_sub));
        assert!(short > 0.0, "{short}");
        assert!((sub - alone_sub - short / 2.0).abs() < 1e-3 && (sup - alone_sup - short / 2.0).abs() < 1e-3, "{sub} {sup} {alone_sub} {alone_sup}");
    }

    #[test]
    fn big_operators_accents_and_grown_brackets_keep_their_characters() {
        // A display sum and integral, an arrow accent and brackets grown around a fraction: each
        // glyph drawn by glyph id still stands for its character in the equation's text.
        let text = |linear: &str| -> String {
            lay(linear, true).items.iter().filter_map(|i| if let MItem::Glyphs { text, .. } = i { Some(text.clone()) } else { None }).collect()
        };
        for (linear, c) in [("∑_(k=1)^n▒k", '∑'), ("∫_0^1▒x", '∫'), ("x ⃗", '\u{20D7}'), ("(a/b)", '(')] {
            assert!(text(linear).contains(c), "{linear}: {:?}", text(linear));
        }
    }

    #[test]
    fn a_partial_differential_is_italic_like_a_letter() {
        let text: String =
            lay("∂f/∂x", false).items.iter().filter_map(|i| if let MItem::Glyphs { text, .. } = i { Some(text.clone()) } else { None }).collect();
        assert!(text.contains('\u{1D715}') && !text.contains('∂'), "{text:?}");
    }

    #[test]
    fn fractions_in_a_display_equation_in_a_missing_cambria_math_keep_its_size() {
        let display = runs(&stand_in("(1/x)/(1+1/y)", 12.0, 12.0, true));
        assert!(display.iter().all(|r| r.1 == 12.0), "{display:?}");
        let inline = runs(&stand_in("(1/x)/(1+1/y)", 12.0, 12.0, false));
        let sizes: Vec<f32> = inline.iter().map(|r| r.1).collect();
        // Scripts are 73 % and 60 % of the text, to half a point.
        assert!(sizes.contains(&9.0) && sizes.contains(&7.0), "{sizes:?}");
    }

    /// The left edge of each glyph, by its character.
    fn lefts(m: &MathLayout<u8>) -> Vec<(char, f32)> {
        m.items
            .iter()
            .filter_map(|i| if let MItem::Glyphs { glyphs, text, .. } = i { Some(text.chars().zip(glyphs.iter().map(|g| g.1))) } else { None })
            .flatten()
            .collect()
    }

    #[test]
    fn a_missing_cambria_math_keeps_the_widths_of_its_digits_and_operators() {
        // Every glyph of the face is 0.5 em wide here; Cambria Math's digits are 1134 units of 2048, its plus 1530.
        for (linear, width) in [("2", 1134.0 / 2048.0), ("+", 1530.0 / 2048.0), ("a", 0.5)] {
            let m = stand_in(linear, 20.0, 20.0, false);
            assert!((m.width - width * 20.0).abs() < 1e-3, "{linear}: {}", m.width);
        }
    }

    #[test]
    fn a_missing_cambria_math_sets_an_upright_word_and_digits_in_the_face_nearest_its_own() {
        // Face 0 is the one for mathematics here, 1 the one for text.
        let set = |run: MRun| {
            let text = Base { size: 20.0, color: Rgb(0, 0, 0), font: "Body".into() };
            let math = Math { nodes: vec![MNode::Run(run)], ..Default::default() };
            let m = layout_equation(&StandIn(true), &math, "", &text, false, 400.0, &MathProps::default(), &mut 0);
            let faces: Vec<(String, u8)> =
                m.items.iter().filter_map(|i| if let MItem::Glyphs { text, face, .. } = i { Some((text.clone(), *face)) } else { None }).collect();
            (m.width, faces)
        };
        let width = |text: &str| -> f32 { text.chars().map(|c| f32::from(STAND_IN_ADVANCES[c as usize - 0x21]) / 2048.0 * 20.0).sum() };
        for run in [MRun::plain("sin"), MRun::new("25")] {
            let text = run.text.clone();
            let (wide, faces) = set(run);
            assert!((wide - width(&text)).abs() < 1e-3, "{text}: {wide} {}", width(&text));
            assert_eq!(faces, [(text, 1)]);
        }
        assert_eq!(set(MRun::new("a")).1, [("𝑎".into(), 0)]);
    }

    #[test]
    fn a_nabla_of_normal_text_is_as_tall_as_a_line_of_its_own_font_where_cambria_math_is_missing() {
        let m = stand_in_nodes(vec![normal("\u{2207}")], 20.0, false);
        assert!((m.ascent - 18.0).abs() < 1e-3 && (m.descent - 6.0).abs() < 1e-3, "{} {}", m.ascent, m.descent);
    }

    #[test]
    fn the_space_around_an_operator_is_in_the_size_of_its_text() {
        // 20 pt runs are as wide in a 10 pt paragraph as in a 20 pt one, whatever font they are for.
        let wide = |base: f32| {
            let mut nodes = parse_linear("a+b");
            for node in &mut nodes {
                if let MNode::Run(run) = node {
                    run.size = Some(20.0);
                }
            }
            let text = Base { size: base, color: Rgb(0, 0, 0), font: "Body".into() };
            layout_equation(&Boxes, &Math { nodes, ..Default::default() }, "", &text, false, 400.0, &MathProps::default(), &mut 0).width
        };
        assert!((wide(10.0) - wide(20.0)).abs() < 1e-3 && wide(20.0) > 31.0, "{} {}", wide(10.0), wide(20.0));
        assert!((stand_in("a+b", 20.0, 10.0, false).width - stand_in("a+b", 20.0, 20.0, false).width).abs() < 1e-3);
    }

    #[test]
    fn rows_of_an_equation_array_without_marks_are_centred_over_each_other() {
        let of = lefts(&lay("█(abc@d)", true));
        let x = |c: char| of.iter().find(|(own, _)| *own == c).unwrap_or_else(|| panic!("{c} in {of:?}")).1;
        assert!((x('𝑑') - x('𝑏')).abs() < 1e-3, "{of:?}");
        // With marks, what stands before the first one ends at it.
        let of = lefts(&lay("█(ab&c@d&e)", true));
        let x = |c: char| of.iter().find(|(own, _)| *own == c).unwrap_or_else(|| panic!("{c} in {of:?}")).1;
        assert!((x('𝑑') - x('𝑏')).abs() < 1e-3 && (x('𝑐') - x('𝑒')).abs() < 1e-3, "{of:?}");
    }

    #[test]
    fn a_missing_cambria_math_spaces_signs_as_it_does() {
        let gap = |linear: &str, a: char, b: char| {
            let of = lefts(&stand_in(linear, 18.0, 18.0, false));
            let at = |c: char| of.iter().find(|(own, _)| *own == c).unwrap_or_else(|| panic!("{c} in {of:?}")).1;
            at(b) - at(a)
        };
        let advance = |c: char| f32::from(STAND_IN_ADVANCES[c as usize - 0x21]) / 2048.0 * 18.0;
        // A glyph stands in the middle of its character's width. A colon has a comma's space, after it only.
        let middle = |c: char| (advance(c) - 9.0) / 2.0;
        assert!((gap("a:b", '𝑎', ':') - 9.0 - middle(':')).abs() < 1e-3);
        assert!((gap("a:b", ':', '𝑏') - advance(':') + middle(':') - 3.0).abs() < 1e-3);
        // A sign after a relation stays an operator, with its space after it.
        let minus = gap("a=+b", '+', '𝑏');
        assert!((minus - advance('+') + middle('+') - 4.0).abs() < 1e-3, "{minus}");
    }

    #[test]
    fn a_missing_cambria_math_sets_a_matrix_by_its_own_gaps() {
        // Columns an em apart; a row 0.3175 em and the rows' depth and height under the last.
        let m = stand_in("■(a&b@c&d)", 20.0, 20.0, false);
        let (of, lines) = (lefts(&m), runs(&m));
        let x = |c: char| of.iter().find(|(own, _)| *own == c).map(|(_, x)| *x).unwrap();
        let y = |c: &str| lines.iter().find(|r| r.0 == c).map(|r| r.2).unwrap();
        assert!((x('𝑏') - x('𝑎') - 30.0).abs() < 1e-3, "{of:?}");
        assert!((y("𝑎") - y("𝑐") - (0.3175 + 0.208 + 0.992) * 20.0).abs() < 1e-3, "{lines:?}");
    }

    #[test]
    fn a_missing_cambria_math_grows_brackets_and_roots_by_its_own_sizes() {
        // The first of a bracket's sizes that reaches 0.841 of what the content needs about the math axis, past the
        // last one just what it needs; a bar has sizes of its own.
        let bracket = |c: char, target: f32| stand_in_delimiter(c, target * 20.0, 20.0) / 20.0;
        for (c, target, height) in [('(', 0.9, 0.903), ('{', 1.1, 1.073), (']', 3.0, 2.591), ('(', 4.0, 4.0), ('|', 0.9, 0.845), ('‖', 2.9, 2.521)]
        {
            assert!((bracket(c, target) - height).abs() < 1e-3, "{c} {target}: {}", bracket(c, target));
        }
        // The first of a root's sizes that covers its content, gap and rule.
        for (target, height) in [(0.8, 0.875), (0.9, 1.107), (1.2, 1.459), (2.867, 2.867), (3.0, 3.0)] {
            let own = stand_in_radical(target * 20.0, 20.0) / 20.0;
            assert!((own - height).abs() < 1e-3, "{target}: {own}");
        }
    }

    #[test]
    fn an_equation_says_which_size_its_structures_are_spaced_by() {
        assert_eq!(stand_in("a/b", 20.0, 10.0, true).em, 20.0);
        assert_eq!(stand_in("a+b", 20.0, 10.0, true).em, 10.0);
    }

    fn lay(linear: &str, display: bool) -> MathLayout<u8> {
        let text = Base { size: 12.0, color: Rgb(0, 0, 0), font: "Body".into() };
        layout_equation(&Boxes, &Math::default(), linear, &text, display, 400.0, &MathProps::default(), &mut 0)
    }

    #[test]
    fn a_fraction_stacks_over_a_rule_and_a_superscript_rises_smaller() {
        let f = lay("a/b", true);
        assert!(f.items.iter().any(|i| matches!(i, MItem::Rect { .. })), "{:?}", f.items);
        assert!(f.ascent > 8.0 && f.descent > 3.0, "{} {}", f.ascent, f.descent);
        let s = lay("x^2", false);
        let sizes: Vec<(f32, f32)> = s
            .items
            .iter()
            .filter_map(|i| if let MItem::Glyphs { size, glyphs, .. } = i { glyphs.first().map(|g| (*size, g.2)) } else { None })
            .collect();
        assert_eq!(sizes.len(), 2, "{sizes:?}");
        assert!(sizes[1].0 < sizes[0].0 && sizes[1].1 > sizes[0].1, "{sizes:?}");
    }

    /// Face 0 has plain letters, digits, round brackets, a root and a sum in one size; face 2 lends signs
    /// of any size, when its file is here (`true`).
    struct Lent(bool);

    impl MathFonts for Lent {
        type Face = u8;
        fn math_face(&self, _: &str) -> (u8, Option<Arc<MathTable>>) {
            (0, None)
        }
        fn text_face(&self, _: &str, synth_bold: bool, synth_italic: bool) -> TextFace<u8> {
            TextFace { face: 1, synth_bold, synth_italic }
        }
        fn fallback(&self, c: char, _: &u8) -> Option<u8> {
            c.is_alphabetic().then_some(3)
        }
        fn signs(&self) -> Option<u8> {
            Some(2)
        }
        fn stands_in(&self, _: &str) -> bool {
            true
        }
        fn sign_table(&self, face: &u8) -> Option<Arc<MathTable>> {
            assert_eq!(*face, 2);
            self.0.then(|| {
                // Each sign has one more size, 3 em tall and wide.
                let sizes = |signs: &str| {
                    signs.chars().map(|c| (c as u32, Construction { variants: vec![(1_000_000 + c as u32, 3000.0)], ..Default::default() })).collect()
                };
                let mut table = MathTable::default();
                table.display_operator_min_height = 1200.0;
                (table.vert, table.horiz) = (sizes("()√∑∮"), sizes("\u{20d7}"));
                Arc::new(table)
            })
        }
        fn same(&self, a: &u8, b: &u8) -> bool {
            a == b
        }
        fn covers(&self, face: &u8, c: char) -> bool {
            match face {
                0 => c.is_ascii_alphanumeric() || "()√∑ ".contains(c),
                2 => !Boxes.shape(&2, &c.to_string(), 0).is_empty() && !('α'..='ω').contains(&c),
                _ => true,
            }
        }
        fn glyph(&self, face: &u8, c: char) -> u32 {
            if self.covers(face, c) { c as u32 } else { 0 }
        }
        fn upem(&self, _: &u8) -> f32 {
            1000.0
        }
        fn advance(&self, _: &u8, _: u32) -> f32 {
            500.0
        }
        fn bounds(&self, _: &u8, gid: u32) -> Option<(f32, f32, f32, f32)> {
            Some((0.0, 0.0, 500.0, if gid > 1_000_000 { 3000.0 } else { 700.0 }))
        }
        fn weight(&self, _: &u8) -> f32 {
            400.0
        }
        fn shape(&self, face: &u8, text: &str, _: u8) -> Vec<Shaped> {
            text.char_indices().map(|(i, c)| Shaped { gid: self.glyph(face, c), cluster: i, x_advance: 500.0, ..Default::default() }).collect()
        }
    }

    /// Each glyph run of `nodes` in [`Lent`]'s faces: its text, its face, its first glyph, and whether it is
    /// emboldened and slanted.
    fn lent(nodes: Arg, here: bool) -> Vec<(String, u8, u32, (bool, bool))> {
        let text = Base { size: 10.0, color: Rgb(0, 0, 0), font: "Body".into() };
        let math = Math { nodes, ..Default::default() };
        layout_equation(&Lent(here), &math, "", &text, true, 400.0, &MathProps::default(), &mut 0)
            .items
            .into_iter()
            .filter_map(|item| match item {
                MItem::Glyphs { text, face, glyphs, synth_bold, synth_italic, .. } => {
                    Some((text, face, glyphs.first()?.0, (synth_bold, synth_italic)))
                }
                _ => None,
            })
            .collect()
    }

    /// A math face without a table draws the letters; what it lacks, and what has to be larger than its
    /// signs are, comes from the face lent for signs.
    #[test]
    fn signs_a_math_face_lacks_or_has_too_small_come_from_the_face_lent_for_them() {
        let of = |runs: &[(String, u8, u32, (bool, bool))], c: char| {
            let run = runs.iter().find(|run| run.0.contains(c));
            run.map(|(_, face, gid, _)| (*face, *gid)).unwrap_or_else(|| panic!("{c:?} in {runs:?}"))
        };
        for c in ['(', '√', '∑'] {
            let linear = "√(a/b)+(a/(b/c))+∑_i▒x";
            assert_eq!(of(&lent(parse_linear(linear), true), c), (2, 1_000_000 + c as u32), "{c:?}: the larger one");
            assert_eq!(of(&lent(parse_linear(linear), false), c), (0, c as u32), "{c:?}: the face's own until the file came");
        }
        assert_eq!(of(&lent(parse_linear("(1)"), true), '('), (0, '(' as u32), "a small bracket is the face's own");
        for here in [true, false] {
            assert_eq!(of(&lent(parse_linear("a⊕b"), here), '⊕'), (2, '⊕' as u32));
            assert_eq!(of(&lent(parse_linear("a⊕b"), here), 'a'), (0, 'a' as u32));
            assert_eq!(of(&lent(parse_linear("α"), here), 'α').0, 3, "a letter is no sign");
        }
        let arrow = |here| lent(vec![MNode::Acc { chr: '\u{20d7}', e: parse_linear("ab") }], here);
        assert_eq!(of(&arrow(true), '\u{20d7}'), (2, 1_000_000 + 0x20d7));
        assert_eq!(of(&arrow(false), '\u{20d7}'), (2, 0x20d7));
        assert_eq!(of(&lent(parse_linear("∮_C▒x"), true), '∮'), (2, 1_000_000 + '∮' as u32));
        assert_eq!(of(&lent(parse_linear("∮_C▒x"), false), '∮'), (2, '∮' as u32));
    }

    /// A face without the math alphabets has their bold and italic letters made of its own; a script,
    /// Fraktur or double-struck one comes from the face lent for signs.
    #[test]
    fn letters_of_a_math_alphabet_the_face_lacks_are_its_own_in_that_style() {
        let set = |text: &str, sty: Option<MSty>, scr: MScr| {
            let run = MNode::Run(MRun { text: text.into(), sty, scr, ..Default::default() });
            let runs = lent(vec![run], true);
            assert_eq!(runs.len(), 1, "{runs:?}");
            runs.into_iter().next().unwrap()
        };
        assert_eq!(set("F", Some(MSty::Bold), MScr::Roman), ("F".into(), 0, 'F' as u32, (true, false)));
        assert_eq!(set("x", None, MScr::Roman), ("x".into(), 0, 'x' as u32, (false, true)));
        assert_eq!(set("\u{1d465}", None, MScr::Roman), ("x".into(), 0, 'x' as u32, (false, true)));
        assert_eq!(set("\u{1d400}", None, MScr::Roman), ("A".into(), 0, 'A' as u32, (true, false)));
        assert_eq!(set("R", None, MScr::DoubleStruck), ("ℝ".into(), 2, 'ℝ' as u32, (false, false)));
        assert_eq!(set("ℂ", None, MScr::Roman), ("ℂ".into(), 2, 'ℂ' as u32, (false, false)));
    }

    #[test]
    fn every_structure_lays_out_and_hostile_trees_never_panic() {
        for linear in ["√(x+1)", "∑_(i=1)^n▒i", "(a¦b)", "■(a&b@c&d)", "lim┬(n→∞) a_n", "x ̂", "▭(a)", "f(x)", "a#(1)"] {
            let m = lay(linear, true);
            assert!(m.width > 0.0 && m.items.iter().any(|i| matches!(i, MItem::Glyphs { .. })), "{linear}");
            assert!(!m.slots.is_empty(), "{linear}");
        }
        let mut deep = parse_linear("x");
        for _ in 0..500 {
            deep = vec![crate::math::MNode::Rad { deg: Vec::new(), deg_hide: true, e: deep }];
        }
        let text = Base { size: f32::NAN, color: Rgb(0, 0, 0), font: String::new() };
        let _ = layout_equation(&Boxes, &Math { nodes: deep, ..Default::default() }, "", &text, true, f32::INFINITY, &MathProps::default(), &mut 0);
        let empty = lay("", true);
        assert!(empty.items.iter().all(|i| matches!(i, MItem::ScreenOnly(_))), "the hint shows on screen only");
    }
}
