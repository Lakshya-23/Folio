//! Shared types, config, ids, errors, token counting.

pub mod config;
pub mod keys;

pub use config::{Config, ReplayMode, Role};

/// Deterministic ids and clock, for the bundled demo: with identical inputs every prompt is
/// byte-identical between the recording and a replay, so the replay cache (keyed on the exact
/// request) hits. Off by default; process-wide while on.
pub mod det {
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

    static ON: AtomicBool = AtomicBool::new(false);
    static IDS: AtomicU64 = AtomicU64::new(0);
    static BASE_MS: AtomicI64 = AtomicI64::new(0);
    static TICKS: AtomicI64 = AtomicI64::new(0);

    /// Turn deterministic mode on: ids count up from 1, the clock starts at `base` (RFC 3339)
    /// and advances one millisecond per reading.
    pub fn enable(base: &str) {
        let ms = chrono::DateTime::parse_from_rfc3339(base)
            .map(|d| d.timestamp_millis())
            .unwrap_or(0);
        BASE_MS.store(ms, Ordering::SeqCst);
        TICKS.store(0, Ordering::SeqCst);
        IDS.store(0, Ordering::SeqCst);
        ON.store(true, Ordering::SeqCst);
    }

    pub fn disable() {
        ON.store(false, Ordering::SeqCst);
    }

    pub fn is_on() -> bool {
        ON.load(Ordering::SeqCst)
    }

    pub(crate) fn next_id() -> u64 {
        IDS.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn now_ms() -> i64 {
        BASE_MS.load(Ordering::SeqCst) + TICKS.fetch_add(1, Ordering::SeqCst)
    }

    /// Turns deterministic mode off when dropped.
    pub struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            disable();
        }
    }

    /// [`enable`] until the returned guard is dropped.
    pub fn scoped(base: &str) -> Guard {
        enable(base);
        Guard
    }
}

/// A new time-ordered unique id with a short label prefix, e.g. `fact_0193…`.
pub fn new_id(prefix: &str) -> String {
    if det::is_on() {
        // Same width as a v7 uuid; the `d` marks deterministic (demo) ids.
        return format!("{prefix}_d{:031x}", det::next_id());
    }
    format!("{prefix}_{}", uuid::Uuid::now_v7().simple())
}

/// Current time as RFC 3339 (UTC).
pub fn now_rfc3339() -> String {
    if det::is_on() {
        let ms = det::now_ms();
        if let Some(t) = chrono::DateTime::from_timestamp_millis(ms) {
            return t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        }
    }
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Rough token estimate (≈4 chars/token). Provider-neutral; used for budgets and folding.
pub fn est_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Normalise a timestamp to RFC 3339 UTC with millis (`2026-01-05T09:00:00.000Z`) so stored
/// times compare correctly as strings. Accepts RFC 3339 and `YYYY-MM-DD[ T]HH:MM[:SS]` /
/// `YYYY-MM-DD` (taken as UTC). Unparseable input is returned unchanged.
pub fn normalize_time(s: &str) -> String {
    use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
    let s = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return d
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true);
    }
    for f in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, f) {
            return n.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true);
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d
            .and_hms_opt(0, 0, 0)
            .expect("midnight")
            .and_utc()
            .to_rfc3339_opts(SecondsFormat::Millis, true);
    }
    s.to_string()
}
