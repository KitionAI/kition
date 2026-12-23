// Copied from kition-sdk crates/kition-kdm/src/music_map.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The tempos, meters and sections of a piece of music (`KitModel` M29, the shared type
//! `kdm.MusicMap`), and the one definition of when a beat sounds ([`Timing`]).
//!
//! Music writes the map and film reads it, each through this module, so both find a beat on the
//! same tick. All of it is whole-number arithmetic: the result is the same on every platform.

use serde_json::{Map, Value, json};

use crate::beat::{BEATS_PER_QUARTER, Beat, MAX_BEATS};
use crate::tick::{MAX_TICKS, TICKS_PER_SECOND, Tick};

/// Beat units in a whole note.
const BEATS_PER_WHOLE: i64 = BEATS_PER_QUARTER * 4;

/// How long one step of a tempo ramp is: a 16th note.
const RAMP_STEP: i64 = BEATS_PER_QUARTER / 4;

/// One beat unit lasts this many ticks, divided by the tempo in thousandths of a beat a minute.
const TICKS_TIMES_MILLI_BPM: i128 = TICKS_PER_SECOND as i128 * 60_000 / BEATS_PER_QUARTER as i128;

/// The slowest and the fastest tempo, in thousandths of a beat a minute.
const MILLI_BPM: std::ops::RangeInclusive<u32> = 20_000..=400_000;

/// A tempo, from `start` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tempo {
    pub start: Beat,
    /// Quarter notes a minute, in thousandths.
    pub milli_bpm: u32,
    /// Whether the tempo moves in a line to the next one, instead of holding until it.
    pub ramp: bool,
}

/// A meter (time signature), from `start` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meter {
    pub start: Beat,
    pub numerator: u8,
    pub denominator: u8,
}

impl Meter {
    /// The length of one bar in beat units.
    pub fn bar(self) -> i64 {
        i64::from(self.numerator) * BEATS_PER_WHOLE / i64::from(self.denominator)
    }
}

/// A named part of the music: an intro, a verse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicSection {
    pub name: String,
    pub start: Beat,
    pub duration: Beat,
}

/// The tempos, the meters and, where the music is handed to another kit, the sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicMap {
    pub tempos: Vec<Tempo>,
    pub meters: Vec<Meter>,
    pub sections: Vec<MusicSection>,
}

impl Default for MusicMap {
    /// 120 beats a minute in 4/4.
    fn default() -> Self {
        MusicMap {
            tempos: vec![Tempo { start: Beat::ZERO, milli_bpm: 120_000, ramp: false }],
            meters: vec![Meter { start: Beat::ZERO, numerator: 4, denominator: 4 }],
            sections: Vec::new(),
        }
    }
}

/// Where a beat lies in its bar, for a person to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarPosition {
    /// The bar, counted from 1.
    pub bar: i64,
    /// How far into the bar.
    pub offset: Beat,
}

impl MusicMap {
    /// The map as stored: `{tempos, meters, sections?}`, checked ([`MusicMap::check`]).
    pub fn from_value(value: &Value) -> Result<MusicMap, String> {
        let form = "a music map is {tempos: [{start, bpm, ramp?}], meters: [{start, numerator, denominator}], sections?: [{name, start, duration}]}";
        let members = object(value, &["tempos", "meters", "sections"], form)?;
        let map = MusicMap {
            tempos: list(members, "tempos", form)?
                .iter()
                .enumerate()
                .map(|(at, item)| tempo(item).map_err(|why| format!("tempos[{at}]: {why}")))
                .collect::<Result<_, _>>()?,
            meters: list(members, "meters", form)?
                .iter()
                .enumerate()
                .map(|(at, item)| meter(item).map_err(|why| format!("meters[{at}]: {why}")))
                .collect::<Result<_, _>>()?,
            sections: match members.get("sections") {
                None => Vec::new(),
                Some(_) => list(members, "sections", form)?
                    .iter()
                    .enumerate()
                    .map(|(at, item)| section(item).map_err(|why| format!("sections[{at}]: {why}")))
                    .collect::<Result<_, _>>()?,
            },
        };
        map.check()?;
        Ok(map)
    }

