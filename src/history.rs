//! Bounded SQLite persistence for successful application launches.
//!
//! The database is opened only when a panel loads its scores or when a launch
//! succeeds; the hidden resident keeps no database connection, page cache or
//! SQLite allocator arenas resident. Read and write failures fall back to an
//! empty history or a logged warning without affecting the panel or launch.

use crate::frecency::{MAX_COUNT, MAX_RECORDS, now_unix_secs, score};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// Desktop IDs come from file names; cap unexpected database rows too.
const MAX_ID_BYTES: usize = 512;
const BUSY_TIMEOUT: Duration = Duration::from_millis(150);

pub type Scores = HashMap<Box<str>, u32>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub count: u32,
    pub last_used: i64,
}

#[derive(Debug, Default, Clone)]
pub struct History {
    stats: HashMap<Box<str>, Stat>,
}

impl History {
    pub fn load() -> Self {
        database_path().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    pub fn load_from(path: &Path) -> Self {
        load_stats(path)
            .map(|stats| Self { stats })
            .unwrap_or_default()
    }

    pub fn scores(&self, now: i64) -> Scores {
        self.stats
            .iter()
            .filter_map(|(id, stat)| {
                let value = score(stat.count, stat.last_used, now);
                (value > 0).then(|| (id.clone(), value))
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.stats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stats.is_empty()
    }

    #[cfg(test)]
    fn get(&self, id: &str) -> Option<Stat> {
        self.stats.get(id).copied()
    }
}

/// The history file follows XDG state storage. Tests and users can override
/// it with `LILT_HISTORY`, which also keeps probes away from real history.
pub fn database_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("LILT_HISTORY").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let base = env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("lilt/history.sqlite3"))
}

pub fn load_scores() -> Scores {
    load_scores_from_path(database_path().as_deref(), now_unix_secs())
}

pub fn load_scores_from(path: &Path, now: i64) -> Scores {
    History::load_from(path).scores(now)
}

fn load_scores_from_path(path: Option<&Path>, now: i64) -> Scores {
    path.map_or_else(Scores::new, |path| load_scores_from(path, now))
}

/// Persist one successful launch. Errors are returned for the caller to log;
/// callers must never turn a history failure into a launch failure.
pub fn record_launch(id: &str) -> Result<(), String> {
    let path = database_path().ok_or_else(|| "no state directory for launch history".to_owned())?;
    record_launch_at(&path, id, now_unix_secs())
}

pub fn record_launch_at(path: &Path, id: &str, now: i64) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err("invalid desktop ID for launch history".into());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create history directory: {error}"))?;
    }
    let mut connection = Connection::open(path)
        .map_err(|error| format!("could not open launch history: {error}"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(|error| format!("could not configure launch history: {error}"))?;
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS launches (
                desktop_id TEXT PRIMARY KEY NOT NULL,
                count INTEGER NOT NULL,
                last_used INTEGER NOT NULL
            )",
        )
        .map_err(|error| format!("could not prepare launch history: {error}"))?;
    let transaction = connection
        .transaction()
        .map_err(|error| format!("could not update launch history: {error}"))?;
    transaction
        .execute(
            "INSERT INTO launches (desktop_id, count, last_used)
             VALUES (?1, 1, ?2)
             ON CONFLICT(desktop_id) DO UPDATE SET
                count = MAX(1, CASE
                    WHEN count >= ?3 THEN ?3
                    ELSE count + 1
                END),
                last_used = MAX(last_used, excluded.last_used)",
            params![id, now, i64::from(MAX_COUNT)],
        )
        .map_err(|error| format!("could not update launch history: {error}"))?;
    transaction
        .execute(
            "DELETE FROM launches WHERE desktop_id NOT IN (
                SELECT desktop_id FROM launches
                ORDER BY last_used DESC, count DESC, desktop_id ASC
                LIMIT ?1
             )",
            params![MAX_RECORDS as i64],
        )
        .map_err(|error| format!("could not prune launch history: {error}"))?;
    transaction
        .commit()
        .map_err(|error| format!("could not save launch history: {error}"))
}

