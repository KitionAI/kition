// Copied from kition-sdk crates/kition-office-core/src/display.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What to paint for a drawing object: its geometry as paths in object-local space with
//! resolved paints, and where its text goes. Each kit rasterizes the list with its own renderer
//! and lays the text out with its own text engine; colors from a theme come from the kit through
//! [`Resources`].

use kurbo::{Affine, BezPath, Rect};

use kition_kdm::color::{ColorMod, Rgb};

use crate::model::{Color, ColorBase, CustomPath, DrawingObject, Fill, ObjectKind};
use crate::preset::FillMode;

/// What the kit resolves for the shared code.
pub trait Resources {
    /// A theme slot's color (`accent1`, `tx1`…) in the object's context.
    fn theme_color(&self, slot: &str) -> Option<Rgb>;
    /// The fill an object without its own fill gets (a style's, a theme's), if any; also the
    /// flat paint for a fill the display list does not draw ([`Fill::Other`]).
    fn default_fill(&self, _o: &DrawingObject) -> Option<Rgba> {
        None
    }
    /// The outline an object without its own outline gets, if any: color and width.
    fn default_stroke(&self, _o: &DrawingObject) -> Option<(Rgba, f64)> {
        None
    }
}

/// Straight (not premultiplied) RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

/// One thing to paint, in object-local space (0..width, 0..height); `transform` maps it to the parent.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Fill { path: BezPath, paint: Rgba, even_odd: bool },
    Stroke { path: BezPath, paint: Rgba, width: f64, dash: Vec<f64> },
}

/// An object's paint list.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayList {
    /// Object-local space to the frame's parent space (rotation and flips included).
    pub transform: Affine,
    pub items: Vec<Item>,
    /// Where the text goes, object-local; text itself is not mirrored by flips.
    pub text_rect: Rect,
}

/// A text box has no fill or outline of its own unless it is given one.
pub fn display_list(o: &DrawingObject, res: &dyn Resources) -> DisplayList {
    let g = crate::edit::outline(o);
    let fill = match &o.fill {
        Some(Fill::None) => None,
        Some(Fill::Solid(c)) => resolve(c, res),
        // A gradient is the kit's to paint; its first colour stands in here.
        Some(Fill::Gradient(g)) => g.stops.first().and_then(|s| resolve(&s.color, res)),
        // A picture or pattern is the kit's to paint; `default_fill` may stand in.
        // A pattern's foreground colour stands in.
        Some(Fill::Pattern(p)) => resolve(&p.fg, res),
        Some(Fill::Other(_) | Fill::Background) => res.default_fill(o),
        None if o.kind == ObjectKind::TextBox => None,
        None => res.default_fill(o),
    };
    let stroke = match &o.stroke {
        Some(s) if s.none => None,
        Some(s) => {
            let base = if o.kind == ObjectKind::TextBox { None } else { res.default_stroke(o) };
            let paint = s.color.as_ref().and_then(|c| resolve(c, res)).or(base.map(|b| b.0));
            paint.map(|paint| (paint, s.width.or(base.map(|b| b.1)).unwrap_or(0.75), s.dash.as_deref().map(dash_pattern).unwrap_or_default()))
        }
        None if o.kind == ObjectKind::TextBox => None,
        None => res.default_stroke(o).map(|(paint, width)| (paint, width, Vec::new())),
    };
    let mut items = Vec::new();
    for sub in &g.paths {
        if let Some(paint) = fill
            && sub.fill != FillMode::None
        {
            items.push(Item::Fill { path: sub.path.clone(), paint: shade(paint, sub.fill), even_odd: sub.even_odd });
        }
    }
    if let Some((paint, width, dash)) = stroke {
        for sub in g.paths.iter().filter(|s| s.stroke) {
            let width = width.max(0.0);
            items.push(Item::Stroke { path: sub.path.clone(), paint, width, dash: dash.iter().map(|d| d * width.max(0.25)).collect() });
        }
    }
    DisplayList { transform: o.frame.affine(), items, text_rect: g.text_rect }
}

