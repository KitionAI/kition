// Copied from kition-sdk crates/kition-kdm/src/color.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A colour as every kit stores it (`KitModel` M29, the shared type `kdm.Color`): a base, its
//! opacity and its transforms. One type for every kit: an Office kit's theme colour, a print kit's
//! CMYK, grey, Lab or spot colour, a drawing's ACI index or "by layer" colour are all written here.
//!
//! The JSON names one base by the member that holds it (`{"rgb":"#2E6FD8"}`,
//! `{"theme":"accent1"}`, `{"cmyk":[0,0.5,1,0]}`), then `alpha` when it is below 1, then `mods`
//! when there are any: `{"theme":"accent1","alpha":0.5,"mods":[{"kind":"luminanceMultiply","amount":0.75}]}`. One colour has
//! one encoding: an opaque colour has no `alpha` (an `alpha` of 1 reads as none and is not
//! written), and the opacity is never a transform. Every name is a plain word; a file format's
//! spelling (DrawingML's `dk1`, `ltGray`) is converted where that format is read and written.

use std::fmt;

use serde::de::Error as _;
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

/// An sRGB colour, written `#RRGGBB`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `#RRGGBB` or `RRGGBB`.
    pub fn parse(text: &str) -> Option<Rgb> {
        let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let byte = |at: usize| hex.get(at..at + 2).and_then(|b| u8::from_str_radix(b, 16).ok());
        Some(Rgb(byte(0)?, byte(2)?, byte(4)?))
    }

    /// The 8-bit colour nearest to a floating-point one (an `rgbFloat` base): each component
    /// clamped to 0 to 1, then rounded to the nearest of 256 steps. A component that is not a
    /// number is 0.
    pub fn from_float([r, g, b]: [f64; 3]) -> Rgb {
        let byte = |v: f64| if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
        Rgb(byte(r), byte(g), byte(b))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// Read from `#RRGGBB` (or `RRGGBB`) only.
impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Rgb::parse(&text).ok_or_else(|| D::Error::custom(format!("`{text}` is not a #RRGGBB colour")))
    }
}

// The grid a colour's numbers lie on: whole 1/100,000 for a ratio, whole 1/60,000 degree for an
// angle (what an Office file holds; a finer value has no use in any kit).

