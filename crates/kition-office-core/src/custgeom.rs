// Copied from kition-sdk crates/kition-office-core/src/custgeom.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! DrawingML custom geometry (`a:custGeom`, ECMA-376 Part 1, 20.1.9): guide formula evaluation,
//! and the conversion of `a:pathLst` to the stored path syntax (`M L C Q Z`,
//! [`crate::stored::CustomPath`]) and back. One reader for every kit's XML tree ([`Xml`]; names
//! are matched by their local part, so a tree with or without the `a:` prefix reads alike) and one
//! writer of the XML text.
//!
//! Formulas follow the ECMA-376 shape guide semantics (20.1.9.11): angles are in 1/60,000 degree,
//! and every operand is a guide name, a built-in variable or a number.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::fmt::Write as _;

use crate::preset::FillMode;
use crate::stored::{CustomPath, Geom};
use crate::xml::Xml;

const DEG: f64 = 60_000.0;
/// Most paths read from one `a:pathLst`.
pub const MAX_PATHS: usize = 1000;

/// The local part of a qualified name (`a:path` is `path`).
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The child elements of `e` whose local name is `name`.
fn kids<'a, E: Xml + ?Sized>(e: &'a E, name: &'a str) -> impl Iterator<Item = &'a E> + 'a {
    e.qels().filter(move |c| local(c.qname()) == name)
}

/// The first child element of `e` whose local name is `name`.
fn kid<'a, E: Xml + ?Sized>(e: &'a E, name: &str) -> Option<&'a E> {
    e.qels().find(|c| local(c.qname()) == name)
}

/// An `xsd:boolean` attribute.
fn attr_bool<E: Xml + ?Sized>(e: &E, name: &str) -> Option<bool> {
    match e.qattr(name)? {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// A number attribute.
fn attr_f64<E: Xml + ?Sized>(e: &E, name: &str) -> Option<f64> {
    e.qattr(name)?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Guide variables for one shape.
pub struct Guides {
    vars: HashMap<String, f64>,
}

fn to_rad(a: f64) -> f64 {
    a / DEG * PI / 180.0
}

fn to_ang(r: f64) -> f64 {
    r * 180.0 / PI * DEG
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-1.0e15, 1.0e15) } else { 0.0 }
}

impl Guides {
    /// Built-in variables for a shape `w` × `h` (in the shape's coordinate units).
    pub fn new(w: f64, h: f64) -> Self {
        let (w, h) = (finite(w), finite(h));
        let ss = w.min(h);
        let ls = w.max(h);
        let mut v = HashMap::new();
        let mut set = |k: &str, x: f64| {
            v.insert(k.to_string(), x);
        };
        set("w", w);
        set("h", h);
        set("l", 0.0);
        set("t", 0.0);
        set("r", w);
        set("b", h);
        set("hc", w / 2.0);
        set("vc", h / 2.0);
        set("ss", ss);
        set("ls", ls);
        for d in [2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 32.0] {
            set(&format!("wd{d}"), w / d);
            set(&format!("hd{d}"), h / d);
            set(&format!("ssd{d}"), ss / d);
        }
        set("cd2", 10_800_000.0);
        set("cd4", 5_400_000.0);
        set("cd8", 2_700_000.0);
        set("3cd4", 16_200_000.0);
        set("3cd8", 8_100_000.0);
        set("5cd8", 13_500_000.0);
        set("7cd8", 18_900_000.0);
        Guides { vars: v }
    }
    pub fn get(&self, name: &str) -> f64 {
        let name = name.trim();
        if let Some(v) = self.vars.get(name) {
            return *v;
        }
        name.parse::<f64>().ok().map(finite).unwrap_or(0.0)
    }
    pub fn set(&mut self, name: &str, v: f64) {
        if self.vars.len() < 10_000 {
            self.vars.insert(name.to_string(), finite(v));
        }
    }
    /// Evaluate one formula (`*/ w 1 2`).
    pub fn eval(&self, fmla: &str) -> f64 {
        let mut it = fmla.split_whitespace();
        let op = it.next().unwrap_or("");
        let args: Vec<f64> = it.take(3).map(|a| self.get(a)).collect();
        let a = |i: usize| args.get(i).copied().unwrap_or(0.0);
        let div = |n: f64, d: f64| if d == 0.0 { 0.0 } else { n / d };
        let r = match op {
            "*/" => div(a(0) * a(1), a(2)),
            "+-" => a(0) + a(1) - a(2),
            "+/" => div(a(0) + a(1), a(2)),
            "?:" => {
                if a(0) > 0.0 {
                    a(1)
                } else {
                    a(2)
                }
            }
            "abs" => a(0).abs(),
            "at2" => to_ang(a(1).atan2(a(0))),
            "cat2" => a(0) * a(2).atan2(a(1)).cos(),
            "sat2" => a(0) * a(2).atan2(a(1)).sin(),
            "cos" => a(0) * to_rad(a(1)).cos(),
            "sin" => a(0) * to_rad(a(1)).sin(),
            "tan" => a(0) * to_rad(a(1)).tan(),
            "max" => a(0).max(a(1)),
            "min" => a(0).min(a(1)),
            "mod" => (a(0) * a(0) + a(1) * a(1) + a(2) * a(2)).sqrt(),
            "pin" => {
                if a(1) < a(0) {
                    a(0)
                } else if a(1) > a(2) {
                    a(2)
                } else {
                    a(1)
                }
            }
            "sqrt" => a(0).max(0.0).sqrt(),
            "val" => a(0),
            _ => 0.0,
        };
        finite(r)
    }
    /// Evaluate a list of `a:gd` elements in order.
    pub fn eval_list<E: Xml + ?Sized>(&mut self, list: Option<&E>) {
        let Some(list) = list else { return };
        for gd in kids(list, "gd").take(5000) {
            let (Some(name), Some(f)) = (gd.qattr("name"), gd.qattr("fmla")) else { continue };
            let v = self.eval(f);
            self.set(name, v);
        }
    }
}

fn num(s: &mut String, v: f64) {
    let v = finite(v);
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        let _ = write!(s, "{}", r as i64);
    } else {
        let _ = write!(s, "{r}");
    }
}

