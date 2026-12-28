//! Software-rendered Midnight Glass launcher panel. Everything is drawn into a
//! small shared-memory pixmap with tiny-skia and mapped OS fonts.
use super::icons;
use lilt::{limited, search::Index};
use memmap2::{Mmap, MmapOptions};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::{File, Metadata},
    io,
    ops::Deref,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapMut,
    PremultipliedColorU8, Rect, Stroke, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

pub const WIDTH: u32 = 460;
pub const HEADER: u32 = 42;
pub const ROW: u32 = 32;
pub const LIST_PAD: u32 = 7;
pub const LIST_BOTTOM: u32 = 19;
pub const ROW_INSET: f32 = 9.0;
pub const MESSAGE_HEIGHT: u32 = 72;
pub const CORNER_RADIUS: f32 = 14.0;
/// Subtle optical Medium weight applied when a variable font exposes `wght`.
const UI_FONT_WEIGHT: u16 = 480;
const SELECTED_WEIGHT: u16 = 600;

/// Transparent outer margins reserved for the soft ambient drop shadow.
/// Panel coordinates remain anchored at `(0, 0)..(WIDTH, height)` inside the
/// shadow inset; compositors without alpha support use `ZERO`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShadowMargins {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
}

impl ShadowMargins {
    pub const ZERO: Self = Self {
        left: 0,
        right: 0,
        top: 0,
        bottom: 0,
    };
    /// Exact integer offsets at 1.0x, 1.25x, 1.5x, 1.75x and 2.0x scales.
    pub const AMBIENT: Self = Self {
        left: 16,
        right: 16,
        top: 12,
        bottom: 20,
    };

    pub const fn is_zero(self) -> bool {
        self.left == 0 && self.right == 0 && self.top == 0 && self.bottom == 0
    }
}

/// Keep a corrupted or unusually large font file from being loaded wholesale.
const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
/// System fallback collections such as Noto Sans CJK are larger than a single
/// UI font, but are only mapped read-only and paged in on demand.
const MAX_FALLBACK_FONT_BYTES: usize = 32 * 1024 * 1024;
const MAX_FALLBACK_FONTS: usize = 6;
const FALLBACK_FONT_PATHS: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/TTF/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
    "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
    "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/TTF/LiberationSans-Regular.ttf",
];
/// A fallback font is useful when it parses and maps at least one script
/// sample, even if it has no Latin letters (for example a CJK-only collection).
const FALLBACK_SAMPLE: &[char] = &['A', 'é', 'Ω', 'Ж', '中', 'あ', '한', 'א', 'ع', 'क', 'ก'];
const MAX_GLYPH_SIDE: u32 = 512;
const MAX_GLYPH_CACHE_BYTES: usize = 2 * 1024 * 1024;
const MAX_GLYPHS: usize = 512;

type Rgb = (u8, u8, u8);
type Rgba = (u8, u8, u8, u8);

/// Every colour used by the renderer. Keeping this a flat `Copy` table lets
/// both themes and blur/opaque modes share the exact same geometry and drawing
/// code without heap allocation or per-frame colour lookups.
#[derive(Clone, Copy)]
struct Palette {
    bg: Rgba,
    header_bg: Rgba,
    border_top: Rgba,
    border_side_top: Rgba,
    border_side_bot: Rgba,
    border_bottom: Rgba,
    inner_highlight: Rgba,
    inner_edge: Rgba,
    inner_shadow: Rgba,
    outer_shadow: Rgba,
    divider: Rgba,
    divider_shadow: Rgba,
    esc_bg: Rgba,
    esc_border: Rgba,
    selection: Rgba,
    selected_row: Rgba,
    selected_row_border: Rgba,
    accent: Rgb,
    indicator: Rgb,
    text: Rgb,
    row_text: Rgb,
    dim: Rgb,
    esc: Rgb,
    icon_fallback: Rgba,
    icon_glyph: Rgba,
}

/// Midnight Glass palette for compositors with native backdrop blur enabled.
const DARK_BLUR: Palette = Palette {
    bg: (20, 22, 48, 177),
    header_bg: (23, 25, 52, 180),
    border_top: (250, 249, 255, 184),
    border_side_top: (239, 235, 255, 156),
    border_side_bot: (236, 232, 255, 138),
    border_bottom: (234, 230, 255, 148),
    inner_highlight: (255, 255, 255, 41),
    inner_edge: (246, 234, 255, 27),
    inner_shadow: (4, 3, 20, 26),
    outer_shadow: (4, 3, 10, 68),
    divider: (232, 227, 255, 86),
    divider_shadow: (7, 6, 20, 28),
    esc_bg: (255, 255, 255, 5),
    esc_border: (234, 229, 255, 82),
    selection: (186, 166, 244, 84),
    selected_row: (184, 141, 255, 49),
    selected_row_border: (234, 226, 255, 4),
    accent: (225, 181, 252),
    indicator: (222, 185, 255),
    text: (252, 251, 255),
    row_text: (239, 238, 249),
    dim: (187, 184, 207),
    esc: (206, 204, 222),
    icon_fallback: (255, 255, 255, 24),
    icon_glyph: (220, 216, 236, 190),
};

/// Automatic nearly-opaque Midnight Glass fallback when compositor blur is
/// unavailable, preventing unblurred terminal text from muddying labels while
/// preserving crisp rim lighting, inner shadow and glass depth.
const DARK_OPAQUE: Palette = Palette {
    bg: (28, 29, 77, 253),
    header_bg: (31, 33, 79, 253),
    selected_row: (177, 134, 245, 51),
    selected_row_border: (230, 222, 255, 4),
    outer_shadow: (3, 3, 10, 76),
    ..DARK_BLUR
};

/// Frosted warm cream light palette for blur-capable compositors (`Ctrl+S`).
const LIGHT_BLUR: Palette = Palette {
    bg: (245, 241, 234, 224),
    header_bg: (248, 244, 238, 230),
    border_top: (255, 255, 255, 200),
    border_side_top: (92, 76, 66, 64),
    border_side_bot: (82, 68, 58, 56),
    border_bottom: (76, 62, 54, 62),
    inner_highlight: (255, 255, 255, 186),
    inner_edge: (255, 255, 255, 96),
    inner_shadow: (70, 56, 44, 22),
    outer_shadow: (20, 16, 14, 54),
    divider: (82, 68, 58, 34),
    divider_shadow: (255, 255, 255, 96),
    esc_bg: (0, 0, 0, 7),
    esc_border: (92, 80, 72, 60),
    selection: (238, 178, 96, 104),
    selected_row: (244, 188, 112, 92),
    selected_row_border: (206, 132, 52, 20),
    accent: (74, 52, 46),
    indicator: (226, 72, 24),
    text: (14, 11, 10),
    row_text: (32, 28, 26),
    dim: (108, 90, 82),
    esc: (100, 96, 94),
    icon_fallback: (90, 72, 58, 30),
    icon_glyph: (112, 96, 86, 200),
};

/// Nearly-opaque warm alabaster fallback when compositor blur is unavailable.
const LIGHT_OPAQUE: Palette = Palette {
    bg: (245, 241, 234, 253),
    header_bg: (248, 244, 238, 253),
    outer_shadow: (20, 16, 14, 62),
    ..LIGHT_BLUR
};

impl Palette {
    const fn for_theme(light: bool, blur: bool) -> Self {
        match (light, blur) {
            (false, true) => DARK_BLUR,
            (false, false) => DARK_OPAQUE,
            (true, true) => LIGHT_BLUR,
            (true, false) => LIGHT_OPAQUE,
        }
    }
}

const PLACEHOLDER: &str = "Search applications";

pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub shadow: ShadowMargins,
    pub query: &'a str,
    pub query_selected: bool,
    pub caret_visible: bool,
    pub hits: &'a [Option<usize>; lilt::search::MAX_RESULTS],
    pub index: &'a Index,
    pub selected: usize,
    pub message: &'a str,
    pub light: bool,
    pub blur: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Metrics {
    xmin: i32,
    top: i32,
    width: usize,
    height: usize,
    advance_width: f32,
}

impl Metrics {
    fn zero(advance_width: f32) -> Self {
        Self {
            xmin: 0,
            top: 0,
            width: 0,
            height: 0,
            advance_width,
        }
    }
}

struct Glyph {
    metrics: Metrics,
    bitmap: Vec<u8>,
}

struct OutlinePath {
    builder: PathBuilder,
    scale: f32,
}

impl OutlinePath {
    fn new(scale: f32) -> Self {
        Self {
            builder: PathBuilder::new(),
            scale,
        }
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale, -y * self.scale)
    }
}

impl OutlineBuilder for OutlinePath {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x1, y1) = self.point(x1, y1);
        let (x, y) = self.point(x, y);
        self.builder.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.point(x1, y1);
        let (x2, y2) = self.point(x2, y2);
        let (x, y) = self.point(x, y);
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

fn parse_face(data: &[u8], weight: u16) -> Option<Face<'_>> {
    let mut face = Face::parse(data, 0).ok()?;
    if face.is_variable() {
        let _ = face.set_variation(Tag::from_bytes(b"wght"), f32::from(weight));
        // Keep the text cut consistent across monitor scales.
        let _ = face.set_variation(Tag::from_bytes(b"opsz"), 14.0);
    }
    Some(face)
}

fn rasterize_glyph(face: &Face<'_>, character: char, px: f32) -> (Metrics, Vec<u8>) {
    let scale = px / face.units_per_em() as f32;
    let glyph_id = face.glyph_index(character).unwrap_or(GlyphId(0));
    let advance_width = face.glyph_hor_advance(glyph_id).unwrap_or(0) as f32 * scale;

    let mut outline = OutlinePath::new(scale);
    if face.outline_glyph(glyph_id, &mut outline).is_none() {
        return (Metrics::zero(advance_width), Vec::new());
    }
    let Some(path) = outline.builder.finish() else {
        return (Metrics::zero(advance_width), Vec::new());
    };

    let bounds = path.bounds();
    let left = bounds.left().floor() as i32 - 1;
    let top = bounds.top().floor() as i32 - 1;
    let right = bounds.right().ceil() as i32 + 1;
    let bottom = bounds.bottom().ceil() as i32 + 1;
    let width = (right - left).max(0) as u32;
    let height = (bottom - top).max(0) as u32;
    if width == 0 || height == 0 || width > MAX_GLYPH_SIDE || height > MAX_GLYPH_SIDE {
        return (Metrics::zero(advance_width), Vec::new());
    }

    let Some(mut glyph_pixmap) = Pixmap::new(width, height) else {
        return (Metrics::zero(advance_width), Vec::new());
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::WHITE);
    glyph_pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::from_translate(-left as f32, -top as f32),
        None,
    );
    let bitmap: Vec<u8> = glyph_pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect();
    (
        Metrics {
            xmin: left,
            top,
            width: width as usize,
            height: height as usize,
            advance_width,
        },
        bitmap,
    )
}

