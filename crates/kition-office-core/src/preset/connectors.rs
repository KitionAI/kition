// Copied from kition-sdk crates/kition-office-core/src/preset/connectors.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Connectors that run along one axis and then the other: with corners at their bends, whose places the
//! successive adjustments give alternately in x and y, or as a curve that turns where those have corners.

use super::*;

pub(super) fn bent(five_segments: bool, w: f64, h: f64, adj1: f64, adj2: f64, adj3: f64) -> Geometry {
    let x1 = w * (adj1 / 100000.0);
    let y2 = h * (adj2 / 100000.0);
    let x3 = if five_segments { w * (adj3 / 100000.0) } else { w };
    let mut path = Pb::new();
    path.m(0.0, 0.0).l(x1, 0.0).l(x1, y2).l(x3, y2).l(x3, h);
    if five_segments {
        path.l(w, h);
    }
    let mut handles = vec![
        Handle::new(0, Point::new(0.0, y2 / 2.0), Vec2::new(w / 100000.0, 0.0), adj1, -1e6, 1e6),
        Handle::new(1, Point::new(x1 / 2.0 + x3 / 2.0, 0.0), Vec2::new(0.0, h / 100000.0), adj2, -1e6, 1e6),
    ];
    if five_segments {
        handles.push(Handle::new(2, Point::new(0.0, y2 / 2.0 + h / 2.0), Vec2::new(w / 100000.0, 0.0), adj3, -1e6, 1e6));
    }
    Geometry { paths: vec![stroke_only(path.take())], text_rect: Rect::new(0.0, 0.0, w, h), handles, sites: vec![Point::ZERO, Point::new(w, h)] }
}

