//! Platform-neutral launcher state, editing rules, launch worker and software
//! rendering shared by the Wayland and X11 front ends. Backends own only their
//! window/surface, event loop, input transport, clipboard transport and output
//! presentation.
use super::{draw, icons};
#[cfg(not(feature = "probe"))]
use calloop::channel::Sender;
use lilt::catalog;
use lilt::search::{Hits, Index, MAX_RESULTS};
use std::time::Duration;
#[cfg(feature = "probe")]
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_skia::PixmapMut;
use xkbcommon::xkb::Keysym;

/// Platform-neutral keyboard modifier state shared by Wayland and X11.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Modifiers {
    pub(super) ctrl: bool,
    pub(super) alt: bool,
    pub(super) shift: bool,
    pub(super) caps_lock: bool,
    pub(super) logo: bool,
    pub(super) num_lock: bool,
}

pub(super) const CARET_BLINK_INTERVAL: Duration = Duration::from_millis(530);
/// Bound clipboard reads so a hostile or misbehaving source cannot allocate
/// without limit. The query itself is capped much lower.
pub(super) const MAX_PASTE_BYTES: usize = 64 * 1024;
pub(super) const PASTE_MIME_TYPES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain;charset=UTF-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];

/// Own an abstract Linux socket only while a panel is opening or visible. The
/// scope hashes the effective UID (directly or via `XDG_RUNTIME_DIR`), backend
/// name, and canonical display identifier so Wayland and X11 servers never
/// collide and concurrent users stay isolated without creating files.
pub(super) fn claim_panel_scoped(
    app_id: &str,
    backend: &str,
    display_key: &str,
) -> Result<Option<std::os::unix::net::UnixDatagram>, String> {
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        io::ErrorKind,
        os::{
            linux::net::SocketAddrExt,
            unix::{
                fs::MetadataExt,
                net::{SocketAddr, UnixDatagram},
            },
        },
    };

    let uid = std::fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .unwrap_or(0);
    let mut scope = DefaultHasher::new();
    uid.hash(&mut scope);
    backend.hash(&mut scope);
    display_key.hash(&mut scope);
    let name = format!("{app_id}.panel.{:016x}", scope.finish());
    let address = SocketAddr::from_abstract_name(name.as_bytes()).map_err(|e| e.to_string())?;
    match UnixDatagram::bind_addr(&address) {
        Ok(owner) => Ok(Some(owner)),
        Err(e) if e.kind() == ErrorKind::AddrInUse => Ok(None),
        Err(e) => Err(format!("could not reserve launcher window: {e}")),
    }
}

pub(super) fn frame_dimensions_with_shadow(
    hits: &Hits,
    scale: f32,
    shadow: draw::ShadowMargins,
) -> Result<(u32, u32, u32, usize), String> {
    let height = layout_height(hits);
    let total_w = draw::WIDTH + shadow.left + shadow.right;
    let total_h = height + shadow.top + shadow.bottom;
    let pixel_width = ((total_w as f32) * scale).round().max(1.0) as u32;
    let pixel_height = ((total_h as f32) * scale).round().max(1.0) as u32;
    let bytes = (pixel_width as usize)
        .checked_mul(pixel_height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "window is too large".to_owned())?;
    Ok((height, pixel_width, pixel_height, bytes))
}