fn fraction_units(v: f64) -> i64 {
    if v.is_finite() { (v * 100_000.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

fn fraction(v: f64) -> f64 {
    fraction_units(v) as f64 / 100_000.0
}

fn angle_units(deg: f64) -> i64 {
    if deg.is_finite() { (deg * 60_000.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

fn to_i32(units: i64) -> i32 {
    i32::try_from(units).unwrap_or(if units < 0 { i32::MIN } else { i32::MAX })
}

/// The theme colour slots: the twelve colours of a colour scheme, the four the colour map maps
/// (`background1`, `text1`, `background2`, `text2`), and `placeholder`, the colour a theme style
/// is applied with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemeSlot {
    Dark1,
    Light1,
    Dark2,
    Light2,
    Accent1,
    Accent2,
    Accent3,
    Accent4,
    Accent5,
    Accent6,
    Hyperlink,
    FollowedHyperlink,
    Background1,
    Text1,
    Background2,
    Text2,
    Placeholder,
}

impl SchemeSlot {
    /// Every slot.
    pub const ALL: [SchemeSlot; 17] = [
        SchemeSlot::Dark1,
        SchemeSlot::Light1,
        SchemeSlot::Dark2,
        SchemeSlot::Light2,
        SchemeSlot::Accent1,
        SchemeSlot::Accent2,
        SchemeSlot::Accent3,
        SchemeSlot::Accent4,
        SchemeSlot::Accent5,
        SchemeSlot::Accent6,
        SchemeSlot::Hyperlink,
        SchemeSlot::FollowedHyperlink,
        SchemeSlot::Background1,
        SchemeSlot::Text1,
        SchemeSlot::Background2,
        SchemeSlot::Text2,
        SchemeSlot::Placeholder,
    ];

    /// The twelve colours a colour scheme holds, in a scheme's order.
    pub const SCHEME: [SchemeSlot; 12] = [
        SchemeSlot::Dark1,
        SchemeSlot::Light1,
        SchemeSlot::Dark2,
        SchemeSlot::Light2,
        SchemeSlot::Accent1,
        SchemeSlot::Accent2,
        SchemeSlot::Accent3,
        SchemeSlot::Accent4,
        SchemeSlot::Accent5,
        SchemeSlot::Accent6,
        SchemeSlot::Hyperlink,
        SchemeSlot::FollowedHyperlink,
    ];

    /// Its name, as stored (`accent1`, `followedHyperlink`).
    pub fn name(self) -> &'static str {
        match self {
            SchemeSlot::Dark1 => "dark1",
            SchemeSlot::Light1 => "light1",
            SchemeSlot::Dark2 => "dark2",
            SchemeSlot::Light2 => "light2",
            SchemeSlot::Accent1 => "accent1",
            SchemeSlot::Accent2 => "accent2",
            SchemeSlot::Accent3 => "accent3",
            SchemeSlot::Accent4 => "accent4",
            SchemeSlot::Accent5 => "accent5",
            SchemeSlot::Accent6 => "accent6",
            SchemeSlot::Hyperlink => "hyperlink",
            SchemeSlot::FollowedHyperlink => "followedHyperlink",
            SchemeSlot::Background1 => "background1",
            SchemeSlot::Text1 => "text1",
            SchemeSlot::Background2 => "background2",
            SchemeSlot::Text2 => "text2",
            SchemeSlot::Placeholder => "placeholder",
        }
    }

    /// The slot named `name`.
    pub fn parse(name: &str) -> Option<SchemeSlot> {
        SchemeSlot::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// What a colour starts from, before its transforms.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorBase {
    /// `{"rgb":"#RRGGBB"}`.
    Rgb(Rgb),
    /// `{"rgbFloat":[r, g, b]}`: floating-point RGB in the document's working colour space, not
    /// put on an 8-bit grid. 1 is nominal white; a component may be above 1 or below 0 (a
    /// high-dynamic-range colour, a 16 or 32 bits-per-channel document). Where an 8-bit colour is
    /// needed it is [`Rgb::from_float`].
    RgbFloat([f64; 3]),
    /// `{"theme":"accent1"}`: a slot of the document's theme.
    Theme(SchemeSlot),
    /// `{"preset":"lightGray"}`: a named colour.
    Preset(String),
    /// `{"system":"windowText","last":"#000000"}`: a system colour, with the value it had when
    /// the file was saved.
    System { name: String, last: Rgb },
    /// `{"auto":true}`: the application picks the colour (window text on the window background,
    /// or the theme's default). It has no opacity and no transforms.
    Auto,
    /// `{"cmyk":[c, m, y, k]}`: process colour amounts, each 0 to 1.
    Cmyk([f64; 4]),
    /// `{"gray":0.5}`: a grey level, 0 (black) to 1 (white), as a grayscale document or ink stores it.
    Gray(f64),
    /// `{"lab":[l, a, b]}`: CIE L*a*b* (D50): `l` 0 to 100, `a` and `b` -128 to 127.
    Lab([f64; 3]),
    /// `{"spot":"PANTONE 185 C","fallback":{…}}`: an ink by name, with the colour that stands for
    /// it where the ink is not available (an RGB, CMYK, grey or Lab colour). A tint of the ink is the
    /// transform `tint`.
    Spot { name: String, fallback: Box<Color> },
    /// `{"index":1}`: a colour of a drawing's 255-colour index (the ACI), 1 to 255.
    Index(u8),
    /// `{"byLayer":true}`: the colour of the object's layer. Written alone.
    ByLayer,
    /// `{"byBlock":true}`: the colour of the block the object is drawn in. Written alone.
    ByBlock,
}

/// What a colour transform's amount is (`KitDrawing` DR-S2, `KitModel` M29).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModAmount {
    /// No amount: `comp`, `inv`, `gray`, `gamma`, `invGamma`, written `[name]`.
    None,
    /// A ratio, as a fraction from `min` to `max` (1 is 100%).
    Ratio { min: f64, max: f64 },
    /// An angle in degrees, from `min` to `max`.
    Angle { min: f64, max: f64 },
    /// A direction in degrees, 0 to 360 (360 excluded).
    Direction,
}

impl ModAmount {
    /// The amount the transform named `name` takes; `None` for a name that is not a transform.
    /// `alpha` is not one: a colour's opacity is its `alpha` member.
    ///
    /// The ranges: `tint`, `shade` and the absolute `lum`, `sat`, `red`, `green`, `blue` are 0 to
    /// 1; the offsets (`lumOff`, `satOff`, `alphaOff`, `redOff`, `greenOff`, `blueOff`) are -1 to
    /// 1; the multipliers (`lumMod`, `satMod`, `hueMod`, `alphaMod`, `redMod`, `greenMod`,
    /// `blueMod`) are 0 to 10, since themes raise a saturation to 350%; `hue` is 0 to 360
    /// degrees, `hueOff` -360 to 360.
    pub fn of(name: &str) -> Option<ModAmount> {
        const UNIT: ModAmount = ModAmount::Ratio { min: 0.0, max: 1.0 };
        const OFFSET: ModAmount = ModAmount::Ratio { min: -1.0, max: 1.0 };
        const FACTOR: ModAmount = ModAmount::Ratio { min: 0.0, max: 10.0 };
        Some(match name {
            "comp" | "inv" | "gray" | "gamma" | "invGamma" => ModAmount::None,
            "tint" | "shade" | "lum" | "sat" | "red" | "green" | "blue" => UNIT,
            "lumOff" | "satOff" | "alphaOff" | "redOff" | "greenOff" | "blueOff" => OFFSET,
            "lumMod" | "satMod" | "hueMod" | "alphaMod" | "redMod" | "greenMod" | "blueMod" => FACTOR,
            "hue" => ModAmount::Direction,
            "hueOff" => ModAmount::Angle { min: -360.0, max: 360.0 },
            _ => return None,
        })
    }

    /// Whether `amount` lies in the range.
    fn admits(self, amount: f64) -> bool {
        match self {
            ModAmount::None => false,
            ModAmount::Ratio { min, max } => (min..=max).contains(&amount),
            ModAmount::Angle { min, max } => (min..=max).contains(&amount),
            ModAmount::Direction => (0.0..360.0).contains(&amount),
        }
    }

    /// The range in whole units (1/100,000 or 1/60,000 degree), for clamping a value read from a
    /// file.
    fn unit_range(self) -> (i32, i32) {
        match self {
            ModAmount::None => (0, 0),
            ModAmount::Ratio { min, max } => (to_i32(fraction_units(min)), to_i32(fraction_units(max))),
            ModAmount::Angle { min, max } => (to_i32(angle_units(min)), to_i32(angle_units(max))),
            ModAmount::Direction => (0, 21_599_999),
        }
    }
}

/// The transforms a colour takes, by their DrawingML names, in `KitDrawing` DR7's order: the names
/// a file format's reader and writer use ([`ColorMod::name`], [`ColorMod::from_units`]).
pub const TRANSFORMS: [&str; 27] = [
    "tint", "shade", "comp", "inv", "gray", "alphaOff", "alphaMod", "hue", "hueOff", "hueMod", "sat", "satOff", "satMod", "lum", "lumOff", "lumMod",
    "red", "redOff", "redMod", "green", "greenOff", "greenMod", "blue", "blueOff", "blueMod", "gamma", "invGamma",
];

/// Each transform's word as stored and as commands take it (`kind`), beside its DrawingML name:
/// full words, an offset `…Offset`, a multiplier `…Multiply`, and the opacity `opacity…` (`alpha`
/// is the colour's own opacity member only).
pub const TRANSFORM_WORDS: [(&str, &str); 27] = [
    ("tint", "tint"),
    ("shade", "shade"),
    ("comp", "complement"),
    ("inv", "inverse"),
    ("gray", "grayscale"),
    ("alphaOff", "opacityOffset"),
    ("alphaMod", "opacityMultiply"),
    ("hue", "hue"),
    ("hueOff", "hueOffset"),
    ("hueMod", "hueMultiply"),
    ("sat", "saturation"),
    ("satOff", "saturationOffset"),
    ("satMod", "saturationMultiply"),
    ("lum", "luminance"),
    ("lumOff", "luminanceOffset"),
    ("lumMod", "luminanceMultiply"),
    ("red", "red"),
    ("redOff", "redOffset"),
    ("redMod", "redMultiply"),
    ("green", "green"),
    ("greenOff", "greenOffset"),
    ("greenMod", "greenMultiply"),
    ("blue", "blue"),
    ("blueOff", "blueOffset"),
    ("blueMod", "blueMultiply"),
    ("gamma", "gamma"),
    ("invGamma", "inverseGamma"),
];

/// The DrawingML name of the transform word `word`.
fn drawingml_of(word: &str) -> Option<&'static str> {
    TRANSFORM_WORDS.iter().find(|(_, w)| *w == word).map(|(name, _)| *name)
}

/// The word of the transform with the DrawingML name `name`.
fn word_of(name: &str) -> &'static str {
    TRANSFORM_WORDS.iter().find(|(n, _)| *n == name).map_or("", |(_, word)| *word)
}

/// One colour transform (`KitDrawing` DR7, DR-S2). Written `{kind, amount}` with the transform's
/// word ([`TRANSFORM_WORDS`]) and the amount in `KitModel` M29's units: a ratio as a fraction
/// (`{"kind": "luminanceMultiply", "amount": 0.75}` is 75%), an angle in degrees
/// (`{"kind": "hueOffset", "amount": -30.0}`). The transforms without an amount are written
/// `{kind}` (`{"kind": "complement"}`). An amount outside its range ([`ModAmount::of`]) is refused, so a value in a
/// file format's unit (`75000`) fails instead of being misread. The opacity is not a
/// transform: it is the colour's `alpha` member (DR-S3).
///
/// A transform holds its amount on a grid: whole 1/100,000 for a ratio, whole 1/60,000 degree
/// for an angle. [`ColorMod::units`] is that whole number, [`ColorMod::amount`] the stored
/// amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorMod {
    /// Towards white: 1 keeps the colour, 0 is white.
    Tint(i32),
    /// Towards black: 1 keeps the colour, 0 is black.
    Shade(i32),
    /// The complement (hue turned 180 degrees).
    Comp,
    /// The inverse.
    Inv,
    /// Grey of the same luminance.
    Gray,
    AlphaOff(i32),
    AlphaMod(i32),
    /// The hue set to an angle; 1/60,000 degree.
    Hue(i32),
    /// The hue turned; 1/60,000 degree.
    HueOff(i32),
    HueMod(i32),
    Sat(i32),
    SatOff(i32),
    SatMod(i32),
    Lum(i32),
    LumOff(i32),
    LumMod(i32),
    Red(i32),
    RedOff(i32),
    RedMod(i32),
    Green(i32),
    GreenOff(i32),
    GreenMod(i32),
    Blue(i32),
    BlueOff(i32),
    BlueMod(i32),
    /// The sRGB gamma applied.
    Gamma,
    /// The sRGB gamma removed.
    InvGamma,
}

impl ColorMod {
    /// Its word, as stored and as commands take it (`luminanceMultiply`).
    pub fn word(&self) -> &'static str {
        word_of(self.name())
    }

    /// Its DrawingML name (`lumMod`), for the readers and writers of Office files.
    pub fn name(&self) -> &'static str {
        match self {
            ColorMod::Tint(_) => "tint",
            ColorMod::Shade(_) => "shade",
            ColorMod::Comp => "comp",
            ColorMod::Inv => "inv",
            ColorMod::Gray => "gray",
            ColorMod::AlphaOff(_) => "alphaOff",
            ColorMod::AlphaMod(_) => "alphaMod",
            ColorMod::Hue(_) => "hue",
            ColorMod::HueOff(_) => "hueOff",
            ColorMod::HueMod(_) => "hueMod",
            ColorMod::Sat(_) => "sat",
            ColorMod::SatOff(_) => "satOff",
            ColorMod::SatMod(_) => "satMod",
            ColorMod::Lum(_) => "lum",
            ColorMod::LumOff(_) => "lumOff",
            ColorMod::LumMod(_) => "lumMod",
            ColorMod::Red(_) => "red",
            ColorMod::RedOff(_) => "redOff",
            ColorMod::RedMod(_) => "redMod",
            ColorMod::Green(_) => "green",
            ColorMod::GreenOff(_) => "greenOff",
            ColorMod::GreenMod(_) => "greenMod",
            ColorMod::Blue(_) => "blue",
            ColorMod::BlueOff(_) => "blueOff",
            ColorMod::BlueMod(_) => "blueMod",
            ColorMod::Gamma => "gamma",
            ColorMod::InvGamma => "invGamma",
        }
    }

    /// Its amount in whole units (1/100,000 for a ratio, 1/60,000 degree for an angle); `None`
    /// for the transforms without one.
    pub fn units(&self) -> Option<i32> {
        match *self {
            ColorMod::Tint(v)
            | ColorMod::Shade(v)
            | ColorMod::AlphaOff(v)
            | ColorMod::AlphaMod(v)
            | ColorMod::Hue(v)
            | ColorMod::HueOff(v)
            | ColorMod::HueMod(v)
            | ColorMod::Sat(v)
            | ColorMod::SatOff(v)
            | ColorMod::SatMod(v)
            | ColorMod::Lum(v)
            | ColorMod::LumOff(v)
            | ColorMod::LumMod(v)
            | ColorMod::Red(v)
            | ColorMod::RedOff(v)
            | ColorMod::RedMod(v)
            | ColorMod::Green(v)
            | ColorMod::GreenOff(v)
            | ColorMod::GreenMod(v)
            | ColorMod::Blue(v)
            | ColorMod::BlueOff(v)
            | ColorMod::BlueMod(v) => Some(v),
            ColorMod::Comp | ColorMod::Inv | ColorMod::Gray | ColorMod::Gamma | ColorMod::InvGamma => None,
        }
    }

    /// Its amount as stored: a fraction, or degrees for `hue` and `hueOff`; `None` for the
    /// transforms without one.
    pub fn amount(&self) -> Option<f64> {
        let units = f64::from(self.units()?);
        Some(match self {
            ColorMod::Hue(_) | ColorMod::HueOff(_) => units / 60_000.0,
            _ => units / 100_000.0,
        })
    }

    /// The transform named `name` with `units` in whole units (ignored for the transforms without
    /// one), clamped to the transform's range, as a reader of a file takes it. `None` for a name
    /// that is not a transform, and for `alpha` (a colour's opacity is its `alpha` member).
    pub fn from_units(name: &str, units: i32) -> Option<ColorMod> {
        let (lo, hi) = ModAmount::of(name)?.unit_range();
        let v = units.clamp(lo, hi);
        Some(match name {
            "tint" => ColorMod::Tint(v),
            "shade" => ColorMod::Shade(v),
            "comp" => ColorMod::Comp,
            "inv" => ColorMod::Inv,
            "gray" => ColorMod::Gray,
            "alphaOff" => ColorMod::AlphaOff(v),
            "alphaMod" => ColorMod::AlphaMod(v),
            "hue" => ColorMod::Hue(v),
            "hueOff" => ColorMod::HueOff(v),
            "hueMod" => ColorMod::HueMod(v),
            "sat" => ColorMod::Sat(v),
            "satOff" => ColorMod::SatOff(v),
            "satMod" => ColorMod::SatMod(v),
            "lum" => ColorMod::Lum(v),
            "lumOff" => ColorMod::LumOff(v),
            "lumMod" => ColorMod::LumMod(v),
            "red" => ColorMod::Red(v),
            "redOff" => ColorMod::RedOff(v),
            "redMod" => ColorMod::RedMod(v),
            "green" => ColorMod::Green(v),
            "greenOff" => ColorMod::GreenOff(v),
            "greenMod" => ColorMod::GreenMod(v),
            "blue" => ColorMod::Blue(v),
            "blueOff" => ColorMod::BlueOff(v),
            "blueMod" => ColorMod::BlueMod(v),
            "gamma" => ColorMod::Gamma,
            "invGamma" => ColorMod::InvGamma,
            _ => return None,
        })
    }

    /// The transform named `name` with `amount` in M29's units (a fraction; degrees for `hue`
    /// and `hueOff`), as a stored value or a command parameter gives it: `None` for the
    /// transforms without an amount. The amount is put on the grid. Refused, with the reason: a
    /// name that is not a transform, `alpha`, a missing or extra amount, an amount outside the
    /// transform's range.
    pub fn parse(word: &str, amount: Option<f64>) -> Result<ColorMod, String> {
        if word == "alpha" || word == "opacity" {
            return Err("a colour's opacity is its `alpha` member, not a transform".into());
        }
        let Some(name) = drawingml_of(word) else {
            let words: Vec<&str> = TRANSFORM_WORDS.iter().map(|(_, word)| *word).collect();
            return Err(format!("`{word}` is not a colour transform: `kind` is one of {}", words.join(", ")));
        };
        let checked = ColorMod::from_drawingml(name, amount);
        checked.map_err(|why| why.replace(&format!("`{name}`"), &format!("`{word}`")))
    }

    /// [`ColorMod::parse`] for a transform by its DrawingML name (`lumMod`) with its amount in
    /// M29's units, as a reader of an Office file or a test builds one.
    pub fn from_drawingml(name: &str, amount: Option<f64>) -> Result<ColorMod, String> {
        if name == "alpha" {
            return Err("a colour's opacity is its `alpha` member, not a transform".into());
        }
        let Some(kind) = ModAmount::of(name) else { return Err(format!("`{name}` is not a colour transform")) };
        let units = match (kind, amount) {
            (ModAmount::None, None) => 0,
            (ModAmount::None, Some(_)) => return Err(format!("`{name}` takes no amount: write `{{\"kind\": \"{}\"}}`", word_of(name))),
            (_, None) => return Err(format!("`{name}` needs an amount: `{{\"kind\": \"{}\", \"amount\": …}}`", word_of(name))),
            (_, Some(a)) if !a.is_finite() || !kind.admits(a) => {
                return Err(match kind {
                    ModAmount::Ratio { min, max } => {
                        format!("`{name}` takes a fraction from {min} to {max} (0.75 is 75%), not {a}")
                    }
                    ModAmount::Angle { min, max } => format!("`{name}` takes degrees from {min} to {max}, not {a}"),
                    ModAmount::Direction => format!("`{name}` takes degrees from 0 to 360 (360 excluded), not {a}"),
                    ModAmount::None => format!("`{name}` takes no amount"),
                });
            }
            (ModAmount::Angle { .. } | ModAmount::Direction, Some(a)) => to_i32(angle_units(a)),
            (_, Some(a)) => to_i32(fraction_units(a)),
        };
        ColorMod::from_units(name, units).ok_or_else(|| format!("`{name}` is not a colour transform"))
    }
}

