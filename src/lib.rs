//! The headless part of Lilt. No display server or UI main loop is needed here.
pub mod catalog;
pub mod frecency;
pub mod history;
#[doc(hidden)]
pub mod limited;
pub mod search;
pub mod session;

/// Shared XDG state for Lilt. Unlike the history database, this directory
/// is independent of the optional LILT_HISTORY file override.
pub fn state_dir() -> Option<std::path::PathBuf> {
    use std::{env, path::PathBuf};
    let base = env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    base.is_absolute().then(|| base.join("lilt"))
}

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
