// Copied from kition-sdk crates/kition-office-core/src/stored/picture.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T8: pictures (crop, corrections, picture fills).

use serde::{Deserialize, Serialize};

use kition_kdm::color::Color;

use super::{is_false, is_one, is_true, is_zero, yes};

/// What is cut off a picture: left, top, right, bottom, as fractions of its size. A negative
/// value pads that side.
pub type Crop = [f64; 4];

/// No crop.
pub const NO_CROP: Crop = [0.0; 4];

fn is_no_crop(c: &Crop) -> bool {
    *c == NO_CROP
}

/// A picture's corrections and colour (brightness, contrast, recolouring) and its opacity.
/// Every member at its default (left out) leaves the picture as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PictureAdjust {
    /// -1 to 1.
    #[serde(skip_serializing_if = "is_zero")]
    pub brightness: f64,
    /// -1 to 1.
    #[serde(skip_serializing_if = "is_zero")]
    pub contrast: f64,
    /// 0 to 4 (1 keeps the colours).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    #[serde(skip_serializing_if = "is_false")]
    pub grayscale: bool,
    /// Black and white at this luminance threshold (0 to 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bi_level: Option<f64>,
    /// Recoloured between a dark and a light colour: `[dark, light]`, written `{dark, light}`.
    #[serde(skip_serializing_if = "Option::is_none", with = "duotone")]
    pub duotone: Option<[Color; 2]>,
    /// The colour made transparent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear_color: Option<Color>,
    /// -1 (soften) to 1 (sharpen).
    #[serde(skip_serializing_if = "is_zero")]
    pub sharpen: f64,
    /// The picture's opacity, 0 to 1.
    #[serde(skip_serializing_if = "is_one")]
    pub opacity: f64,
}

impl Default for PictureAdjust {
    fn default() -> Self {
        PictureAdjust {
            brightness: 0.0,
            contrast: 0.0,
            saturation: None,
            grayscale: false,
            bi_level: None,
            duotone: None,
            clear_color: None,
            sharpen: 0.0,
            opacity: 1.0,
        }
    }
}

impl PictureAdjust {
    /// Whether the picture is drawn as it is.
    pub fn is_identity(&self) -> bool {
        *self == PictureAdjust::default()
    }
}

/// How a picture fills its box. Tagged by `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PictureMode {
    /// Stretched into the box less `fillRect` (insets left, top, right, bottom as fractions of
    /// the box; left out, the whole box).
    Stretch {
        #[serde(rename = "fillRect", default, skip_serializing_if = "is_no_crop", with = "super::ratio_sides")]
        fill_rect: [f64; 4],
    },
    /// Tiled: offset `tx`, `ty` points, scaled `sx`, `sy`, mirrored by `flip`, the first tile at
    /// `align`.
    Tile {
        #[serde(rename = "offsetX", default, skip_serializing_if = "is_zero")]
        tx: f64,
        #[serde(rename = "offsetY", default, skip_serializing_if = "is_zero")]
        ty: f64,
        #[serde(rename = "scaleX", default = "super::one", skip_serializing_if = "is_one")]
        sx: f64,
        #[serde(rename = "scaleY", default = "super::one", skip_serializing_if = "is_one")]
        sy: f64,
        #[serde(default, skip_serializing_if = "TileFlip::is_none")]
        flip: TileFlip,
        #[serde(default, skip_serializing_if = "is_top_left")]
        align: super::effects::RectAlign,
    },
}

impl Default for PictureMode {
    fn default() -> Self {
        PictureMode::Stretch { fill_rect: NO_CROP }
    }
}

impl PictureMode {
    fn is_default(&self) -> bool {
        *self == PictureMode::default()
    }
}

fn is_top_left(a: &super::effects::RectAlign) -> bool {
    *a == super::effects::RectAlign::TopLeft
}

