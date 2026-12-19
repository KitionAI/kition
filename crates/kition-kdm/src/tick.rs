// Copied from kition-sdk crates/kition-kdm/src/tick.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A time as film and motion store it (`KitModel` M29, the shared type `kdm.Tick`): a whole number
//! of ticks, 254,016,000,000 a second, so every common frame rate and sample rate lands on a
//! whole tick. It is stored as a JSON integer and nothing else, within ±2^53 ticks (about 9.85
//! hours), the range a JSON number holds exactly; a value outside it is refused, never rounded.
//!
//! An agent never sees a tick (decisions-batch3 F1, F2): it writes and reads a time as one JSON
//! number of seconds, and Kition converts at the agent boundary. [`Tick::from_seconds_text`] reads
//! the decimal an agent wrote exactly (never through a float) as the nearest tick, and
//! [`Tick::seconds_text`] writes the shortest decimal that reads back as the same tick, so a time
//! read and written back is the same tick over the whole range.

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

    /// The nearest tick to the decimal number `text` of seconds, as JSON writes a number
    /// (`-12.5`, `4433.000000000004`, `1e-3`): read exactly, digit by digit, never through a
    /// float, and a half tick rounds away from zero. Refused when it is not a JSON number or lies
    /// beyond ±2^53 ticks.
    pub fn from_seconds_text(text: &str) -> Result<Tick, String> {
        let not = || format!("`{text}` is not a number of seconds (a JSON number such as `1.5`)");
        let (negative, rest) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (number, exponent) = match rest.find(['e', 'E']) {
            Some(at) => {
                let exponent = &rest[at + 1..];
                let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(not());
                }
                // Beyond ±400 the value is 0 or out of range whatever the digits: clamp, never overflow.
                let magnitude: i64 = digits.parse::<i64>().unwrap_or(i64::MAX).min(400);
                (&rest[..at], if exponent.starts_with('-') { -magnitude } else { magnitude })
            }
            None => (rest, 0),
        };
        let (whole, fraction) = match number.split_once('.') {
            Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
            Some(_) => return Err(not()),
            None => (number, ""),
        };
        if whole.is_empty()
            || !whole.bytes().all(|b| b.is_ascii_digit())
            || !fraction.bytes().all(|b| b.is_ascii_digit())
            || (whole.len() > 1 && whole.starts_with('0'))
        {
            return Err(not());
        }
        let out_of_range = || format!("{text} seconds is not a time within ±{MAX_TICKS} ticks (about 9.85 hours)");
        // The digits with the decimal point after `point` of them, moved by the exponent and by 6
        // (microseconds): `whole` is the whole number of microseconds, `rest` its fraction.
        let digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).map(|b| b - b'0').collect();
        let point = i64::try_from(whole.len()).unwrap_or(i64::MAX).saturating_add(exponent).saturating_add(6);
        let split = usize::try_from(point.clamp(0, i64::try_from(digits.len()).unwrap_or(i64::MAX))).unwrap_or(0);
        let (head, rest) = digits.split_at(split);
        let mut micros: u128 = 0;
        for digit in head.iter().copied().chain(std::iter::repeat_n(0, usize::try_from(point - split as i64).unwrap_or(0))) {
            micros = micros.checked_mul(10).and_then(|m| m.checked_add(u128::from(digit))).ok_or_else(out_of_range)?;
            if micros > MAX_TICKS as u128 {
                return Err(out_of_range());
            }
        }
        // Twice the time in ticks is 508,032 × the microseconds: the whole part, then the carry of
        // 508,032 × the fraction (`0.<rest>`, after the leading zeros a negative `point` puts
        // there), multiplied digit by digit from the right: exact for any number of digits.
        let mut carry: u128 = 0;
        for digit in rest.iter().rev() {
            carry = (u128::from(*digit) * 508_032 + carry) / 10;
        }
        for _ in point.min(0)..0 {
            carry /= 10;
            if carry == 0 {
                break;
            }
        }
        let twice = micros * 508_032 + carry;
        // Half a tick rounds away from zero: the nearest tick is ⌊(2 × ticks + 1) / 2⌋.
        let magnitude = twice.div_ceil(2);
        if magnitude > MAX_TICKS as u128 {
            return Err(out_of_range());
        }
        let ticks = i64::try_from(magnitude).map_err(|_| out_of_range())?;
        Tick::new(if negative { -ticks } else { ticks })
    }

    /// The time in seconds as the shortest decimal that [`Tick::from_seconds_text`] reads back as
    /// this tick (`1.5`, `0.033366666667`, `-2`): what an agent reads. At most 12 decimals.
    pub fn seconds_text(self) -> String {
        let ticks = i128::from(self.0);
        let per_second = i128::from(TICKS_PER_SECOND);
        for places in 0..=12u32 {
            let scale = 10i128.pow(places);
            // The nearest multiple of 10^-places seconds: ticks × 10^places / per_second, rounded.
            let scaled = ticks * scale;
            let mut units = scaled / per_second;
            let remainder = scaled % per_second;
            if 2 * remainder.abs() >= per_second {
                units += scaled.signum();
            }
            let text = decimal(units, places);
            if Tick::from_seconds_text(&text).is_ok_and(|tick| tick == self) {
                return text;
            }
        }
        decimal(ticks * 10i128.pow(12) / per_second, 12)
    }

    /// The time as an agent reads it: a JSON number of seconds, the value of
    /// [`Tick::seconds_text`] (as a float, which holds it exactly up to 2^50 ticks, about 74
    /// minutes; a host that prints the answer as text writes [`Tick::seconds_text`] itself).
    pub fn seconds_value(self) -> Value {
        self.seconds_text().parse::<f64>().ok().and_then(serde_json::Number::from_f64).map_or(Value::Null, |number| {
            // A whole number of seconds reads as an integer (`2`, not `2.0`).
            match number.as_f64() {
                Some(seconds) if seconds.fract() == 0.0 && seconds.abs() < 9.0e15 => Value::from(seconds as i64),
                _ => Value::Number(number),
            }
        })
    }

    /// A time an agent wrote: a JSON number of seconds, read exactly from its decimal text
    /// ([`Tick::from_seconds_text`]). Anything else (ticks in an object, `{"seconds": x}`, a
    /// string) is refused naming the one form.
    pub fn from_seconds_value(value: &Value) -> Result<Tick, String> {
        match value {
            Value::Number(number) => Tick::from_seconds_text(&number.to_string()),
            other => Err(format!("a time is a JSON number of seconds (`1.5`), not {other}")),
        }
    }

    /// The definition of `kdm.Tick` (`KitModel` M29, M31), in the description language a
    /// schema's members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        json!({
            "kind": "integer",
            "unit": "tick",
            "minimum": -MAX_TICKS,
            "maximum": MAX_TICKS,
            "description": "A time or a duration, stored in ticks, 254,016,000,000 a second, as a JSON integer within ±2^53 (about 9.85 hours). An agent writes and reads it as a JSON number of seconds (`1.5`), on the composition's or sequence's time; Kition converts it exactly at the agent boundary."
        })
    }
}