impl Serialize for ColorMod {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(if self.amount().is_some() { 2 } else { 1 }))?;
        m.serialize_entry("kind", self.word())?;
        if let Some(amount) = self.amount() {
            m.serialize_entry("amount", &amount)?;
        }
        m.end()
    }
}

/// A colour transform as written, before its word and amount are checked: `{kind}` or
/// `{kind, amount}`. A command's colour reads one with this and folds an opacity transform into
/// the colour's opacity ([`fold_alpha`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RawMod {
    pub name: String,
    pub amount: Option<f64>,
}

impl<'de> Deserialize<'de> for RawMod {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let shape = || D::Error::custom("a colour transform is `{kind}` or `{kind, amount}` (`{\"kind\": \"luminanceMultiply\", \"amount\": 0.75}`)");
        let Value::Object(fields) = Value::deserialize(d)? else { return Err(shape()) };
        if fields.keys().any(|key| key != "kind" && key != "amount") {
            return Err(shape());
        }
        let name = fields.get("kind").and_then(Value::as_str).ok_or_else(shape)?.to_owned();
        let amount = match fields.get("amount") {
            None => None,
            Some(amount) => Some(amount.as_f64().ok_or_else(shape)?),
        };
        Ok(RawMod { name, amount })
    }
}

impl<'de> Deserialize<'de> for ColorMod {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = RawMod::deserialize(d)?;
        ColorMod::parse(&raw.name, raw.amount).map_err(D::Error::custom)
    }
}

