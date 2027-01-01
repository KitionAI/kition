// Copied from kition-sdk crates/kition-office-core/src/preset/diagrams.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The shapes that smart graphics and charts use and the Shapes menu of an Office program does not
//! offer: gears, a funnel, a swoosh, a folded two-way ribbon, tabs, and the marks of chart points.

use super::*;

/// A gear of `teeth` teeth: a body in the middle of the box, and on it teeth as high as `height` (of the
/// shorter side) and as wide in the middle, `slope` narrower on each side at the tip than at the body.
pub(super) fn gear(teeth: u32, w: f64, h: f64, height: f64, slope: f64) -> Geometry {
    let short = w.min(h);
    // Teeth higher than this would leave no body, and wider ones would run into each other.
    let (highest, steepest) = if teeth == 6 { (20000.0, 5358.0) } else { (20000.0, 2679.0) };
    let height = short * height.clamp(0.0, highest) / 1e5;
    let slope = short * slope.clamp(0.0, steepest) / 1e5;
    let centre = Point::new(w / 2.0, h / 2.0);
    let (rx, ry) = (w / 2.0 - height, h / 2.0 - height);
    let half = (height + slope) / 2.0;
    // Along the body, clockwise, to the next tooth.
    let around = |path: &mut Pb, to: Point| {
        let parameter = |point: Vec2| (point.y / ry.max(1e-9)).atan2(point.x / rx.max(1e-9)).to_degrees();
        let from = parameter(path.cur - centre);
        path.arc(rx, ry, from, (parameter(to.to_vec2()) - from).rem_euclid(360.0));
    };
    let mut start = None;
    let mut path = Pb::new();
    for tooth in 0..teeth {
        // The first tooth points up; the others follow clockwise.
        let angle = (-90.0 + 360.0 * f64::from(tooth) / f64::from(teeth)).to_radians();
        let out = Vec2::new(angle.cos(), angle.sin());
        let across = Vec2::new(-out.y, out.x);
        let foot = |side: f64| arrows::ellipse_intersection(rx, ry, (across * (side * half)).to_point(), out);
        let (first, second) = (foot(-1.0), foot(1.0));
        // The tooth stands on the chord between its feet.
        let along = (second - first) / (second - first).hypot().max(1e-9);
        let up = Vec2::new(along.y, -along.x) * height;
        let at = |point: Point| centre + point.to_vec2();
        match start {
            None => {
                start = Some(first);
                path.m(at(first).x, at(first).y);
            }
            Some(_) => around(&mut path, first),
        }
        for point in [first + up + along * slope, second + up - along * slope, second] {
            path.l(at(point).x, at(point).y);
        }
    }
    if let Some(first) = start {
        around(&mut path, first);
    }
    path.z();
    let inside = std::f64::consts::FRAC_1_SQRT_2;
    simple(path.take(), Rect::new(centre.x - rx * inside, centre.y - ry * inside, centre.x + rx * inside, centre.y + ry * inside), w, h)
}

/// A funnel: a wide round opening at the top, seen a little from above, whose walls come together to a
/// narrow outlet at the bottom.
pub(super) fn funnel(w: f64, h: f64) -> Geometry {
    let wall = w.min(h) / 20.0;
    let (rx, ry) = (w / 2.0, h / 4.0);
    // The outlet is as wide as a quarter of the opening, and as round.
    let (outlet_rx, outlet_ry) = (rx / 4.0, ry / 4.0);
    let outlet_y = h - outlet_ry;
    // The walls leave the opening a little below its widest line, where they touch the ellipse.
    let lean = ((rx - outlet_rx) / (outlet_y - ry).max(1e-9) * ry / rx.max(1e-9)).atan().to_degrees();
    let on = |angle: f64| Point::new(w / 2.0 + rx * angle.to_radians().cos(), ry + ry * angle.to_radians().sin());
    let outlet = |angle: f64| Point::new(w / 2.0 + outlet_rx * angle.to_radians().cos(), outlet_y + outlet_ry * angle.to_radians().sin());
    let (left, right) = (on(180.0 - lean), outlet(lean));
    let mut path = Pb::new();
    path.m(left.x, left.y).arc(rx, ry, 180.0 - lean, 180.0 + 2.0 * lean).l(right.x, right.y).arc(outlet_rx, outlet_ry, lean, 180.0 - 2.0 * lean).z();
    let (hole_rx, hole_ry) = ((rx - wall).max(0.0), (ry - wall).max(0.0));
    path.ellipse(w / 2.0, ry, hole_rx, hole_ry);
    let mut geometry = simple(path.take(), Rect::new(0.0, 0.0, w, h), w, h);
    if let Some(face) = geometry.paths.first_mut() {
        face.even_odd = true;
    }
    geometry
}

