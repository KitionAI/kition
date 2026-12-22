// Copied from kition-sdk crates/kition-kdm/src/decimal.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Decimal text and whole units, exactly: how a time an agent writes in seconds or in quarter
//! notes becomes a whole number of ticks or beats, and back ([`crate::tick`], [`crate::beat`]).
//! Nothing here goes through a float.

/// Why a text gave no units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// It is not a number as JSON writes one.
    NotANumber,
    /// It lies beyond `max` units either way.
    OutOfRange,
}

/// The nearest whole number of units to the decimal `text`, as JSON writes a number (`-12.5`,
/// `1e-3`), at `per_one` units to 1. Read digit by digit, for any number of digits; half a unit
/// rounds away from zero. `max` is the largest magnitude taken.
pub(crate) fn nearest_units(text: &str, per_one: u64, max: i64) -> Result<i64, Unread> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (number, exponent) = match rest.find(['e', 'E']) {
        Some(at) => {
            let exponent = &rest[at + 1..];
            let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Unread::NotANumber);
            }
            // Beyond ±400 the value is 0 or out of range whatever the digits: clamp, never overflow.
            let magnitude: i64 = digits.parse::<i64>().unwrap_or(i64::MAX).min(400);
            (&rest[..at], if exponent.starts_with('-') { -magnitude } else { magnitude })
        }
        None => (rest, 0),
    };
    let (whole, fraction) = match number.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        Some(_) => return Err(Unread::NotANumber),
        None => (number, ""),
    };
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (whole.len() > 1 && whole.starts_with('0'))
    {
        return Err(Unread::NotANumber);
    }
    let digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).map(|b| b - b'0').collect();
    // The decimal point stands after `point` of the digits.
    let point = i64::try_from(whole.len()).unwrap_or(i64::MAX).saturating_add(exponent);
    let split = usize::try_from(point.clamp(0, i64::try_from(digits.len()).unwrap_or(i64::MAX))).unwrap_or(0);
    let (head, tail) = digits.split_at(split);
    let limit = u128::from(max.unsigned_abs());
    let mut ones: u128 = 0;
    for digit in head.iter().copied().chain(std::iter::repeat_n(0, usize::try_from(point - split as i64).unwrap_or(0))) {
        ones = ones * 10 + u128::from(digit);
        // A unit is at most 1, so past `limit` ones the value is out of range.
        if ones > limit {
            return Err(Unread::OutOfRange);
        }
    }
    // Twice the units: the whole part, then the carry of twice `per_one` × the fraction
    // (`0.<tail>`, after the leading zeros a negative `point` puts there), digit by digit from the
    // right. A floor of a floor is the floor of the whole, so it is exact.
    let twice_per_one = 2 * u128::from(per_one);
    let mut carry: u128 = 0;
    for digit in tail.iter().rev() {
        carry = (u128::from(*digit) * twice_per_one + carry) / 10;
    }
    for _ in point.min(0)..0 {
        carry /= 10;
        if carry == 0 {
            break;
        }
    }
    // Half a unit rounds away from zero: the nearest unit is ⌈⌊twice⌋ / 2⌉.
    let magnitude = (ones * twice_per_one + carry).div_ceil(2);
    if magnitude > limit {
        return Err(Unread::OutOfRange);
    }
    let units = i64::try_from(magnitude).map_err(|_| Unread::OutOfRange)?;
    Ok(if negative { -units } else { units })
}

/// The shortest decimal, of at most `places` places, that [`nearest_units`] reads back as `units`.
pub(crate) fn shortest_text(units: i64, per_one: u64, max: i64, places: u32) -> String {
    let per_one_wide = i128::from(per_one);
    for places in 0..=places {
        let scaled = i128::from(units) * 10i128.pow(places);
        // The nearest multiple of 10^-places.
        let mut steps = scaled / per_one_wide;
        if 2 * (scaled % per_one_wide).abs() >= per_one_wide {
            steps += scaled.signum();
        }
        let text = decimal(steps, places);
        if nearest_units(&text, per_one, max) == Ok(units) {
            return text;
        }
    }
    decimal(i128::from(units) * 10i128.pow(places) / per_one_wide, places)
}

/// `steps` × 10^-`places` as a decimal, without trailing zeros after the point.
fn decimal(steps: i128, places: u32) -> String {
    let sign = if steps < 0 { "-" } else { "" };
    let digits = steps.unsigned_abs().to_string();
    let places = places as usize;
    if places == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = places + 1);
    let (whole, fraction) = padded.split_at(padded.len() - places);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{fraction}") }
}
