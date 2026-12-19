// Copied from kition-sdk crates/kition-kdm/src/time.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The values a timeline writes besides a time (decisions-batch3 F4-F6, time-and-layers rows 2-5):
//! a frame rate `kdm.FrameRate` (`{numerator, denominator}`), a time range `kdm.TimeRange` (`{start, duration}`),
//! and a property's keys `kdm.Keys` (`[{time, value, easing?}]`, each `easing` a `kdm.Easing`:
//! left out for linear, `"hold"`, or a CSS cubic-bezier `[x1, y1, x2, y2]`). Times and durations in
//! them are `kdm.Tick` ([`crate::tick`]): stored in ticks, written and read by an agent in seconds.
//!
//! The arithmetic of frames (snapping, timecode) is not here: the shared media crate holds it. What
//! is here is each value's one form, its parser, and [`Ease`], the bezier of a segment as a speed
//! and an influence at each end and back, for a kit that stores keys that way.

use serde_json::{Map, Value, json};

use crate::tick::Tick;

/// A frame rate, exact: `numerator` frames every `denominator` seconds (`{numerator: 30000,
/// denominator: 1001}` is 29.97).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameRate {
    pub numerator: u32,
    pub denominator: u32,
}

impl FrameRate {
    /// `numerator` frames every `denominator` seconds; both above 0.
    pub fn new(numerator: u32, denominator: u32) -> Result<FrameRate, String> {
        if numerator == 0 || denominator == 0 {
            return Err(format!(
                "a frame rate is {{numerator, denominator}} with both above 0, not {{numerator: {numerator}, denominator: {denominator}}}"
            ));
        }
        Ok(FrameRate { numerator, denominator })
    }

    /// The frame rate an agent wrote: `{numerator, denominator}`, whole numbers above 0. A number
    /// (`29.97`) is refused with both examples: a decimal rate is not exact, and Kition does not guess one.
    pub fn from_value(value: &Value) -> Result<FrameRate, String> {
        let form = "a frame rate is {numerator, denominator}: {\"numerator\": 30, \"denominator\": 1} for 30 frames a second, {\"numerator\": 30000, \"denominator\": 1001} for 29.97";
        let Value::Object(members) = value else { return Err(format!("{form}, not {value}")) };
        if let Some(other) = members.keys().find(|key| !matches!(key.as_str(), "numerator" | "denominator")) {
            return Err(format!("{form}; it has no `{other}`"));
        }
        let whole = |key: &str| members.get(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
        match (whole("numerator"), whole("denominator")) {
            (Some(numerator), Some(denominator)) => FrameRate::new(numerator, denominator).map_err(|why| format!("{why}; {form}")),
            _ => Err(format!("{form}, not {value}")),
        }
    }

    /// `{numerator, denominator}`, the one form written and read.
    pub fn to_value(self) -> Value {
        json!({ "numerator": self.numerator, "denominator": self.denominator })
    }

    /// The definition of `kdm.FrameRate` in the description language (`KitModel` M31).
    pub fn definition() -> Value {
        json!({
            "description": "A frame rate, exact: `numerator` frames every `denominator` seconds (`{\"numerator\": 30, \"denominator\": 1}`, `{\"numerator\": 30000, \"denominator\": 1001}` for 29.97). Written and read the same way; never a decimal number.",
            "members": {
                "numerator": { "kind": "integer", "minimum": 1, "maximum": 4_294_967_295_u64, "description": "Frames." },
                "denominator": { "kind": "integer", "minimum": 1, "maximum": 4_294_967_295_u64, "description": "In this many seconds." }
            }
        })
    }
}

/// A span of time as a thing's members or as a value (`range` of a preview or a render):
/// `{start, duration}` in seconds for an agent, ticks when stored. A clip or a layer that shows
/// part of its source adds `sourceIn` beside them, its own member, not part of this value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeRange {
    pub start: Tick,
    pub duration: Tick,
}