/// An arrow that sweeps up to the right from a point at the bottom left. `thickness` is how thick it
/// is where the head begins, of the height; `head` how long the head is, of the shorter side.
pub(super) fn swoosh(w: f64, h: f64, thickness: f64, head: f64) -> Geometry {
    let short = w.min(h);
    let thickness = h * thickness.clamp(1.0, 75000.0) / 1e5;
    let head = (short * head.max(0.0) / 1e5).min(w * 0.7);
    // The head points a little upwards, and stands out beside the shaft by an eighth of the shorter side.
    let tilt = (90.0f64 / 14.0).to_radians();
    let ear = short / 8.0;
    let neck_x = w - head;
    let across = |distance: f64| Vec2::new(tilt.tan() * distance, distance);
    let top_ear = Point::new(neck_x, 0.0);
    let top_neck = top_ear + across(ear);
    let bottom_neck = top_neck + across(thickness);
    let bottom_ear = bottom_neck + across(ear);
    let middle = top_ear + (bottom_ear - top_ear) / 2.0;
    let tip = Point::new(w, middle.y - (w - middle.x) * tilt.tan());
    let mut path = Pb::new();
    path.m(0.0, h)
        .q(w / 6.0, top_neck.y + (h - top_neck.y) / 3.0, top_neck.x, top_neck.y)
        .l(top_ear.x, top_ear.y)
        .l(tip.x, tip.y)
        .l(bottom_ear.x, bottom_ear.y)
        .l(bottom_neck.x, bottom_neck.y)
        .q(w / 4.0, bottom_neck.y + (h - bottom_neck.y) / 3.0, 0.0, h)
        .z();
    simple(path.take(), Rect::new(0.0, 0.0, w, h), w, h)
}

/// A ribbon folded once in the middle: its left half ends in an arrow to the left, and its right half,
/// lower by `drop`, in one to the right. `thickness` is that of the band and `drop` the step, both of
/// the height; `head` is the length of the arrowheads, of the shorter side.
pub(super) fn two_way_ribbon(w: f64, h: f64, thickness: f64, head: f64, drop: f64) -> Geometry {
    let short = w.min(h);
    let drop = drop.clamp(0.0, 33333.0) / 1e5;
    let band = h * thickness.clamp(0.0, 1e5 * (1.0 - drop)) / 1e5;
    let drop = h * drop;
    // Half the width of the fold, and how round its edges are.
    let fold = w / 32.0;
    let round = (drop / 4.0).min(short / 12.0);
    let head = (short * head.max(0.0) / 1e5).min(w / 2.0 - fold);
    let arrow = h - drop;
    let (middle, left_y, right_y) = (w / 2.0, arrow / 2.0, drop + arrow / 2.0);
    let (left_top, left_bottom) = (left_y - band / 2.0, left_y + band / 2.0);
    let (right_top, right_bottom) = (right_y - band / 2.0, right_y + band / 2.0);
    let left = |path: &mut Pb| {
        path.l(head, left_bottom).l(head, arrow).l(0.0, left_y).l(head, 0.0).l(head, left_top).l(middle, left_top);
    };
    // The left half in front, whose end turns over to the back at the fold.
    let mut front = Pb::new();
    front.m(middle - fold, left_bottom);
    left(&mut front);
    front.arc(fold, round, 270.0, 180.0).l(middle, right_top.max(left_top + 2.0 * round));
    front.arc(fold, round, 270.0, -90.0).z();
    // The right half, which comes out from behind it.
    let mut back = Pb::new();
    back.m(middle, right_top)
        .l(w - head, right_top)
        .l(w - head, drop)
        .l(w, right_y)
        .l(w - head, h)
        .l(w - head, right_bottom)
        .l(middle, right_bottom)
        .arc(fold, round, 90.0, 90.0)
        .l(middle - fold, right_top + round)
        .arc(fold, round, 180.0, 90.0)
        .z();
    // What is seen of the back between the two.
    let mut turn = Pb::new();
    turn.m(middle + fold, left_top + round)
        .arc(fold, round, 0.0, 90.0)
        .arc(fold, round, 270.0, -90.0)
        .l(middle - fold, right_top + round)
        .arc(fold, round, 180.0, 90.0)
        .l(middle + fold, right_top)
        .z();
    let mut faces = fill_only(front.take());
    faces.path.extend(back.take());
    let mut shaded = shade(turn.take(), FillMode::DarkenLess);
    shaded.stroke = false;
    let mut outline = Pb::new();
    outline.m(middle - fold, left_bottom);
    left(&mut outline);
    outline
        .arc(fold, round, 270.0, 180.0)
        .arc(fold, round, 270.0, -90.0)
        .l(middle - fold, right_bottom - round)
        .arc(fold, round, 180.0, -90.0)
        .l(w - head, right_bottom)
        .l(w - head, h)
        .l(w, right_y)
        .l(w - head, drop)
        .l(w - head, right_top)
        .l(middle + fold, right_top)
        .l(middle + fold, left_top + round);
    Geometry {
        paths: vec![faces, shaded, stroke_only(outline.take())],
        text_rect: Rect::new(head, left_top, w - head, right_bottom),
        handles: vec![],
        sites: mid_sites(w, h),
    }
}