/// A color resolved against the kit's theme, its transforms applied: what is painted. Every base
/// becomes display sRGB here, at the edge, and nowhere before: a floating-point colour clamped to
/// 0 to 1 and rounded, a grey level, a CMYK or Lab colour converted ([`base_rgb`]).
pub fn resolve(c: &Color, res: &dyn Resources) -> Option<Rgba> {
    let Rgb(r, g, b) = transformed(base_rgb(c, &|slot: &str| res.theme_color(slot))?, &c.mods);
    let a = c.alpha.map_or(255, |a| (a.clamp(0.0, 1.0) * 255.0).round() as u8);
    Some(Rgba(r, g, b, a))
}

/// The sRGB a colour shows as: its base ([`base_rgb`]) with its transforms applied
/// ([`transformed`]), its opacity left aside. `None` where the base has no value of its own here.
pub fn shown_rgb(c: &Color, theme: &dyn Fn(&str) -> Option<Rgb>) -> Option<Rgb> {
    Some(transformed(base_rgb(c, theme)?, &c.mods))
}

/// The sRGB a colour's base shows as, before its transforms: `theme` resolves a theme slot by
/// name. `None` for a base with no value of its own here (`auto`, `byLayer`, `byBlock`, a drawing
/// index, a preset name this crate does not know, an unresolved theme slot).
pub fn base_rgb(c: &Color, theme: &dyn Fn(&str) -> Option<Rgb>) -> Option<Rgb> {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(match &c.base {
        ColorBase::Rgb(rgb) => *rgb,
        ColorBase::RgbFloat(rgb) => Rgb::from_float(*rgb),
        ColorBase::Theme(slot) => theme(slot.name())?,
        ColorBase::Preset(name) => kition_kdm::color::preset_rgb(name)?,
        ColorBase::System { last, .. } => *last,
        ColorBase::Gray(level) => Rgb(byte(*level), byte(*level), byte(*level)),
        // Device CMYK without a profile, as a display shows it.
        ColorBase::Cmyk([c, m, y, k]) => Rgb(byte((1.0 - c) * (1.0 - k)), byte((1.0 - m) * (1.0 - k)), byte((1.0 - y) * (1.0 - k))),
        ColorBase::Lab([l, a, b]) => lab_rgb(*l, *a, *b),
        ColorBase::Spot { fallback, .. } => base_rgb(fallback, theme)?,
        ColorBase::Auto | ColorBase::ByLayer | ColorBase::ByBlock | ColorBase::Index(_) => return None,
    })
}

/// CIE L*a*b* (D50) as sRGB (D65, Bradford-adapted), each component clamped to the gamut.
fn lab_rgb(l: f64, a: f64, b: f64) -> Rgb {
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let inverse = |t: f64| if t > 6.0 / 29.0 { t * t * t } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let (x, y, z) = (0.96422 * inverse(fx), inverse(fy), 0.82521 * inverse(fz));
    // XYZ (D50) to linear sRGB.
    let r = 3.1338561 * x - 1.6168667 * y - 0.4906146 * z;
    let g = -0.9787684 * x + 1.9161415 * y + 0.0334540 * z;
    let bl = 0.0719453 * x - 0.2289914 * y + 1.4052427 * z;
    let encode = |v: f64| (encoded(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
    Rgb(encode(r), encode(g), encode(bl))
}

/// `base` with `mods` applied in order. The hue, saturation and luminance transforms work in HSL,
/// carried from one to the next without rounding; `tint` and `shade` mix with white and black by
/// the amount of light, not by the sRGB values (half the light of `#5B9BD5` is `#41719C`). The
/// transforms of one channel and of the gamma leave the colour as it is.
pub fn transformed(base: Rgb, mods: &[ColorMod]) -> Rgb {
    let mut rgb = [base.0, base.1, base.2].map(|c| f64::from(c) / 255.0);
    let mut hsl: Option<(f64, f64, f64)> = None;
    for m in mods {
        // A fraction (0.75 is 75%), or degrees for the hue's own angles.
        let f = m.amount().unwrap_or(0.0);
        if matches!(m, ColorMod::Tint(_) | ColorMod::Shade(_) | ColorMod::Inv | ColorMod::Gray)
            && let Some(turned) = hsl.take()
        {
            rgb = from_hsl(turned);
        }
        match m {
            ColorMod::Tint(_) => rgb = rgb.map(|c| encoded(light(c) * f + 1.0 - f)),
            ColorMod::Shade(_) => rgb = rgb.map(|c| encoded(light(c) * f)),
            ColorMod::Inv => rgb = rgb.map(|c| 1.0 - c),
            ColorMod::Gray => rgb = [0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]; 3],
            _ => {
                let (h, s, l) = hsl.unwrap_or_else(|| to_hsl(rgb));
                // The hue is a part of a whole turn.
                let (h, s, l) = match m {
                    ColorMod::Hue(_) => (f / 360.0, s, l),
                    ColorMod::HueOff(_) => (h + f / 360.0, s, l),
                    ColorMod::HueMod(_) => (h * f, s, l),
                    ColorMod::Comp => (h + 0.5, s, l),
                    ColorMod::Sat(_) => (h, f, l),
                    ColorMod::SatOff(_) => (h, s + f, l),
                    ColorMod::SatMod(_) => (h, s * f, l),
                    ColorMod::Lum(_) => (h, s, f),
                    ColorMod::LumOff(_) => (h, s, l + f),
                    ColorMod::LumMod(_) => (h, s, l * f),
                    _ => continue,
                };
                hsl = Some((h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)));
            }
        }
    }
    Rgb::from_float(hsl.map_or(rgb, from_hsl))
}