/// Partition a rounded rectangle into horizontal `(x, y, width, height)` spans.
/// With `strict_inset = false` the rows round to match the panel silhouette
/// (used for X11's 1-bit SHAPE mask); with `strict_inset = true` every span
/// stays strictly inside the rounded arc so compositor blur regions never leak
/// outside anti-aliased corners.
pub(super) fn rounded_region_spans(
    width: u32,
    height: u32,
    radius: f32,
    strict_inset: bool,
) -> Vec<(i32, i32, u32, u32)> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let radius = radius.min(width as f32 * 0.5).min(height as f32 * 0.5);
    let side = (radius.ceil() as u32).min(height / 2).min(width / 2);
    if side == 0 {
        return vec![(0, 0, width, height)];
    }
    let inset = |y: u32| -> u32 {
        let edge_offset = if strict_inset { 0.0 } else { 0.5 };
        let dy = radius - (y as f32 + edge_offset);
        if dy <= 0.0 {
            return 0;
        }
        let dx = (radius * radius - dy * dy).max(0.0).sqrt();
        let pad = radius - dx;
        let pad = if strict_inset {
            pad.ceil()
        } else {
            pad.round()
        };
        pad.max(0.0).min((width / 2) as f32) as u32
    };
    let mut spans = Vec::with_capacity(side as usize * 2 + 1);
    for y in 0..side {
        let pad = inset(y);
        let span_w = width.saturating_sub(pad * 2);
        if span_w > 0 {
            spans.push((pad as i32, y as i32, span_w, 1));
        }
    }
    let mid_h = height.saturating_sub(side * 2);
    if mid_h > 0 {
        spans.push((0, side as i32, width, mid_h));
    }
    for i in 0..side {
        let y = height - side + i;
        let pad = inset(side - 1 - i);
        let span_w = width.saturating_sub(pad * 2);
        if span_w > 0 {
            spans.push((pad as i32, y as i32, span_w, 1));
        }
    }
    spans
}

#[cfg(feature = "probe")]
pub(super) fn now_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_micros() as i64)
}

#[cfg(feature = "probe")]
pub(super) fn tick(stage: &str) {
    if std::env::var_os("LILT_TIMING").is_some() {
        eprintln!("timing {stage} {}", now_micros());
    }
}

pub(super) fn application_id() -> String {
    #[cfg(feature = "probe")]
    {
        format!(
            "{}.Probe.p{}",
            lilt::catalog::APP_ID,
            std::env::var("LILT_PROBE_GROUP")
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0)
        )
    }
    #[cfg(not(feature = "probe"))]
    {
        lilt::catalog::APP_ID.to_owned()
    }
}

pub(super) fn layout_height(hits: &Hits) -> u32 {
    panel_height(hits.iter().flatten().count())
}

pub(super) fn panel_height(count: usize) -> u32 {
    if count > 0 {
        draw::HEADER + 1 + draw::LIST_PAD + draw::LIST_BOTTOM + count as u32 * draw::ROW
    } else {
        draw::HEADER + 1 + draw::MESSAGE_HEIGHT
    }
}

pub(super) fn delete_last_word(query: &mut String) {
    let end = query.trim_end().len();
    let boundary = query[..end]
        .char_indices()
        .rev()
        .find(|&(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| index + character.len_utf8());
    query.truncate(boundary);
}

/// Insert typed or pasted text into the single-line query. Pasting maps line
/// breaks and tabs to spaces, skips other controls and never exceeds the query
/// limit. Returns true when the query changed.
pub(super) fn insert_query_text(
    query: &mut String,
    selected: &mut bool,
    text: &str,
    paste: bool,
) -> bool {
    let mut changed = false;
    let mut replace = *selected;
    for raw in text.chars() {
        let character = if paste && matches!(raw, '\n' | '\r' | '\t') {
            ' '
        } else if raw.is_control() {
            continue;
        } else {
            raw
        };
        if replace {
            query.clear();
            *selected = false;
            replace = false;
            changed = true;
        }
        if query.chars().count() >= lilt::search::MAX_QUERY {
            break;
        }
        query.push(character);
        changed = true;
    }
    changed
}

pub(super) fn pick_paste_mime(mime_types: &[String]) -> Option<String> {
    for supported in PASTE_MIME_TYPES {
        if let Some(found) = mime_types
            .iter()
            .find(|mime| mime.eq_ignore_ascii_case(supported))
        {
            return Some(found.clone());
        }
    }
    mime_types
        .iter()
        .find(|mime| mime.to_ascii_lowercase().starts_with("text/plain"))
        .cloned()
}

/// Result of interpreting one key event against the query editor. Keeping this
/// independent of Wayland state lets layout/compose tests exercise the exact
/// editing rules without opening a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyAction {
    Ignore,
    Dismiss,
    Navigate(isize),
    Launch,
    LaunchResult(usize),
    LaunchLast,
    Paste,
    ToggleTheme,
    Edited,
    SelectionChanged,
    CaretReset,
}

