// Copied from kition-sdk crates/kition-kit/src/clock.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The time a kit reads, in one place: now, and the local time a person reads on their clock.
//!
//! Every kit takes both from here (E24 of the platform's engine contract). An engine has no clock of
//! its own in WebAssembly, where the standard library's traps, and the browser's time zone needs
//! care ([`local_offset`]); a kit that wrote its own gave a fixed date, UTC, or nothing.
//!
//! Times are milliseconds since 1970-01-01T00:00Z. A local time is such a number too, moved by the
//! zone's offset: [`Civil::of`] reads its year, month, day and time of day.

/// Now, in UTC. In a page, the page's clock. In the headless kit, `SOURCE_DATE_EPOCH` (seconds),
/// when the host passes it, fixes the time, so the same steps save the same bytes.
#[must_use]
pub fn now() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        #[allow(clippy::cast_possible_truncation)]
        let now = js_sys::Date::now() as i64;
        now
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FIXED: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
        let fixed = FIXED.get_or_init(|| std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|seconds| fixed_time(&seconds)));
        fixed.unwrap_or_else(|| {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0))
        })
    }
}

/// The time a `SOURCE_DATE_EPOCH` fixes: whole seconds since 1970.
#[cfg(not(target_arch = "wasm32"))]
fn fixed_time(seconds: &str) -> Option<i64> {
    seconds.trim().parse::<i64>().ok().map(|seconds| seconds.saturating_mul(1000))
}

/// How far local time is ahead of UTC at `at`, in whole minutes (negative: behind). In a page, the
/// browser's time zone, with its daylight saving time at that moment. The headless kit has no local
/// time zone: its host fixes UTC, so that output does not depend on the machine (KHP A26), and this
/// is 0.
#[must_use]
pub fn local_offset(at: i64) -> i32 {
    #[cfg(target_arch = "wasm32")]
    {
        #[allow(clippy::cast_precision_loss)]
        let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at as f64));
        minutes_east(date.get_timezone_offset())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = at;
        0
    }
}

/// Whole minutes east of UTC from JavaScript's `getTimezoneOffset` (minutes west). A browser may
/// count the seconds of an old local time (Istanbul before 1910 is -116.93 in Chromium 156, -116 in
/// earlier ones): they are dropped here, once for every kit. No number (an impossible date) is 0.
#[cfg(any(target_arch = "wasm32", test))]
#[allow(clippy::cast_possible_truncation)]
fn minutes_east(offset: f64) -> i32 {
    // The cast drops the fraction, on either side of UTC, and makes no number 0.
    -offset as i32
}

/// The local time at `at` ([`local_offset`]): read it with [`Civil::of`].
#[must_use]
pub fn to_local(at: i64) -> i64 {
    at.saturating_add(i64::from(local_offset(at)) * 60_000)
}

/// The local time now.
#[must_use]
pub fn local_now() -> i64 {
    to_local(now())
}

/// A date and a time of day, as a calendar and a clock show them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Civil {
    /// What the time `millis` is called: in UTC, or locally for a time [`to_local`] moved.
    #[must_use]
    pub fn of(millis: i64) -> Self {
        let seconds = millis.div_euclid(1000);
        let (year, month, day) = date_of(seconds.div_euclid(86_400));
        let of_day = part(seconds.rem_euclid(86_400));
        Self { year, month, day, hour: of_day / 3600, minute: of_day % 3600 / 60, second: of_day % 60 }
    }
}

/// The date of a day count from 1970-01-01 (Howard Hinnant's algorithm).
fn date_of(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), part(month), part(day))
}

/// A part of a date or a time of day: small, and never negative.
fn part(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_offset_is_whole_minutes_east() {
        assert_eq!(minutes_east(-480.0), 480);
        assert_eq!(minutes_east(300.0), -300);
        // Istanbul before 1910 and Sao Paulo before 1914, as Chromium 156 counts them.
        assert_eq!(minutes_east(-116.933_333_333_333_34), 116);
        assert_eq!(minutes_east(186.466_666_666_666_67), -186);
        assert_eq!(minutes_east(0.0), 0);
        assert_eq!(minutes_east(f64::NAN), 0);
    }

    #[test]
    fn a_time_reads_as_a_calendar_and_a_clock_show_it() {
        let civil = |year, month, day, hour, minute, second| Civil { year, month, day, hour, minute, second };
        assert_eq!(Civil::of(0), civil(1970, 1, 1, 0, 0, 0));
        assert_eq!(Civil::of(1_792_764_309_999), civil(2026, 10, 23, 14, 5, 9));
        assert_eq!(Civil::of(951_782_400_000), civil(2000, 2, 29, 0, 0, 0));
        assert_eq!(Civil::of(-1), civil(1969, 12, 31, 23, 59, 59));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_fixed_time_is_whole_seconds() {
        assert_eq!(fixed_time(" 1794182400\n"), Some(1_794_182_400_000));
        assert_eq!(fixed_time("soon"), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_headless_kit_reads_utc() {
        assert_eq!(local_offset(now()), 0);
        assert_eq!(to_local(1_792_764_309_000), 1_792_764_309_000);
    }
}
