// Copied from kition-sdk crates/kition-office-core/src/camera.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A drawing's 3-D rotation: the camera of its `a:scene3d` (ECMA-376 Part 1, 20.1.5) turns the
//! drawing's plane about its centre, in perspective for the cameras that have one. Where a point of
//! the drawing is seen is worked out here; depth, lights, bevels and contours are not.

use kurbo::Vec2;

use crate::xml::{Element, Xml as _};

/// The turns (latitude, longitude, revolution, in 1/60000 degree) of the cameras that have some of
/// their own.
const PRESETS: &[(&str, [i32; 3])] = &[
    ("isometricBottomDown", [2_124_000, 18_882_000, 17_988_000]),
    ("isometricBottomUp", [2_124_000, 2_718_000, 3_612_000]),
    ("isometricLeftDown", [2_100_000, 2_700_000, 0]),
    ("isometricLeftUp", [19_500_000, 2_700_000, 0]),
    ("isometricOffAxis1Left", [1_080_000, 3_840_000, 0]),
    ("isometricOffAxis1Right", [1_080_000, 20_040_000, 0]),
    ("isometricOffAxis1Top", [18_078_000, 18_390_000, 3_456_000]),
    ("isometricOffAxis2Left", [1_080_000, 1_560_000, 0]),
    ("isometricOffAxis2Right", [1_080_000, 17_760_000, 0]),
    ("isometricOffAxis2Top", [18_078_000, 3_210_000, 18_144_000]),
    ("isometricOffAxis3Bottom", [3_522_000, 18_390_000, 18_144_000]),
    ("isometricOffAxis3Left", [20_520_000, 3_840_000, 0]),
    ("isometricOffAxis3Right", [20_520_000, 20_040_000, 0]),
    ("isometricOffAxis4Bottom", [3_522_000, 3_210_000, 3_456_000]),
    ("isometricOffAxis4Left", [20_520_000, 1_560_000, 0]),
    ("isometricOffAxis4Right", [20_520_000, 17_760_000, 0]),
    ("isometricRightDown", [19_500_000, 18_900_000, 0]),
    ("isometricRightUp", [2_100_000, 18_900_000, 0]),
    ("isometricTopDown", [19_476_000, 2_718_000, 17_988_000]),
    ("isometricTopUp", [19_476_000, 18_882_000, 3_612_000]),
    ("perspectiveAbove", [20_400_000, 0, 0]),
    ("perspectiveAboveLeftFacing", [2_358_000, 858_000, 20_466_000]),
    ("perspectiveAboveRightFacing", [2_358_000, 20_742_000, 1_134_000]),
    ("perspectiveBelow", [1_200_000, 0, 0]),
    ("perspectiveContrastingLeftFacing", [624_000, 2_634_000, 21_384_000]),
    ("perspectiveContrastingRightFacing", [624_000, 18_966_000, 216_000]),
    ("perspectiveHeroicExtremeLeftFacing", [486_000, 2_070_000, 21_426_000]),
    ("perspectiveHeroicExtremeRightFacing", [486_000, 19_530_000, 174_000]),
    ("perspectiveHeroicLeftFacing", [20_940_000, 858_000, 156_000]),
    ("perspectiveHeroicRightFacing", [20_940_000, 20_742_000, 21_444_000]),
    ("perspectiveLeft", [0, 1_200_000, 0]),
    ("perspectiveRelaxed", [18_576_000, 0, 0]),
    ("perspectiveRelaxedModerately", [19_488_000, 0, 0]),
    ("perspectiveRight", [0, 20_400_000, 0]),
];

/// Below this share of its area a turned plane is seen from its edge.
const EDGE_ON: f64 = 0.02;

/// The field of view of a camera in perspective, degrees, and that of the two heroic extreme ones.
const VIEW: f64 = 45.0;
const WIDE_VIEW: f64 = 80.0;

/// What turns a drawing's plane.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// The turn, by row: x to the right, y down, z towards the viewer.
    pub turn: [[f64; 3]; 3],
    /// How far the eye is from the drawing's centre; none without perspective.
    pub eye: Option<f64>,
}

impl Camera {
    /// The camera of a drawing's 3-D settings as its file has them (`raw`: an `a:scene3d`, and what
    /// stands beside it). The field of view of one in perspective takes in `width`, in the unit the
    /// drawing is measured in. None when it looks at the drawing from the front: an oblique one does, as
    /// it slants only the depth.
    pub fn read(raw: &str, width: f64) -> Option<Camera> {
        let doc = crate::xml::parse(&format!("<r>{raw}</r>")).ok()?;
        let local = |e: &Element| e.qname().rsplit(':').next().unwrap_or_default().to_owned();
        let child = |e: &Element, name: &str| e.qels().find(|c| local(c) == name).cloned();
        let camera = child(&child(&doc.root, "scene3d")?, "camera")?;
        let preset = camera.qattr("prst").unwrap_or_default();
        if preset.starts_with("oblique") || preset.starts_with("legacyOblique") {
            return None;
        }
        let number = |e: &Element, name: &str| e.qattr(name).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
        let angles = match child(&camera, "rot") {
            Some(rot) => ["lat", "lon", "rev"].map(|a| number(&rot, a).unwrap_or(0.0)),
            None => PRESETS.iter().find(|(name, _)| *name == preset)?.1.map(f64::from),
        };
        let [lat, lon, rev] = angles.map(|a| (a / 60_000.0).rem_euclid(360.0).to_radians());
        if [lat, lon, rev].iter().all(|a| a.sin().abs() < 1e-6 && a.cos() > 0.0) {
            return None;
        }
        let ((sa, ca), (so, co), (sr, cr)) = (lat.sin_cos(), lon.sin_cos(), rev.sin_cos());
        // About the upright axis, then the level one, then the line of sight (counter-clockwise).
        let (x, y, z) = ([co, 0.0, -so], [so * sa, ca, co * sa], [so * ca, -sa, co * ca]);
        let mix = |a: f64, b: f64| [a * x[0] + b * y[0], a * x[1] + b * y[1], a * x[2] + b * y[2]];
        let perspective = preset.starts_with("perspective") || preset.starts_with("legacyPerspective");
        let eye = perspective.then(|| {
            let own = if preset.starts_with("perspectiveHeroicExtreme") { WIDE_VIEW } else { VIEW };
            let view = number(&camera, "fov").map_or(own, |fov| fov / 60_000.0).clamp(1.0, 170.0);
            width / 2.0 / (view / 2.0).to_radians().tan()
        });
        Some(Camera { turn: [mix(cr, sr), mix(-sr, cr), z], eye })
    }