impl TimeRange {
    /// The range as stored: `{start, duration}` in ticks, `duration` not negative.
    pub fn from_value(value: &Value) -> Result<TimeRange, String> {
        let form = "a time range is {start, duration}";
        let Value::Object(members) = value else { return Err(format!("{form}, not {value}")) };
        if let Some(other) = members.keys().find(|key| !matches!(key.as_str(), "start" | "duration")) {
            return Err(format!("{form}; it has no `{other}` (no `end`: the end is start + duration)"));
        }
        let member = |key: &str| members.get(key).ok_or_else(|| format!("{form}: `{key}` is missing")).and_then(Tick::from_value);
        let (start, duration) = (member("start")?, member("duration")?);
        if duration.ticks() < 0 {
            return Err(format!("{form}: `duration` is not negative"));
        }
        Ok(TimeRange { start, duration })
    }

    /// `{start, duration}` in ticks, as stored.
    pub fn to_value(self) -> Value {
        json!({ "start": self.start, "duration": self.duration })
    }

    /// The definition of `kdm.TimeRange` in the description language (`KitModel` M31).
    pub fn definition() -> Value {
        json!({
            "description": "A span of time: where it starts and how long it lasts, on the composition's or sequence's time. No `end` and no `[from, to]` tuple: moving changes `start`, trimming `duration`.",
            "members": {
                "start": { "type": "kdm.Tick" },
                "duration": { "type": "kdm.Tick", "minimum": 0 }
            }
        })
    }
}

/// How a property moves from one key to the next: the segment after the key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    /// A straight line (the member left out).
    Linear,
    /// The value holds until the next key (`"hold"`).
    Hold,
    /// A CSS cubic-bezier `[x1, y1, x2, y2]`, x in 0..=1 (time), y free (value: above 1 overshoots).
    Bezier([f64; 4]),
}

impl Easing {
    /// The easing an agent wrote: left out (`None`) for linear, `"hold"`, or `[x1, y1, x2, y2]`. A
    /// named curve (`easeIn`, `snappy`) is a word of the guide for a fixed bezier, never a value.
    pub fn from_value(value: Option<&Value>) -> Result<Easing, String> {
        let form = "an easing is left out (linear), \"hold\", or a cubic bezier [x1, y1, x2, y2] with x1 and x2 from 0 to 1 ([0.42, 0, 0.58, 1])";
        match value {
            None | Some(Value::Null) => Ok(Easing::Linear),
            Some(Value::String(word)) if word == "hold" => Ok(Easing::Hold),
            Some(Value::Array(points)) if points.len() == 4 => {
                let mut out = [0.0; 4];
                for (slot, point) in out.iter_mut().zip(points) {
                    *slot = point.as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("{form}, not {}", Value::Array(points.clone())))?;
                }
                if !(0.0..=1.0).contains(&out[0]) || !(0.0..=1.0).contains(&out[2]) {
                    return Err(format!("{form}: x1 and x2 are times, from 0 to 1"));
                }
                Ok(Easing::Bezier(out))
            }
            Some(other) => Err(format!("{form}, not {other}")),
        }
    }

    /// The easing as written and read: `None` (the member left out) for linear.
    pub fn to_value(self) -> Option<Value> {
        match self {
            Easing::Linear => None,
            Easing::Hold => Some(json!("hold")),
            Easing::Bezier(points) => Some(json!(points)),
        }
    }

    /// The definition of `kdm.Easing` in the description language (`KitModel` M31).
    pub fn definition() -> Value {
        json!({
            "description": "How a property moves from a key to the next: left out for a straight line, `\"hold\"` to keep the value until the next key, or a CSS cubic bezier `[x1, y1, x2, y2]` (x1, x2 from 0 to 1). A named curve is a word of the guide for a fixed bezier, never a value; a spring is a recipe, not an easing.",
            "oneOf": [
                { "values": ["hold"] },
                { "tuple": [
                    { "kind": "number", "minimum": 0, "maximum": 1, "description": "x1: time of the first handle" },
                    { "kind": "number", "description": "y1: value of the first handle" },
                    { "kind": "number", "minimum": 0, "maximum": 1, "description": "x2: time of the second handle" },
                    { "kind": "number", "description": "y2: value of the second handle" }
                ] }
            ]
        })
    }
}

