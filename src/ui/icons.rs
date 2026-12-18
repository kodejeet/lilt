//! Resolve desktop icons and decode only the small bitmaps the launcher shows.
//! Raster icons are cached as premultiplied RGBA; SVG files are converted by
//! the system rsvg-convert on first use on a short-lived worker thread so a
//! cold panel never waits for a subprocess before its first frame.
use lilt::catalog::data_dirs;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
};
use tiny_skia::Pixmap;

/// Keep the pixel cache small while covering several pages of results. Both
/// an entry count and a byte budget bound the resident cache; pending SVG
/// conversions reserve their target bitmap size.
const CACHE_LIMIT: usize = 96;
const CACHE_BYTES: usize = 2 * 1024 * 1024;

pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct IconEvent {
    name: String,
    size: u32,
    icon: Option<Icon>,
}

enum Entry {
    Pending(usize),
    Ready(Option<Icon>),
}

impl Entry {
    fn bytes(&self) -> usize {
        match self {
            Self::Pending(bytes) => *bytes,
            Self::Ready(Some(icon)) => icon.pixels.len(),
            Self::Ready(None) => 0,
        }
    }
}

enum Resolved {
    Icon(Icon),
    Svg(PathBuf),
    None,
}

pub struct Cache {
    entries: HashMap<(String, u32), Entry>,
    bytes: usize,
    dirs: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    prepared: bool,
    sender: Sender<IconEvent>,
}

impl Cache {
    pub fn new(sender: Sender<IconEvent>) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            dirs: Vec::new(),
            roots: Vec::new(),
            prepared: false,
            sender,
        }
    }

    fn prepare(&mut self) {
        if self.prepared {
            return;
        }
        self.prepared = true;
        self.roots = icon_roots();
        let themes = theme_chain(&self.roots);
        self.dirs = icon_dirs(&self.roots, &themes);
    }

    pub fn get(&mut self, description: Option<&str>, size: u32) -> Option<&Icon> {
        let description = description?;
        let key = (description.to_owned(), size);
        if !self.entries.contains_key(&key) {
            self.load(description, size, &key);
        }
        match self.entries.get(&key) {
            Some(Entry::Ready(Some(icon))) => Some(icon),
            _ => None,
        }
    }

    fn load(&mut self, description: &str, size: u32, key: &(String, u32)) {
        self.prepare();
        match resolve(description, size, &self.dirs, &self.roots) {
            Resolved::Icon(icon) => {
                self.insert(key.clone(), Entry::Ready(Some(icon)));
            }
            Resolved::Svg(path) => {
                let reserve = (size as usize * size as usize * 4).min(CACHE_BYTES);
                self.insert(key.clone(), Entry::Pending(reserve));
                let sender = self.sender.clone();
                let name = description.to_owned();
                let spawned = thread::Builder::new()
                    .name("lilt-icon".into())
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let icon = rasterize_svg(&path, size);
                        let _ = sender.send(IconEvent { name, size, icon });
                    });
                if spawned.is_err() {
                    self.insert(key.clone(), Entry::Ready(None));
                }
            }
            Resolved::None => {
                self.insert(key.clone(), Entry::Ready(None));
            }
        }
    }

    /// Install an asynchronously rasterized icon. Returns true when visible
    /// pixels became available and the panel should redraw.
    pub fn complete(&mut self, event: IconEvent) -> bool {
        let key = (event.name, event.size);
        if !matches!(self.entries.get(&key), Some(Entry::Pending(_))) {
            return false;
        }
        let available = event.icon.is_some();
        self.insert(key, Entry::Ready(event.icon));
        available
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
    "48x48", "64x64", "32x32@2x", "48x48@2x", "128x128", "96x96", "256x256", "32x32", "24x24@2x",
    "22x22@2x", "scalable",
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
const SEED_THEMES: &[&str] = &[
    "Yaru-purple-dark",
    "Yaru-dark",
    "Yaru",
    "Adwaita",
    "hicolor",
    "gnome",
    "Humanity",
    "HighContrast",
];

/// Expand each seed theme together with the `Inherits=` parents declared in
/// its index.theme, preferring the configured dark flavor first.
fn theme_chain(roots: &[PathBuf]) -> Vec<String> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    for seed in SEED_THEMES {
        visit_theme(seed, roots, &mut chain, &mut seen, 0);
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
    if depth > 8 || !seen.insert(name.to_ascii_lowercase()) {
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
    let Ok(text) = fs::read_to_string(index) else {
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

/// List only existing theme directories once, in preference order. Missing
/// roots and sizes are skipped before probing individual icon names.
fn icon_dirs(roots: &[PathBuf], themes: &[String]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for theme in themes {
        for root in roots {
            let theme_dir = root.join(theme);
            if !theme_dir.is_dir() {
                continue;
            }
            for dimensions in SIZES {
                let size_dir = theme_dir.join(dimensions);
                if !size_dir.is_dir() {
                    continue;
                }
                for context in CONTEXTS {
                    let dir = size_dir.join(context);
                    if dir.is_dir() {
                        dirs.push(dir);
                    }
                }
            }
        }
    }
    dirs
}

fn resolve(description: &str, size: u32, dirs: &[PathBuf], roots: &[PathBuf]) -> Resolved {
    if description.starts_with('/') {
        return inspect(Path::new(description), size);
    }
    let name = description;
    // Prefer any pre-rendered PNG over an SVG: resolving the SVG later would
    // launch rsvg-convert when an inherited theme already has a bitmap.
    for extension in ["png", "svg", "svgz"] {
        for base in dirs {
            let path = base.join(format!("{name}.{extension}"));
            if path.is_file() {
                match inspect(&path, size) {
                    Resolved::None => continue,
                    found => return found,
                }
            }
        }
        // A few applications install a flat bitmap under pixmaps or icons.
        for root in roots {
            let path = root.join(format!("{name}.{extension}"));
            if path.is_file() {
                match inspect(&path, size) {
                    Resolved::None => continue,
                    found => return found,
                }
            }
        }
    }
    Resolved::None
}

fn inspect(path: &Path, size: u32) -> Resolved {
    let is_svg = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
        });
    if is_svg {
        return if path.is_file() {
            Resolved::Svg(path.to_owned())
        } else {
            Resolved::None
        };
    }
    match load_png(path, size) {
        Some(icon) => Resolved::Icon(icon),
        None => Resolved::None,
    }
}

fn icon_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = data_dirs()
        .into_iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| dir.join("icons"))
        .chain(
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".icons"))
                .filter(|dir| dir.is_dir()),
        )
        .chain(std::iter::once(PathBuf::from("/usr/share/pixmaps")))
        .collect();
    roots.dedup();
    roots
}