    /// The map as stored. `sections` is left out when there are none.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        let tempos = self.tempos.iter().map(|tempo| {
            let (start, bpm) = (tempo.start, bpm_value(tempo.milli_bpm));
            if tempo.ramp { json!({ "start": start, "bpm": bpm, "ramp": true }) } else { json!({ "start": start, "bpm": bpm }) }
        });
        out.insert("tempos".into(), tempos.collect());
        out.insert(
            "meters".into(),
            self.meters.iter().map(|m| json!({ "start": m.start, "numerator": m.numerator, "denominator": m.denominator })).collect(),
        );
        if !self.sections.is_empty() {
            out.insert(
                "sections".into(),
                self.sections.iter().map(|s| json!({ "name": s.name, "start": s.start, "duration": s.duration })).collect(),
            );
        }
        Value::Object(out)
    }

    /// Whether the map can be played: a tempo and a meter from 0 on, each list in increasing order,
    /// every meter on a bar line of the one before, no ramp without a tempo to reach, and sections
    /// that do not overlap.
    pub fn check(&self) -> Result<(), String> {
        in_order("tempos", self.tempos.iter().map(|tempo| tempo.start))?;
        in_order("meters", self.meters.iter().map(|meter| meter.start))?;
        for (at, tempo) in self.tempos.iter().enumerate() {
            if !MILLI_BPM.contains(&tempo.milli_bpm) {
                return Err(format!("tempos[{at}]: `bpm` is from 20 to 400, not {}", bpm_value(tempo.milli_bpm)));
            }
        }
        if self.tempos.last().is_some_and(|tempo| tempo.ramp) {
            return Err("the last tempo has no tempo after it to `ramp` to".into());
        }
        for (at, meter) in self.meters.iter().enumerate() {
            if !(1..=32).contains(&meter.numerator) || !matches!(meter.denominator, 1 | 2 | 4 | 8 | 16 | 32) {
                return Err(format!(
                    "meters[{at}]: `numerator` is from 1 to 32 and `denominator` is 1, 2, 4, 8, 16 or 32, not {}/{}",
                    meter.numerator, meter.denominator
                ));
            }
        }
        for (at, (meter, next)) in self.meters.iter().zip(self.meters.iter().skip(1)).enumerate() {
            if (next.start.units() - meter.start.units()) % meter.bar() != 0 {
                return Err(format!("meters[{}]: a meter starts on a bar line, and {} is inside a bar", at + 1, next.start.quarters_text()));
            }
        }
        let mut free = 0;
        for (at, section) in self.sections.iter().enumerate() {
            let (start, duration) = (section.start.units(), section.duration.units());
            if duration <= 0 {
                return Err(format!("sections[{at}]: `duration` is above 0"));
            }
            if start < free {
                return Err(format!("sections[{at}]: it starts before 0 or before the section ahead of it ends"));
            }
            free = start + duration;
            if free > MAX_BEATS {
                return Err(format!("sections[{at}]: it ends past 65536 quarter notes"));
            }
        }
        Ok(())
    }

    /// When each beat sounds.
    pub fn timing(&self) -> Result<Timing, String> {
        self.check()?;
        Ok(Timing { spans: spans(&self.tempos)? })
    }

    /// The meter at `beat`.
    fn meter_at(&self, beat: Beat) -> usize {
        self.meters.partition_point(|meter| meter.start <= beat).saturating_sub(1)
    }

    /// The bar `beat` lies in and how far into it. A beat before 0 is read as 0.
    pub fn position(&self, beat: Beat) -> BarPosition {
        let beat = beat.max(Beat::ZERO);
        let at = self.meter_at(beat);
        let changes = self.meters.iter().zip(self.meters.iter().skip(1)).take(at);
        let before: i64 = changes.map(|(meter, next)| (next.start.units() - meter.start.units()) / meter.bar()).sum();
        let Some(meter) = self.meters.get(at) else { return BarPosition { bar: 1, offset: beat } };
        let into = beat.units() - meter.start.units();
        BarPosition { bar: 1 + before + into / meter.bar(), offset: Beat::new(into % meter.bar()).unwrap_or_default() }
    }

    /// Whether `beat` is the start of a bar.
    pub fn is_bar_line(&self, beat: Beat) -> bool {
        beat >= Beat::ZERO && self.position(beat).offset == Beat::ZERO
    }

    /// The definition of `kdm.MusicMap` in the description language (`KitModel` M31).
    pub fn definition() -> Value {
        json!({
            "description": "The tempos and meters of a piece of music, written and read whole, and, where it is handed to another kit, its sections. Kition computes when a beat sounds from it, the same everywhere.",
            "members": {
                "tempos": {
                    "description": "The tempos, the first from 0, in increasing order.",
                    "items": {
                        "members": {
                            "start": { "type": "kdm.Beat", "minimum": 0, "description": "From where on." },
                            "bpm": { "kind": "number", "minimum": 20, "maximum": 400, "description": "Quarter notes a minute, with at most three decimals." },
                            "ramp": { "kind": "boolean", "optional": true, "description": "Move in a line to the next tempo, in steps of a 16th note, instead of holding until it." }
                        }
                    }
                },
                "meters": {
                    "description": "The meters (time signatures), the first from 0, in increasing order, each on a bar line.",
                    "items": {
                        "members": {
                            "start": { "type": "kdm.Beat", "minimum": 0, "description": "From where on." },
                            "numerator": { "kind": "integer", "minimum": 1, "maximum": 32, "description": "How many notes a bar holds." },
                            "denominator": { "kind": "integer", "minimum": 1, "maximum": 32, "description": "Which notes: 1, 2, 4, 8, 16 or 32." }
                        }
                    }
                },
                "sections": {
                    "optional": true,
                    "description": "The named parts in order, not overlapping.",
                    "items": {
                        "members": {
                            "name": { "kind": "string", "description": "What the part is called." },
                            "start": { "type": "kdm.Beat", "minimum": 0 },
                            "duration": { "type": "kdm.Beat", "minimum": 1 }
                        }
                    }
                }
            }
        })
    }
}