/// Map top-row and keypad digit keysyms to their numeric value.
pub(super) fn digit_key(keysym: Keysym) -> Option<u8> {
    let raw = keysym.raw();
    match raw {
        0x30..=0x39 => Some((raw - 0x30) as u8),
        0xffb0..=0xffb9 => Some((raw - 0xffb0) as u8),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn query_key_action(
    query: &mut String,
    query_selected: &mut bool,
    modifiers: Modifiers,
    keysym: Keysym,
    text: Option<&str>,
    repeat: bool,
) -> KeyAction {
    if keysym == Keysym::Escape {
        return if repeat {
            KeyAction::Ignore
        } else {
            KeyAction::Dismiss
        };
    }
    if keysym == Keysym::Up || keysym == Keysym::KP_Up {
        return KeyAction::Navigate(-1);
    }
    if keysym == Keysym::Down || keysym == Keysym::KP_Down {
        return KeyAction::Navigate(1);
    }
    if keysym == Keysym::Return || keysym == Keysym::KP_Enter {
        return if repeat {
            KeyAction::Ignore
        } else {
            KeyAction::Launch
        };
    }
    if modifiers.alt
        && !modifiers.ctrl
        && !modifiers.logo
        && let Some(digit) = digit_key(keysym)
    {
        return if repeat {
            KeyAction::Ignore
        } else if digit == 0 {
            KeyAction::LaunchLast
        } else {
            KeyAction::LaunchResult(usize::from(digit - 1))
        };
    }
    let ctrl = modifiers.ctrl && !modifiers.alt && !modifiers.logo;
    if ctrl {
        if keysym == Keysym::j || keysym == Keysym::J {
            return KeyAction::Navigate(1);
        }
        if keysym == Keysym::k || keysym == Keysym::K {
            return KeyAction::Navigate(-1);
        }
        if keysym == Keysym::a || keysym == Keysym::A {
            if !query.is_empty() && !*query_selected {
                *query_selected = true;
                return KeyAction::SelectionChanged;
            }
            return KeyAction::Ignore;
        }
        if keysym == Keysym::u || keysym == Keysym::U {
            *query_selected = false;
            if !query.is_empty() {
                query.clear();
                return KeyAction::Edited;
            }
            return KeyAction::Ignore;
        }
        if keysym == Keysym::w
            || keysym == Keysym::W
            || keysym == Keysym::BackSpace
            || keysym == Keysym::Delete
        {
            let length = query.len();
            if *query_selected {
                query.clear();
            } else if keysym != Keysym::Delete {
                delete_last_word(query);
            }
            *query_selected = false;
            return if query.len() != length {
                KeyAction::Edited
            } else {
                KeyAction::CaretReset
            };
        }
        if keysym == Keysym::v || keysym == Keysym::V {
            return if repeat {
                KeyAction::Ignore
            } else {
                KeyAction::Paste
            };
        }
        if keysym == Keysym::s || keysym == Keysym::S {
            return if repeat {
                KeyAction::Ignore
            } else {
                KeyAction::ToggleTheme
            };
        }
    }
    if keysym == Keysym::BackSpace || keysym == Keysym::Delete {
        if *query_selected {
            let had_query = !query.is_empty();
            *query_selected = false;
            if had_query {
                query.clear();
                return KeyAction::Edited;
            }
        } else if keysym == Keysym::BackSpace && query.pop().is_some() {
            return KeyAction::Edited;
        }
        return KeyAction::Ignore;
    }
    let modifiers_active = modifiers.ctrl || modifiers.alt || modifiers.logo;
    let Some(text) = text else {
        return KeyAction::Ignore;
    };
    if modifiers_active {
        return KeyAction::Ignore;
    }
    if insert_query_text(query, query_selected, text, false) {
        KeyAction::Edited
    } else {
        KeyAction::Ignore
    }
}

pub(super) fn visible_index(hits: &Hits, slot: usize) -> Option<usize> {
    hits.get(slot).copied().flatten()
}

/// Actions produced by one pointer event over the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerAction {
    None,
    Select(usize),
    Launch(usize),
}

/// Map a surface-local pointer position to a visible result row. Geometry
/// matches the selected-row rectangle in `draw::Renderer::render` (logical
/// surface units, independent of the output scale factor).
pub(super) fn row_at_point(hits: &Hits, x: f32, y: f32) -> Option<usize> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let top = (draw::HEADER + 1 + draw::LIST_PAD) as f32;
    if y < top {
        return None;
    }
    let relative = y - top;
    let slot = (relative / draw::ROW as f32).floor() as usize;
    if slot >= hits.iter().flatten().count() {
        return None;
    }
    let within_row = relative - slot as f32 * draw::ROW as f32;
    if !(1.0..(draw::ROW as f32 - 1.0)).contains(&within_row) {
        return None;
    }
    if !(draw::ROW_INSET..(draw::WIDTH as f32 - draw::ROW_INSET)).contains(&x) {
        return None;
    }
    Some(slot)
}

