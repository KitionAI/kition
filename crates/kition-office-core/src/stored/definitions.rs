// Copied from kition-sdk crates/kition-office-core/src/stored/definitions.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The shared types' definitions (`KitModel` M31, `KitDrawing` section 10): what each stored type
//! of this module holds, in the description language a kit's schema uses for its `json`, `map`
//! and mark values, so one validator reads a kit's schema and the shared types alike
//! (`kition_kdm::describe`). `schemas/shared-types.json` publishes them with the KDM's own
//! (`kdm.AssetRef`, `kdm.Color`, `kdm.CommentAnchor`, `kdm.Link`, `kdm.Tick`); the tests check every exact JSON example of
//! this module against its definition and refused values against the rules a definition can
//! state. The types' serde stays the authority for what they read and write.
//!
//! A name of [`kition_kdm::SHARED_TYPES`]-style (`office.Chart`) is a shared type a schema may
//! name; a name with one more segment (`office.Chart.Series`) is a part of one, defined here so
//! the definitions do not repeat it.

use kition_kdm::color::SchemeSlot;
use serde_json::{Map, Value, json};

use super::chart::LabelPos;
use super::effects::RectAlign;
use super::fill::GradientPath;
use super::line::{DashPreset, LineEndSize, PenAlign};
use super::picture::TileFlip;
use super::text::{
    Align, AlignLast, Autofit, FontAlign, JustifyBy, THEME_FONT_COMPLEX_SCRIPT_WORDS, THEME_FONT_EAST_ASIAN_WORDS, THEME_FONT_WORDS, TextDirection,
    Underline, VerticalAlign,
};

/// Every `office.*` shared type and part, by name.
pub fn shared_type_definitions() -> Map<String, Value> {
    let mut out = Map::new();
    let mut put = |name: &str, def: Value| {
        out.insert(name.to_owned(), def);
    };
    fills(&mut put);
    lines(&mut put);
    effects(&mut put);
    theme(&mut put);
    frame_and_geometry(&mut put);
    pictures(&mut put);
    text(&mut put);
    charts(&mut put);
    other(&mut put);
    out
}

// ---------------------------------------------------------------------------------------------
// Helpers: one member each.

fn described(mut def: Value, description: &str) -> Value {
    if let Some(map) = def.as_object_mut() {
        map.insert("description".into(), Value::from(description));
    }
    def
}

fn optional(mut def: Value) -> Value {
    if let Some(map) = def.as_object_mut() {
        map.insert("optional".into(), Value::Bool(true));
    }
    def
}

fn defaulting(mut def: Value, default: Value) -> Value {
    if let Some(map) = def.as_object_mut() {
        map.insert("default".into(), default);
    }
    def
}

fn typed(name: &str) -> Value {
    json!({ "type": name })
}

fn string() -> Value {
    json!({ "kind": "string" })
}

fn boolean() -> Value {
    json!({ "kind": "boolean" })
}

fn number() -> Value {
    json!({ "kind": "number" })
}

fn unit(unit: &str) -> Value {
    json!({ "kind": "number", "unit": unit })
}

/// A ratio from `minimum` to `maximum`.
fn ratio(minimum: f64, maximum: f64) -> Value {
    json!({ "kind": "number", "unit": "ratio", "minimum": minimum, "maximum": maximum })
}

fn whole(minimum: u64, maximum: u64) -> Value {
    json!({ "kind": "integer", "minimum": minimum, "maximum": maximum })
}

/// A `u32`.
fn count() -> Value {
    whole(0, u64::from(u32::MAX))
}

/// A `usize`: a whole number from 0, within ±2^53.
fn index() -> Value {
    json!({ "kind": "integer", "minimum": 0 })
}

fn words(words: &[&str]) -> Value {
    json!({ "values": words })
}

fn array_of(item: Value) -> Value {
    json!({ "items": item })
}

fn object(members: Value) -> Value {
    json!({ "members": members })
}

fn flag(default: bool, description: &str) -> Value {
    described(defaulting(boolean(), Value::Bool(default)), description)
}

/// An optional string.
fn text_member(description: &str) -> Value {
    described(optional(string()), description)
}

/// The stored words of an enum, from its `ALL` and `name`.
macro_rules! names {
    ($ty:ty) => {
        <$ty>::ALL.iter().map(|value| value.name()).collect::<Vec<&str>>()
    };
}

fn slots() -> Vec<&'static str> {
    SchemeSlot::ALL.iter().map(|slot| slot.name()).collect()
}

/// Four sides by name, fractions of a box, each 0 when left out (`stored::ratio_sides`).
fn sides(description: &str) -> Value {
    let side = || defaulting(unit("ratio"), json!(0));
    described(object(json!({ "left": side(), "top": side(), "right": side(), "bottom": side() })), description)
}

// ---------------------------------------------------------------------------------------------

fn fill_variants(skip: &[&str]) -> Map<String, Value> {
    let all = [
        ("none", json!({ "members": { "none": described(json!({ "const": true }), "No paint.") } })),
        ("color", json!({ "members": { "color": described(typed("kdm.Color"), "One colour.") } })),
        ("gradient", json!({ "members": { "gradient": typed("office.Gradient") } })),
        ("picture", json!({ "members": { "picture": typed("office.Picture") } })),
        ("pattern", json!({ "members": { "pattern": typed("office.Fill.Pattern") } })),
        ("group", json!({ "members": { "group": described(json!({ "const": true }), "The group's fill.") } })),
        ("background", json!({ "members": { "background": described(json!({ "const": true }), "The slide's or page's background.") } })),
    ];
    all.into_iter().filter(|(name, _)| !skip.contains(name)).map(|(name, def)| (name.to_owned(), def)).collect()
}

fn fills(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Fill",
        json!({
            "description": "A paint, told apart by the one member that names its shape (section 10.2).",
            "variants": fill_variants(&[])
        }),
    );
    put(
        "office.Fill.Other",
        json!({
            "description": "A fill other than one colour, where `color` holds the one colour beside it (a run's, a series' `fill`).",
            "variants": fill_variants(&["color"])
        }),
    );
    put(
        "office.Fill.Pattern",
        object(json!({
            "preset": described(words(&crate::drawingml::pattern_preset_words()), "The pattern (`percent50`, `darkDownwardDiagonal`; `percent12` and `percent6` are a spreadsheet's 12.5% and 6.25% grey)."),
            "fg": described(typed("kdm.Color"), "The foreground colour."),
            "bg": described(typed("kdm.Color"), "The background colour."),
        })),
    );
    put(
        "office.Gradient",
        object(json!({
            "stops": described(array_of(object(json!({
                "position": described(unit("ratio"), "Where the stop is along the gradient."),
                "color": typed("kdm.Color"),
            }))), "The colour stops, in order."),
            "angle": described(defaulting(unit("deg"), json!(0)), "The direction of a linear gradient."),
            "path": described(optional(words(&names!(GradientPath))), "A path gradient's shape; left out: linear."),
            "focus": defaulting(sides("A path gradient's focus rectangle: its insets from the box's sides."), json!({ "left": 0.5, "top": 0.5, "right": 0.5, "bottom": 0.5 })),
            "scaled": flag(false, "A linear gradient scales with the shape."),
            "tileRect": optional(sides("The tile rectangle: its insets from the box's sides; a negative one grows it past that side.")),
            "rotateWithShape": flag(true, "The gradient turns with the shape."),
        })),
    );
}

