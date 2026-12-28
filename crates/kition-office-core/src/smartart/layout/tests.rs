// Copied from kition-sdk crates/kition-office-core/src/smartart/layout/tests.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Graphics written for these tests: a layout definition, the outlines of its data points and of
//! the presentation points a program writes with them, and the boxes its constraints give for a
//! frame, worked out from the constraints in each test.

use super::super::{Item, Seg, items, items_laid_out};
use crate::drawingml::THEME;
use crate::xml::parse;

const DGM: &str = r#"xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram""#;
const DSP: &str =
    r#"xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

/// A smart graphic without its drawing.
struct Graphic {
    layout: String,
    data: String,
    /// The presentation point, the preset and the turn (degrees) of each shape.
    shapes: Vec<(usize, String, i64)>,
}

/// The lines of an outline (two spaces deeper is one level under): the line each is under, and its
/// words.
fn outline(text: &str) -> Vec<(Option<usize>, Vec<&str>)> {
    let mut open: Vec<usize> = Vec::new();
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines
        .enumerate()
        .map(|(i, line)| {
            open.truncate((line.len() - line.trim_start().len()) / 2);
            let parent = open.last().copied();
            open.push(i);
            (parent, line.split_whitespace().collect())
        })
        .collect()
}

impl Graphic {
    /// `points` are the ids of the data points, the document first; the transitions of `a` are
    /// `a-par` and `a-sib`. `shown` are the presentation points: the layout node, the data point,
    /// and for one that is drawn its preset and turn.
    fn new(layout: &str, points: &str, shown: &str) -> Graphic {
        let (mut list, mut links, mut shapes) = (String::new(), String::new(), Vec::new());
        let points = outline(points);
        for (i, (parent, words)) in points.iter().enumerate() {
            let id = words[0];
            let Some(parent) = parent else {
                list += &format!(r#"<dgm:pt modelId="{id}" type="doc"/>"#);
                continue;
            };
            list += &format!(r#"<dgm:pt modelId="{id}"/><dgm:pt modelId="{id}-par" type="parTrans"/><dgm:pt modelId="{id}-sib" type="sibTrans"/>"#);
            let from = points[*parent].1[0];
            links += &format!(r#"<dgm:cxn srcId="{from}" destId="{id}" srcOrd="{i}" parTransId="{id}-par" sibTransId="{id}-sib"/>"#);
        }
        for (i, (parent, words)) in outline(shown).into_iter().enumerate() {
            let (name, of) = (words[0], words[1]);
            list += &format!(r#"<dgm:pt modelId="P{i}" type="pres"><dgm:prSet presAssocID="{of}" presName="{name}"></dgm:prSet></dgm:pt>"#);
            if let Some(parent) = parent {
                links += &format!(r#"<dgm:cxn type="presParOf" srcId="P{parent}" destId="P{i}" srcOrd="{i}"/>"#);
            }
            if let Some(preset) = words.get(2) {
                shapes.push((i, preset.to_string(), words.get(3).map_or(0, |turn| turn.parse().unwrap())));
            }
        }
        let layout = format!("<dgm:layoutDef {DGM}>{layout}</dgm:layoutDef>");
        let data = format!("<dgm:dataModel {DGM}><dgm:ptLst>{list}</dgm:ptLst><dgm:cxnLst>{links}</dgm:cxnLst></dgm:dataModel>");
        Graphic { layout, data, shapes }
    }

    /// The graphic with another text in its layout definition.
    fn layout_with(mut self, old: &str, new: &str) -> Graphic {
        assert!(self.layout.contains(old), "{old}");
        self.layout = self.layout.replace(old, new);
        self
    }

    /// The graphic with another text in its data model.
    fn data_with(mut self, old: &str, new: &str) -> Graphic {
        assert!(self.data.contains(old), "{old}");
        self.data = self.data.replace(old, new);
        self
    }

    /// A drawing whose shapes cover `boxes` (`[x, y, w, h]`, points), which tells its size or not.
    fn drawing(&self, boxes: &[[f64; 4]], size: Option<[f64; 2]>) -> String {
        assert_eq!(boxes.len(), self.shapes.len());
        let emu = |v: f64| (v * 12_700.0).round() as i64;
        let mut tree = String::new();
        if let Some([w, h]) = size {
            tree += &format!(r#"<dsp:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm></dsp:grpSpPr>"#, emu(w), emu(h));
        }
        for ((point, preset, turn), [x, y, w, h]) in self.shapes.iter().zip(boxes.iter().copied()) {
            // The box before a quarter turn has the same middle and its sides the other way round.
            let [x, y, w, h] = if turn % 180 == 90 { [x + (w - h) / 2.0, y + (h - w) / 2.0, h, w] } else { [x, y, w, h] };
            // A trapezoid's own adjust value is not the one its new box needs.
            let adjust = if preset == "trapezoid" { r#"<a:gd name="adj" fmla="val 10000"/>"# } else { "" };
            tree += &format!(
                r#"<dsp:sp modelId="P{point}"><dsp:spPr><a:xfrm rot="{}"><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="{preset}"><a:avLst>{adjust}</a:avLst></a:prstGeom><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></dsp:spPr></dsp:sp>"#,
                turn * 60_000,
                emu(x),
                emu(y),
                emu(w),
                emu(h)
            );
        }
        format!("<dsp:drawing {DSP}><dsp:spTree>{tree}</dsp:spTree></dsp:drawing>")
    }

    /// What is drawn of a drawing in a frame, laid out for it where the definition can be followed.
    fn laid_out(&self, drawing: &str, [w, h]: [f64; 2]) -> Vec<Item> {
        let [drawing, data, layout] = [drawing, self.data.as_str(), self.layout.as_str()].map(|part| parse(part).unwrap().root);
        items_laid_out(&drawing, Some(&data), Some(&layout), &THEME, w as f32, h as f32, &mut |_| None)
    }

    /// The drawing scaled into a frame.
    fn scaled(&self, drawing: &str, [w, h]: [f64; 2]) -> Vec<Item> {
        let [drawing, data] = [drawing, self.data.as_str()].map(|part| parse(part).unwrap().root);
        items(&drawing, Some(&data), &THEME, w as f32, h as f32, &mut |_| None)
    }

    /// Checks that the shapes cover the boxes `at` gives for a frame's width and height: in the
    /// frame the drawing was `made` for it is drawn as it is, and in the other `frames` it is laid
    /// out again, whether it tells its size or not.
    fn check(&self, at: impl Fn(f64, f64) -> Vec<[f64; 4]>, made: [f64; 2], frames: &[[f64; 2]]) {
        for size in [Some(made), None] {
            let drawing = self.drawing(&at(made[0], made[1]), size);
            assert_eq!(self.laid_out(&drawing, made), self.scaled(&drawing, made), "the frame of the drawing, size {size:?}");
            for frame in frames {
                let (found, expected) = (covered(&self.laid_out(&drawing, *frame)), at(frame[0], frame[1]));
                assert!(near(&found, &expected), "{frame:?}, size {size:?}:\n{found:?}\nfor {expected:?}");
                assert!(!near(&covered(&self.scaled(&drawing, *frame)), &expected), "{frame:?}: scaling the drawing would do");
            }
        }
    }

    /// Checks that a drawing is scaled into frames of another size.
    fn check_scaled(&self, why: &str, drawing: &str) {
        for frame in [[700.0, 150.0], [150.0, 500.0]] {
            assert_eq!(self.laid_out(drawing, frame), self.scaled(drawing, frame), "{why}, {frame:?}");
        }
    }
}

/// The corners of a path.
fn corners(segs: &[Seg]) -> Vec<[f64; 2]> {
    segs.iter().filter_map(|s| if let Seg::Move(x, y) | Seg::Line(x, y) = s { Some([f64::from(*x), f64::from(*y)]) } else { None }).collect()
}

/// The boxes the drawn outlines cover.
fn covered(out: &[Item]) -> Vec<[f64; 4]> {
    let path = |segs: &[Seg]| {
        let at = corners(segs);
        let side = |axis: usize, pick: fn(f64, f64) -> f64| at.iter().map(|p| p[axis]).reduce(pick).unwrap();
        let (x, y) = (side(0, f64::min), side(1, f64::min));
        [x, y, side(0, f64::max) - x, side(1, f64::max) - y]
    };
    let drawn = out.iter().filter_map(|item| match item {
        Item::Preset { rect, .. } => Some(rect.map(f64::from)),
        Item::Path { segs, .. } => Some(path(segs)),
        _ => None,
    });
    drawn.collect()
}

/// The same boxes to a twentieth of a point.
fn near(found: &[[f64; 4]], expected: &[[f64; 4]]) -> bool {
    found.len() == expected.len() && found.iter().flatten().zip(expected.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.05)
}

const THREE_POINTS: &str = "
doc
  a
  b
  c
";

/// Boxes in a row, from the left or the right: each 0.6 as high as wide, half a box apart.
const STEPS: &str = r#"
<dgm:layoutNode name="row">
  <dgm:varLst><dgm:dir/></dgm:varLst>
  <dgm:choose name="way">
    <dgm:if name="from left" func="var" arg="dir" op="equ" val="norm"><dgm:alg type="lin"/></dgm:if>
    <dgm:else name="from right"><dgm:alg type="lin"><dgm:param type="linDir" val="fromR"/></dgm:alg></dgm:else>
  </dgm:choose>
  <dgm:constrLst>
    <dgm:constr type="w" for="ch" forName="step" refType="w"/>
    <dgm:constr type="w" for="ch" forName="gap" refType="w" refFor="ch" refForName="step" fact="0.5"/>
    <dgm:constr type="primFontSz" for="ch" forName="step" op="equ" val="40"/>
  </dgm:constrLst>
  <dgm:forEach name="each" axis="ch" ptType="node">
    <dgm:layoutNode name="step">
      <dgm:alg type="tx"/>
      <dgm:constrLst><dgm:constr type="h" refType="w" fact="0.6"/></dgm:constrLst>
    </dgm:layoutNode>
    <dgm:forEach name="between" axis="followSib" ptType="sibTrans" cnt="1">
      <dgm:layoutNode name="gap"><dgm:alg type="sp"/></dgm:layoutNode>
    </dgm:forEach>
  </dgm:forEach>
</dgm:layoutNode>"#;
const STEPS_SHOWN: &str = "
row doc
  step a rect
  gap a-sib
  step b rect
  gap b-sib
  step c rect
";

/// The boxes of [`STEPS`]: three boxes and two gaps are four boxes wide; no box is higher than the
/// frame, and each is in the middle of its height.
fn steps(w: f64, h: f64) -> Vec<[f64; 4]> {
    let (step, high) = (w / 4.0, (w / 4.0 * 0.6).min(h));
    (0..3).map(|i| [f64::from(i) * 1.5 * step, (h - high) / 2.0, step, high]).collect()
}

#[test]
fn boxes_in_a_row_share_its_length() {
    // 400 x 300: boxes of 100 x 60; the second frame has room for 90 of 120, the third is narrow.
    let graphic = Graphic::new(STEPS, THREE_POINTS, STEPS_SHOWN);
    graphic.check(steps, [400.0, 300.0], &[[800.0, 90.0], [200.0, 300.0], [600.0, 400.0]]);
    // The same from the right.
    let set = r#"presName="row">"#;
    let from_right = graphic.data_with(set, &format!(r#"{set}<dgm:presLayoutVars><dgm:dir val="rev"/></dgm:presLayoutVars>"#));
    let mirrored = |w: f64, h: f64| -> Vec<[f64; 4]> {
        let boxes = steps(w, h).into_iter();
        boxes.map(|[x, y, wide, high]| [w - x - wide, y, wide, high]).collect()
    };
    from_right.check(mirrored, [400.0, 300.0], &[[800.0, 90.0], [200.0, 300.0]]);
}

/// Boxes in a row with an arrow in each gap, a quarter of the gap from each box.
const ARROWS: &str = r#"
<dgm:layoutNode name="row">
  <dgm:alg type="lin"/>
  <dgm:constrLst>
    <dgm:constr type="w" for="ch" forName="step" refType="w"/>
    <dgm:constr type="w" for="ch" forName="arrow" refType="w" refFor="ch" refForName="step" fact="0.5"/>
    <dgm:constr type="h" for="ch" forName="arrow" refType="w" refFor="ch" refForName="step" fact="0.2"/>
  </dgm:constrLst>
  <dgm:layoutNode name="step">
    <dgm:alg type="tx"/>
    <dgm:constrLst><dgm:constr type="h" refType="w" fact="0.6"/></dgm:constrLst>
  </dgm:layoutNode>
  <dgm:layoutNode name="arrow">
    <dgm:alg type="conn"><dgm:param type="begPts" val="auto"/><dgm:param type="endPts" val="auto"/></dgm:alg>
    <dgm:constrLst>
      <dgm:constr type="begPad" refType="connDist" fact="0.25"/>
      <dgm:constr type="endPad" refType="connDist" fact="0.25"/>
    </dgm:constrLst>
  </dgm:layoutNode>
</dgm:layoutNode>"#;
const ARROWS_SHOWN: &str = "
row doc
  step a rect
  arrow a-sib rect
  step b rect
  arrow b-sib rect
  step c rect
";

fn arrows(w: f64, h: f64) -> Vec<[f64; 4]> {
    let (step, steps) = (w / 4.0, steps(w, h));
    // The gap is half a box, and the arrow half the gap.
    let arrow = |i: usize| [steps[i][0] + 1.125 * step, (h - 0.2 * step) / 2.0, 0.25 * step, 0.2 * step];
    vec![steps[0], arrow(0), steps[1], arrow(1), steps[2]]
}

#[test]
fn arrows_between_boxes_keep_their_distance() {
    Graphic::new(ARROWS, THREE_POINTS, ARROWS_SHOWN).check(arrows, [400.0, 300.0], &[[800.0, 90.0], [200.0, 300.0]]);
}

/// Rows from the top, a tenth of a row apart, each a title of 0.3 of the width and a text of 0.7.
const ROWS: &str = r#"
<dgm:layoutNode name="rows">
  <dgm:alg type="lin"><dgm:param type="linDir" val="fromT"/></dgm:alg>
  <dgm:constrLst>
    <dgm:constr type="h" for="ch" forName="row" refType="h"/>
    <dgm:constr type="h" for="ch" forName="gap" refType="h" refFor="ch" refForName="row" fact="0.1"/>
    <dgm:constr type="w" for="des" forName="title" refType="w" fact="0.3"/>
    <dgm:constr type="w" for="des" forName="body" refType="w" fact="0.7"/>
  </dgm:constrLst>
  <dgm:layoutNode name="row">
    <dgm:alg type="lin"/>
    <dgm:layoutNode name="title"><dgm:alg type="tx"/></dgm:layoutNode>
    <dgm:layoutNode name="body"><dgm:alg type="tx"/></dgm:layoutNode>
  </dgm:layoutNode>
  <dgm:layoutNode name="gap"><dgm:alg type="sp"/></dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn rows_of_two_boxes_share_the_height() {
    let shown = "
rows doc
  row a
    title a rect
    body a rect
  gap a-sib
  row b
    title b rect
    body b rect
";
    let rows = |w: f64, h: f64| {
        let row = h / 2.1;
        let title_and_body = |y: f64| [[0.0, y, 0.3 * w, row], [0.3 * w, y, 0.7 * w, row]];
        [title_and_body(0.0), title_and_body(1.1 * row)].concat()
    };
    Graphic::new(ROWS, "doc\n  a\n  b", shown).check(rows, [300.0, 210.0], &[[600.0, 105.0], [150.0, 420.0]]);
}

/// Round seals side by side: each a part of its own that stays as high as wide.
const SEALS: &str = r#"
<dgm:layoutNode name="row">
  <dgm:alg type="lin"/>
  <dgm:constrLst><dgm:constr type="w" for="ch" forName="seal" refType="w"/></dgm:constrLst>
  <dgm:layoutNode name="seal">
    <dgm:alg type="composite"><dgm:param type="ar" val="1"/></dgm:alg>
    <dgm:constrLst>
      <dgm:constr type="w" for="ch" forName="disc" refType="w"/>
      <dgm:constr type="h" for="ch" forName="disc" refType="h"/>
    </dgm:constrLst>
    <dgm:layoutNode name="disc"><dgm:alg type="tx"/></dgm:layoutNode>
  </dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn parts_of_a_fixed_shape_stand_together_in_the_middle_of_a_row() {
    let shown = "
row doc
  seal a
    disc a ellipse
  seal b
    disc b ellipse
";
    let seals = |w: f64, h: f64| {
        let side = (w / 2.0).min(h);
        let y = (h - side) / 2.0;
        vec![[w / 2.0 - side, y, side, side], [w / 2.0, y, side, side]]
    };
    Graphic::new(SEALS, "doc\n  a\n  b", shown).check(seals, [300.0, 200.0], &[[600.0, 100.0], [100.0, 300.0]]);
}

/// Boxes of a height that their place in the row chooses, in a row of a gap that their number and
/// what is under them choose.
const CHOICES: &str = r#"
<dgm:layoutNode name="row">
  <dgm:alg type="lin"/>
  <dgm:choose name="number">
    <dgm:if name="few" axis="ch" ptType="node" func="cnt" op="lt" val="3">
      <dgm:constrLst><dgm:constr type="w" for="ch" forName="gap" refType="w"/></dgm:constrLst>
    </dgm:if>
    <dgm:if name="deep" axis="des" ptType="node" func="maxDepth" op="gte" val="2">
      <dgm:constrLst><dgm:constr type="w" for="ch" forName="gap" refType="w" fact="0.5"/></dgm:constrLst>
    </dgm:if>
    <dgm:else name="flat"/>
  </dgm:choose>
  <dgm:constrLst><dgm:constr type="w" for="ch" forName="step" refType="w"/></dgm:constrLst>
  <dgm:layoutNode name="step">
    <dgm:alg type="tx"/>
    <dgm:choose name="place">
      <dgm:if name="first" axis="self" ptType="node" func="pos" op="equ" val="1">
        <dgm:constrLst><dgm:constr type="h" refType="w" fact="0.6"/></dgm:constrLst>
      </dgm:if>
      <dgm:if name="last" axis="self" ptType="node" func="revPos" op="equ" val="1">
        <dgm:constrLst><dgm:constr type="h" refType="w" fact="0.2"/></dgm:constrLst>
      </dgm:if>
      <dgm:else name="other"><dgm:constrLst><dgm:constr type="h" refType="w" fact="0.4"/></dgm:constrLst></dgm:else>
    </dgm:choose>
  </dgm:layoutNode>
  <dgm:layoutNode name="gap"><dgm:alg type="sp"/></dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn choices_follow_the_number_the_place_and_the_depth_of_points() {
    let points = "
doc
  a
    a1
  b
  c
";
    let chosen = |w: f64, h: f64| -> Vec<[f64; 4]> {
        let step = w / 4.0;
        let high = [0.6 * step, 0.4 * step, 0.2 * step];
        (0..3).zip(high).map(|(i, high)| [1.5 * step * f64::from(i), (h - high) / 2.0, step, high]).collect()
    };
    Graphic::new(CHOICES, points, STEPS_SHOWN).check(chosen, [400.0, 300.0], &[[800.0, 200.0], [200.0, 300.0]]);
}

/// A roof on a hall of pillars on a base: 0.3, 0.6 and 0.1 of the height.
const TEMPLE: &str = r#"
<dgm:layoutNode name="temple">
  <dgm:alg type="composite"/>
  <dgm:constrLst>
    <dgm:constr type="w" for="ch" forName="roof" refType="w"/>
    <dgm:constr type="h" for="ch" forName="roof" refType="h" fact="0.3"/>
    <dgm:constr type="t" for="ch" forName="hall" refType="b" refFor="ch" refForName="roof"/>
    <dgm:constr type="w" for="ch" forName="hall" refType="w"/>
    <dgm:constr type="h" for="ch" forName="hall" refType="h" fact="0.6"/>
    <dgm:constr type="b" for="ch" forName="base" refType="h"/>
    <dgm:constr type="w" for="ch" forName="base" refType="w"/>
    <dgm:constr type="h" for="ch" forName="base" refType="h" fact="0.1"/>
    <dgm:constr type="w" for="des" forName="pillar" refType="w"/>
  </dgm:constrLst>
  <dgm:layoutNode name="roof"><dgm:alg type="tx"/></dgm:layoutNode>
  <dgm:layoutNode name="hall">
    <dgm:alg type="lin"/>
    <dgm:layoutNode name="pillar"><dgm:alg type="tx"/></dgm:layoutNode>
  </dgm:layoutNode>
  <dgm:layoutNode name="base"><dgm:alg type="sp"/></dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn parts_stand_where_their_constraints_put_them() {
    let points = "
doc
  a
    a1
    a2
    a3
";
    let shown = "
temple doc
  roof a rect
  hall a
    pillar a1 rect
    pillar a2 rect
    pillar a3 rect
  base a rect
";
    let temple = |w: f64, h: f64| {
        let pillar = |i: f64| [i * w / 3.0, 0.3 * h, w / 3.0, 0.6 * h];
        vec![[0.0, 0.0, w, 0.3 * h], pillar(0.0), pillar(1.0), pillar(2.0), [0.0, 0.9 * h, w, 0.1 * h]]
    };
    Graphic::new(TEMPLE, points, shown).check(temple, [300.0, 200.0], &[[600.0, 100.0], [150.0, 400.0]]);
}

/// Two tiles in opposite corners and one in the middle, in a box half as wide again as high.
const TILES: &str = r#"
<dgm:layoutNode name="tiles">
  <dgm:alg type="composite"><dgm:param type="ar" val="1.5"/></dgm:alg>
  <dgm:constrLst>
    <dgm:constr type="l" for="ch" forName="first"/>
    <dgm:constr type="t" for="ch" forName="first"/>
    <dgm:constr type="w" for="ch" forName="first" refType="w" fact="0.4"/>
    <dgm:constr type="h" for="ch" forName="first" refType="h" fact="0.4"/>
    <dgm:constr type="r" for="ch" forName="second" refType="w"/>
    <dgm:constr type="b" for="ch" forName="second" refType="h"/>
    <dgm:constr type="w" for="ch" forName="second" refType="w" refFor="ch" refForName="first"/>
    <dgm:constr type="h" for="ch" forName="second" refType="h" refFor="ch" refForName="first"/>
    <dgm:constr type="ctrX" for="ch" forName="middle" refType="w" fact="0.5"/>
    <dgm:constr type="ctrY" for="ch" forName="middle" refType="h" fact="0.5"/>
    <dgm:constr type="w" for="ch" forName="middle" refType="w" fact="0.1"/>
    <dgm:constr type="h" for="ch" forName="middle" refType="h" fact="0.1"/>
  </dgm:constrLst>
  <dgm:layoutNode name="first"><dgm:alg type="tx"/></dgm:layoutNode>
  <dgm:layoutNode name="second"><dgm:alg type="tx"/></dgm:layoutNode>
  <dgm:layoutNode name="middle"><dgm:alg type="tx"/></dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn a_part_of_a_fixed_shape_is_cut_to_it_and_centred() {
    let shown = "
tiles doc
  first a rect
  second b rect
  middle c rect
";
    let tiles = |w: f64, h: f64| {
        let (wide, high) = (w.min(1.5 * h), h.min(w / 1.5));
        let tile = |x: f64, y: f64, of: f64| [(w - wide) / 2.0 + x * wide, (h - high) / 2.0 + y * high, of * wide, of * high];
        vec![tile(0.0, 0.0, 0.4), tile(0.6, 0.6, 0.4), tile(0.45, 0.45, 0.1)]
    };
    Graphic::new(TILES, THREE_POINTS, shown).check(tiles, [300.0, 200.0], &[[600.0, 150.0], [150.0, 300.0]]);
}

/// Spots on a circle, at most a fifth of the frame's width large, 0.4 of a spot from the next one,
/// with a link between two.
const RING: &str = r#"
<dgm:layoutNode name="ring">
  <dgm:alg type="cycle"><dgm:param type="stAng" val="0"/><dgm:param type="spanAng" val="360"/></dgm:alg>
  <dgm:constrLst>
    <dgm:constr type="w" for="ch" forName="spot" refType="w" fact="0.2"/>
    <dgm:constr type="h" for="ch" forName="spot" refType="w" refFor="ch" refForName="spot"/>
    <dgm:constr type="sibSp" refType="w" refFor="ch" refForName="spot" fact="0.4"/>
    <dgm:constr type="w" for="ch" forName="link" refType="w" refFor="ch" refForName="spot" fact="0.25"/>
    <dgm:constr type="h" for="ch" forName="link" refType="w" refFor="ch" refForName="spot" fact="0.1"/>
  </dgm:constrLst>
  <dgm:layoutNode name="spot"><dgm:alg type="tx"/></dgm:layoutNode>
  <dgm:layoutNode name="link"><dgm:alg type="conn"/></dgm:layoutNode>
</dgm:layoutNode>"#;
const RING_POINTS: &str = "
doc
  a
  b
  c
  d
";
const RING_SHOWN: &str = "
ring doc
  spot a rect
  link a-sib rect
  spot b rect
  link b-sib rect
  spot c rect
  link c-sib rect
  spot d rect
  link d-sib rect
";

/// The radius of a circle of four spots one large, whose neighbours' middles are 1.4 apart.
const RADIUS: f64 = 1.4 * std::f64::consts::FRAC_1_SQRT_2;

/// The boxes of [`RING`] with spots of a size, in the middle of a frame.
fn ring(w: f64, h: f64, spot: f64) -> Vec<[f64; 4]> {
    let around = |eighth: i32, wide: f64, high: f64| {
        let angle = std::f64::consts::FRAC_PI_4 * f64::from(eighth);
        let (x, y) = (w / 2.0 + RADIUS * spot * angle.sin(), h / 2.0 - RADIUS * spot * angle.cos());
        [x - wide / 2.0, y - high / 2.0, wide, high]
    };
    (0..4).flat_map(|i| [around(2 * i, spot, spot), around(2 * i + 1, 0.25 * spot, 0.1 * spot)]).collect()
}

#[test]
fn a_ring_is_as_large_as_the_frame_and_its_constraints_allow() {
    let graphic = Graphic::new(RING, RING_POINTS, RING_SHOWN);
    // The ring is two radii and a spot high; a fifth of the width limits it in a high frame.
    let limited = |w: f64, h: f64| ring(w, h, (0.2 * w).min(h / (2.0 * RADIUS + 1.0)));
    graphic.check(limited, [300.0, 300.0], &[[600.0, 300.0], [200.0, 400.0], [400.0, 100.0]]);
}

#[test]
fn a_ring_in_a_part_of_a_fixed_shape_may_use_its_two_sides() {
    let layout = format!(
        r#"<dgm:layoutNode name="square"><dgm:alg type="composite"><dgm:param type="ar" val="1"/></dgm:alg>{}</dgm:layoutNode>"#,
        RING.replace(r#"forName="spot" refType="w" refFor="ch" refForName="spot"/>"#, r#"forName="spot" refType="h" fact="0.2"/>"#)
    );
    let shown = format!("square doc\n{}", RING_SHOWN.trim_start().lines().map(|line| format!("  {line}\n")).collect::<String>());
    let squared = |w: f64, h: f64| ring(w, h, 0.2 * w.min(h));
    Graphic::new(&layout, RING_POINTS, &shown).check(squared, [300.0, 300.0], &[[600.0, 300.0], [200.0, 400.0]]);
}

/// A box over two others, 0.4 of a box above them; they are 0.2 of a box apart, and lines join them.
const TREE: &str = r#"
<dgm:layoutNode name="tree">
  <dgm:alg type="hierChild"><dgm:param type="linDir" val="fromL"/></dgm:alg>
  <dgm:constrLst>
    <dgm:constr type="w" for="des" forName="box" refType="w"/>
    <dgm:constr type="h" for="des" forName="box" refType="w" refFor="des" refForName="box" fact="0.5"/>
    <dgm:constr type="w" for="des" forName="leaf" refType="w" refFor="des" refForName="box"/>
    <dgm:constr type="h" for="des" forName="leaf" refType="h" refFor="des" refForName="box"/>
    <dgm:constr type="sp" for="des" forName="branch" refType="w" refFor="des" refForName="box" fact="0.4"/>
    <dgm:constr type="sibSp" refType="w" refFor="des" refForName="box" fact="0.2"/>
    <dgm:constr type="sibSp" for="des" forName="below" refType="sibSp"/>
  </dgm:constrLst>
  <dgm:layoutNode name="branch">
    <dgm:alg type="hierRoot"/>
    <dgm:layoutNode name="box"><dgm:alg type="tx"/></dgm:layoutNode>
    <dgm:layoutNode name="below">
      <dgm:alg type="hierChild"/>
      <dgm:layoutNode name="line"><dgm:alg type="conn"><dgm:param type="dim" val="1D"/></dgm:alg></dgm:layoutNode>
      <dgm:layoutNode name="twig"><dgm:alg type="hierRoot"/><dgm:layoutNode name="leaf"><dgm:alg type="tx"/></dgm:layoutNode></dgm:layoutNode>
    </dgm:layoutNode>
  </dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn a_tree_is_as_large_as_the_frame_allows() {
    let points = "
doc
  a
    b
    c
";
    let shown = "
tree doc
  branch a
    box a rect
    below a
      line b-par rect
      twig b
        leaf b rect
      line c-par rect
      twig c
        leaf c rect
";
    let tree = |w: f64, h: f64| {
        // Two boxes and their gap are 2.2 boxes wide; two rows and the gap between 1.4 high.
        let one = (w / 2.2).min(h / 1.4);
        let at = |x: f64, y: f64, wide: f64, high: f64| [w / 2.0 + x * one, h / 2.0 + (y - 0.7) * one, wide * one, high * one];
        vec![at(-0.5, 0.0, 1.0, 0.5), at(-0.6, 0.5, 0.6, 0.4), at(-1.1, 0.9, 1.0, 0.5), at(0.0, 0.5, 0.6, 0.4), at(0.1, 0.9, 1.0, 0.5)]
    };
    Graphic::new(TREE, points, shown).check(tree, [440.0, 400.0], &[[440.0, 140.0], [660.0, 600.0], [110.0, 600.0]]);
}

/// A pyramid, its base at the bottom.
const PYRAMID: &str = r#"
<dgm:layoutNode name="pyramid">
  <dgm:alg type="pyra">
    <dgm:param type="linDir" val="fromB"/>
    <dgm:param type="txDir" val="fromT"/>
    <dgm:param type="pyraLvlNode" val="slope"/>
  </dgm:alg>
  <dgm:layoutNode name="level">
    <dgm:alg type="composite"/>
    <dgm:layoutNode name="slope"><dgm:alg type="tx"/></dgm:layoutNode>
  </dgm:layoutNode>
</dgm:layoutNode>"#;
const PYRAMID_SHOWN: &str = "
pyramid doc
  level a
    slope a trapezoid
  level b
    slope b trapezoid
  level c
    slope c trapezoid
";

#[test]
fn the_sides_of_a_pyramid_stay_straight() {
    let upright = Graphic::new(PYRAMID, THREE_POINTS, PYRAMID_SHOWN);
    let inverted =
        Graphic::new(PYRAMID, THREE_POINTS, &PYRAMID_SHOWN.replace("trapezoid", "trapezoid 180")).layout_with(r#"val="fromB""#, r#"val="fromT""#);
    // The width of the pyramid at a share of its height from the top.
    let widths: [fn(f64) -> f64; 2] = [|at| at, |at| 1.0 - at];
    for (graphic, width) in [upright, inverted].iter().zip(widths) {
        let level = |i: i32| (f64::from(i) / 3.0, f64::from(i + 1) / 3.0);
        let levels = |w: f64, h: f64| -> Vec<[f64; 4]> {
            let levels = (0..3).map(level).map(|(top, bottom)| (top * h, w * width(top).max(width(bottom))));
            levels.map(|(y, wide)| [(w - wide) / 2.0, y, wide, h / 3.0]).collect()
        };
        let frames = [[600.0, 150.0], [120.0, 300.0]];
        graphic.check(levels, [300.0, 300.0], &frames);
        for [w, h] in frames {
            let out = graphic.laid_out(&graphic.drawing(&levels(300.0, 300.0), None), [w, h]);
            for (i, item) in (0..3).zip(&out) {
                let Item::Path { segs, .. } = item else { panic!("{item:?}") };
                let (top, bottom) = level(i);
                // Its four corners are on the sides of the pyramid, and it has no others.
                let on_sides = [top, bottom].map(|at| [-0.5, 0.5].map(|side| [w / 2.0 + side * w * width(at), at * h])).concat();
                let same = |a: &[f64; 2], b: &[f64; 2]| (a[0] - b[0]).abs() < 0.05 && (a[1] - b[1]).abs() < 0.05;
                let found = corners(segs);
                assert!(on_sides.iter().all(|a| found.iter().any(|b| same(a, b))), "{w} x {h}, level {i}: {found:?} for {on_sides:?}");
                assert!(found.iter().all(|a| on_sides.iter().any(|b| same(a, b))), "{w} x {h}, level {i}: {found:?} for {on_sides:?}");
            }
        }
    }
}

/// One box as large as the frame.
const BANNER: &str = r#"
<dgm:layoutNode name="row">
  <dgm:alg type="lin"/>
  <dgm:constrLst>
    <dgm:constr type="w" for="ch" forName="banner" refType="w"/>
    <dgm:constr type="h" for="ch" forName="banner" refType="h"/>
  </dgm:constrLst>
  <dgm:layoutNode name="banner"><dgm:alg type="tx"/></dgm:layoutNode>
</dgm:layoutNode>"#;

#[test]
fn level_text_of_a_quarter_turned_box_fills_its_new_box() {
    let graphic = Graphic::new(BANNER, "doc\n  a", "row doc\n  banner a rect 90");
    let banner = |w: f64, h: f64| vec![[0.0, 0.0, w, h]];
    graphic.check(banner, [200.0, 100.0], &[[400.0, 100.0], [100.0, 300.0]]);
    // The body turns its text back; the box before its turn is 100 wide and 200 high.
    let body = r#"</dsp:spPr><dsp:txBody><a:bodyPr rot="-5400000" lIns="0" tIns="0" rIns="0" bIns="0"/><a:p><a:r><a:rPr sz="1000"/><a:t>Text</a:t></a:r></a:p></dsp:txBody>"#;
    let drawing = graphic.drawing(&banner(200.0, 100.0), Some([200.0, 100.0])).replace("</dsp:spPr>", body);
    // Its size follows the side that grows less: one that stays, then one that halves.
    for (frame, size) in [([400.0, 100.0], 10.0_f32), ([100.0, 300.0], 5.0)] {
        let out = graphic.laid_out(&drawing, frame);
        let Some(Item::Text { rect: [x, y, w, _], size: found, .. }) = out.iter().find(|i| matches!(i, Item::Text { .. })) else { panic!("{out:?}") };
        let off = [*x, *y, *w - frame[0] as f32, *found - size];
        assert!(off.iter().all(|off| off.abs() < 0.05), "{frame:?}: {out:?}");
    }
}

#[test]
fn a_definition_not_known_in_full_leaves_the_scaled_drawing() {
    let graphic = || Graphic::new(STEPS, THREE_POINTS, STEPS_SHOWN);
    let made = Some([400.0, 300.0]);
    let drawing = graphic().drawing(&steps(400.0, 300.0), made);
    let own_height = r#"<dgm:constr type="h" refType="w" fact="0.6"/>"#;
    let gap = r#"refType="w" refFor="ch" refForName="step" fact="0.5"/>"#;
    let growing = r#"<dgm:constr type="userA" op="gte" refType="w"/><dgm:constr type="userA" refType="userA" fact="2"/>"#;
    for (why, graphic) in [
        ("an algorithm of another name", graphic().layout_with(r#"type="lin""#, r#"type="wave""#)),
        ("no algorithm", graphic().layout_with(r#"<dgm:alg type="lin"/>"#, "")),
        (
            "a direction of another name",
            graphic().layout_with(r#"<dgm:alg type="lin"/>"#, r#"<dgm:alg type="lin"><dgm:param type="linDir" val="up"/></dgm:alg>"#),
        ),
        ("a height from the size of the text", graphic().layout_with(own_height, r#"<dgm:constr type="h" refType="primFontSz" fact="0.5"/>"#)),
        ("a height in a unit", graphic().layout_with(own_height, r#"<dgm:constr type="h" val="20"/>"#)),
        ("a condition of another name", graphic().layout_with(r#"func="var" arg="dir""#, r#"func="weekday""#)),
        ("a variable of another name", graphic().layout_with(r#"arg="dir""#, r#"arg="mood""#)),
        ("a size that grows from itself", graphic().layout_with(gap, &format!("{gap}{growing}"))),
        ("a layout node named twice", graphic().layout_with("</dgm:varLst>", r#"</dgm:varLst><dgm:layoutNode name="step"/>"#)),
        ("a layout node that is not there", graphic().data_with(r#"presName="step""#, r#"presName="stride""#)),
        ("a box sized by hand", graphic().data_with(r#"presName="step""#, r#"presName="step" custScaleX="150000""#)),
        ("a shape of no point", graphic().data_with(r#"modelId="P1""#, r#"modelId="P9""#)),
        ("no connections", graphic().data_with("dgm:cxnLst>", "dgm:none>")),
    ] {
        graphic.check_scaled(why, &drawing);
    }
    // The graphic they were made from is laid out again; a box ten points off is not where it puts it.
    let mut boxes = steps(400.0, 300.0);
    assert_ne!(graphic().laid_out(&drawing, [700.0, 150.0]), graphic().scaled(&drawing, [700.0, 150.0]));
    boxes[1][0] += 10.0;
    graphic().check_scaled("a box that is somewhere else", &graphic().drawing(&boxes, made));
    // Sizes a person left as they were hold nothing up.
    let kept = graphic().data_with(r#"presName="step""#, r#"presName="step" custScaleX="100000" custLinFactX="0" custT="1""#);
    kept.check(steps, [400.0, 300.0], &[[800.0, 90.0]]);
}

#[test]
fn other_algorithms_not_known_in_full_leave_the_scaled_drawing() {
    let ring_boxes = ring(300.0, 300.0, 60.0);
    let height = r#"forName="spot" refType="w" refFor="ch" refForName="spot"/>"#;
    let two_lengths = Graphic::new(RING, RING_POINTS, RING_SHOWN).layout_with(height, r#"forName="spot" refType="h" fact="0.2"/>"#);
    two_lengths.check_scaled("a ring sized by both sides of the frame", &two_lengths.drawing(&ring_boxes, Some([300.0, 300.0])));
    let no_height = Graphic::new(RING, RING_POINTS, RING_SHOWN).layout_with(height, r#"forName="none" refType="w"/>"#);
    no_height.check_scaled("spots of no height", &no_height.drawing(&ring_boxes, Some([300.0, 300.0])));

    let ends = r#"<dgm:param type="endPts" val="auto"/>"#;
    let routed = Graphic::new(ARROWS, THREE_POINTS, ARROWS_SHOWN).layout_with(ends, &format!(r#"{ends}<dgm:param type="srcNode" val="step"/>"#));
    routed.check_scaled("arrows between nodes of their own", &routed.drawing(&arrows(400.0, 300.0), Some([400.0, 300.0])));

    let levels = [[100.0, 0.0, 100.0, 100.0], [50.0, 100.0, 200.0, 100.0], [0.0, 200.0, 300.0, 100.0]];
    let accents = Graphic::new(PYRAMID, THREE_POINTS, PYRAMID_SHOWN).layout_with(r#"val="slope""#, r#"val="other""#);
    accents.check_scaled("a pyramid of other shapes than its levels", &accents.drawing(&levels, Some([300.0, 300.0])));
}

#[test]
fn a_graphic_without_its_data_model_is_scaled() {
    let graphic = Graphic::new(STEPS, THREE_POINTS, STEPS_SHOWN);
    let text = graphic.drawing(&steps(400.0, 300.0), Some([400.0, 300.0]));
    let [drawing, layout] = [text.as_str(), graphic.layout.as_str()].map(|part| parse(part).unwrap().root);
    let out = items_laid_out(&drawing, None, Some(&layout), &THEME, 700.0, 150.0, &mut |_| None);
    assert_eq!(out, graphic.scaled(&text, [700.0, 150.0]));
}

#[test]
fn hostile_graphics_leave_the_scaled_drawing() {
    let graphic = || Graphic::new(STEPS, THREE_POINTS, STEPS_SHOWN);
    let drawing = graphic().drawing(&steps(400.0, 300.0), Some([400.0, 300.0]));
    let link = |link: &str| format!("{link}</dgm:cxnLst>");
    let fact = r#"fact="0.6""#;
    for (why, graphic) in [
        ("points under each other", graphic().data_with("</dgm:cxnLst>", &link(r#"<dgm:cxn srcId="a" destId="doc"/>"#))),
        ("boxes in each other", graphic().data_with("</dgm:cxnLst>", &link(r#"<dgm:cxn type="presParOf" srcId="P1" destId="P0"/>"#))),
        ("a box in two others", graphic().data_with("</dgm:cxnLst>", &link(r#"<dgm:cxn type="presParOf" srcId="P1" destId="P3"/>"#))),
        ("one id twice", graphic().data_with(r#"modelId="b""#, r#"modelId="a""#)),
        ("a size beyond all numbers", graphic().layout_with(fact, r#"fact="1e308""#)),
        ("a size less than none", graphic().layout_with(fact, r#"fact="-1e308""#)),
        ("an empty definition", graphic().layout_with(STEPS, "")),
        ("an empty data model", graphic().data_with("dgm:ptLst>", "dgm:none>")),
    ] {
        graphic.check_scaled(why, &drawing);
    }
    // Boxes in boxes, deeper than any graphic.
    let deep: String = (0..600).map(|i| format!("{}{}\n", "  ".repeat(i), if i == 0 { "row doc" } else { "banner a" })).collect();
    let deep = Graphic::new(BANNER, "doc\n  a", &format!("{deep}{}banner a rect", "  ".repeat(600))).layout_with(r#"type="tx""#, r#"type="lin""#);
    deep.check_scaled("boxes in boxes", &deep.drawing(&[[0.0, 0.0, 200.0, 100.0]], Some([200.0, 100.0])));
    // Frames of no size and of any.
    for side in [f64::NAN, f64::INFINITY, -5.0, 0.0, 1e-30, 1e30] {
        for frame in [[side, 100.0], [100.0, side], [side, side]] {
            let out = covered(&graphic().laid_out(&drawing, frame));
            assert!(out.len() == 3 && out.iter().flatten().all(|v| v.is_finite()), "{frame:?}: {out:?}");
        }
    }
}