    /// Whether the plane is seen from its edge, where nothing of the drawing would show.
    pub fn edge_on(&self) -> bool {
        let [x, y, _] = self.turn;
        (x[0] * y[1] - x[1] * y[0]).abs() < EDGE_ON
    }

    /// Where a point of the drawing's plane is seen, both given from its centre.
    pub fn seen(&self, at: Vec2) -> Vec2 {
        let [x, y, z] = self.turn.map(|row| row[0] * at.x + row[1] * at.y);
        // What comes close to the eye stops there.
        let near = self.eye.map_or(1.0, |eye| eye / (eye - z).max(eye * 0.1));
        Vec2::new(x, y) * near
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(inner: &str) -> Option<Camera> {
        Camera::read(&format!(r#"<a:scene3d xmlns:a="urn:a">{inner}<a:lightRig rig="threePt" dir="t"/></a:scene3d><a:sp3d xmlns:a="urn:a"/>"#), 900.0)
    }

    /// The left, top, right and bottom of a 160 x 80 drawing as the camera shows it.
    fn bounds(inner: &str) -> [f64; 4] {
        let camera = camera(inner).expect(inner);
        let at: Vec<Vec2> = [(-80.0, -40.0), (80.0, -40.0), (80.0, 40.0), (-80.0, 40.0)].map(|(x, y)| camera.seen(Vec2::new(x, y))).to_vec();
        let (x, y) = (|f: fn(f64, f64) -> f64| at.iter().map(|p| p.x).reduce(f), |f: fn(f64, f64) -> f64| at.iter().map(|p| p.y).reduce(f));
        [x(f64::min), y(f64::min), x(f64::max), y(f64::max)].map(Option::unwrap)
    }

    fn close(inner: &str, expected: [f64; 4]) {
        let bounds = bounds(inner);
        assert!(bounds.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.6), "{inner}: {bounds:?}, not {expected:?}");
    }

    #[test]
    fn a_camera_from_the_front_turns_nothing() {
        for front in [
            r#"<a:camera prst="orthographicFront"/>"#,
            r#"<a:camera prst="orthographicFront"><a:rot lat="0" lon="0" rev="0"/></a:camera>"#,
            r#"<a:camera prst="perspectiveFront"/>"#,
            r#"<a:camera prst="obliqueTopRight"/>"#,
            r#"<a:camera prst="nothingLikeIt"/>"#,
        ] {
            assert!(camera(front).is_none(), "{front}");
        }
        assert!(Camera::read("", 900.0).is_none() && Camera::read("<a:scene3d", 900.0).is_none());
    }

    #[test]
    fn a_preset_camera_turns_the_plane_about_its_centre() {
        close(r#"<a:camera prst="isometricLeftDown"/>"#, [-56.8, -65.2, 56.8, 65.2]);
        close(r#"<a:camera prst="isometricTopUp"/>"#, [-85.0, -48.8, 85.0, 48.8]);
        close(r#"<a:camera prst="isometricOffAxis2Top"/>"#, [-89.2, -22.0, 89.2, 22.0]);
        close(r#"<a:camera prst="orthographicFront"><a:rot lat="3000000" lon="3000000" rev="3000000"/></a:camera>"#, [-88.5, -25.8, 88.5, 25.8]);
    }

    #[test]
    fn a_camera_in_perspective_shows_the_nearer_side_larger() {
        close(r#"<a:camera prst="perspectiveAboveLeftFacing"/>"#, [-76.3, -66.5, 82.5, 65.7]);
        close(r#"<a:camera prst="perspectiveRelaxed"/>"#, [-82.0, -24.7, 82.0, 26.2]);
        // A wide field of view of its own.
        close(r#"<a:camera prst="perspectiveHeroicExtremeLeftFacing"/>"#, [-61.6, -45.8, 74.7, 53.2]);
        // A turn and a field of view given in the file.
        close(r#"<a:camera prst="perspectiveFront" fov="6000000"><a:rot lat="0" lon="2400000" rev="0"/></a:camera>"#, [-53.8, -46.3, 71.2, 46.3]);
    }

    #[test]
    fn a_plane_seen_from_its_edge_is_told() {
        assert!(camera(r#"<a:camera prst="orthographicFront"><a:rot lat="0" lon="5400000" rev="0"/></a:camera>"#).unwrap().edge_on());
        assert!(!camera(r#"<a:camera prst="isometricLeftDown"/>"#).unwrap().edge_on());
    }
}
