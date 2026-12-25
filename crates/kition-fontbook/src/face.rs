// Copied from kition-sdk crates/kition-fontbook/src/face.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! One face of a font file: its names, its style, the characters it has, and whether a file may
//! carry it.

use ttf_parser::{GlyphId, Language, OutlineBuilder, PlatformId, Tag, Width, name_id};

/// What a face says of itself, whoever holds its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Traits {
    pub(crate) family: String,
    pub(crate) style: String,
    /// Every name of its family, in every language, in lower case.
    pub(crate) names: Vec<String>,
    pub(crate) weight: u16,
    /// The weights a variable face can be set to.
    pub(crate) weights: Option<(u16, u16)>,
    pub(crate) italic: bool,
    /// Condensed or expanded: drawn only when its family has no face of normal width.
    pub(crate) other_width: bool,
    embeddable: bool,
}

/// A face of the book. It lives as long as the process, and so does its file.
pub struct Face {
    data: &'static [u8],
    index: u32,
    lent: bool,
    /// Its place in the kit's package, for a font read from there.
    place: Option<usize>,
    traits: Traits,
    parsed: ttf_parser::Face<'static>,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let from = if self.lent { "lent" } else { "shipped" };
        write!(f, "Face({} {}, {from})", self.traits.family, self.traits.style)
    }
}

/// Two faces are the same when they are one face of the book.
impl PartialEq for Face {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for Face {}

/// Takes an outline and keeps nothing of it.
struct Skip;

impl OutlineBuilder for Skip {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// A name record as text: Unicode, or an old Macintosh one in plain ASCII.
pub(crate) fn text(name: &ttf_parser::name::Name<'_>) -> Option<String> {
    let text = match name.to_string() {
        Some(text) => text,
        None if name.platform_id == PlatformId::Macintosh && name.name.is_ascii() => String::from_utf8(name.name.to_vec()).ok()?,
        None => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The first name of `ids` the font has, in English when it has one.
fn named(font: &ttf_parser::Face<'_>, ids: [u16; 2]) -> Option<String> {
    ids.into_iter().find_map(|id| {
        let all = || font.names().into_iter().filter(move |name| name.name_id == id);
        all()
            .filter(|name| name.language() == Language::English_UnitedStates)
            .find_map(|name| text(&name))
            .or_else(|| all().find_map(|name| text(&name)))
    })
}

/// The licence in the font lets a file carry the glyphs it uses (`OS/2` fsType: not the restricted
/// licence alone, not "no subsetting", and not bitmap embedding only).
fn may_embed(font: &ttf_parser::Face<'_>) -> bool {
    let kind = font.raw_face().table(Tag::from_bytes(b"OS/2")).and_then(|os2| Some(u16::from_be_bytes([*os2.get(8)?, *os2.get(9)?])));
    kind.is_none_or(|kind| kind & 0x000F != 0x0002 && kind & 0x0300 == 0)
}

impl Traits {
    /// Reads them; `None` when the face has no family name, or no outlines (bitmaps only): text
    /// set in it would draw nothing.
    pub(crate) fn of(font: &ttf_parser::Face<'_>) -> Option<Self> {
        (0..font.number_of_glyphs().min(500)).find(|glyph| font.outline_glyph(GlyphId(*glyph), &mut Skip).is_some())?;
        let mut names: Vec<String> = font
            .names()
            .into_iter()
            .filter(|name| matches!(name.name_id, name_id::FAMILY | name_id::TYPOGRAPHIC_FAMILY))
            .filter_map(|name| Some(text(&name)?.to_lowercase()))
            .collect();
        names.sort();
        names.dedup();
        let axis = font.variation_axes().into_iter().find(|axis| axis.tag == Tag::from_bytes(b"wght"));
        Some(Self {
            family: named(font, [name_id::TYPOGRAPHIC_FAMILY, name_id::FAMILY])?,
            style: named(font, [name_id::TYPOGRAPHIC_SUBFAMILY, name_id::SUBFAMILY]).unwrap_or_else(|| "Regular".into()),
            names,
            weight: font.weight().to_number(),
            weights: axis.map(|axis| (axis.min_value as u16, axis.max_value as u16)),
            italic: font.is_italic(),
            other_width: font.width() != Width::Normal,
            embeddable: may_embed(font),
        })
    }
}

impl Face {
    /// The face at `index` of the font file `data`; `None` when it cannot be read or has no
    /// [`Traits`].
    pub(crate) fn parse(data: &'static [u8], index: u32, lent: bool) -> Option<Self> {
        let parsed = ttf_parser::Face::parse(data, index).ok()?;
        Some(Self { data, index, lent, place: None, traits: Traits::of(&parsed)?, parsed })
    }

    /// The face as the font at `place` of the kit's package.
    pub(crate) fn packaged(self, place: usize) -> Self {
        Self { place: Some(place), ..self }
    }

    pub(crate) fn place(&self) -> Option<usize> {
        self.place
    }

    /// What it says of itself.
    pub(crate) fn traits(&self) -> &Traits {
        &self.traits
    }

    /// The font file the face is in.
    #[must_use]
    pub fn data(&self) -> &'static [u8] {
        self.data
    }

    /// The face's index in its file: 0 unless the file is a collection.
    #[must_use]
    pub fn index(&self) -> u32 {
        self.index
    }

    /// Whether the host lent it, rather than the kit shipping it.
    #[must_use]
    pub fn is_lent(&self) -> bool {
        self.lent
    }

    /// Its family, in English when the font names it so.
    #[must_use]
    pub fn family(&self) -> &str {
        &self.traits.family
    }

    /// Its style as the font names it ("Regular", "Bold Italic").
    #[must_use]
    pub fn style(&self) -> &str {
        &self.traits.style
    }

    /// Whether its family has the name `family`, in any language and any case.
    #[must_use]
    pub fn is_named(&self, family: &str) -> bool {
        self.traits.names.contains(&family.trim().to_lowercase())
    }

    /// Its weight (400 regular, 700 bold); a variable face's own default.
    #[must_use]
    pub fn weight(&self) -> u16 {
        self.traits.weight
    }

    /// The lightest and the heaviest weight a variable face can be set to.
    #[must_use]
    pub fn weights(&self) -> Option<(u16, u16)> {
        self.traits.weights
    }

    #[must_use]
    pub fn is_italic(&self) -> bool {
        self.traits.italic
    }

    /// Whether its licence lets a file (a PDF) carry the glyphs it uses. Text in a face that says
    /// no is drawn as outlines, or in another face.
    #[must_use]
    pub fn embeddable(&self) -> bool {
        self.traits.embeddable
    }

    /// The glyph that draws `c`, if the face has one.
    #[must_use]
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.parsed.glyph_index(c).map(|glyph| glyph.0).filter(|glyph| *glyph != 0)
    }

    /// Whether the face has a glyph for `c`.
    #[must_use]
    pub fn covers(&self, c: char) -> bool {
        self.glyph(c).is_some()
    }

    /// The face as this crate's parser reads it: its metrics, advances and outlines.
    #[must_use]
    pub fn parsed(&self) -> &ttf_parser::Face<'static> {
        &self.parsed
    }

    pub(crate) fn is_other_width(&self) -> bool {
        self.traits.other_width
    }

    /// The weight text of `weight` gets in this face: a variable face goes there.
    pub(crate) fn nearest_weight(&self, weight: u16) -> u16 {
        self.traits.weights.map_or(self.traits.weight, |(lightest, heaviest)| weight.clamp(lightest.min(heaviest), heaviest.max(lightest)))
    }
}
