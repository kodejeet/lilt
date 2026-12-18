use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

pub const APP_ID: &str = "local.lilt.Launcher";
const OWN_ENTRY: &str = "local.lilt.Launcher.desktop";

/// A snapshot of a visible desktop entry with no handles into a live
/// desktop-file monitor or GIO application objects.
#[derive(Debug, Clone)]
pub struct App {
    pub id: Box<str>,
    pub name: Box<str>,
    pub icon: Option<Box<str>>,
}

fn visible_id(id: &str, name: &str) -> bool {
    !id.is_empty() && id != OWN_ENTRY && !name.trim().is_empty()
}

pub fn data_dirs() -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut dirs = Vec::new();
    let data_home = env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    dirs.push(data_home);
    let data_system = env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(env::split_paths(&data_system).filter(|path| !path.as_os_str().is_empty()));
    dirs
}

fn application_dirs() -> Vec<PathBuf> {
    data_dirs()
        .into_iter()
        .map(|dir| dir.join("applications"))
        .collect()
}

#[derive(Debug, Eq, PartialEq)]
struct Stamp {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

/// Reusable view of the XDG application directories. Environment lookups and
/// the file stamp list are kept across activations, so an unchanged catalog
/// costs only a directory listing and a few hundred metadata reads.
pub struct Catalog {
    dirs: Vec<PathBuf>,
    locales: Vec<String>,
    desktops: Vec<String>,
    path_dirs: Vec<PathBuf>,
    stamps: Vec<Stamp>,
    dir_mtimes: Vec<Option<SystemTime>>,
    initialized: bool,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

impl Catalog {
    pub fn new() -> Self {
        let dirs = application_dirs();
        let locales = locale_keys();
        let desktops = env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let path_dirs = env::var_os("PATH")
            .map(|paths| env::split_paths(&paths).collect())
            .unwrap_or_default();
        Self {
            dirs,
            locales,
            desktops,
            path_dirs,
            stamps: Vec::new(),
            dir_mtimes: Vec::new(),
            initialized: false,
        }
    }

    /// Return a fresh snapshot only when a desktop file may have changed.
    /// Unchanged application directories skip the directory listing and sort
    /// entirely: only metadata for the already known entries is checked. An
    /// edit triggers a reparse; additions and removals change a directory
    /// mtime and fall back to the full listing.
    pub fn refresh(&mut self) -> Option<Vec<App>> {
        if self.initialized && self.dir_mtimes_now() == self.dir_mtimes {
            let mut changed = false;
            for stamp in &mut self.stamps {
                let metadata = fs::metadata(&stamp.path).ok();
                let modified = metadata.as_ref().and_then(|meta| meta.modified().ok());
                let len = metadata.map_or(0, |meta| meta.len());
                if modified != stamp.modified || len != stamp.len {
                    changed = true;
                    stamp.modified = modified;
                    stamp.len = len;
                }
            }
            if !changed {
                return None;
            }
            return Some(self.discover());
        }
        let stamps = self.stamps_now();
        let dir_mtimes = self.dir_mtimes_now();
        let apps = self.discover();
        self.stamps = stamps;
        self.dir_mtimes = dir_mtimes;
        self.initialized = true;
        Some(apps)
    }

    fn dir_mtimes_now(&self) -> Vec<Option<SystemTime>> {
        self.dirs
            .iter()
            .map(|dir| fs::metadata(dir).and_then(|meta| meta.modified()).ok())
            .collect()
    }

    fn stamps_now(&self) -> Vec<Stamp> {
        let mut stamps = Vec::new();
        for dir in &self.dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            let mut paths: Vec<_> = entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name();
                    name.to_str()?.ends_with(".desktop").then(|| dir.join(name))
                })
                .collect();
            paths.sort_unstable();
            for path in paths {
                let metadata = fs::metadata(&path).ok();
                stamps.push(Stamp {
                    path,
                    modified: metadata.as_ref().and_then(|meta| meta.modified().ok()),
                    len: metadata.map_or(0, |meta| meta.len()),
                });
            }
        }
        stamps
    }

    /// Scan XDG application directories with the same precedence and
    /// visibility rules GIO applies: earlier roots shadow later ones,
    /// Hidden=true tombstones suppress a system entry, and
    /// NoDisplay/OnlyShowIn/NotShowIn/TryExec filter the result. No desktop
    /// file is executed during discovery.
    pub fn discover(&self) -> Vec<App> {
        let mut seen = std::collections::HashSet::new();
        let mut apps = Vec::new();
        for dir in &self.dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<_> = entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name();
                    let name = name.to_str()?;
                    name.ends_with(".desktop").then(|| name.to_owned())
                })
                .collect();
            names.sort_unstable();
            for id in names {
                // The first desktop file with an ID owns it, even if it is a
                // Hidden tombstone or is filtered out.
                if !seen.insert(id.clone()) {
                    continue;
                }
                if id == OWN_ENTRY {
                    continue;
                }
                if let Some(app) = read_entry(&dir.join(&id), &id, self) {
                    apps.push(app);
                }
            }
        }
        apps
    }
}

