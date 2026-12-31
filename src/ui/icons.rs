//! Resolve desktop icons and decode only the small bitmaps the launcher shows.
//! Raster icons are cached as premultiplied RGBA; SVG files are converted by
//! rsvg-convert or a private child of lilt-ui on a bounded queue of short-lived
//! worker threads so a cold panel never waits for a subprocess before its first
//! frame and many SVGs cannot spawn an unbounded number of converters.
use calloop::channel::Sender;
use lilt::{catalog::data_dirs, limited};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsStr,
    fs,
    io::Cursor,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};
use tiny_skia::Pixmap;

/// Keep the pixel cache small while covering several pages of results. Both
/// an entry count and a byte budget bound the resident cache; pending SVG
/// conversions reserve their target bitmap size.
const CACHE_LIMIT: usize = 96;
const CACHE_BYTES: usize = 2 * 1024 * 1024;

// Bound every external input before allocating decoded pixels or output.
const MAX_THEME_BYTES: usize = 64 * 1024;
const MAX_ICON_INPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_SVG_INPUT_BYTES: usize = 1024 * 1024;
const MAX_SVG_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_ICON_SIDE: u32 = 2048;
const MAX_ICON_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_ICON_REQUEST: u32 = 512;
const SVG_TIMEOUT: Duration = Duration::from_secs(5);
/// Global cap across all caches and worker threads. rsvg-convert processes can
/// be memory-heavy, so at most two run at once; extra queued conversions wait
/// without blocking the Wayland loop and the queue itself is bounded.
const MAX_SVG_WORKERS: usize = 2;
const MAX_SVG_QUEUE: usize = 32;

struct SvgTask {
    run: Box<dyn FnOnce() + Send>,
    fail: Arc<dyn Fn() + Send + Sync>,
}

struct SvgQueue {
    active: usize,
    waiting: VecDeque<SvgTask>,
}

fn svg_queue() -> &'static Mutex<SvgQueue> {
    static QUEUE: OnceLock<Mutex<SvgQueue>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        Mutex::new(SvgQueue {
            active: 0,
            waiting: VecDeque::new(),
        })
    })
}

fn lock_svg_queue() -> std::sync::MutexGuard<'static, SvgQueue> {
    svg_queue()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn submit_svg_task(task: SvgTask) -> bool {
    let mut queue = lock_svg_queue();
    if queue.active < MAX_SVG_WORKERS {
        queue.active += 1;
        drop(queue);
        if !spawn_svg_worker(task) {
            finish_svg_task();
        }
        true
    } else if queue.waiting.len() < MAX_SVG_QUEUE {
        queue.waiting.push_back(task);
        true
    } else {
        false
    }
}

fn spawn_svg_worker(task: SvgTask) -> bool {
    let SvgTask { run, fail } = task;
    let fail_on_spawn = fail.clone();
    match thread::Builder::new()
        .name("lilt-icon".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            if result.is_err() {
                fail();
            }
            finish_svg_task();
        }) {
        Ok(_) => true,
        Err(_) => {
            fail_on_spawn();
            false
        }
    }
}

/// Release the finished worker's slot, starting one queued conversion if any.
fn finish_svg_task() {
    loop {
        let next = {
            let mut queue = lock_svg_queue();
            match queue.waiting.pop_front() {
                Some(task) => task,
                None => {
                    queue.active = queue.active.saturating_sub(1);
                    return;
                }
            }
        };
        if spawn_svg_worker(next) {
            return;
        }
    }
}

pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

// Follow symlinks. A replacement may preserve the old length and mtime,
// while an in-place write can leave the inode and parent directory intact.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Version {
    device: u64,
    inode: u64,
    ctime: i64,
    nanos: i64,
    len: u64,
    kind: fs::FileType,
}

impl Version {
    fn read(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            device: meta.dev(),
            inode: meta.ino(),
            ctime: meta.ctime(),
            nanos: meta.ctime_nsec(),
            len: meta.len(),
            kind: meta.file_type(),
        })
    }
}

struct Source {
    path: PathBuf,
    version: Option<Version>,
}

impl Source {
    fn new(path: PathBuf) -> Self {
        let version = Version::read(&path);
        Self { path, version }
    }

    fn unchanged(&self) -> bool {
        Version::read(&self.path) == self.version
    }

    fn is_dir(&self) -> bool {
        self.version.is_some_and(|v| v.kind.is_dir())
    }
}

pub struct IconEvent {
    key: (String, u32),
    source: Arc<Source>,
    icon: Option<Icon>,
}

enum Entry {
    Pending(Arc<Source>, usize),
    Ready(Arc<Source>, Icon),
    // Retry the preferred vector on the next presentation, even if a
    // replacement preserved its directory timestamps.
    Fallback(Icon),
    Missing,
}

impl Entry {
    fn bytes(&self) -> usize {
        match self {
            Self::Pending(_, bytes) => *bytes,
            Self::Ready(_, icon) | Self::Fallback(icon) => icon.pixels.len(),
            Self::Missing => 0,
        }
    }
}

enum Resolved {
    Icon(Source, Icon),
    Svg(Source),
    None,
}

pub struct Cache {
    entries: HashMap<(String, u32), Entry>,
    bytes: usize,
    paths: Option<IconPaths>,
    discovery: Option<thread::JoinHandle<IconPaths>>,
    sender: Sender<IconEvent>,
}