/// `mods` as written, with an `alpha` transform folded into `alpha` (DR-S3: a writer never
/// writes one; a command may give one). Refused: a colour with an `alpha` member and an `alpha`
/// transform, or an opacity outside 0 to 1.
pub fn fold_alpha(raw: Vec<RawMod>, alpha: &mut Option<f64>) -> Result<Vec<ColorMod>, String> {
    let mut mods = Vec::with_capacity(raw.len());
    for m in raw {
        if m.name == "opacity" {
            let Some(a) = m.amount.filter(|a| (0.0..=1.0).contains(a)) else {
                return Err("an `opacity` transform takes a fraction from 0 to 1".into());
            };
            if alpha.is_some() {
                return Err("a colour with two opacities (`alpha` and an `opacity` transform)".into());
            }
            *alpha = Some(fraction(a));
            continue;
        }
        mods.push(ColorMod::parse(&m.name, m.amount)?);
    }
    Ok(mods)
}

/// A colour: a base, its opacity, and its transforms (the shared type `kdm.Color`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ColorRepr", into = "ColorRepr")]
pub struct Color {
    pub base: ColorBase,
    /// Opacity, 0 (clear) to 1 (opaque, not included); `None` is opaque.
    pub alpha: Option<f64>,
    pub mods: Vec<ColorMod>,
}