/// The curved connector along the points of the one with corners: it leaves and arrives as that one does,
/// and passes the middle of each run between two corners in the direction of the run.
pub(super) fn curved(name: &str, w: f64, h: f64, adj1: f64, adj2: f64, adj3: f64) -> Geometry {
    let (x1, y2, x3) = (w * (adj1 / 100000.0), h * (adj2 / 100000.0), w * (adj3 / 100000.0));
    let corners = match name {
        "curvedConnector2" => vec![(w, 0.0)],
        "curvedConnector4" => vec![(x1, 0.0), (x1, y2), (w, y2)],
        "curvedConnector5" => vec![(x1, 0.0), (x1, y2), (x3, y2), (x3, h)],
        _ => vec![(x1, 0.0), (x1, h)],
    };
    let middle = |a: (f64, f64), b: (f64, f64)| (a.0 / 2.0 + b.0 / 2.0, a.1 / 2.0 + b.1 / 2.0);
    let mut path = Pb::new();
    let mut from = (0.0, 0.0);
    path.m(from.0, from.1);
    for (i, corner) in corners.iter().enumerate() {
        let to = corners.get(i + 1).map_or((w, h), |next| middle(*corner, *next));
        let (out, into) = (middle(from, *corner), middle(*corner, to));
        path.c(out.0, out.1, into.0, into.1, to.0, to.1);
        from = to;
    }
    Geometry {
        paths: vec![stroke_only(path.take())],
        text_rect: Rect::new(0.0, 0.0, w, h),
        handles: vec![],
        sites: vec![Point::ZERO, Point::new(w, h)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{ParamCurve, PathEl};

    #[test]
    fn four_segment_connector_preserves_an_external_bend_and_vertical_finish() {
        let geometry = build("bentConnector4", 200.0, 80.0, &[-25000.0, 75000.0]).unwrap();
        let path = &geometry.paths[0].path;
        assert_eq!(
            path.elements(),
            &[
                PathEl::MoveTo(Point::ZERO),
                PathEl::LineTo(Point::new(-50.0, 0.0)),
                PathEl::LineTo(Point::new(-50.0, 60.0)),
                PathEl::LineTo(Point::new(200.0, 60.0)),
                PathEl::LineTo(Point::new(200.0, 80.0)),
            ]
        );
        assert!(geometry.is_open());
        assert!(geometry.paths[0].stroke);
        assert_eq!(geometry.sites, vec![Point::ZERO, Point::new(200.0, 80.0)]);
    }

    #[test]
    fn five_segment_connector_uses_all_guides_and_handles_independently() {
        let adjustments = [20000.0, -25000.0, 125000.0];
        let geometry = build("bentConnector5", 80.0, 200.0, &adjustments).unwrap();
        let segments: Vec<_> = geometry.paths[0].path.segments().collect();
        assert_eq!(segments.len(), 5);
        assert_eq!(segments[2].start(), Point::new(16.0, -50.0));
        assert_eq!(segments[2].end(), Point::new(100.0, -50.0));
        assert_eq!(segments[4].start(), Point::new(100.0, 200.0));
        assert_eq!(segments[4].end(), Point::new(80.0, 200.0));
        for (i, segment) in segments.iter().enumerate() {
            let delta = segment.end() - segment.start();
            assert_eq!(if i % 2 == 0 { delta.y } else { delta.x }, 0.0);
        }
        assert_eq!(geometry.handles.len(), 3);
        for (handle, adjustment) in geometry.handles.iter().zip(adjustments) {
            assert!((handle.value_at(handle.pos) - adjustment).abs() < 1e-6);
            assert!((handle.value_at(handle.pos + handle.dir * 1000.0) - adjustment - 1000.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_curved_connector_turns_where_the_bent_one_has_corners() {
        // One bend: it starts level and ends upright, all on one side of the straight line.
        let one = build("curvedConnector2", 200.0, 80.0, &[]).unwrap();
        let segments: Vec<_> = one.paths[0].path.segments().collect();
        assert_eq!(segments.len(), 1);
        for t in [0.1, 0.5, 0.9] {
            let point = segments[0].eval(t);
            assert!(point.y < point.x * 80.0 / 200.0 - 5.0, "{point:?}");
        }
        // Several: between two corners it passes the middle of the run.
        for (name, adjustments, middles) in [
            ("curvedConnector3", vec![25000.0], vec![(50.0, 40.0)]),
            ("curvedConnector4", vec![-25000.0, 75000.0], vec![(-50.0, 30.0), (75.0, 60.0)]),
            ("curvedConnector5", vec![20000.0, -25000.0, 125000.0], vec![(40.0, -10.0), (145.0, -20.0), (250.0, 30.0)]),
        ] {
            let geometry = build(name, 200.0, 80.0, &adjustments).unwrap();
            let ends: Vec<_> = geometry.paths[0].path.segments().map(|segment| (segment.end().x, segment.end().y)).collect();
            assert_eq!(ends, [middles, vec![(200.0, 80.0)]].concat(), "{name}");
            assert!(geometry.is_open());
        }
    }

    #[test]
    fn omitted_connector_guides_use_midpoint_defaults() {
        for name in ["curvedConnector4", "curvedConnector5"] {
            let explicit = build(name, 200.0, 80.0, &[50000.0; 3]).unwrap();
            assert_eq!(build(name, 200.0, 80.0, &[]).unwrap().paths[0].path, explicit.paths[0].path);
        }
        for name in ["bentConnector4", "bentConnector5"] {
            let partial = build(name, 200.0, 80.0, &[25000.0]).unwrap();
            let explicit = build(name, 200.0, 80.0, &[25000.0, 50000.0, 50000.0]).unwrap();
            assert_eq!(partial.paths[0].path, explicit.paths[0].path);
            assert_eq!(partial.handles[1].pos.y, 40.0);
        }
    }

    #[test]
    fn extreme_finite_guides_and_collapsed_extents_keep_finite_coordinates() {
        for name in ["bentConnector4", "bentConnector5", "curvedConnector4", "curvedConnector5"] {
            for (w, h) in [(240.0, 160.0), (0.0, 160.0), (240.0, 0.0), (0.0, 0.0)] {
                let geometry = build(name, w, h, &[-f64::MAX, f64::MAX, f64::MAX]).unwrap();
                for segment in geometry.paths[0].path.segments() {
                    for point in [segment.start(), segment.end()] {
                        assert!(point.x.is_finite() && point.y.is_finite());
                    }
                }
                for handle in &geometry.handles {
                    assert!(handle.pos.x.is_finite() && handle.pos.y.is_finite());
                }
            }
        }
    }
}