impl Cache {
    pub fn new(sender: Sender<IconEvent>) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            paths: None,
            discovery: None,
            sender,
        }
    }

    /// For a one-shot launch only, overlap theme discovery with display setup,
    /// keyboard setup and indexing. Wait for it at the first named icon so
    /// the first frame still has the same PNGs and theme precedence. Resident
    /// sessions keep lazy discovery and never spawn this worker.
    pub(super) fn for_session(resident: bool) -> (Self, calloop::channel::Channel<IconEvent>) {
        let (sender, channel) = calloop::channel::channel();
        let mut cache = Self::new(sender);
        if !resident {
            cache.discovery = thread::Builder::new()
                .name("lilt-icon-paths".into())
                .stack_size(512 * 1024)
                .spawn(IconPaths::discover)
                .ok();
        }
        (cache, channel)
    }

    /// Run once on opening the panel, never on a keystroke or a timer.
    /// Directory changes can introduce a higher-priority match even when
    /// the previous file still exists. Rebuild the search order lazily.
    pub(super) fn refresh(&mut self, catalog_changed: bool) {
        if catalog_changed || self.paths.as_ref().is_some_and(IconPaths::changed) {
            self.paths = None;
            self.entries.clear();
            self.bytes = 0;
            return;
        }
        self.entries.retain(|_, entry| {
            let keep = match entry {
                Entry::Pending(source, _) | Entry::Ready(source, _) => source.unchanged(),
                Entry::Missing | Entry::Fallback(_) => false,
            };
            if !keep {
                self.bytes -= entry.bytes();
            }
            keep
        });
    }

    pub fn get(&mut self, description: Option<&str>, size: u32) -> Option<&Icon> {
        let description = description?;
        let key = (description.to_owned(), size);
        if !self.entries.contains_key(&key) {
            self.load(description, size, &key);
        }
        match self.entries.get(&key) {
            Some(Entry::Ready(_, icon) | Entry::Fallback(icon)) => Some(icon),
            _ => None,
        }
    }

    fn load(&mut self, description: &str, size: u32, key: &(String, u32)) {
        let resolved = if description.starts_with('/') {
            inspect(PathBuf::from(description), size)
        } else {
            self.paths
                .get_or_insert_with(|| {
                    self.discovery
                        .take()
                        .and_then(|worker| worker.join().ok())
                        .unwrap_or_else(IconPaths::discover)
                })
                .resolve(description, size)
        };
        match resolved {
            Resolved::Icon(source, icon) => {
                self.insert(key.clone(), Entry::Ready(Arc::new(source), icon));
            }
            Resolved::Svg(source) => {
                let reserve = (size as usize * size as usize * 4).min(CACHE_BYTES);
                let source = Arc::new(source);
                self.insert(key.clone(), Entry::Pending(source.clone(), reserve));
                let sender = self.sender.clone();
                let run_key = key.clone();
                let fail_sender = self.sender.clone();
                let fail_key = key.clone();
                let fail_source = source.clone();
                let task = SvgTask {
                    run: Box::new(move || {
                        let icon = rasterize_svg(&source.path, size);
                        let _ = sender.send(IconEvent {
                            key: run_key,
                            source,
                            icon,
                        });
                    }),
                    fail: Arc::new(move || {
                        let _ = fail_sender.send(IconEvent {
                            key: fail_key.clone(),
                            source: fail_source.clone(),
                            icon: None,
                        });
                    }),
                };
                if !submit_svg_task(task) {
                    let entry = self.png_fallback(key);
                    self.insert(key.clone(), entry);
                }
            }
            Resolved::None => {
                self.insert(key.clone(), Entry::Missing);
            }
        }
    }

    /// Install an asynchronously rasterized icon. Returns true when visible
    /// pixels became available and the panel should redraw.
    pub fn complete(&mut self, event: IconEvent) -> bool {
        // Each job owns a distinct source. A late result (including failure)
        // must never satisfy a newer request for the same name and size.
        let Some(Entry::Pending(source, _)) = self.entries.get(&event.key) else {
            return false;
        };
        if !Arc::ptr_eq(source, &event.source) {
            return false;
        }
        let entry = match event.icon {
            Some(icon) => Entry::Ready(event.source, icon),
            None => self.png_fallback(&event.key),
        };
        let available = !matches!(entry, Entry::Missing);
        self.insert(event.key, entry);
        available
    }

    // A broken SVG in a preferred theme must not mask a usable inherited
    // PNG. Never restart vector conversion recursively on failure.
    fn png_fallback(&mut self, (name, size): &(String, u32)) -> Entry {
        if let Some(paths) = &mut self.paths
            && let Resolved::Icon(_, icon) = paths.find(name, *size, &["png"])
        {
            return Entry::Fallback(icon);
        }
        Entry::Missing
    }

    fn insert(&mut self, key: (String, u32), entry: Entry) {
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.bytes();
        }
        let bytes = entry.bytes();
        if self.entries.len() >= CACHE_LIMIT || self.bytes.saturating_add(bytes) > CACHE_BYTES {
            self.entries.clear();
            self.bytes = 0;
        }
        self.bytes += bytes;
        self.entries.insert(key, entry);
    }
}

const SIZES: &[&str] = &[
    "32x32@2x", "64x64", "48x48", "48x48@2x", "96x96", "128x128", "256x256", "32x32", "24x24@2x",
    "22x22@2x", "scalable", "24x24", "22x22", "16x16", "512x512",
];
const CONTEXTS: &[&str] = &[
    "apps",
    "applications",
    "categories",
    "devices",
    "places",
    "status",
    "mimetypes",
];
fn valid_theme(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

fn setting<'a>(text: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let mut found = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            found = line == group;
        } else if found
            && let Some((k, value)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(value.trim().trim_matches(['\'', '"']));
        }
    }
    None
}

fn configured_theme(
    config: &Path,
    desktop: &str,
    gnome: impl FnOnce() -> Option<String>,
) -> Option<String> {
    configured_theme_with(config, desktop, gnome, |program, args| {
        super::helper::query(program, args, 1024)
    })
}

fn configured_theme_with(
    config: &Path,
    desktop: &str,
    gnome: impl FnOnce() -> Option<String>,
    query: impl FnOnce(&str, &[&str]) -> Option<String>,
) -> Option<String> {
    let read = |file: &str, group, key| {
        let text = limited::read_to_string_limited(&config.join(file), MAX_THEME_BYTES).ok()?;
        setting(&text, group, key)
            .filter(|v| valid_theme(v))
            .map(str::to_owned)
    };
    let clean = |raw: Option<String>| {
        raw.and_then(|theme| {
            let theme = theme.trim().trim_matches(['\'', '"']);
            valid_theme(theme).then(|| theme.to_owned())
        })
    };
    let has = |name: &str| desktop.split(':').any(|s| s.eq_ignore_ascii_case(name));
    if has("KDE") {
        return Some(read("kdeglobals", "[Icons]", "Theme").unwrap_or_else(|| "breeze".into()));
    }
    if has("COSMIC") {
        let cosmic = config.join("cosmic");
        let light = limited::read_to_string_limited(
            &cosmic.join("com.system76.CosmicTheme.Mode/v1/is_dark"),
            64,
        )
        .is_ok_and(|value| value.trim() == "false");
        let variant = if light { "Light" } else { "Dark" };
        for version in ["v2", "v1"] {
            let path = cosmic.join(format!(
                "com.system76.CosmicTheme.{variant}/{version}/icon_theme"
            ));
            if let Some(name) = clean(limited::read_to_string_limited(&path, 1024).ok()) {
                return Some(name);
            }
        }
    }
    if has("GNOME")
        && let Some(theme) = clean(gnome())
    {
        return Some(theme);
    }
    if has("X-Cinnamon") || has("Cinnamon") {
        if let Some(theme) = clean(query(
            "gsettings",
            &["get", "org.cinnamon.desktop.interface", "icon-theme"],
        )) {
            return Some(theme);
        }
    } else if has("MATE") {
        if let Some(theme) = clean(query(
            "gsettings",
            &["get", "org.mate.interface", "icon-theme"],
        )) {
            return Some(theme);
        }
    } else if has("XFCE")
        && let Some(theme) = clean(query(
            "xfconf-query",
            &["-c", "xsettings", "-p", "/Net/IconThemeName"],
        ))
    {
        return Some(theme);
    }
    ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"]
        .into_iter()
        .find_map(|file| read(file, "[Settings]", "gtk-icon-theme-name"))
        .or_else(|| has("COSMIC").then(|| "Cosmic".into()))
}

fn active_theme() -> Option<String> {
    std::env::var("LILT_ICON_THEME")
        .ok()
        .filter(|name| valid_theme(name))
        .or_else(|| {
            configured_theme(
                &crate::config::config_dir(),
                &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
                || {
                    super::helper::query(
                        "gsettings",
                        &["get", "org.gnome.desktop.interface", "icon-theme"],
                        1024,
                    )
                },
            )
        })
}

fn theme_chain(roots: &[PathBuf], active: Option<&str>) -> Vec<String> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    if let Some(theme) =
        active.filter(|name| valid_theme(name) && roots.iter().any(|root| root.join(name).is_dir()))
    {
        visit_theme(theme, roots, &mut chain, &mut seen, 0);
    } else {
        // A minimal COSMIC session may ship Pop without the Cosmic overlay.
        if active == Some("Cosmic") {
            visit_theme("Pop", roots, &mut chain, &mut seen, 0);
        }
        for seed in ["Yaru", "Adwaita", "breeze"] {
            visit_theme(seed, roots, &mut chain, &mut seen, 0);
        }
    }
    if !seen.contains("hicolor") {
        chain.push("hicolor".to_owned());
    }
    chain
}

fn visit_theme(
    name: &str,
    roots: &[PathBuf],
    chain: &mut Vec<String>,
    seen: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 8
        || chain.len() >= 32
        || !valid_theme(name)
        || !seen.insert(name.to_ascii_lowercase())
    {
        return;
    }
    chain.push(name.to_owned());
    let Some(index) = roots
        .iter()
        .map(|root| root.join(name).join("index.theme"))
        .find(|path| path.is_file())
    else {
        return;
    };
    let Ok(text) = limited::read_to_string_limited(&index, MAX_THEME_BYTES) else {
        return;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("Inherits") {
            continue;
        }
        for parent in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            visit_theme(parent, roots, chain, seen, depth + 1);
        }
        break;
    }
}

