// Copied from kition-sdk crates/kition-office-core/src/stored/theme.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T5: themes, colour maps, and a shape's references into its theme.

use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::effects::Effects;
use super::fill::Fill;
use super::line::Line;
use kition_kdm::color::{Color, Rgb, SchemeSlot};

/// A theme: its colours, fonts and format scheme.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Theme {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub colors: ColorScheme,
    pub fonts: FontScheme,
    #[serde(skip_serializing_if = "FormatScheme::is_empty")]
    pub format: FormatScheme,
    /// Theme XML the members above do not hold (object defaults, extra colour lists,
    /// extensions), kept as read and written back unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_extra: Option<String>,
}

/// The twelve colours of a theme, by slot, each a [`Color`] kept as written: `{"rgb":"#2E6FD8"}`,
/// a system colour with the value it had when the file was saved
/// (`{"system":"windowText","last":"#000000"}`), a CMYK or Lab colour, with its opacity and
/// transforms. All twelve are written; one left out when read takes the default scheme's colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ColorScheme {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub dark1: Color,
    pub light1: Color,
    pub dark2: Color,
    pub light2: Color,
    pub accent1: Color,
    pub accent2: Color,
    pub accent3: Color,
    pub accent4: Color,
    pub accent5: Color,
    pub accent6: Color,
    pub hyperlink: Color,
    pub followed_hyperlink: Color,
}

impl Default for ColorScheme {
    /// Kition's own default colours.
    fn default() -> Self {
        ColorScheme {
            name: String::new(),
            dark1: Color::rgb(Rgb(0x00, 0x00, 0x00)),
            light1: Color::rgb(Rgb(0xFF, 0xFF, 0xFF)),
            dark2: Color::rgb(Rgb(0x1E, 0x2B, 0x3C)),
            light2: Color::rgb(Rgb(0xED, 0xEB, 0xE7)),
            accent1: Color::rgb(Rgb(0x2E, 0x6F, 0xD8)),
            accent2: Color::rgb(Rgb(0xF2, 0x6B, 0x1D)),
            accent3: Color::rgb(Rgb(0x2E, 0xA3, 0x6F)),
            accent4: Color::rgb(Rgb(0x8A, 0x5C, 0xD8)),
            accent5: Color::rgb(Rgb(0xD8, 0x3F, 0x6B)),
            accent6: Color::rgb(Rgb(0xE3, 0xB2, 0x1C)),
            hyperlink: Color::rgb(Rgb(0x2E, 0x6F, 0xD8)),
            followed_hyperlink: Color::rgb(Rgb(0x7A, 0x5B, 0xA6)),
        }
    }
}

impl ColorScheme {
    /// The colour stored in one of the twelve scheme slots; `None` for the mapped slots
    /// (`background1`, `text1`…) and `placeholder`, which [`ColorScheme::resolve`] resolves.
    pub fn get(&self, slot: SchemeSlot) -> Option<&Color> {
        Some(match slot {
            SchemeSlot::Dark1 => &self.dark1,
            SchemeSlot::Light1 => &self.light1,
            SchemeSlot::Dark2 => &self.dark2,
            SchemeSlot::Light2 => &self.light2,
            SchemeSlot::Accent1 => &self.accent1,
            SchemeSlot::Accent2 => &self.accent2,
            SchemeSlot::Accent3 => &self.accent3,
            SchemeSlot::Accent4 => &self.accent4,
            SchemeSlot::Accent5 => &self.accent5,
            SchemeSlot::Accent6 => &self.accent6,
            SchemeSlot::Hyperlink => &self.hyperlink,
            SchemeSlot::FollowedHyperlink => &self.followed_hyperlink,
            SchemeSlot::Background1 | SchemeSlot::Text1 | SchemeSlot::Background2 | SchemeSlot::Text2 | SchemeSlot::Placeholder => return None,
        })
    }
    /// The sRGB one of the twelve scheme slots shows as ([`crate::display::shown_rgb`]); `None`
    /// for the mapped slots, `placeholder`, and a colour with no value of its own here (`auto`, a
    /// drawing index, a theme slot: a scheme colour does not refer to the scheme).
    pub fn rgb(&self, slot: SchemeSlot) -> Option<Rgb> {
        crate::display::shown_rgb(self.get(slot)?, &|_| None)
    }
    /// Sets one of the twelve scheme slots; the others are ignored.
    pub fn set(&mut self, slot: SchemeSlot, c: Color) {
        let field = match slot {
            SchemeSlot::Dark1 => &mut self.dark1,
            SchemeSlot::Light1 => &mut self.light1,
            SchemeSlot::Dark2 => &mut self.dark2,
            SchemeSlot::Light2 => &mut self.light2,
            SchemeSlot::Accent1 => &mut self.accent1,
            SchemeSlot::Accent2 => &mut self.accent2,
            SchemeSlot::Accent3 => &mut self.accent3,
            SchemeSlot::Accent4 => &mut self.accent4,
            SchemeSlot::Accent5 => &mut self.accent5,
            SchemeSlot::Accent6 => &mut self.accent6,
            SchemeSlot::Hyperlink => &mut self.hyperlink,
            SchemeSlot::FollowedHyperlink => &mut self.followed_hyperlink,
            SchemeSlot::Background1 | SchemeSlot::Text1 | SchemeSlot::Background2 | SchemeSlot::Text2 | SchemeSlot::Placeholder => return,
        };
        *field = c;
    }
    /// The sRGB a slot stands for under `map`; the slot `placeholder` is the colour
    /// `placeholder` (the colour a theme style is applied with), accent 1 without one. A slot whose
    /// colour has no sRGB of its own ([`ColorScheme::rgb`]) shows as the default scheme's colour.
    pub fn resolve(&self, slot: SchemeSlot, map: &ColorMap, placeholder: Option<Rgb>) -> Rgb {
        let slot = match slot {
            SchemeSlot::Placeholder => match placeholder {
                Some(c) => return c,
                None => SchemeSlot::Accent1,
            },
            other => map.map(other),
        };
        self.rgb(slot).or_else(|| ColorScheme::default().rgb(slot)).unwrap_or_default()
    }
}