/// A stretch of one tempo: beat `start` sounds at tick `at`, and one beat unit lasts
/// `TICKS_TIMES_MILLI_BPM / milli_bpm` ticks.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: i64,
    at: i64,
    milli_bpm: u32,
}

impl Span {
    /// The tick of `beat`, rounded once from the start of the span: half a tick goes to the even one.
    fn tick(self, beat: i64) -> i128 {
        i128::from(self.at) + divide_to_even(i128::from(beat - self.start) * TICKS_TIMES_MILLI_BPM, i128::from(self.milli_bpm))
    }
}

/// When beats sound: the tempos as stretches of one tempo each. A ramp is cut into 16th notes, each
/// at the tempo of its middle, to a thousandth of a beat a minute: how far the tempo has moved from
/// the ramp's own is rounded, a half to the even number, and then added to it (`KitModel` M29).
#[derive(Clone, Debug)]
pub struct Timing {
    spans: Vec<Span>,
}

impl Timing {
    /// The tick `beat` sounds at, from the start of the music. Refused before 0 and past the
    /// longest time a tick holds (about 9.85 hours).
    pub fn tick_at(&self, beat: Beat) -> Result<Tick, String> {
        if beat < Beat::ZERO {
            return Err(format!("the music starts at 0, not at {}", beat.quarters_text()));
        }
        let at = self.spans.partition_point(|span| span.start <= beat.units()).saturating_sub(1);
        let tick = self.spans.get(at).map_or(0, |span| span.tick(beat.units()));
        i64::try_from(tick).map_err(|_| too_long()).and_then(|tick| Tick::new(tick).map_err(|_| too_long()))
    }

    /// The last beat unit that sounds at `tick` or before; 0 before the music starts.
    pub fn beat_at(&self, tick: Tick) -> Beat {
        let tick = tick.ticks().max(0);
        let at = self.spans.partition_point(|span| span.at <= tick).saturating_sub(1);
        let Some(span) = self.spans.get(at) else { return Beat::ZERO };
        let guess = i128::from(tick - span.at) * i128::from(span.milli_bpm) / TICKS_TIMES_MILLI_BPM;
        // A unit lasts millions of ticks, so rounding moves the answer by one unit at most.
        let mut beat = span.start + i64::try_from(guess).unwrap_or(MAX_BEATS) + 1;
        while beat > span.start && span.tick(beat) > i128::from(tick) {
            beat -= 1;
        }
        Beat::new(beat.min(MAX_BEATS)).unwrap_or_default()
    }