fn pt<E: Xml + ?Sized>(g: &Guides, e: &E) -> (f64, f64) {
    (g.get(e.qattr("x").unwrap_or("0")), g.get(e.qattr("y").unwrap_or("0")))
}

/// The paths of `a:custGeom` `cg`, for a shape `w_emu` × `h_emu` EMU (the size guides see, and the
/// coordinate space of a path that gives none of its own).
pub fn read_cust_geom<E: Xml + ?Sized>(cg: &E, w_emu: f64, h_emu: f64) -> Vec<CustomPath> {
    let mut out = vec![];
    let Some(pl) = kid(cg, "pathLst") else { return out };
    for p in kids(pl, "path").take(MAX_PATHS) {
        let pw = attr_f64(p, "w").unwrap_or(0.0);
        let ph = attr_f64(p, "h").unwrap_or(0.0);
        // Guides are evaluated in the path's own space when it has one.
        let (gw, gh) = if pw > 0.0 || ph > 0.0 { (pw, ph) } else { (w_emu, h_emu) };
        let mut g = Guides::new(gw, gh);
        g.eval_list(kid(cg, "avLst"));
        g.eval_list(kid(cg, "gdLst"));
        let mut d = String::new();
        let mut cur = (0.0, 0.0);
        let mut start = (0.0, 0.0);
        for c in p.qels().take(100_000) {
            match local(c.qname()) {
                "moveTo" => {
                    if let Some(q) = kid(c, "pt") {
                        cur = pt(&g, q);
                        start = cur;
                        d.push_str("M ");
                        num(&mut d, cur.0);
                        d.push(' ');
                        num(&mut d, cur.1);
                        d.push(' ');
                    }
                }
                "lnTo" => {
                    if let Some(q) = kid(c, "pt") {
                        cur = pt(&g, q);
                        d.push_str("L ");
                        num(&mut d, cur.0);
                        d.push(' ');
                        num(&mut d, cur.1);
                        d.push(' ');
                    }
                }
                "cubicBezTo" => {
                    let pts: Vec<(f64, f64)> = kids(c, "pt").map(|q| pt(&g, q)).collect();
                    if let [a, b, e] = pts.as_slice() {
                        d.push_str("C ");
                        for (x, y) in [a, b, e] {
                            num(&mut d, *x);
                            d.push(' ');
                            num(&mut d, *y);
                            d.push(' ');
                        }
                        cur = *e;
                    }
                }
                "quadBezTo" => {
                    let pts: Vec<(f64, f64)> = kids(c, "pt").map(|q| pt(&g, q)).collect();
                    if let [a, e] = pts.as_slice() {
                        d.push_str("Q ");
                        for (x, y) in [a, e] {
                            num(&mut d, *x);
                            d.push(' ');
                            num(&mut d, *y);
                            d.push(' ');
                        }
                        cur = *e;
                    }
                }
                "arcTo" => {
                    let wr = g.get(c.qattr("wR").unwrap_or("0"));
                    let hr = g.get(c.qattr("hR").unwrap_or("0"));
                    let st = g.get(c.qattr("stAng").unwrap_or("0"));
                    let sw = g.get(c.qattr("swAng").unwrap_or("0"));
                    cur = arc_to(&mut d, cur, wr, hr, st, sw);
                }
                "close" => {
                    d.push_str("Z ");
                    cur = start;
                }
                _ => {}
            }
        }
        let fill = match p.qattr("fill").unwrap_or("norm") {
            "none" => FillMode::None,
            "lighten" => FillMode::Lighten,
            "lightenLess" => FillMode::LightenLess,
            "darken" => FillMode::Darken,
            "darkenLess" => FillMode::DarkenLess,
            _ => FillMode::Norm,
        };
        let (ow, oh) = if pw > 0.0 || ph > 0.0 { (pw, ph) } else { (w_emu.max(1.0), h_emu.max(1.0)) };
        out.push(CustomPath::with_fill_mode(ow, oh, d.trim_end(), fill, attr_bool(p, "stroke").unwrap_or(true)));
    }
    out
}

