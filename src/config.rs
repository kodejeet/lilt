use lilt::search::MAX_RESULTS;
use std::{env, fs, io, path::PathBuf};

const DEFAULT_ROWS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rows: usize,
    pub external_blur: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rows: DEFAULT_ROWS,
            external_blur: false,
        }
    }
}

pub(crate) fn config_dir() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default()
}

pub fn load() -> Settings {
    let path = config_dir().join("lilt/config");
    match fs::read_to_string(&path) {
        Ok(text) => {
            if let Some(settings) = parse(&text) {
                return settings;
            }
            eprintln!(
                "Lilt: expected results=6, 7 or 8 and external_blur=true or false in {}",
                path.display()
            );
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("Lilt: {}: {e}", path.display()),
    }
    Settings::default()
}

fn parse(text: &str) -> Option<Settings> {
    let mut settings = Settings::default();
    for line in text.lines() {
        let line = line.split('#').next()?.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let value = value.trim();
        match key.trim() {
            "results" => {
                let rows = value.parse().ok()?;
                if !(6..=MAX_RESULTS).contains(&rows) {
                    return None;
                }
                settings.rows = rows;
            }
            "external_blur" => {
                settings.external_blur = match value {
                    "true" => true,
                    "false" => false,
                    _ => return None,
                };
            }
            _ => return None,
        }
    }
    Some(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_bounded_rows_and_valid_bools() {
        assert_eq!(
            parse("# short list\nresults = 6 # visible\nexternal_blur = true"),
            Some(Settings {
                rows: 6,
                external_blur: true,
            })
        );
        assert_eq!(
            parse("results=8"),
            Some(Settings {
                rows: 8,
                external_blur: false,
            })
        );
        assert_eq!(
            parse("external_blur=false"),
            Some(Settings {
                rows: DEFAULT_ROWS,
                external_blur: false,
            })
        );
        assert_eq!(parse("external_blur=yes"), None);
        assert_eq!(parse("results=9"), None);
        assert_eq!(parse("results=0"), None);
        assert_eq!(parse("resident=true"), None);
        assert_eq!(parse(""), Some(Settings::default()));
    }
}