/// The colour map (`p:clrMap`, `w:clrSchemeMapping`): which scheme colour each mapped slot and
/// each scheme slot stands for. Written as the entries that differ from the default map
/// (`background1` → `light1`, `text1` → `dark1`, `background2` → `light2`, `text2` → `dark2`,
/// every other slot itself): `{"background1":"dark1","text1":"light1"}` for a dark background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorMap {
    pub background1: SchemeSlot,
    pub text1: SchemeSlot,
    pub background2: SchemeSlot,
    pub text2: SchemeSlot,
    pub accent1: SchemeSlot,
    pub accent2: SchemeSlot,
    pub accent3: SchemeSlot,
    pub accent4: SchemeSlot,
    pub accent5: SchemeSlot,
    pub accent6: SchemeSlot,
    pub hyperlink: SchemeSlot,
    pub followed_hyperlink: SchemeSlot,
}

impl Default for ColorMap {
    fn default() -> Self {
        ColorMap {
            background1: SchemeSlot::Light1,
            text1: SchemeSlot::Dark1,
            background2: SchemeSlot::Light2,
            text2: SchemeSlot::Dark2,
            accent1: SchemeSlot::Accent1,
            accent2: SchemeSlot::Accent2,
            accent3: SchemeSlot::Accent3,
            accent4: SchemeSlot::Accent4,
            accent5: SchemeSlot::Accent5,
            accent6: SchemeSlot::Accent6,
            hyperlink: SchemeSlot::Hyperlink,
            followed_hyperlink: SchemeSlot::FollowedHyperlink,
        }
    }
}

impl ColorMap {
    /// The map's entries: the slot mapped, and what it maps to.
    pub fn entries(&self) -> [(SchemeSlot, SchemeSlot); 12] {
        [
            (SchemeSlot::Background1, self.background1),
            (SchemeSlot::Text1, self.text1),
            (SchemeSlot::Background2, self.background2),
            (SchemeSlot::Text2, self.text2),
            (SchemeSlot::Accent1, self.accent1),
            (SchemeSlot::Accent2, self.accent2),
            (SchemeSlot::Accent3, self.accent3),
            (SchemeSlot::Accent4, self.accent4),
            (SchemeSlot::Accent5, self.accent5),
            (SchemeSlot::Accent6, self.accent6),
            (SchemeSlot::Hyperlink, self.hyperlink),
            (SchemeSlot::FollowedHyperlink, self.followed_hyperlink),
        ]
    }