/// Whether `a:custGeom` holds more than its evaluated paths keep: adjust values, guides, handles,
/// connection sites, or a text box other than the whole shape.
pub fn has_more_than_paths<E: Xml + ?Sized>(cg: &E) -> bool {
    ["avLst", "gdLst", "ahLst", "cxnLst"].iter().any(|n| kid(cg, n).is_some_and(|l| l.qels().next().is_some()))
        || kid(cg, "rect").is_some_and(|r| ["l", "t", "r", "b"].iter().any(|k| r.qattr(k).is_some_and(|v| v != *k)))
}

/// The stored geometry of `a:custGeom` `cg` for a shape `w_emu` × `h_emu` EMU: its paths, and the
/// element's XML as read (`source`, which the kit serialises from its own tree) kept when the
/// element holds more than its paths ([`has_more_than_paths`]), to be written back while the
/// paths are unchanged ([`source_if_current`]).
pub fn read_geom<E: Xml + ?Sized>(cg: &E, w_emu: f64, h_emu: f64, source: impl FnOnce() -> String) -> Geom {
    let paths = read_cust_geom(cg, w_emu, h_emu);
    let source = has_more_than_paths(cg).then(source);
    Geom::Custom { paths, source }
}

/// The kept `a:custGeom` `source` when it still evaluates to `paths` for a shape `w_emu` × `h_emu`
/// EMU (the paths were not edited since the file was read); `None` when they were, or when
/// `source` is not an `a:custGeom`.
pub fn source_if_current<'a>(source: &'a str, paths: &[CustomPath], w_emu: f64, h_emu: f64) -> Option<&'a str> {
    let d = crate::xml::parse(source).ok()?;
    (local(d.root.qname()) == "custGeom" && read_cust_geom(&d.root, w_emu, h_emu) == paths).then_some(source)
}

/// Ellipse parametric angle for a visual angle `a` (radians).
fn param(a: f64, wr: f64, hr: f64) -> f64 {
    (wr * a.sin()).atan2(hr * a.cos())
}