impl Color {
    fn of(base: ColorBase) -> Color {
        Color { base, alpha: None, mods: Vec::new() }
    }
    pub fn rgb(rgb: Rgb) -> Color {
        Color::of(ColorBase::Rgb(rgb))
    }
    /// A floating-point RGB colour; 1 is nominal white, and a component may be above 1 or below 0.
    pub fn rgb_float(r: f64, g: f64, b: f64) -> Color {
        Color::of(ColorBase::RgbFloat([r, g, b]))
    }
    pub fn theme(slot: SchemeSlot) -> Color {
        Color::of(ColorBase::Theme(slot))
    }
    pub fn preset(name: &str) -> Color {
        Color::of(ColorBase::Preset(name.into()))
    }
    pub fn system(name: &str, last: Rgb) -> Color {
        Color::of(ColorBase::System { name: name.into(), last })
    }
    /// The automatic colour, `{"auto":true}`.
    pub fn auto() -> Color {
        Color::of(ColorBase::Auto)
    }
    /// A process colour, each amount 0 to 1.
    pub fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Color {
        Color::of(ColorBase::Cmyk([c, m, y, k]))
    }
    /// A grey level, 0 (black) to 1 (white).
    pub fn gray(level: f64) -> Color {
        Color::of(ColorBase::Gray(level))
    }
    /// A CIE L*a*b* colour.
    pub fn lab(l: f64, a: f64, b: f64) -> Color {
        Color::of(ColorBase::Lab([l, a, b]))
    }
    /// An ink by name, shown as `fallback` where it is not available.
    pub fn spot(name: &str, fallback: Color) -> Color {
        Color::of(ColorBase::Spot { name: name.into(), fallback: Box::new(fallback) })
    }
    /// A colour of a drawing's colour index (the ACI), 1 to 255.
    pub fn index(index: u8) -> Color {
        Color::of(ColorBase::Index(index))
    }
    /// The colour of the object's layer.
    pub fn by_layer() -> Color {
        Color::of(ColorBase::ByLayer)
    }
    /// The colour of the block the object is drawn in.
    pub fn by_block() -> Color {
        Color::of(ColorBase::ByBlock)
    }
    /// Whether the application picks the colour.
    pub fn is_auto(&self) -> bool {
        self.base == ColorBase::Auto
    }
    /// The colour with one more transform.
    pub fn with(mut self, m: ColorMod) -> Color {
        self.mods.push(m);
        self
    }
    /// The colour with opacity `alpha`, put on the grid (1/100,000); 1 is no `alpha`.
    pub fn with_alpha(mut self, alpha: f64) -> Color {
        self.alpha = Some(fraction(alpha)).filter(|a| *a < 1.0);
        self
    }
    /// Its opacity (1 when not set).
    pub fn opacity(&self) -> f64 {
        self.alpha.unwrap_or(1.0)
    }