fn load_png(path: &Path, size: u32) -> Option<Icon> {
    let bytes = fs::read(path).ok()?;
    let pixmap = Pixmap::decode_png(&bytes).ok()?;
    Some(resize(&pixmap, size))
}

fn rasterize_svg(path: &Path, size: u32) -> Option<Icon> {
    let bytes = svg_png(path, size)?;
    let pixmap = Pixmap::decode_png(&bytes).ok()?;
    Some(resize(&pixmap, size))
}

fn svg_png(path: &Path, size: u32) -> Option<Vec<u8>> {
    // With no `-o`, rsvg-convert writes the PNG to stdout. `-o -` would be
    // taken literally as a file named "-" in the service working directory.
    let output = Command::new("rsvg-convert")
        .args(["-w", &size.to_string(), "-h", &size.to_string()])
        .arg(path)
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn resize(source: &Pixmap, size: u32) -> Icon {
    let width = source.width().max(1);
    let height = source.height().max(1);
    if width == size && height == size {
        return Icon {
            width: size,
            height: size,
            pixels: source.data().to_vec(),
        };
    }
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let data = source.data();
    for y in 0..size {
        let sy =
            ((y as f32 + 0.5) * height as f32 / size as f32 - 0.5).clamp(0.0, (height - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(height - 1);
        let fy = sy - y0 as f32;
        for x in 0..size {
            let sx = ((x as f32 + 0.5) * width as f32 / size as f32 - 0.5)
                .clamp(0.0, (width - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(width - 1);
            let fx = sx - x0 as f32;
            let at = |px: u32, py: u32| {
                let index = ((py * width + px) * 4) as usize;
                [
                    data[index] as f32,
                    data[index + 1] as f32,
                    data[index + 2] as f32,
                    data[index + 3] as f32,
                ]
            };
            let a = at(x0, y0);
            let b = at(x1, y0);
            let c = at(x0, y1);
            let d = at(x1, y1);
            let out = (y * size + x) * 4;
            for channel in 0..4 {
                let top = a[channel] + (b[channel] - a[channel]) * fx;
                let bottom = c[channel] + (d[channel] - c[channel]) * fx;
                pixels[out as usize + channel] =
                    (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Icon {
        width: size,
        height: size,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