// Keep each theme together so a parent PNG cannot shadow a child SVG.
// Track the search directories themselves, plus parents where new size
// directories may appear. An absent icon root can be created by an installer.
struct IconPaths {
    groups: Vec<Vec<Source>>,
    parents: Vec<Source>,
    roots: Vec<Source>,
    searched: usize,
}

impl IconPaths {
    fn discover() -> Self {
        let roots = icon_roots();
        let themes = theme_chain(&roots, active_theme().as_deref());
        Self::new(roots, &themes)
    }

    fn changed(&self) -> bool {
        // Later directories cannot shadow a cached hit. Do not stat hundreds
        // of unused hicolor directories on each warm activation.
        self.parents
            .iter()
            .chain(&self.roots)
            .chain(self.groups.iter().flatten().take(self.searched))
            .any(|s| !s.unchanged())
    }

    fn new(roots: Vec<PathBuf>, themes: &[String]) -> Self {
        let mut parents = Vec::new();
        let groups = icon_dirs(&roots, themes, &mut parents);
        Self {
            groups,
            parents,
            roots: roots.into_iter().map(Source::new).collect(),
            searched: 0,
        }
    }

    fn resolve(&mut self, description: &str, size: u32) -> Resolved {
        self.find(description, size, &["png", "svg", "svgz"])
    }

    fn find<const N: usize>(
        &mut self,
        description: &str,
        size: u32,
        extensions: &[&str; N],
    ) -> Resolved {
        if description.contains('/') {
            return Resolved::None;
        }
        // Some desktop files include the format suffix even for themed names.
        let name = match description.rsplit_once('.') {
            Some((base, "png" | "svg" | "svgz")) if !base.is_empty() => base,
            _ => description,
        };
        let files = extensions.map(|ext| format!("{name}.{ext}"));
        let mut offset = 0;
        for group in self.groups.iter().chain([&self.roots]) {
            for file in &files {
                for (i, base) in group.iter().enumerate() {
                    self.searched = self.searched.max(offset + i + 1);
                    if base.is_dir() {
                        match inspect(base.path.join(file), size) {
                            Resolved::None => continue,
                            found => return found,
                        }
                    }
                }
            }
            offset += group.len();
        }
        Resolved::None
    }
}

fn icon_dirs(roots: &[PathBuf], themes: &[String], parents: &mut Vec<Source>) -> Vec<Vec<Source>> {
    let mut groups = Vec::new();
    for theme in themes {
        let mut dirs = Vec::new();
        for root in roots {
            let base = Source::new(root.join(theme));
            if !base.is_dir() {
                continue;
            }
            for size in SIZES {
                let size_dir = Source::new(base.path.join(size));
                if size_dir.is_dir() {
                    dirs.extend(
                        CONTEXTS
                            .iter()
                            .map(|c| Source::new(size_dir.path.join(c)))
                            .filter(Source::is_dir),
                    );
                    parents.push(size_dir);
                }
            }
            // Breeze uses apps/48, while hicolor uses 48x48/apps.
            let index = Source::new(base.path.join("index.theme"));
            if let Ok(text) = limited::read_to_string_limited(&index.path, MAX_THEME_BYTES) {
                // Large themes list hundreds of directories. Check uniqueness in
                // linear time without changing the ordered search vector.
                let mut seen: HashSet<_> = dirs.iter().map(|d| d.path.clone()).collect();
                for key in ["Directories", "ScaledDirectories"] {
                    for entry in setting(&text, "[Icon Theme]", key)
                        .unwrap_or_default()
                        .split(',')
                        .take(512)
                    {
                        let relative = Path::new(entry.trim());
                        if relative.as_os_str().is_empty()
                            || !relative
                                .components()
                                .all(|c| matches!(c, std::path::Component::Normal(_)))
                        {
                            continue;
                        }
                        let dir = base.path.join(relative);
                        if seen.insert(dir.clone()) {
                            let dir = Source::new(dir);
                            if dir.is_dir() {
                                dirs.push(dir);
                            } else {
                                parents.push(dir);
                            }
                        }
                    }
                }
            }
            parents.extend([base, index]);
        }
        if !dirs.is_empty() {
            groups.push(dirs);
        }
    }
    groups
}

fn inspect(path: PathBuf, size: u32) -> Resolved {
    let source = Source::new(path);
    if !source.version.is_some_and(|v| v.kind.is_file()) {
        return Resolved::None;
    }
    let is_svg = source
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
        });
    if is_svg {
        return Resolved::Svg(source);
    }
    match load_png(&source.path, size) {
        Some(icon) => Resolved::Icon(source, icon),
        None => Resolved::None,
    }
}

fn icon_roots() -> Vec<PathBuf> {
    let dirs = data_dirs();
    let mut roots: Vec<PathBuf> = dirs
        .iter()
        .map(|dir| dir.join("icons"))
        .chain(std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".icons")))
        .chain(dirs.iter().map(|dir| dir.join("pixmaps")))
        .chain(std::iter::once(PathBuf::from("/usr/share/pixmaps")))
        .collect();
    roots.dedup();
    roots
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let length = u32::from_be_bytes(bytes[8..12].try_into().ok()?);
    if length != 13 {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

fn valid_icon_dimensions(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_ICON_SIDE
        && height <= MAX_ICON_SIDE
        && u64::from(width) * u64::from(height) <= MAX_ICON_PIXELS
}

fn decode_png_limited(bytes: &[u8]) -> Option<Pixmap> {
    let (width, height) = png_dimensions(bytes)?;
    if !valid_icon_dimensions(width, height) {
        return None;
    }
    Pixmap::decode_png(bytes).ok()
}

fn premultiply_pixel(dst: &mut [u8; 4], r: u8, g: u8, b: u8, a: u8) {
    let color = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    dst[0] = color.red();
    dst[1] = color.green();
    dst[2] = color.blue();
    dst[3] = color.alpha();
}

fn decode_rgba_row(
    row: &[u8],
    color_type: png::ColorType,
    width: usize,
    rgba: &mut [u8],
) -> Option<()> {
    if rgba.len() != width.checked_mul(4)? {
        return None;
    }
    match color_type {
        png::ColorType::Rgb => {
            if row.len() != width.checked_mul(3)? {
                return None;
            }
            for (dst, source) in rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<3>().0)
            {
                premultiply_pixel(dst, source[0], source[1], source[2], 255);
            }
        }
        png::ColorType::Rgba => {
            if row.len() != width.checked_mul(4)? {
                return None;
            }
            for (dst, source) in rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<4>().0)
            {
                premultiply_pixel(dst, source[0], source[1], source[2], source[3]);
            }
        }
        png::ColorType::Grayscale => {
            if row.len() != width {
                return None;
            }
            for (dst, &gray) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                premultiply_pixel(dst, gray, gray, gray, 255);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            if row.len() != width.checked_mul(2)? {
                return None;
            }
            for (dst, source) in rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<2>().0)
            {
                premultiply_pixel(dst, source[0], source[0], source[0], source[1]);
            }
        }
        png::ColorType::Indexed => return None,
    }
    Some(())
}

fn scale_png_row(
    row: &[u8],
    row_len: usize,
    color_type: png::ColorType,
    width: usize,
    size: u32,
    rgba: &mut [u8],
    hrow: &mut [u8],
) -> Option<()> {
    if row.len() != row_len {
        return None;
    }
    decode_rgba_row(row, color_type, width, rgba)?;
    resize_line(rgba, width as u32, size, hrow);
    Some(())
}