/// How tiles are mirrored: not, left to right (`horizontal`), top to bottom (`vertical`), or
/// both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TileFlip {
    #[default]
    None,
    Horizontal,
    Vertical,
    Both,
}

impl TileFlip {
    pub const ALL: [TileFlip; 4] = [TileFlip::None, TileFlip::Horizontal, TileFlip::Vertical, TileFlip::Both];

    fn is_none(&self) -> bool {
        *self == TileFlip::None
    }

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            TileFlip::None => "none",
            TileFlip::Horizontal => "horizontal",
            TileFlip::Vertical => "vertical",
            TileFlip::Both => "both",
        }
    }

    /// Its DrawingML name (`ST_TileFlipMode`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            TileFlip::None => "none",
            TileFlip::Horizontal => "x",
            TileFlip::Vertical => "y",
            TileFlip::Both => "xy",
        }
    }

    /// The mirroring a DrawingML `flip` names.
    pub fn from_ooxml(name: &str) -> Option<TileFlip> {
        TileFlip::ALL.into_iter().find(|f| f.ooxml() == name)
    }
}

/// A picture as a fill: the image, its crop, how it fills the box, and its corrections.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureFill {
    /// The image, by the kit's own id for its media (the key of its media table, which holds the
    /// image's asset reference, `kition_kdm::asset::AssetRef`).
    pub media: String,
    #[serde(default, skip_serializing_if = "is_no_crop", with = "super::ratio_sides")]
    pub crop: Crop,
    #[serde(default, skip_serializing_if = "PictureMode::is_default")]
    pub mode: PictureMode,
    #[serde(default, skip_serializing_if = "PictureAdjust::is_identity")]
    pub adjust: PictureAdjust,
    /// Whether the picture turns with the shape (default true).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub rotate_with_shape: bool,
    /// The picture's extensions as read (DrawingML `a:blip/a:extLst`: an SVG original beside the
    /// raster `media`, artistic effects), written back unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    /// The parts `ext` names, by the ids it uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ext_rels: Vec<KeptRel>,
}

impl PictureFill {
    /// The picture `media` stretched over the box, uncropped and uncorrected.
    pub fn new(media: &str) -> PictureFill {
        PictureFill {
            media: media.into(),
            crop: NO_CROP,
            mode: PictureMode::default(),
            adjust: PictureAdjust::default(),
            rotate_with_shape: true,
            ext: None,
            ext_rels: Vec::new(),
        }
    }
}

/// A relationship that kept XML (a picture's `a:extLst`: an SVG original beside its raster copy)
/// names, with the part it targets, so the XML can be written back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptRel {
    /// The id the kept XML uses for it (`rId3`).
    pub id: String,
    /// The full relationship type URI, written `relationshipType` (the OOXML `Type` of a relationship).
    #[serde(rename = "relationshipType")]
    pub rel_type: String,
    /// The target part, by the kit's own id for its media.
    pub media: String,
    /// The target part's own relationships, by the ids its bytes use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rels: Vec<KeptRel>,
}

/// A duotone `[dark, light]`, written by name `{dark, light}`, never as a pair.
mod duotone {
    use kition_kdm::color::Color;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Named {
        dark: Color,
        light: Color,
    }

    pub fn serialize<S: Serializer>(duotone: &Option<[Color; 2]>, s: S) -> Result<S::Ok, S::Error> {
        match duotone {
            Some([dark, light]) => Named { dark: dark.clone(), light: light.clone() }.serialize(s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[Color; 2]>, D::Error> {
        use serde::de::Error as _;
        let map = serde_json::Map::<String, serde_json::Value>::deserialize(d)
            .map_err(|_| D::Error::custom("a duotone is {dark, light}, two colours by name, not an array"))?;
        let named: Named = serde_json::from_value(serde_json::Value::Object(map)).map_err(|e| D::Error::custom(format!("duotone: {e}")))?;
        Ok(Some([named.dark, named.light]))
    }
}