/// Append an elliptical arc as cubic Béziers; returns the end point.
fn arc_to(d: &mut String, cur: (f64, f64), wr: f64, hr: f64, st: f64, sw: f64) -> (f64, f64) {
    if wr.abs() < 1e-9 || hr.abs() < 1e-9 || sw == 0.0 {
        return cur;
    }
    let st_r = to_rad(st);
    let sw_r = to_rad(sw).clamp(-4.0 * PI, 4.0 * PI);
    let t0 = param(st_r, wr, hr);
    let mut t1 = param(st_r + sw_r, wr, hr);
    // Keep the sweep direction and size of the visual angle.
    let full = sw_r.abs() >= 2.0 * PI - 1e-9;
    if full {
        t1 = t0 + sw_r.signum() * 2.0 * PI;
    } else {
        while sw_r > 0.0 && t1 < t0 {
            t1 += 2.0 * PI;
        }
        while sw_r < 0.0 && t1 > t0 {
            t1 -= 2.0 * PI;
        }
    }
    let cx = cur.0 - wr * t0.cos();
    let cy = cur.1 - hr * t0.sin();
    let total = t1 - t0;
    let n = ((total.abs() / (PI / 2.0)).ceil() as usize).clamp(1, 16);
    let step = total / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = t0;
    let mut end = cur;
    for _ in 0..n {
        let b = a + step;
        let (ca, sa, cb, sb) = (a.cos(), a.sin(), b.cos(), b.sin());
        let p1 = (cx + wr * (ca - k * sa), cy + hr * (sa + k * ca));
        let p2 = (cx + wr * (cb + k * sb), cy + hr * (sb - k * cb));
        end = (cx + wr * cb, cy + hr * sb);
        d.push_str("C ");
        for (x, y) in [p1, p2, end] {
            num(d, x);
            d.push(' ');
            num(d, y);
            d.push(' ');
        }
        a = b;
    }
    end
}

/// Parse our path syntax into commands.
pub fn parse_path(d: &str) -> Vec<(char, Vec<f64>)> {
    let mut out = vec![];
    let mut cmd: Option<char> = None;
    let mut nums: Vec<f64> = vec![];
    let flush = |cmd: Option<char>, nums: &mut Vec<f64>, out: &mut Vec<(char, Vec<f64>)>| {
        if let Some(c) = cmd {
            let n = match c {
                'M' | 'L' => 2,
                'C' => 6,
                'Q' => 4,
                _ => 0,
            };
            if n == 0 {
                out.push((c, vec![]));
            } else {
                for (i, chunk) in nums.chunks(n).enumerate() {
                    if chunk.len() == n && out.len() < 1_000_000 {
                        // Repeated coordinates after M continue as L.
                        let c2 = if c == 'M' && i > 0 { 'L' } else { c };
                        out.push((c2, chunk.to_vec()));
                    }
                }
            }
        }
        nums.clear();
    };
    let mut token = String::new();
    let push_tok = |token: &mut String, nums: &mut Vec<f64>| {
        if !token.is_empty() {
            if let Ok(v) = token.parse::<f64>()
                && v.is_finite()
            {
                nums.push(v);
            }
            token.clear();
        }
    };
    for ch in d.chars() {
        match ch {
            'M' | 'L' | 'C' | 'Q' | 'Z' | 'm' | 'l' | 'c' | 'q' | 'z' | 'E' => {
                push_tok(&mut token, &mut nums);
                flush(cmd, &mut nums, &mut out);
                cmd = Some(ch.to_ascii_uppercase());
            }
            ' ' | ',' | '\t' | '\n' => push_tok(&mut token, &mut nums),
            '-' if !token.is_empty() && !token.ends_with('e') => {
                push_tok(&mut token, &mut nums);
                token.push(ch);
            }
            c => token.push(c),
        }
    }
    push_tok(&mut token, &mut nums);
    flush(cmd, &mut nums, &mut out);
    out
}