    /// The tempo at `beat`, in thousandths of a beat a minute.
    pub fn milli_bpm_at(&self, beat: Beat) -> u32 {
        let at = self.spans.partition_point(|span| span.start <= beat.units()).saturating_sub(1);
        self.spans.get(at).map_or(120_000, |span| span.milli_bpm)
    }
}

fn too_long() -> String {
    format!("the music is longer than {MAX_TICKS} ticks (about 9.85 hours)")
}

/// The stretches of one tempo in `tempos`, ramps cut into steps.
fn spans(tempos: &[Tempo]) -> Result<Vec<Span>, String> {
    let mut spans: Vec<Span> = Vec::with_capacity(tempos.len());
    let mut push = |start: i64, milli_bpm: u32| -> Result<(), String> {
        let at = match spans.last() {
            Some(last) => i64::try_from(last.tick(start)).ok().filter(|tick| *tick <= MAX_TICKS).ok_or_else(too_long)?,
            None => 0,
        };
        spans.push(Span { start, at, milli_bpm });
        Ok(())
    };
    for (at, tempo) in tempos.iter().enumerate() {
        let from = tempo.start.units();
        let Some(next) = tempos.get(at + 1).filter(|_| tempo.ramp) else {
            push(from, tempo.milli_bpm)?;
            continue;
        };
        let to = next.start.units();
        let change = i128::from(next.milli_bpm) - i128::from(tempo.milli_bpm);
        let mut start = from;
        while start < to {
            let end = (start + RAMP_STEP).min(to);
            // The tempo at the middle of the step: (start + end) / 2 − from, over to − from.
            let moved = divide_to_even(change * i128::from(start + end - 2 * from), 2 * i128::from(to - from));
            push(start, u32::try_from(i128::from(tempo.milli_bpm) + moved).unwrap_or(tempo.milli_bpm))?;
            start = end;
        }
    }
    Ok(spans)
}

/// `value / by`, `by` above 0, to the nearest whole number; a half goes to the even one.
fn divide_to_even(value: i128, by: i128) -> i128 {
    let (whole, rest) = (value.div_euclid(by), value.rem_euclid(by));
    match (2 * rest).cmp(&by) {
        std::cmp::Ordering::Less => whole,
        std::cmp::Ordering::Greater => whole + 1,
        std::cmp::Ordering::Equal => whole + whole.rem_euclid(2),
    }
}

/// Thousandths of a beat a minute as the number written: `120`, `92.5`.
fn bpm_value(milli_bpm: u32) -> Value {
    if milli_bpm.is_multiple_of(1000) { json!(milli_bpm / 1000) } else { json!(f64::from(milli_bpm) / 1000.0) }
}

fn object<'a>(value: &'a Value, known: &[&str], form: &str) -> Result<&'a Map<String, Value>, String> {
    let Value::Object(members) = value else { return Err(format!("{form}, not {value}")) };
    match members.keys().find(|key| !known.contains(&key.as_str())) {
        Some(other) => Err(format!("{form}; it has no `{other}`")),
        None => Ok(members),
    }
}

fn list<'a>(members: &'a Map<String, Value>, name: &str, form: &str) -> Result<&'a Vec<Value>, String> {
    members.get(name).and_then(Value::as_array).ok_or_else(|| format!("{form}: `{name}` is a list"))
}

fn beat(members: &Map<String, Value>, name: &str) -> Result<Beat, String> {
    members.get(name).ok_or_else(|| format!("`{name}` is missing")).and_then(Beat::from_value)
}

fn tempo(value: &Value) -> Result<Tempo, String> {
    let members = object(value, &["start", "bpm", "ramp"], "a tempo is {start, bpm, ramp?}")?;
    let bpm = members.get("bpm").and_then(Value::as_f64).ok_or("`bpm` is a number of quarter notes a minute")?;
    let milli = (bpm * 1000.0).round();
    // Dividing by 1000 gives the float nearest to the decimal, which is what reading it gave.
    if !(0.0..=1e9).contains(&milli) || milli / 1000.0 != bpm {
        return Err(format!("`bpm` has at most three decimals, not {bpm}"));
    }
    let ramp = match members.get("ramp") {
        None => false,
        Some(Value::Bool(ramp)) => *ramp,
        Some(other) => return Err(format!("`ramp` is true or false, not {other}")),
    };
    Ok(Tempo { start: beat(members, "start")?, milli_bpm: milli as u32, ramp })
}

