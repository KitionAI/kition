// Copied from kition-sdk crates/kition-office-core/src/math/mod.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Equations: the Office Math object model (OMML, ECMA-376 Part 1 §22.1) as a tree, its linear
//! format (UnicodeMath, the plain text Word shows for an equation) and a parser for that format.
//!
//! An equation is a list of [`MNode`]s (an *argument*); structures hold arguments of their own
//! (a fraction's numerator and denominator, a radical's degree and base…). Layout reads the tree;
//! DOCX import builds it from OMML and keeps the source XML so a saved file carries the equation
//! exactly as Word wrote it.
//!
//! [`edit`] edits inside an equation, [`linear`] and [`latex`] read and write its text forms, and
//! [`symbols`] names its characters. Doc, Sheet and Slide hold their equations in this model.

pub mod edit;
pub mod latex;
pub mod layout;
pub mod linear;
pub mod omml;
pub mod symbols;
pub mod table;

use serde::{Deserialize, Serialize};

/// A sequence of math nodes (OMML's `m:e`, `m:num`, `m:sub`…).
pub type Arg = Vec<MNode>;

/// Deepest structure nesting kept (parsers stop here; layout draws nothing deeper).
pub const MAX_DEPTH: usize = 64;

/// An equation's structure, plus what's needed to write it back.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Math {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Arg,
    /// The source `m:oMath` element (DOCX import), written back unchanged on save. Empty for
    /// equations made here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub omml: String,
    /// How a display equation is aligned, written `align`.
    #[serde(rename = "align", default, skip_serializing_if = "is_default")]
    pub jc: MathJc,
    /// Shown as its linear-format text (Equation › Convert › Linear) instead of built up.
    #[serde(default, skip_serializing_if = "is_default")]
    pub linear: bool,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl Math {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// Display equation justification (`m:oMathParaPr/m:jc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MathJc {
    /// Centred as a group (OMML `centerGroup`), written `centerAsGroup`.
    #[default]
    #[serde(rename = "centerAsGroup")]
    CenterGroup,
    Center,
    Left,
    Right,
}

/// Where a display equation too wide for its line breaks at a binary operator (`m:brkBin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrkBin {
    /// The operator starts the next line.
    #[default]
    Before,
    /// The operator ends the line.
    After,
    /// The operator ends the line and starts the next one again.
    Repeat,
}

/// How a minus repeats across a break when [`BrkBin::Repeat`] (`m:brkBinSub`): the operator
/// ending the line, then the one starting the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrkBinSub {
    /// `--`
    #[default]
    MinusMinus,
    /// `-+`
    MinusPlus,
    /// `+-`
    PlusMinus,
}

/// Document-wide equation options (`m:mathPr` in the settings part) that layout uses: how long
/// display equations wrap.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MathProps {
    pub brk_bin: BrkBin,
    pub brk_bin_sub: BrkBinSub,
    /// Indent of a wrapped equation's continuation lines, points (`m:wrapIndent`).
    pub wrap_indent: f32,
    /// Continuation lines align right instead (`m:wrapRight`).
    pub wrap_right: bool,
}

/// `m:wrapIndent`'s default: 1440 twips, one inch.
pub const DEFAULT_WRAP_INDENT: f32 = 72.0;

impl Default for MathProps {
    fn default() -> Self {
        MathProps { brk_bin: BrkBin::Before, brk_bin_sub: BrkBinSub::MinusMinus, wrap_indent: DEFAULT_WRAP_INDENT, wrap_right: false }
    }
}

/// Math run style (`m:sty`): plain, bold, italic, bold italic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MSty {
    Plain,
    Bold,
    Italic,
    BoldItalic,
}

/// Math alphabet (`m:scr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MScr {
    #[default]
    Roman,
    Script,
    Fraktur,
    DoubleStruck,
    SansSerif,
    Monospace,
}

/// A run of math text (`m:r`).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct MRun {
    pub text: String,
    /// `None`: math default (letters italic, the rest upright).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sty: Option<MSty>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub scr: MScr,
    /// Normal (non-math) text.
    #[serde(default, skip_serializing_if = "is_default")]
    pub nor: bool,
    /// Literal: no automatic operator handling.
    #[serde(default, skip_serializing_if = "is_default")]
    pub lit: bool,
    /// Font size, points (`fontSize`).
    #[serde(default, rename = "fontSize", skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    /// The run's colour (`kdm.Color`, any base, as written). Its short string form
    /// (`"#RRGGBB"`) is still read while the kits move off it ([`crate::model::parse_color`]).
    #[serde(default, deserialize_with = "crate::model::lenient::option", skip_serializing_if = "Option::is_none")]
    pub color: Option<kition_kdm::color::Color>,
    /// Font family for normal text (`fontFamily`).
    #[serde(default, rename = "fontFamily", skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// A manual line break before this run in a display equation (`m:brk`): `Some(0)` wraps as
    /// usual, `Some(n)` aligns the new line at the `n`th operator of the first line (`m:alnAt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brk: Option<u8>,
}