/// Writes custom paths as `a:custGeom` (with the `a:` prefix) to `out`. Coordinates are integers
/// in the file, so a small path space with fractional coordinates is scaled up; an all-integer
/// path (one read from a file) is written as it was.
pub fn write_cust_geom(out: &mut String, paths: &[CustomPath]) {
    out.push_str("<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l=\"l\" t=\"t\" r=\"r\" b=\"b\"/><a:pathLst>");
    for p in paths {
        let (pw, ph) = (finite(p.width).abs(), finite(p.height).abs());
        let m = pw.max(ph);
        let integral = [pw, ph].into_iter().chain(parse_path(&p.d).into_iter().flat_map(|(_, v)| v)).all(|v| v.fract() == 0.0);
        let k = if m > 0.0 && m < 20_000.0 && !integral { 100_000.0 / m } else { 1.0 };
        let r = |v: f64| (finite(v) * k).round().clamp(-2.0e9, 2.0e9) as i64;
        let fill = match p.fill_mode() {
            FillMode::Norm => "",
            FillMode::None => " fill=\"none\"",
            FillMode::Lighten => " fill=\"lighten\"",
            FillMode::LightenLess => " fill=\"lightenLess\"",
            FillMode::Darken => " fill=\"darken\"",
            FillMode::DarkenLess => " fill=\"darkenLess\"",
        };
        let stroke = if p.stroked { "" } else { " stroke=\"0\"" };
        let _ = write!(out, "<a:path w=\"{}\" h=\"{}\"{fill}{stroke}>", r(pw).max(0), r(ph).max(0));
        for (c, v) in parse_path(&p.d) {
            let tag = match c {
                'M' => "a:moveTo",
                'L' => "a:lnTo",
                'C' => "a:cubicBezTo",
                'Q' => "a:quadBezTo",
                'Z' => {
                    out.push_str("<a:close/>");
                    continue;
                }
                _ => continue,
            };
            let _ = write!(out, "<{tag}>");
            for xy in v.chunks(2) {
                if let [x, y] = xy {
                    let _ = write!(out, "<a:pt x=\"{}\" y=\"{}\"/>", r(*x), r(*y));
                }
            }
            let _ = write!(out, "</{tag}>");
        }
        out.push_str("</a:path>");
    }
    out.push_str("</a:pathLst></a:custGeom>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    #[test]
    fn formulas() {
        let mut g = Guides::new(1000.0, 500.0);
        assert_eq!(g.eval("*/ w 1 2"), 500.0);
        assert_eq!(g.eval("+- w h 100"), 1400.0);
        assert_eq!(g.eval("+/ w h 3"), 500.0);
        assert_eq!(g.eval("?: -1 5 7"), 7.0);
        assert_eq!(g.eval("?: 1 5 7"), 5.0);
        assert_eq!(g.eval("abs -42"), 42.0);
        assert_eq!(g.eval("max 3 9"), 9.0);
        assert_eq!(g.eval("min 3 9"), 3.0);
        assert_eq!(g.eval("mod 3 4 0"), 5.0);
        assert_eq!(g.eval("pin 0 150 100"), 100.0);
        assert_eq!(g.eval("pin 0 -5 100"), 0.0);
        assert_eq!(g.eval("sqrt 16"), 4.0);
        assert_eq!(g.eval("val ss"), 500.0);
        assert!((g.eval("at2 1 1") - 2_700_000.0).abs() < 1e-6);
        assert!((g.eval("cos 100 5400000")).abs() < 1e-9);
        assert!((g.eval("sin 100 5400000") - 100.0).abs() < 1e-9);
        assert!((g.eval("tan 100 2700000") - 100.0).abs() < 1e-6);
        assert!((g.eval("cat2 10 1 0") - 10.0).abs() < 1e-9);
        assert!((g.eval("sat2 10 0 1") - 10.0).abs() < 1e-9);
        assert_eq!(g.eval("*/ 1 1 0"), 0.0, "division by zero is 0");
        assert_eq!(g.eval("bogus 1 2"), 0.0);
        assert_eq!(g.eval(""), 0.0);
        g.set("x1", 7.0);
        assert_eq!(g.eval("+- x1 0 2"), 5.0);
        assert_eq!(g.get("hc"), 500.0);
        assert_eq!(g.get("cd4"), 5_400_000.0);
    }

    #[test]
    fn custgeom_with_guides_and_arc() {
        let x = r#"<a:custGeom xmlns:a="x"><a:avLst/><a:gdLst><a:gd name="mid" fmla="*/ w 1 2"/></a:gdLst>
            <a:pathLst><a:path w="200" h="100"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="mid" y="h"/></a:lnTo>
            <a:arcTo wR="50" hR="50" stAng="0" swAng="5400000"/><a:close/></a:path>
            <a:path w="10" h="10" fill="none" stroke="0"><a:moveTo><a:pt x="1" y="1"/></a:moveTo><a:quadBezTo><a:pt x="2" y="2"/><a:pt x="3" y="1"/></a:quadBezTo></a:path></a:pathLst></a:custGeom>"#;
        let d = parse(x).unwrap();
        let paths = read_cust_geom(&d.root, 1000.0, 1000.0);
        assert_eq!(paths.len(), 2);
        assert!(paths[0].d.starts_with("M 0 0 L 100 100 C"), "{}", paths[0].d);
        assert!(paths[0].d.ends_with('Z'));
        // The quarter arc from (100,100) with centre (50,100) ends at (50,150).
        assert!(paths[0].d.contains("50 150"), "{}", paths[0].d);
        assert_eq!(paths[1].fill_mode(), FillMode::None);
        assert!(!paths[1].stroked);
        assert_eq!(paths[1].d, "M 1 1 Q 2 2 3 1");
        // The same element without prefixes reads alike.
        let bare = parse(&x.replace("a:", "")).unwrap();
        assert_eq!(read_cust_geom(&bare.root, 1000.0, 1000.0), paths);
        // Guides are more than the paths keep: the source is kept, and current while unedited.
        assert!(has_more_than_paths(&d.root));
        let Geom::Custom { paths: read, source } = read_geom(&d.root, 1000.0, 1000.0, || x.to_string()) else { panic!("custom") };
        assert_eq!(read, paths);
        assert_eq!(source.as_deref().and_then(|s| source_if_current(s, &paths, 1000.0, 1000.0)), Some(x));
        assert_eq!(source_if_current(x, &paths[..1], 1000.0, 1000.0), None, "an edited path drops the source");
    }

    #[test]
    fn write_then_read_path() {
        let p = CustomPath::with_fill_mode(100.0, 50.0, "M 0 0 L 100 0 C 100 10 90 50 50 50 Q 0 50 0 0 Z", FillMode::Norm, true);
        let mut w = String::new();
        write_cust_geom(&mut w, std::slice::from_ref(&p));
        let d = parse(&w).unwrap();
        let back = read_cust_geom(&d.root, 1.0, 1.0);
        assert_eq!(back.len(), 1);
        // All integers: written as they were.
        assert_eq!(back[0], p);
        assert!(!has_more_than_paths(&d.root), "the writer writes only paths");

        // A fractional coordinate: scaled by 1000 (100 → 100000).
        let p = CustomPath { d: "M 0 0 L 100 0 C 100 10 90 50 50 50 Q 0 50 0.5 0 Z".into(), ..p };
        let mut w = String::new();
        write_cust_geom(&mut w, std::slice::from_ref(&p));
        let back = read_cust_geom(&parse(&w).unwrap().root, 1.0, 1.0);
        assert_eq!(back[0].width, 100_000.0);
        assert_eq!(back[0].d, "M 0 0 L 100000 0 C 100000 10000 90000 50000 50000 50000 Q 0 50000 500 0 Z");

        // Fill modes and an unstroked path survive.
        let shaded = CustomPath::with_fill_mode(10.0, 10.0, "M 0 0 L 10 10", FillMode::DarkenLess, false);
        let mut w = String::new();
        write_cust_geom(&mut w, std::slice::from_ref(&shaded));
        assert_eq!(read_cust_geom(&parse(&w).unwrap().root, 1.0, 1.0), vec![shaded]);
    }

    #[test]
    fn parse_path_tokens() {
        let v = parse_path("M0,0 L10-5 Z");
        assert_eq!(v.len(), 3);
        assert_eq!(v[1], ('L', vec![10.0, -5.0]));
        assert!(parse_path("garbage ### C 1").is_empty() || parse_path("garbage").is_empty());
    }
}
