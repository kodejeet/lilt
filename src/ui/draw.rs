//! Software-rendered midnight launcher panel. Everything is drawn into a
//! small shared-memory pixmap with tiny-skia and a single cached UI font.
use super::icons;
use lilt::search::Index;
use std::{borrow::Cow, collections::HashMap, fs, path::PathBuf};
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

const BG: (u8, u8, u8) = (40, 33, 44);
const HEADER_BG: (u8, u8, u8) = (37, 30, 41);
const FIELD_BG: (u8, u8, u8) = (34, 28, 38);
const FIELD_BORDER: (u8, u8, u8) = (144, 126, 155);
const SELECTION: (u8, u8, u8) = (76, 57, 94);
const ACCENT: (u8, u8, u8) = (194, 137, 234);
const PINK: (u8, u8, u8) = (245, 127, 207);
const SEPARATOR: (u8, u8, u8) = (92, 81, 105);
const TEXT: (u8, u8, u8) = (252, 250, 255);
const ROW_TEXT: (u8, u8, u8) = (216, 209, 226);
const DIM: (u8, u8, u8) = (176, 168, 190);
const ICON_FALLBACK: (u8, u8, u8) = (74, 64, 88);
const ICON_GLYPH: (u8, u8, u8) = (214, 206, 228);
const PLACEHOLDER: &str = "Search applications";

pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub query: &'a str,
    pub query_selected: bool,
    pub hits: &'a [Option<usize>; lilt::search::MAX_RESULTS],
    pub index: &'a Index,
    pub selected: usize,
    pub message: &'a str,
}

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
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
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
        .chunks_exact(4)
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