fn line_members() -> Map<String, Value> {
    let end = || optional(typed("office.Stroke.End"));
    let members = json!({
        "width": described(optional(unit("pt")), "The stroke width."),
        "dash": described(optional(typed("office.Stroke.Dash")), "The dash pattern."),
        "cap": optional(words(&["flat", "round", "square"])),
        "join": optional(words(&["round", "bevel", "miter"])),
        "compound": optional(words(&["single", "double", "thickThin", "thinThick", "triple"])),
        "head": described(end(), "The line end at the start."),
        "tail": described(end(), "The line end at the end."),
        "penAlign": described(optional(words(&names!(PenAlign))), "Where the pen sits on the outline: centred on it or inside it."),
        "miterLimit": optional(number()),
    });
    members.as_object().cloned().unwrap_or_default()
}

fn line_variants() -> Value {
    json!({
        "none": { "members": { "none": described(json!({ "const": true }), "No stroke.") } },
        "color": { "members": { "color": described(typed("kdm.Color"), "One colour.") } },
        "fill": { "members": { "fill": described(typed("office.Stroke.Fill"), "A paint other than one colour.") } },
        "*": {}
    })
}

fn lines(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Stroke",
        json!({
            "description": "A stroke (section 10.3): at most one of `none`, `color` and `fill`, and the pen. Every member is optional; one left out is inherited.",
            "members": line_members(),
            "variants": line_variants()
        }),
    );
    let mut pen = line_members();
    pen.remove("width");
    put(
        "office.Stroke.Pen",
        json!({
            "description": "A line without `width`: a chart series' pen, whose width is the series' `lineWidth`.",
            "members": pen,
            "variants": line_variants()
        }),
    );
    put(
        "office.Stroke.Fill",
        json!({ "description": "A stroke's paint other than none or one colour.", "variants": fill_variants(&["none", "color"]) }),
    );
    put(
        "office.Stroke.Dash",
        json!({
            "description": "A preset dash, or custom `{dash, space}` segments in multiples of the line width.",
            "oneOf": [
                words(&names!(DashPreset)),
                array_of(object(json!({ "dash": described(number(), "The dash's length."), "space": described(number(), "The space after it.") })))
            ]
        }),
    );
    let size = || defaulting(words(&names!(LineEndSize)), json!("medium"));
    put(
        "office.Stroke.End",
        object(json!({
            "kind": words(&["none", "triangle", "stealth", "diamond", "oval", "arrow"]),
            "width": described(size(), "The end's width, relative to the line."),
            "length": described(size(), "The end's length, relative to the line."),
        })),
    );
}

fn effects(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Effects",
        described(
            object(json!({
                "shadow": described(optional(typed("office.Shadow")), "The outer shadow."),
                "innerShadow": described(optional(typed("office.Shadow")), "The inner shadow."),
                "glow": optional(typed("office.Glow")),
                "softEdge": described(optional(unit("pt")), "The soft edge's radius."),
                "reflection": optional(typed("office.Reflection")),
                "bevel": described(optional(string()), "A bevel preset name."),
                "raw3d": described(optional(string()), "3-D settings as read, written back unchanged."),
            })),
            "A shape's effects (section 10.4); `{}` clears inherited ones.",
        ),
    );
    let align = |default: Option<&str>| match default {
        Some(word) => described(defaulting(words(&names!(RectAlign)), json!(word)), "The point it is scaled and skewed from."),
        None => described(optional(words(&names!(RectAlign))), "The point it is scaled and skewed from; left out: the format's default."),
    };
    put(
        "office.Shadow",
        object(json!({
            "color": described(typed("kdm.Color"), "The shadow's colour and opacity."),
            "blur": described(unit("pt"), "The blur radius."),
            "distance": described(unit("pt"), "How far the shadow is cast."),
            "angle": described(unit("deg"), "The direction, clockwise from right (90 is down)."),
            "scaleX": described(defaulting(unit("ratio"), json!(1)), "Horizontal scale."),
            "scaleY": described(defaulting(unit("ratio"), json!(1)), "Vertical scale."),
            "skewX": described(defaulting(unit("deg"), json!(0)), "Horizontal skew."),
            "skewY": described(defaulting(unit("deg"), json!(0)), "Vertical skew."),
            "align": align(None),
            "rotateWithShape": flag(true, "The shadow turns with the shape."),
        })),
    );
    put(
        "office.Glow",
        object(json!({
            "color": typed("kdm.Color"),
            "size": described(unit("pt"), "The glow's radius."),
        })),
    );
    put(
        "office.Reflection",
        object(json!({
            "blur": described(defaulting(unit("pt"), json!(0)), "The blur radius."),
            "startOpacity": described(defaulting(unit("ratio"), json!(1)), "The opacity where the fade starts."),
            "startPosition": described(defaulting(unit("ratio"), json!(0)), "Where the fade starts, a fraction of the height."),
            "endOpacity": described(defaulting(unit("ratio"), json!(0)), "The opacity where the fade ends."),
            "endPosition": described(defaulting(unit("ratio"), json!(1)), "Where the fade ends, a fraction of the height."),
            "distance": described(defaulting(unit("pt"), json!(0)), "The gap between the shape and its reflection."),
            "scaleX": described(defaulting(unit("ratio"), json!(1)), "Horizontal scale."),
            "scaleY": described(defaulting(unit("ratio"), json!(-1)), "Vertical scale (-1 is a full-height mirror image)."),
            "angle": described(defaulting(unit("deg"), json!(90)), "The offset direction."),
            "fadeAngle": described(defaulting(unit("deg"), json!(90)), "The direction the fade runs in."),
            "skewX": described(defaulting(unit("deg"), json!(0)), "Horizontal skew."),
            "skewY": described(defaulting(unit("deg"), json!(0)), "Vertical skew."),
            "align": align(Some("bottomLeft")),
            "rotateWithShape": flag(false, "The reflection turns with the shape."),
        })),
    );
}

