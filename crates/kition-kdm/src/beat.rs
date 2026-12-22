// Copied from kition-sdk crates/kition-kdm/src/beat.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A position or a length in music (`KitModel` M29, the shared type `kdm.Beat`): a whole number of
//! beat units, 10,080 to a quarter note, so every note value down to a 128th, and its triplet,
//! quintuplet, septuplet and ninth, lands on a whole unit. It is stored as a JSON integer.
//!
//! An agent never sees a unit: it writes and reads one JSON number of quarter notes (`1.5`), and
//! Kition converts at the agent boundary, as it does for [`crate::tick::Tick`]. When a beat sounds,
//! in seconds, is for the tempos to say: [`crate::music_map::Timing`].

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::decimal::{Unread, nearest_units, shortest_text};

/// Beat units in one quarter note: 2^5 × 3^2 × 5 × 7.
pub const BEATS_PER_QUARTER: i64 = 10_080;

/// The largest magnitude a beat value has: 65,536 quarter notes.
pub const MAX_BEATS: i64 = BEATS_PER_QUARTER * 65_536;

/// A position or a length in beat units ([`BEATS_PER_QUARTER`] a quarter note), within ±[`MAX_BEATS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Beat(i64);

impl Beat {
    pub const ZERO: Beat = Beat(0);

    /// `units`, when it lies within ±[`MAX_BEATS`].
    pub fn new(units: i64) -> Result<Beat, String> {
        if units.checked_abs().is_some_and(|abs| abs <= MAX_BEATS) {
            Ok(Beat(units))
        } else {
            Err(format!("a position in music is at most 65536 quarter notes ({MAX_BEATS} beat units) either way, not {units} units"))
        }
    }

    /// The number of beat units.
    pub fn units(self) -> i64 {
        self.0
    }

    /// A position as a stored value gives it: a JSON integer within ±[`MAX_BEATS`].
    pub fn from_value(value: &Value) -> Result<Beat, String> {
        match value.as_i64() {
            Some(units) => Beat::new(units),
            None => Err(format!("a position in music is a whole number of beat units ({BEATS_PER_QUARTER} a quarter note), not {value}")),
        }
    }

    /// The nearest beat unit to the decimal number `text` of quarter notes, as JSON writes a number,
    /// read exactly; half a unit rounds away from zero. A third of a quarter note takes four
    /// decimals (`0.3333`): `0.333` is three units short of it.
    pub fn from_quarters_text(text: &str) -> Result<Beat, String> {
        nearest_units(text, BEATS_PER_QUARTER.unsigned_abs(), MAX_BEATS).map(Beat).map_err(|why| match why {
            Unread::NotANumber => format!("`{text}` is not a number of quarter notes (a JSON number such as `1.5`)"),
            Unread::OutOfRange => format!("{text} is not a position within ±65536 quarter notes"),
        })
    }

    /// The position in quarter notes as the shortest decimal that [`Beat::from_quarters_text`] reads
    /// back as this beat (`1.5`, `0.3333`): what an agent reads. At most 5 decimals.
    pub fn quarters_text(self) -> String {
        shortest_text(self.0, BEATS_PER_QUARTER.unsigned_abs(), MAX_BEATS, 5)
    }

    /// The position as an agent reads it: a JSON number of quarter notes. A float holds every one
    /// exactly enough to read back as the same beat.
    pub fn quarters_value(self) -> Value {
        if self.0 % BEATS_PER_QUARTER == 0 {
            return Value::from(self.0 / BEATS_PER_QUARTER);
        }
        self.quarters_text().parse::<f64>().ok().and_then(serde_json::Number::from_f64).map_or(Value::Null, Value::Number)
    }

    /// A position an agent wrote: a JSON number of quarter notes. Anything else (`"1:2:0"`,
    /// `{"beats": 1}`) is refused naming the one form.
    pub fn from_quarters_value(value: &Value) -> Result<Beat, String> {
        match value {
            Value::Number(number) => Beat::from_quarters_text(&number.to_string()),
            other => Err(format!("a position in music is a JSON number of quarter notes (`1.5`), not {other}")),
        }
    }

    /// The definition of `kdm.Beat` (`KitModel` M29, M31), in the description language a schema's
    /// members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        json!({
            "kind": "integer",
            "unit": "beat",
            "minimum": -MAX_BEATS,
            "maximum": MAX_BEATS,
            "description": "A position or a length in music, stored in beat units, 10,080 a quarter note, as a JSON integer within 65,536 quarter notes either way. An agent writes and reads it as a JSON number of quarter notes (`1.5`), a position counted from 0 at the start of the song; Kition converts it exactly at the agent boundary."
        })
    }
}