    /// The definitions of `kdm.Color` and `kdm.Color.Mod` (`KitModel` M29, M31), in the
    /// description language a schema's members use ([`crate::conformance`]).
    pub fn definitions() -> Map<String, Value> {
        let alpha = json!({
            "kind": "number", "unit": "ratio", "minimum": 0, "maximum": 1, "optional": true,
            "description": "The opacity, 0 (clear) to 1; left out: opaque (1 is not written)."
        });
        let mods = json!({ "items": { "type": "kdm.Color.Mod" }, "optional": true, "description": "Transforms, applied in order; left out: none." });
        let base = |members: Value| {
            let mut out = members.as_object().cloned().unwrap_or_default();
            out.insert("alpha".into(), alpha.clone());
            out.insert("mods".into(), mods.clone());
            json!({ "members": out })
        };
        let ratio = || json!({ "kind": "number", "unit": "ratio", "minimum": 0, "maximum": 1 });
        let number = || json!({ "kind": "number" });
        let alone = |name: &str, description: &str| json!({ "members": { name: { "const": true, "description": description } } });
        let slots: Vec<&str> = SchemeSlot::ALL.iter().map(|slot| slot.name()).collect();
        let mut out = Map::new();
        out.insert(
            "kdm.Color".into(),
            json!({
                "description": "A colour: a base, its opacity and its transforms (KitModel M29, KitDrawing DR7). It has exactly one base member; every kit stores its colours as this type.",
                "variants": {
                    "rgb": base(json!({ "rgb": { "format": "rgb", "description": "An sRGB colour, `#RRGGBB`." } })),
                    "rgbFloat": base(json!({ "rgbFloat": { "tuple": [number(), number(), number()], "description": "Floating-point red, green and blue in the document's working colour space, not put on an 8-bit grid: 1 is nominal white, and a component may be above 1 or below 0 (high dynamic range)." } })),
                    "theme": base(json!({ "theme": { "values": slots, "description": "A slot of the document's theme." } })),
                    "preset": base(json!({ "preset": { "kind": "string", "description": "A named colour (`red`, `lightGray`)." } })),
                    "system": base(json!({
                        "system": { "kind": "string", "description": "A system colour name (`windowText`)." },
                        "last": { "format": "rgb", "description": "The system colour's value when the file was saved." }
                    })),
                    "auto": alone("auto", "The application picks the colour; written alone, without `alpha` or `mods`."),
                    "cmyk": base(json!({ "cmyk": { "tuple": [ratio(), ratio(), ratio(), ratio()], "description": "Cyan, magenta, yellow and black, each 0 to 1." } })),
                    "gray": base(json!({ "gray": { "kind": "number", "minimum": 0, "maximum": 1, "unit": "ratio", "description": "A grey level: 0 is black, 1 is white." } })),
                    "lab": base(json!({ "lab": { "tuple": [
                        { "kind": "number", "minimum": 0, "maximum": 100 },
                        { "kind": "number", "minimum": -128, "maximum": 127 },
                        { "kind": "number", "minimum": -128, "maximum": 127 }
                    ], "description": "CIE L*a*b* (D50): lightness 0 to 100, then a and b, -128 to 127." } })),
                    "spot": base(json!({
                        "spot": { "format": "nonEmpty", "description": "The ink's name (`PANTONE 185 C`); a tint of it is the transform `tint`." },
                        "fallback": { "type": "kdm.Color", "description": "The RGB, CMYK, grey or Lab colour that stands for the ink where it is not available." }
                    })),
                    "index": base(json!({ "index": { "kind": "integer", "minimum": 1, "maximum": 255, "description": "A colour of a drawing's 255-colour index (ACI)." } })),
                    "byLayer": alone("byLayer", "The colour of the object's layer; written alone."),
                    "byBlock": alone("byBlock", "The colour of the block the object is drawn in; written alone.")
                }
            }),
        );
        let mut variants = Map::new();
        for (name, word) in TRANSFORM_WORDS {
            let amount = match ModAmount::of(name) {
                Some(ModAmount::Ratio { min, max }) => Some(json!({ "kind": "number", "unit": "ratio", "minimum": min, "maximum": max })),
                Some(ModAmount::Angle { min, max }) => Some(json!({ "kind": "number", "unit": "deg", "minimum": min, "maximum": max })),
                Some(ModAmount::Direction) => Some(json!({ "kind": "number", "unit": "deg", "minimum": 0, "maximum": 360 })),
                Some(ModAmount::None) | None => None,
            };
            let variant = match amount {
                Some(amount) => json!({ "members": { "amount": amount } }),
                None => json!({}),
            };
            variants.insert(word.into(), variant);
        }
        out.insert(
            "kdm.Color.Mod".into(),
            json!({
                "description": "One colour transform, `{kind, amount}` (`{\"kind\": \"luminanceMultiply\", \"amount\": 0.75}`) or `{kind}` for one without an amount: a ratio as a fraction, `hue` and `hueOffset` in degrees (DR-S2). `hue` takes 0 to 360 with 360 excluded.",
                "tag": "kind",
                "variants": variants
            }),
        );
        out
    }
}

/// [`Color`] as written.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ColorRepr {
    #[serde(skip_serializing_if = "Option::is_none")]
    rgb: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rgb_float: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<SchemeSlot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cmyk: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gray: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lab: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallback: Option<Box<Color>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_layer: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by_block: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alpha: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mods: Vec<ColorMod>,
}

impl From<Color> for ColorRepr {
    fn from(c: Color) -> ColorRepr {
        let mut r = ColorRepr { alpha: c.alpha.filter(|a| *a < 1.0), mods: c.mods, ..ColorRepr::default() };
        let alone = |r: &mut ColorRepr| {
            r.alpha = None;
            r.mods = Vec::new();
        };
        match c.base {
            ColorBase::Rgb(rgb) => r.rgb = Some(rgb),
            ColorBase::RgbFloat(rgb) => r.rgb_float = Some(rgb),
            ColorBase::Theme(slot) => r.theme = Some(slot),
            ColorBase::Preset(name) => r.preset = Some(name),
            ColorBase::System { name, last } => {
                r.system = Some(name);
                r.last = Some(last);
            }
            // A colour the application or the drawing picks is written alone.
            ColorBase::Auto => {
                r.auto = Some(true);
                alone(&mut r);
            }
            ColorBase::ByLayer => {
                r.by_layer = Some(true);
                alone(&mut r);
            }
            ColorBase::ByBlock => {
                r.by_block = Some(true);
                alone(&mut r);
            }
            ColorBase::Cmyk(cmyk) => r.cmyk = Some(cmyk),
            ColorBase::Gray(level) => r.gray = Some(level),
            ColorBase::Lab(lab) => r.lab = Some(lab),
            ColorBase::Spot { name, fallback } => {
                r.spot = Some(name);
                r.fallback = Some(fallback);
            }
            ColorBase::Index(index) => r.index = Some(index),
        }
        r
    }
}

