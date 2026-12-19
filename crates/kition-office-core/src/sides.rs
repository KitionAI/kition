// Copied from kition-sdk crates/kition-office-core/src/sides.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Four sides as one named value: `{left, top, right, bottom}`, in points (the shared type
//! `office.Sides`). Text insets use it, and so does any margin or padding a kit stores: one form,
//! stored, written and read alike, never an array whose order a reader must know. A side left out
//! is inherited (or, where nothing is inherited, the value's default).

use serde::{Deserialize, Serialize};

/// Four sides, each optional. Read from an object by name only: never from an array.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "std::collections::BTreeMap<String, f64>")]
pub struct Sides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f64>,
}

impl Sides {
    /// All four set.
    pub fn all(left: f64, top: f64, right: f64, bottom: f64) -> Sides {
        Sides { left: Some(left), top: Some(top), right: Some(right), bottom: Some(bottom) }
    }

    /// Left, top, right, bottom.
    pub fn to_array(self) -> [Option<f64>; 4] {
        [self.left, self.top, self.right, self.bottom]
    }

    pub fn from_array([left, top, right, bottom]: [Option<f64>; 4]) -> Sides {
        Sides { left, top, right, bottom }
    }

    pub fn is_empty(&self) -> bool {
        self.to_array().iter().all(Option::is_none)
    }
}

impl TryFrom<std::collections::BTreeMap<String, f64>> for Sides {
    type Error = String;
    fn try_from(named: std::collections::BTreeMap<String, f64>) -> Result<Sides, String> {
        let mut sides = Sides::default();
        for (name, value) in named {
            let side = match name.as_str() {
                "left" => &mut sides.left,
                "top" => &mut sides.top,
                "right" => &mut sides.right,
                "bottom" => &mut sides.bottom,
                other => return Err(format!("four sides are `left`, `top`, `right` and `bottom`, not `{other}`")),
            };
            *side = Some(value);
        }
        Ok(sides)
    }
}