fn font_draws(data: &[u8]) -> bool {
    let Ok(face) = Face::parse(data, 0) else {
        return false;
    };
    ['A', 'g'].into_iter().all(|character| {
        let (metrics, bitmap) = rasterize_glyph(&face, character, 18.0);
        metrics.advance_width > 0.0
            && metrics.width > 0
            && metrics.height > 0
            && bitmap.iter().any(|&coverage| coverage != 0)
    })
}

fn fallback_usable(data: &[u8]) -> bool {
    let Ok(face) = Face::parse(data, 0) else {
        return false;
    };
    face.number_of_glyphs() > 1
        && FALLBACK_SAMPLE
            .iter()
            .any(|&character| face.glyph_index(character).is_some())
}

enum FontData {
    Mapped(Mmap),
    // Also the fallback for user-owned LILT_FONT files, which are not mapped
    // because another process could modify or truncate them.
    Owned(Vec<u8>),
}

impl Deref for FontData {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Mapped(map) => map,
            Self::Owned(bytes) => bytes,
        }
    }
}

/// Only map immutable, system-installed fonts. User-owned `LILT_FONT` files
/// (and writable fonts) take the bounded-copy path because another process
/// could modify or truncate them while they are mapped.
fn map_eligible_parts_limited(
    uid: u32,
    mode: u32,
    length: u64,
    is_file: bool,
    max_bytes: u64,
) -> bool {
    is_file && length > 0 && length <= max_bytes && uid == 0 && mode & 0o022 == 0
}

fn map_eligible_limit(metadata: &Metadata, max_bytes: usize) -> bool {
    map_eligible_parts_limited(
        metadata.uid(),
        metadata.mode(),
        metadata.len(),
        metadata.file_type().is_file(),
        max_bytes as u64,
    )
}