impl MRun {
    pub fn new(text: impl Into<String>) -> MRun {
        MRun { text: text.into(), ..Default::default() }
    }
    pub fn plain(text: impl Into<String>) -> MRun {
        MRun { text: text.into(), sty: Some(MSty::Plain), ..Default::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FracKind {
    /// Stacked with a rule.
    #[default]
    Bar,
    /// Skewed (num ⁄ den).
    Skewed,
    /// Linear (num/den).
    Linear,
    /// Stacked without a rule.
    NoBar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptKind {
    Sup,
    Sub,
    SubSup,
    /// Pre-scripts (`m:sPre`).
    Pre,
}

/// Where an n-ary operator's limits go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LimLoc {
    /// Under and over the operator.
    UndOvr,
    /// As sub- and superscripts.
    SubSup,
}

/// Column justification in a matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColJc {
    #[default]
    Center,
    Left,
    Right,
}

/// A math node. Written as an object tagged by `kind` (the node's kind in lower camel case), its
/// members in lower camel case (`degHide`, `limLoc`); a member not set is left out. A fraction's
/// and a script's own form (`bar`, `skewed`; `sup`, `sub`) is their member `form`. Members are whole
/// words where OMML abbreviates: a fraction's `numerator` and `denominator` (OMML `m:num`,
/// `m:den`), an operator's, an accent's and a group character's `character` (`m:chr`), a matrix's
/// `columnAlign` (`m:mcJc`), a border box's `hide` and `strikethrough` by name. The OMML reader and
/// writer keep OMML's own names and convert at that boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MNode {
    Run(MRun),
    /// `m:f`.
    Frac {
        #[serde(default, rename = "form")]
        kind: FracKind,
        #[serde(rename = "numerator")]
        num: Arg,
        #[serde(rename = "denominator")]
        den: Arg,
    },
    /// `m:sSup`, `m:sSub`, `m:sSubSup`, `m:sPre`.
    Script {
        #[serde(rename = "form")]
        kind: ScriptKind,
        base: Arg,
        #[serde(default)]
        sub: Arg,
        #[serde(default)]
        sup: Arg,
    },
    /// `m:rad`.
    Rad {
        #[serde(default)]
        deg: Arg,
        #[serde(default)]
        deg_hide: bool,
        e: Arg,
    },
    /// `m:nary`: ∑ ∫ ∏ … with limits and an operand.
    Nary {
        #[serde(rename = "character")]
        chr: char,
        /// `None`: Word's default (integrals take sub/sup limits, the rest under/over).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lim_loc: Option<LimLoc>,
        #[serde(default)]
        grow: bool,
        #[serde(default)]
        sub_hide: bool,
        #[serde(default)]
        sup_hide: bool,
        #[serde(default)]
        sub: Arg,
        #[serde(default)]
        sup: Arg,
        e: Arg,
    },
    /// `m:d`: delimiters around elements separated by `sep`.
    Delim {
        /// `None` = no delimiter (left out).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beg: Option<char>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<char>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sep: Option<char>,
        /// Delimiters grow to the content (Word's default).
        #[serde(default = "yes")]
        grow: bool,
        /// Grow to match the content exactly rather than centred on the math axis.
        #[serde(default)]
        shp_match: bool,
        elems: Vec<Arg>,
    },
    /// `m:func`: function name applied to an argument (sin x).
    Func {
        name: Arg,
        e: Arg,
    },
    /// `m:limLow` / `m:limUpp`.
    Lim {
        upper: bool,
        e: Arg,
        lim: Arg,
    },
    /// `m:acc`: accent over the base.
    Acc {
        #[serde(rename = "character")]
        chr: char,
        e: Arg,
    },
    /// `m:bar`: overbar or underbar.
    Bar {
        top: bool,
        e: Arg,
    },
    /// `m:borderBox`. `hide`: top, bottom, left, right (OMML `m:hideTop`, `m:hideBot`, `m:hideLeft`,
    /// `m:hideRight`), written `{top, bottom, left, right}`. `strike` (`strikethrough`): horizontal,
    /// vertical, bottom-left→top-right, top-left→bottom-right (`m:strikeH`, `m:strikeV`,
    /// `m:strikeBLTR`, `m:strikeTLBR`), written `{horizontal, vertical, diagonalUp, diagonalDown}`.
    BorderBox {
        #[serde(default, with = "border_sides")]
        hide: [bool; 4],
        #[serde(default, rename = "strikethrough", with = "border_strikes")]
        strike: [bool; 4],
        e: Arg,
    },
    /// `m:box`.
    Boxed {
        e: Arg,
    },
    /// `m:groupChr`: a stretched character (brace, arrow) under or over the base.
    GroupChr {
        #[serde(rename = "character")]
        chr: char,
        top: bool,
        e: Arg,
    },
    /// `m:eqArr`: rows aligned at `&`.
    EqArr {
        rows: Vec<Arg>,
    },
    /// `m:m`.
    Matrix {
        rows: Vec<Vec<Arg>>,
        #[serde(default, rename = "columnAlign")]
        col_jc: Vec<ColJc>,
    },
    /// `m:phant`.
    Phant {
        #[serde(default = "yes")]
        show: bool,
        #[serde(default)]
        zero_wid: bool,
        #[serde(default)]
        zero_asc: bool,
        #[serde(default)]
        zero_desc: bool,
        e: Arg,
    },
}

fn yes() -> bool {
    true
}

/// A border box's four sides as named flags, `{top, bottom, left, right}`; in the tree, in that order.
mod border_sides {
    use serde::{Deserializer, Serializer};

    const NAMES: [&str; 4] = ["top", "bottom", "left", "right"];