/// Decode and downscale a PNG in one pass instead of retaining full-size
/// decoded RGBA buffers (which glibc can keep in its arena afterward).
fn decode_png_scaled_limited(bytes: &[u8], size: u32) -> Option<Icon> {
    if size == 0 || size > MAX_ICON_REQUEST {
        return None;
    }
    let (raw_width, raw_height) = png_dimensions(bytes)?;
    if !valid_icon_dimensions(raw_width, raw_height) {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    let mut reader = decoder.read_info().ok()?;
    let (width, height, interlaced, animated) = {
        let info = reader.info();
        (
            info.width,
            info.height,
            info.interlaced,
            info.animation_control.is_some(),
        )
    };
    if width != raw_width || height != raw_height || !valid_icon_dimensions(width, height) {
        return None;
    }
    if interlaced || animated {
        // Keep APNG/interlaced semantics via the existing full decode path.
        drop(reader);
        return Some(resize(decode_png_limited(bytes)?, size));
    }
    let (color_type, bit_depth) = reader.output_color_type();
    if bit_depth != png::BitDepth::Eight || color_type == png::ColorType::Indexed {
        return None;
    }
    let row_len = reader.output_line_size(width)?;
    let width = width as usize;
    let height = height as usize;
    let size = size as usize;
    let dst_row = size.checked_mul(4)?;
    let mut rgba = vec![0u8; width.checked_mul(4)?];
    let mut hrow = vec![0u8; dst_row];
    let mut pixels = vec![0u8; size.checked_mul(dst_row)?];
    let mut rows = 0usize;

    if height == size {
        while rows < height {
            let row = reader.next_row().ok()??;
            scale_png_row(
                row.data(),
                row_len,
                color_type,
                width,
                size as u32,
                &mut rgba,
                &mut hrow,
            )?;
            let start = rows * dst_row;
            pixels[start..start + dst_row].copy_from_slice(&hrow);
            rows += 1;
        }
    } else if height > size {
        struct Accumulator {
            dest: usize,
            start: f32,
            end: f32,
            sum: Vec<f32>,
        }
        let step = height as f32 / size as f32;
        let normalize = 1.0 / step;
        let mut active: VecDeque<Accumulator> = VecDeque::new();
        let mut next_dest = 0usize;
        while rows < height {
            let row = reader.next_row().ok()??;
            scale_png_row(
                row.data(),
                row_len,
                color_type,
                width,
                size as u32,
                &mut rgba,
                &mut hrow,
            )?;
            let y = rows as f32;
            let y_end = y + 1.0;
            let last_row = rows + 1 == height;
            while next_dest < size {
                let start = next_dest as f32 * step;
                if start >= y_end && !last_row {
                    break;
                }
                let end = start + step;
                active.push_back(Accumulator {
                    dest: next_dest,
                    start,
                    end,
                    sum: vec![0.0; dst_row],
                });
                next_dest += 1;
            }
            for accumulator in active.iter_mut() {
                let overlap = accumulator.end.min(y_end) - accumulator.start.max(y);
                if overlap > 0.0 {
                    for (sum, &value) in accumulator.sum.iter_mut().zip(&hrow) {
                        *sum += f32::from(value) * overlap;
                    }
                }
            }
            while active
                .front()
                .is_some_and(|accumulator| last_row || accumulator.end <= y_end)
            {
                let accumulator = active.pop_front()?;
                let start = accumulator.dest * dst_row;
                for (dst, sum) in pixels[start..start + dst_row]
                    .iter_mut()
                    .zip(accumulator.sum)
                {
                    *dst = (sum * normalize).round().clamp(0.0, 255.0) as u8;
                }
            }
            rows += 1;
        }
        if !active.is_empty() || next_dest != size {
            return None;
        }
    } else {
        let last_source = (height - 1) as f32;
        let mut previous = vec![0u8; dst_row];
        let mut next_dest = 0usize;
        while rows < height {
            let row = reader.next_row().ok()??;
            scale_png_row(
                row.data(),
                row_len,
                color_type,
                width,
                size as u32,
                &mut rgba,
                &mut hrow,
            )?;
            loop {
                if next_dest >= size {
                    break;
                }
                let sy = ((next_dest as f32 + 0.5) * height as f32 / size as f32 - 0.5)
                    .clamp(0.0, last_source);
                let y0 = sy.floor() as usize;
                let y1 = (y0 + 1).min(height - 1);
                if y1 > rows {
                    break;
                }
                let row0 = if y0 == rows {
                    &hrow[..]
                } else if rows > 0 && y0 + 1 == rows {
                    &previous[..]
                } else {
                    return None;
                };
                let row1 = if y1 == rows {
                    &hrow[..]
                } else if rows > 0 && y1 + 1 == rows {
                    &previous[..]
                } else {
                    return None;
                };
                let fraction = sy - y0 as f32;
                let output = &mut pixels[next_dest * dst_row..][..dst_row];
                for ((dst, &left), &right) in output.iter_mut().zip(row0.iter()).zip(row1.iter()) {
                    let a = f32::from(left);
                    *dst = (a + (f32::from(right) - a) * fraction)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                next_dest += 1;
            }
            previous.copy_from_slice(&hrow);
            rows += 1;
        }
        if next_dest != size {
            return None;
        }
    }
    reader.finish().ok()?;
    let size = size as u32;
    Some(Icon {
        width: size,
        height: size,
        pixels,
    })
}

fn load_png(path: &Path, size: u32) -> Option<Icon> {
    if size == 0 || size > MAX_ICON_REQUEST {
        return None;
    }
    let bytes = limited::read_file_limited(path, MAX_ICON_INPUT_BYTES).ok()?;
    decode_png_scaled_limited(&bytes, size)
}

fn rasterize_svg(path: &Path, size: u32) -> Option<Icon> {
    if size == 0 || size > MAX_ICON_REQUEST {
        return None;
    }
    if let Some(program) = lilt::catalog::executable_path("rsvg-convert") {
        let bytes = svg_png_from(
            program.as_os_str(),
            path,
            size,
            MAX_SVG_OUTPUT_BYTES,
            SVG_TIMEOUT,
        )?;
        return decode_png_scaled_limited(&bytes, size);
    }
    // Keep SVG parsing out of the UI process even without librsvg. Reuse
    // the running binary (also during upgrades) and skip PNG re-encoding.
    let expected = size as usize * size as usize * 4;
    let pixels = super::helper::capture(
        Command::new("/proc/self/exe")
            .arg("--render-svg")
            .arg(size.to_string())
            .arg(path),
        expected,
        SVG_TIMEOUT,
    )?;
    (pixels.len() == expected).then_some(Icon {
        width: size,
        height: size,
        pixels,
    })
}

/// Render a single vector icon into bounded premultiplied RGBA on stdout.
/// No font scan, external resources, network, or recursively embedded images.
pub(crate) fn render_svg_child(size: &OsStr, path: &OsStr) -> Option<()> {
    use resvg::usvg;
    use std::io::Write;
    let size: u32 = size.to_str()?.parse().ok()?;
    let path = Path::new(path);
    if !(1..=MAX_ICON_REQUEST).contains(&size) || !path.is_file() {
        return None;
    }
    let mut bytes = limited::read_file_limited(path, MAX_SVG_INPUT_BYTES).ok()?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut xml = Vec::new();
        limited::read_reader_limited(
            flate2::read::GzDecoder::new(&bytes[..]),
            MAX_SVG_INPUT_BYTES,
            &mut xml,
        )
        .ok()?;
        bytes = xml;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, _, _| None),
        },
        max_depth: 64,
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(std::str::from_utf8(&bytes).ok()?, &options).ok()?;
    let mut pixmap = Pixmap::new(size, size)?;
    let side = size as f32;
    let w = tree.size().width();
    let h = tree.size().height();
    let scale = side / w.max(h);
    let transform = tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((side - w * scale) * 0.5, (side - h * scale) * 0.5);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    if !pixmap.pixels().iter().any(|pixel| pixel.alpha() != 0) {
        return None;
    }
    std::io::stdout().lock().write_all(pixmap.data()).ok()
}