fn theme(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Theme",
        described(
            object(json!({
                "name": described(defaulting(string(), json!("")), "The theme's name."),
                "colors": described(optional(typed("office.Theme.ColorScheme")), "The twelve theme colours; left out: Kition's default colours."),
                "fonts": described(optional(typed("office.Theme.FontScheme")), "The heading and body fonts."),
                "format": described(optional(typed("office.Theme.FormatScheme")), "The style matrix."),
                "rawExtra": text_member("Theme XML the members above do not hold, written back unchanged."),
            })),
            "A document's theme (section 10.5.1).",
        ),
    );
    let mut scheme = Map::new();
    scheme.insert("name".into(), described(defaulting(string(), json!("")), "The colour scheme's name."));
    for slot in SchemeSlot::SCHEME {
        scheme.insert(slot.name().into(), described(optional(typed("kdm.Color")), "Left out when read: Kition's default colour for the slot."));
    }
    put(
        "office.Theme.ColorScheme",
        described(
            json!({ "members": scheme }),
            "The twelve colours of a theme, each a colour kept as written (`{\"rgb\":\"#2E6FD8\"}`, a system colour `{\"system\":\"windowText\",\"last\":\"#000000\"}`); all twelve are written.",
        ),
    );
    put(
        "office.Theme.FontScheme",
        object(json!({
            "name": defaulting(string(), json!("")),
            "major": described(optional(typed("office.Theme.FontSet")), "The heading fonts."),
            "minor": described(optional(typed("office.Theme.FontSet")), "The body fonts."),
        })),
    );
    put(
        "office.Theme.FontSet",
        object(json!({
            "latin": defaulting(string(), json!("")),
            "eastAsian": described(defaulting(string(), json!("")), "The East Asian font family."),
            "complexScript": described(defaulting(string(), json!("")), "The complex script font family."),
            "scripts": described(optional(array_of(object(json!({
                "script": described(string(), "An ISO 15924 tag (`Arab`)."),
                "fontFamily": string(),
            })))), "Font families by script."),
        })),
    );
    put(
        "office.Theme.FormatScheme",
        described(
            object(json!({
                "name": defaulting(string(), json!("")),
                "fills": optional(array_of(typed("office.Fill"))),
                "strokes": optional(array_of(typed("office.Stroke"))),
                "effects": optional(array_of(typed("office.Effects"))),
                "backgroundFills": described(optional(array_of(typed("office.Fill"))), "The background fills (style index 1001 to 1003)."),
            })),
            "The style matrix: subtle, moderate and intense entries, painted in the slot `placeholder`.",
        ),
    );
    let mut map = Map::new();
    for slot in SchemeSlot::ALL {
        if matches!(slot, SchemeSlot::Dark1 | SchemeSlot::Light1 | SchemeSlot::Dark2 | SchemeSlot::Light2 | SchemeSlot::Placeholder) {
            continue;
        }
        map.insert(slot.name().into(), optional(words(&slots())));
    }
    put(
        "office.ColorMap",
        described(
            json!({ "members": map }),
            "Which scheme colour each mapped slot stands for, as the entries that differ from the default map (section 10.5.2).",
        ),
    );
    put(
        "office.ShapeStyle",
        described(
            object(json!({
                "strokeRef": typed("office.ShapeStyle.Ref"),
                "fillRef": typed("office.ShapeStyle.Ref"),
                "effectRef": typed("office.ShapeStyle.Ref"),
                "fontRef": typed("office.ShapeStyle.FontRef"),
            })),
            "A shape's references into its theme (section 10.5.3).",
        ),
    );
    put(
        "office.ShapeStyle.Ref",
        object(json!({
            "index": described(count(), "The style matrix entry: 0 for none, 1 to 3, or 1001 to 1003 for background fills."),
            "color": described(typed("kdm.Color"), "The colour the entry is painted in (its slot `placeholder`)."),
        })),
    );
    put(
        "office.ShapeStyle.FontRef",
        object(json!({
            "index": described(words(&["major", "minor", "none"]), "The theme font."),
            "color": optional(typed("kdm.Color")),
        })),
    );
}

fn frame_and_geometry(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Frame",
        described(
            object(json!({
                "x": defaulting(unit("pt"), json!(0)),
                "y": defaulting(unit("pt"), json!(0)),
                "width": defaulting(unit("pt"), json!(0)),
                "height": defaulting(unit("pt"), json!(0)),
                "rotation": described(defaulting(unit("deg"), json!(0)), "The rotation about the centre, clockwise."),
                "flipH": flag(false, "Mirrored left to right."),
                "flipV": flag(false, "Mirrored top to bottom."),
            })),
            "A shape's frame (section 10.6.1).",
        ),
    );
    put(
        "office.Geometry",
        json!({
            "description": "A shape's outline: a preset or custom paths, told apart by their member (section 10.6.2).",
            "variants": {
                "preset": object(json!({
                    "preset": described(string(), "A DrawingML preset shape name."),
                    "adjust": described(defaulting(json!({ "members": { "*": number() } }), json!({})), "Guide values by guide name, whole numbers in the guide's own units (DrawingML `a:gd` `val`): 100000 for the whole, so 20000 for 20 %, and 60000 for a degree."),
                })),
                "paths": object(json!({
                    "paths": array_of(typed("office.Geometry.Path")),
                    "source": text_member("The file's `a:custGeom`, written back while `paths` are what it evaluates to."),
                }))
            }
        }),
    );
    put(
        "office.Geometry.Path",
        object(json!({
            "width": described(defaulting(number(), json!(0)), "The width of the path's coordinate space."),
            "height": described(defaulting(number(), json!(0)), "The height of the path's coordinate space."),
            "d": described(defaulting(string(), json!("")), "SVG path data (`M`, `L`, `C`, `Q`, `Z`, absolute)."),
            "filled": flag(false, "The path is filled."),
            "stroked": flag(false, "The path is stroked."),
            "shade": described(optional(words(&["lighten", "lightenLess", "darken", "darkenLess"])), "How a filled path shades the fill."),
        })),
    );
}

fn pictures(put: &mut impl FnMut(&str, Value)) {
    put("office.Crop", sides("The fractions of the picture cut off each side, by name; a negative value pads."));
    put(
        "office.Picture.Adjust",
        described(
            object(json!({
                "brightness": described(defaulting(number(), json!(0)), "-1 to 1."),
                "contrast": described(defaulting(number(), json!(0)), "-1 to 1."),
                "saturation": described(optional(number()), "0 to 4; 1 keeps the colours."),
                "grayscale": flag(false, "Grey scale."),
                "biLevel": described(optional(number()), "Black and white at this luminance threshold, 0 to 1."),
                "duotone": described(optional(object(json!({ "dark": typed("kdm.Color"), "light": typed("kdm.Color") }))), "Recoloured between a dark and a light colour."),
                "clearColor": described(optional(typed("kdm.Color")), "The colour made transparent."),
                "sharpen": described(defaulting(number(), json!(0)), "Soften (negative) or sharpen, -1 to 1."),
                "opacity": described(defaulting(unit("ratio"), json!(1)), "The picture's opacity."),
            })),
            "A picture's corrections (section 10.7); every member at its default leaves the picture as it is.",
        ),
    );
    put(
        "office.Picture",
        described(
            object(json!({
                "media": described(string(), "The picture, by the kit's media id."),
                "crop": defaulting(typed("office.Crop"), json!({})),
                "mode": described(optional(typed("office.Picture.Mode")), "Stretched or tiled; left out: stretched over the whole box."),
                "adjust": optional(typed("office.Picture.Adjust")),
                "rotateWithShape": flag(true, "The picture turns with the shape."),
                "ext": text_member("The fill's extensions as read, written back unchanged."),
                "extRels": described(optional(array_of(typed("office.Picture.KeptRel"))), "The relationships the kept extensions name."),
            })),
            "A picture fill (section 10.7).",
        ),
    );
    put(
        "office.Picture.Mode",
        json!({
            "tag": "kind",
            "variants": {
                "stretch": object(json!({ "fillRect": defaulting(sides("Insets of the stretched picture."), json!({})) })),
                "tile": object(json!({
                    "offsetX": described(defaulting(unit("pt"), json!(0)), "Horizontal offset."),
                    "offsetY": described(defaulting(unit("pt"), json!(0)), "Vertical offset."),
                    "scaleX": described(defaulting(unit("ratio"), json!(1)), "Horizontal scale."),
                    "scaleY": described(defaulting(unit("ratio"), json!(1)), "Vertical scale."),
                    "flip": described(defaulting(words(&names!(TileFlip)), json!("none")), "Tiles mirrored left to right, top to bottom, or both."),
                    "align": defaulting(words(&names!(RectAlign)), json!("topLeft")),
                }))
            }
        }),
    );
    put(
        "office.Picture.KeptRel",
        described(
            object(json!({
                "id": described(string(), "The relationship id (`rId3`)."),
                "relationshipType": described(string(), "The relationship type URI."),
                "media": described(string(), "The target, by the kit's media id."),
                "rels": described(optional(array_of(typed("office.Picture.KeptRel"))), "The target's own relationships."),
            })),
            "A relationship that kept XML names.",
        ),
    );
}

