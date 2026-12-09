// Copied from kition-sdk crates/kition-kdm/src/tick.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A time as film and motion store it (`KitModel` M29, the shared type `kdm.Tick`): a whole number
//! of ticks, 254,016,000,000 a second, so every common frame rate and sample rate lands on a
//! whole tick. It is written as a JSON integer and nothing else, within ±2^53 ticks (about 9.85
//! hours), the range a JSON number holds exactly; a value outside it is refused, never rounded.
//!
//! A command's time parameter may also take `{"seconds": 1.5}`, a form of the value (the
//! parameter keeps its name): [`Tick::from_param`] reads it as the nearest tick. A time is read
//! out as ticks, always.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

/// Ticks in one second.
pub const TICKS_PER_SECOND: i64 = 254_016_000_000;

/// The largest magnitude a tick value has: 2^53, the largest whole number a JSON number holds
/// exactly.
pub const MAX_TICKS: i64 = 1 << 53;

/// A time or a duration in ticks ([`TICKS_PER_SECOND`] a second), within ±[`MAX_TICKS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tick(i64);

impl Tick {
    pub const ZERO: Tick = Tick(0);

    /// `ticks`, when it lies within ±2^53.
    pub fn new(ticks: i64) -> Result<Tick, String> {
        if ticks.checked_abs().is_some_and(|abs| abs <= MAX_TICKS) {
            Ok(Tick(ticks))
        } else {
            Err(format!("a time is at most {MAX_TICKS} ticks either way (about 9.85 hours), not {ticks}"))
        }
    }

    /// The number of ticks.
    pub fn ticks(self) -> i64 {
        self.0
    }

    /// The nearest tick to `seconds`; refused when it is not finite or lies out of range.
    pub fn from_seconds(seconds: f64) -> Result<Tick, String> {
        let ticks = (seconds * TICKS_PER_SECOND as f64).round();
        if !ticks.is_finite() || ticks.abs() > MAX_TICKS as f64 {
            return Err(format!("{seconds} seconds is not a time within ±{MAX_TICKS} ticks (about 9.85 hours)"));
        }
        Tick::new(ticks as i64)
    }

    /// The time in seconds (for display; the tick is the value).
    pub fn seconds(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// A time as a stored value gives it: a JSON integer within ±2^53.
    pub fn from_value(value: &Value) -> Result<Tick, String> {
        match value {
            Value::Number(number) => match number.as_i64() {
                Some(ticks) => Tick::new(ticks),
                None => Err(format!("a time is a whole number of ticks ({TICKS_PER_SECOND} a second), not {number}")),
            },
            other => Err(format!("a time is a whole number of ticks ({TICKS_PER_SECOND} a second), not {other}")),
        }
    }

    /// A time as a command parameter gives it: ticks ([`Tick::from_value`]) or
    /// `{"seconds": x}`, the nearest tick to `x` seconds.
    pub fn from_param(value: &Value) -> Result<Tick, String> {
        if let Value::Object(members) = value {
            return match (members.get("seconds"), members.len()) {
                (Some(Value::Number(seconds)), 1) => match seconds.as_f64() {
                    Some(seconds) => Tick::from_seconds(seconds),
                    None => Err("`seconds` is a number".into()),
                },
                _ => Err("a time is ticks or `{\"seconds\": x}`".into()),
            };
        }
        Tick::from_value(value)
    }

    /// The definition of `kdm.Tick` (`KitModel` M29, M31), in the description language a
    /// schema's members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        json!({
            "kind": "integer",
            "unit": "tick",
            "minimum": -MAX_TICKS,
            "maximum": MAX_TICKS,
            "description": "A time or a duration in ticks, 254,016,000,000 a second, written as a JSON integer within ±2^53 (about 9.85 hours). A command may also take `{\"seconds\": x}`."
        })
    }
}

impl Serialize for Tick {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for Tick {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Tick::from_value(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_tick_is_a_json_integer_within_two_to_the_53() {
        assert_eq!(serde_json::to_value(Tick::new(TICKS_PER_SECOND).unwrap()).unwrap(), json!(254_016_000_000_i64));
        assert_eq!(serde_json::from_value::<Tick>(json!(MAX_TICKS)).unwrap().ticks(), MAX_TICKS);
        assert_eq!(serde_json::from_value::<Tick>(json!(-MAX_TICKS)).unwrap().ticks(), -MAX_TICKS);
        for refused in [json!(MAX_TICKS + 1), json!(-MAX_TICKS - 1), json!("254016000000"), json!(1.5), json!({ "seconds": 1 }), json!(null)] {
            assert!(serde_json::from_value::<Tick>(refused.clone()).is_err(), "{refused}");
        }
        assert!(Tick::new(i64::MIN).is_err());
    }

    #[test]
    fn a_command_also_takes_seconds_as_the_nearest_tick() {
        assert_eq!(Tick::from_param(&json!({ "seconds": 1.5 })).unwrap().ticks(), 381_024_000_000);
        // One frame at 29.97 frames a second is a whole number of ticks.
        assert_eq!(Tick::from_param(&json!({ "seconds": 1001.0 / 30000.0 })).unwrap().ticks(), 8_475_667_200);
        assert_eq!(Tick::from_param(&json!(42)).unwrap().ticks(), 42);
        for refused in [json!({ "seconds": "1" }), json!({ "seconds": 1, "frames": 2 }), json!({ "seconds": 1e9 }), json!({})] {
            assert!(Tick::from_param(&refused).is_err(), "{refused}");
        }
        assert_eq!(Tick::new(TICKS_PER_SECOND * 2).unwrap().seconds(), 2.0);
    }
}