/// The amount of light an sRGB channel (0 to 1) stands for.
fn light(c: f64) -> f64 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The sRGB channel for an amount of light ([`light`]'s inverse).
fn encoded(c: f64) -> f64 {
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn to_hsl([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-12 {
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

fn from_hsl((h, s, l): (f64, f64, f64)) -> [f64; 3] {
    if s.abs() < 1e-12 {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    [h + 1.0 / 3.0, h, h - 1.0 / 3.0].map(|t| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    })
}

/// The 3-D faces of some presets are their fill made lighter or darker.
fn shade(c: Rgba, mode: FillMode) -> Rgba {
    let k = match mode {
        FillMode::Lighten => 1.4,
        FillMode::LightenLess => 1.2,
        FillMode::Darken => 0.6,
        FillMode::DarkenLess => 0.8,
        _ => return c,
    };
    let f = |v: u8| (f64::from(v) * k).clamp(0.0, 255.0).round() as u8;
    Rgba(f(c.0), f(c.1), f(c.2), c.3)
}

/// A preset dash (`shortDot`, `longDash`) as multiples of the line width; empty for a solid line
/// or a name that is not a preset.
pub fn dash_pattern(name: &str) -> Vec<f64> {
    crate::stored::DashPreset::parse(name).map(|preset| preset.pattern().to_vec()).unwrap_or_default()
}

/// Custom paths stretched over `w` × `h`.
pub fn custom_geometry(paths: &[CustomPath], w: f64, h: f64) -> Option<crate::preset::Geometry> {
    let mut subs = Vec::new();
    for p in paths.iter().take(1000) {
        let path = BezPath::from_svg(&p.d).ok()?;
        let sx = if p.width > 1e-9 { w / p.width } else { 1.0 };
        let sy = if p.height > 1e-9 { h / p.height } else { 1.0 };
        subs.push(crate::preset::SubPath {
            path: Affine::scale_non_uniform(sx, sy) * path,
            fill: if p.filled { FillMode::Norm } else { FillMode::None },
            stroke: p.stroked,
            even_odd: false,
        });
    }
    (!subs.is_empty()).then(|| crate::preset::Geometry { paths: subs, text_rect: Rect::new(0.0, 0.0, w, h), handles: Vec::new(), sites: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Xfrm;
    use crate::model::{Geometry, Stroke};

    struct Theme;
    impl Resources for Theme {
        fn theme_color(&self, slot: &str) -> Option<Rgb> {
            (slot == "accent1").then_some(Rgb(0x44, 0x72, 0xC4))
        }
        fn default_stroke(&self, _o: &DrawingObject) -> Option<(Rgba, f64)> {
            Some((Rgba(0, 0, 0, 255), 1.0))
        }
    }

    #[test]
    fn a_filled_outlined_shape_paints_fill_then_stroke() {
        let o = DrawingObject {
            frame: Xfrm::new(10.0, 10.0, 100.0, 50.0),
            geometry: Geometry::preset("ellipse"),
            fill: Some(Fill::Solid(Color::theme(kition_kdm::color::SchemeSlot::Accent1))),
            stroke: Some(Stroke { width: Some(2.0), dash: Some("dash".into()), ..Default::default() }),
            ..Default::default()
        };
        let d = display_list(&o, &Theme);
        assert!(matches!(&d.items[0], Item::Fill { paint: Rgba(0x44, 0x72, 0xC4, 255), .. }));
        assert!(matches!(&d.items[1], Item::Stroke { paint: Rgba(0, 0, 0, 255), width, dash, .. } if *width == 2.0 && dash == &vec![8.0, 6.0]));
        assert_eq!(d.transform * kurbo::Point::ZERO, kurbo::Point::new(10.0, 10.0));
    }

    /// Every base becomes display sRGB when it is painted, and only then.
    #[test]
    fn every_colour_base_is_painted_as_srgb() {
        use kition_kdm::color::SchemeSlot;
        let theme = |slot: &str| (slot == "accent1").then_some(Rgb(0x44, 0x72, 0xC4));
        for (color, rgb) in [
            (Color::rgb(Rgb(1, 2, 3)), Some(Rgb(1, 2, 3))),
            (Color::rgb_float(1.5, -0.25, 0.5), Some(Rgb(255, 0, 128))),
            (Color::gray(0.25), Some(Rgb(64, 64, 64))),
            (Color::cmyk(0.0, 0.0, 0.0, 0.5), Some(Rgb(128, 128, 128))),
            (Color::cmyk(1.0, 0.0, 1.0, 0.0), Some(Rgb(0, 255, 0))),
            (Color::lab(100.0, 0.0, 0.0), Some(Rgb(255, 255, 255))),
            (Color::lab(0.0, 0.0, 0.0), Some(Rgb(0, 0, 0))),
            (Color::theme(SchemeSlot::Accent1), Some(Rgb(0x44, 0x72, 0xC4))),
            (Color::theme(SchemeSlot::Accent2), None),
            (Color::preset("red"), Some(Rgb(255, 0, 0))),
            (Color::system("windowText", Rgb(9, 9, 9)), Some(Rgb(9, 9, 9))),
            (Color::spot("ink", Color::gray(0.0)), Some(Rgb(0, 0, 0))),
            (Color::index(3), None),
        ] {
            assert_eq!(base_rgb(&color, &theme), rgb, "{color:?}");
        }
        assert_eq!(resolve(&Color::gray(1.0).with_alpha(0.5), &Theme), Some(Rgba(255, 255, 255, 128)));
    }

    #[test]
    fn text_boxes_paint_nothing_by_default() {
        let o = DrawingObject { kind: ObjectKind::TextBox, frame: Xfrm::new(0.0, 0.0, 10.0, 10.0), ..Default::default() };
        assert!(display_list(&o, &Theme).items.is_empty());
    }

    #[test]
    fn color_transforms() {
        let mut c = Color::rgb(Rgb(0x44, 0x72, 0xC4));
        c.mods = vec![ColorMod::from_drawingml("lumMod", Some(0.5)).unwrap()];
        let Rgba(r, g, b, _) = resolve(&c, &Theme).unwrap();
        assert!(r < 0x44 && g < 0x72 && b < 0xC4);
        c.mods = vec![ColorMod::from_drawingml("shade", Some(0.5)).unwrap()];
        // Half its light: the outline a style gives a shape filled with it.
        assert_eq!(resolve(&c, &Theme), Some(Rgba(0x2F, 0x52, 0x8F, 255)));
        let missing = Color::theme(kition_kdm::color::SchemeSlot::Accent6);
        assert_eq!(resolve(&missing, &Theme), None);
    }

    #[test]
    fn custom_paths_stretch_over_the_frame() {
        let g =
            custom_geometry(&[CustomPath { width: 10.0, height: 10.0, d: "M0 0 L10 0 L10 10 Z".into(), filled: true, stroked: true }], 100.0, 50.0)
                .unwrap();
        let bb = kurbo::Shape::bounding_box(&g.paths[0].path);
        assert_eq!((bb.width(), bb.height()), (100.0, 50.0));
        assert!(custom_geometry(&[CustomPath { d: "not a path".into(), ..Default::default() }], 1.0, 1.0).is_none());
    }
}
