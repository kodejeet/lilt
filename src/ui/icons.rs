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
    "32x32@2x", "64x64", "48x48", "48x48@2x", "96x96", "128x128", "256x256", "32x32", "24x24@2x",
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
        let path = Path::new(description);
        return if path.is_file() {
            inspect(path, size)
        } else {
            Resolved::None
        };
    }
    let name = description;
    // Prefer any pre-rendered PNG over an SVG: resolving the SVG later would
    // launch rsvg-convert when an inherited theme already has a bitmap.
    for extension in ["png", "svg", "svgz"] {
        let file = format!("{name}.{extension}");
        // Also search flat pixmap directories after themed candidates.
        for base in dirs.iter().chain(roots) {
            let path = base.join(&file);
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
        return Resolved::Svg(path.to_owned());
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
    Some(resize(pixmap, size))
}

fn rasterize_svg(path: &Path, size: u32) -> Option<Icon> {
    let bytes = svg_png(path, size)?;
    let pixmap = Pixmap::decode_png(&bytes).ok()?;
    Some(resize(pixmap, size))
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
        for (x, pixel) in output.chunks_exact_mut(4).enumerate() {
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
        for (x, pixel) in output.chunks_exact_mut(4).enumerate() {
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