/// One-off discovery used by tests and the headless build.
pub fn discover() -> Vec<App> {
    Catalog::new().discover()
}

fn locale_keys() -> Vec<String> {
    let locale = env::var("LC_ALL")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            env::var("LC_MESSAGES")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| env::var("LANG").ok().filter(|value| !value.is_empty()))
        .unwrap_or_default();
    let locale = locale
        .split('.')
        .next()
        .unwrap_or("")
        .split('@')
        .next()
        .unwrap_or("");
    let mut keys = Vec::new();
    if !locale.is_empty() && locale != "C" && locale != "POSIX" {
        keys.push(locale.to_owned());
        if let Some((lang, _)) = locale.split_once('_') {
            keys.push(lang.to_owned());
        }
    }
    keys
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn executable_in_path(name: &str, path_dirs: &[PathBuf]) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &Path| {
        fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    if name.contains('/') {
        return executable(Path::new(name));
    }
    path_dirs.iter().any(|dir| executable(&dir.join(name)))
}

fn read_entry(path: &Path, id: &str, catalog: &Catalog) -> Option<App> {
    let text = fs::read_to_string(path).ok()?;
    let mut section = "";
    let mut kind = None;
    let mut hidden = false;
    let mut no_display = false;
    let mut only_show = String::new();
    let mut not_show = String::new();
    let mut try_exec = String::new();
    let mut icon = None;
    let mut name = None;
    let mut localized = None;
    let mut best_locale = usize::MAX;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if section == "[Desktop Entry]" {
                break;
            }
            section = if line == "[Desktop Entry]" {
                "[Desktop Entry]"
            } else {
                ""
            };
            continue;
        }
        if section != "[Desktop Entry]" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "Type" => kind = Some(unescape(value)),
            "Name" => name = Some(unescape(value)),
            "Icon" if !value.is_empty() => icon = Some(unescape(value)),
            "Hidden" => hidden = value.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = value.eq_ignore_ascii_case("true"),
            "OnlyShowIn" => only_show = unescape(value),
            "NotShowIn" => not_show = unescape(value),
            "TryExec" => try_exec = unescape(value),
            _ => {
                if let Some(locale) = key.strip_prefix("Name[").and_then(|k| k.strip_suffix(']'))
                    && let Some(rank) = catalog
                        .locales
                        .iter()
                        .position(|candidate| candidate.eq_ignore_ascii_case(locale))
                    && rank < best_locale
                {
                    let value = unescape(value);
                    if !value.trim().is_empty() {
                        best_locale = rank;
                        localized = Some(value);
                    }
                }
            }
        }
    }

    if kind.as_deref() != Some("Application") || hidden || no_display {
        return None;
    }
    let listed = |list: &str| {
        list.split(';')
            .any(|desk| catalog.desktops.iter().any(|current| current == desk))
    };
    if !only_show.is_empty() && !listed(&only_show) {
        return None;
    }
    if !not_show.is_empty() && listed(&not_show) {
        return None;
    }
    if !try_exec.is_empty() && !executable_in_path(&try_exec, &catalog.path_dirs) {
        return None;
    }
    let name = localized.or(name)?;
    if !visible_id(id, &name) {
        return None;
    }
    Some(App {
        id: id.into(),
        name: name.trim().into(),
        icon: icon.map(String::into_boxed_str),
    })
}

/// Resolve the selected desktop ID again at dispatch and hand the desktop
/// file to `gio launch`. Exec fields and query text never reach a shell here.
pub fn launch(app: &App) -> Result<(), String> {
    let catalog = Catalog::new();
    let path = catalog
        .dirs
        .iter()
        .map(|dir| dir.join(&*app.id))
        .find(|path| path.is_file())
        .ok_or_else(|| "The application changed or is no longer available.".to_owned())?;
    let current = read_entry(&path, &app.id, &catalog)
        .ok_or_else(|| "The application changed or is no longer available.".to_owned())?;
    if current.name != app.name {
        return Err("The application changed or is no longer available.".to_owned());
    }
    Command::new("gio")
        .arg("launch")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start gio launch: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_visible_identifiable_entries_other_than_ourselves() {
        let id = "editor.desktop";
        assert!(visible_id(id, "Editor"));
        assert!(!visible_id("", "Editor"));
        assert!(!visible_id(OWN_ENTRY, "Lilt"));
        assert!(!visible_id(id, "  "));
    }
}