fn run_props_members() -> Value {
    let theme_font = |values: &[&str], description: &str| described(optional(words(values)), description);
    json!({
        "fontFamily": text_member("The Latin font family; a theme font is `themeFont`."),
        "fontFamilyEastAsian": text_member("The East Asian font family."),
        "fontFamilyComplexScript": text_member("The complex script font family."),
        "themeFont": theme_font(&THEME_FONT_WORDS, "The theme's heading (`major`) or body (`minor`) font, for Latin text, or another script's (`minorEastAsian`: the theme's East Asian body font); not with `fontFamily`."),
        "themeFontEastAsian": theme_font(&THEME_FONT_EAST_ASIAN_WORDS, "The theme font for East Asian text (`major`, `minor`, or another script's, `minorLatin`…); not with `fontFamilyEastAsian`."),
        "themeFontComplexScript": theme_font(&THEME_FONT_COMPLEX_SCRIPT_WORDS, "The theme font for complex script text (`major`, `minor`, or another script's, `minorEastAsian`…); not with `fontFamilyComplexScript`."),
        "fontFamilySymbol": text_member("The symbol font family."),
        "fontSize": described(optional(unit("pt")), "The font size, on the 1/100 point grid."),
        "bold": optional(boolean()),
        "italic": optional(boolean()),
        "underline": described(optional(words(&Underline::WORDS)), "The underline (`none` overrides an inherited one; `words`: words only, not the spaces)."),
        "underlineColor": optional(typed("kdm.Color")),
        "strikethrough": optional(words(&["none", "single", "double"])),
        "baseline": described(optional(unit("ratio")), "Raised or lowered by this fraction of the font size (0.3 superscript, -0.25 subscript)."),
        "caps": optional(words(&["none", "small", "all"])),
        "spacing": described(optional(unit("pt")), "Space between characters."),
        "kerningFrom": described(optional(unit("pt")), "Kerning from this font size up."),
        "stroke": described(optional(typed("office.Stroke")), "The glyphs' outline."),
        "highlight": optional(typed("kdm.Color")),
        "link": optional(typed("office.Hyperlink")),
        "language": text_member("The language, a BCP 47 tag."),
        "effects": described(optional(typed("office.Effects")), "The glyphs' effects; `{}` clears inherited ones."),
        "proofing": described(optional(boolean()), "Spelling and grammar are checked; `false`: not proofed."),
    })
}

fn paint_variants() -> Value {
    json!({
        "color": { "members": { "color": described(typed("kdm.Color"), "One colour.") } },
        "fill": { "members": { "fill": described(typed("office.Fill.Other"), "A paint other than one colour.") } },
        "*": {}
    })
}

fn text(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Run.Marks",
        json!({
            "description": "Run properties (section 10.8), each inherited when left out: at most one of `color` and `fill`.",
            "members": run_props_members(),
            "variants": paint_variants()
        }),
    );
    put(
        "office.Hyperlink",
        json!({
            "description": "A hyperlink's action, tagged by `kind` (section 10.8).",
            "tag": "kind",
            "members": {
                "tooltip": described(defaulting(string(), json!("")), "The tooltip."),
                "highlightClick": flag(false, "Highlighted when clicked."),
            },
            "variants": {
                "url": object(json!({ "url": string() })),
                "slide": object(json!({ "slide": described(string(), "The slide, by its part id, `slide:<id>`.") })),
                "page": object(json!({ "page": described(string(), "A page of this document, by its part id, `page:<id>`.") })),
                "place": object(json!({
                    "sheet": described(string(), "A sheet of this workbook, by its part id, `sheet:<id>`."),
                    "range": text_member("Cells of that sheet (`A1`, `B2:C5`); left out: the sheet itself."),
                })),
                "nextSlide": {},
                "previousSlide": {},
                "firstSlide": {},
                "lastSlide": {},
                "endShow": {},
                "lastViewed": {},
                "customShow": object(json!({ "name": string() })),
                "program": object(json!({ "path": string() })),
                "playMedia": {}
            }
        }),
    );
    let spacing = || optional(typed("office.Paragraph.Spacing"));
    put(
        "office.Paragraph.Props",
        described(
            object(json!({
                "align": described(optional(words(&names!(Align))), "`auto` follows the paragraph's direction."),
                "alignLast": described(optional(words(&names!(AlignLast))), "A justified paragraph's last line; left out: as the direction starts."),
                "justifyBy": described(optional(words(&names!(JustifyBy))), "How a justified paragraph's lines are spread; left out: `space`."),
                "indentLeft": described(optional(unit("pt")), "The paragraph's indent from the left."),
                "indentRight": described(optional(unit("pt")), "The paragraph's indent from the right."),
                "indentFirstLine": described(optional(unit("pt")), "The first line's indent from `indentLeft` (negative: hanging)."),
                "lineSpacing": described(spacing(), "Lines, `{points}` or `{atLeast}`; not `{auto}`."),
                "spaceBefore": described(spacing(), "Lines, `{points}` or `{auto}`; not `{atLeast}`."),
                "spaceAfter": described(spacing(), "Lines, `{points}` or `{auto}`; not `{atLeast}`."),
                "bullet": optional(typed("office.Paragraph.Bullet")),
                "bulletFontFamily": text_member("Left out: the text's."),
                "bulletColor": described(optional(typed("kdm.Color")), "Left out: the text's."),
                "bulletSize": described(optional(unit("ratio")), "A fraction of the text's font size; left out: the text's."),
                "tabs": described(optional(array_of(typed("office.Paragraph.Tab"))), "Tab stops; `[]` clears inherited ones."),
                "defaultTab": described(optional(unit("pt")), "The distance between default stops."),
                "rightToLeft": described(optional(boolean()), "The paragraph runs right to left."),
                "characterAlign": described(optional(words(&names!(FontAlign))), "How characters of different sizes line up on a line."),
                "eastAsianLineBreak": optional(boolean()),
                "latinLineBreak": optional(boolean()),
                "hangingPunctuation": optional(boolean()),
            })),
            "Paragraph properties, each inherited when left out.",
        ),
    );
    put(
        "office.Paragraph",
        json!({
            "description": "A paragraph: its properties as its own members, its level, runs and end mark (section 10.8).",
            "type": "office.Paragraph.Props",
            "members": {
                "level": described(defaulting(whole(0, 255), json!(0)), "The outline level."),
                "runs": described(defaulting(array_of(typed("office.Run")), json!([])), "The runs; always written."),
                "endMarks": described(optional(typed("office.Run.Marks")), "The run properties of the end mark."),
            }
        }),
    );
    put(
        "office.Run",
        json!({
            "description": "A run: its text, its kind (left out for text) and its properties as its own members.",
            "type": "office.Run.Marks",
            "tag": "kind",
            "members": { "text": described(defaulting(string(), json!("")), "The text; always written.") },
            "variants": {
                "*": {},
                "text": {},
                "break": described(json!({}), "A line break; `text` is empty."),
                "field": object(json!({
                    "field": described(string(), "The field's type in words (`slideNumber`, `dateTime`); `text` is its last value."),
                    "format": text_member("A `dateTime` field's Unicode date pattern (`MMMM d, yyyy`); left out: the run language's short date."),
                })),
                "math": object(json!({ "math": described(typed("office.Math"), "The equation; `text` is its linear form.") }))
            }
        }),
    );
    put(
        "office.Paragraph.Spacing",
        json!({
            "description": "A multiple of the line, the number itself (1.25; 1 is single), an exact size `{points}`, for line spacing only a least size `{atLeast}`, or for space before or after only the application's automatic space `{auto: true}`.",
            "oneOf": [
                described(number(), "Lines (1 is single)."),
                {
                    "description": "A size in points: exactly (`points`) or at least (`atLeast`, line spacing only: higher when the line's text needs it).",
                    "variants": {
                        "points": object(json!({ "points": described(unit("pt"), "Exactly this many points.") })),
                        "atLeast": object(json!({ "atLeast": described(unit("pt"), "At least this many points.") })),
                        "auto": object(json!({ "auto": described(json!({ "const": true }), "The application's automatic space.") }))
                    }
                }
            ]
        }),
    );
    put(
        "office.Paragraph.Bullet",
        json!({
            "tag": "kind",
            "variants": {
                "none": {},
                "character": object(json!({ "character": string() })),
                "numbered": object(json!({ "scheme": described(words(&crate::drawingml::NUMBERING_STYLES.map(|(word, _)| word)), "The numbering style (`arabicPeriod`, `upperRomanPeriod`)."), "startAt": defaulting(count(), json!(1)) })),
                "picture": object(json!({ "media": described(string(), "The picture, by the kit's media id.") }))
            }
        }),
    );
    put(
        "office.Paragraph.Tab",
        object(json!({
            "position": unit("pt"),
            "align": defaulting(words(&["left", "center", "right", "decimal"]), json!("left")),
        })),
    );
    put(
        "office.TextBody",
        json!({
            "description": "The text of a shape or a text box (section 10.8). Every frame member is optional: one left out is inherited.",
            "members": {
                "paragraphs": described(defaulting(array_of(typed("office.Paragraph")), json!([])), "The paragraphs; always written."),
                "verticalAlign": described(optional(words(&names!(VerticalAlign))), "Where the text sits up and down in its box."),
                "insets": described(optional(typed("office.Sides")), "The margins inside the box; a side left out is inherited."),
                "wrap": described(optional(boolean()), "Lines wrap at the box's width."),
                "autofit": described(optional(typed("office.TextBody.Autofit")), "How the text and its box fit each other."),
                "warp": described(optional(typed("office.TextBody.Warp")), "A preset text warp."),
                "horizontalCenter": described(optional(boolean()), "The text block is centred left to right in the box."),
                "textDirection": described(optional(words(&names!(TextDirection))), "The way lines run."),
                "rotation": described(optional(unit("deg")), "Turns the text in its box."),
                "upright": optional(boolean()),
                "columns": optional(count()),
                "columnSpacing": optional(unit("pt")),
                "rightToLeftColumns": described(optional(boolean()), "The columns run right to left."),
                "listStyle": optional(typed("office.TextBody.ListStyle")),
                "rawScene3d": text_member("3-D text as read (`a:scene3d`), written back unchanged."),
                "rawText3d": text_member("3-D text as read (`a:sp3d` or `a:flatTx`), written back unchanged."),
            }
        }),
    );
    put(
        "office.TextBody.Autofit",
        json!({
            "description": "How text and its box fit each other: neither changes, the text shrinks to the box, or the box takes the text's size.",
            "tag": "kind",
            "variants": {
                "none": described(json!({}), "Neither changes."),
                "resize": described(json!({}), "The box grows or shrinks to its text."),
                "shrink": described(object(json!({
                    "fontScale": described(defaulting(ratio(Autofit::MIN_FONT_SCALE, 1.0), json!(1)), "The font size scale as last laid out."),
                    "lineSpacingReduction": described(defaulting(ratio(0.0, 1.0), json!(0)), "The line spacing reduction as last laid out."),
                })), "The text shrinks to the box.")
            }
        }),
    );
    put(
        "office.TextBody.Warp",
        object(json!({
            "preset": described(string(), "A DrawingML preset text warp name."),
            "adjust": described(optional(json!({ "members": { "*": number() } })), "Guide values by guide name."),
        })),
    );
    let mut levels = Map::new();
    for level in 1..=9 {
        levels.insert(level.to_string(), optional(typed("office.TextBody.Level")));
    }
    put(
        "office.TextBody.ListStyle",
        object(json!({
            "levels": described(optional(json!({ "members": levels })), "The levels set, by their number `\"1\"` to `\"9\"`."),
            "defaultLevel": optional(typed("office.TextBody.Level")),
        })),
    );
    put(
        "office.TextBody.Level",
        object(json!({
            "paragraph": optional(typed("office.Paragraph.Props")),
            "marks": described(optional(typed("office.Run.Marks")), "The level's run properties."),
        })),
    );
}