/// Platform-neutral pointer buttons. X11 button 1 / Wayland BTN_LEFT maps to
/// `Left`; all other buttons produce `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerButton {
    Left,
    Other,
}

/// Pure pointer state transition: hover selects the row under the pointer, a
/// left press remembers its row, and the matching left release launches it.
/// Leaving the surface or releasing elsewhere cancels the press.
pub(super) fn pointer_action(
    pressed: &mut Option<usize>,
    hits: &Hits,
    x: f32,
    y: f32,
    kind: PointerKind,
) -> PointerAction {
    match kind {
        PointerKind::Leave => {
            *pressed = None;
            PointerAction::None
        }
        PointerKind::Enter => {
            *pressed = None;
            row_at_point(hits, x, y).map_or(PointerAction::None, PointerAction::Select)
        }
        PointerKind::Motion => {
            row_at_point(hits, x, y).map_or(PointerAction::None, PointerAction::Select)
        }
        PointerKind::Press(PointerButton::Left) => {
            let target = row_at_point(hits, x, y);
            *pressed = target;
            target.map_or(PointerAction::None, PointerAction::Select)
        }
        PointerKind::Release(PointerButton::Left) => {
            let target = row_at_point(hits, x, y);
            match ((*pressed).take(), target) {
                (Some(pressed_slot), Some(released_slot)) if pressed_slot == released_slot => {
                    PointerAction::Launch(pressed_slot)
                }
                _ => PointerAction::None,
            }
        }
        _ => PointerAction::None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerKind {
    Enter,
    Leave,
    Motion,
    Press(PointerButton),
    Release(PointerButton),
    Axis,
}

/// High-level result of processing a key through the shared editing rules.
/// Backends turn these into their own redraw, timer, clipboard and launch
/// operations while the query/selection semantics remain identical.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyOutcome {
    Ignore,
    Dismiss,
    Launch(usize),
    Paste,
    Redraw,
    Edited,
    SelectionChanged,
    CaretReset,
}

pub(super) struct App {
    pub(super) catalog: catalog::Catalog,
    pub(super) index: Index,
    pub(super) renderer: Option<draw::Renderer>,
    pub(super) icons: icons::Cache,
    pub(super) query: String,
    pub(super) query_selected: bool,
    pub(super) hits: Hits,
    pub(super) selected: usize,
    pub(super) failed: bool,
    pub(super) light: bool,
    pub(super) blur_active: bool,
    pub(super) caret_visible: bool,
    pub(super) resident: bool,
    pub(super) settings: crate::config::Settings,
    pub(super) app_id: String,
    pub(super) exit: bool,
    pub(super) fatal: Option<String>,
    pub(super) modifiers: Modifiers,
}

impl App {
    pub(super) fn new(resident: bool, rows: usize, app_id: String, icons: icons::Cache) -> Self {
        Self {
            catalog: catalog::Catalog::new(),
            index: Index::new(Vec::new()),
            renderer: None,
            icons,
            query: String::new(),
            query_selected: false,
            hits: [None; MAX_RESULTS],
            selected: 0,
            failed: false,
            light: crate::theme::light(),
            blur_active: false,
            caret_visible: true,
            resident,
            settings: crate::config::Settings {
                rows,
                ..Default::default()
            },
            app_id,
            exit: false,
            fatal: None,
            modifiers: Modifiers::default(),
        }
    }

    pub(super) fn refresh_hits(&mut self) {
        self.selected = 0;
        self.hits = if self.failed {
            [None; MAX_RESULTS]
        } else {
            self.index.top(&self.query, self.settings.rows)
        };
    }

    /// Reset query, selection and recoverable failure state for a fresh
    /// presentation. Backends cancel their own timers/listeners around this.
    pub(super) fn reset_query_state(&mut self) {
        self.query.clear();
        self.query_selected = false;
        self.failed = false;
        self.refresh_hits();
    }

    pub(super) fn mark_edited(&mut self) {
        self.failed = false;
        self.refresh_hits();
    }

    pub(super) fn empty_message(&self) -> &'static str {
        if self.failed {
            "Could not launch that application. Try again."
        } else if self.index.is_empty() && self.query.trim().is_empty() {
            "No visible applications found"
        } else {
            "No matching applications"
        }
    }

    pub(super) fn fail(&mut self, error: String) {
        if self.fatal.is_none() {
            self.fatal = Some(error);
        }
        self.exit = true;
    }

    /// Refresh the application list at most once per presentation, and only
    /// pay for parsing desktop files when their stamps actually changed.
    pub(super) fn reload_catalog(&mut self) {
        #[cfg(feature = "probe")]
        tick("catalog");
        let apps = self.catalog.refresh();
        self.icons.refresh(apps.is_some());
        if let Some(apps) = apps {
            self.index = Index::new(apps);
        }
        #[cfg(feature = "probe")]
        tick("catalog_indexed");
    }

    /// Load launch scores only when a panel opens. SQLite work and sorting
    /// happen once per presentation, never inside the search loop.
    pub(super) fn reload_history(&mut self) {
        #[cfg(feature = "probe")]
        tick("history_start");
        let scores = lilt::history::load_scores();
        self.index.apply_frecency(&scores);
        #[cfg(feature = "probe")]
        tick("history_loaded");
    }

    pub(super) fn frame_geometry(
        &self,
        scale: f32,
        shadow: draw::ShadowMargins,
    ) -> Result<(u32, u32, u32, usize), String> {
        frame_dimensions_with_shadow(&self.hits, scale, shadow)
    }

    pub(super) fn interpret_key(
        &mut self,
        keysym: Keysym,
        text: Option<&str>,
        repeat: bool,
    ) -> KeyOutcome {
        let action = query_key_action(
            &mut self.query,
            &mut self.query_selected,
            self.modifiers,
            keysym,
            text,
            repeat,
        );
        match action {
            KeyAction::Ignore => KeyOutcome::Ignore,
            KeyAction::Dismiss => KeyOutcome::Dismiss,
            KeyAction::Navigate(step) => {
                let count = self.hits.iter().flatten().count();
                if count == 0 {
                    return KeyOutcome::Ignore;
                }
                self.selected = (self.selected as isize + step).rem_euclid(count as isize) as usize;
                KeyOutcome::Redraw
            }
            KeyAction::Launch => self.visible_launch(self.selected),
            KeyAction::LaunchResult(slot) => self.visible_launch(slot),
            KeyAction::LaunchLast => self
                .hits
                .iter()
                .rposition(Option::is_some)
                .map_or(KeyOutcome::Ignore, |slot| self.visible_launch(slot)),
            KeyAction::Paste => KeyOutcome::Paste,
            KeyAction::ToggleTheme => {
                self.light = !self.light;
                crate::theme::remember(self.light);
                KeyOutcome::Redraw
            }
            KeyAction::Edited => {
                self.mark_edited();
                KeyOutcome::Edited
            }
            KeyAction::SelectionChanged => KeyOutcome::SelectionChanged,
            KeyAction::CaretReset => KeyOutcome::CaretReset,
        }
    }

    fn visible_launch(&self, slot: usize) -> KeyOutcome {
        if visible_index(&self.hits, slot).is_some() {
            KeyOutcome::Launch(slot)
        } else {
            KeyOutcome::Ignore
        }
    }

    /// Apply pasted text through the shared editor. Returns true when the
    /// query changed and the caller should restart its caret and redraw.
    pub(super) fn apply_paste(&mut self, text: &str) -> bool {
        if insert_query_text(&mut self.query, &mut self.query_selected, text, true) {
            self.mark_edited();
            true
        } else {
            false
        }
    }

    /// Select a visible result slot. Returns true only when the selection
    /// actually changed (so the backend can redraw).
    pub(super) fn select_slot(&mut self, slot: usize) -> bool {
        if slot >= self.hits.iter().flatten().count() || self.selected == slot {
            return false;
        }
        self.selected = slot;
        true
    }

    /// Render the shared panel into a premultiplied RGBA byte canvas. The
    /// caller owns memory/format/presentation, while geometry, palette,
    /// search state, fonts and icon caches stay identical across backends.
    pub(super) fn render_canvas(
        &mut self,
        canvas: &mut [u8],
        pixel_width: u32,
        pixel_height: u32,
        scale: f32,
        shadow: draw::ShadowMargins,
    ) -> Result<(), String> {
        let (height, expected_width, expected_height, expected) =
            self.frame_geometry(scale, shadow)?;
        if pixel_width != expected_width || pixel_height != expected_height {
            return Err("frame dimensions do not match panel scale".into());
        }
        if canvas.len() < expected {
            return Err("frame canvas is too small".into());
        }
        let message = self.empty_message();

        #[cfg(feature = "probe")]
        let init_start = Instant::now();
        if self.renderer.is_none() {
            self.renderer = Some(draw::Renderer::new()?);
        }
        #[cfg(feature = "probe")]
        if std::env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing renderer_init_us={}",
                init_start.elapsed().as_micros()
            );
        }
        let renderer = self.renderer.as_mut().expect("renderer initialized");
        let frame = draw::Frame {
            width: draw::WIDTH,
            height,
            scale,
            shadow,
            query: &self.query,
            query_selected: self.query_selected,
            caret_visible: self.caret_visible,
            hits: &self.hits,
            index: &self.index,
            selected: self.selected,
            message,
            light: self.light,
            glass_opacity: self.blur_active.then(|| self.settings.opacity(self.light)),
        };
        #[cfg(feature = "probe")]
        let draw_start = Instant::now();
        let mut pixmap = PixmapMut::from_bytes(&mut canvas[..expected], pixel_width, pixel_height)
            .ok_or_else(|| "invalid tiny-skia buffer".to_owned())?;
        renderer.render(&mut pixmap, &frame, &mut self.icons);
        #[cfg(feature = "probe")]
        if std::env::var_os("LILT_TIMING").is_some() {
            eprintln!("timing render_us={}", draw_start.elapsed().as_micros());
        }
        Ok(())
    }
}

/// Run one launch worker off the event loop and report completion through a
/// calloop channel. Both backends share helper invocation and history policy.
#[cfg(not(feature = "probe"))]
pub(super) fn spawn_launch_worker(
    app: catalog::App,
    activation_token: Option<String>,
    tx: Sender<Result<(), String>>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("lilt-launch".into())
        .spawn(move || {
            let result = catalog::launch_with_token(&app, activation_token.as_deref());
            if result.is_ok()
                && let Err(error) = lilt::history::record_launch(&app.id)
            {
                eprintln!("Lilt: {error}");
            }
            let _ = tx.send(result);
        })
        .map(|_| ())
        .map_err(|error| format!("Cannot start launch worker: {error}"))
}