impl Serialize for Beat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for Beat {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Beat::from_value(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_beat_is_a_json_integer_within_its_range() {
        assert_eq!(serde_json::to_value(Beat::new(5040).unwrap()).unwrap(), json!(5040));
        assert_eq!(serde_json::from_value::<Beat>(json!(-MAX_BEATS)).unwrap().units(), -MAX_BEATS);
        for refused in [json!(MAX_BEATS + 1), json!(1.5), json!("1"), json!({ "beats": 1 }), json!(null)] {
            assert!(serde_json::from_value::<Beat>(refused.clone()).is_err(), "{refused}");
        }
        assert!(Beat::new(i64::MIN).is_err());
    }

    /// Every note value music writes lands on a whole unit.
    #[test]
    fn note_values_and_their_tuplets_are_whole_units() {
        for tuplet in [1, 3, 5, 7, 9] {
            assert_eq!(BEATS_PER_QUARTER % tuplet, 0, "a quarter note in {tuplet}");
        }
        assert_eq!(BEATS_PER_QUARTER % 32, 0, "a 128th note");
        assert_eq!(BEATS_PER_QUARTER / 4 % 9, 0, "a 16th note in 9");
    }

    #[test]
    fn quarter_notes_are_read_exactly_from_their_decimal_text() {
        let read = |text: &str| Beat::from_quarters_text(text).map(Beat::units);
        assert_eq!(read("1.5"), Ok(15_120));
        assert_eq!(read("-0.25"), Ok(-2520));
        assert_eq!(read("0.3333"), Ok(3360), "a triplet eighth");
        assert_eq!(read("0.6667"), Ok(6720));
        assert_eq!(read("0.333"), Ok(3357), "three decimals are too few");
        assert_eq!(read("0.1429"), Ok(1440), "a septuplet");
        assert_eq!(read("1e1"), Ok(100_800));
        // 31.5 units is 0.003125 quarter notes exactly.
        assert_eq!(read("0.003125"), Ok(32), "half a unit rounds away from zero");
        assert_eq!(read("-0.003125"), Ok(-32));
        assert_eq!(read("0.0031249999999999999999999"), Ok(31));
        assert_eq!(read("65536"), Ok(MAX_BEATS));
        for refused in ["", "1.", ".5", "01", "1:2", "+1", "65536.1", "1e9"] {
            assert!(Beat::from_quarters_text(refused).is_err(), "{refused}");
        }
        for refused in [json!("1.5"), json!({ "beats": 1 }), json!(null)] {
            assert!(Beat::from_quarters_value(&refused).unwrap_err().contains("a JSON number of quarter notes"), "{refused}");
        }
    }

    /// The table the editor's TypeScript conversion is held to as well.
    #[test]
    fn the_shared_table_reads_the_same() {
        #[derive(serde::Deserialize)]
        struct Table {
            read: Vec<(Value, i64, Value)>,
            refused: Vec<Value>,
        }
        let table: Table = serde_json::from_str(include_str!("../tests/fixtures/beats.json")).unwrap();
        assert!(table.read.len() > 20 && table.refused.len() > 5);
        for (quarters, units, back) in &table.read {
            let beat = Beat::from_quarters_value(quarters).unwrap();
            assert_eq!(beat.units(), *units, "{quarters}");
            assert_eq!(beat.quarters_value(), *back, "{units}");
        }
        for refused in &table.refused {
            assert!(Beat::from_quarters_value(refused).is_err(), "{refused}");
        }
    }

    /// Every unit of the first 32 quarter notes, and units over the whole range, read back the same
    /// through the text and through the JSON number.
    #[test]
    fn a_beat_written_in_quarter_notes_reads_back_as_the_same_beat() {
        assert_eq!(Beat::new(3360).unwrap().quarters_value(), json!(0.3333));
        assert_eq!(Beat::new(20_160).unwrap().quarters_value(), json!(2));
        assert_eq!(Beat::new(-15_120).unwrap().quarters_text(), "-1.5");
        let spread = (0..200_000i64).map(|i| MAX_BEATS - i * 3301);
        for units in (0..BEATS_PER_QUARTER * 32).chain(spread) {
            let beat = Beat::new(units).unwrap();
            let text = beat.quarters_text();
            assert_eq!(Beat::from_quarters_text(&text), Ok(beat), "{units} units as {text}");
            assert_eq!(Beat::from_quarters_value(&beat.quarters_value()), Ok(beat), "{units}");
        }
    }
}