fn load_stats(path: &Path) -> Result<HashMap<Box<str>, Stat>, String> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("could not open launch history: {error}"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(|error| format!("could not configure launch history: {error}"))?;
    let mut statement = connection
        .prepare(
            "SELECT desktop_id, count, last_used FROM launches
             ORDER BY last_used DESC, count DESC, desktop_id ASC
             LIMIT ?1",
        )
        .map_err(|error| format!("could not read launch history: {error}"))?;
    let rows = statement
        .query_map(params![MAX_RECORDS as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|error| format!("could not read launch history: {error}"))?;
    let mut stats = HashMap::new();
    for row in rows {
        let Ok((id, count, last_used)) = row else {
            continue;
        };
        if id.is_empty() || id.len() > MAX_ID_BYTES {
            continue;
        }
        let count = count.clamp(0, i64::from(MAX_COUNT)) as u32;
        if count == 0 {
            continue;
        }
        stats.insert(id.into_boxed_str(), Stat { count, last_used });
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const DAY: i64 = 24 * 60 * 60;
    const NOW: i64 = 1_000_000_000;

    fn temp_path(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        env::temp_dir()
            .join(format!(
                "lilt-history-test-{}-{sequence}",
                std::process::id()
            ))
            .join(name)
            .join("history.sqlite3")
    }

    fn cleanup(path: &Path) {
        if let Some(root) = path.parent().and_then(Path::parent) {
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn launches_persist_with_frequency_and_monotonic_recency() {
        let path = temp_path("persist");
        assert!(History::load_from(&path).is_empty());
        assert!(!path.exists(), "loading must not create a database");

        record_launch_at(&path, "browser.desktop", NOW - 20 * DAY).unwrap();
        record_launch_at(&path, "browser.desktop", NOW - 20 * DAY).unwrap();
        record_launch_at(&path, "terminal.desktop", NOW - DAY).unwrap();
        // A clock moving backwards must not make the last use look older.
        record_launch_at(&path, "browser.desktop", NOW - 40 * DAY).unwrap();

        let history = History::load_from(&path);
        assert_eq!(history.len(), 2);
        assert_eq!(
            history.get("browser.desktop"),
            Some(Stat {
                count: 3,
                last_used: NOW - 20 * DAY,
            })
        );
        assert_eq!(
            history.get("terminal.desktop"),
            Some(Stat {
                count: 1,
                last_used: NOW - DAY,
            })
        );
        let scores = load_scores_from(&path, NOW);
        assert!(scores["terminal.desktop"] > scores["browser.desktop"]);
        assert_eq!(scores.len(), 2);
        cleanup(&path);
    }

    #[test]
    fn counters_are_capped_and_history_prunes_to_the_record_limit() {
        let path = temp_path("bounds");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        record_launch_at(&path, "keep.desktop", NOW - 10 * DAY).unwrap();
        let mut connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE launches SET count = ?1 WHERE desktop_id = 'keep.desktop'",
                params![i64::from(MAX_COUNT)],
            )
            .unwrap();
        let transaction = connection.transaction().unwrap();
        for i in 0..(MAX_RECORDS + 8) {
            transaction
                .execute(
                    "INSERT INTO launches (desktop_id, count, last_used) VALUES (?1, 1, ?2)",
                    params![format!("extra-{i}.desktop"), NOW - DAY + i as i64],
                )
                .unwrap();
        }
        transaction.commit().unwrap();
        drop(connection);

        record_launch_at(&path, "keep.desktop", NOW).unwrap();
        let history = History::load_from(&path);
        assert_eq!(history.len(), MAX_RECORDS);
        assert_eq!(history.get("keep.desktop").unwrap().count, MAX_COUNT);
        assert!(history.get("extra-8.desktop").is_none());
        assert!(history.get("extra-9.desktop").is_some());
        cleanup(&path);
    }

    #[test]
    fn corrupt_missing_and_unwritable_storage_fall_back_gracefully() {
        let path = temp_path("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not a sqlite database").unwrap();
        assert!(History::load_from(&path).is_empty());
        assert!(load_scores_from(&path, NOW).is_empty());
        assert!(record_launch_at(&path, "editor.desktop", NOW).is_err());
        assert!(record_launch_at(&path, "", NOW).is_err());
        assert!(record_launch_at(&path, &"x".repeat(MAX_ID_BYTES + 1), NOW).is_err());
        cleanup(&path);

        // A regular file where the state directory should be fails cleanly.
        let blocked = temp_path("blocked");
        let root = blocked.parent().unwrap().parent().unwrap();
        fs::create_dir_all(root).unwrap();
        fs::write(blocked.parent().unwrap(), b"file").unwrap();
        assert!(record_launch_at(&blocked, "editor.desktop", NOW).is_err());
        assert!(History::load_from(&blocked).is_empty());
        cleanup(&blocked);
    }
}