const CHART_KINDS: [&str; 9] = ["column", "bar", "line", "lineMarkers", "area", "pie", "doughnut", "scatter", "radar"];

fn charts(put: &mut impl FnMut(&str, Value)) {
    let label_positions = names!(LabelPos);
    let stroke = || optional(typed("office.Stroke"));
    let fill = || optional(typed("office.Fill"));
    let chart_text = || optional(typed("office.Chart.Text"));
    let grouping = || words(&crate::chart::Grouping::ALL.map(|g| g.name()));
    let mut members = json!({
                "kind": described(defaulting(typed("office.Chart.Kind"), json!("column")), "The chart's type; always written."),
                "grouping": described(defaulting(grouping(), json!("clustered")), "How a column, bar, line or area chart's series stand: side by side, stacked, or stacked to 100%."),
                "title": text_member("The title's text."),
                "categories": described(defaulting(array_of(string()), json!([])), "The categories of a chart with inline data; always written."),
                "series": described(defaulting(array_of(typed("office.Chart.Series")), json!([])), "The series, in order; always written."),
                "legend": described(optional(words(&["top", "bottom", "left", "right", "topRight"])), "Where the legend is; left out: no legend."),
                "labels": described(optional(typed("office.Chart.DataLabels")), "The data labels: whether they show the value, where they sit, their look."),
                "titleFormat": optional(typed("office.Chart.ElementFormat")),
                "legendFormat": optional(typed("office.Chart.ElementFormat")),
                "legendDeleted": described(optional(array_of(index())), "Legend entries deleted, by index."),
                "axes": described(optional(array_of(typed("office.Chart.Axis"))), "Every axis, in full; left out: the type's automatic axes."),
                "style": described(optional(count()), "The chart style, 1 to 48: the file format's own catalogue of styles, kept as its number."),
                "palette": text_member("The colour palette (`colorful1`)."),
                "varyColors": flag(false, "Each point of a one-series chart takes its own colour."),
    });
    let more = json!({
                "gapWidth": described(optional(unit("ratio")), "The gap between bars, a fraction of a bar's width."),
                "overlap": described(optional(unit("ratio")), "Bar overlap, a fraction of a bar's width."),
                "holeSize": described(optional(unit("ratio")), "A doughnut's hole."),
                "firstSliceAngle": described(defaulting(unit("deg"), json!(0)), "Where a pie starts."),
                "bubbleScale": optional(unit("ratio")),
                "scatterStyle": described(optional(words(&super::chart::SCATTER_STYLES)), "A scatter chart's lines and markers."),
                "radarStyle": described(optional(words(&super::chart::RADAR_STYLES)), "A radar chart's look."),
                "ofPie": described(optional(words(&super::chart::OF_PIE)), "A pie of a pie or a bar of a pie."),
                "secondPieSize": optional(unit("ratio")),
                "splitType": described(optional(words(&super::chart::SPLIT_TYPES.map(|(word, _)| word))), "How a pie of a pie splits its points."),
                "splitPosition": described(optional(number()), "Where it splits them."),
                "blanksAs": described(optional(words(&super::chart::BLANKS_AS)), "How missing points are drawn."),
                "threeD": flag(false, "Drawn in 3-D."),
                "view3D": optional(typed("office.Chart.View3D")),
                "categoryFormat": text_member("The number format of numeric categories."),
                "text": described(chart_text(), "Every text's defaults; a described chart gives them as `office.Chart.TextMarks`."),
                "chartArea": optional(typed("office.Chart.Area")),
                "plotArea": optional(typed("office.Chart.Area")),
                "roundedCorners": flag(false, "The chart area has rounded corners."),
                "colorScheme": described(optional(typed("office.Theme.ColorScheme")), "The colours a theme override gives the chart."),
                "dropLines": stroke(),
                "highLowLines": stroke(),
                "seriesLines": stroke(),
                "upDownBars": optional(typed("office.Chart.UpDownBars")),
                "dataTable": optional(typed("office.Chart.DataTable")),
                "source": described(optional(typed("office.Chart.CellRef")), "The range a chart made from cells came from."),
                "byRows": flag(false, "Its series are the source's rows."),
                "kept": described(optional(typed("office.Chart.Kept")), "The chart part as read; an editor or an agent never reads it."),
    });
    if let (Some(members), Some(more)) = (members.as_object_mut(), more.as_object()) {
        members.extend(more.clone());
    }
    put("office.Chart", json!({ "description": "A chart (section 10.9): its data inline or as references into a workbook.", "members": members }));
    put(
        "office.Chart.Kind",
        json!({
            "description": "A KitDrawing DR15 chart type, or `{\"other\": element}` for a type that is kept as read.",
            "oneOf": [words(&CHART_KINDS), object(json!({ "other": described(string(), "The chart element's name.") }))]
        }),
    );
    put(
        "office.Chart.CellRef",
        described(object(json!({ "ref": described(string(), "A formula naming cells (`Sheet1!$B$2:$B$5`).") })), "A reference into a workbook."),
    );
    put(
        "office.Chart.Numbers",
        json!({
            "description": "Inline numbers, `null` a missing point, or a reference into a workbook.",
            "oneOf": [array_of(json!({ "kind": "number", "nullable": true })), typed("office.Chart.CellRef")]
        }),
    );
    put(
        "office.Chart.Text",
        json!({
            "description": "A chart text's run properties, its rotation and the way its lines run.",
            "type": "office.Run.Marks",
            "members": { "rotation": optional(unit("deg")), "textDirection": described(optional(words(&names!(super::text::TextDirection))), "The way lines run; left out: horizontal.") }
        }),
    );
    // The chart as `drawing.describe` gives it and `drawing.insert` and `drawing.chart` take it:
    // the members a chart is written in, never the stored chart's further members.
    put(
        "office.Chart.Described",
        described(
            object(json!({
                "kind": described(defaulting(typed("office.Chart.Kind"), json!("column")), "The chart's type."),
                "grouping": described(defaulting(grouping(), json!("clustered")), "How a column, bar, line or area chart's series stand."),
                "title": text_member("The title's text; left out: none."),
                "categories": described(defaulting(array_of(string()), json!([])), "The categories, in order; a scatter chart's are its X values, numbers written as texts (`\"2.5\"`), one per value, shared by its series, on its horizontal value axis."),
                "series": described(defaulting(array_of(typed("office.Chart.Described.Series")), json!([])), "The series, in order."),
                "legend": described(optional(words(&["top", "bottom", "left", "right", "topRight"])), "Where the legend is; left out: no legend."),
                "labels": described(optional(typed("office.Chart.Described.Labels")), "The data labels."),
                "axes": described(optional(array_of(typed("office.Chart.Described.Axis"))), "The category (or X) axis, id 1, the value axis, id 2, and with a `secondary` series the secondary value axis on the right, id 4 (there in the same call that makes a series secondary)."),
                "text": described(optional(typed("office.Chart.TextMarks")), "All of its text."),
            })),
            "A chart as `drawing.describe` gives it and `drawing.insert` (`chart`) and `drawing.chart` take it; stored as `office.Chart`.",
        ),
    );
    put(
        "office.Chart.Described.Labels",
        described(
            object(json!({
                "value": flag(false, "The labels show the value."),
                "position": optional(words(&crate::chart::LABEL_POSITIONS)),
                "numberFormat": text_member("A format code (`#,##0`, `0.0%`); left out: as the values are formatted."),
            })),
            "A described chart's data labels.",
        ),
    );
    put(
        "office.Chart.Described.Series",
        described(
            object(json!({
                "name": described(defaulting(string(), json!("")), "The series' name."),
                "values": described(defaulting(array_of(json!({ "kind": "number", "nullable": true })), json!([])), "One value per category, `null` a missing point."),
                "color": optional(typed("kdm.Color")),
                "kind": described(optional(typed("office.Chart.Kind")), "Its own type in a combination chart."),
                "grouping": described(optional(grouping()), "With its own `kind`: how it stacks."),
                "lineWidth": optional(unit("pt")),
                "marker": optional(words(&crate::chart::MARKERS)),
                "smooth": flag(false, "A line chart's line is smoothed."),
                "trendline": optional(object(json!({
                    "kind": words(&crate::chart::TRENDLINES),
                    "order": described(optional(count()), "A polynomial's order."),
                    "period": described(optional(count()), "A moving average's period."),
                    "forward": optional(number()),
                    "backward": optional(number()),
                }))),
                "errorBars": optional(object(json!({
                    "kind": words(&crate::chart::ERROR_BAR_WORDS.map(|(word, _)| word)),
                    "value": optional(number()),
                }))),
                "secondary": flag(false, "Drawn against the secondary value axis on the right, axis 4 of `axes`, which the chart has as soon as one series is secondary."),
                "points": described(
                    optional(array_of(object(json!({ "index": index(), "fill": object(json!({ "color": typed("kdm.Color") })) })))),
                    "Points with a colour of their own, by index from 0.",
                ),
            })),
            "A described chart's series.",
        ),
    );
    put(
        "office.Chart.Described.Axis",
        described(
            object(json!({
                "id": described(count(), "1 the category (or a scatter chart's X) axis, 2 the value axis, 4 the secondary value axis (with a `secondary` series)"),
                "kind": optional(words(&["category", "value", "date", "series"])),
                "position": optional(words(&["bottom", "left", "right", "top"])),
                "hidden": flag(false, "The axis is hidden."),
                "min": optional(number()),
                "max": optional(number()),
                "major": optional(number()),
                "numberFormat": optional(string()),
                "majorGridlines": described(optional(typed("office.Stroke")), "`{}` the chart's own line; left out or null: none."),
                "title": optional(string()),
            })),
            "A described chart's axis, by its `id`.",
        ),
    );
    put(
        "office.Chart.TextMarks",
        described(
            object(json!({
                "fontSize": described(optional(unit("pt")), "1 to 400; left out: the kit's own for a new chart."),
                "color": optional(typed("kdm.Color")),
                "fontFamily": text_member("The Latin font family."),
                "bold": optional(boolean()),
            })),
            "A described chart's `text`: the run marks all of its text takes (axes, legend, data labels; the title larger), stored as `office.Chart.Text`.",
        ),
    );
    put(
        "office.Chart.Layout",
        described(
            object(json!({
                "inner": flag(false, "The layout is the plot area's inner box."),
                "x": optional(unit("ratio")),
                "y": optional(unit("ratio")),
                "width": optional(unit("ratio")),
                "height": optional(unit("ratio")),
                "xEdge": flag(false, "`x` is the left edge, not a factor."),
                "yEdge": flag(false, "`y` is the top edge, not a factor."),
            })),
            "A manual layout, in fractions of the chart's size.",
        ),
    );
    put(
        "office.Chart.ElementFormat",
        object(json!({
            "text": chart_text(),
            "fill": fill(),
            "stroke": stroke(),
            "effects": optional(typed("office.Effects")),
            "layout": optional(typed("office.Chart.Layout")),
            "overlay": flag(false, "The element overlays the plot area."),
        })),
    );
    put(
        "office.Chart.Area",
        object(json!({
            "fill": fill(),
            "stroke": stroke(),
            "effects": optional(typed("office.Effects")),
            "layout": optional(typed("office.Chart.Layout")),
        })),
    );
    put(
        "office.Chart.LabelFormat",
        object(json!({
            "category": flag(false, "The labels show the category."),
            "series": flag(false, "The labels show the series name."),
            "percent": flag(false, "The labels show the percentage."),
            "bubbleSize": flag(false, "The labels show the bubble size."),
            "legendKey": flag(false, "The labels show the legend key."),
            "numberFormat": optional(string()),
            "separator": optional(string()),
            "text": chart_text(),
            "fill": fill(),
            "stroke": stroke(),
            "layout": optional(typed("office.Chart.Layout")),
            "deleted": described(optional(array_of(index())), "Labels deleted, by point index."),
            "points": described(optional(array_of(typed("office.Chart.PointLabels"))), "Labels of single points."),
        })),
    );
    put(
        "office.Chart.DataLabels",
        json!({
            "type": "office.Chart.LabelFormat",
            "members": { "value": flag(false, "The labels show the value."), "position": optional(words(&label_positions)) }
        }),
    );
    put("office.Chart.PointLabels", json!({ "type": "office.Chart.DataLabels", "members": { "index": index() } }));
    put(
        "office.Chart.Trendline",
        object(json!({
            "kind": described(defaulting(words(&crate::chart::TRENDLINES), json!("")), "The trendline's type."),
            "order": optional(count()),
            "period": optional(count()),
            "forward": optional(number()),
            "backward": optional(number()),
            "intercept": optional(number()),
            "name": optional(string()),
            "stroke": stroke(),
        })),
    );
    put(
        "office.Chart.ErrorBars",
        object(json!({
            "kind": described(defaulting(words(&crate::chart::ERROR_BAR_WORDS.map(|(word, _)| word)), json!("")), "The amount's type."),
            "value": described(optional(number()), "The amount: a value, a ratio of each value for `percentage` (0.05 is 5%), or a number of standard deviations."),
            "direction": described(defaulting(words(&["both", "plus", "minus"]), json!("both")), "Which way the bars reach from a point."),
            "noEndCap": flag(false, "The bars have no end caps."),
            "stroke": stroke(),
            "plus": described(optional(typed("office.Chart.Numbers")), "Custom amounts above."),
            "minus": described(optional(typed("office.Chart.Numbers")), "Custom amounts below."),
        })),
    );
    let marker_members = || {
        json!({
            "marker": described(optional(words(&crate::chart::MARKERS)), "The marker symbol."),
            "markerSize": optional(unit("pt")),
            "markerFill": fill(),
            "markerStroke": stroke(),
            "markerEffects": optional(typed("office.Effects")),
        })
    };
    let mut point = object(json!({
        "index": defaulting(index(), json!(0)),
        "fill": fill(),
        "stroke": stroke(),
        "effects": optional(typed("office.Effects")),
        "explosion": optional(unit("ratio")),
        "invertIfNegative": optional(boolean()),
    }));
    if let (Some(members), Some(more)) = (point.get_mut("members").and_then(Value::as_object_mut), marker_members().as_object()) {
        members.extend(more.clone());
    }
    put("office.Chart.DataPoint", described(point, "A point with its own look."));
    let mut series = json!({
        "name": described(defaulting(json!({ "oneOf": [string(), typed("office.Chart.CellRef")] }), json!("")), "The series' name; always written."),
        "values": described(defaulting(typed("office.Chart.Numbers"), json!([])), "One value per category; always written."),
        "categories": described(optional(typed("office.Chart.CellRef")), "A reference to the series' categories."),
        "xValues": described(optional(typed("office.Chart.Numbers")), "A scatter or bubble series' X values."),
        "sizes": described(optional(typed("office.Chart.Numbers")), "A bubble series' sizes."),
        "kind": described(optional(typed("office.Chart.Kind")), "Its own type in a combination."),
        "grouping": described(optional(grouping()), "Its own type's grouping, with `kind` only; left out: clustered."),
        "lineWidth": described(optional(unit("pt")), "Its line's or outline's width."),
        "stroke": described(optional(typed("office.Stroke.Pen")), "The rest of its pen."),
        "smooth": flag(false, "The line is smoothed."),
        "trendline": optional(typed("office.Chart.Trendline")),
        "moreTrendlines": optional(array_of(typed("office.Chart.Trendline"))),
        "errorBars": optional(typed("office.Chart.ErrorBars")),
        "xErrorBars": optional(typed("office.Chart.ErrorBars")),
        "moreErrorBars": optional(array_of(typed("office.Chart.ErrorBars"))),
        "moreXErrorBars": optional(array_of(typed("office.Chart.ErrorBars"))),
        "secondary": flag(false, "On the secondary value axis."),
        "axes": described(optional(array_of(count())), "The axes it is plotted against, by id."),
        "index": described(optional(count()), "Its place in the automatic colour sequence."),
        "effects": optional(typed("office.Effects")),
        "labels": optional(typed("office.Chart.DataLabels")),
        "points": optional(array_of(typed("office.Chart.DataPoint"))),
        "explosion": described(defaulting(unit("ratio"), json!(0)), "Pie slices pulled out, a fraction of the radius."),
        "invertIfNegative": flag(false, "A negative bar is drawn inverted."),
        "numberFormat": optional(string()),
        "totals": described(optional(array_of(index())), "A waterfall's total points."),
    });
    if let (Some(members), Some(more)) = (series.as_object_mut(), marker_members().as_object()) {
        members.extend(more.clone());
    }
    put(
        "office.Chart.Series",
        json!({
            "description": "A series: its data, its paint (at most one of `color` and `fill`) and its look.",
            "members": series,
            "variants": paint_variants()
        }),
    );
    let tick = || optional(words(&["none", "in", "out", "cross"]));
    put(
        "office.Chart.Axis",
        object(json!({
            "id": described(
                defaulting(count(), json!(0)),
                "On a new chart 1 is the category axis, 2 the value axis"
            ),
            "kind": defaulting(words(&["category", "value", "date", "series"]), json!("category")),
            "position": defaulting(words(&["bottom", "left", "right", "top"]), json!("bottom")),
            "hidden": flag(false, "The axis is hidden."),
            "reversed": flag(false, "The axis runs from its maximum."),
            "min": optional(number()),
            "max": optional(number()),
            "major": optional(number()),
            "minor": optional(number()),
            "logBase": optional(number()),
            "numberFormat": optional(string()),
            "majorTick": tick(),
            "minorTick": tick(),
            "labelPosition": optional(words(&["nextTo", "low", "high", "none"])),
            "stroke": stroke(),
            "majorGridlines": stroke(),
            "minorGridlines": stroke(),
            "text": chart_text(),
            "title": optional(string()),
            "titleFormat": optional(typed("office.Chart.ElementFormat")),
            "crossAxis": described(defaulting(count(), json!(0)), "The id of the axis it crosses."),
            "crosses": optional(words(&["autoZero", "min", "max"])),
            "crossesAt": optional(number()),
            "crossBetween": optional(words(&["between", "midCategory"])),
            "labelSkip": optional(count()),
            "labelOffset": optional(unit("ratio")),
        })),
    );
    put(
        "office.Chart.UpDownBars",
        object(json!({
            "gapWidth": optional(unit("ratio")),
            "up": fill(),
            "down": fill(),
            "upStroke": stroke(),
            "downStroke": stroke(),
        })),
    );
    put(
        "office.Chart.DataTable",
        object(json!({
            "horizontal": flag(false, "Horizontal borders."),
            "vertical": flag(false, "Vertical borders."),
            "border": flag(false, "An outer border."),
            "keys": flag(false, "Legend keys."),
            "stroke": stroke(),
            "text": chart_text(),
        })),
    );
    put(
        "office.Chart.View3D",
        object(json!({
            "rotationX": defaulting(unit("deg"), json!(0)),
            "rotationY": defaulting(unit("deg"), json!(0)),
            "depth": described(optional(unit("ratio")), "The depth, a fraction of the width."),
        })),
    );
    put(
        "office.Chart.Kept",
        object(json!({
            "xml": text_member("The chart part as read."),
            "rels": described(optional(array_of(typed("office.Picture.KeptRel"))), "The parts it names."),
        })),
    );
}