fn meter(value: &Value) -> Result<Meter, String> {
    let members = object(value, &["start", "numerator", "denominator"], "a meter is {start, numerator, denominator}")?;
    let small = |name: &str| {
        members.get(name).and_then(Value::as_u64).and_then(|n| u8::try_from(n).ok()).ok_or_else(|| format!("`{name}` is a whole number from 1 to 32"))
    };
    Ok(Meter { start: beat(members, "start")?, numerator: small("numerator")?, denominator: small("denominator")? })
}

fn section(value: &Value) -> Result<MusicSection, String> {
    let members = object(value, &["name", "start", "duration"], "a section is {name, start, duration}")?;
    let name = members.get("name").and_then(Value::as_str).ok_or("`name` is a string")?;
    Ok(MusicSection { name: name.to_owned(), start: beat(members, "start")?, duration: beat(members, "duration")? })
}

fn in_order(name: &str, mut starts: impl Iterator<Item = Beat>) -> Result<(), String> {
    match starts.next() {
        Some(Beat::ZERO) => {}
        Some(first) => return Err(format!("the first of `{name}` starts at 0, not at {}", first.quarters_text())),
        None => return Err(format!("`{name}` has at least one item, from 0 on")),
    }
    let mut last = Beat::ZERO;
    for start in starts {
        if start <= last {
            return Err(format!("`{name}` are in increasing order, and {} is not after {}", start.quarters_text(), last.quarters_text()));
        }
        last = start;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const Q: i64 = BEATS_PER_QUARTER;

    fn at(units: i64) -> Beat {
        Beat::new(units).unwrap()
    }

    fn map(tempos: Value, meters: Value) -> Result<MusicMap, String> {
        MusicMap::from_value(&json!({ "tempos": tempos, "meters": meters }))
    }

    fn timing(tempos: Value) -> Timing {
        map(tempos, json!([{ "start": 0, "numerator": 4, "denominator": 4 }])).unwrap().timing().unwrap()
    }

    /// Times worked out by hand: a quarter note at 120 is half a second, at 110 it is 6/11 of one.
    #[test]
    fn a_beat_sounds_at_its_tempos_time() {
        let steady = timing(json!([{ "start": 0, "bpm": 120 }]));
        assert_eq!(steady.tick_at(at(Q)).unwrap().ticks(), TICKS_PER_SECOND / 2);
        assert_eq!(steady.tick_at(at(64 * Q)).unwrap().seconds(), 32.0);
        // 254,016,000,000 × 6 / 11 = 138,554,181,818.18…
        assert_eq!(timing(json!([{ "start": 0, "bpm": 110 }])).tick_at(at(Q)).unwrap().ticks(), 138_554_181_818);
        // 60 / 92.5 s = 164,767,135,135.13… ticks.
        assert_eq!(timing(json!([{ "start": 0, "bpm": 92.5 }])).tick_at(at(Q)).unwrap().ticks(), 164_767_135_135);
        // Four quarters at 120 (2 s), then at 60 (1 s each).
        let two = timing(json!([{ "start": 0, "bpm": 120 }, { "start": 4 * Q, "bpm": 60 }]));
        assert_eq!(two.tick_at(at(4 * Q)).unwrap().seconds(), 2.0);
        assert_eq!(two.tick_at(at(6 * Q)).unwrap().seconds(), 4.0);
        assert_eq!((two.milli_bpm_at(at(4 * Q - 1)), two.milli_bpm_at(at(4 * Q))), (120_000, 60_000));
    }

    /// A ramp from 60 to 120 over one quarter note: four 16ths at 67.5, 82.5, 97.5 and 112.5.
    #[test]
    fn a_ramp_goes_in_sixteenth_steps() {
        let ramp = timing(json!([{ "start": 0, "bpm": 60, "ramp": true }, { "start": Q, "bpm": 120 }]));
        let tempos: Vec<u32> = (0..5).map(|step| ramp.milli_bpm_at(at(step * Q / 4))).collect();
        assert_eq!(tempos, [67_500, 82_500, 97_500, 112_500, 120_000]);
        let exact = 15.0 / 67.5 + 15.0 / 82.5 + 15.0 / 97.5 + 15.0 / 112.5;
        assert!((ramp.tick_at(at(Q)).unwrap().seconds() - exact).abs() < 1e-10);
        // The time under a straight line is ln 2 seconds; the steps are within 5 ms of it.
        assert!((exact - std::f64::consts::LN_2).abs() < 0.005);
    }

    /// The rule of `KitModel` M29 as another program writes it: the tempo's move is rounded, a half to
    /// the even number, before it is added to the tempo the ramp starts at.
    #[test]
    fn a_ramp_step_rounds_how_far_the_tempo_has_moved() {
        let one_step =
            |from: f64, to: f64| timing(json!([{ "start": 0, "bpm": from, "ramp": true }, { "start": Q / 4, "bpm": to }])).milli_bpm_at(at(0));
        assert_eq!((one_step(120.0, 120.001), one_step(120.001, 120.002)), (120_000, 120_001));
        assert_eq!((one_step(120.002, 120.001), one_step(120.001, 120.004)), (120_002, 120_003));

        // The last step is shorter: from 0 to 6,000 units in steps of 2,520, 2,520 and 960.
        let (from, change, end) = (90_000, 51_500, 6_000);
        let ramp = timing(json!([{ "start": 0, "bpm": 90, "ramp": true }, { "start": end, "bpm": 141.5 }]));
        let nearest = |value: i64, by: i64| {
            let (whole, rest) = (value / by, value % by);
            if 2 * rest > by || (2 * rest == by && whole % 2 == 1) { whole + 1 } else { whole }
        };
        let mut tick = 0;
        for (a, b) in [(0, 2_520), (2_520, 5_040), (5_040, end)] {
            let tempo = from + nearest(change * (a + b), 2 * end);
            assert_eq!(i64::from(ramp.milli_bpm_at(at(a))), tempo);
            tick += nearest((b - a) * 1_512_000_000_000, tempo);
            assert_eq!(ramp.tick_at(at(b)).unwrap().ticks(), tick, "at {b}");
        }
    }

    /// Over many tempos, steady, changing and ramping: later beats sound later, and a beat's own
    /// tick finds the beat again, as does any tick before the next beat's.
    #[test]
    fn beats_and_ticks_go_back_and_forth() {
        let maps = [
            json!([{ "start": 0, "bpm": 20 }]),
            json!([{ "start": 0, "bpm": 400 }]),
            json!([{ "start": 0, "bpm": 174 }]),
            json!([{ "start": 0, "bpm": 110.123 }, { "start": 12_345, "bpm": 333.333 }, { "start": 12_346, "bpm": 71.7 }]),
            json!([{ "start": 0, "bpm": 90, "ramp": true }, { "start": 100_000, "bpm": 141.5, "ramp": true }, { "start": 190_001, "bpm": 60 }]),
        ];
        for tempos in maps {
            let timing = timing(tempos.clone());
            for units in (0..300_000).step_by(7).chain(12_340..12_350) {
                let tick = timing.tick_at(at(units)).unwrap();
                let next = timing.tick_at(at(units + 1)).unwrap();
                assert!(tick < next, "{units} of {tempos}");
                assert_eq!(timing.beat_at(tick), at(units), "{tempos}");
                assert_eq!(timing.beat_at(Tick::new(next.ticks() - 1).unwrap()), at(units), "{tempos}");
            }
            assert_eq!(timing.beat_at(Tick::new(-5).unwrap()), Beat::ZERO);
        }
    }

    #[test]
    fn music_longer_than_a_tick_holds_is_refused() {
        let slow = timing(json!([{ "start": 0, "bpm": 20 }]));
        assert!(slow.tick_at(at(MAX_BEATS)).unwrap_err().contains("9.85 hours"));
        assert!(slow.tick_at(at(-1)).is_err());
        assert_eq!(timing(json!([{ "start": 0, "bpm": 400 }])).beat_at(Tick::new(MAX_TICKS).unwrap()), at(MAX_BEATS));
        let late =
            map(json!([{ "start": 0, "bpm": 20 }, { "start": MAX_BEATS, "bpm": 60 }]), json!([{ "start": 0, "numerator": 4, "denominator": 4 }]))
                .unwrap();
        assert!(late.timing().is_err());
    }

    #[test]
    fn bars_follow_the_meters() {
        let map = map(
            json!([{ "start": 0, "bpm": 120 }]),
            json!([{ "start": 0, "numerator": 4, "denominator": 4 }, { "start": 8 * Q, "numerator": 6, "denominator": 8 }, { "start": 14 * Q, "numerator": 5, "denominator": 16 }]),
        )
        .unwrap();
        let read = |units: i64| (map.position(at(units)).bar, map.position(at(units)).offset.units());
        assert_eq!(read(0), (1, 0));
        assert_eq!(read(4 * Q + 5), (2, 5));
        assert_eq!(read(8 * Q), (3, 0));
        assert_eq!(read(11 * Q), (4, 0), "a bar of 6/8 is three quarter notes");
        assert_eq!(read(14 * Q + 5 * Q / 4), (6, 0), "a bar of 5/16");
        assert!(map.is_bar_line(at(11 * Q)) && !map.is_bar_line(at(12 * Q)) && !map.is_bar_line(at(-4 * Q)));
    }

    #[test]
    fn a_map_is_written_and_read_back_the_same() {
        let value = json!({
            "tempos": [{ "start": 0, "bpm": 120 }, { "start": 161_280, "bpm": 92.5, "ramp": true }, { "start": 201_600, "bpm": 140.125 }],
            "meters": [{ "start": 0, "numerator": 3, "denominator": 4 }],
            "sections": [{ "name": "Intro", "start": 0, "duration": 60_480 }, { "name": "Verse", "start": 90_720, "duration": 30_240 }]
        });
        assert_eq!(MusicMap::from_value(&value).unwrap().to_value(), value);
        for milli_bpm in 20_000..=400_000 {
            let written = json!({ "start": 0, "bpm": bpm_value(milli_bpm) });
            assert_eq!(tempo(&written).map(|tempo| tempo.milli_bpm), Ok(milli_bpm));
        }
        assert_eq!(MusicMap::from_value(&MusicMap::default().to_value()), Ok(MusicMap::default()));
    }

    #[test]
    fn a_map_that_cannot_be_played_is_refused() {
        let four = json!([{ "start": 0, "numerator": 4, "denominator": 4 }]);
        let steady = json!([{ "start": 0, "bpm": 120 }]);
        for tempos in [
            json!([]),
            json!([{ "start": 5, "bpm": 120 }]),
            json!([{ "start": 0, "bpm": 120 }, { "start": 0, "bpm": 90 }]),
            json!([{ "start": 0, "bpm": 19.999 }]),
            json!([{ "start": 0, "bpm": 401 }]),
            json!([{ "start": 0, "bpm": 120.0001 }]),
            json!([{ "start": 0, "bpm": "120" }]),
            json!([{ "start": 0, "bpm": 120, "ramp": true }]),
            json!([{ "start": 0, "bpm": 120, "curve": "linear" }]),
        ] {
            assert!(map(tempos.clone(), four.clone()).is_err(), "{tempos}");
        }
        for meters in [
            json!([]),
            json!([{ "start": 0, "numerator": 4, "denominator": 3 }]),
            json!([{ "start": 0, "numerator": 0, "denominator": 4 }]),
            json!([{ "start": 0, "numerator": 33, "denominator": 4 }]),
            json!([{ "start": 0, "numerator": 4, "denominator": 4 }, { "start": Q, "numerator": 3, "denominator": 4 }]),
        ] {
            assert!(map(steady.clone(), meters.clone()).is_err(), "{meters}");
        }
        for sections in [
            json!([{ "name": "A", "start": 0, "duration": 0 }]),
            json!([{ "name": "A", "start": -1, "duration": 5 }]),
            json!([{ "name": "A", "start": 0, "duration": 10 }, { "name": "B", "start": 9, "duration": 5 }]),
            json!([{ "name": "A", "start": MAX_BEATS, "duration": 1 }]),
            json!({}),
        ] {
            let value = json!({ "tempos": steady, "meters": four, "sections": sections });
            assert!(MusicMap::from_value(&value).is_err(), "{value}");
        }
    }
}
