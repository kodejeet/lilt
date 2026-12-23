//! The headless part of Lilt. No display server or UI main loop is needed here.
pub mod catalog;
pub mod frecency;
pub mod history;
#[doc(hidden)]
pub mod limited;
pub mod search;
pub mod session;

/// Read rollup counters only in probe builds, after taking the latency stamp.
#[cfg(feature = "probe")]
pub fn sample_visible() {
    if std::env::var_os("LILT_MEMORY").is_some()
        && let Ok(rollup) = std::fs::read_to_string("/proc/self/smaps_rollup")
    {
        let kib = |key: &str| {
            rollup
                .lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("?")
        };
        eprintln!("visible rss_kib={} pss_kib={}", kib("Rss:"), kib("Pss:"));
    }
}