impl TryFrom<ColorRepr> for Color {
    type Error = String;
    fn try_from(r: ColorRepr) -> Result<Color, String> {
        let bases = [
            r.rgb.is_some(),
            r.rgb_float.is_some(),
            r.theme.is_some(),
            r.preset.is_some(),
            r.system.is_some(),
            r.auto.is_some(),
            r.cmyk.is_some(),
            r.gray.is_some(),
            r.lab.is_some(),
            r.spot.is_some(),
            r.index.is_some(),
            r.by_layer.is_some(),
            r.by_block.is_some(),
        ];
        if bases.iter().filter(|b| **b).count() != 1 {
            return Err(
                "a colour has exactly one of `rgb`, `rgbFloat`, `theme`, `preset`, `system` (with `last`), `auto`, `cmyk`, `gray`, `lab`, `spot` (with `fallback`), `index`, `byLayer` or `byBlock`".into(),
            );
        }
        if r.last.is_some() && r.system.is_none() {
            return Err("`last` belongs to a system colour".into());
        }
        if r.fallback.is_some() && r.spot.is_none() {
            return Err("`fallback` belongs to a spot colour".into());
        }
        let written_alone = |word: &str, given: Option<bool>| -> Result<(), String> {
            if given == Some(false) {
                return Err(format!("`{word}` is only ever `true`; leave it out"));
            }
            if r.alpha.is_some() || !r.mods.is_empty() {
                return Err(format!("a `{word}` colour has no `alpha` and no `mods`"));
            }
            Ok(())
        };
        let base = if let Some(rgb) = r.rgb {
            ColorBase::Rgb(rgb)
        } else if let Some(rgb) = r.rgb_float {
            if !rgb.iter().all(|v| v.is_finite()) {
                return Err("`rgbFloat` is [r, g, b], three finite numbers (1 is nominal white)".into());
            }
            ColorBase::RgbFloat(rgb)
        } else if let Some(slot) = r.theme {
            ColorBase::Theme(slot)
        } else if let Some(name) = r.preset {
            ColorBase::Preset(name)
        } else if let Some(name) = r.system {
            let last = r.last.ok_or("a system colour needs `last`")?;
            ColorBase::System { name, last }
        } else if r.auto.is_some() {
            written_alone("auto", r.auto)?;
            ColorBase::Auto
        } else if r.by_layer.is_some() {
            written_alone("byLayer", r.by_layer)?;
            ColorBase::ByLayer
        } else if r.by_block.is_some() {
            written_alone("byBlock", r.by_block)?;
            ColorBase::ByBlock
        } else if let Some(cmyk) = r.cmyk {
            if !cmyk.iter().all(|v| (0.0..=1.0).contains(v)) {
                return Err("each `cmyk` amount is 0 to 1".into());
            }
            ColorBase::Cmyk(cmyk)
        } else if let Some(level) = r.gray {
            if !(0.0..=1.0).contains(&level) {
                return Err("`gray` is a level from 0 (black) to 1 (white)".into());
            }
            ColorBase::Gray(level)
        } else if let Some([l, a, b]) = r.lab {
            if !(0.0..=100.0).contains(&l) || !(-128.0..=127.0).contains(&a) || !(-128.0..=127.0).contains(&b) {
                return Err("`lab` is [lightness 0 to 100, a -128 to 127, b -128 to 127]".into());
            }
            ColorBase::Lab([l, a, b])
        } else if let Some(name) = r.spot {
            if name.trim().is_empty() {
                return Err("a spot colour names its ink".into());
            }
            let fallback = r.fallback.ok_or("a spot colour needs `fallback`, the colour that stands for its ink")?;
            if !matches!(fallback.base, ColorBase::Rgb(_) | ColorBase::Cmyk(_) | ColorBase::Gray(_) | ColorBase::Lab(_)) {
                return Err("a spot colour's `fallback` is an `rgb`, `cmyk`, `gray` or `lab` colour".into());
            }
            ColorBase::Spot { name, fallback }
        } else if let Some(index) = r.index {
            if index == 0 {
                return Err("an `index` colour is 1 to 255".into());
            }
            ColorBase::Index(index)
        } else {
            return Err("a colour has a base".into());
        };
        if r.alpha.is_some_and(|a| !(0.0..=1.0).contains(&a)) {
            return Err("a colour's `alpha` is 0 to 1".into());
        }
        Ok(Color { base, alpha: r.alpha.filter(|a| *a < 1.0), mods: r.mods })
    }
}

