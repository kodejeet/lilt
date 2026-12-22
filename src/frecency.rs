//! Frequency plus recency scoring for launched applications.
//!
//! The score is computed only when launch history changes or a panel opens;
//! the search loop only compares the resulting integer. A seven-day half-life
//! gives recent launches more weight without forgetting frequently used apps
//! immediately. Exact search matches still outrank frecency in `search`.

use std::time::{SystemTime, UNIX_EPOCH};

/// Bound stored launch counters so the integer score cannot overflow.
pub const MAX_COUNT: u32 = 1_000_000;
/// Keep the persistent history small and bounded.
pub const MAX_RECORDS: usize = 512;
const HALF_LIFE_SECS: f64 = 7.0 * 24.0 * 60.0 * 60.0;
const FRESH_WEIGHT: f64 = 1024.0;

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

/// Frecency score for an application launched `count` times, most recently at
/// `last_used` (Unix seconds). Future timestamps from clock skew count as now.
pub fn score(count: u32, last_used: i64, now: i64) -> u32 {
    if count == 0 {
        return 0;
    }
    let age = now.saturating_sub(last_used).max(0) as f64;
    let decay = (-age / HALF_LIFE_SECS).exp2();
    let weighted = f64::from(count.min(MAX_COUNT)) * FRESH_WEIGHT * decay;
    weighted.round().clamp(1.0, f64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60;

    #[test]
    fn frequency_and_recency_both_contribute() {
        let now = 1_000_000_000;
        assert_eq!(score(0, now, now), 0);
        assert_eq!(score(1, now, now), 1024);
        assert_eq!(score(2, now, now), 2048);
        assert_eq!(score(1, now - 7 * DAY, now), 512);
        assert!(score(2, now, now) > score(1, now, now));
        assert!(score(2, now - DAY, now) > score(2, now - 14 * DAY, now));
        // One launch today beats two launches a month ago.
        assert!(score(1, now, now) > score(2, now - 28 * DAY, now));
        // Clock skew into the future does not panic or inflate a score.
        assert_eq!(score(1, now + 10 * DAY, now), 1024);
        // Extreme ages retain a small positive score for used applications.
        assert_eq!(score(u32::MAX, i64::MIN, now), score(MAX_COUNT, 0, now));
        assert_eq!(score(1, 0, i64::MAX), 1);
    }
}