/// `units` × 10^-`places` as a decimal, without trailing zeros after the point.
fn decimal(units: i128, places: u32) -> String {
    let sign = if units < 0 { "-" } else { "" };
    let digits = units.unsigned_abs().to_string();
    let places = places as usize;
    if places == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = places + 1);
    let (whole, fraction) = padded.split_at(padded.len() - places);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{fraction}") }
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

    /// Seconds read exactly from their decimal text, half a tick away from zero, and refused when
    /// they are no JSON number or out of range.
    #[test]
    fn seconds_are_read_exactly_from_their_decimal_text() {
        let read = |text: &str| Tick::from_seconds_text(text).map(Tick::ticks);
        assert_eq!(read("1.5"), Ok(381_024_000_000));
        assert_eq!(read("-1.5"), Ok(-381_024_000_000));
        assert_eq!(read("0"), Ok(0));
        assert_eq!(read("1e-3"), Ok(254_016_000));
        assert_eq!(read("2E+1"), Ok(5_080_320_000_000));
        assert_eq!(read("0.0333666666666666666666666666666666666666667"), Ok(8_475_667_200), "one frame at 29.97, any number of digits");
        // Half a tick (1/508032000000 s = 0.0000000000019683...) rounds up; just under it, down.
        assert_eq!(read("0.00000000000196837"), Ok(0));
        assert_eq!(read("0.00000000000196838"), Ok(1));
        assert_eq!(read("-0.00000000000196838"), Ok(-1));
        // An exact half tick: 1984.5 ticks is 3969 / 508032000000 s = 1 / 128000000 s exactly.
        assert_eq!(read("0.0000000078125"), Ok(1985), "half a tick rounds away from zero");
        assert_eq!(read("-0.0000000078125"), Ok(-1985));
        assert_eq!(read("7.8125e-9"), Ok(1985));
        assert_eq!(read("0.00000000781249999999999999999999999999999"), Ok(1984));
        assert_eq!(read("35000.0"), Ok(35000 * TICKS_PER_SECOND));
        assert!(Tick::from_seconds_text("35460.5").is_err(), "beyond 2^53 ticks");
        for refused in ["", "-", "1.", ".5", "01", "1e", "1.5s", "+1", "NaN", "1e400", "40000", "1e-"] {
            assert!(Tick::from_seconds_text(refused).is_err(), "{refused}");
        }
        assert_eq!(read("1e-400"), Ok(0));
        assert_eq!(Tick::from_seconds_value(&json!(1.5)).map(Tick::ticks), Ok(381_024_000_000));
        for refused in [json!({ "seconds": 1 }), json!("1.5"), json!(null)] {
            assert!(Tick::from_seconds_value(&refused).unwrap_err().contains("a JSON number of seconds"), "{refused}");
        }
    }

    /// Every tick is written as the shortest decimal that reads back as the same tick, over the
    /// whole range and past 2^50 ticks, where a float of seconds no longer tells ticks apart.
    #[test]
    fn a_tick_written_in_seconds_reads_back_as_the_same_tick() {
        assert_eq!(Tick::new(381_024_000_000).unwrap().seconds_text(), "1.5");
        assert_eq!(Tick::new(-2 * TICKS_PER_SECOND).unwrap().seconds_text(), "-2");
        assert_eq!(Tick::new(8_475_667_200).unwrap().seconds_text(), "0.033366666667");
        assert_eq!(Tick::new(1).unwrap().seconds_text(), "0.000000000004");
        assert_eq!(Tick::new(381_024_000_000).unwrap().seconds_value(), json!(1.5));
        assert_eq!(Tick::new(2 * TICKS_PER_SECOND).unwrap().seconds_value(), json!(2));
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..200_000 {
            let ticks = (next() % (MAX_TICKS as u64 + 1)) as i64 * if next() % 2 == 0 { 1 } else { -1 };
            let tick = Tick::new(ticks).unwrap();
            let text = tick.seconds_text();
            assert_eq!(Tick::from_seconds_text(&text), Ok(tick), "{ticks} ticks as {text}");
            assert!(text.split('.').nth(1).is_none_or(|fraction| fraction.len() <= 12), "{text}");
        }
        for ticks in [MAX_TICKS, -MAX_TICKS, (1 << 50) + 1, (1 << 52) + 3, MAX_TICKS - 1] {
            let tick = Tick::new(ticks).unwrap();
            assert_eq!(Tick::from_seconds_text(&tick.seconds_text()), Ok(tick), "{ticks}");
        }
    }
}