/// One key of a property: its time, its value and the easing of the segment after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub time: Tick,
    pub value: Value,
    pub easing: Easing,
}

impl Key {
    /// A property's keys as stored (times in ticks), one list written and read whole: each
    /// `{time, value, easing?}`, in strictly increasing time. Keys have no ids.
    pub fn list_from_value(value: &Value) -> Result<Vec<Key>, String> {
        let form = "keys are a list of {time, value, easing?} in increasing time";
        let Value::Array(items) = value else { return Err(format!("{form}, not {value}")) };
        let mut keys: Vec<Key> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let Value::Object(members) = item else { return Err(format!("{form}: key {index} is {item}")) };
            if let Some(other) = members.keys().find(|key| !matches!(key.as_str(), "time" | "value" | "easing")) {
                return Err(format!("{form}: key {index} has no `{other}` (a key has no id)"));
            }
            let time = Tick::from_value(members.get("time").unwrap_or(&Value::Null)).map_err(|why| format!("key {index}: `time`: {why}"))?;
            let value = members.get("value").cloned().ok_or_else(|| format!("{form}: key {index} has no `value`"))?;
            let easing = Easing::from_value(members.get("easing")).map_err(|why| format!("key {index}: {why}"))?;
            if keys.last().is_some_and(|last| last.time >= time) {
                return Err(format!("{form}: key {index} is not after key {}", index - 1));
            }
            keys.push(Key { time, value, easing });
        }
        Ok(keys)
    }

    /// The keys as stored: `[{time, value, easing?}]`, a linear segment without `easing`.
    pub fn list_to_value(keys: &[Key]) -> Value {
        Value::Array(
            keys.iter()
                .map(|key| {
                    let mut out = Map::new();
                    out.insert("time".into(), json!(key.time));
                    out.insert("value".into(), key.value.clone());
                    if let Some(easing) = key.easing.to_value() {
                        out.insert("easing".into(), easing);
                    }
                    Value::Object(out)
                })
                .collect(),
        )
    }

    /// The definition of `kdm.Keys` in the description language (`KitModel` M31).
    pub fn definition() -> Value {
        json!({
            "description": "A property's keys, written and read whole, in increasing time. Keys have no ids.",
            "items": {
                "members": {
                    "time": { "type": "kdm.Tick" },
                    "value": { "kind": "any", "description": "The property's value at the key, in the property's own form." },
                    "easing": { "type": "kdm.Easing", "optional": true }
                }
            }
        })
    }
}

/// The ease at one end of a segment as a kit with speed and influence keys stores it: the speed
/// of the value there (value units a second) and the influence, how far into the segment the
/// handle reaches (a ratio, above 0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    pub speed: f64,
    pub influence: f64,
}

impl Ease {
    /// The eases leaving the first key and entering the second of a segment of `seconds` from
    /// `from` to `to` (one dimension) that draw `bezier`: out speed `y1 × change / (x1 × seconds)`,
    /// influence `x1`; in speed `(1 - y2) × change / ((1 - x2) × seconds)`, influence `1 - x2`.
    /// A handle on the end (`x1` 0, `x2` 1) has a speed of 0 and influence of 0, which no stored ease
    /// has: refused, as is a segment of no length.
    pub fn from_bezier(bezier: [f64; 4], from: f64, to: f64, seconds: f64) -> Result<(Ease, Ease), String> {
        let [x1, y1, x2, y2] = bezier;
        if seconds <= 0.0 || !seconds.is_finite() {
            return Err("a segment lasts more than 0 seconds".into());
        }
        if x1 <= 0.0 || x2 >= 1.0 || x1 > 1.0 || x2 < 0.0 {
            return Err(format!("[{x1}, {y1}, {x2}, {y2}]: a handle reaches into the segment (x1 above 0, x2 below 1) to have an influence"));
        }
        let change = to - from;
        Ok((
            Ease { speed: y1 * change / (x1 * seconds), influence: x1 },
            Ease { speed: (1.0 - y2) * change / ((1.0 - x2) * seconds), influence: 1.0 - x2 },
        ))
    }