/// The marks at the four corners of a chart or a table: triangles, quarters of a circle or squares, as
/// large as a twentieth of the diagonal.
pub(super) fn tabs(name: &str, w: f64, h: f64) -> Geometry {
    let size = w.hypot(h) / 20.0;
    let mut path = Pb::new();
    for (x, y) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)] {
        let (dx, dy) = (if x > 0.0 { -size } else { size }, if y > 0.0 { -size } else { size });
        match name {
            "cornerTabs" => {
                path.poly(&[(x, y), (x + dx, y), (x, y + dy)]);
            }
            "squareTabs" => {
                path.poly(&[(x, y), (x + dx, y), (x + dx, y + dy), (x, y + dy)]);
            }
            _ => {
                // From the side to the top or the bottom, around the corner.
                let sweep = if (dx > 0.0) == (dy > 0.0) { 90.0 } else { -90.0 };
                path.m(x, y).l(x + dx, y).arc(size, size, if dx > 0.0 { 0.0 } else { 180.0 }, sweep).z();
            }
        }
    }
    simple(path.take(), Rect::new(size, size, (w - size).max(size), (h - size).max(size)), w, h)
}

/// The marks of a chart's points: a filled box without a line, and the lines of a plus, a cross or a star.
pub(super) fn chart_mark(name: &str, w: f64, h: f64) -> Geometry {
    let mut lines = Pb::new();
    if name != "chartPlus" {
        lines.m(0.0, 0.0).l(w, h).m(w, 0.0).l(0.0, h);
    }
    if name != "chartX" {
        lines.m(w / 2.0, 0.0).l(w / 2.0, h);
    }
    if name == "chartPlus" {
        lines.m(0.0, h / 2.0).l(w, h / 2.0);
    }
    Geometry {
        paths: vec![fill_only(corner_rect(w, h, [Corner::Square; 4])), stroke_only(lines.take())],
        text_rect: Rect::new(0.0, 0.0, w, h),
        handles: vec![],
        sites: mid_sites(w, h),
    }
}

/// A trapezoid whose top is shorter by `left` on one side and by `right` on the other, of the shorter side.
pub(super) fn uneven_trapezoid(w: f64, h: f64, left: f64, right: f64) -> Geometry {
    let short = w.min(h);
    let inset = |value: f64| (short * value.max(0.0) / 1e5).min(w / 2.0);
    let (left, right) = (inset(left), inset(right));
    let path = Pb::new().poly(&[(0.0, h), (left, 0.0), (w - right, 0.0), (w, h)]).take();
    let top = h / 3.0 * (left.max(right) / (w / 2.0).max(1e-9)).min(1.0);
    simple(path, Rect::new(left / 2.0, top, w - right / 2.0, h), w, h)
}