fn svg_png_from(
    program: &OsStr,
    path: &Path,
    size: u32,
    max_output: usize,
    timeout: Duration,
) -> Option<Vec<u8>> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_SVG_INPUT_BYTES as u64 {
        return None;
    }
    // With no `-o`, rsvg-convert writes the PNG to stdout. `-o -` would be
    // taken literally as a file named "-" in the service working directory.
    super::helper::capture(
        Command::new(program)
            .args(["-w", &size.to_string(), "-h", &size.to_string()])
            .arg(path),
        max_output,
        timeout,
    )
}

fn resize(source: Pixmap, size: u32) -> Icon {
    // Downscaling integrates over each output pixel's source footprint in
    // premultiplied RGBA, avoiding the aliasing of point-sampled bilinear.
    let width = source.width().max(1);
    let height = source.height().max(1);
    if width == size && height == size {
        return Icon {
            width: size,
            height: size,
            pixels: source.take(),
        };
    }
    let data = source.data();
    let src_row = width as usize * 4;
    let dst_row = size as usize * 4;
    let mut horizontal = vec![0u8; height as usize * dst_row];
    for y in 0..height as usize {
        resize_line(
            &data[y * src_row..][..src_row],
            width,
            size,
            &mut horizontal[y * dst_row..][..dst_row],
        );
    }
    let mut pixels = vec![0u8; size as usize * dst_row];
    let mut column = vec![0u8; height as usize * 4];
    let mut filtered = vec![0u8; size as usize * 4];
    for x in 0..size as usize {
        for y in 0..height as usize {
            let at = y * dst_row + x * 4;
            column[y * 4..][..4].copy_from_slice(&horizontal[at..][..4]);
        }
        resize_line(&column, height, size, &mut filtered);
        for y in 0..size as usize {
            let at = y * dst_row + x * 4;
            pixels[at..][..4].copy_from_slice(&filtered[y * 4..][..4]);
        }
    }
    Icon {
        width: size,
        height: size,
        pixels,
    }
}