fn other(put: &mut impl FnMut(&str, Value)) {
    put(
        "office.Sides",
        described(
            object(json!({
                "left": optional(unit("pt")),
                "top": optional(unit("pt")),
                "right": optional(unit("pt")),
                "bottom": optional(unit("pt")),
            })),
            "Four sides by name (insets, margins, padding), in points; a side left out is inherited.",
        ),
    );
    // A table as a drawing object (`crate::table::TableSpec`): what `drawing.describe` answers and
    // `drawing.insert {kind: "table"}` takes.
    put(
        "office.Table",
        described(
            object(json!({
                "cells": described(array_of(array_of(string())), "The cells' texts, one list per row; every row has as many."),
                "widths": described(optional(array_of(unit("pt"))), "One width per column; left out on insert: the frame's width shared out."),
                "heights": described(optional(array_of(unit("pt"))), "One height per row; left out on insert: the frame's height shared out."),
                "style": text_member("The table style's name; left out: the kit's default."),
                "headerRow": flag(true, "The first row is styled as a header."),
                "totalRow": flag(false, "The last row is styled as a total."),
                "bandedRows": flag(true, "Rows alternate in shade."),
                "bandedColumns": flag(false, "Columns alternate in shade."),
                "firstColumn": flag(false, "The first column is emphasized."),
                "lastColumn": flag(false, "The last column is emphasized."),
                "fills": described(optional(array_of(object(json!({
                    "cell": described(object(json!({ "row": index(), "column": index() })), "The cell by `row` and `column`, from 0."),
                    "fill": typed("office.Fill"),
                })))), "Cells' own fills."),
                "textSize": described(optional(unit("pt")), "The size of every cell's text, 1 to 400; left out: the kit's own size for a new table."),
            })),
            "A table as a drawing object (`kind: \"table\"`): its cells, sizes, style and options.",
        ),
    );
    let date = || described(optional(string()), "ISO 8601 UTC; left out when not known.");
    put(
        "office.DocProps",
        described(
            object(json!({
                "title": defaulting(string(), json!("")),
                "subject": defaulting(string(), json!("")),
                "author": defaulting(string(), json!("")),
                "keywords": defaulting(string(), json!("")),
                "description": defaulting(string(), json!("")),
                "category": defaulting(string(), json!("")),
                "company": defaulting(string(), json!("")),
                "lastModifiedBy": defaulting(string(), json!("")),
                "created": date(),
                "modified": date(),
                "revision": defaulting(count(), json!(0)),
                "custom": described(optional(json!({ "members": { "*": { "oneOf": [string(), number(), boolean(), object(json!({ "date": described(string(), "ISO 8601 UTC.") }))] } } })), "Custom properties by name."),
            })),
            "A document's properties (KitCommon CM-P1).",
        ),
    );
    put(
        "office.InkStroke",
        described(
            object(json!({
                "tool": defaulting(words(&["pen", "pencil", "highlighter"]), json!("pen")),
                "color": described(optional(typed("kdm.Color")), "Left out: the stroke has no colour of its own."),
                "width": defaulting(unit("pt"), json!(0)),
                "points": described(defaulting(array_of(json!({ "tuple": [unit("pt"), unit("pt"), unit("ratio")] })), json!([])), "`[x, y, pressure]`, in the kit's coordinates: a point is the one value stored as a tuple."),
            })),
            "One ink stroke (section 7).",
        ),
    );
    let arg = || array_of(typed("office.Math.Node"));
    let arg_default = || defaulting(arg(), json!([]));
    let char_member = || json!({ "format": "char" });
    put(
        "office.Math",
        described(
            object(json!({
                "nodes": defaulting(arg(), json!([])),
                "omml": described(defaulting(string(), json!("")), "The source `m:oMath`, written back unchanged."),
                "align": described(defaulting(words(&["centerAsGroup", "center", "left", "right"]), json!("centerAsGroup")), "How a display equation is aligned: centred as a group, or each line centred, left or right."),
                "linear": flag(false, "Shown as its linear form."),
            })),
            "An equation (section 9): its nodes, tagged by `kind`.",
        ),
    );
    let flagged = |default: bool| defaulting(boolean(), Value::Bool(default));
    put(
        "office.Math.Node",
        json!({
            "tag": "kind",
            "variants": {
                "run": object(json!({
                    "text": string(),
                    "sty": optional(words(&["plain", "bold", "italic", "boldItalic"])),
                    "scr": defaulting(words(&["roman", "script", "fraktur", "doubleStruck", "sansSerif", "monospace"]), json!("roman")),
                    "nor": flagged(false),
                    "lit": flagged(false),
                    "fontSize": optional(unit("pt")),
                    "color": optional(typed("kdm.Color")),
                    "fontFamily": optional(string()),
                    "brk": optional(whole(0, 255)),
                })),
                "frac": object(json!({ "form": defaulting(words(&["bar", "skewed", "linear", "noBar"]), json!("bar")), "numerator": arg(), "denominator": arg() })),
                "script": object(json!({ "form": words(&["sup", "sub", "subSup", "pre"]), "base": arg(), "sub": arg_default(), "sup": arg_default() })),
                "rad": object(json!({ "deg": arg_default(), "degHide": flagged(false), "e": arg() })),
                "nary": object(json!({
                    "character": char_member(),
                    "limLoc": optional(words(&["undOvr", "subSup"])),
                    "grow": flagged(false),
                    "subHide": flagged(false),
                    "supHide": flagged(false),
                    "sub": arg_default(),
                    "sup": arg_default(),
                    "e": arg(),
                })),
                "delim": object(json!({
                    "beg": optional(char_member()),
                    "end": optional(char_member()),
                    "sep": optional(char_member()),
                    "grow": flagged(true),
                    "shpMatch": flagged(false),
                    "elems": array_of(arg()),
                })),
                "func": object(json!({ "name": arg(), "e": arg() })),
                "lim": object(json!({ "upper": boolean(), "e": arg(), "lim": arg() })),
                "acc": object(json!({ "character": char_member(), "e": arg() })),
                "bar": object(json!({ "top": boolean(), "e": arg() })),
                "borderBox": object(json!({
                    "hide": defaulting(
                        object(json!({ "top": boolean(), "bottom": boolean(), "left": boolean(), "right": boolean() })),
                        json!({ "top": false, "bottom": false, "left": false, "right": false })
                    ),
                    "strikethrough": defaulting(
                        object(json!({ "horizontal": boolean(), "vertical": boolean(), "diagonalUp": boolean(), "diagonalDown": boolean() })),
                        json!({ "horizontal": false, "vertical": false, "diagonalUp": false, "diagonalDown": false })
                    ),
                    "e": arg(),
                })),
                "boxed": object(json!({ "e": arg() })),
                "groupChr": object(json!({ "character": char_member(), "top": boolean(), "e": arg() })),
                "eqArr": object(json!({ "rows": array_of(arg()) })),
                "matrix": object(json!({ "rows": array_of(array_of(arg())), "columnAlign": defaulting(array_of(words(&["center", "left", "right"])), json!([])) })),
                "phant": object(json!({ "show": flagged(true), "zeroWid": flagged(false), "zeroAsc": flagged(false), "zeroDesc": flagged(false), "e": arg() }))
            }
        }),
    );
}