/// A triangle that points down, with a line across it near its tip.
pub(super) fn offline_storage(w: f64, h: f64) -> Geometry {
    let triangle = Pb::new().poly(&[(0.0, 0.0), (w, 0.0), (w / 2.0, h)]).take();
    let line = Pb::new().m(w * 0.4, h * 0.8).l(w * 0.6, h * 0.8).take();
    let mut geometry = simple(triangle, Rect::new(w / 4.0, 0.0, w * 0.75, h / 2.0), w, h);
    geometry.paths.push(stroke_only(line));
    geometry
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::ParamCurve;

    fn filled(geometry: &Geometry, x: f64, y: f64) -> bool {
        geometry.paths.iter().filter(|sub| sub.fill != FillMode::None).any(|sub| {
            let winding = sub.path.winding(Point::new(x, y));
            if sub.even_odd { winding % 2 != 0 } else { winding != 0 }
        })
    }

    #[test]
    fn a_gear_has_its_teeth_around_a_round_body() {
        for (name, teeth) in [("gear6", 6u32), ("gear9", 9)] {
            let gear = super::super::build(name, 200.0, 200.0, &[]).unwrap();
            // Around the circle halfway up the teeth, tooth and gap take turns, the first tooth at the top.
            let height = if teeth == 6 { 30.0 } else { 20.0 };
            let radius = 100.0 - height / 2.0;
            let at = |turn: f64| {
                let angle = (turn * 360.0 - 90.0).to_radians();
                filled(&gear, 100.0 + radius * angle.cos(), 100.0 + radius * angle.sin())
            };
            for tooth in 0..teeth {
                let middle = f64::from(tooth) / f64::from(teeth);
                assert!(at(middle), "{name}: tooth {tooth}");
                assert!(!at(middle + 0.5 / f64::from(teeth)), "{name}: gap after {tooth}");
            }
            assert!(filled(&gear, 100.0, 100.0));
            let bounds = gear.outline().bounding_box();
            assert!(bounds.y0 >= 0.0 && bounds.y0 < 3.0, "{name}: {bounds:?}");
            assert!(bounds.x0 >= 0.0 && bounds.x1 <= 200.0 && bounds.y1 <= 200.0, "{name}: {bounds:?}");
        }
    }

    #[test]
    fn the_teeth_of_a_gear_follow_its_adjustments() {
        let low = super::super::build("gear6", 200.0, 200.0, &[5000.0, 0.0]).unwrap();
        let high = super::super::build("gear6", 200.0, 200.0, &[20000.0, 0.0]).unwrap();
        // Between two teeth the body reaches out as far as the teeth are low.
        assert!(filled(&low, 185.0, 100.0) && !filled(&high, 185.0, 100.0));
        // With no slope a tooth is as wide at its tip; with one it narrows.
        let sloped = super::super::build("gear6", 200.0, 200.0, &[20000.0, 5358.0]).unwrap();
        assert!(filled(&high, 117.0, 5.0) && !filled(&sloped, 117.0, 5.0));
    }

    #[test]
    fn a_funnel_is_open_at_the_top_and_narrow_at_the_bottom() {
        let funnel = super::super::build("funnel", 200.0, 200.0, &[]).unwrap();
        assert!(!filled(&funnel, 100.0, 50.0), "the opening");
        assert!(filled(&funnel, 100.0, 95.0) && filled(&funnel, 100.0, 195.0) && filled(&funnel, 3.0, 50.0));
        assert!(!filled(&funnel, 20.0, 190.0) && !filled(&funnel, 180.0, 190.0));
        let bounds = funnel.outline().bounding_box();
        assert!((bounds.width() - 200.0).abs() < 0.1 && (bounds.height() - 200.0).abs() < 0.1, "{bounds:?}");
    }

    #[test]
    fn a_swoosh_runs_from_the_bottom_left_to_a_head_at_the_right() {
        let swoosh = super::super::build("swooshArrow", 200.0, 100.0, &[]).unwrap();
        let bounds = swoosh.outline().bounding_box();
        assert!(bounds.x0.abs() < 1e-6 && (bounds.x1 - 200.0).abs() < 1e-6 && (bounds.y1 - 100.0).abs() < 1e-6, "{bounds:?}");
        assert!(!filled(&swoosh, 100.0, 95.0) && !filled(&swoosh, 20.0, 20.0));
        let long = super::super::build("swooshArrow", 200.0, 100.0, &[25000.0, 60000.0]).unwrap();
        assert!(filled(&long, 142.0, 8.0) && !filled(&swoosh, 142.0, 8.0), "a longer head begins further left");
    }

    #[test]
    fn the_halves_of_a_two_way_ribbon_are_a_step_apart() {
        let ribbon = super::super::build("leftRightRibbon", 400.0, 100.0, &[]).unwrap();
        // The bands are half the height, the right one a sixth lower.
        assert!(filled(&ribbon, 100.0, 20.0) && !filled(&ribbon, 100.0, 75.0));
        assert!(!filled(&ribbon, 300.0, 20.0) && filled(&ribbon, 300.0, 80.0));
        assert!(filled(&ribbon, 2.0, 41.7) && filled(&ribbon, 398.0, 58.3), "the tips");
        assert_eq!(ribbon.paths.iter().filter(|sub| sub.fill == FillMode::DarkenLess).count(), 1);
        let bounds = ribbon.outline().bounding_box();
        assert!((bounds.width() - 400.0).abs() < 1e-6 && (bounds.height() - 100.0).abs() < 1e-6, "{bounds:?}");
    }

    #[test]
    fn a_two_headed_circular_arrow_is_the_same_on_both_sides() {
        let arrow = super::super::build("leftRightCircularArrow", 200.0, 200.0, &[]).unwrap();
        for (x, y) in [(20.0, 95.0), (60.0, 35.0), (36.0, 92.0), (100.0, 25.0), (100.0, 100.0), (8.0, 85.0), (100.0, 180.0)] {
            assert_eq!(filled(&arrow, x, y), filled(&arrow, 200.0 - x, y), "{x} {y}");
        }
        assert!(filled(&arrow, 100.0, 25.0) && !filled(&arrow, 100.0, 100.0) && !filled(&arrow, 100.0, 180.0));
    }

    #[test]
    fn an_up_down_arrow_callout_is_the_left_right_one_turned() {
        let upright = super::super::build("upDownArrowCallout", 100.0, 300.0, &[]).unwrap();
        let level = super::super::build("leftRightArrowCallout", 300.0, 100.0, &[]).unwrap();
        for x in [5.0, 33.0, 50.0, 67.0, 95.0] {
            for y in [5.0, 20.0, 60.0, 150.0, 240.0, 295.0] {
                assert_eq!(filled(&upright, x, y), filled(&level, y, x), "{x} {y}");
            }
        }
        assert!((upright.text_rect.height() - 300.0 * 0.48123).abs() < 1e-6 && (upright.text_rect.width() - 100.0).abs() < 1e-6);
    }

    #[test]
    fn a_rising_line_goes_from_the_bottom_left_to_the_top_right() {
        let line = super::super::build("lineInv", 200.0, 100.0, &[]).unwrap();
        let segment = line.paths[0].path.segments().next().unwrap();
        assert_eq!((segment.start(), segment.end()), (Point::new(0.0, 100.0), Point::new(200.0, 0.0)));
        assert!(line.is_open() && is_line_like("lineInv"));
    }

    #[test]
    fn an_uneven_trapezoid_insets_each_side_by_its_own_value() {
        let shape = super::super::build("nonIsoscelesTrapezoid", 200.0, 100.0, &[10000.0, 60000.0]).unwrap();
        assert!(filled(&shape, 12.0, 1.0) && !filled(&shape, 8.0, 1.0));
        assert!(filled(&shape, 138.0, 1.0) && !filled(&shape, 142.0, 1.0));
    }

    #[test]
    fn tabs_mark_the_corners_and_chart_marks_have_a_box_without_a_line() {
        for name in ["cornerTabs", "squareTabs", "plaqueTabs"] {
            let tabs = super::super::build(name, 300.0, 400.0, &[]).unwrap();
            // The diagonal is 500, so each mark is 25 large.
            for (x, y) in [(2.0, 2.0), (298.0, 2.0), (298.0, 398.0), (2.0, 398.0)] {
                assert!(filled(&tabs, x, y), "{name} {x} {y}");
            }
            assert!(!filled(&tabs, 150.0, 200.0) && !filled(&tabs, 27.0, 2.0), "{name}");
            assert_eq!(filled(&tabs, 24.0, 24.0), name == "squareTabs");
            assert_eq!(filled(&tabs, 16.0, 16.0), name != "cornerTabs");
        }
        for (name, lines) in [("chartPlus", 2), ("chartX", 2), ("chartStar", 3)] {
            let mark = super::super::build(name, 100.0, 100.0, &[]).unwrap();
            assert!(!mark.paths[0].stroke && mark.paths[0].fill == FillMode::Norm);
            assert_eq!(mark.paths[1].path.segments().count(), lines, "{name}");
            assert_eq!(mark.paths[1].fill, FillMode::None);
        }
    }
}