    /// The bezier a segment of `seconds` from `from` to `to` draws with `out` leaving the first key
    /// and `into` entering the second: [`Ease::from_bezier`] backwards. A segment whose value does
    /// not change draws no bezier from speeds (a speed of 0 there is a flat handle); refused unless
    /// both speeds are 0.
    pub fn to_bezier(out: Ease, into: Ease, from: f64, to: f64, seconds: f64) -> Result<[f64; 4], String> {
        let change = to - from;
        for ease in [out, into] {
            if !(ease.influence > 0.0 && ease.influence <= 1.0) {
                return Err(format!("an influence is above 0 and at most 1, not {}", ease.influence));
            }
        }
        if seconds <= 0.0 || !seconds.is_finite() {
            return Err("a segment lasts more than 0 seconds".into());
        }
        if change == 0.0 {
            if out.speed == 0.0 && into.speed == 0.0 {
                return Ok([out.influence, 0.0, 1.0 - into.influence, 1.0]);
            }
            return Err("a segment whose value does not change has no bezier for a speed other than 0".into());
        }
        Ok([out.influence, out.speed * out.influence * seconds / change, 1.0 - into.influence, 1.0 - into.speed * into.influence * seconds / change])
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;
    use crate::tick::TICKS_PER_SECOND;

    #[test]
    fn a_frame_rate_is_numerator_over_denominator_and_a_number_is_refused_with_both_examples() {
        assert_eq!(FrameRate::from_value(&json!({ "numerator": 30000, "denominator": 1001 })), Ok(FrameRate { numerator: 30000, denominator: 1001 }));
        assert_eq!(FrameRate::new(30, 1).unwrap().to_value(), json!({ "numerator": 30, "denominator": 1 }));
        let refused = FrameRate::from_value(&json!(29.97)).unwrap_err();
        assert!(
            refused.contains("{\"numerator\": 30, \"denominator\": 1}") && refused.contains("{\"numerator\": 30000, \"denominator\": 1001}"),
            "{refused}"
        );
        for refused in [
            json!({ "numerator": 0, "denominator": 1 }),
            json!({ "numerator": 30 }),
            json!({ "numerator": 30, "denominator": 1, "fps": 30 }),
            json!({ "numerator": 29.97, "denominator": 1 }),
        ] {
            assert!(FrameRate::from_value(&refused).is_err(), "{refused}");
        }
    }

    /// vocab-1218: the members are the words `numerator` and `denominator`; a value round-trips, and
    /// the abbreviated members of the old form are no frame rate (no reader is kept for them).
    #[test]
    fn a_frame_rate_round_trips_by_its_whole_word_members() {
        for (numerator, denominator) in [(30, 1), (30000, 1001), (24000, 1001), (25, 1)] {
            let rate = FrameRate::new(numerator, denominator).unwrap();
            let value = rate.to_value();
            assert_eq!(value, json!({ "numerator": numerator, "denominator": denominator }));
            assert_eq!(FrameRate::from_value(&value), Ok(rate));
        }
        assert!(FrameRate::from_value(&json!({ "num": 30, "den": 1 })).is_err());
        let mut members = FrameRate::definition()["members"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        members.sort();
        assert_eq!(members, ["denominator", "numerator"]);
    }

    #[test]
    fn a_time_range_is_start_and_duration() {
        let range = TimeRange::from_value(&json!({ "start": TICKS_PER_SECOND, "duration": 2 * TICKS_PER_SECOND })).unwrap();
        assert_eq!((range.start.ticks(), range.duration.ticks()), (TICKS_PER_SECOND, 2 * TICKS_PER_SECOND));
        assert_eq!(range.to_value(), json!({ "start": TICKS_PER_SECOND, "duration": 2 * TICKS_PER_SECOND }));
        assert!(TimeRange::from_value(&json!({ "start": 0, "end": 5 })).unwrap_err().contains("no `end`"));
        assert!(TimeRange::from_value(&json!([0, 5])).is_err());
        assert!(TimeRange::from_value(&json!({ "start": 0, "duration": -1 })).is_err());
    }

    #[test]
    fn keys_are_one_list_with_one_easing_form() {
        let keys = Key::list_from_value(&json!([
            { "time": 0, "value": 0 },
            { "time": TICKS_PER_SECOND, "value": 100, "easing": "hold" },
            { "time": 2 * TICKS_PER_SECOND, "value": 50, "easing": [0.42, 0, 0.58, 1] },
            { "time": 3 * TICKS_PER_SECOND, "value": 10 }
        ]))
        .unwrap();
        assert_eq!(
            keys.iter().map(|key| key.easing).collect::<Vec<_>>(),
            [Easing::Linear, Easing::Hold, Easing::Bezier([0.42, 0.0, 0.58, 1.0]), Easing::Linear]
        );
        assert_eq!(Key::list_to_value(&keys)[0], json!({ "time": 0, "value": 0 }));
        assert_eq!(Key::list_to_value(&keys)[2]["easing"], json!([0.42, 0.0, 0.58, 1.0]));
        for refused in [
            json!([{ "time": 5, "value": 1 }, { "time": 5, "value": 2 }]),
            json!([{ "time": 0, "value": 1, "easing": "easeIn" }]),
            json!([{ "time": 0, "value": 1, "easing": [1.5, 0, 0.5, 1] }]),
            json!([{ "time": 0, "value": 1, "id": 3 }]),
            json!([{ "time": 0 }]),
        ] {
            assert!(Key::list_from_value(&refused).is_err(), "{refused}");
        }
    }

    /// A bezier converts to speed and influence and back to the same bezier.
    #[test]
    fn a_bezier_converts_to_speed_and_influence_and_back() {
        for bezier in [[0.42, 0.0, 0.58, 1.0], [0.25, 0.1, 0.25, 1.0], [0.3, -0.2, 0.7, 1.4], [1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0]] {
            let (out, into) = Ease::from_bezier(bezier, 10.0, 110.0, 2.0).unwrap();
            let back = Ease::to_bezier(out, into, 10.0, 110.0, 2.0).unwrap();
            for (a, b) in bezier.iter().zip(back) {
                assert!((a - b).abs() < 1e-12, "{bezier:?} -> {back:?}");
            }
        }
        // The linear bezier is a constant speed: the change over the time.
        let (out, into) = Ease::from_bezier([1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0], 0.0, 100.0, 2.0).unwrap();
        assert!((out.speed - 50.0).abs() < 1e-9 && (into.speed - 50.0).abs() < 1e-9);
        assert_eq!(
            Ease::to_bezier(Ease { speed: 0.0, influence: 0.5 }, Ease { speed: 0.0, influence: 0.25 }, 3.0, 3.0, 1.0),
            Ok([0.5, 0.0, 0.75, 1.0])
        );
        assert!(Ease::to_bezier(Ease { speed: 4.0, influence: 0.5 }, Ease { speed: 0.0, influence: 0.5 }, 3.0, 3.0, 1.0).is_err());
        assert!(Ease::from_bezier([0.0, 0.0, 1.0, 1.0], 0.0, 1.0, 1.0).is_err());
    }
}