    pub fn serialize<S: Serializer>(flags: &[bool; 4], serializer: S) -> Result<S::Ok, S::Error> {
        super::write_named_flags(flags, NAMES, serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[bool; 4], D::Error> {
        super::read_named_flags(deserializer, NAMES)
    }
}

/// A border box's four strike lines as named flags, `{horizontal, vertical, diagonalUp,
/// diagonalDown}` (diagonalUp from the bottom left to the top right, diagonalDown from the top left
/// to the bottom right); in the tree, in that order.
mod border_strikes {
    use serde::{Deserializer, Serializer};

    const NAMES: [&str; 4] = ["horizontal", "vertical", "diagonalUp", "diagonalDown"];

    pub fn serialize<S: Serializer>(flags: &[bool; 4], serializer: S) -> Result<S::Ok, S::Error> {
        super::write_named_flags(flags, NAMES, serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[bool; 4], D::Error> {
        super::read_named_flags(deserializer, NAMES)
    }
}

/// Four flags written as an object with a member for each name, every member written.
fn write_named_flags<S: serde::Serializer>(flags: &[bool; 4], names: [&str; 4], serializer: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(names.len()))?;
    for (name, on) in names.iter().zip(flags) {
        map.serialize_entry(name, on)?;
    }
    map.end()
}

/// Four flags read from an object with exactly a member for each name (no list, no other member).
fn read_named_flags<'de, D: serde::Deserializer<'de>>(deserializer: D, names: [&str; 4]) -> Result<[bool; 4], D::Error> {
    use serde::de::Error;
    let members = std::collections::BTreeMap::<String, bool>::deserialize(deserializer)?;
    if let Some(other) = members.keys().find(|key| !names.contains(&key.as_str())) {
        return Err(D::Error::custom(format!("unknown member `{other}`, expected {}", names.join(", "))));
    }
    let mut flags = [false; 4];
    for (flag, name) in flags.iter_mut().zip(names) {
        *flag = *members.get(name).ok_or_else(|| D::Error::custom(format!("missing member `{name}`")))?;
    }
    Ok(flags)
}

/// A row holds an equation-number mark (`#`) in a top-level run.
pub fn has_number_mark(row: &[MNode]) -> bool {
    row.iter().any(|n| matches!(n, MNode::Run(r) if !r.lit && r.text.contains('#')))
}

/// Integral signs (their limits default to sub/sup positions).
pub fn is_integral(c: char) -> bool {
    matches!(c, '∫' | '∬' | '∭' | '∮' | '∯' | '∰' | '∱' | '∲' | '∳' | '⨌')
}

/// Characters that take n-ary operator form in the linear format.
pub fn is_nary_char(c: char) -> bool {
    is_integral(c) || matches!(c, '∑' | '∏' | '∐' | '⋃' | '⋂' | '⋁' | '⋀' | '⨁' | '⨂' | '⨀' | '⨄' | '⨆')
}

/// The letter or digit a character of the bold, italic or bold italic math alphabet stands for, and
/// whether it is bold and italic; `None` for any other character.
pub fn plain_letter(c: char) -> Option<(char, bool, bool)> {
    if !matches!(u32::from(c), 0x210E | 0x1D400..=0x1D49B | 0x1D6A8..=0x1D755 | 0x1D7CE..=0x1D7D7) {
        return None;
    }
    let plain = ('0'..='9').chain('A'..='Z').chain('a'..='z').chain('\u{391}'..='\u{3f5}').chain(['\u{2202}', '\u{2207}']);
    let styles = [(true, false), (false, true), (true, true)];
    plain
        .flat_map(|plain| styles.map(|(bold, italic)| (plain, bold, italic)))
        .find(|(plain, bold, italic)| math_alnum(*plain, *bold, *italic, MScr::Roman) == c)
}

/// Whether an equation sets `c` as a letter, of the math alphabets too: any letter, the partial
/// differential and nabla, but not the signs drawn as letters (ℵ, ℏ, ℝ), which are set as signs are.
pub fn is_letter(c: char) -> bool {
    matches!(c, '\u{2202}' | '\u{2207}')
        || plain_letter(c).is_some_and(|(plain, ..)| !plain.is_ascii_digit())
        || c.is_alphabetic() && !matches!(c, '\u{2100}'..='\u{214F}')
}

/// Mathematical alphanumeric for `c` in a style and alphabet (Unicode block U+1D400).
pub fn math_alnum(c: char, bold: bool, italic: bool, scr: MScr) -> char {
    let off = |base: u32, k: u32| char::from_u32(base + k).unwrap_or(c);
    let upper = c.is_ascii_uppercase();
    let lower = c.is_ascii_lowercase();
    if upper || lower {
        let k = if upper { c as u32 - 'A' as u32 } else { c as u32 - 'a' as u32 };
        // Letters that live in the Letterlike Symbols block.
        let hole = |table: &[(char, char)]| table.iter().find(|(f, _)| *f == c).map(|(_, t)| *t);
        let (base_u, base_l) = match (scr, bold, italic) {
            (MScr::Roman, false, false) => return c,
            (MScr::Roman, true, false) => (0x1D400, 0x1D41A),
            (MScr::Roman, false, true) => {
                if c == 'h' {
                    return '\u{210E}';
                }
                (0x1D434, 0x1D44E)
            }
            (MScr::Roman, true, true) => (0x1D468, 0x1D482),
            (MScr::Script, false, _) => {
                if let Some(t) = hole(&[
                    ('B', 'ℬ'),
                    ('E', 'ℰ'),
                    ('F', 'ℱ'),
                    ('H', 'ℋ'),
                    ('I', 'ℐ'),
                    ('L', 'ℒ'),
                    ('M', 'ℳ'),
                    ('R', 'ℛ'),
                    ('e', 'ℯ'),
                    ('g', 'ℊ'),
                    ('o', 'ℴ'),
                ]) {
                    return t;
                }
                (0x1D49C, 0x1D4B6)
            }
            (MScr::Script, true, _) => (0x1D4D0, 0x1D4EA),
            (MScr::Fraktur, false, _) => {
                if let Some(t) = hole(&[('C', 'ℭ'), ('H', 'ℌ'), ('I', 'ℑ'), ('R', 'ℜ'), ('Z', 'ℨ')]) {
                    return t;
                }
                (0x1D504, 0x1D51E)
            }
            (MScr::Fraktur, true, _) => (0x1D56C, 0x1D586),
            (MScr::DoubleStruck, _, _) => {
                if let Some(t) = hole(&[('C', 'ℂ'), ('H', 'ℍ'), ('N', 'ℕ'), ('P', 'ℙ'), ('Q', 'ℚ'), ('R', 'ℝ'), ('Z', 'ℤ')]) {
                    return t;
                }
                (0x1D538, 0x1D552)
            }
            (MScr::SansSerif, false, false) => (0x1D5A0, 0x1D5BA),
            (MScr::SansSerif, true, false) => (0x1D5D4, 0x1D5EE),
            (MScr::SansSerif, false, true) => (0x1D608, 0x1D622),
            (MScr::SansSerif, true, true) => (0x1D63C, 0x1D656),
            (MScr::Monospace, _, _) => (0x1D670, 0x1D68A),
        };
        return off(if upper { base_u } else { base_l }, k);
    }
    if c.is_ascii_digit() {
        let k = c as u32 - '0' as u32;
        return match (scr, bold) {
            (MScr::Roman, true) => off(0x1D7CE, k),
            (MScr::DoubleStruck, _) => off(0x1D7D8, k),
            (MScr::SansSerif, false) => off(0x1D7E2, k),
            (MScr::SansSerif, true) => off(0x1D7EC, k),
            (MScr::Monospace, _) => off(0x1D7F6, k),
            _ => c,
        };
    }
    // Greek (roman alphabet only).
    if scr == MScr::Roman && (bold || italic) {
        let (cap, small) = match (bold, italic) {
            (true, false) => (0x1D6A8, 0x1D6C2),
            (false, true) => (0x1D6E2, 0x1D6FC),
            _ => (0x1D71C, 0x1D736),
        };
        let u = c as u32;
        if (0x391..=0x3A9).contains(&u) && u != 0x3A2 {
            return off(cap, u - 0x391);
        }
        if (0x3B1..=0x3C9).contains(&u) {
            return off(small, u - 0x3B1);
        }
        if c == '∇' {
            return off(cap, 25);
        }
        let extra = match c {
            '∂' => Some(25),
            'ϵ' => Some(26),
            'ϑ' => Some(27),
            'ϰ' => Some(28),
            'ϕ' => Some(29),
            'ϱ' => Some(30),
            'ϖ' => Some(31),
            _ => None,
        };
        if let Some(e) = extra
            && italic
        {
            return off(small, e);
        }
    }
    c
}

// ---------------------------------------------------------------------------------------------
// Linear format out.

/// The equation as linear-format text (`x=(-b±√(b^2-4ac))/2a`).
pub fn to_linear(nodes: &[MNode]) -> String {
    let mut s = String::new();
    lin_arg(nodes, &mut s, 0);
    s
}

fn lin_arg(a: &[MNode], s: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for n in a {
        lin_node(n, s, depth + 1);
    }
}

/// An argument as an operand: bare when it's a single simple atom, parenthesised otherwise.
fn lin_operand(a: &[MNode], s: &mut String, depth: usize) {
    let mut inner = String::new();
    lin_arg(a, &mut inner, depth);
    let simple = match a {
        [MNode::Run(r)] => {
            let mut cs = r.text.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => !"+-−=/^_ ".contains(c),
                _ => r.text.chars().all(|c| c.is_alphanumeric() || c == '.'),
            }
        }
        [MNode::Delim { .. }] => true,
        _ => false,
    };
    if simple && !inner.is_empty() {
        s.push_str(&inner);
    } else {
        s.push('(');
        s.push_str(&inner);
        s.push(')');
    }
}

fn lin_node(n: &MNode, s: &mut String, depth: usize) {
    match n {
        MNode::Run(r) => s.push_str(&r.text),
        MNode::Frac { kind, num, den } => {
            lin_operand(num, s, depth);
            s.push(match kind {
                FracKind::Skewed => '⁄',
                FracKind::Linear => '∕',
                FracKind::NoBar => '¦',
                FracKind::Bar => '/',
            });
            lin_operand(den, s, depth);
        }
        MNode::Script { kind, base, sub, sup } => {
            if *kind == ScriptKind::Pre {
                s.push('_');
                lin_operand(sub, s, depth);
                s.push('^');
                lin_operand(sup, s, depth);
                s.push('▒');
                lin_operand(base, s, depth);
                return;
            }
            lin_operand(base, s, depth);
            if matches!(kind, ScriptKind::Sub | ScriptKind::SubSup) {
                s.push('_');
                lin_operand(sub, s, depth);
            }
            if matches!(kind, ScriptKind::Sup | ScriptKind::SubSup) {
                s.push('^');
                lin_operand(sup, s, depth);
            }
        }
        MNode::Rad { deg, deg_hide, e } => {
            if *deg_hide || deg.is_empty() {
                s.push('√');
                lin_operand(e, s, depth);
            } else {
                s.push_str("√(");
                lin_arg(deg, s, depth);
                s.push('&');
                lin_arg(e, s, depth);
                s.push(')');
            }
        }
        MNode::Nary { chr, sub_hide, sup_hide, sub, sup, e, .. } => {
            s.push(*chr);
            if !sub_hide && !sub.is_empty() {
                s.push('_');
                lin_operand(sub, s, depth);
            }
            if !sup_hide && !sup.is_empty() {
                s.push('^');
                lin_operand(sup, s, depth);
            }
            s.push('▒');
            lin_operand(e, s, depth);
        }
        MNode::Delim { beg, end, elems, .. } => {
            // A standard pair writes as itself; anything else uses explicit `├X … Y┤`.
            let pair = matches!((beg, end), (Some(b), Some(e)) if linear::closer(*b) == Some(*e));
            let invisible = beg.is_none() && end.is_none();
            if pair {
                s.extend(*beg);
            } else if invisible {
                s.push('〖');
            } else {
                s.push('├');
                s.extend(*beg);
            }
            for (i, e) in elems.iter().enumerate() {
                if i > 0 {
                    s.push('│');
                }
                lin_arg(e, s, depth);
            }
            if pair {
                s.extend(*end);
            } else if invisible {
                s.push('〗');
            } else {
                s.extend(*end);
                s.push('┤');
            }
        }
        MNode::Func { name, e } => {
            lin_arg(name, s, depth);
            s.push('\u{2061}');
            lin_operand(e, s, depth);
        }
        MNode::Lim { upper, e, lim } => {
            lin_operand(e, s, depth);
            s.push(if *upper { '┴' } else { '┬' });
            lin_operand(lim, s, depth);
        }
        MNode::Acc { chr, e } => {
            lin_operand(e, s, depth);
            s.push(*chr);
        }
        MNode::Bar { top, e } => {
            s.push(if *top { '¯' } else { '▁' });
            lin_operand(e, s, depth);
        }
        MNode::BorderBox { e, .. } => {
            s.push('▭');
            lin_operand(e, s, depth);
        }
        MNode::Boxed { e } => {
            s.push('□');
            lin_operand(e, s, depth);
        }
        MNode::GroupChr { chr, e, .. } => {
            s.push(*chr);
            lin_operand(e, s, depth);
        }
        // A numbered equation (`E=mc^2#(1)`) is written as its one row.
        MNode::EqArr { rows } if rows.len() == 1 && rows.first().is_some_and(|r| has_number_mark(r)) => {
            if let Some(r) = rows.first() {
                lin_arg(r, s, depth);
            }
        }
        MNode::EqArr { rows } => {
            s.push_str("█(");
            for (i, r) in rows.iter().enumerate() {
                if i > 0 {
                    s.push('@');
                }
                lin_arg(r, s, depth);
            }
            s.push(')');
        }
        MNode::Matrix { rows, .. } => {
            s.push_str("■(");
            for (i, r) in rows.iter().enumerate() {
                if i > 0 {
                    s.push('@');
                }
                for (j, c) in r.iter().enumerate() {
                    if j > 0 {
                        s.push('&');
                    }
                    lin_arg(c, s, depth);
                }
            }
            s.push(')');
        }
        MNode::Phant { e, .. } => {
            s.push('⟡');
            lin_operand(e, s, depth);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Linear format in.

/// Parse linear-format text into nodes ([`linear`]). Never fails: what isn't
/// understood stays as text.
pub fn parse_linear(s: &str) -> Arg {
    linear::parse(s)
}

pub use linear::FUNCTION_NAMES;

/// Spacing class of a math character (TeX's atom classes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MClass {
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

/// The spacing class of a character in an equation.
pub fn math_class(c: char) -> MClass {
    match c {
        '+' | '−' | '-' | '±' | '∓' | '×' | '÷' | '·' | '∙' | '∗' | '*' | '∘' | '⊕' | '⊖' | '⊗' | '⊘' | '⊙' | '⊚' | '⊛' | '∪' | '∩' | '∧' | '∨'
        | '∖' | '⋅' | '⋆' | '⊎' | '⊓' | '⊔' | '⋄' | '⊞' | '⊟' | '⊠' | '⊡' | '⋉' | '⋊' | '⋋' | '⋌' | '⋎' | '⋏' | '⋒' | '⋓' | '∔' | '∸' | '≀' | '⨿'
        | '⊼' | '⊻' | '⊽' => MClass::Bin,
        '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '≡' | '≢' | '∼' | '≃' | '≅' | '≐' | '∝' | '≪' | '≫' | '≺' | '≻' | '≼' | '≽' | '⊂' | '⊃' | '⊆'
        | '⊇' | '⊄' | '⊅' | '⊈' | '⊉' | '⊊' | '⊋' | '∈' | '∉' | '∋' | '∌' | '⊥' | '∥' | '∦' | '∣' | '∤' | '≔' | '≕' | '≝' | '≜' | '≞' | '≟' | '→'
        | '←' | '↔' | '⇒' | '⇐' | '⇔' | '↦' | '⟼' | '⟶' | '⟵' | '⟷' | '⟹' | '⟸' | '⟺' | '↑' | '↓' | '↕' | '⇑' | '⇓' | '⇕' | '↗' | '↘' | '↙' | '↖'
        | '⊢' | '⊣' | '⊨' | '⊩' | '⊪' | '⊬' | '⊭' | '⊮' | '⊯' | '≲' | '≳' | '≍' | '⊏' | '⊐' | '⊑' | '⊒' | '⋢' | '⋣' | '≶' | '≷' | '≮' | '≯' | '≰'
        | '≱' | '≦' | '≧' | '⩽' | '⩾' | ':' | '∶' | '∷' | '∺' | '∻' | '≗' | '≙' | '≚' | '≑' | '≒' | '≓' | '≖' | '⇌' | '⇋' | '⇄' | '⇆' | '⇇' | '⇉'
        | '⇈' | '⇊' | '↪' | '↩' | '↼' | '↽' | '⇀' | '⇁' | '↿' | '↾' | '⇃' | '⇂' | '↶' | '↷' | '↺' | '↻' | '⊸' | '↜' | '↝' | '↞' | '↠' | '↢' | '↣'
        | '↫' | '↬' | '↭' | '⇚' | '⇛' | '↰' | '↱' | '⇝' | '≁' | '≄' | '≉' | '≇' | '≭' | '≨' | '≩' | '⊀' | '⊁' | '⋠' | '⋡' | '⋦' | '⋧' | '⋨' | '⋩'
        | '⋪' | '⋫' | '⋬' | '⋭' | '⋈' | '∴' | '∵' | '≏' | '≎' | '⋘' | '⋙' | '⊲' | '⊳' | '⊴' | '⊵' | '⋐' | '⋑' => {
            MClass::Rel
        }
        '(' | '[' | '{' | '⟨' | '⌈' | '⌊' | '⟦' | '〈' => MClass::Open,
        ')' | ']' | '}' | '⟩' | '⌉' | '⌋' | '⟧' | '〉' | '!' => MClass::Close,
        ',' | ';' => MClass::Punct,
        c if is_nary_char(c) => MClass::Op,
        _ => MClass::Ord,
    }
}

/// Merge adjacent runs with the same formatting; recurse into structures.
pub fn merge_runs(a: Arg) -> Arg {
    let mut out: Arg = Vec::with_capacity(a.len());
    for n in a {
        let n = match n {
            MNode::Run(r) => {
                if let Some(MNode::Run(prev)) = out.last_mut()
                    && prev.sty == r.sty
                    && prev.scr == r.scr
                    && prev.nor == r.nor
                    && prev.lit == r.lit
                    && prev.size == r.size
                    && prev.color == r.color
                    && prev.font == r.font
                    && r.brk.is_none()
                {
                    prev.text.push_str(&r.text);
                    continue;
                }
                MNode::Run(r)
            }
            MNode::Frac { kind, num, den } => MNode::Frac { kind, num: merge_runs(num), den: merge_runs(den) },
            MNode::Script { kind, base, sub, sup } => MNode::Script { kind, base: merge_runs(base), sub: merge_runs(sub), sup: merge_runs(sup) },
            MNode::Rad { deg, deg_hide, e } => MNode::Rad { deg: merge_runs(deg), deg_hide, e: merge_runs(e) },
            MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e } => {
                MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub: merge_runs(sub), sup: merge_runs(sup), e: merge_runs(e) }
            }
            MNode::Delim { beg, end, sep, grow, shp_match, elems } => {
                MNode::Delim { beg, end, sep, grow, shp_match, elems: elems.into_iter().map(merge_runs).collect() }
            }
            MNode::Func { name, e } => MNode::Func { name: merge_runs(name), e: merge_runs(e) },
            other => other,
        };
        out.push(n);
    }
    out
}

/// Count the equation's numbered rows; when some use an automatic number (`#` alone), a copy
/// with the numbers written out as `(n)`.
pub fn resolve_numbers(math: &Math, display: bool, counter: &mut u32) -> Option<Math> {
    if !display {
        return None;
    }
    let [MNode::EqArr { rows }] = math.nodes.as_slice() else { return None };
    let mut out = rows.clone();
    let mut changed = false;
    for row in out.iter_mut() {
        if !has_number_mark(row) {
            continue;
        }
        *counter = counter.saturating_add(1);
        // Nothing after the `#`: an automatic number.
        let mut after = false;
        let mut empty = true;
        for n in row.iter() {
            match n {
                MNode::Run(r) if !after => {
                    if let Some(k) = r.text.find('#') {
                        after = true;
                        if !r.text.get(k + 1..).unwrap_or("").is_empty() {
                            empty = false;
                        }
                    }
                }
                _ if after => empty = false,
                _ => {}
            }
        }
        if empty {
            let n = vec![MNode::Run(MRun::new(counter.to_string()))];
            row.push(MNode::Delim { beg: Some('('), end: Some(')'), sep: None, grow: true, shp_match: false, elems: vec![n] });
            changed = true;
        }
    }
    changed.then(|| Math { nodes: vec![MNode::EqArr { rows: out }], omml: String::new(), ..math.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kition_kdm::color::{Color, Rgb};

    fn run(t: &str) -> MNode {
        MNode::Run(MRun::new(t))
    }

    #[test]
    fn the_signs_drawn_as_letters_are_no_letters() {
        for c in ['a', 'Ω', '中', '∂', '∇', '\u{1d465}', '\u{1d6fb}'] {
            assert!(is_letter(c), "{c}");
        }
        for c in ['2', '+', 'ℵ', 'ℏ', 'ℝ', '\u{1d7ce}', '∞'] {
            assert!(!is_letter(c), "{c}");
        }
        // The nabla has its bold and italic forms, as the letters have.
        assert_eq!(math_alnum('∇', false, true, MScr::Roman), '\u{1d6fb}');
        assert_eq!(plain_letter('\u{1d6fb}'), Some(('∇', false, true)));
    }

    #[test]
    fn a_runs_colour_is_hex_only() {
        // A colour is the colour object (`{"rgb": "#RRGGBB"}`); `[r, g, b]` is not a colour
        // (KitModel M29).
        assert!(serde_json::from_str::<MRun>(r#"{"text":"x","color":[1,2,3]}"#).is_err());
        let hex: MRun = serde_json::from_str(r##"{"text":"x","color":{"rgb":"#010203"},"fontSize":12.0,"fontFamily":"Inter"}"##).unwrap();
        assert_eq!((hex.color.clone(), hex.size, hex.font.as_deref()), (Some(Color::rgb(Rgb(1, 2, 3))), Some(12.0), Some("Inter")));
        assert!(serde_json::to_string(&hex).unwrap().contains(r##""color":{"rgb":"#010203"}"##));
    }

    /// A run's colour is the shared `kdm.Color`: every base is written and read back as it is
    /// (vocabulary 7.1-51), and laid out as the sRGB it shows as.
    #[test]
    fn a_runs_colour_keeps_every_base() {
        use kition_kdm::color::{ColorMod, SchemeSlot};
        for color in [
            Color::rgb(Rgb(1, 2, 3)),
            Color::rgb_float(1.5, 0.25, -0.5).with_alpha(0.5),
            Color::gray(0.25),
            Color::cmyk(0.1, 0.2, 0.3, 0.4),
            Color::theme(SchemeSlot::Accent2).with(ColorMod::LumMod(75_000)),
            Color::lab(50.0, 10.0, -20.0),
        ] {
            let run = MRun { color: Some(color.clone()), ..MRun::new("x") };
            let written = serde_json::to_value(&run).unwrap();
            assert_eq!(written["color"], serde_json::to_value(&color).unwrap());
            let read: MRun = serde_json::from_value(written).unwrap();
            assert_eq!(read, run, "{color:?}");
            let node = serde_json::to_value(MNode::Run(run.clone())).unwrap();
            assert_eq!(serde_json::from_value::<MNode>(node).unwrap(), MNode::Run(run));
        }
        // The short string form is still read, as its object.
        let short: MRun = serde_json::from_str(r##"{"text":"x","color":"#010203"}"##).unwrap();
        assert_eq!(short.color, Some(Color::rgb(Rgb(1, 2, 3))));
    }

    /// N1 and N2: members in lower camel case, a member not set left out, never `null`; the
    /// node's kind is the tag `kind`.
    #[test]
    fn nodes_are_written_in_camel_case_without_null() {
        let nodes = vec![
            MNode::Rad { deg: Vec::new(), deg_hide: true, e: vec![run("x")] },
            MNode::Delim { beg: None, end: Some(')'), sep: None, grow: true, shp_match: true, elems: vec![vec![run("a")]] },
            MNode::Nary { chr: '∑', lim_loc: None, grow: false, sub_hide: true, sup_hide: false, sub: Vec::new(), sup: Vec::new(), e: Vec::new() },
            MNode::Matrix { rows: Vec::new(), col_jc: vec![ColJc::Left] },
            MNode::Phant { show: true, zero_wid: true, zero_asc: false, zero_desc: false, e: Vec::new() },
        ];
        let json = serde_json::to_value(&nodes).unwrap();
        assert_eq!(json[0], serde_json::json!({ "kind": "rad", "deg": [], "degHide": true, "e": [{ "kind": "run", "text": "x" }] }));
        assert_eq!(
            json[1],
            serde_json::json!({ "kind": "delim", "end": ")", "grow": true, "shpMatch": true, "elems": [[{ "kind": "run", "text": "a" }]] })
        );
        assert_eq!(json[2]["subHide"], serde_json::json!(true));
        assert!(json[2].get("limLoc").is_none());
        assert_eq!(json[3]["columnAlign"], serde_json::json!(["left"]));
        assert_eq!(json[4]["zeroWid"], serde_json::json!(true));
        let text = json.to_string();
        assert!(!text.contains("null") && !text.contains('_'), "{text}");
        let back: Vec<MNode> = serde_json::from_value(json).unwrap();
        assert_eq!(back, nodes);
    }

    /// vocab-1218: the members OMML abbreviates are whole words, and a border box's sides and strike
    /// lines are named flags; each round-trips, and the abbreviated members are refused.
    #[test]
    fn abbreviated_omml_members_are_written_as_words_and_round_trip() {
        let nodes = vec![
            MNode::Frac { kind: FracKind::Bar, num: vec![run("a")], den: vec![run("b")] },
            MNode::Nary {
                chr: '∑',
                lim_loc: None,
                grow: false,
                sub_hide: false,
                sup_hide: false,
                sub: Vec::new(),
                sup: Vec::new(),
                e: vec![run("i")],
            },
            MNode::Acc { chr: '\u{0302}', e: vec![run("x")] },
            MNode::GroupChr { chr: '\u{23DF}', top: false, e: vec![run("y")] },
            MNode::Matrix { rows: vec![vec![vec![run("1")], vec![run("2")]]], col_jc: vec![ColJc::Left, ColJc::Right] },
            MNode::BorderBox { hide: [true, false, false, true], strike: [false, true, true, false], e: vec![run("z")] },
        ];
        let json = serde_json::to_value(&nodes).unwrap();
        assert_eq!(json[0]["numerator"], serde_json::json!([{ "kind": "run", "text": "a" }]));
        assert_eq!(json[0]["denominator"], serde_json::json!([{ "kind": "run", "text": "b" }]));
        assert!(json[0].get("num").is_none() && json[0].get("den").is_none());
        assert_eq!(json[1]["character"], serde_json::json!("∑"));
        assert_eq!(json[2]["character"], serde_json::json!("\u{0302}"));
        assert_eq!(json[3]["character"], serde_json::json!("\u{23DF}"));
        assert!((1..4).all(|i| json[i].get("chr").is_none()));
        assert_eq!(json[4]["columnAlign"], serde_json::json!(["left", "right"]));
        assert!(json[4].get("colJc").is_none());
        assert_eq!(json[5]["hide"], serde_json::json!({ "top": true, "bottom": false, "left": false, "right": true }));
        assert_eq!(json[5]["strikethrough"], serde_json::json!({ "horizontal": false, "vertical": true, "diagonalUp": true, "diagonalDown": false }));
        let back: Vec<MNode> = serde_json::from_value(json).unwrap();
        assert_eq!(back, nodes);
        // A border box with neither member is all sides shown and no strike line.
        let plain: MNode = serde_json::from_value(serde_json::json!({ "kind": "borderBox", "e": [] })).unwrap();
        assert_eq!(plain, MNode::BorderBox { hide: [false; 4], strike: [false; 4], e: Vec::new() });
        for old in [
            serde_json::json!({ "kind": "frac", "num": [], "den": [] }),
            serde_json::json!({ "kind": "acc", "chr": "^", "e": [] }),
            serde_json::json!({ "kind": "borderBox", "hide": [true, false, false, false], "e": [] }),
            serde_json::json!({ "kind": "borderBox", "hide": { "top": true }, "e": [] }),
            serde_json::json!({ "kind": "borderBox", "strikethrough": { "horizontal": true, "vertical": false, "diagonalUp": false, "diagonalDown": false, "bltr": true }, "e": [] }),
        ] {
            assert!(serde_json::from_value::<MNode>(old.clone()).is_err(), "{old}");
        }
    }

    /// The OMML boundary keeps OMML's names: a border box's named flags go to the OMML element each
    /// position means, and back.
    #[test]
    fn border_box_flags_keep_their_omml_names() {
        let node = MNode::BorderBox { hide: [true, false, false, true], strike: [false, false, true, false], e: vec![run("z")] };
        let xml = omml::write(std::slice::from_ref(&node));
        for name in ["m:hideTop", "m:hideRight", "m:strikeBLTR"] {
            assert!(xml.contains(name), "{name} in {xml}");
        }
        for name in ["m:hideBot", "m:hideLeft", "m:strikeH", "m:strikeV", "m:strikeTLBR"] {
            assert!(!xml.contains(name), "{name} in {xml}");
        }
    }

    #[test]
    fn a_letter_of_a_bold_or_italic_alphabet_has_a_plain_one() {
        for (c, plain) in [
            ('\u{1d465}', ('x', false, true)),
            ('\u{210e}', ('h', false, true)),
            ('\u{1d400}', ('A', true, false)),
            ('\u{1d49b}', ('z', true, true)),
            ('\u{1d7cf}', ('1', true, false)),
            ('\u{1d6fc}', ('\u{3b1}', false, true)),
        ] {
            assert_eq!(plain_letter(c), Some(plain), "{c:?}");
        }
        for c in ['x', '1', '\u{3b1}', '\u{211d}', '\u{1d49c}', '\u{2202}'] {
            assert_eq!(plain_letter(c), None, "{c:?}");
        }
    }

    #[test]
    fn quadratic_formula_parses_into_structures() {
        let n = parse_linear("x=(-b±√(b^2-4ac))/2a");
        assert_eq!(n.len(), 2, "{n:#?}");
        assert_eq!(n[0], run("x="));
        let MNode::Frac { num, den, .. } = &n[1] else { panic!("{n:#?}") };
        assert_eq!(den, &vec![run("2a")]);
        assert!(num.iter().any(|m| matches!(m, MNode::Rad { .. })), "{num:#?}");
        let MNode::Rad { e, .. } = num.iter().find(|m| matches!(m, MNode::Rad { .. })).unwrap() else { panic!() };
        assert!(matches!(e.first(), Some(MNode::Script { kind: ScriptKind::Sup, .. })), "{e:#?}");
    }

    #[test]
    fn scripts_and_nary() {
        let n = parse_linear("∑_(i=1)^n▒i^2");
        let MNode::Nary { chr, sub, sup, e, .. } = &n[0] else { panic!("{n:#?}") };
        assert_eq!(*chr, '∑');
        assert_eq!(sub, &vec![run("i=1")]);
        assert_eq!(sup, &vec![run("n")]);
        assert!(matches!(e.first(), Some(MNode::Script { .. })));
        let n = parse_linear("x_i^2");
        assert!(matches!(&n[0], MNode::Script { kind: ScriptKind::SubSup, .. }), "{n:#?}");
    }

    #[test]
    fn functions_and_matrices() {
        let n = parse_linear("sin x");
        assert!(matches!(&n[0], MNode::Func { .. }), "{n:#?}");
        let n = parse_linear("■(a&b@c&d)");
        let MNode::Matrix { rows, .. } = &n[0] else { panic!("{n:#?}") };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
    }

    #[test]
    fn linear_round_trip_keeps_structure() {
        for s in [
            "x=(-b±√(b^2-4ac))/2a",
            "∑_(i=1)^n▒i",
            "a/b+c",
            "E=mc^2",
            "√(3&x)",
            "├]a[┤",
            "{█(x@y)┤",
            "|x|+‖v‖",
            "⏞(a+b)┴k",
            "_1^n▒Y",
            "sin^(−1)⁡x",
            "lim┬(n→∞)⁡a_n",
            "A⃗+x̂",
            "▭(a)+¯(b)+▁(c)",
            "(a│b)",
            "E=mc^2#(1)",
        ] {
            let n = parse_linear(s);
            let back = parse_linear(&to_linear(&n));
            assert_eq!(n, back, "{s} → {}", to_linear(&n));
        }
    }

    #[test]
    fn hostile_linear_never_panics() {
        for s in ["", "/", "^", "_", "√", "∑", "((((", "))))", "■(", "█(@@&&", "a/", "/b", "^^^__", "√(&)", "∫_^▒", "lim_", "sin"] {
            let _ = to_linear(&parse_linear(s));
        }
        let deep = "(".repeat(5000) + &")".repeat(5000);
        let _ = parse_linear(&deep);
        let deep = "√".repeat(3000);
        let _ = parse_linear(&deep);
    }
}
