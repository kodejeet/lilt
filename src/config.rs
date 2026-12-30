use lilt::{limited, search::MAX_RESULTS};
use std::{env, io, path::PathBuf};

pub const DEFAULT_ROWS: usize = 7;
const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blur {
    #[default]
    Auto,
    Off,
    External,
    Gnome,
}

impl Blur {
    pub fn external(self) -> bool {
        matches!(self, Self::External | Self::Gnome)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rows: usize,
    pub blur: Blur,
    pub dark_opacity: u8,
    pub light_opacity: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rows: DEFAULT_ROWS,
            blur: Blur::Auto,
            dark_opacity: 52,
            light_opacity: 66,
        }
    }
}

impl Settings {
    pub fn opacity(self, light: bool) -> u8 {
        if light {
            self.light_opacity
        } else {
            self.dark_opacity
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

// Read once per presentation, before measuring the window. No idle polling,
// file watcher, I/O on redraw or service restart after an atomic editor save.
pub fn load() -> Settings {
    let path = config_dir().join("lilt/config");
    let text = match limited::read_to_string_limited(&path, MAX_CONFIG_BYTES) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            eprintln!("Lilt: {}: {e}", path.display());
            String::new()
        }
    };
    parse(
        &text,
        env::var("LILT_EXTERNAL_BLUR").ok().as_deref(),
        |line, hint| {
            eprintln!(
                "Lilt: {}:{line}: ignored setting. Expected {hint}",
                path.display()
            );
        },
    )
}

fn percent(value: &str) -> Option<u8> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok().filter(|n| (1..=100).contains(n))
}

fn parse(text: &str, env_blur: Option<&str>, mut warn: impl FnMut(usize, &str)) -> Settings {
    let mut settings = Settings::default();
    let mut blur = None;
    let mut legacy = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            warn(i + 1, "key=value");
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "results" => match value.parse::<usize>() {
                Ok(n @ 6..=MAX_RESULTS) => settings.rows = n,
                _ => warn(i + 1, "results=6, 7 or 8"),
            },
            "blur" => match value {
                "auto" => blur = Some(Blur::Auto),
                "off" => blur = Some(Blur::Off),
                "external" => blur = Some(Blur::External),
                "gnome" => blur = Some(Blur::Gnome),
                _ => warn(i + 1, "blur=auto, off, external or gnome"),
            },
            "external_blur" => match value {
                "true" => legacy = Some(Blur::External),
                "false" => legacy = Some(Blur::Auto),
                _ => warn(i + 1, "external_blur=true or false"),
            },
            "dark_opacity" => match percent(value) {
                Some(n) => settings.dark_opacity = n,
                None => warn(i + 1, "dark_opacity=1..100"),
            },
            "light_opacity" => match percent(value) {
                Some(n) => settings.light_opacity = n,
                None => warn(i + 1, "light_opacity=1..100"),
            },
            // Only the optional Shell companion can set the real blur radius.
            // It reads this value directly, never through a global desktop setting.
            "blur_radius" => {
                if percent(value).is_none() {
                    warn(i + 1, "blur_radius=1..100");
                }
            }
            _ => warn(
                i + 1,
                "results, blur, dark_opacity, light_opacity, blur_radius or external_blur",
            ),
        }
    }
    settings.blur = blur.or(legacy).unwrap_or(if env_blur == Some("1") {
        Blur::External
    } else {
        Blur::Auto
    });
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_settings_win_over_inherited_legacy_environment() {
        let mode = |text, env| parse(text, env, |_, _| panic!()).blur;
        assert_eq!(mode("", Some("1")), Blur::External);
        assert_eq!(mode("", Some("0")), Blur::Auto);
        assert_eq!(mode("external_blur=false", Some("1")), Blur::Auto);
        assert_eq!(mode("external_blur=true", Some("0")), Blur::External);
        assert_eq!(mode("blur=off\nexternal_blur=true", Some("1")), Blur::Off);
        assert_eq!(mode("blur=auto", Some("1")), Blur::Auto);
        assert_eq!(mode("blur=external", None), Blur::External);
        assert_eq!(mode("blur=gnome", None), Blur::Gnome);
    }

    #[test]
    fn invalid_lines_do_not_reset_other_settings() {
        let mut errors = Vec::new();
        let s = parse(
            "# test\nresults = 6 # ok\nblur=off\nresults=9\nblur=on\nexternal_blur=yes\nwrong\nlight_opacity=1\ndark_opacity=100\ndark_opacity=0\nlight_opacity=101\nblur_radius=-1\nunknown=5",
            None,
            |n, _| errors.push(n),
        );
        assert_eq!(errors, [4, 5, 6, 7, 10, 11, 12, 13]);
        assert_eq!(
            s,
            Settings {
                rows: 6,
                blur: Blur::Off,
                dark_opacity: 100,
                light_opacity: 1
            }
        );
        assert_eq!(
            parse("results=8\nblur_radius=100", None, |_, _| panic!()).rows,
            8
        );
    }

    #[test]
    fn packaged_example_uses_defaults() {
        assert_eq!(
            parse(include_str!("../packaging/config"), None, |_, _| panic!()),
            Settings::default()
        );
    }
}