pub struct Renderer {
    font: Vec<u8>,
    units_per_em: f32,
    ascender: f32,
    descender: f32,
    glyphs: HashMap<(char, u32), Glyph>,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let mut candidates = Vec::new();
        if let Some(path) = std::env::var_os("LILT_FONT") {
            candidates.push(PathBuf::from(path));
        }
        candidates.extend([
            PathBuf::from("/usr/share/fonts/opentype/cantarell/Cantarell-VF.otf"),
            PathBuf::from("/usr/share/fonts/truetype/adwaita/AdwaitaSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        ]);
        let mut last_error = "no UI font found".to_owned();
        for path in candidates {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            match Face::parse(&bytes, 0) {
                Ok(face) => {
                    if font_draws(&bytes) {
                        let units_per_em = face.units_per_em() as f32;
                        let ascender = face.ascender() as f32;
                        let descender = face.descender() as f32;
                        return Ok(Self {
                            font: bytes,
                            units_per_em,
                            ascender,
                            descender,
                            glyphs: HashMap::new(),
                        });
                    }
                    last_error = format!("{}: font has no visible glyph outlines", path.display());
                }
                Err(error) => last_error = format!("{}: {error}", path.display()),
            }
        }
        Err(format!("could not load a UI font ({last_error})"))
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
        if self.glyphs.len() >= 512 {
            self.glyphs.clear();
        }
        let Ok(face) = Face::parse(&self.font, 0) else {
            return;
        };
        let (metrics, bitmap) = rasterize_glyph(&face, c, px);
        self.glyphs.insert(key, Glyph { metrics, bitmap });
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
        let pixel_width = (frame.width as f32 * s).round() as u32;
        let pixel_height = (frame.height as f32 * s).round() as u32;
        debug_assert_eq!(pixmap.width(), pixel_width);
        debug_assert_eq!(pixmap.height(), pixel_height);
        let header_px = (HEADER as f32 * s).round() as u32;
        let separator_px = s.round().max(1.0) as u32;
        paint_panel(pixmap, header_px, separator_px, 12.0 * s);

        // Search field.
        let field_x = 10.0 * s;
        let field_y = 6.0 * s;
        let field_h = 32.0 * s;
        let field_w = pixel_width as f32 - 20.0 * s;
        if let Some(path) = rounded_rect(field_x, field_y, field_w, field_h, 8.0 * s) {
            pixmap.fill_path(
                &path,
                &solid(FIELD_BG, true),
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
                &solid(FIELD_BORDER, true),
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
                &solid(ACCENT, true),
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
                &solid(ACCENT, true),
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
                DIM,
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
                        &solid(SELECTION, true),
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
                TEXT,
                text_right - text_x,
                Align::Left,
            )
        };
        // Static caret while the search field owns keyboard focus.
        if !frame.query.is_empty() && !frame.query_selected {
            let caret_x = text_x + entry;
            if caret_x + 1.5 * s < text_right {
                fill_rect(
                    pixmap,
                    caret_x + 1.0 * s,
                    (field_y + 7.0 * s).round(),
                    1.5 * s,
                    field_h - 14.0 * s,
                    TEXT,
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
            DIM,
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
                DIM,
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
            #[cfg(feature = "probe")]
            let icon_start = std::time::Instant::now();
            if let Some(icon) = icons.get(app.icon.as_deref(), icon_size) {
                blit_icon(pixmap, icon, icon_x, icon_y);
            } else {
                draw_fallback_icon(pixmap, icon_x, icon_y, icon_size as f32);
            }
            #[cfg(feature = "probe")]
            if std::env::var_os("LILT_TIMING").is_some() {
                eprintln!("timing icon_us={}", icon_start.elapsed().as_micros());
            }
            let selected = position == frame.selected;
            let label_baseline = self.baseline(center_y, row_px);
            self.draw_text(
                pixmap,
                &app.name,
                label_x,
                label_baseline,
                row_px,
                if selected { TEXT } else { ROW_TEXT },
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
                        &solid(PINK, true),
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

fn paint_panel(pixmap: &mut PixmapMut<'_>, header_px: u32, separator_px: u32, radius: f32) {
    let width = pixmap.width();
    let height = pixmap.height();
    if width == 0 || height == 0 {
        return;
    }
    let pixels = pixmap.pixels_mut();
    let stride = width as usize;
    let header = header_px.min(height) as usize * stride;
    let body = header_px.saturating_add(separator_px).min(height) as usize * stride;
    fill_band(&mut pixels[..header], HEADER_BG);
    fill_band(&mut pixels[header..body], SEPARATOR);
    fill_band(&mut pixels[body..], BG);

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
            let top_color = if y < header_px { HEADER_BG } else { BG };
            let bottom_y = height - 1 - y;
            let bottom_color = if bottom_y < header_px { HEADER_BG } else { BG };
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

fn draw_fallback_icon(pixmap: &mut PixmapMut<'_>, x: i32, y: i32, size: f32) {
    if let Some(path) = rounded_rect(x as f32, y as f32, size, size, size * 0.22) {
        pixmap.fill_path(
            &path,
            &solid(ICON_FALLBACK, true),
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
            &solid(ICON_GLYPH, true),
            &stroke,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn band_fill_covers_partial_blocks() {
        for count in [0, 1, 63, 64, 65, 127, 128, 129, 12345] {
            let mut pixels = vec![premultiplied(BG, 255); count];
            fill_band(&mut pixels, HEADER_BG);
            assert!(pixels.iter().all(|&p| p == premultiplied(HEADER_BG, 255)));
        }
    }

    #[test]
    fn fitting_does_not_rasterize_the_hidden_suffix() {
        let mut renderer = Renderer::new().unwrap();
        let (short, _) = renderer.fit_text("Editor", 15.0, 320.0);
        assert!(matches!(short, Cow::Borrowed("Editor")));
        let label = "é".repeat(1000) + "W";
        let (clipped, width) = renderer.fit_text(&label, 15.0, 80.0);
        assert!(clipped.ends_with('…') && width <= 80.0);
        assert!(!renderer.glyphs.contains_key(&('W', 15.0f32.to_bits())));
    }

    fn render_frames(scale: f32, rows: usize, repeats: usize) {
        use lilt::catalog::App;
        let index = Index::new(
            (0..8)
                .map(|i| App {
                    id: format!("test-{i}.desktop").into(),
                    name: format!("Editor Café {i}").into(),
                    icon: None,
                })
                .collect(),
        );
        let hits = index.top("ed", rows);
        let height = super::super::layout_height(&hits);
        let mut pixmap = Pixmap::new(
            (WIDTH as f32 * scale).round() as u32,
            (height as f32 * scale).round() as u32,
        )
        .unwrap();
        let mut renderer = Renderer::new().expect("visible system font");
        let (sender, _receiver) = smithay_client_toolkit::reexports::calloop::channel::channel();
        let mut icons = icons::Cache::new(sender);
        let mut frame = Frame {
            width: WIDTH,
            height,
            scale,
            hits: &hits,
            index: &index,
            query: "ed",
            query_selected: false,
            selected: 0,
            message: "",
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
                assert_eq!(pixmap.pixel(left, y).unwrap(), premultiplied(BG, 255));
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
        // Bright text pixels in the label box, away from the fallback icon.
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
    fn renderer_loads_a_font_with_visible_glyphs() {
        let renderer = Renderer::new().expect("visible system font");
        assert!(font_draws(&renderer.font));
    }
}