fn resize_line(source: &[u8], src_len: u32, dst_len: u32, output: &mut [u8]) {
    if src_len == dst_len {
        output.copy_from_slice(source);
        return;
    }
    if src_len > dst_len {
        let step = src_len as f32 / dst_len as f32;
        let normalize = 1.0 / step;
        for (x, pixel) in output.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let start = x as f32 * step;
            let end = start + step;
            let first = start.floor() as usize;
            let last = (end.ceil() as usize).min(src_len as usize);
            let mut sum = [0.0f32; 4];
            for sx in first..last {
                let overlap = end.min((sx + 1) as f32) - start.max(sx as f32);
                if overlap <= 0.0 {
                    continue;
                }
                let sample = &source[sx * 4..][..4];
                for (total, value) in sum.iter_mut().zip(sample) {
                    *total += *value as f32 * overlap;
                }
            }
            for (value, total) in pixel.iter_mut().zip(sum) {
                *value = (total * normalize).round().clamp(0.0, 255.0) as u8;
            }
        }
    } else {
        let last = (src_len - 1) as f32;
        for (x, pixel) in output.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let sx = ((x as f32 + 0.5) * src_len as f32 / dst_len as f32 - 0.5).clamp(0.0, last);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_len as usize - 1);
            let fx = sx - x0 as f32;
            let left = &source[x0 * 4..][..4];
            let right = &source[x1 * 4..][..4];
            for (channel, value) in pixel.iter_mut().enumerate() {
                let a = left[channel] as f32;
                *value = (a + (right[channel] as f32 - a) * fx)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};

    #[test]
    fn svg_icons_rasterize_to_stdout() {
        if Command::new("rsvg-convert")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("lilt-svg-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("sample.svg");
        fs::write(
            &source,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let icon = rasterize_svg(&source, 32).expect("SVG converts to pixels");
        fs::remove_dir_all(&root).unwrap();
        assert_eq!((icon.width, icon.height), (32, 32));
        assert_eq!(icon.pixels.len(), 32 * 32 * 4);
        assert!(icon.pixels[0] > 200 && icon.pixels[1] < 40 && icon.pixels[3] == 255);
    }

    #[test]
    fn resize_averages_downscaled_footprints_and_upscales_at_edges() {
        let mut row = Vec::new();
        for shade in [0u8, 255, 0] {
            row.extend_from_slice(&[shade, shade, shade, 255]);
        }
        let mut reduced = vec![0u8; 8];
        resize_line(&row, 3, 2, &mut reduced);
        assert_eq!(reduced, [85, 85, 85, 255, 85, 85, 85, 255]);

        let image = Pixmap::from_vec(
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
            tiny_skia::IntSize::from_wh(2, 2).unwrap(),
        )
        .unwrap();
        assert_eq!(resize(image, 1).pixels, [128, 128, 128, 255]);

        let image = Pixmap::from_vec(
            vec![255, 0, 0, 255, 0, 0, 255, 255],
            tiny_skia::IntSize::from_wh(2, 1).unwrap(),
        )
        .unwrap();
        let scaled = resize(image, 3);
        assert_eq!((scaled.width, scaled.height), (3, 3));
        let pixel = |x: usize, y: usize| {
            let at = (y * 3 + x) * 4;
            scaled.pixels[at..at + 4].to_vec()
        };
        assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(2, 0), [0, 0, 255, 255]);
        assert_eq!(pixel(1, 1), [128, 0, 128, 255]);
    }

    fn temp_dir(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("lilt-icons-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn cold_discovery_joins_once_and_residents_stay_lazy() {
        let (resident, _) = Cache::for_session(true);
        assert!(resident.paths.is_none() && resident.discovery.is_none());
        let root = temp_dir("early-theme");
        let file = root.join("theme/64x64/apps/editor.png");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        Pixmap::new(2, 2).unwrap().save_png(&file).unwrap();
        let (sender, _channel) = calloop::channel::channel();
        let mut cache = Cache::new(sender);
        let dir = root.clone();
        cache.discovery = Some(thread::spawn(move || {
            IconPaths::new(vec![dir], &["theme".into()])
        }));
        // First catalog scan happens after starting discovery.
        cache.refresh(true);
        assert!(cache.get(Some("editor"), 16).is_some());
        assert!(cache.discovery.is_none() && cache.paths.is_some());
        assert!(cache.get(Some("editor"), 32).is_some());
        fs::remove_file(file).unwrap();
        cache.refresh(false);
        assert!(cache.entries.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resident_refreshes_reinstalled_and_replaced_icons() {
        // Give the real catalog and theme resolver a private XDG tree without
        // mutating the environment of other tests.
        use std::env;
        let Some(root) = env::var_os("LILT_ICON_FIXTURE") else {
            let root = temp_dir("resident");
            let status = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::icons::tests::resident_refreshes_reinstalled_and_replaced_icons",
                ])
                .env("LILT_ICON_FIXTURE", &root)
                .env("HOME", &root)
                .env("XDG_DATA_HOME", &root)
                .env("XDG_DATA_DIRS", root.join("system"))
                .env("LILT_ICON_THEME", "hicolor")
                .status()
                .unwrap();
            fs::remove_dir_all(root).unwrap();
            assert!(status.success());
            return;
        };
        let root = PathBuf::from(root);
        let desktop = root.join("applications/example.desktop");
        let entry =
            "[Desktop Entry]\nType=Application\nName=Example\nExec=/bin/true\nIcon=example\n";
        fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        fs::write(&desktop, entry).unwrap();
        let file = root.join("icons/hicolor/64x64/apps/example.png");
        let write = |path: &Path, red| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut image = Pixmap::new(2, 2).unwrap();
            image.fill(tiny_skia::Color::from_rgba8(red, 0, 0, 255));
            image.save_png(path).unwrap();
        };
        write(&file, 20);
        let (sender, _rx) = calloop::channel::channel();
        let mut app = crate::ui::app::App::new(true, 7, "example".into(), Cache::new(sender));
        let pixel = |app: &mut crate::ui::app::App, size| {
            let name = app.index.app(0).icon.as_deref();
            app.icons.get(name, size).map(|icon| icon.pixels[0])
        };
        app.reload_catalog();
        assert_eq!(pixel(&mut app, 30), Some(20));
        fs::remove_file(&desktop).unwrap();
        fs::remove_file(&file).unwrap();
        app.reload_catalog();
        assert!(app.index.is_empty());
        assert_eq!(app.icons.bytes, 0);

        fs::write(&desktop, entry).unwrap();
        write(&file, 80);
        app.reload_catalog();
        assert_eq!(pixel(&mut app, 30), Some(80));
        assert_eq!(pixel(&mut app, 60), Some(80));

        // An in-place update can leave the desktop file and mtime untouched.
        let modified = file.metadata().unwrap().modified().unwrap();
        write(&file, 160);
        fs::File::open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(pixel(&mut app, 30), Some(80)); // no I/O on redraw
        app.reload_catalog();
        assert_eq!(app.icons.bytes, 0);
        assert_eq!(pixel(&mut app, 30), Some(160));
        assert_eq!(pixel(&mut app, 60), Some(160));
        app.reload_catalog();
        assert_eq!(app.icons.bytes, (30 * 30 + 60 * 60) * 4);

        let preferred = root.join("icons/hicolor/32x32@2x/apps/example.png");
        write(&preferred, 240);
        app.reload_catalog();
        assert_eq!(pixel(&mut app, 30), Some(240));
        fs::remove_file(preferred).unwrap();
        fs::remove_file(&file).unwrap();
        app.reload_catalog();
        assert_eq!(pixel(&mut app, 30), None);
        write(&file, 120);
        app.reload_catalog();
        assert_eq!(pixel(&mut app, 30), Some(120));
    }

    #[test]
    fn absolute_icon_follows_retargeted_symlink_and_recovers_from_a_miss() {
        use std::os::unix::fs::symlink;
        let root = temp_dir("absolute");
        let link = root.join("current.png");
        let (sender, _rx) = calloop::channel::channel();
        let mut cache = Cache::new(sender);
        let name = link.to_str();
        assert!(cache.get(name, 1).is_none());
        for red in [10, 200] {
            let path = root.join(format!("{red}.png"));
            let mut image = Pixmap::new(1, 1).unwrap();
            image.fill(tiny_skia::Color::from_rgba8(red, 0, 0, 255));
            image.save_png(&path).unwrap();
            symlink(path, root.join("next")).unwrap();
            fs::rename(root.join("next"), &link).unwrap();
            cache.refresh(false);
            assert_eq!(cache.get(name, 1).unwrap().pixels[0], red);
            assert_eq!(cache.bytes, 4);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn late_svg_result_cannot_replace_a_new_request() {
        let (sender, _rx) = calloop::channel::channel();
        let mut cache = Cache::new(sender);
        let key = ("example".to_owned(), 1);
        let job = || Arc::new(Source::new("example.svg".into()));
        let old = job();
        cache.insert(key.clone(), Entry::Pending(old.clone(), 4));
        cache.refresh(true);
        let current = job();
        cache.insert(key.clone(), Entry::Pending(current.clone(), 4));
        let result = |source, red| IconEvent {
            key: key.clone(),
            source,
            icon: Some(Icon {
                width: 1,
                height: 1,
                pixels: vec![red, 0, 0, 255],
            }),
        };
        assert!(!cache.complete(result(old, 20)));
        assert!(cache.get(Some("example"), 1).is_none());
        assert!(cache.complete(result(current, 80)));
        assert_eq!(cache.get(Some("example"), 1).unwrap().pixels[0], 80);
        assert_eq!(cache.bytes, 4);
    }

    #[test]
    fn corrupt_over_and_huge_png_inputs_are_rejected() {
        let root = temp_dir("png");
        let corrupt = root.join("corrupt.png");
        fs::write(&corrupt, b"\x89PNG\r\n\x1a\nnot a png").unwrap();
        assert!(load_png(&corrupt, 32).is_none());
        assert!(decode_png_limited(b"not a png").is_none());

        let mut huge_header = vec![0u8; 33];
        huge_header[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        huge_header[8..12].copy_from_slice(&13u32.to_be_bytes());
        huge_header[12..16].copy_from_slice(b"IHDR");
        huge_header[16..20].copy_from_slice(&5000u32.to_be_bytes());
        huge_header[20..24].copy_from_slice(&20u32.to_be_bytes());
        assert!(decode_png_limited(&huge_header).is_none());
        assert!(decode_png_scaled_limited(&huge_header, 32).is_none());

        let large = root.join("large.png");
        fs::File::create(&large)
            .unwrap()
            .set_len(MAX_ICON_INPUT_BYTES as u64 + 1)
            .unwrap();
        assert!(load_png(&large, 32).is_none());

        let mut pixmap = Pixmap::new(2, 2).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let encoded = pixmap.encode_png().unwrap();
        for cut in [12, 33, encoded.len() / 2, encoded.len() - 1] {
            assert!(decode_png_scaled_limited(&encoded[..cut], 32).is_none());
        }
        let valid = root.join("valid.png");
        fs::write(&valid, encoded).unwrap();
        assert!(load_png(&valid, 0).is_none());
        assert!(load_png(&valid, MAX_ICON_REQUEST + 1).is_none());
        let icon = load_png(&valid, 1).expect("small valid PNG decodes");
        assert_eq!((icon.width, icon.height), (1, 1));
        assert_eq!(icon.pixels, [255, 0, 0, 255]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_converter_oversized_output_timeout_and_large_svg_are_bounded() {
        let root = temp_dir("svg");
        let source = root.join("source.svg");
        fs::write(
            &source,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>"##,
        )
        .unwrap();

        assert!(
            svg_png_from(
                OsStr::new("definitely-missing-rsvg-convert"),
                &source,
                16,
                1024,
                Duration::from_millis(100),
            )
            .is_none(),
            "a missing external converter must not produce PNG bytes"
        );

        let large = root.join("large.svg");
        fs::File::create(&large)
            .unwrap()
            .set_len(MAX_SVG_INPUT_BYTES as u64 + 1)
            .unwrap();
        let marker = root.join("invoked");
        let fake = root.join("fake-rsvg");
        script(
            &fake,
            &format!(
                "#!/bin/sh\n/bin/echo ran > {}\n/bin/printf 'not a png'\n",
                marker.display()
            ),
        );
        assert!(
            svg_png_from(fake.as_os_str(), &large, 16, 1024, Duration::from_secs(1),).is_none()
        );
        assert!(
            !marker.exists(),
            "oversized SVG must be rejected before spawning"
        );

        let noisy = root.join("noisy-rsvg");
        script(&noisy, "#!/bin/sh\nexec /bin/cat /dev/zero\n");
        assert!(
            svg_png_from(noisy.as_os_str(), &source, 16, 16, Duration::from_secs(2),).is_none(),
            "converter output over the limit is rejected"
        );

        let hung = root.join("hung-rsvg");
        script(&hung, "#!/bin/sh\nexec /bin/sleep 5\n");
        let started = Instant::now();
        assert!(
            svg_png_from(
                hung.as_os_str(),
                &source,
                16,
                1024,
                Duration::from_millis(120),
            )
            .is_none()
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "hung converter was not killed promptly"
        );

        let corrupt_output =
            svg_png_from(fake.as_os_str(), &source, 16, 1024, Duration::from_secs(1))
                .expect("fake converter emits output");
        assert!(marker.exists());
        assert!(
            decode_png_limited(&corrupt_output).is_none(),
            "corrupt converter output must be rejected"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn oversized_corrupt_and_cyclic_theme_indexes_stop_safely() {
        let root = temp_dir("themes");
        let huge = root.join("Huge");
        fs::create_dir_all(&huge).unwrap();
        let mut huge_text = String::from("[Icon Theme]\nName=Huge\nInherits=Parent\n");
        huge_text.push_str(&"x".repeat(MAX_THEME_BYTES));
        fs::write(huge.join("index.theme"), huge_text).unwrap();
        let bad = root.join("Bad");
        fs::create_dir_all(&bad).unwrap();
        fs::write(bad.join("index.theme"), [0xff, 0xfe, 0x00, 0x80]).unwrap();

        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        visit_theme(
            "Huge",
            std::slice::from_ref(&root),
            &mut chain,
            &mut seen,
            0,
        );
        assert_eq!(chain, ["Huge"]);
        chain.clear();
        seen.clear();
        visit_theme("Bad", std::slice::from_ref(&root), &mut chain, &mut seen, 0);
        assert_eq!(chain, ["Bad"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn svg_conversions_share_a_bounded_worker_and_queue_cap() {
        use std::sync::{
            Condvar,
            atomic::{AtomicUsize, Ordering},
        };
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = mpsc::channel();
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let total = MAX_SVG_WORKERS + MAX_SVG_QUEUE;
        for _ in 0..total {
            let running = running.clone();
            let peak = peak.clone();
            let done_tx = done_tx.clone();
            let release = release.clone();
            let fail_tx = done_tx.clone();
            let fail = Arc::new(move || {
                let _ = fail_tx.send(false);
            });
            let task = SvgTask {
                run: Box::new(move || {
                    let active = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(active, Ordering::SeqCst);
                    let (lock, wake) = &*release;
                    let mut go = lock.lock().unwrap();
                    let deadline = Instant::now() + Duration::from_secs(3);
                    while !*go {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        go = wake.wait_timeout(go, remaining).unwrap().0;
                    }
                    drop(go);
                    running.fetch_sub(1, Ordering::SeqCst);
                    let _ = done_tx.send(true);
                }),
                fail,
            };
            assert!(submit_svg_task(task));
        }
        // The queue is full: submit refuses another task immediately rather
        // than growing the waiting list without bound.
        let rejected = SvgTask {
            run: Box::new(|| {}),
            fail: Arc::new(|| {}),
        };
        assert!(!submit_svg_task(rejected));

        let deadline = Instant::now() + Duration::from_secs(2);
        while peak.load(Ordering::SeqCst) < MAX_SVG_WORKERS && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(40));
        assert_eq!(
            peak.load(Ordering::SeqCst),
            MAX_SVG_WORKERS,
            "workers exceeded the global SVG cap"
        );

        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        for _ in 0..total {
            assert!(
                done_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                "queued SVG task did not complete"
            );
        }
        assert_eq!(running.load(Ordering::SeqCst), 0);
        assert_eq!(peak.load(Ordering::SeqCst), MAX_SVG_WORKERS);
    }

    fn encode_test_png(
        width: u32,
        height: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<&[u8]>,
        trns: Option<&[u8]>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut output = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut output, width, height);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if let Some(palette) = palette {
                encoder.set_palette(palette.to_vec());
            }
            if let Some(trns) = trns {
                encoder.set_trns(trns.to_vec());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
            writer.finish().unwrap();
        }
        output
    }

    #[test]
    fn streaming_png_scale_matches_full_decode_and_resize() {
        let widths = [5u32, 7, 3];
        let heights = [7u32, 5, 2];
        for (&width, &height) in widths.iter().zip(&heights) {
            let count = (width * height) as usize;
            let mut rgb = Vec::with_capacity(count * 3);
            let mut rgba = Vec::with_capacity(count * 4);
            let mut gray = Vec::with_capacity(count);
            let mut gray_alpha = Vec::with_capacity(count * 2);
            let mut rgb16 = Vec::with_capacity(count * 6);
            let mut rgba16 = Vec::with_capacity(count * 8);
            for i in 0..count {
                let r = ((i * 73 + 11) % 256) as u8;
                let g = ((i * 151 + 37) % 256) as u8;
                let b = ((i * 29 + 97) % 256) as u8;
                let a = [0, 1, 39, 128, 200, 254, 255][i % 7] as u8;
                let gray_value = ((i * 83 + 19) % 256) as u8;
                rgb.extend_from_slice(&[r, g, b]);
                rgba.extend_from_slice(&[r, g, b, a]);
                gray.push(gray_value);
                gray_alpha.extend_from_slice(&[gray_value, a]);
                for channel in [r, g, b] {
                    rgb16.extend_from_slice(&(u16::from(channel) * 257).to_be_bytes());
                }
                for channel in [r, g, b, a] {
                    rgba16.extend_from_slice(&(u16::from(channel) * 257).to_be_bytes());
                }
            }
            let palette = [255, 0, 0, 0, 255, 0, 0, 0, 255, 127, 127, 127];
            let indexed: Vec<u8> = (0..count).map(|i| (i % 4) as u8).collect();
            let alpha_table = [0, 64, 192, 255];
            let fixtures = [
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Rgb,
                    png::BitDepth::Eight,
                    None,
                    None,
                    &rgb,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Rgba,
                    png::BitDepth::Eight,
                    None,
                    None,
                    &rgba,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Grayscale,
                    png::BitDepth::Eight,
                    None,
                    None,
                    &gray,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::GrayscaleAlpha,
                    png::BitDepth::Eight,
                    None,
                    None,
                    &gray_alpha,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Rgb,
                    png::BitDepth::Sixteen,
                    None,
                    None,
                    &rgb16,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Rgba,
                    png::BitDepth::Sixteen,
                    None,
                    None,
                    &rgba16,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Indexed,
                    png::BitDepth::Eight,
                    Some(&palette),
                    None,
                    &indexed,
                ),
                encode_test_png(
                    width,
                    height,
                    png::ColorType::Indexed,
                    png::BitDepth::Eight,
                    Some(&palette),
                    Some(&alpha_table),
                    &indexed,
                ),
            ];
            for bytes in fixtures {
                for size in [1, 2, 3, 4, 5, 6, 7, 10] {
                    let expected = resize(decode_png_limited(&bytes).unwrap(), size);
                    let actual = decode_png_scaled_limited(&bytes, size).unwrap();
                    assert_eq!(
                        (actual.width, actual.height, actual.pixels),
                        (expected.width, expected.height, expected.pixels),
                        "streaming decode differs for {}x{} at {size}",
                        width,
                        height
                    );
                }
            }
        }
    }

    #[test]
    fn malformed_png_and_theme_properties_fail_safely() {
        let mut state = 0x1319_8a2e_0370_7344u64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_f491_4f6c_dd1d)
        };
        for _ in 0..256 {
            let length = (next() % 2048) as usize;
            let bytes: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            assert!(decode_png_limited(&bytes).is_none());
            assert!(decode_png_scaled_limited(&bytes, 32).is_none());
        }
        let root = temp_dir("fuzz-themes");
        for i in 0..48 {
            let name = format!("Theme{i}");
            let dir = root.join(&name);
            fs::create_dir_all(&dir).unwrap();
            let length = (next() % 4096) as usize;
            let bytes: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            fs::write(dir.join("index.theme"), bytes).unwrap();
            let mut chain = Vec::new();
            let mut seen = HashSet::new();
            visit_theme(&name, std::slice::from_ref(&root), &mut chain, &mut seen, 0);
            assert_eq!(chain, [name]);
        }
        // A syntactically valid PNG header with random dimensions must never
        // allocate pixels beyond the side/pixel limits.
        let mut header = vec![0u8; 33];
        header[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        header[8..12].copy_from_slice(&13u32.to_be_bytes());
        header[12..16].copy_from_slice(b"IHDR");
        let width = (next() % 4096) as u32;
        let height = (next() % 4096) as u32;
        header[16..20].copy_from_slice(&width.to_be_bytes());
        header[20..24].copy_from_slice(&height.to_be_bytes());
        assert!(decode_png_limited(&header).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cosmic_theme_respects_mode_and_rejects_invalid_names() {
        let root = temp_dir("cosmic");
        let cosmic = root.join("cosmic");
        let mode = cosmic.join("com.system76.CosmicTheme.Mode/v1/is_dark");
        let dark = cosmic.join("com.system76.CosmicTheme.Dark/v2/icon_theme");
        let light = cosmic.join("com.system76.CosmicTheme.Light/v1/icon_theme");
        let theme = || configured_theme(&root, "COSMIC:Wayland", || panic!());
        assert_eq!(theme().as_deref(), Some("Cosmic"));
        let themes = theme_chain(std::slice::from_ref(&root), theme().as_deref());
        assert_eq!(themes[0], "Pop");
        assert!(themes.iter().any(|t| t == "Adwaita"));
        for path in [&mode, &dark, &light] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        fs::write(&dark, r#""Papirus-Dark""#).unwrap();
        fs::write(&light, r#""Pop""#).unwrap();
        assert_eq!(theme().as_deref(), Some("Papirus-Dark"));
        fs::write(&mode, "false\n").unwrap();
        assert_eq!(theme().as_deref(), Some("Pop"));
        fs::write(&light, "../other").unwrap();
        assert_eq!(theme().as_deref(), Some("Cosmic"));
        assert_eq!(configured_theme(&root, "niri", || panic!()), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_svg_uses_inherited_png_until_the_next_presentation() {
        let root = temp_dir("failed-vector");
        let svg = root.join("Child/scalable/apps/Alacritty.svg");
        let png = root.join("hicolor/24x24/apps/Alacritty.png");
        for path in [&svg, &png] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        fs::write(&svg, "malformed").unwrap();
        let mut image = Pixmap::new(24, 24).unwrap();
        image.fill(tiny_skia::Color::from_rgba8(34, 64, 126, 255));
        image.save_png(&png).unwrap();
        let (sender, _rx) = calloop::channel::channel();
        let mut cache = Cache::new(sender);
        let mut paths = IconPaths::new(vec![root.clone()], &["Child".into(), "hicolor".into()]);
        let key = ("Alacritty.svg".to_string(), 27);
        let Resolved::Svg(source) = paths.resolve(&key.0, key.1) else {
            panic!()
        };
        assert_eq!(source.path, svg);
        cache.paths = Some(paths);
        let source = Arc::new(source);
        cache.insert(key.clone(), Entry::Pending(source.clone(), 27 * 27 * 4));
        assert!(cache.complete(IconEvent {
            key: key.clone(),
            source,
            icon: None
        }));
        let icon = cache.get(Some(&key.0), key.1).unwrap();
        assert_eq!(&icon.pixels[..4], &[34, 64, 126, 255]);
        assert_eq!(cache.bytes, 27 * 27 * 4);
        cache.refresh(false);
        assert_eq!(cache.bytes, 0);
        assert!(!cache.entries.contains_key(&key));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn desktop_settings_and_custom_theme_layouts() {
        let root = temp_dir("desktop-themes");
        fs::create_dir_all(root.join("gtk-3.0")).unwrap();
        fs::write(
            root.join("kdeglobals"),
            "[Other]\nTheme=Wrong\n[Icons]\nTheme=BreezeCustom\n",
        )
        .unwrap();
        fs::write(
            root.join("gtk-3.0/settings.ini"),
            "[Settings]\ngtk-icon-theme-name=Papirus\n",
        )
        .unwrap();
        assert_eq!(
            configured_theme(&root, "KDE", || panic!()).as_deref(),
            Some("BreezeCustom")
        );
        assert_eq!(
            configured_theme(&root, "ubuntu:GNOME", || Some("'Yaru'\n".into())).as_deref(),
            Some("Yaru")
        );
        assert_eq!(
            configured_theme(&root, "sway", || panic!()).as_deref(),
            Some("Papirus")
        );
        let theme = root.join("BreezeCustom");
        fs::create_dir_all(theme.join("apps/48")).unwrap();
        fs::write(
            theme.join("index.theme"),
            "[Icon Theme]\nDirectories=apps/48,../outside\nInherits=../../bad,Parent\n",
        )
        .unwrap();
        let svg = theme.join("apps/48/test.svg");
        fs::write(&svg, "<svg/>").unwrap();
        let fallback = root.join("Parent/48x48/apps");
        fs::create_dir_all(&fallback).unwrap();
        Pixmap::new(4, 4)
            .unwrap()
            .save_png(fallback.join("test.png"))
            .unwrap();
        let roots = std::slice::from_ref(&root);
        let chain = theme_chain(roots, Some("BreezeCustom"));
        assert_eq!(chain, ["BreezeCustom", "Parent", "hicolor"]);
        let mut paths = IconPaths::new(roots.to_vec(), &chain);
        assert!(matches!(paths.resolve("test", 32), Resolved::Svg(source) if source.path == svg));
        assert!(matches!(paths.resolve("../test", 32), Resolved::None));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inherited_themes_follow_their_index() {
        let root = std::env::temp_dir().join(format!("lilt-icons-{}", std::process::id()));
        let child = root.join("Child");
        let parent = root.join("Parent");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&parent).unwrap();
        fs::write(
            child.join("index.theme"),
            "[Icon Theme]\nName=Child\nInherits=Parent, Missing\n",
        )
        .unwrap();
        fs::write(
            parent.join("index.theme"),
            "[Icon Theme]\nName=Parent\nInherits=Child\n",
        )
        .unwrap();
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        visit_theme(
            "Child",
            std::slice::from_ref(&root),
            &mut chain,
            &mut seen,
            0,
        );
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(chain, ["Child", "Parent", "Missing"]);
    }

    #[test]
    fn desktop_icon_themes_handle_cinnamon_mate_xfce_and_gtk_fallback() {
        let root = std::env::temp_dir().join(format!("lilt-x11-theme-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("gtk-3.0")).unwrap();
        fs::write(
            root.join("gtk-3.0/settings.ini"),
            "[Settings]\ngtk-icon-theme-name=Adwaita\n",
        )
        .unwrap();
        assert_eq!(
            configured_theme_with(
                &root,
                "X-Cinnamon",
                || None,
                |prog, args| {
                    assert_eq!(prog, "gsettings");
                    assert_eq!(
                        args,
                        ["get", "org.cinnamon.desktop.interface", "icon-theme"]
                    );
                    Some("'Mint-Y'\n".into())
                }
            ),
            Some("Mint-Y".into())
        );
        assert_eq!(
            configured_theme_with(
                &root,
                "MATE",
                || None,
                |prog, args| {
                    assert_eq!(prog, "gsettings");
                    assert_eq!(args, ["get", "org.mate.interface", "icon-theme"]);
                    Some("'Yaru-MATE'\n".into())
                }
            ),
            Some("Yaru-MATE".into())
        );
        assert_eq!(
            configured_theme_with(
                &root,
                "XFCE",
                || None,
                |prog, args| {
                    assert_eq!(prog, "xfconf-query");
                    assert_eq!(args, ["-c", "xsettings", "-p", "/Net/IconThemeName"]);
                    Some("elementary-xfce\n".into())
                }
            ),
            Some("elementary-xfce".into())
        );
        assert_eq!(
            configured_theme_with(&root, "i3", || None, |_, _| panic!("unexpected query")),
            Some("Adwaita".into())
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