/// The value of a named colour, for the names this crate knows (the CSS-like basic colours);
/// `None` for the others.
pub fn preset_rgb(name: &str) -> Option<Rgb> {
    let (r, g, b) = match name {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "maroon" => (128, 0, 0),
        "navy" => (0, 0, 128),
        "olive" => (128, 128, 0),
        "purple" => (128, 0, 128),
        "teal" => (0, 128, 128),
        "orange" => (255, 165, 0),
        "pink" => (255, 192, 203),
        "brown" => (165, 42, 42),
        "gold" => (255, 215, 0),
        "lightGray" => (211, 211, 211),
        "darkGray" => (169, 169, 169),
        _ => return None,
    };
    Some(Rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn same(color: &Color, text: &str) {
        assert_eq!(serde_json::to_string(color).unwrap(), text);
        assert_eq!(&serde_json::from_str::<Color>(text).unwrap(), color);
    }

    #[test]
    fn every_base_has_one_written_form() {
        same(&Color::rgb(Rgb(0x2E, 0x6F, 0xD8)), r##"{"rgb":"#2E6FD8"}"##);
        same(&Color::theme(SchemeSlot::Dark1), r#"{"theme":"dark1"}"#);
        same(&Color::theme(SchemeSlot::FollowedHyperlink).with_alpha(0.5), r#"{"theme":"followedHyperlink","alpha":0.5}"#);
        same(&Color::preset("lightGray"), r#"{"preset":"lightGray"}"#);
        same(&Color::system("windowText", Rgb(0, 0, 0)), r##"{"system":"windowText","last":"#000000"}"##);
        same(&Color::auto(), r#"{"auto":true}"#);
        same(&Color::cmyk(0.0, 0.5, 1.0, 0.0), r#"{"cmyk":[0.0,0.5,1.0,0.0]}"#);
        same(&Color::lab(53.2, 80.1, 67.2), r#"{"lab":[53.2,80.1,67.2]}"#);
        same(&Color::gray(0.5), r#"{"gray":0.5}"#);
        same(&Color::gray(0.0), r#"{"gray":0.0}"#);
        same(
            &Color::spot("PANTONE 185 C", Color::cmyk(0.0, 0.91, 0.76, 0.0)).with(ColorMod::Tint(50_000)),
            r#"{"spot":"PANTONE 185 C","fallback":{"cmyk":[0.0,0.91,0.76,0.0]},"mods":[{"kind":"tint","amount":0.5}]}"#,
        );
        same(&Color::index(1), r#"{"index":1}"#);
        same(&Color::by_layer(), r#"{"byLayer":true}"#);
        same(&Color::by_block(), r#"{"byBlock":true}"#);
    }

    #[test]
    fn a_colour_with_no_base_two_bases_or_a_wrong_value_is_refused() {
        for text in [
            r#"{}"#,
            r##"{"rgb":"#000000","theme":"accent1"}"##,
            r#"{"theme":"dk1"}"#,
            r#"{"theme":"lt1"}"#,
            r#"{"cmyk":[0,0,0,1.5]}"#,
            r#"{"lab":[101,0,0]}"#,
            r#"{"gray":1.5}"#,
            r#"{"gray":-0.1}"#,
            r#"{"spot":"Ink"}"#,
            r#"{"spot":"Ink","fallback":{"theme":"accent1"}}"#,
            r#"{"index":0}"#,
            r#"{"byLayer":false}"#,
            r#"{"byLayer":true,"alpha":0.5}"#,
            r#"{"rgb":[1,2,3]}"#,
            r##"{"rgb":"#000000","colour":1}"##,
            r##"{"rgb":"#000000","mods":[{"kind":"luminanceMultiply","amount":75000}]}"##,
            r##"{"rgb":"#000000","mods":[["lumMod",0.75]]}"##,
            r##"{"rgb":"#000000","mods":[{"kind":"lumMod","amount":0.75}]}"##,
        ] {
            assert!(serde_json::from_str::<Color>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_float_colour_keeps_its_values_outside_0_to_1() {
        same(&Color::rgb_float(0.25, 0.5, 1.0), r#"{"rgbFloat":[0.25,0.5,1.0]}"#);
        // High dynamic range: above 1 and below 0 are kept as written, with no 8-bit rounding.
        same(&Color::rgb_float(4.5, -0.25, 0.123456789), r#"{"rgbFloat":[4.5,-0.25,0.123456789]}"#);
        same(
            &Color::rgb_float(2.0, 1.0, 0.0).with_alpha(0.5).with(ColorMod::LumMod(75_000)),
            r#"{"rgbFloat":[2.0,1.0,0.0],"alpha":0.5,"mods":[{"kind":"luminanceMultiply","amount":0.75}]}"#,
        );
        assert_eq!(serde_json::from_str::<Color>(r#"{"rgbFloat":[1,0,-3]}"#).unwrap(), Color::rgb_float(1.0, 0.0, -3.0));
    }

    #[test]
    fn a_float_colour_that_is_not_three_finite_numbers_is_refused() {
        for text in [
            r#"{"rgbFloat":[1,0]}"#,
            r#"{"rgbFloat":[1,0,0,1]}"#,
            r#"{"rgbFloat":[1,"0",0]}"#,
            r#"{"rgbFloat":[1,null,0]}"#,
            r##"{"rgbFloat":"#FF0000"}"##,
            r#"{"rgbFloat":[1e400,0,0]}"#,
            r##"{"rgbFloat":[1,0,0],"rgb":"#FF0000"}"##,
        ] {
            assert!(serde_json::from_str::<Color>(text).is_err(), "{text}");
        }
        // A value built in code that is not finite is written as `null` and not read back.
        let written = serde_json::to_string(&Color::rgb_float(f64::NAN, f64::INFINITY, 0.0)).unwrap();
        assert!(serde_json::from_str::<Color>(&written).is_err(), "{written}");
        let error = Color::try_from(ColorRepr { rgb_float: Some([f64::NAN, 0.0, 0.0]), ..ColorRepr::default() }).unwrap_err();
        assert!(error.contains("`rgbFloat`"), "{error}");
        assert!(Color::try_from(ColorRepr { rgb_float: Some([0.0, f64::NEG_INFINITY, 0.0]), ..ColorRepr::default() }).is_err());
    }

    #[test]
    fn a_float_colour_on_8_bits_is_clamped_then_rounded() {
        assert_eq!(Rgb::from_float([0.0, 1.0, 0.5]), Rgb(0, 255, 128));
        assert_eq!(Rgb::from_float([4.5, -0.25, 1.0001]), Rgb(255, 0, 255));
        assert_eq!(Rgb::from_float([0.2, 0.002, 0.998]), Rgb(51, 1, 254));
        assert_eq!(Rgb::from_float([f64::NAN, f64::INFINITY, f64::NEG_INFINITY]), Rgb(0, 255, 0));
    }

    #[test]
    fn slots_and_transforms_round_trip_by_name() {
        for slot in SchemeSlot::ALL {
            assert_eq!(SchemeSlot::parse(slot.name()), Some(slot));
            assert_eq!(serde_json::to_value(slot).unwrap(), Value::from(slot.name()));
        }
        for (name, word) in TRANSFORM_WORDS {
            let amount = match ModAmount::of(name) {
                Some(ModAmount::None) => None,
                _ => Some(0.5),
            };
            let by_word = ColorMod::parse(word, amount).unwrap();
            assert_eq!((by_word.name(), by_word.word()), (name, word));
            assert_eq!(ColorMod::from_drawingml(name, amount).unwrap(), by_word);
            let written = serde_json::to_value(by_word).unwrap();
            assert_eq!(written.get("kind"), Some(&Value::from(word)), "stored by its word");
            assert_eq!(serde_json::from_value::<ColorMod>(written).unwrap(), by_word);
        }
        assert_eq!(TRANSFORMS.len(), TRANSFORM_WORDS.len());
        assert!(ColorMod::parse("lumMod", Some(0.5)).is_err(), "a DrawingML name is not a stored word");
    }
}
