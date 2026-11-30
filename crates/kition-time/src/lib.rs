//! Millisecond timestamps.
//!
//! Every instant Kition stores or returns is a Unix timestamp in milliseconds
//! (`i64`): SQLite columns, HTTP JSON, and files Kition writes.
//!
//! This crate has no runtime dependencies, so it builds for `wasm32-unknown-unknown`.

use chrono::{TimeZone, Utc};

/// Milliseconds since the Unix epoch.
pub type Millis = i64;

/// The current time in Unix milliseconds.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn now_millis() -> Millis {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => Millis::try_from(elapsed.as_millis()).unwrap_or(Millis::MAX),
        Err(before) => Millis::try_from(before.duration().as_millis())
            .map(|millis| -millis)
            .unwrap_or(Millis::MIN),
    }
}

/// The current time in Unix milliseconds, from the page's `Date.now()`.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub fn now_millis() -> Millis {
    js_sys::Date::now() as Millis
}

/// Formats milliseconds as RFC 3339 in UTC, for logs and external services
/// that require text.
pub fn to_rfc3339(millis: Millis) -> String {
    Utc.timestamp_millis_opt(millis)
        .single()
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rfc3339() {
        assert_eq!(to_rfc3339(1_791_518_226_334), "2026-10-09T03:57:06.334Z");
    }

    #[test]
    fn now_is_milliseconds() {
        let now = now_millis();
        assert!(now > 1_700_000_000_000 && now < 10_000_000_000_000);
    }
}
