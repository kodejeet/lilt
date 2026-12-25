//! Software-rendered midnight launcher panel. Everything is drawn into a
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
use ttf_parser::{Face, GlyphId, OutlineBuilder};

pub const WIDTH: u32 = 460;
pub const HEADER: u32 = 44;
pub const ROW: u32 = 34;
pub const LIST_PAD: u32 = 5;
pub const MESSAGE_HEIGHT: u32 = 70;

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

/// Every colour used by the renderer. Keeping this a flat `Copy` table lets
/// both themes share the exact same geometry and drawing code without heap
/// allocation or per-frame colour lookups.
#[derive(Clone, Copy)]
struct Palette {
    bg: Rgb,
    header_bg: Rgb,
    field_bg: Rgb,
    field_border: Rgb,
    selection: Rgb,
    selected_row: Rgb,
    accent: Rgb,
    pink: Rgb,
    separator: Rgb,
    text: Rgb,
    row_text: Rgb,
    dim: Rgb,
    esc: Rgb,
    icon_fallback: Rgb,
    icon_glyph: Rgb,
}

/// Default Midnight palette.
const DARK: Palette = Palette {
    bg: (40, 33, 44),
    header_bg: (37, 30, 41),
    field_bg: (34, 28, 38),
    field_border: (144, 126, 155),
    selection: (76, 57, 94),
    selected_row: (53, 43, 62),
    accent: (194, 137, 234),
    pink: (245, 127, 207),
    separator: (92, 81, 105),
    text: (252, 250, 255),
    row_text: (216, 209, 226),
    dim: (176, 168, 190),
    esc: (176, 168, 190),
    icon_fallback: (74, 64, 88),
    icon_glyph: (214, 206, 228),
};

/// Warm cream light palette sampled from the design reference.
const LIGHT: Palette = Palette {
    bg: (243, 239, 229),
    header_bg: (244, 238, 225),
    field_bg: (244, 237, 225),
    field_border: (138, 113, 105),
    selection: (247, 224, 189),
    selected_row: (249, 210, 156),
    accent: (70, 48, 43),
    pink: (239, 66, 17),
    separator: (138, 113, 105),
    text: (10, 7, 5),
    row_text: (24, 20, 19),
    dim: (102, 78, 69),
    esc: (123, 124, 128),
    icon_fallback: (226, 216, 201),
    icon_glyph: (126, 110, 99),
};

impl Palette {
    const fn for_theme(light: bool) -> Self {
        if light { LIGHT } else { DARK }
    }
}

const PLACEHOLDER: &str = "Search applications";

pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub query: &'a str,
    pub query_selected: bool,
    pub caret_visible: bool,
    pub hits: &'a [Option<usize>; lilt::search::MAX_RESULTS],
    pub index: &'a Index,
    pub selected: usize,
    pub message: &'a str,
    pub light: bool,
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
    glyphs: HashMap<(char, u32), Glyph>,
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
            PathBuf::from("/usr/share/fonts/opentype/cantarell/Cantarell-VF.otf"),
            PathBuf::from("/usr/share/fonts/cantarell/Cantarell-VF.otf"),
            PathBuf::from("/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/adwaita/AdwaitaSans-Regular.ttf"),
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
        Ok(Self {
            font: data,
            fallbacks: Vec::new(),
            units_per_em,
            ascender,
            descender,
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
        let (ascent, descent) = self.line_metrics(px);
        center + (ascent + descent) * 0.5
    }

    fn ensure_glyph(&mut self, c: char, px: f32) {
        let key = (c, px.to_bits());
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
        if let Ok(face) = Face::parse(&self.font, 0)
            && face.glyph_index(c).is_some()
        {
            return rasterize_glyph(&face, c, px);
        }
        for fallback in &self.fallbacks {
            let Ok(face) = Face::parse(fallback, 0) else {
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
        Face::parse(&self.font, 0).map_or_else(
            |_| (Metrics::zero(0.0), Vec::new()),
            |face| rasterize_glyph(&face, c, px),
        )
    }

    fn glyph_width(&mut self, c: char, px: f32) -> f32 {
        self.ensure_glyph(c, px);
        self.glyphs[&(c, px.to_bits())].metrics.advance_width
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
        color: (u8, u8, u8),
        max_width: f32,
        align: Align,
    ) -> f32 {
        let (text, width) = self.fit_text(text, px, max_width);
        let mut cursor = match align {
            Align::Left => x,
            Align::Right => x + max_width - width,
        };
        let pixel_width = pixmap.width() as i32;
        let pixel_height = pixmap.height() as i32;
        let data = pixmap.data_mut();
        for c in text.chars() {
            self.ensure_glyph(c, px);
            let glyph = &self.glyphs[&(c, px.to_bits())];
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
        let palette = Palette::for_theme(frame.light);
        let pixel_width = (frame.width as f32 * s).round() as u32;
        let pixel_height = (frame.height as f32 * s).round() as u32;
        debug_assert_eq!(pixmap.width(), pixel_width);
        debug_assert_eq!(pixmap.height(), pixel_height);
        let header_px = (HEADER as f32 * s).round() as u32;
        let separator_px = s.round().max(1.0) as u32;
        paint_panel(pixmap, header_px, separator_px, 12.0 * s, palette);

        // Search field.
        let field_x = 10.0 * s;
        let field_y = 6.0 * s;
        let field_h = 32.0 * s;
        let field_w = pixel_width as f32 - 20.0 * s;
        if let Some(path) = rounded_rect(field_x, field_y, field_w, field_h, 8.0 * s) {
            pixmap.fill_path(
                &path,
                &solid(palette.field_bg, true),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            let stroke = Stroke {
                width: 1.0 * s,
                ..Stroke::default()
            };
            pixmap.stroke_path(
                &path,
                &solid(palette.field_border, true),
                &stroke,
                Transform::identity(),
                None,
            );
        }

        // Magnifier icon.
        let cx = 26.0 * s;
        let cy = 22.0 * s;
        if let Some(circle) = PathBuilder::from_circle(cx, cy, 4.6 * s) {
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
        handle.line_to(cx + 7.2 * s, cy + 7.2 * s);
        if let Some(path) = handle.finish() {
            let stroke = Stroke {
                width: 1.5 * s,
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

        let query_px = 15.0 * s;
        let text_x = 42.0 * s;
        let text_right = field_x + field_w - 44.0 * s;
        let baseline = self.baseline((field_y + field_h * 0.5).round(), query_px);
        let entry = if frame.query.is_empty() {
            self.draw_text(
                pixmap,
                PLACEHOLDER,
                text_x,
                baseline,
                query_px,
                palette.dim,
                text_right - text_x,
                Align::Left,
            );
            0.0
        } else {
            if frame.query_selected {
                let width = self.fit_text(frame.query, query_px, text_right - text_x).1;
                if let Some(path) = rounded_rect(
                    text_x - 2.0 * s,
                    field_y + 5.0 * s,
                    width + 4.0 * s,
                    field_h - 10.0 * s,
                    4.0 * s,
                ) {
                    pixmap.fill_path(
                        &path,
                        &solid(palette.selection, true),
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
                Align::Left,
            )
        };
        // Blinking caret while the search field owns keyboard focus.
        if !frame.query.is_empty() && !frame.query_selected && frame.caret_visible {
            let caret_x = text_x + entry;
            if caret_x + 1.5 * s < text_right {
                fill_rect(
                    pixmap,
                    caret_x + 1.0 * s,
                    (field_y + 7.0 * s).round(),
                    1.5 * s,
                    field_h - 14.0 * s,
                    palette.text,
                );
            }
        }
        let esc_px = 11.5 * s;
        let esc_baseline = self.baseline((field_y + field_h * 0.5).round(), esc_px);
        self.draw_text(
            pixmap,
            "Esc",
            field_x + field_w - 40.0 * s,
            esc_baseline,
            esc_px,
            palette.esc,
            28.0 * s,
            Align::Right,
        );

        if frame.hits[0].is_none() {
            let message_px = 14.0 * s;
            let center = (HEADER as f32 + 1.0 + MESSAGE_HEIGHT as f32 * 0.5) * s;
            let message_baseline = self.baseline(center, message_px);
            let message = if frame.message.is_empty() {
                "No matching applications"
            } else {
                frame.message
            };
            self.draw_text(
                pixmap,
                message,
                20.0 * s,
                message_baseline,
                message_px,
                palette.dim,
                pixel_width as f32 - 40.0 * s,
                Align::Left,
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
        let row_px = 14.0 * s;
        let icon_size = (30.0 * s).round().max(1.0) as u32;
        let icon_x = (38.0 * s).round() as i32;
        let label_x = 72.0 * s;
        let label_width = pixel_width as f32 - label_x - 44.0 * s;
        for (position, app_index) in frame.hits.iter().flatten().enumerate() {
            let app = frame.index.app(*app_index);
            let y = (HEADER as f32 + 1.0 + LIST_PAD as f32 + position as f32 * ROW as f32) * s;
            let center_y = y + ROW as f32 * 0.5 * s;
            let icon_y = (y + (ROW as f32 - 30.0) * 0.5 * s).round() as i32;
            let selected = position == frame.selected;
            if selected
                && let Some(path) = rounded_rect(
                    7.0 * s,
                    y + 1.0 * s,
                    pixel_width as f32 - 14.0 * s,
                    (ROW as f32 - 2.0) * s,
                    6.0 * s,
                )
            {
                pixmap.fill_path(
                    &path,
                    &solid(palette.selected_row, true),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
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
                Align::Left,
            );
            if selected {
                let half = 0.95 * s;
                let chevron_x = 18.0 * s;
                let arrow_right = (WIDTH as f32 - 22.0) * s;
                let arrow_tip = (WIDTH as f32 - 34.0) * s;
                let arrow_bottom = center_y + 4.0 * s;
                let mut markers = PathBuilder::new();
                // Chevron: two filled diagonal bars meeting at a point.
                let (nx, ny) = (-0.6312 * s, 0.7100 * s);
                markers.move_to(chevron_x + nx, center_y - 4.0 * s + ny);
                markers.line_to(chevron_x + 4.5 * s + nx, center_y + ny);
                markers.line_to(chevron_x + 4.5 * s - nx, center_y - ny);
                markers.line_to(chevron_x - nx, center_y - 4.0 * s - ny);
                markers.close();
                markers.move_to(chevron_x + 4.5 * s - nx, center_y + ny);
                markers.line_to(chevron_x - nx, center_y + 4.0 * s + ny);
                markers.line_to(chevron_x + nx, center_y + 4.0 * s - ny);
                markers.line_to(chevron_x + 4.5 * s + nx, center_y - ny);
                markers.close();
                // Return arrow: vertical rung, horizontal arm and left head.
                markers.move_to(arrow_right - half, center_y - 5.0 * s - half);
                markers.line_to(arrow_right + half, center_y - 5.0 * s - half);
                markers.line_to(arrow_right + half, arrow_bottom + half);
                markers.line_to(arrow_right - half, arrow_bottom + half);
                markers.close();
                markers.move_to(arrow_tip, arrow_bottom - half);
                markers.line_to(arrow_right + half, arrow_bottom - half);
                markers.line_to(arrow_right + half, arrow_bottom + half);
                markers.line_to(arrow_tip, arrow_bottom + half);
                markers.close();
                markers.move_to(arrow_tip, arrow_bottom);
                markers.line_to(arrow_tip + 4.5 * s, arrow_bottom - 4.0 * s);
                markers.line_to(arrow_tip + 4.5 * s, arrow_bottom + 4.0 * s);
                markers.close();
                if let Some(path) = markers.finish() {
                    pixmap.fill_path(
                        &path,
                        &solid(palette.pink, true),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn solid(color: (u8, u8, u8), anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias,
        ..Paint::default()
    };
    paint.set_color(rgb(color));
    paint
}

fn fill_rect(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: (u8, u8, u8),
) {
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

fn paint_panel(
    pixmap: &mut PixmapMut<'_>,
    header_px: u32,
    separator_px: u32,
    radius: f32,
    palette: Palette,
) {
    let width = pixmap.width();
    let height = pixmap.height();
    if width == 0 || height == 0 {
        return;
    }
    let pixels = pixmap.pixels_mut();
    let stride = width as usize;
    let header = header_px.min(height) as usize * stride;
    let body = header_px.saturating_add(separator_px).min(height) as usize * stride;
    fill_band(&mut pixels[..header], palette.header_bg);
    fill_band(&mut pixels[header..body], palette.separator);
    fill_band(&mut pixels[body..], palette.bg);

    // Only the four corner boxes need circle coverage. Everywhere else flat
    // opaque row fills are far cheaper than an anti-aliased path over the
    // entire buffer.
    let radius = radius.min(width as f32 * 0.5).min(height as f32 * 0.5);
    if radius <= 0.0 {
        return;
    }
    let side = (radius.ceil() as u32 + 1).min(width).min(height);
    for y in 0..side {
        for x in 0..side {
            let coverage = corner_coverage(x, y, radius);
            let top_color = if y < header_px {
                palette.header_bg
            } else {
                palette.bg
            };
            let bottom_y = height - 1 - y;
            let bottom_color = if bottom_y < header_px {
                palette.header_bg
            } else {
                palette.bg
            };
            put_coverage(
                pixels,
                y as usize * width as usize + x as usize,
                top_color,
                coverage,
            );
            put_coverage(
                pixels,
                y as usize * width as usize + (width - 1 - x) as usize,
                top_color,
                coverage,
            );
            put_coverage(
                pixels,
                bottom_y as usize * width as usize + x as usize,
                bottom_color,
                coverage,
            );
            put_coverage(
                pixels,
                bottom_y as usize * width as usize + (width - 1 - x) as usize,
                bottom_color,
                coverage,
            );
        }
    }
}

fn fill_band(pixels: &mut [PremultipliedColorU8], color: (u8, u8, u8)) {
    // Use bulk copies for large solid regions even in size-optimized builds.
    let mut filled = pixels.len().min(64);
    pixels[..filled].fill(premultiplied(color, 255));
    while filled < pixels.len() {
        let count = filled.min(pixels.len() - filled);
        let (src, dst) = pixels.split_at_mut(filled);
        dst[..count].copy_from_slice(&src[..count]);
        filled += count;
    }
}

fn premultiplied(color: (u8, u8, u8), coverage: u8) -> PremultipliedColorU8 {
    let alpha = coverage as u32;
    let scale = |channel: u8| ((channel as u32 * alpha + 127) / 255) as u8;
    PremultipliedColorU8::from_rgba(scale(color.0), scale(color.1), scale(color.2), coverage)
        .expect("coverage bounds every premultiplied channel")
}

fn corner_coverage(x: u32, y: u32, radius: f32) -> u8 {
    const STEPS: u32 = 4;
    let mut inside = 0u32;
    for sy in 0..STEPS {
        let py = y as f32 + (sy as f32 + 0.5) / STEPS as f32;
        let dy = py - radius;
        for sx in 0..STEPS {
            let px = x as f32 + (sx as f32 + 0.5) / STEPS as f32;
            let dx = px - radius;
            if dx * dx + dy * dy <= radius * radius {
                inside += 1;
            }
        }
    }
    ((inside * 255 + STEPS * STEPS / 2) / (STEPS * STEPS)) as u8
}

fn put_coverage(pixels: &mut [PremultipliedColorU8], at: usize, color: (u8, u8, u8), coverage: u8) {
    pixels[at] = premultiplied(color, coverage);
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
    if let Some(path) = rounded_rect(x as f32, y as f32, size, size, size * 0.22) {
        pixmap.fill_path(
            &path,
            &solid(palette.icon_fallback, true),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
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
            &solid(palette.icon_glyph, true),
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
        for count in [0, 1, 63, 64, 65, 127, 128, 129, 12345] {
            let mut pixels = vec![premultiplied(DARK.bg, 255); count];
            fill_band(&mut pixels, DARK.header_bg);
            assert!(
                pixels
                    .iter()
                    .all(|&p| p == premultiplied(DARK.header_bg, 255))
            );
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
            hits: &hits,
            index: &index,
            query,
            query_selected: false,
            caret_visible: true,
            selected,
            message,
            light,
        };
        renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
        pixmap
    }

    fn changed_in(pixmap: &Pixmap, region: (u32, u32, u32, u32), expected: (u8, u8, u8)) -> usize {
        let (x0, y0, x1, y1) = region;
        let base = premultiplied(expected, 255);
        let mut count = 0;
        for y in y0..y1.min(pixmap.height()) {
            for x in x0..x1.min(pixmap.width()) {
                if pixmap.pixel(x, y).unwrap() != base {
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
                if pixel.red() >= 240 && pixel.green() >= 238 && pixel.blue() >= 242 {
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
            changed_in(&placeholder, (44, 10, 220, 30), DARK.field_bg) > 30,
            "placeholder glyphs were blank"
        );
        assert_eq!(
            bright_in(&placeholder, (44, 10, 220, 30)),
            0,
            "placeholder should use the dim text color"
        );
        assert!(
            changed_in(&placeholder, (408, 14, 442, 30), DARK.field_bg) > 12,
            "Esc label glyphs were blank"
        );

        let query = render_case(1.0, "Editor", 7, 0, false);
        assert!(
            bright_in(&query, (44, 10, 150, 30)) > 20,
            "query glyphs were blank"
        );

        for rows in 6..=8 {
            let frame = render_case(1.0, "", rows, 2, false);
            let mut checked = 0;
            for row in 0..rows {
                let y = HEADER + 1 + LIST_PAD + row as u32 * ROW;
                let background = if row == 2 { DARK.selected_row } else { DARK.bg };
                let changed = changed_in(&frame, (72, y + 8, 420, y + 26), background);
                assert!(changed > 12, "application name in row {row} was blank");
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
        let render = |caret_visible: bool| {
            let mut pixmap = Pixmap::new(WIDTH, height).unwrap();
            let mut renderer = fixture_renderer();
            let (sender, _receiver) = calloop::channel::channel();
            let mut icons = icons::Cache::new(sender);
            let frame = Frame {
                width: WIDTH,
                height,
                scale: 1.0,
                hits: &hits,
                index: &index,
                query: "Editor",
                query_selected: false,
                caret_visible,
                selected: 0,
                message: "",
                light: false,
            };
            renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
            pixmap
        };
        let visible = render(true);
        let hidden = render(false);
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

    #[test]
    fn light_theme_applies_the_light_palette_without_changing_geometry() {
        let dark = render_case(1.0, "", 7, 2, false);
        let light = render_case_theme(1.0, "", 7, 2, false, true);
        assert_eq!(
            (dark.width(), dark.height()),
            (light.width(), light.height()),
            "light theme changed panel geometry"
        );
        assert_eq!(dark.pixel(230, 290), Some(premultiplied(DARK.bg, 255)));
        assert_eq!(light.pixel(230, 290), Some(premultiplied(LIGHT.bg, 255)));
        assert_eq!(
            dark.pixel(230, 41),
            Some(premultiplied(DARK.header_bg, 255))
        );
        assert_eq!(
            light.pixel(230, 41),
            Some(premultiplied(LIGHT.header_bg, 255))
        );
        let row_y = HEADER + 1 + LIST_PAD + 2 * ROW;
        assert_eq!(
            dark.pixel(200, row_y + 3),
            Some(premultiplied(DARK.selected_row, 255))
        );
        assert_eq!(
            light.pixel(200, row_y + 3),
            Some(premultiplied(LIGHT.selected_row, 255))
        );
        let count_color = |pixmap: &Pixmap, color: (u8, u8, u8)| {
            let target = premultiplied(color, 255);
            pixmap
                .pixels()
                .iter()
                .filter(|&&pixel| pixel == target)
                .count()
        };
        assert!(count_color(&dark, DARK.pink) > 0);
        assert!(count_color(&light, LIGHT.pink) > 0);
        assert!(count_color(&light, LIGHT.row_text) > 0);
        assert!(
            count_color(&light, LIGHT.bg) > 10_000,
            "light body background was not filled"
        );
    }

    #[test]
    fn fitting_does_not_rasterize_the_hidden_suffix() {
        let mut renderer = fixture_renderer();
        let (short, _) = renderer.fit_text("Editor", 15.0, 320.0);
        assert!(matches!(short, Cow::Borrowed("Editor")));
        let label = "é".repeat(1000) + "W";
        let (clipped, width) = renderer.fit_text(&label, 15.0, 80.0);
        assert!(clipped.ends_with('…') && width <= 80.0);
        assert!(!renderer.glyphs.contains_key(&('W', 15.0f32.to_bits())));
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
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
        };
        let mut times = Vec::with_capacity(repeats);
        for i in 0..=repeats {
            frame.selected = i % rows;
            let start = std::time::Instant::now();
            renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
            if i > 0 {
                times.push(start.elapsed().as_nanos());
            }
            let left = (10.0 * scale) as u32;
            let mut selected_indicators = 0;
            for j in 0..rows {
                let y = ((HEADER + 1 + LIST_PAD + j as u32 * ROW + ROW / 2) as f32 * scale) as u32;
                let expected = if j == frame.selected {
                    DARK.selected_row
                } else {
                    DARK.bg
                };
                assert_eq!(pixmap.pixel(left, y).unwrap(), premultiplied(expected, 255));
                let row_pixels = pixmap
                    .pixels()
                    .chunks_exact(pixmap.width() as usize)
                    .nth(y as usize)
                    .unwrap();
                if j == frame.selected
                    && row_pixels.iter().any(|p| {
                        p.red() > 150
                            && p.red() as u16 > p.green() as u16 + 50
                            && p.blue() as u16 > p.green() as u16 + 20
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
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
        };
        renderer.render(&mut pixmap.as_mut(), &frame, &mut icons);
        let fallback = premultiplied(DARK.icon_fallback, 255);
        let mut painted = 0;
        for y in HEADER + 1 + LIST_PAD..HEADER + 1 + LIST_PAD + ROW {
            for x in 38..68 {
                if pixmap.pixel(x, y).unwrap() == fallback {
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
            let key = (character, 15.0f32.to_bits());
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
        let key = (missing, 15.0f32.to_bits());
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
            hits: &hits,
            index: &index,
            query: "",
            query_selected: false,
            caret_visible: true,
            selected: 0,
            message: "",
            light: false,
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
            let key = (character, 14.0f32.to_bits());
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
        let glyph = &renderer.glyphs[&('中', 15.0f32.to_bits())];
        assert!(
            glyph.metrics.width > 0 && glyph.bitmap.iter().any(|&coverage| coverage != 0),
            "host fallback did not draw CJK"
        );
    }
}