fn load_font_data(path: &Path, max_bytes: usize, allow_copy: bool) -> Result<FontData, String> {
    let file = File::open(path).map_err(|error| format!("could not read font: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("could not read font: {error}"))?;
    let length = metadata.len();
    if length > max_bytes as u64 {
        return Err(format!(
            "could not read font: input exceeds the {max_bytes} byte limit"
        ));
    }
    if map_eligible_limit(&metadata, max_bytes)
        && let Ok(length) = usize::try_from(length)
        && let Ok(map) = map_read_only(&file, length)
    {
        return Ok(FontData::Mapped(map));
    }
    if !allow_copy {
        return Err("could not map fallback font read-only".into());
    }
    limited::read_file_limited(path, max_bytes)
        .map(FontData::Owned)
        .map_err(|error| format!("could not read font: {error}"))
}

#[allow(unsafe_code)]
fn map_read_only(file: &File, length: usize) -> io::Result<Mmap> {
    // SAFETY: `file` is open read-only and `length` was checked against the
    // file's current metadata and MAX_FONT_BYTES. Callers only map regular
    // root-owned system font files with no group/other write permission; those
    // files are installed data and are not modified or truncated while Lilt
    // is running. The mapping is read-only and lives only inside FontData.
    unsafe { MmapOptions::new().len(length).map(file) }
}

pub struct Renderer {
    font: FontData,
    fallbacks: Vec<FontData>,
    units_per_em: f32,
    ascender: f32,
    descender: f32,
    cap_height: Option<f32>,
    weight: u16,
    glyphs: HashMap<(char, u32, u16), Glyph>,
    glyph_bytes: usize,
}

// Most installations can still use the original direct paths. When those
// fail, ask Fontconfig once, and reuse the sorted list for fallback glyphs.
fn fontconfig_paths(output: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for path in output.lines().map(Path::new) {
        if path.is_absolute()
            && !path.as_os_str().as_encoded_bytes().contains(&0)
            && !paths.iter().any(|p: &PathBuf| p == path)
        {
            paths.push(path.to_owned());
            if paths.len() == 64 {
                break;
            }
        }
    }
    paths
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let mut candidates = Vec::new();
        if let Some(path) = std::env::var_os("LILT_FONT") {
            candidates.push(PathBuf::from(path));
        }
        candidates.extend([
            PathBuf::from("/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/adwaita/AdwaitaSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/opentype/cantarell/Cantarell-VF.otf"),
            PathBuf::from("/usr/share/fonts/cantarell/Cantarell-VF.otf"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/dejavu/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/liberation/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/LiberationSans-Regular.ttf"),
        ]);
        Self::discover(&candidates, || {
            super::helper::query(
                "fc-match",
                &["-s", "-f", "%{file}\n", "sans-serif"],
                128 * 1024,
            )
            .map(|output| fontconfig_paths(&output))
            .unwrap_or_default()
        })
    }

    fn discover(
        candidates: &[PathBuf],
        lookup: impl FnOnce() -> Vec<PathBuf>,
    ) -> Result<Self, String> {
        for path in candidates {
            if let Ok(mut renderer) = Self::from_font_file(path) {
                renderer.load_system_fallbacks(path, &[]);
                return Ok(renderer);
            }
        }
        let matches = lookup();
        for path in &matches {
            if let Ok(mut renderer) = Self::from_font_file(path) {
                renderer.load_system_fallbacks(path, &matches);
                return Ok(renderer);
            }
        }
        Err(
            "could not load a UI font. Install Fontconfig and a sans-serif font, or set LILT_FONT"
                .into(),
        )
    }

    fn from_font_file(path: &Path) -> Result<Self, String> {
        let data = load_font_data(path, MAX_FONT_BYTES, true)?;
        Self::from_font_data(data)
    }

    fn load_system_fallbacks(&mut self, primary_path: &Path, discovered: &[PathBuf]) {
        let known = FALLBACK_FONT_PATHS.iter().map(Path::new);
        for path in known.chain(discovered.iter().map(PathBuf::as_path).filter(|p| {
            !FALLBACK_FONT_PATHS
                .iter()
                .any(|known| Path::new(known) == *p)
        })) {
            if self.fallbacks.len() >= MAX_FALLBACK_FONTS {
                break;
            }
            if path == primary_path {
                continue;
            }
            let Ok(data) = load_font_data(path, MAX_FALLBACK_FONT_BYTES, false) else {
                continue;
            };
            if fallback_usable(&data) {
                self.fallbacks.push(data);
            }
        }
    }

    fn from_font_data(data: FontData) -> Result<Self, String> {
        let face = Face::parse(&data, 0).map_err(|error| error.to_string())?;
        if !font_draws(&data) {
            return Err("font has no visible glyph outlines".into());
        }
        let units_per_em = face.units_per_em() as f32;
        let ascender = face.ascender() as f32;
        let descender = face.descender() as f32;
        let cap_height = face.capital_height().filter(|&h| h > 0).map(|h| h as f32);
        Ok(Self {
            font: data,
            fallbacks: Vec::new(),
            units_per_em,
            ascender,
            descender,
            cap_height,
            weight: UI_FONT_WEIGHT,
            glyphs: HashMap::new(),
            glyph_bytes: 0,
        })
    }

    #[cfg(test)]
    fn from_font_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        Self::from_font_data(FontData::Owned(bytes))
    }

    #[cfg(test)]
    fn with_fallback_bytes(primary: Vec<u8>, fallbacks: Vec<Vec<u8>>) -> Result<Self, String> {
        let mut renderer = Self::from_font_bytes(primary)?;
        for bytes in fallbacks {
            let data = FontData::Owned(bytes);
            if !fallback_usable(&data) {
                return Err("fallback font has no usable glyph outlines".into());
            }
            renderer.fallbacks.push(data);
        }
        Ok(renderer)
    }

    fn line_metrics(&self, px: f32) -> (f32, f32) {
        let scale = px / self.units_per_em;
        (self.ascender * scale, self.descender * scale)
    }

    fn baseline(&self, center: f32, px: f32) -> f32 {
        if let Some(cap) = self.cap_height {
            center + (cap * (px / self.units_per_em)) * 0.5
        } else {
            let (ascent, descent) = self.line_metrics(px);
            center + (ascent + descent) * 0.5
        }
    }

    fn ensure_glyph(&mut self, c: char, px: f32) {
        let key = (c, px.to_bits(), self.weight);
        if self.glyphs.contains_key(&key) {
            return;
        }
        // Keep the warm cache useful for the default panel and queries while
        // preventing arbitrary query text from growing it without bound.
        if self.glyphs.len() >= MAX_GLYPHS {
            self.glyphs.clear();
            self.glyph_bytes = 0;
        }
        let (metrics, bitmap) = self.rasterize_char(c, px);
        if self.glyph_bytes.saturating_add(bitmap.len()) > MAX_GLYPH_CACHE_BYTES {
            self.glyphs.clear();
            self.glyph_bytes = 0;
        }
        self.glyph_bytes += bitmap.len();
        self.glyphs.insert(key, Glyph { metrics, bitmap });
    }

    /// Use the primary font whenever it covers the character so single-font
    /// metrics and glyph shapes stay unchanged. Only missing characters search
    /// the read-only system fallback chain.
    fn rasterize_char(&self, c: char, px: f32) -> (Metrics, Vec<u8>) {
        if let Some(face) = parse_face(&self.font, self.weight)
            && face.glyph_index(c).is_some()
        {
            return rasterize_glyph(&face, c, px);
        }
        for fallback in &self.fallbacks {
            let Some(face) = parse_face(fallback, self.weight) else {
                continue;
            };
            if face.glyph_index(c).is_none() {
                continue;
            }
            let (metrics, bitmap) = rasterize_glyph(&face, c, px);
            if !bitmap.is_empty() || (c.is_whitespace() && metrics.advance_width > 0.0) {
                return (metrics, bitmap);
            }
        }
        parse_face(&self.font, self.weight).map_or_else(
            || (Metrics::zero(0.0), Vec::new()),
            |face| rasterize_glyph(&face, c, px),
        )
    }

    fn glyph_width(&mut self, c: char, px: f32) -> f32 {
        self.ensure_glyph(c, px);
        self.glyphs[&(c, px.to_bits(), self.weight)]
            .metrics
            .advance_width
    }

    fn fit_text<'a>(&mut self, text: &'a str, px: f32, max_width: f32) -> (Cow<'a, str>, f32) {
        let mut used = 0.0;
        for (end, c) in text.char_indices() {
            let advance = self.glyph_width(c, px);
            if used + advance > max_width {
                // Only rasterize the visible prefix, even for very long names.
                let ellipsis = self.glyph_width('…', px);
                let mut prefix = &text[..end];
                while used + ellipsis > max_width {
                    let Some(last) = prefix.chars().next_back() else {
                        break;
                    };
                    used -= self.glyph_width(last, px);
                    prefix = &prefix[..prefix.len() - last.len_utf8()];
                }
                return (Cow::Owned(format!("{prefix}…")), used + ellipsis);
            }
            used += advance;
        }
        (Cow::Borrowed(text), used)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        color: Rgb,
        max_width: f32,
    ) -> f32 {
        let (text, width) = self.fit_text(text, px, max_width);
        let mut cursor = x;
        let pixel_width = pixmap.width() as i32;
        let pixel_height = pixmap.height() as i32;
        let data = pixmap.data_mut();
        for c in text.chars() {
            self.ensure_glyph(c, px);
            let glyph = &self.glyphs[&(c, px.to_bits(), self.weight)];
            let metrics = &glyph.metrics;
            let glyph_x = (cursor + metrics.xmin as f32).round() as i32;
            let glyph_y = (baseline + metrics.top as f32).round() as i32;
            for row in 0..metrics.height {
                let py = glyph_y + row as i32;
                if py < 0 || py >= pixel_height {
                    continue;
                }
                let coverage_row = row * metrics.width;
                for col in 0..metrics.width {
                    let coverage = glyph.bitmap[coverage_row + col] as u32;
                    if coverage == 0 {
                        continue;
                    }
                    let px_x = glyph_x + col as i32;
                    if px_x < 0 || px_x >= pixel_width {
                        continue;
                    }
                    let index = ((py as u32 * pixel_width as u32 + px_x as u32) * 4) as usize;
                    let alpha = coverage;
                    let inverse = 255 - alpha;
                    for (dst, channel) in data[index..index + 4]
                        .iter_mut()
                        .zip([color.0, color.1, color.2, 255])
                    {
                        *dst = ((channel as u32 * alpha + *dst as u32 * inverse + 127) / 255) as u8;
                    }
                }
            }
            cursor += metrics.advance_width;
        }
        width
    }

    pub fn render(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        frame: &Frame<'_>,
        icons: &mut icons::Cache,
    ) {
        #[cfg(feature = "probe")]
        let render_start = std::time::Instant::now();
        let s = frame.scale;
        let palette = Palette::for_theme(frame.light, frame.blur);
        let ox = (frame.shadow.left as f32 * s).round() as u32;
        let oy = (frame.shadow.top as f32 * s).round() as u32;
        let ox_f = ox as f32;
        let oy_f = oy as f32;
        let panel_w = (frame.width as f32 * s).round() as u32;
        let panel_h = (frame.height as f32 * s).round() as u32;
        let total_w =
            ((frame.width + frame.shadow.left + frame.shadow.right) as f32 * s).round() as u32;
        let total_h =
            ((frame.height + frame.shadow.top + frame.shadow.bottom) as f32 * s).round() as u32;
        debug_assert_eq!(pixmap.width(), total_w);
        debug_assert_eq!(pixmap.height(), total_h);
        let header_px = (HEADER as f32 * s).round() as u32;
        let hairline_px = s.round().max(1.0) as u32;
        paint_panel(
            pixmap,
            ox,
            oy,
            panel_w,
            panel_h,
            header_px,
            hairline_px,
            CORNER_RADIUS * s,
            s,
            palette,
        );

        if !frame.light {
            paint_reflection(pixmap, ox, oy, panel_w, panel_h, s, frame.blur);
        }

        // Delicate inset horizontal divider separating the integrated search
        // bar from the result rows, paired with a 1px contact shadow below.
        let divider_pad = ox + (10.0 * s).round() as u32;
        let divider_end = ox + panel_w.saturating_sub((10.0 * s).round() as u32);
        blend_horizontal_band(
            pixmap,
            divider_pad,
            divider_end,
            oy + header_px,
            hairline_px,
            palette.divider,
        );
        blend_horizontal_band(
            pixmap,
            divider_pad,
            divider_end,
            oy + header_px.saturating_add(hairline_px),
            hairline_px,
            palette.divider_shadow,
        );

        let header_mid = oy_f + header_px as f32 * 0.5 + s;
        let stroke_w = (0.8 * s).max(1.0);

        // Borderless search bar magnifier icon, visually centered over the row
        // chevron column below.
        let cx = ox_f + 26.6 * s;
        let cy = header_mid - 1.4 * s;
        if let Some(circle) = PathBuilder::from_circle(cx, cy, 4.9 * s) {
            let stroke = Stroke {
                width: 1.4 * s,
                ..Stroke::default()
            };
            pixmap.stroke_path(
                &circle,
                &solid(palette.accent, true),
                &stroke,
                Transform::identity(),
                None,
            );
        }
        let mut handle = PathBuilder::new();
        handle.move_to(cx + 3.6 * s, cy + 3.6 * s);
        handle.line_to(cx + 7.1 * s, cy + 7.1 * s);
        if let Some(path) = handle.finish() {
            let stroke = Stroke {
                width: 1.4 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(
                &path,
                &solid(palette.accent, true),
                &stroke,
                Transform::identity(),
                None,
            );
        }

        // Subtle outlined Esc keycap on the right of the header.
        let esc_w = (27.0 * s).round();
        let esc_h = (17.0 * s).round();
        let esc_x = ox_f + panel_w as f32 - (15.0 * s).round() - esc_w;
        let esc_y = (header_mid - esc_h * 0.5).round();
        let esc_r = 3.2 * s;
        paint_glass_pill(
            pixmap,
            esc_x as u32,
            esc_y as u32,
            esc_w as u32,
            esc_h as u32,
            esc_r,
            stroke_w,
            palette.esc_bg,
            palette.esc_border,
        );
        let esc_px = 10.0 * s;
        let esc_baseline = self.baseline(esc_y + esc_h * 0.5, esc_px);
        let esc_text_w = self.fit_text("Esc", esc_px, esc_w - 4.0 * s).1;
        let esc_text_x = esc_x + (esc_w - esc_text_w) * 0.5;
        self.draw_text(
            pixmap,
            "Esc",
            esc_text_x,
            esc_baseline,
            esc_px,
            palette.esc,
            esc_w,
        );

        let query_px = 13.5 * s;
        // The prompt starts over the icon column, leaving room for the caret.
        let text_x = ox_f + 54.0 * s;
        let text_right = esc_x - 10.0 * s;
        let baseline = self.baseline(header_mid.round(), query_px);
        let entry = if frame.query.is_empty() {
            self.draw_text(
                pixmap,
                PLACEHOLDER,
                text_x,
                baseline,
                query_px,
                palette.dim,
                text_right - text_x,
            );
            0.0
        } else {
            if frame.query_selected {
                let width = self.fit_text(frame.query, query_px, text_right - text_x).1;
                if let Some(path) = rounded_rect(
                    text_x - 3.0 * s,
                    header_mid - 12.0 * s,
                    width + 6.0 * s,
                    24.0 * s,
                    5.0 * s,
                ) {
                    pixmap.fill_path(
                        &path,
                        &solid_rgba(palette.selection, true),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            self.draw_text(
                pixmap,
                frame.query,
                text_x,
                baseline,
                query_px,
                palette.text,
                text_right - text_x,
            )
        };
        // The empty prompt gets a steady insertion mark without a blink timer.
        if !frame.query_selected && frame.caret_visible {
            let empty = frame.query.is_empty();
            let caret_x = if empty {
                text_x - 6.5 * s
            } else {
                text_x + entry + 1.5 * s
            };
            let caret_w = (1.3 * s).round().max(1.0);
            if caret_x + caret_w <= text_right {
                fill_rect(
                    pixmap,
                    caret_x.round(),
                    (header_mid - 8.5 * s).round(),
                    caret_w,
                    (17.0 * s).round(),
                    if empty { palette.accent } else { palette.text },
                );
            }
        }

        if frame.hits[0].is_none() {
            let message_px = 14.0 * s;
            let center = oy_f + (HEADER as f32 + 1.0 + MESSAGE_HEIGHT as f32 * 0.5) * s;
            let message_baseline = self.baseline(center, message_px);
            let message = if frame.message.is_empty() {
                "No matching applications"
            } else {
                frame.message
            };
            self.draw_text(
                pixmap,
                message,
                ox_f + 22.0 * s,
                message_baseline,
                message_px,
                palette.dim,
                panel_w as f32 - 44.0 * s,
            );
            return;
        }

        #[cfg(feature = "probe")]
        if std::env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing draw_header_us={}",
                render_start.elapsed().as_micros()
            );
        }
        let row_px = 13.5 * s;
        let icon_size = (27.0 * s).round().max(1.0) as u32;
        let icon_x = (ox_f + 54.5 * s - icon_size as f32 * 0.5).round() as i32;
        let label_x = ox_f + 75.0 * s;
        let label_width = ox_f + panel_w as f32 - label_x - 46.0 * s;
        for (position, app_index) in frame.hits.iter().flatten().enumerate() {
            let app = frame.index.app(*app_index);
            let y =
                oy_f + (HEADER as f32 + 1.0 + LIST_PAD as f32 + position as f32 * ROW as f32) * s;
            let center_y = y + ROW as f32 * 0.5 * s;
            let icon_y = (center_y - icon_size as f32 * 0.5).round() as i32;
            let selected = position == frame.selected;
            if selected {
                let pill_pad = (ROW_INSET * s).round() as u32;
                let pill_x = ox + pill_pad;
                let pill_y = (y + 1.0 * s).round() as u32;
                let pill_w = panel_w.saturating_sub(pill_pad * 2);
                let pill_h = ((ROW as f32 - 2.0) * s).round() as u32;
                let pill_r = 5.8 * s;
                paint_glass_pill(
                    pixmap,
                    pill_x,
                    pill_y,
                    pill_w,
                    pill_h,
                    pill_r,
                    stroke_w,
                    palette.selected_row,
                    palette.selected_row_border,
                );
            }
            #[cfg(feature = "probe")]
            let icon_start = std::time::Instant::now();
            if let Some(icon) = icons.get(app.icon.as_deref(), icon_size) {
                blit_icon(pixmap, icon, icon_x, icon_y);
            } else {
                draw_fallback_icon(pixmap, icon_x, icon_y, icon_size as f32, palette);
            }
            #[cfg(feature = "probe")]
            if std::env::var_os("LILT_TIMING").is_some() {
                eprintln!("timing icon_us={}", icon_start.elapsed().as_micros());
            }
            let label_baseline = self.baseline(center_y, row_px);
            self.weight = if selected {
                SELECTED_WEIGHT
            } else {
                UI_FONT_WEIGHT
            };
            self.draw_text(
                pixmap,
                &app.name,
                label_x,
                label_baseline,
                row_px,
                if selected {
                    palette.text
                } else {
                    palette.row_text
                },
                label_width,
            );
            self.weight = UI_FONT_WEIGHT;
            if selected {
                // Crisp stroked left `>` chevron aligned under the magnifier.
                let chevron_x = ox_f + 23.7 * s;
                let mut chevron = PathBuilder::new();
                chevron.move_to(chevron_x - 2.2 * s, center_y - 4.4 * s);
                chevron.line_to(chevron_x + 1.9 * s, center_y);
                chevron.line_to(chevron_x - 2.2 * s, center_y + 4.4 * s);
                if let Some(path) = chevron.finish() {
                    let stroke = Stroke {
                        width: 1.4 * s,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(
                        &path,
                        &solid(palette.indicator, true),
                        &stroke,
                        Transform::identity(),
                        None,
                    );
                }

                // Crisp stroked right `↵` return arrow aligned under Esc.
                let arrow_right = esc_x + esc_w * 0.5 + 5.5 * s;
                let arrow_tip = arrow_right - 11.0 * s;
                let arrow_bottom = center_y + 3.0 * s;
                let mut arrow = PathBuilder::new();
                arrow.move_to(arrow_right, center_y - 5.6 * s);
                arrow.line_to(arrow_right, arrow_bottom);
                arrow.line_to(arrow_tip, arrow_bottom);
                arrow.move_to(arrow_tip + 3.1 * s, arrow_bottom - 2.7 * s);
                arrow.line_to(arrow_tip, arrow_bottom);
                arrow.line_to(arrow_tip + 3.1 * s, arrow_bottom + 2.7 * s);
                if let Some(path) = arrow.finish() {
                    let stroke = Stroke {
                        width: 1.55 * s,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(
                        &path,
                        &solid(palette.indicator, true),
                        &stroke,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }
}

fn rgb((r, g, b): Rgb) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn solid(color: Rgb, anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias,
        ..Paint::default()
    };
    paint.set_color(rgb(color));
    paint
}

fn solid_rgba((r, g, b, a): Rgba, anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias,
        ..Paint::default()
    };
    paint.set_color(Color::from_rgba8(r, g, b, a));
    paint
}

fn fill_rect(pixmap: &mut PixmapMut<'_>, x: f32, y: f32, width: f32, height: f32, color: Rgb) {
    if let Some(rect) = Rect::from_xywh(x, y, width, height) {
        pixmap.fill_rect(rect, &solid(color, false), Transform::identity(), None);
    }
}

fn rounded_rect(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<tiny_skia::Path> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let r = radius.min(width * 0.5).min(height * 0.5);
    let k = 0.552_284_8;
    let (l, t, right, bottom) = (x, y, x + width, y + height);
    let mut path = PathBuilder::new();
    path.move_to(l + r, t);
    path.line_to(right - r, t);
    path.cubic_to(right - r + r * k, t, right, t + r - r * k, right, t + r);
    path.line_to(right, bottom - r);
    path.cubic_to(
        right,
        bottom - r + r * k,
        right - r + r * k,
        bottom,
        right - r,
        bottom,
    );
    path.line_to(l + r, bottom);
    path.cubic_to(l + r - r * k, bottom, l, bottom - r + r * k, l, bottom - r);
    path.line_to(l, t + r);
    path.cubic_to(l, t + r - r * k, l + r - r * k, t, l + r, t);
    path.close();
    path.finish()
}

fn premultiplied_rgba((r, g, b, a): Rgba) -> PremultipliedColorU8 {
    let alpha = a as u32;
    let scale = |channel: u8| ((channel as u32 * alpha + 127) / 255) as u8;
    PremultipliedColorU8::from_rgba(scale(r), scale(g), scale(b), a)
        .expect("alpha bounds every premultiplied channel")
}

/// Premultiplied Porter-Duff Source-Over blend of `src` over `dst`.
fn blend_over(dst: PremultipliedColorU8, src: Rgba) -> PremultipliedColorU8 {
    let sa = src.3 as u32;
    if sa == 0 {
        return dst;
    }
    let inv = 255 - sa;
    let ch = |dc: u8, sc: u8| (((sc as u32 * sa) + (dc as u32 * inv) + 127) / 255).min(255) as u8;
    let a = (sa + (dst.alpha() as u32 * inv + 127) / 255).min(255) as u8;
    let r = ch(dst.red(), src.0).min(a);
    let g = ch(dst.green(), src.1).min(a);
    let b = ch(dst.blue(), src.2).min(a);
    PremultipliedColorU8::from_rgba(r, g, b, a).expect("clamped premultiplied channels")
}

fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let lerp = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (
        lerp(a.0, b.0),
        lerp(a.1, b.1),
        lerp(a.2, b.2),
        lerp(a.3, b.3),
    )
}

fn scale_alpha(color: Rgba, factor: f32) -> Rgba {
    let a = (color.3 as f32 * factor).round().clamp(0.0, 255.0) as u8;
    (color.0, color.1, color.2, a)
}

/// Soft reflected light on the dark material. Use panel coordinates so the
/// highlights stay in place as typing changes the number of visible rows.
/// Native blur supplies most of the colour on capable compositors.
fn paint_reflection(
    pixmap: &mut PixmapMut<'_>,
    ox: u32,
    oy: u32,
    width: u32,
    height: u32,
    scale: f32,
    blur: bool,
) {
    let stride = pixmap.width() as usize;
    let pixels = pixmap.data_mut().as_chunks_mut::<4>().0;
    let inset = (8.0 * scale).ceil() as u32;
    let spans = width.saturating_sub(2 * inset) / 16;
    if spans == 0 {
        return;
    }
    let left_edge = (width - spans * 16) / 2;
    let right_edge = left_edge + spans * 16;
    let strength = if blur { 0.32 } else { 1.0 };
    let inv = 1.0 / scale;
    for y in inset..height.saturating_sub(inset) {
        // The inset excludes both the curved rim and the inner shadow, so
        // the header or body beneath this scanline is a single solid colour.
        let start = (oy + y) as usize * stride + (ox + left_edge) as usize;
        let line = &mut pixels[start..start + spans as usize * 16];
        let [r, g, b, a] = line[0];
        let base = [r, g, b].map(u16::from);
        let py = y as f32 * inv;
        let edge = ((y.min(height - y) - inset) as f32 * inv / 30.0).min(1.0);
        let sample = |x: u32| {
            let px = x as f32 * inv;
            let fade = ((x - left_edge).min(right_edge - x) as f32 * inv / 40.0).min(1.0);
            let glow = |dx: f32, dy: f32| {
                let d = (1.0 - dx * dx - dy * dy).max(0.0);
                d * d * d * edge * fade * strength
            };
            let lilac = glow((px + 1.85 * py - 448.0) / 196.0, (py - 124.0) / 155.0);
            let blue = glow((px - 316.0) / 280.0, (py - 136.0) / 225.0)
                + glow((px - 94.0) / 136.0, (py - 235.0) / 135.0);
            let add =
                |channel: u8, light: f32| channel.saturating_add(light.round() as u8).min(a) as u16;
            [
                add(r, 64.0 * lilac + 2.0 * blue),
                add(g, 64.0 * lilac + 5.0 * blue),
                add(b, 92.0 * lilac + 49.0 * blue),
            ]
        };
        // Interpolate 16 pixels at a time with the original alpha. No
        // wallpaper read, second surface or retained full-frame cache.
        let mut left = base;
        for (i, span) in line.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            let right = sample(left_edge + 16 * (i as u32 + 1));
            if left != base || right != base {
                for (j, pixel) in span.iter_mut().enumerate() {
                    let t = j as u16;
                    let mix = |c: usize| ((left[c] * (16 - t) + right[c] * t + 8) >> 4) as u8;
                    *pixel = [mix(0), mix(1), mix(2), a];
                }
            }
            left = right;
        }
    }
}

/// Composite the fill and rim over the local colour at each pixel, including
/// the curved tips. Sampling the middle would flatten the reflection beneath it.
#[allow(clippy::too_many_arguments)]
fn paint_glass_pill(
    pixmap: &mut PixmapMut<'_>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: f32,
    border_w: f32,
    fill: Rgba,
    border: Rgba,
) {
    let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
    if let Some(path) = rounded_rect(x, y, w, h, radius) {
        pixmap.fill_path(
            &path,
            &solid_rgba(fill, true),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if border.3 > 0 {
        let bw = border_w.max(1.0);
        let inset = bw * 0.5;
        if let Some(path) = rounded_rect(x + inset, y + inset, w - bw, h - bw, radius - inset) {
            let stroke = Stroke {
                width: bw,
                ..Stroke::default()
            };
            pixmap.stroke_path(
                &path,
                &solid_rgba(border, true),
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

/// Blend a solid horizontal hairline directly over the panel pixels.
fn blend_horizontal_band(
    pixmap: &mut PixmapMut<'_>,
    x0: u32,
    x1: u32,
    y: u32,
    rows: u32,
    color: Rgba,
) {
    let width = pixmap.width();
    let height = pixmap.height();
    let x0 = x0.min(width);
    let x1 = x1.min(width);
    if x0 >= x1 || color.3 == 0 {
        return;
    }
    let pixels = pixmap.pixels_mut();
    for row in y..y.saturating_add(rows).min(height) {
        let start = (row * width + x0) as usize;
        let end = (row * width + x1) as usize;
        for px in &mut pixels[start..end] {
            *px = blend_over(*px, color);
        }
    }
}

/// Analytical rounded-glass panel fill with:
/// - optional soft Gaussian-like ambient outer shadow inside transparent margins
/// - directional white rim lighting (brightest along the top edge and upper arcs)
/// - 1 px crisp inner specular highlight + smooth quadratic inner shadow for depth
/// - 256-level SDF anti-aliased corners — all without allocating any paths.
#[allow(clippy::too_many_arguments)]
fn paint_panel(
    pixmap: &mut PixmapMut<'_>,
    ox: u32,
    oy: u32,
    panel_w: u32,
    panel_h: u32,
    header_px: u32,
    border_px: u32,
    radius: f32,
    scale: f32,
    palette: Palette,
) {
    let total_w = pixmap.width();
    let total_h = pixmap.height();
    if panel_w == 0 || panel_h == 0 || ox >= total_w || oy >= total_h {
        return;
    }
    let panel_w = panel_w.min(total_w - ox);
    let panel_h = panel_h.min(total_h - oy);
    let has_shadow = ox > 0 || oy > 0 || ox + panel_w < total_w || oy + panel_h < total_h;
    let bw = border_px.max(1);
    let bw_f = bw as f32;
    let iw = 1u32;
    let iw_f = iw as f32;
    let is_f = (4.5 * scale).round().max(3.0);
    let is_px = is_f as u32;
    let radius = radius.min(panel_w as f32 * 0.5).min(panel_h as f32 * 0.5);
    let side = (radius.ceil() as u32 + bw + iw + is_px + 1)
        .min(panel_w / 2)
        .min(panel_h / 2);

    let pixels = pixmap.pixels_mut();
    let stride = total_w as usize;
    let header_base = premultiplied_rgba(palette.header_bg);
    let body_base = premultiplied_rgba(palette.bg);
    let ox_u = ox as usize;
    let pw_u = panel_w as usize;

    let shadow_y_off = 3.5 * scale;
    let sigma = 6.2 * scale;
    let inv_2sig2 = 0.5 / (sigma * sigma);
    let fade_w = (5.0 * scale).max(2.0);
    let panel_l = ox as f32;
    let panel_t = oy as f32;
    let panel_r = (ox + panel_w) as f32;
    let panel_b = (oy + panel_h) as f32;
    let shadow_cx = (panel_l + panel_r) * 0.5;
    let shadow_cy = (panel_t + panel_b) * 0.5 + shadow_y_off;
    let half_w = (panel_w as f32) * 0.5 - radius;
    let half_h = (panel_h as f32) * 0.5 - radius;
    let shadow_at = |x: u32, y: u32| -> PremultipliedColorU8 {
        let px = x as f32 + 0.5;
        let py = y as f32 + 0.5;
        let qx = (px - shadow_cx).abs() - half_w;
        let qy = (py - shadow_cy).abs() - half_h;
        let dx = qx.max(0.0);
        let dy = qy.max(0.0);
        let sd = (dx * dx + dy * dy).sqrt() + qx.max(qy).min(0.0) - radius;
        let d = sd.max(0.0);
        let g = (-d * d * inv_2sig2).exp();
        let margin_dist = px.min(total_w as f32 - px).min(py).min(total_h as f32 - py);
        let t = (margin_dist / fade_w).clamp(0.0, 1.0);
        let a = g * t * t * (3.0 - 2.0 * t);
        if a <= 0.002 {
            PremultipliedColorU8::TRANSPARENT
        } else {
            premultiplied_rgba(scale_alpha(palette.outer_shadow, a))
        }
    };

    // 1. Optional soft ambient outer shadow rendered only around the panel
    // margins (guaranteed alpha == 0 along the buffer perimeter).
    if has_shadow {
        // Distance to a straight edge is constant along that edge. Only
        // evaluate the exponential at the corners and on one side scanline.
        let flat_x = ox + radius.ceil() as u32;
        let end_x = ox + panel_w - radius.ceil() as u32;
        let flat_y = oy + (radius + shadow_y_off).ceil() as u32;
        let end_y = oy + panel_h - radius.ceil() as u32;
        let right = (ox + panel_w) as usize;
        for y in 0..total_h {
            let row = y as usize * stride;
            if y > flat_y && y < end_y {
                let src = flat_y as usize * stride;
                pixels.copy_within(src..src + ox_u, row);
                pixels.copy_within(src + right..src + stride, row + right);
                continue;
            }
            let outside = y < oy || y >= oy + panel_h;
            if outside {
                fill_band(
                    &mut pixels[row + flat_x as usize..row + end_x as usize],
                    shadow_at(flat_x, y),
                );
            }
            for x in 0..if outside { flat_x } else { ox } {
                pixels[row + x as usize] = shadow_at(x, y);
            }
            for x in (if outside { end_x } else { ox + panel_w })..total_w {
                pixels[row + x as usize] = shadow_at(x, y);
            }
        }
    }

    // 2. Bulk interior fills for header and body bands.
    let header_end = header_px.min(panel_h);
    for y in 0..header_end {
        let start = (oy + y) as usize * stride + ox_u;
        fill_band(&mut pixels[start..start + pw_u], header_base);
    }
    for y in header_end..panel_h {
        let start = (oy + y) as usize * stride + ox_u;
        fill_band(&mut pixels[start..start + pw_u], body_base);
    }

    // Helper for directional white rim lighting and quadratic inner shadow.
    let side_border_color = |y: u32| -> Rgba {
        let t = (y as f32 / panel_h.max(1) as f32).clamp(0.0, 1.0);
        lerp_rgba(palette.border_side_top, palette.border_side_bot, t)
    };
    let inner_shadow_factor = |edge: f32| -> f32 {
        let start = bw_f + iw_f;
        let t = ((edge - start) / is_f).clamp(0.0, 1.0);
        let s = 1.0 - t;
        s * s
    };

    // 3. Straight top & bottom edges (outer rim + 1px highlight/bevel + soft inner shadow).
    if side < panel_w.saturating_sub(side) {
        let x0 = ox_u + side as usize;
        let x1 = ox_u + (panel_w - side) as usize;
        let top_outer = blend_over(header_base, palette.border_top);
        let top_inner = blend_over(header_base, palette.inner_highlight);
        let bot_outer = blend_over(body_base, palette.border_bottom);
        let bot_inner = blend_over(body_base, palette.inner_edge);
        for dy in 0..bw.min(panel_h) {
            let ty = (oy + dy) as usize * stride;
            let by = (oy + panel_h - 1 - dy) as usize * stride;
            fill_band(&mut pixels[ty + x0..ty + x1], top_outer);
            fill_band(&mut pixels[by + x0..by + x1], bot_outer);
        }
        for dy in bw..(bw + iw).min(panel_h) {
            let ty = (oy + dy) as usize * stride;
            let by = (oy + panel_h - 1 - dy) as usize * stride;
            fill_band(&mut pixels[ty + x0..ty + x1], top_inner);
            fill_band(&mut pixels[by + x0..by + x1], bot_inner);
        }
        for dy in (bw + iw)..(bw + iw + is_px).min(panel_h / 2) {
            let factor = inner_shadow_factor(dy as f32 + 0.5);
            if factor <= 0.01 {
                continue;
            }
            let shadow_c = scale_alpha(palette.inner_shadow, factor);
            let ty = (oy + dy) as usize * stride;
            let by = (oy + panel_h - 1 - dy) as usize * stride;
            fill_band(
                &mut pixels[ty + x0..ty + x1],
                blend_over(header_base, shadow_c),
            );
            fill_band(
                &mut pixels[by + x0..by + x1],
                blend_over(body_base, scale_alpha(shadow_c, 0.75)),
            );
        }
    }

    // 4. Straight left & right edges with gentle vertical rim taper + inner shadow.
    for y in side..panel_h.saturating_sub(side) {
        let row = (oy + y) as usize * stride + ox_u;
        let base_pm = if y < header_px {
            header_base
        } else {
            body_base
        };
        let outer = blend_over(base_pm, side_border_color(y));
        let inner = blend_over(base_pm, palette.inner_edge);
        for dx in 0..bw.min(panel_w) as usize {
            pixels[row + dx] = outer;
            pixels[row + pw_u - 1 - dx] = outer;
        }
        for dx in bw as usize..(bw + iw).min(panel_w) as usize {
            pixels[row + dx] = inner;
            pixels[row + pw_u - 1 - dx] = inner;
        }
        for dx in (bw + iw)..(bw + iw + is_px).min(panel_w / 2) {
            let factor = inner_shadow_factor(dx as f32 + 0.5) * 0.70;
            if factor <= 0.01 {
                continue;
            }
            let px = blend_over(base_pm, scale_alpha(palette.inner_shadow, factor));
            pixels[row + dx as usize] = px;
            pixels[row + pw_u - 1 - dx as usize] = px;
        }
    }

    // 5. Smooth 256-level SDF anti-aliased corners: directional white rim,
    // top catchlight tapering to side bevel, quadratic inner shadow and smooth
    // blending directly over the ambient outer shadow behind each corner.
    let corner_pixel = |x: u32,
                        y: u32,
                        abs_x: u32,
                        abs_y: u32,
                        base: Rgba,
                        base_pm: PremultipliedColorU8,
                        is_top: bool|
     -> PremultipliedColorU8 {
        let dx = (radius - (x as f32 + 0.5)).max(0.0);
        let dy = (radius - (y as f32 + 0.5)).max(0.0);
        let edge = radius - (dx * dx + dy * dy).sqrt();
        let bg_behind = if has_shadow && edge < 0.5 {
            shadow_at(abs_x, abs_y)
        } else {
            PremultipliedColorU8::TRANSPARENT
        };
        if edge >= bw_f + iw_f + is_f + 0.5 {
            return base_pm;
        }
        let cov = (edge + 0.5).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return bg_behind;
        }
        let mut out = if cov >= 1.0 {
            base_pm
        } else if has_shadow {
            blend_over(bg_behind, scale_alpha(base, cov))
        } else {
            premultiplied_rgba(scale_alpha(base, cov))
        };
        let top_weight = if dx + dy > 0.0 {
            let t = (dy / (dx + dy)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        } else {
            1.0
        };
        let border_cov = ((edge + 0.5).min(bw_f) - (edge - 0.5).max(0.0)).clamp(0.0, 1.0);
        if border_cov > 0.0 {
            let rim = if is_top {
                lerp_rgba(palette.border_side_top, palette.border_top, top_weight)
            } else {
                lerp_rgba(palette.border_side_bot, palette.border_bottom, top_weight)
            };
            out = blend_over(out, scale_alpha(rim, border_cov));
        }
        let inner_cov = ((edge + 0.5).min(bw_f + iw_f) - (edge - 0.5).max(bw_f)).clamp(0.0, 1.0);
        if inner_cov > 0.0 {
            let inner_color = if is_top {
                lerp_rgba(palette.inner_edge, palette.inner_highlight, top_weight)
            } else {
                palette.inner_edge
            };
            out = blend_over(out, scale_alpha(inner_color, inner_cov));
        }
        if edge > bw_f + iw_f {
            let shadow_scale = if is_top {
                0.70 + 0.30 * top_weight
            } else {
                0.70 + 0.05 * top_weight
            };
            let sf = inner_shadow_factor(edge) * shadow_scale;
            if sf > 0.01 {
                out = blend_over(out, scale_alpha(palette.inner_shadow, sf));
            }
        }
        out
    };

    for y in 0..side {
        let (top_base, top_pm) = if y < header_px {
            (palette.header_bg, header_base)
        } else {
            (palette.bg, body_base)
        };
        let bot_local_y = panel_h - 1 - y;
        let (bot_base, bot_pm) = if bot_local_y < header_px {
            (palette.header_bg, header_base)
        } else {
            (palette.bg, body_base)
        };
        let top_abs_y = oy + y;
        let bot_abs_y = oy + bot_local_y;
        let top_row = top_abs_y as usize * stride + ox_u;
        let bot_row = bot_abs_y as usize * stride + ox_u;
        for x in 0..side {
            let tl = corner_pixel(x, y, ox + x, top_abs_y, top_base, top_pm, true);
            let tr = corner_pixel(
                x,
                y,
                ox + panel_w - 1 - x,
                top_abs_y,
                top_base,
                top_pm,
                true,
            );
            let bl = corner_pixel(x, y, ox + x, bot_abs_y, bot_base, bot_pm, false);
            let br = corner_pixel(
                x,
                y,
                ox + panel_w - 1 - x,
                bot_abs_y,
                bot_base,
                bot_pm,
                false,
            );
            pixels[top_row + x as usize] = tl;
            pixels[top_row + pw_u - 1 - x as usize] = tr;
            pixels[bot_row + x as usize] = bl;
            pixels[bot_row + pw_u - 1 - x as usize] = br;
        }
    }
}

fn fill_band(pixels: &mut [PremultipliedColorU8], color: PremultipliedColorU8) {
    if pixels.is_empty() {
        return;
    }
    // Use bulk copies for large solid regions even in size-optimized builds.
    let mut filled = pixels.len().min(64);
    pixels[..filled].fill(color);
    while filled < pixels.len() {
        let count = filled.min(pixels.len() - filled);
        let (src, dst) = pixels.split_at_mut(filled);
        dst[..count].copy_from_slice(&src[..count]);
        filled += count;
    }
}

fn blit_icon(pixmap: &mut PixmapMut<'_>, icon: &icons::Icon, x: i32, y: i32) {
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let data = pixmap.data_mut();
    for row in 0..icon.height as i32 {
        let py = y + row;
        if py < 0 || py >= height {
            continue;
        }
        for col in 0..icon.width as i32 {
            let px = x + col;
            if px < 0 || px >= width {
                continue;
            }
            let source_index = ((row as u32 * icon.width + col as u32) * 4) as usize;
            let alpha = icon.pixels[source_index + 3] as u32;
            if alpha == 0 {
                continue;
            }
            let target_index = ((py as u32 * width as u32 + px as u32) * 4) as usize;
            if alpha == 255 {
                data[target_index..target_index + 4]
                    .copy_from_slice(&icon.pixels[source_index..source_index + 4]);
                continue;
            }
            let inverse = 255 - alpha;
            for channel in 0..4 {
                data[target_index + channel] = (icon.pixels[source_index + channel] as u32
                    + (data[target_index + channel] as u32 * inverse + 127) / 255)
                    .min(255) as u8;
            }
        }
    }
}

fn draw_fallback_icon(pixmap: &mut PixmapMut<'_>, x: i32, y: i32, size: f32, palette: Palette) {
    let px = x.max(0) as u32;
    let py = y.max(0) as u32;
    let side = size.round().max(1.0) as u32;
    paint_glass_pill(
        pixmap,
        px,
        py,
        side,
        side,
        size * 0.22,
        1.0,
        palette.icon_fallback,
        (0, 0, 0, 0),
    );
    let inner = Rect::from_xywh(
        x as f32 + size * 0.25,
        y as f32 + size * 0.30,
        size * 0.50,
        size * 0.40,
    );
    if let Some(rect) = inner {
        let stroke = Stroke {
            width: (size * 0.08).max(1.0),
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let path = PathBuilder::from_rect(rect);
        pixmap.stroke_path(
            &path,
            &solid_rgba(palette.icon_glyph, true),
            &stroke,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilt::catalog::App;
    use std::{fs, path::Path};

    const TEST_FONT: &[u8] = include_bytes!("../../tests/fixtures/ui-test.ttf");
    const LATIN_FONT: &[u8] = include_bytes!("../../tests/fixtures/ui-latin.ttf");
    const BLANK_FONT: &[u8] = include_bytes!("../../tests/fixtures/ui-blank.ttf");

    #[test]
    fn band_fill_covers_partial_blocks() {
        let header = premultiplied_rgba(DARK_OPAQUE.header_bg);
        let bg = premultiplied_rgba(DARK_OPAQUE.bg);
        for count in [0, 1, 63, 64, 65, 127, 128, 129, 12345] {
            let mut pixels = vec![bg; count];
            fill_band(&mut pixels, header);
            assert!(pixels.iter().all(|&p| p == header));
        }
    }

    fn fixture_renderer() -> Renderer {
        Renderer::from_font_bytes(TEST_FONT.to_vec()).expect("visible fixture font")
    }

    fn fixture_index() -> Index {
        Index::new(
            [
                "Editor",
                "Terminal",
                "Files",
                "Weather",
                "Calculator",
                "Settings",
                "Café",
                "Music",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| App {
                id: format!("test-{i}.desktop").into(),
                name: name.into(),
                icon: None,
            })
            .collect(),
        )
    }

    fn render_case(scale: f32, query: &str, rows: usize, selected: usize, failed: bool) -> Pixmap {
        render_case_theme(scale, query, rows, selected, failed, false)
    }

    fn render_case_theme(
        scale: f32,
        query: &str,
        rows: usize,
        selected: usize,
        failed: bool,
        light: bool,
    ) -> Pixmap {
        let index = fixture_index();
        let hits = if failed {
            [None; lilt::search::MAX_RESULTS]
        } else {
            index.top(query, rows)
        };
        let height = super::super::layout_height(&hits);
        let mut pixmap = Pixmap::new(
            (WIDTH as f32 * scale).round() as u32,
            (height as f32 * scale).round() as u32,
        )
        .unwrap();
        let mut renderer = fixture_renderer();
        let (sender, _receiver) = calloop::channel::channel();
        let mut icons = icons::Cache::new(sender);
        let message = if failed {
            "Could not launch that application. Try again."
        } else if hits[0].is_none() {
            "No matching applications"
        } else {
            ""
        };
        let frame = Frame {
            width: WIDTH,
            height,
            scale,
            shadow: ShadowMargins::ZERO,
            hits: &hits,
            index: &index,
            query,
            query_selected: false,
            caret_visible: true,
            selected,
            message,
            light,
            blur: false,
        };
        renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
        pixmap
    }

    fn color_in(pixmap: &Pixmap, region: (u32, u32, u32, u32), color: Rgb) -> usize {
        let expected = premultiplied_rgba((color.0, color.1, color.2, 255));
        let (x0, y0, x1, y1) = region;
        let mut count = 0;
        for y in y0..y1.min(pixmap.height()) {
            for x in x0..x1.min(pixmap.width()) {
                if pixmap.pixel(x, y).unwrap() == expected {
                    count += 1;
                }
            }
        }
        count
    }

    fn bright_in(pixmap: &Pixmap, region: (u32, u32, u32, u32)) -> usize {
        let (x0, y0, x1, y1) = region;
        let mut count = 0;
        for y in y0..y1.min(pixmap.height()) {
            for x in x0..x1.min(pixmap.width()) {
                let pixel = pixmap.pixel(x, y).unwrap();
                if pixel.red() >= 235 && pixel.green() >= 234 && pixel.blue() >= 240 {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn placeholder_query_escape_and_app_names_render_visible_text() {
        let placeholder = render_case(1.0, "", 7, 0, false);
        assert!(
            color_in(&placeholder, (54, 10, 220, 32), DARK_OPAQUE.dim) > 30,
            "placeholder glyphs were blank"
        );
        assert_eq!(
            bright_in(&placeholder, (38, 10, 220, 30)),
            0,
            "placeholder should use the dim text color"
        );
        assert!(
            color_in(&placeholder, (416, 12, 448, 32), DARK_OPAQUE.esc) > 5,
            "Esc keycap and glyphs were blank"
        );

        let query = render_case(1.0, "Editor", 7, 0, false);
        assert!(
            bright_in(&query, (38, 10, 150, 30)) > 20,
            "query glyphs were blank"
        );

        for rows in 6..=8 {
            let frame = render_case(1.0, "", rows, 2, false);
            let mut checked = 0;
            for row in 0..rows {
                let y = HEADER + 1 + LIST_PAD + row as u32 * ROW;
                let text = if row == 2 {
                    DARK_OPAQUE.text
                } else {
                    DARK_OPAQUE.row_text
                };
                let ink = color_in(&frame, (72, y + 8, 420, y + 26), text);
                assert!(ink > 12, "application name in row {row} was blank");
                checked += 1;
            }
            assert_eq!(checked, rows);
        }
    }

    #[test]
    fn caret_is_drawn_only_when_visible() {
        let index = fixture_index();
        let hits = index.top("Editor", 7);
        let height = super::super::layout_height(&hits);
        let render = |query: &str, caret_visible: bool, query_selected: bool| {
            let mut pixmap = Pixmap::new(WIDTH, height).unwrap();
            let mut renderer = fixture_renderer();
            let (sender, _receiver) = calloop::channel::channel();
            let mut icons = icons::Cache::new(sender);
            let frame = Frame {
                width: WIDTH,
                height,
                scale: 1.0,
                shadow: ShadowMargins::ZERO,
                hits: &hits,
                index: &index,
                query,
                query_selected,
                caret_visible,
                selected: 0,
                message: "",
                light: false,
                blur: false,
            };
            renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
            pixmap
        };
        let mark = |frame: &Pixmap| color_in(frame, (44, 10, 53, 34), DARK_OPAQUE.accent);
        assert_eq!(mark(&render("", true, false)), 17);
        assert_eq!(mark(&render("", false, false)), 0);
        let visible = render("Editor", true, false);
        let hidden = render("Editor", false, false);
        assert_eq!(mark(&visible), 0);
        assert_eq!(
            render("Editor", true, true).data(),
            render("Editor", false, true).data()
        );
        assert!(
            bright_in(&visible, (90, 10, 140, 30)) > bright_in(&hidden, (90, 10, 140, 30)),
            "caret produced no extra text pixels"
        );
    }

    #[test]
    fn golden_snapshots_cover_layout_selection_empty_and_error_states() {
        let cases = [
            ("rows6", 6, "", 2, false, false),
            ("rows7-selected", 7, "", 4, false, false),
            ("rows8", 8, "", 7, false, false),
            ("empty-results", 7, "zzzz", 0, false, false),
            ("launch-error", 7, "editor", 0, true, false),
            ("rows7-selected-light", 7, "", 4, false, true),
        ];
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render");
        if std::env::var_os("LILT_UPDATE_GOLDENS").is_some() {
            fs::create_dir_all(&directory).unwrap();
        }
        for (name, rows, query, selected, failed, light) in cases {
            let rendered = render_case_theme(1.0, query, rows, selected, failed, light);
            let path = directory.join(format!("{name}.png"));
            if std::env::var_os("LILT_UPDATE_GOLDENS").is_some() {
                fs::write(&path, rendered.encode_png().unwrap()).unwrap();
            }
            let encoded = fs::read(&path)
                .unwrap_or_else(|error| panic!("missing golden {}: {error}", path.display()));
            let golden = Pixmap::decode_png(&encoded).expect("valid golden PNG");
            assert_eq!(
                (rendered.width(), rendered.height()),
                (golden.width(), golden.height()),
                "{name} dimensions changed"
            );
            assert_eq!(rendered.data(), golden.data(), "{name} pixels changed");
        }
    }

    fn pixel_close(actual: PremultipliedColorU8, expected: PremultipliedColorU8) -> bool {
        actual.red().abs_diff(expected.red()) <= 1
            && actual.green().abs_diff(expected.green()) <= 1
            && actual.blue().abs_diff(expected.blue()) <= 1
            && actual.alpha().abs_diff(expected.alpha()) <= 1
    }

    #[test]
    fn light_theme_applies_the_light_palette_without_changing_geometry() {
        let dark = render_case(1.0, "", 7, 2, false);
        let light = render_case_theme(1.0, "", 7, 2, false, true);
        assert_eq!(
            (dark.width(), dark.height()),
            (light.width(), light.height()),
            "light theme changed panel geometry"
        );
        let dark_bg = premultiplied_rgba(DARK_OPAQUE.bg);
        let light_bg = premultiplied_rgba(LIGHT_OPAQUE.bg);
        assert_eq!(dark.pixel(230, 285), Some(dark_bg));
        assert_eq!(light.pixel(230, 285), Some(light_bg));
        assert_eq!(
            dark.pixel(96, 41),
            Some(premultiplied_rgba(DARK_OPAQUE.header_bg))
        );
        assert_eq!(
            light.pixel(96, 41),
            Some(premultiplied_rgba(LIGHT_OPAQUE.header_bg))
        );
        let row_y = HEADER + 1 + LIST_PAD + 2 * ROW;
        assert!(pixel_close(
            dark.pixel(200, row_y + 4).unwrap(),
            blend_over(
                render_case(1.0, "", 7, 0, false)
                    .pixel(200, row_y + 4)
                    .unwrap(),
                DARK_OPAQUE.selected_row
            ),
        ));
        assert!(pixel_close(
            light.pixel(200, row_y + 4).unwrap(),
            blend_over(light_bg, LIGHT_OPAQUE.selected_row),
        ));
        let count_color = |pixmap: &Pixmap, color: Rgb| {
            let target = premultiplied_rgba((color.0, color.1, color.2, 255));
            pixmap
                .pixels()
                .iter()
                .filter(|&&pixel| pixel == target)
                .count()
        };
        assert!(count_color(&dark, DARK_OPAQUE.indicator) > 0);
        assert!(count_color(&light, LIGHT_OPAQUE.indicator) > 0);
        assert!(count_color(&light, LIGHT_OPAQUE.row_text) > 0);
        let light_bg_count = light.pixels().iter().filter(|&&p| p == light_bg).count();
        assert!(
            light_bg_count > 10_000,
            "light body background was not filled"
        );
    }

    #[test]
    fn reflection_survives_selection_without_changing_surface_opacity() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let selected = render_case(scale, "", 7, 2, false);
            let plain = render_case(scale, "", 7, 0, false);
            let y = (130.0 * scale) as u32;
            let sample = |p: &Pixmap, x: f32| p.pixel((x * scale) as u32, y).unwrap();
            let highlight = sample(&plain, 215.0);
            let shade = sample(&plain, 390.0);
            assert_eq!(highlight.alpha(), DARK_OPAQUE.bg.3);
            assert_eq!(shade.alpha(), DARK_OPAQUE.bg.3);
            assert!(highlight.blue() > shade.blue() + 40);
            for x in [215.0, 390.0] {
                let expected = blend_over(sample(&plain, x), DARK_OPAQUE.selected_row);
                assert!(pixel_close(sample(&selected, x), expected));
            }
        }
    }

    #[test]
    fn glass_surface_borders_inner_highlight_and_smooth_corners() {
        let frame = render_case(1.0, "", 7, 2, false);
        assert_eq!(frame.pixel(0, 0), Some(PremultipliedColorU8::TRANSPARENT));
        assert_eq!(
            frame.pixel(WIDTH - 1, frame.height() - 1),
            Some(PremultipliedColorU8::TRANSPARENT)
        );
        let body = premultiplied_rgba(DARK_OPAQUE.bg);
        let interior = frame.pixel(230, 285).unwrap();
        assert_eq!(interior, body);
        assert!(
            interior.alpha() >= 240 && interior.alpha() < 255,
            "opaque fallback alpha should be nearly opaque, got {}",
            interior.alpha()
        );

        let top_border = frame.pixel(230, 0).unwrap();
        let bottom_border = frame.pixel(230, frame.height() - 1).unwrap();
        let top_inner = frame.pixel(230, 1).unwrap();
        let side_inner = frame.pixel(1, 140).unwrap();
        let inner_shadow_px = frame.pixel(230, 2).unwrap();
        let header_base = premultiplied_rgba(DARK_OPAQUE.header_bg);
        // Directional rim lighting is brightest on top, softer on bottom.
        assert!(top_border.blue() > bottom_border.blue());
        assert!(top_border.blue() > top_inner.blue());
        assert!(top_inner.blue() > side_inner.blue());
        // Delicate inner shadow subtly darkens pixels right beneath top rim.
        assert!(inner_shadow_px.blue() < header_base.blue());

        // Check corner anti-aliasing produces smooth intermediate alpha levels.
        let mut alphas = std::collections::HashSet::new();
        for y in 0..16 {
            for x in 0..16 {
                alphas.insert(frame.pixel(x, y).unwrap().alpha());
            }
        }
        assert!(
            alphas.len() >= 10,
            "corner anti-aliasing should produce smooth coverage levels, got {}",
            alphas.len()
        );
    }

    #[test]
    fn blur_mode_is_translucent_and_ambient_shadow_fades_cleanly() {
        let index = fixture_index();
        let hits = index.top("", 7);
        let height = super::super::layout_height(&hits);
        let shadow = ShadowMargins::AMBIENT;
        let total_w = WIDTH + shadow.left + shadow.right;
        let total_h = height + shadow.top + shadow.bottom;
        let render = |blur: bool| {
            let mut pixmap = Pixmap::new(total_w, total_h).unwrap();
            let mut renderer = fixture_renderer();
            let (sender, _receiver) = calloop::channel::channel();
            let mut icons = icons::Cache::new(sender);
            let frame = Frame {
                width: WIDTH,
                height,
                scale: 1.0,
                shadow,
                hits: &hits,
                index: &index,
                query: "",
                query_selected: false,
                caret_visible: true,
                selected: 2,
                message: "",
                light: false,
                blur,
            };
            renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
            pixmap
        };
        let blurred = render(true);
        let opaque = render(false);
        let blur_body = blurred.pixel(shadow.left + 230, shadow.top + 280).unwrap();
        let opaque_body = opaque.pixel(shadow.left + 230, shadow.top + 280).unwrap();
        assert_eq!(blur_body.alpha(), DARK_BLUR.bg.3);
        assert_eq!(opaque_body.alpha(), DARK_OPAQUE.bg.3);
        assert!(opaque_body.alpha() > blur_body.alpha() + 30);

        // Even black-to-white terminal glyphs can change a fallback colour
        // by at most two levels per channel after compositor blending.
        for palette in [DARK_OPAQUE, LIGHT_OPAQUE] {
            assert!(255 - palette.bg.3 <= 2);
            assert!(255 - palette.header_bg.3 <= 2);
        }

        // Buffer perimeter must be completely transparent so shadows never clip.
        for x in 0..total_w {
            assert_eq!(blurred.pixel(x, 0).unwrap().alpha(), 0);
            assert_eq!(blurred.pixel(x, total_h - 1).unwrap().alpha(), 0);
        }
        for y in 0..total_h {
            assert_eq!(blurred.pixel(0, y).unwrap().alpha(), 0);
            assert_eq!(blurred.pixel(total_w - 1, y).unwrap().alpha(), 0);
        }
        // Soft ambient shadow is visible right below the panel and stronger
        // below than symmetrically above.
        let under = blurred
            .pixel(shadow.left + WIDTH / 2, shadow.top + height + 3)
            .unwrap()
            .alpha();
        let above = blurred
            .pixel(shadow.left + WIDTH / 2, shadow.top - 4)
            .unwrap()
            .alpha();
        assert!(under > 20, "ambient shadow under panel too faint: {under}");
        assert!(under > above, "shadow should favor bottom gravity");
    }

    #[test]
    fn fitting_does_not_rasterize_the_hidden_suffix() {
        let mut renderer = fixture_renderer();
        let (short, _) = renderer.fit_text("Editor", 15.0, 320.0);
        assert!(matches!(short, Cow::Borrowed("Editor")));
        let label = "é".repeat(1000) + "W";
        let (clipped, width) = renderer.fit_text(&label, 15.0, 80.0);
        assert!(clipped.ends_with('…') && width <= 80.0);
        assert!(
            !renderer
                .glyphs
                .contains_key(&('W', 15.0f32.to_bits(), UI_FONT_WEIGHT))
        );
    }

    fn render_frames(scale: f32, rows: usize, repeats: usize) {
        let index = fixture_index();
        let hits = index.top("", rows);
        let height = super::super::layout_height(&hits);
        let mut pixmap = Pixmap::new(
            (WIDTH as f32 * scale).round() as u32,
            (height as f32 * scale).round() as u32,
        )
        .unwrap();
        let mut renderer = fixture_renderer();
        let (sender, _receiver) = calloop::channel::channel();
        let mut icons = icons::Cache::new(sender);
        let mut frame = Frame {
            width: WIDTH,
            height,
            scale,
            shadow: ShadowMargins::ZERO,
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
            blur: false,
        };
        let unselected = render_case(scale, "", rows, usize::MAX, false);
        let mut times = Vec::with_capacity(repeats);
        for i in 0..=repeats {
            frame.selected = i % rows;
            let start = std::time::Instant::now();
            renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
            if i > 0 {
                times.push(start.elapsed().as_nanos());
            }
            let left = (14.0 * scale) as u32;
            let mut selected_indicators = 0;
            for j in 0..rows {
                let y = ((HEADER + 1 + LIST_PAD + j as u32 * ROW + ROW / 2) as f32 * scale) as u32;
                let base = unselected.pixel(left, y).unwrap();
                let expected = if j == frame.selected {
                    blend_over(base, DARK_OPAQUE.selected_row)
                } else {
                    base
                };
                let actual = pixmap.pixel(left, y).unwrap();
                assert!(
                    pixel_close(actual, expected),
                    "row {j} at scale {scale}: {actual:?} vs {expected:?}"
                );
                let row_pixels = pixmap
                    .pixels()
                    .chunks_exact(pixmap.width() as usize)
                    .nth(y as usize)
                    .unwrap();
                if j == frame.selected
                    && row_pixels.iter().any(|p| {
                        p.blue() > 210 && p.blue() as u16 > p.green() as u16 + 35 && p.red() > 170
                    })
                {
                    selected_indicators += 1;
                }
            }
            assert_eq!(selected_indicators, 1);
        }
        let w = pixmap.width() as usize;
        assert!(
            pixmap
                .pixels()
                .chunks_exact(w)
                .skip(((HEADER + 1) as f32 * scale) as usize)
                .any(|row| row[(72.0 * scale) as usize..]
                    .iter()
                    .any(|p| p.green() > 190))
        );
        if repeats >= 100 {
            times.sort_unstable();
            println!(
                "render rows={rows} scale={scale} frames={repeats} p50_ns={} p95_ns={}",
                times[repeats / 2 - 1],
                times[repeats * 95 / 100 - 1]
            );
        }
    }

    #[test]
    fn selection_and_labels_at_integer_and_fractional_scales() {
        for rows in 6..=8 {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                render_frames(scale, rows, 1);
            }
        }
    }

    #[test]
    #[ignore = "run explicitly with the release profile"]
    fn render_soak() {
        for scale in [1.0, 1.5, 2.0] {
            render_frames(scale, 7, 500);
        }
    }

    #[test]
    fn renderer_accepts_visible_fonts_and_rejects_blank_or_corrupt_fonts() {
        let renderer = fixture_renderer();
        assert!(font_draws(&renderer.font));
        let blank = Renderer::from_font_bytes(BLANK_FONT.to_vec())
            .err()
            .expect("blank glyph outlines must be rejected");
        assert!(blank.contains("no visible glyph outlines"), "{blank}");
        assert!(font_draws_test(BLANK_FONT, false));
        assert!(Renderer::from_font_bytes(b"not a font".to_vec()).is_err());
        assert!(Renderer::from_font_bytes(Vec::new()).is_err());
    }

    fn font_draws_test(data: &[u8], expected: bool) -> bool {
        font_draws(data) == expected
    }

    #[test]
    fn oversized_and_corrupt_font_files_are_rejected_without_reading_them_all() {
        let root = std::env::temp_dir().join(format!("lilt-font-limit-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let large = root.join("large.ttf");
        fs::File::create(&large)
            .unwrap()
            .set_len(MAX_FONT_BYTES as u64 + 1)
            .unwrap();
        let error = Renderer::from_font_file(&large)
            .err()
            .expect("oversized font rejected");
        assert!(error.contains("exceeds"), "{error}");
        let corrupt = root.join("corrupt.ttf");
        fs::write(&corrupt, b"\x00\x01\x02definitely not a font").unwrap();
        assert!(Renderer::from_font_file(&corrupt).is_err());
        let empty = root.join("empty.ttf");
        fs::write(&empty, b"").unwrap();
        assert!(Renderer::from_font_file(&empty).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn user_owned_or_writable_fonts_use_bounded_copy_while_immutable_system_fonts_can_map() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("lilt-font-map-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("fixture.ttf");
        fs::write(&path, TEST_FONT).unwrap();
        let expected_mapped = map_eligible_limit(&fs::metadata(&path).unwrap(), MAX_FONT_BYTES);
        let renderer = Renderer::from_font_file(&path).expect("visible fixture font");
        assert_eq!(
            matches!(renderer.font, FontData::Mapped(_)),
            expected_mapped,
            "only immutable root-owned system fonts may be mapped"
        );
        assert!(font_draws(&renderer.font));

        let writable = root.join("writable.ttf");
        fs::write(&writable, TEST_FONT).unwrap();
        fs::set_permissions(&writable, fs::Permissions::from_mode(0o666)).unwrap();
        let renderer = Renderer::from_font_file(&writable).expect("visible writable font");
        assert!(matches!(renderer.font, FontData::Owned(_)));
        assert!(font_draws(&renderer.font));

        let max = MAX_FONT_BYTES as u64;
        assert!(map_eligible_parts_limited(0, 0o644, 1024, true, max));
        assert!(map_eligible_parts_limited(0, 0o444, 1024, true, max));
        assert!(!map_eligible_parts_limited(0, 0o664, 1024, true, max));
        assert!(!map_eligible_parts_limited(0, 0o646, 1024, true, max));
        assert!(!map_eligible_parts_limited(1000, 0o644, 1024, true, max));
        assert!(!map_eligible_parts_limited(0, 0o644, 0, true, max));
        assert!(!map_eligible_parts_limited(
            0,
            0o644,
            MAX_FONT_BYTES as u64 + 1,
            true,
            max
        ));
        assert!(!map_eligible_parts_limited(0, 0o644, 1024, false, max));
        assert!(map_eligible_parts_limited(
            0,
            0o644,
            MAX_FALLBACK_FONT_BYTES as u64,
            true,
            MAX_FALLBACK_FONT_BYTES as u64,
        ));
        assert!(!map_eligible_parts_limited(
            0,
            0o644,
            MAX_FALLBACK_FONT_BYTES as u64 + 1,
            true,
            MAX_FALLBACK_FONT_BYTES as u64,
        ));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn read_only_mapping_exposes_the_exact_file_bytes() {
        let root = std::env::temp_dir().join(format!("lilt-font-mmap-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("fixture.ttf");
        fs::write(&path, TEST_FONT).unwrap();
        let file = fs::File::open(&path).unwrap();
        let map = map_read_only(&file, TEST_FONT.len()).expect("map fixture font");
        assert_eq!(&*map, TEST_FONT);
        drop(map);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_icon_helper_keeps_neutral_fallback_pixels() {
        let index = Index::new(vec![App {
            id: "missing.desktop".into(),
            name: "Missing icon".into(),
            icon: Some("lilt-test-no-such-icon-xyz".into()),
        }]);
        let hits = index.top("", 7);
        let height = super::super::layout_height(&hits);
        let mut pixmap = Pixmap::new(WIDTH, height).unwrap();
        let mut renderer = fixture_renderer();
        let (sender, _receiver) = calloop::channel::channel();
        let mut icons = icons::Cache::new(sender);
        let frame = Frame {
            width: WIDTH,
            height,
            scale: 1.0,
            shadow: ShadowMargins::ZERO,
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
            blur: false,
        };
        renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
        let row_bg = pixmap.pixel(36, HEADER + 1 + LIST_PAD + ROW / 2).unwrap();
        let fallback = blend_over(row_bg, DARK_OPAQUE.icon_fallback);
        let mut painted = 0;
        for y in HEADER + 1 + LIST_PAD..HEADER + 1 + LIST_PAD + ROW {
            for x in 41..68 {
                if pixel_close(pixmap.pixel(x, y).unwrap(), fallback) {
                    painted += 1;
                }
            }
        }
        assert!(
            painted > 100,
            "neutral icon fallback was not drawn ({painted} pixels)"
        );
    }

    #[test]
    fn font_discovery_is_lazy_and_skips_bad_matches() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let good = root.join("ui-test.ttf");
        let blank = root.join("ui-blank.ttf");
        let paths = fontconfig_paths(&format!(
            "relative.ttf\n{}\n{}\n{}\n",
            blank.display(),
            good.display(),
            good.display()
        ));
        assert_eq!(paths, [blank.clone(), good.clone()]);
        let direct = Renderer::discover(std::slice::from_ref(&good), || {
            panic!("unnecessary fc-match")
        })
        .unwrap();
        let discovered = Renderer::discover(&[blank], || paths).unwrap();
        assert_eq!(&*direct.font, &*discovered.font);
        assert!(Renderer::discover(&[], Vec::new).is_err());
    }

    #[test]
    fn renderer_loads_a_visible_fixture_font() {
        let renderer = Renderer::new().expect("visible system font");
        assert!(font_draws(&renderer.font));
    }

    #[test]
    fn fallback_fonts_render_missing_scripts_and_keep_primary_glyphs() {
        let mut renderer =
            Renderer::with_fallback_bytes(LATIN_FONT.to_vec(), vec![TEST_FONT.to_vec()])
                .expect("fallback fixture font");
        let primary = Renderer::from_font_bytes(LATIN_FONT.to_vec()).unwrap();
        assert_eq!(renderer.line_metrics(15.0), primary.line_metrics(15.0));
        assert_eq!(renderer.baseline(20.0, 15.0), primary.baseline(20.0, 15.0));

        let primary_face = Face::parse(LATIN_FONT, 0).unwrap();
        let fallback_face = Face::parse(TEST_FONT, 0).unwrap();
        for (character, from_fallback) in [
            ('A', false),
            ('é', false),
            ('€', false),
            ('Ω', true),
            ('Ж', true),
            ('я', true),
            ('中', true),
            ('…', false),
        ] {
            let face = if from_fallback {
                &fallback_face
            } else {
                &primary_face
            };
            let (expected_metrics, expected_bitmap) = rasterize_glyph(face, character, 15.0);
            renderer.ensure_glyph(character, 15.0);
            let key = (character, 15.0f32.to_bits(), UI_FONT_WEIGHT);
            let glyph = renderer.glyphs.get(&key).expect("cached glyph");
            assert_eq!(glyph.metrics, expected_metrics, "{character}");
            assert_eq!(glyph.bitmap, expected_bitmap, "{character}");
            assert!(glyph.metrics.width > 0, "{character} has no width");
            assert!(
                glyph.bitmap.iter().any(|&coverage| coverage != 0),
                "{character} rendered blank"
            );
        }

        // A character missing from every font keeps the previous primary
        // font notdef behavior instead of failing.
        let mut lone = Renderer::from_font_bytes(LATIN_FONT.to_vec()).unwrap();
        let mut with_fallback =
            Renderer::with_fallback_bytes(LATIN_FONT.to_vec(), vec![TEST_FONT.to_vec()]).unwrap();
        let missing = '漢';
        assert!(
            Face::parse(LATIN_FONT, 0)
                .unwrap()
                .glyph_index(missing)
                .is_none()
        );
        assert!(
            Face::parse(TEST_FONT, 0)
                .unwrap()
                .glyph_index(missing)
                .is_none()
        );
        lone.ensure_glyph(missing, 15.0);
        with_fallback.ensure_glyph(missing, 15.0);
        let key = (missing, 15.0f32.to_bits(), UI_FONT_WEIGHT);
        assert_eq!(
            with_fallback.glyphs[&key].metrics,
            lone.glyphs[&key].metrics
        );
        assert_eq!(with_fallback.glyphs[&key].bitmap, lone.glyphs[&key].bitmap);
    }

    #[test]
    fn fallback_font_renders_visible_accents_greek_cyrillic_and_cjk() {
        let index = Index::new(vec![App {
            id: "unicode.desktop".into(),
            name: "Café Ω Ж 中".into(),
            icon: None,
        }]);
        let hits = index.top("", 7);
        let height = super::super::layout_height(&hits);
        let mut pixmap = Pixmap::new(WIDTH, height).unwrap();
        let mut renderer =
            Renderer::with_fallback_bytes(LATIN_FONT.to_vec(), vec![TEST_FONT.to_vec()]).unwrap();
        let (sender, _receiver) = calloop::channel::channel();
        let mut icons = icons::Cache::new(sender);
        let frame = Frame {
            width: WIDTH,
            height,
            scale: 1.0,
            shadow: ShadowMargins::ZERO,
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
            blur: false,
        };
        renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
        let y = HEADER + 1 + LIST_PAD;
        assert!(
            bright_in(&pixmap, (72, y + 6, 400, y + 28)) > 80,
            "fallback app-name glyphs were blank"
        );
        for character in ['Ω', 'Ж', '中'] {
            assert!(
                Face::parse(LATIN_FONT, 0)
                    .unwrap()
                    .glyph_index(character)
                    .is_none()
            );
            let key = (character, 13.5f32.to_bits(), SELECTED_WEIGHT);
            let glyph = renderer.glyphs.get(&key).expect("fallback glyph cached");
            assert!(
                glyph.metrics.width > 0 && glyph.bitmap.iter().any(|&coverage| coverage != 0),
                "{character} had no fallback pixels"
            );
        }
    }

    #[test]
    fn malformed_and_mutated_font_bytes_never_escape_bounds() {
        let mut state = 0x243f_6a88_85a3_08d3u64;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_f491_4f6c_dd1d)
        };
        for _ in 0..256 {
            let length = (next() % 1024) as usize;
            let bytes: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            assert!(Renderer::from_font_bytes(bytes).is_err());
        }
        for _ in 0..256 {
            let mut bytes = LATIN_FONT.to_vec();
            for _ in 0..1 + next() % 4 {
                let at = (next() as usize) % bytes.len();
                bytes[at] ^= 1 << (next() % 8);
            }
            if let Ok(renderer) = Renderer::from_font_bytes(bytes) {
                assert!(font_draws(&renderer.font));
            }
        }
    }

    #[test]
    fn host_fallback_renders_cjk_when_a_system_font_is_available() {
        let mut renderer = Renderer::new().expect("visible system font");
        let fallback = renderer.fallbacks.iter().any(|data| {
            Face::parse(data, 0)
                .ok()
                .is_some_and(|face| face.glyph_index('中').is_some())
        });
        if !fallback {
            // Minimal containers may contain only the primary Latin font.
            return;
        }
        if Face::parse(&renderer.font, 0)
            .ok()
            .is_some_and(|face| face.glyph_index('中').is_some())
        {
            return;
        }
        renderer.ensure_glyph('中', 15.0);
        let glyph = &renderer.glyphs[&('中', 15.0f32.to_bits(), UI_FONT_WEIGHT)];
        assert!(
            glyph.metrics.width > 0 && glyph.bitmap.iter().any(|&coverage| coverage != 0),
            "host fallback did not draw CJK"
        );
    }
}
