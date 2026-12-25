use std::{
    env,
    ffi::OsStr,
    fs,
    io::{ErrorKind, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

pub const APP_ID: &str = "local.lilt.Launcher";
const OWN_ENTRY: &str = "local.lilt.Launcher.desktop";
/// Desktop entries are tiny text files; cap them so a corrupted or hostile
/// file cannot grow resident parsing memory without bound.
const MAX_DESKTOP_BYTES: usize = 512 * 1024;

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
        .map(PathBuf::from);
    if let Some(system) = data_system {
        dirs.extend(env::split_paths(&system).filter(|path| !path.as_os_str().is_empty()));
    } else {
        // Default per XDG Base Directory Specification, plus standard NixOS
        // and Flatpak export directories when XDG_DATA_DIRS is unset.
        dirs.extend([
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ]);
        for extra in [
            home.join(".nix-profile/share"),
            home.join(".local/share/flatpak/exports/share"),
            PathBuf::from("/var/lib/flatpak/exports/share"),
            PathBuf::from("/run/current-system/sw/share"),
        ] {
            if extra.is_dir() && !dirs.contains(&extra) {
                dirs.push(extra);
            }
        }
        if let Some(user) = env::var_os("USER").filter(|u| !u.is_empty()) {
            let per_user = PathBuf::from("/etc/profiles/per-user")
                .join(user)
                .join("share");
            if per_user.is_dir() && !dirs.contains(&per_user) {
                dirs.push(per_user);
            }
        }
    }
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
    version: Option<(i64, i64, u64, u64)>,
}

impl Stamp {
    // ctime tracks in-place writes even when a sync tool restores mtime.
    fn version(path: &Path) -> Option<(i64, i64, u64, u64)> {
        let meta = fs::metadata(path).ok()?;
        meta.is_file()
            .then(|| (meta.ctime(), meta.ctime_nsec(), meta.ino(), meta.len()))
    }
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
        let dir_mtimes = self.dir_mtimes_now();
        if self.initialized && dir_mtimes == self.dir_mtimes {
            let mut changed = false;
            for stamp in &mut self.stamps {
                let version = Stamp::version(&stamp.path);
                if version != stamp.version {
                    changed = true;
                    stamp.version = version;
                }
            }
            if !changed {
                return None;
            }
            return Some(self.snapshot(&self.stamps));
        }
        let stamps = self.stamps_now();
        let apps = self.snapshot(&stamps);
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
                stamps.push(Stamp {
                    version: Stamp::version(&path),
                    path,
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
        self.snapshot(&self.stamps_now())
    }

    fn snapshot(&self, stamps: &[Stamp]) -> Vec<App> {
        // Borrow the IDs from the sorted stamp list. The first XDG root
        // retains ownership of each ID, including hidden tombstones.
        let mut seen = std::collections::HashSet::with_capacity(stamps.len());
        let mut apps = Vec::with_capacity(stamps.len());
        for stamp in stamps {
            let Some(id) = stamp.path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if id != OWN_ENTRY
                && seen.insert(id)
                && stamp.version.is_some()
                && let Some(entry) = read_entry(&stamp.path, id, self)
            {
                apps.push(entry.app);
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

struct ParsedEntry {
    app: App,
    dbus_activatable: bool,
    exec: String,
    path: String,
    terminal: bool,
}

fn read_entry(path: &Path, id: &str, catalog: &Catalog) -> Option<ParsedEntry> {
    let text = crate::limited::read_to_string_limited(path, MAX_DESKTOP_BYTES).ok()?;
    parse_entry(&text, id, catalog)
}

fn parse_entry(text: &str, id: &str, catalog: &Catalog) -> Option<ParsedEntry> {
    let mut section = "";
    let mut kind = None;
    let mut exec_raw = String::new();
    let mut working_dir = String::new();
    let mut terminal = false;
    let mut dbus = false;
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
            "Exec" => exec_raw = value.to_owned(),
            "Path" => working_dir = unescape(value),
            "Terminal" => terminal = value.eq_ignore_ascii_case("true"),
            "DBusActivatable" => dbus = value.eq_ignore_ascii_case("true"),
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

    if kind.as_deref() != Some("Application")
        || hidden
        || no_display
        || !(!exec_raw.is_empty() || dbus)
    {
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
    Some(ParsedEntry {
        app: App {
            id: id.into(),
            name: name.trim().into(),
            icon: icon.map(String::into_boxed_str),
        },
        dbus_activatable: dbus,
        exec: exec_raw,
        path: working_dir,
        terminal,
    })
}

/// Cap helper diagnostics so a misbehaving `gio` cannot grow launch errors
/// without bound, while still surfacing actionable failures such as a missing
/// terminal helper for `Terminal=true` entries.
const MAX_HELPER_ERROR_BYTES: usize = 4096;

/// GIO's spawned application inherits the helper's stderr on some systems, so
/// reading a pipe could wait for the application itself to exit. An unlinked
/// temporary file captures only bounded diagnostics without keeping a pipe
/// open or leaving a path behind.
fn helper_diagnostics_file() -> Option<fs::File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = env::temp_dir();
    for _ in 0..8 {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("lilt-gio-{}-{sequence}", std::process::id()));
        match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                let _ = fs::remove_file(&path);
                return Some(file);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

enum HelperError {
    Spawn(std::io::Error),
    Wait(std::io::Error),
    Failed {
        status: std::process::ExitStatus,
        detail: String,
    },
}

fn run_helper(program: &str, args: &[&OsStr], token: Option<&str>) -> Result<(), HelperError> {
    let mut diagnostics = helper_diagnostics_file();
    let stderr = diagnostics
        .as_ref()
        .and_then(|file| file.try_clone().ok())
        .map_or_else(Stdio::null, Stdio::from);
    let mut command = Command::new(program);
    command.env_remove("XDG_ACTIVATION_TOKEN");
    command.env_remove("DESKTOP_STARTUP_ID");
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    let mut child = command
        .args(args)
        // The resident unit caps its own malloc arenas to reduce virtual
        // reservations. Do not impose that tuning on launched applications.
        .env_remove("MALLOC_ARENA_MAX")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(HelperError::Spawn)?;
    let status = child.wait().map_err(HelperError::Wait)?;
    if status.success() {
        return Ok(());
    }
    let mut stderr = Vec::new();
    if let Some(file) = diagnostics.as_mut() {
        let _ = file.seek(SeekFrom::Start(0));
        let _ = crate::limited::read_reader_limited(file, MAX_HELPER_ERROR_BYTES, &mut stderr);
    }
    Err(HelperError::Failed {
        status,
        detail: String::from_utf8_lossy(&stderr).trim().to_owned(),
    })
}

fn helper_failure(label: &str, error: HelperError) -> String {
    match error {
        HelperError::Spawn(error) => format!("Could not start {label}: {error}"),
        HelperError::Wait(error) => format!("Could not wait for {label}: {error}"),
        HelperError::Failed { status, detail } if detail.is_empty() => {
            format!("{label} failed: {status}")
        }
        HelperError::Failed { detail, .. } => format!("{label} failed: {detail}"),
    }
}

/// GIO derives a D-Bus identity from the desktop file basename when
/// `DBusActivatable=true`, validates it as a well-known bus name, and maps it
/// to an object path. Only entries with such an identity use D-Bus activation
/// in GIO; the rest run `Exec` directly.
fn dbus_activation_target(id: &str) -> Option<(String, String)> {
    let name = id.strip_suffix(".desktop")?;
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 || !name.contains('.') {
        return None;
    }
    let valid = name.split('.').all(|element| {
        let bytes = element.as_bytes();
        !bytes.is_empty()
            && !bytes[0].is_ascii_digit()
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'))
    });
    if !valid {
        return None;
    }
    let path = format!("/{}", name.replace('.', "/").replace('-', "_"));
    Some((name.to_owned(), path))
}

/// GIO's D-Bus activation returns before the application acknowledges
/// `Activate`, so a short-lived `gio launch` process closes its connection and
/// the queued call is lost. Keep the bus connection open until the application
/// replies by calling `Activate` with `gdbus`, which waits for the method
/// return. Entries without a D-Bus identity, and systems without a session bus
/// or `gdbus`, keep using `gio launch`.
fn activate_via_dbus(
    bus_name: &str,
    object_path: &str,
    token: Option<&str>,
) -> Result<(), HelperError> {
    // gdbus takes a GVariant literal in one argv item, never shell text.
    let platform = token.map(|token| {
        let escaped = token.replace('\\', "\\\\").replace('\'', "\\'");
        format!("{{'activation-token': <'{escaped}'>}}")
    });
    let args = [
        OsStr::new("call"),
        OsStr::new("--session"),
        OsStr::new("--dest"),
        OsStr::new(bus_name),
        OsStr::new("--object-path"),
        OsStr::new(object_path),
        OsStr::new("--method"),
        OsStr::new("org.freedesktop.Application.Activate"),
        OsStr::new(platform.as_deref().unwrap_or("{}")),
    ];
    run_helper("gdbus", &args, None)
}

/// Parse a desktop-entry `Exec=` value into argv strictly without invoking a
/// shell. Handles freedesktop double-quoting, backslash escaping, and field
/// codes (`%%`, `%c`, `%k`, `%i`; file/URL codes `%f/%F/%u/%U/%d/%D/%n/%N/%v/%m`
/// are omitted because Lilt launches applications without arguments).
fn parse_desktop_exec(
    raw: &str,
    desktop_path: &Path,
    name: &str,
    icon: Option<&str>,
) -> Option<Vec<String>> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut in_arg = false;
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' => in_quotes = false,
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        current.push(escaped);
                    }
                }
                '%' => {
                    if let Some(code) = chars.next() {
                        match code {
                            '%' => current.push('%'),
                            'c' => current.push_str(name),
                            'k' => current.push_str(&desktop_path.to_string_lossy()),
                            // Drop %f/%F/%u/%U and deprecated codes.
                            _ => {}
                        }
                    }
                }
                other => current.push(other),
            }
            continue;
        }
        match c {
            ' ' | '\t' => {
                if in_arg {
                    if !current.is_empty() {
                        argv.push(std::mem::take(&mut current));
                    }
                    in_arg = false;
                }
            }
            '"' => {
                in_quotes = true;
                in_arg = true;
            }
            '\\' => {
                in_arg = true;
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            }
            '%' => {
                if let Some(code) = chars.next() {
                    match code {
                        '%' => {
                            in_arg = true;
                            current.push('%');
                        }
                        'c' => {
                            in_arg = true;
                            current.push_str(name);
                        }
                        'k' => {
                            in_arg = true;
                            current.push_str(&desktop_path.to_string_lossy());
                        }
                        'i' => {
                            if let Some(icon_name) = icon.filter(|s| !s.is_empty()) {
                                if in_arg && !current.is_empty() {
                                    argv.push(std::mem::take(&mut current));
                                    in_arg = false;
                                }
                                argv.push("--icon".to_owned());
                                argv.push(icon_name.to_owned());
                            }
                        }
                        _ => {}
                    }
                }
            }
            other => {
                in_arg = true;
                current.push(other);
            }
        }
    }
    if in_quotes {
        return None;
    }
    if in_arg && !current.is_empty() {
        argv.push(current);
    }
    (!argv.is_empty()).then_some(argv)
}

/// Fallback launcher used only when `gio` is not installed (for example on
/// minimal Alpine, Void, musl, or Nix environments). Never passes `Exec=` or
/// query text through a shell.
fn launch_exec_direct(
    entry: &ParsedEntry,
    desktop_path: &Path,
    token: Option<&str>,
) -> Result<(), String> {
    let argv = parse_desktop_exec(
        &entry.exec,
        desktop_path,
        &entry.app.name,
        entry.app.icon.as_deref(),
    )
    .ok_or_else(|| "Desktop entry has no valid Exec command.".to_owned())?;
    let mut command = if entry.terminal {
        if let Some(term_exec) = executable_path("xdg-terminal-exec") {
            let mut cmd = Command::new(term_exec);
            cmd.args(&argv);
            cmd
        } else if let Some(term) = env::var_os("TERMINAL")
            .filter(|v| !v.is_empty())
            .and_then(|v| executable_path(&v.to_string_lossy()))
        {
            let mut cmd = Command::new(term);
            cmd.arg("-e").args(&argv);
            cmd
        } else {
            return Err(
                "Could not start gio launch and no terminal helper (xdg-terminal-exec or $TERMINAL) is available for Terminal=true."
                    .to_owned(),
            );
        }
    } else {
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        cmd
    };
    if !entry.path.is_empty() && Path::new(&entry.path).is_dir() {
        command.current_dir(&entry.path);
    }
    command
        .env_remove("MALLOC_ARENA_MAX")
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID");
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start gio launch or {}: {error}", argv[0]))
}

fn executable_path(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |path: &Path| {
        fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    if name.contains('/') {
        let path = PathBuf::from(name);
        return is_exec(&path).then_some(path);
    }
    env::var_os("PATH")
        .map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|path| is_exec(path))
}

/// Resolve the selected desktop ID again at dispatch. D-Bus-activatable
/// applications are activated over the session bus without letting the helper
/// exit before the call is delivered; everything else is handed to
/// `gio launch`, with a direct shell-free `Exec=` fallback only when `gio` is
/// absent. Exec fields and query text never reach a shell here.
pub fn launch(app: &App) -> Result<(), String> {
    launch_with_token(app, None)
}

/// Pass a fresh compositor-issued activation token only to the selected app.
pub fn launch_with_token(app: &App, token: Option<&str>) -> Result<(), String> {
    let token = token.filter(|value| crate::session::valid_activation_token(value));
    let catalog = Catalog::new();
    let path = catalog
        .dirs
        .iter()
        .map(|dir| dir.join(&*app.id))
        .find(|path| path.is_file())
        .ok_or_else(|| "The application changed or is no longer available.".to_owned())?;
    let current = read_entry(&path, &app.id, &catalog)
        .ok_or_else(|| "The application changed or is no longer available.".to_owned())?;
    if current.app.name != app.name {
        return Err("The application changed or is no longer available.".to_owned());
    }
    if current.dbus_activatable
        && let Some((bus_name, object_path)) = dbus_activation_target(&app.id)
    {
        match activate_via_dbus(&bus_name, &object_path, token) {
            Ok(()) => return Ok(()),
            // GIO also falls back to spawning Exec when no session bus exists.
            Err(HelperError::Failed { detail, .. }) if detail.starts_with("Error connecting:") => {}
            // Minimal GLib installations may omit gdbus; retain the previous
            // helper-only behavior for them.
            Err(HelperError::Spawn(error)) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(helper_failure("gdbus activation", error)),
        }
    }
    let args = [OsStr::new("launch"), path.as_os_str()];
    match run_helper("gio", &args, token) {
        Ok(()) => Ok(()),
        Err(HelperError::Spawn(error)) if error.kind() == ErrorKind::NotFound => {
            if current.exec.is_empty() {
                return Err(helper_failure("gio launch", HelperError::Spawn(error)));
            }
            launch_exec_direct(&current, &path, token)
        }
        Err(error) => Err(helper_failure("gio launch", error)),
    }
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

    #[test]
    fn dbus_activation_target_matches_glib_rules() {
        assert_eq!(
            dbus_activation_target("org.example.MyApp.desktop"),
            Some(("org.example.MyApp".into(), "/org/example/MyApp".into()))
        );
        assert_eq!(
            dbus_activation_target("com.example.my-app.desktop"),
            Some(("com.example.my-app".into(), "/com/example/my_app".into()))
        );
        let valid_255 = format!("a.{}", "b".repeat(253));
        assert_eq!(
            dbus_activation_target(&format!("{valid_255}.desktop")),
            Some((valid_255.clone(), format!("/a/{}", "b".repeat(253))))
        );
        let too_long = format!("a.{}.desktop", "b".repeat(254));
        for invalid in [
            "single.desktop".to_owned(),
            "no-dot.desktop".to_owned(),
            ".leading.desktop".to_owned(),
            "trailing..desktop".to_owned(),
            "foo..bar.desktop".to_owned(),
            "1foo.bar.desktop".to_owned(),
            "foo.1bar.desktop".to_owned(),
            "foo:bar.desktop".to_owned(),
            "foo bar.desktop".to_owned(),
            "foo.\u{e9}.desktop".to_owned(),
            too_long,
            "no-suffix".to_owned(),
        ] {
            assert_eq!(dbus_activation_target(&invalid), None, "{invalid}");
        }
    }

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.max(1))
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, limit: usize) -> usize {
            (self.next() % limit as u64) as usize
        }
    }

    fn binding_catalog() -> Catalog {
        Catalog {
            dirs: Vec::new(),
            locales: vec!["fr".into(), "fr_FR".into()],
            desktops: vec!["GNOME".into(), "ubuntu".into()],
            path_dirs: vec![PathBuf::from("/bin")],
            stamps: Vec::new(),
            dir_mtimes: Vec::new(),
            initialized: false,
        }
    }

    fn assert_entry_invariants(entry: Option<ParsedEntry>, id: &str) {
        if let Some(entry) = entry {
            assert!(!id.is_empty());
            assert_ne!(id, OWN_ENTRY);
            assert_eq!(&*entry.app.id, id);
            assert!(!entry.app.name.trim().is_empty());
        }
    }

    #[test]
    fn desktop_parser_properties_hold_for_malformed_and_perturbed_text() {
        let catalog = binding_catalog();
        let seed =
            b"[Desktop Entry]\nType=Application\nName=Caf\xc3\xa9\nExec=/bin/true\nIcon=editor\n";
        let seed = std::str::from_utf8(seed).unwrap();
        assert_entry_invariants(parse_entry(seed, "cafe.desktop", &catalog), "cafe.desktop");
        let alphabet: Vec<char> = "[]=#\\;:\n\r\t TypeApplicationNameExecHiddenNoDisplayDBusActivatableOnlyShowInNotShowInTryExecIconfr_FRGNOMEé中\u{0}\u{1f600}"
            .chars()
            .collect();
        let mut rng = Rng::new(0x9e37_79b9_7f4a_7c15);
        for _ in 0..600 {
            let length = rng.below(300);
            let text: String = (0..length)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            assert_entry_invariants(
                parse_entry(&text, "random.desktop", &catalog),
                "random.desktop",
            );
        }
        for _ in 0..600 {
            let mut bytes = seed.as_bytes().to_vec();
            for _ in 0..1 + rng.below(8) {
                match rng.below(3) {
                    0 => {
                        let at = rng.below(bytes.len() + 1);
                        bytes.insert(at, rng.next() as u8);
                    }
                    1 if !bytes.is_empty() => {
                        let at = rng.below(bytes.len());
                        bytes.remove(at);
                    }
                    _ if !bytes.is_empty() => {
                        let at = rng.below(bytes.len());
                        bytes[at] = rng.next() as u8;
                    }
                    _ => {}
                }
            }
            if let Ok(text) = std::str::from_utf8(&bytes) {
                assert_entry_invariants(
                    parse_entry(text, "mutated.desktop", &catalog),
                    "mutated.desktop",
                );
            }
        }
    }

    #[test]
    fn desktop_parser_properties_hold_for_huge_lines_and_weird_ids() {
        let catalog = binding_catalog();
        let mut huge = String::from("[Desktop Entry]\nType=Application\nName=Huge\nExec=");
        huge.push_str(&"a ".repeat(120_000));
        huge.push_str("\nIcon=");
        huge.push_str(&"i".repeat(120_000));
        huge.push('\n');
        assert!(huge.len() < MAX_DESKTOP_BYTES);
        let parsed = parse_entry(&huge, "huge.desktop", &catalog).expect("bounded huge line entry");
        assert_eq!(parsed.app.name.as_ref(), "Huge");

        let mut rng = Rng::new(0x1234_5678_9abc_def0);
        let id_chars: Vec<char> = "abcXYZ019.-_+@ éЖ中\n\t\0[]=;".chars().collect();
        for _ in 0..500 {
            let length = rng.below(80);
            let id: String = (0..length)
                .map(|_| id_chars[rng.below(id_chars.len())])
                .collect();
            let entry = parse_entry(
                "[Desktop Entry]\nType=Application\nName=Weird\nExec=/bin/true\n",
                &id,
                &catalog,
            );
            assert_entry_invariants(entry, &id);
            let target = dbus_activation_target(&id);
            if let Some((name, path)) = target {
                assert!(!name.is_empty() && path.starts_with('/'));
                assert!(
                    !path.contains("//")
                        && path.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                );
            }
        }
    }

    #[test]
    fn desktop_file_reading_rejects_invalid_utf8_and_oversized_lines() {
        let root = std::env::temp_dir().join(format!("lilt-entry-prop-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let catalog = binding_catalog();
        let invalid = root.join("invalid.desktop");
        fs::write(&invalid, [b'N', b'a', b'm', b'e', b'=', 0xff, b'\n']).unwrap();
        assert!(read_entry(&invalid, "invalid.desktop", &catalog).is_none());

        let oversized = root.join("oversized.desktop");
        let mut data = b"[Desktop Entry]\nType=Application\nName=Big\nExec=/bin/true\n".to_vec();
        data.resize(MAX_DESKTOP_BYTES + 1, b'\n');
        fs::write(&oversized, data).unwrap();
        assert!(read_entry(&oversized, "oversized.desktop", &catalog).is_none());

        let max_line = root.join("max.desktop");
        let mut data = b"[Desktop Entry]\nType=Application\nName=Max\nExec=/bin/true\n#".to_vec();
        data.resize(MAX_DESKTOP_BYTES, b'x');
        fs::write(&max_line, data).unwrap();
        assert!(read_entry(&max_line, "max.desktop", &catalog).is_some());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn desktop_exec_parser_handles_quotes_escapes_and_field_codes_without_shell() {
        let desktop = Path::new("/tmp/apps/demo.desktop");
        assert_eq!(
            parse_desktop_exec(
                r#"my-app --name="Hello World" %U --title %c %% --file %k %i"#,
                desktop,
                "Demo",
                Some("demo-icon")
            ),
            Some(vec![
                "my-app".into(),
                "--name=Hello World".into(),
                "--title".into(),
                "Demo".into(),
                "%".into(),
                "--file".into(),
                "/tmp/apps/demo.desktop".into(),
                "--icon".into(),
                "demo-icon".into(),
            ])
        );
        assert_eq!(
            parse_desktop_exec(r#"env "FOO=a\"b" bar\ baz"#, desktop, "Demo", None),
            Some(vec!["env".into(), "FOO=a\"b".into(), "bar baz".into()])
        );
        assert_eq!(
            parse_desktop_exec("\"unterminated", desktop, "Demo", None),
            None
        );
        assert_eq!(
            parse_desktop_exec("   %u %F  ", desktop, "Demo", None),
            None
        );
    }
}
