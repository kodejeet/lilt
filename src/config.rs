use lilt::search::MAX_RESULTS;
use std::{env, fs, io, path::PathBuf};

const DEFAULT: usize = 7;

pub(crate) fn config_dir() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default()
}

pub fn row_count() -> usize {
    let path = config_dir().join("lilt/config");
    match fs::read_to_string(&path) {
        Ok(text) => {
            if let Some(count) = parse(&text) {
                return count;
            }
            eprintln!("Lilt: expected results=6, 7 or 8 in {}", path.display());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("Lilt: {}: {e}", path.display()),
    }
    DEFAULT
}

fn parse(text: &str) -> Option<usize> {
    let mut rows = DEFAULT;
    for line in text.lines() {
        let line = line.split('#').next()?.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        rows = value.trim().parse().ok()?;
        if key.trim() != "results" || !(6..=MAX_RESULTS).contains(&rows) {
            return None;
        }
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_bounded_rows() {
        assert_eq!(parse("# short list\nresults = 6 # visible"), Some(6));
        assert_eq!(parse("results=8"), Some(8));
        assert_eq!(parse("results=9"), None);
        assert_eq!(parse("results=0"), None);
        assert_eq!(parse("resident=true"), None);
        assert_eq!(parse(""), Some(DEFAULT));
    }
}