    fn entry_mut(&mut self, slot: SchemeSlot) -> Option<&mut SchemeSlot> {
        Some(match slot {
            SchemeSlot::Background1 => &mut self.background1,
            SchemeSlot::Text1 => &mut self.text1,
            SchemeSlot::Background2 => &mut self.background2,
            SchemeSlot::Text2 => &mut self.text2,
            SchemeSlot::Accent1 => &mut self.accent1,
            SchemeSlot::Accent2 => &mut self.accent2,
            SchemeSlot::Accent3 => &mut self.accent3,
            SchemeSlot::Accent4 => &mut self.accent4,
            SchemeSlot::Accent5 => &mut self.accent5,
            SchemeSlot::Accent6 => &mut self.accent6,
            SchemeSlot::Hyperlink => &mut self.hyperlink,
            SchemeSlot::FollowedHyperlink => &mut self.followed_hyperlink,
            SchemeSlot::Dark1 | SchemeSlot::Light1 | SchemeSlot::Dark2 | SchemeSlot::Light2 | SchemeSlot::Placeholder => return None,
        })
    }

    /// The scheme slot `slot` stands for (`dark1` … `followedHyperlink`, and `placeholder` as itself).
    pub fn map(&self, slot: SchemeSlot) -> SchemeSlot {
        self.entries().into_iter().find(|(from, _)| *from == slot).map_or(slot, |(_, to)| to)
    }

    /// Whether it is the default map.
    pub fn is_default(&self) -> bool {
        *self == ColorMap::default()
    }
}

impl Serialize for ColorMap {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let default = ColorMap::default().entries();
        let changed: Vec<(SchemeSlot, SchemeSlot)> = self.entries().into_iter().zip(default).filter(|(e, d)| e != d).map(|(e, _)| e).collect();
        let mut map = s.serialize_map(Some(changed.len()))?;
        for (from, to) in changed {
            map.serialize_entry(from.name(), &to)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ColorMap {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let entries = BTreeMap::<String, SchemeSlot>::deserialize(d)?;
        let mut map = ColorMap::default();
        for (key, to) in entries {
            let entry = SchemeSlot::parse(&key).and_then(|from| map.entry_mut(from));
            let Some(entry) = entry else { return Err(D::Error::custom(format!("`{key}` is not a slot a colour map maps"))) };
            *entry = to;
        }
        Ok(map)
    }
}

/// A theme's fonts: for headings (`major`) and body text (`minor`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FontScheme {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub major: FontSet,
    pub minor: FontSet,
}

/// One set of theme fonts: Latin, East Asian, complex script, and per-script fonts, in the
/// theme's order. Empty names are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FontSet {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub latin: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub east_asian: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub complex_script: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ScriptFont>,
}

impl FontSet {
    /// The font family the theme gives `script` (`"Arab"`), if any.
    pub fn script(&self, script: &str) -> Option<&str> {
        self.scripts.iter().find(|f| f.script.eq_ignore_ascii_case(script) && !f.font_family.is_empty()).map(|f| f.font_family.as_str())
    }
}

/// A theme font for one script (an ISO 15924 tag such as `Arab`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFont {
    pub script: String,
    pub font_family: String,
}

/// The theme's style matrix: three fills, lines and effects (subtle, moderate, intense; style
/// index 1 to 3) and three background fills (index 1001 to 1003).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FormatScheme {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<Fill>,
    #[serde(rename = "strokes", skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Line>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effects>,
    #[serde(rename = "backgroundFills", skip_serializing_if = "Vec::is_empty")]
    pub bg_fills: Vec<Fill>,
}

impl FormatScheme {
    pub fn is_empty(&self) -> bool {
        *self == FormatScheme::default()
    }
}

/// A shape's references into its theme's style matrix and fonts (`p:style`, `wps:style`,
/// `xdr:style`): which fill, line and effect to use, in which colour, and the theme font and
/// colour of its text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeStyle {
    #[serde(rename = "strokeRef")]
    pub line_ref: StyleRef,
    pub fill_ref: StyleRef,
    pub effect_ref: StyleRef,
    pub font_ref: FontRef,
}

/// An entry of the style matrix (`idx`: 0 none, 1 to 3, or 1001 to 1003 for background fills)
/// applied with `color` as its `placeholder` colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleRef {
    #[serde(rename = "index")]
    pub idx: u32,
    pub color: Color,
}

/// The theme font of a shape's text and, when given, its colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontRef {
    #[serde(rename = "index")]
    pub idx: FontCollection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

/// Which theme fonts (`ST_FontCollectionIndex`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontCollection {
    Major,
    #[default]
    Minor,
    None,
}
