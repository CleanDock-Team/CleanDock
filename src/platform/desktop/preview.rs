//! On-demand live window previews. DWM composites directly into a small,
//! non-activating native popup over frosted glass; no screenshots or capture loop.
use super::appearance::AcrylicBackdrop;
use crate::preview_canvas::{Area, Canvas, Glyph, Ink};
use crate::types::AppWindow;
use image::{imageops, RgbaImage};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

const LEAVE_DELAY: Duration = Duration::from_millis(300);
const FADE: Duration = Duration::from_millis(150);
/// Corner radii in logical pixels.
const PANEL_RADIUS: f32 = 24.0;
const CARD_RADIUS: f32 = 16.0;
const PICTURE_RADIUS: f32 = 8.0;
/// More pages than this are shown as numbers instead of dots.
const MAX_DOTS: usize = 10;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
fn width(r: RECT) -> i32 {
    r.right - r.left
}
fn height(r: RECT) -> i32 {
    r.bottom - r.top
}
fn contains(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

#[derive(Clone)]
struct Layout {
    popup: RECT,
    bounds: RECT,
    local: RECT,
    cards: Vec<RECT>,
    images: Vec<RECT>,
    titles: Vec<RECT>,
    close_buttons: Vec<RECT>,
    minimize_buttons: Vec<RECT>,
    previous: RECT,
    next: RECT,
    page_label: RECT,
    app_icon: RECT,
    app_name: RECT,
    window_count: RECT,
    close_all: Option<RECT>,
    per_page: usize,
    pages: usize,
    scale: f32,
}
impl Layout {
    #[cfg(test)]
    fn new(bounds: RECT, anchor: RECT, count: usize, scale: f32) -> Option<Self> {
        Self::for_edge(
            bounds,
            anchor,
            count,
            scale,
            crate::settings::DockEdge::Bottom,
        )
    }

    fn for_edge(
        bounds: RECT,
        anchor: RECT,
        count: usize,
        scale: f32,
        edge: crate::settings::DockEdge,
    ) -> Option<Self> {
        use crate::settings::DockEdge;
        let px = |n: f32| (n * scale).round().max(1.) as i32;
        let margin = px(8.);
        let gap = px(10.);
        let usable_w = match edge {
            DockEdge::Left => bounds.right - anchor.right - margin - gap,
            DockEdge::Right => anchor.left - bounds.left - margin - gap,
            _ => width(bounds) - 2 * margin,
        };
        let usable_h = height(bounds) - 2 * margin;
        if count == 0 || usable_w < px(200.) || usable_h < px(80.) {
            return None;
        }
        let pad = px(14.);
        let spacing = px(12.);
        let card_w = px(260.).min(usable_w - 2 * pad);
        let per_page = (((usable_w - 2 * pad + spacing) / (card_w + spacing)).max(1) as usize)
            .min(count)
            .min(5);
        let pages = count.div_ceil(per_page);
        let button = px(26.);
        let footer = if pages > 1 { spacing + button } else { 0 };
        let header_h = px(36.);
        let top = spacing + header_h + spacing;
        let above = anchor.top - bounds.top - margin - gap;
        let below = bounds.bottom - anchor.bottom - margin - gap;
        let wanted = top + px(187.) + footer + pad;
        let use_above = above >= wanted || above >= below;
        let available = if edge.vertical() {
            usable_h
        } else if use_above {
            above
        } else {
            below
        };
        let card_h = (available - top - footer - pad).min(px(187.));
        let title_h = px(42.);
        if card_h < title_h + px(34.) {
            return None;
        }
        let w = pad * 2 + per_page as i32 * card_w + (per_page as i32 - 1) * spacing;
        let h = top + card_h + footer + pad;
        let (x, y) = match edge {
            DockEdge::Left | DockEdge::Right => (
                if edge == DockEdge::Left {
                    anchor.right + gap
                } else {
                    anchor.left - gap - w
                },
                ((anchor.top + anchor.bottom - h) / 2)
                    .clamp(bounds.top + margin, bounds.bottom - margin - h),
            ),
            _ => (
                ((anchor.left + anchor.right - w) / 2)
                    .clamp(bounds.left + margin, bounds.right - margin - w),
                if use_above {
                    anchor.top - gap - h
                } else {
                    anchor.bottom + gap
                },
            ),
        };
        let mut cards = Vec::with_capacity(per_page);
        let mut images = Vec::with_capacity(per_page);
        let mut titles = Vec::with_capacity(per_page);
        let mut close_buttons = Vec::with_capacity(per_page);
        let mut minimize_buttons = Vec::with_capacity(per_page);
        for n in 0..per_page {
            let left = pad + n as i32 * (card_w + spacing);
            let card = rect(left, top, left + card_w, top + card_h);
            cards.push(card);
            // Real buttons in the header, outside both the title and the live
            // DWM thumbnail, which always covers anything painted below it.
            let inner = px(10.);
            let y = top + px(8.);
            let close = rect(
                card.right - inner - button,
                y,
                card.right - inner,
                y + button,
            );
            close_buttons.push(close);
            let minimize = rect(
                close.left - px(2.) - button,
                y,
                close.left - px(2.),
                y + button,
            );
            minimize_buttons.push(minimize);
            titles.push(rect(
                left + inner + px(26.),
                y,
                minimize.left - px(4.),
                y + button,
            ));
            images.push(rect(
                left + inner,
                top + title_h,
                card.right - inner,
                card.bottom - inner,
            ));
        }
        let fy = top + card_h + spacing;
        let dots = if pages > MAX_DOTS {
            px(64.)
        } else {
            px(6.) + px(12.) * pages as i32
        };
        let page_label = rect((w - dots) / 2, fy, (w - dots) / 2 + dots, fy + button);
        let close_all = (count > 1).then(|| {
            let y = spacing + (header_h - px(30.)) / 2;
            rect(w - pad - px(98.), y, w - pad, y + px(30.))
        });
        let text_left = pad + px(42.);
        let text_right = close_all.map_or(w - pad, |r| r.left - px(8.));
        Some(Self {
            popup: rect(x, y, x + w, y + h),
            bounds,
            local: rect(0, 0, w, h),
            cards,
            images,
            titles,
            close_buttons,
            minimize_buttons,
            previous: rect(
                page_label.left - spacing - button,
                fy,
                page_label.left - spacing,
                fy + button,
            ),
            next: rect(
                page_label.right + spacing,
                fy,
                page_label.right + spacing + button,
                fy + button,
            ),
            page_label,
            app_icon: rect(
                pad + px(4.),
                spacing + px(4.),
                pad + px(32.),
                spacing + px(32.),
            ),
            app_name: rect(text_left, spacing, text_right, spacing + px(20.)),
            window_count: rect(text_left, spacing + px(19.), text_right, spacing + header_h),
            close_all,
            per_page,
            pages,
            scale,
        })
    }
}

/// Fit the full source window into the allotted space, preserving its aspect ratio.
fn fit(area: RECT, source: SIZE) -> RECT {
    if source.cx <= 0 || source.cy <= 0 {
        return area;
    }
    let scale = (width(area) as f64 / source.cx as f64).min(height(area) as f64 / source.cy as f64);
    let w = (source.cx as f64 * scale).round().max(1.) as i32;
    let h = (source.cy as f64 * scale).round().max(1.) as i32;
    let x = area.left + (width(area) - w) / 2;
    let y = area.top + (height(area) - h) / 2;
    rect(x, y, x + w, y + h)
}

/// Split `area` into rectangles that leave its rounded corners and `hole` free.
/// DWM only draws rectangles and always on top of what the window paints.
fn pieces(area: RECT, radius: i32, hole: Option<RECT>) -> Vec<RECT> {
    let r = radius.min(width(area) / 2).min(height(area) / 2).max(0);
    let hole = hole.filter(|h| {
        h.left > area.left + r
            && h.right < area.right - r
            && h.top > area.top
            && h.bottom < area.bottom
    });
    let corner = |y: i32| {
        let edge = (y - area.top).min(area.bottom - 1 - y);
        if edge >= r {
            return 0;
        }
        let rise = (r - edge) as f32 - 0.5;
        (r as f32 - ((r * r) as f32 - rise * rise).max(0.0).sqrt()).round() as i32
    };
    let holed = |y: i32| hole.is_some_and(|h| y >= h.top && y < h.bottom);
    let mut out = Vec::new();
    let mut y = area.top;
    while y < area.bottom {
        let (side, split) = (corner(y), holed(y));
        let start = y;
        while y < area.bottom && corner(y) == side && holed(y) == split {
            y += 1;
        }
        let (left, right) = (area.left + side, area.right - side);
        match hole.filter(|_| split) {
            Some(h) => {
                out.push(rect(left, start, h.left, y));
                out.push(rect(h.right, start, right, y));
            }
            None => out.push(rect(left, start, right, y)),
        }
    }
    out
}

/// One rectangle of a live window picture.
struct Thumbnail {
    id: isize,
    opacity: f32,
}
impl Thumbnail {
    /// All rectangles of one window's picture, or none if it has no picture.
    fn window(
        destination: HWND,
        window: isize,
        area: RECT,
        radius: i32,
        hole: Option<RECT>,
        opacity: f32,
    ) -> Vec<Self> {
        let source = HWND(window as *mut c_void);
        if !unsafe { IsWindow(source).as_bool() } {
            return Vec::new();
        }
        let register = || {
            // SAFETY: both windows are live; the id is released on drop.
            unsafe { DwmRegisterThumbnail(destination, source) }
                .ok()
                .map(|id| Self { id, opacity })
        };
        let Some(first) = register() else {
            return Vec::new();
        };
        let size = match unsafe { DwmQueryThumbnailSourceSize(first.id) } {
            Ok(size) if size.cx > 0 && size.cy > 0 => size,
            _ => return Vec::new(),
        };
        let whole = fit(area, size);
        let across = |x: i32| {
            ((x - whole.left) as f64 * size.cx as f64 / width(whole).max(1) as f64).round() as i32
        };
        let down = |y: i32| {
            ((y - whole.top) as f64 * size.cy as f64 / height(whole).max(1) as f64).round() as i32
        };
        let mut spare = Some(first);
        let mut out = Vec::new();
        for piece in pieces(whole, radius, hole) {
            let Some(thumb) = spare.take().or_else(register) else {
                return Vec::new();
            };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: piece,
                rcSource: rect(
                    across(piece.left),
                    down(piece.top),
                    across(piece.right),
                    down(piece.bottom),
                ),
                opacity: 0,
                fVisible: BOOL(1),
                fSourceClientAreaOnly: BOOL(0),
            };
            if unsafe { DwmUpdateThumbnailProperties(thumb.id, &props) }.is_err() {
                return Vec::new();
            }
            out.push(thumb);
        }
        out
    }

    fn fade(&self, opacity: f32) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_OPACITY,
            opacity: (self.opacity * opacity * 255.0).round().clamp(0.0, 255.0) as u8,
            ..Default::default()
        };
        // SAFETY: the id stays registered for the lifetime of `self`.
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.id, &props);
        }
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.id);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Window(isize),
    Close(isize),
    Minimize(isize),
    CloseAll,
    Previous,
    Next,
}
struct Content {
    layout: Layout,
    windows: Vec<AppWindow>,
    available: Vec<bool>,
    page: usize,
    light: bool,
    name: String,
    /// App artwork for the header and for the cards.
    artwork: Option<(RgbaImage, RgbaImage)>,
}
impl Content {
    fn visible(&self) -> &[AppWindow] {
        let start = self.page * self.layout.per_page;
        &self.windows[start..(start + self.layout.per_page).min(self.windows.len())]
    }
    fn matches_windows(&self, windows: &[AppWindow]) -> bool {
        self.windows.len() == windows.len()
            && self
                .windows
                .iter()
                .all(|old| windows.iter().any(|new| old == new))
    }

    fn needs_reflow(&self, bounds: RECT, count: usize, scale: f32) -> bool {
        self.windows.len() != count
            || (self.layout.scale - scale).abs() > 0.01
            || self.layout.bounds != bounds
    }

    fn hit(&self, point: POINT) -> Option<Hit> {
        for (i, window) in self.visible().iter().enumerate() {
            // Closing takes precedence over activating the containing card.
            if contains(self.layout.close_buttons[i], point) {
                return Some(Hit::Close(window.hwnd));
            }
            if contains(self.layout.minimize_buttons[i], point) {
                return Some(Hit::Minimize(window.hwnd));
            }
            if contains(self.layout.cards[i], point) {
                return Some(Hit::Window(window.hwnd));
            }
        }
        if self.layout.close_all.is_some_and(|r| contains(r, point)) {
            return Some(Hit::CloseAll);
        }
        if self.page > 0 && contains(self.layout.previous, point) {
            return Some(Hit::Previous);
        }
        if self.page + 1 < self.layout.pages && contains(self.layout.next, point) {
            return Some(Hit::Next);
        }
        None
    }
}

#[derive(Default)]
struct State {
    content: RefCell<Option<Content>>,
    hovered: Cell<Option<Hit>>,
    pressed: Cell<Option<Hit>>,
    event: Cell<Option<Hit>>,
    /// Finished drawing at full opacity, reused while fading.
    drawing: RefCell<Option<Canvas>>,
    opacity: Cell<f32>,
    closing: Cell<bool>,
    /// The glass behind this window, if it is showing.
    glass: Cell<Option<HWND>>,
}

struct Colors {
    glass: Ink,
    solid: Ink,
    rim: Ink,
    card: Ink,
    card_hover: Ink,
    card_edge: Ink,
    accent: Ink,
    text: Ink,
    subtle: Ink,
    control: Ink,
    control_hover: Ink,
    danger: Ink,
    picture: Ink,
}
const WHITE: Ink = Ink(255, 255, 255, 1.0);

fn colors(light: bool) -> Colors {
    if light {
        Colors {
            glass: Ink(242, 242, 242, 0.35),
            solid: Ink(242, 242, 242, 0.97),
            rim: Ink(255, 255, 255, 0.8),
            card: Ink(255, 255, 255, 0.5),
            card_hover: Ink(255, 255, 255, 0.88),
            card_edge: Ink(0, 0, 0, 0.1),
            accent: Ink(80, 80, 80, 1.0),
            text: Ink(32, 32, 32, 1.0),
            subtle: Ink(32, 32, 32, 0.88),
            control: Ink(0, 0, 0, 0.08),
            control_hover: Ink(0, 0, 0, 0.16),
            danger: Ink(220, 53, 60, 1.0),
            picture: Ink(0, 0, 0, 0.08),
        }
    } else {
        Colors {
            glass: Ink(28, 28, 28, 0.35),
            solid: Ink(28, 28, 28, 0.97),
            rim: Ink(255, 255, 255, 0.25),
            card: Ink(217, 217, 217, 0.18),
            card_hover: Ink(217, 217, 217, 0.26),
            card_edge: Ink(255, 255, 255, 0.1),
            accent: Ink(217, 217, 217, 1.0),
            text: Ink(255, 255, 255, 1.0),
            subtle: Ink(255, 255, 255, 0.88),
            control: Ink(255, 255, 255, 0.1),
            control_hover: Ink(255, 255, 255, 0.2),
            danger: Ink(229, 72, 77, 1.0),
            picture: Ink(0, 0, 0, 0.28),
        }
    }
}

fn area(r: RECT) -> Area {
    Area(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
}
fn center(r: RECT) -> (f32, f32) {
    (
        (r.left + r.right) as f32 / 2.0,
        (r.top + r.bottom) as f32 / 2.0,
    )
}

/// Where the "Minimized" label sits on a picture. Live pictures leave it free.
fn minimized_label(image: RECT, scale: f32) -> RECT {
    let (cx, cy) = center(image);
    let (w, h) = (54.0 * scale, 13.0 * scale);
    rect(
        (cx - w).round() as i32,
        (cy - h).round() as i32,
        (cx + w).round() as i32,
        (cy + h).round() as i32,
    )
}

/// App artwork no larger than the preview header ever needs.
pub fn small_artwork(size: [usize; 2], rgba: &[u8]) -> Option<RgbaImage> {
    const EDGE: u32 = 84;
    let art = RgbaImage::from_raw(size[0] as u32, size[1] as u32, rgba.to_vec())?;
    if art.width() <= EDGE && art.height() <= EDGE {
        return Some(art);
    }
    Some(imageops::resize(
        &art,
        EDGE,
        EDGE,
        imageops::FilterType::Triangle,
    ))
}

/// Memory bitmap used for GDI text and for the final copy to the window.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}
impl Surface {
    fn new(window: HDC, width: i32, height: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: every handle is checked and released here or in `drop`;
        // `bits` stays valid for as long as `bitmap` exists.
        unsafe {
            let dc = CreateCompatibleDC(window);
            if dc.0.is_null() {
                return None;
            }
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00ff_ffff));
            Some(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the section holds exactly width * height 32-bit pixels, and
        // GdiFlush finishes pending drawing before they are touched.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
        }
    }

    /// GDI drops transparency, so draw white on black and use it as a mask.
    fn text(&mut self, canvas: &mut Canvas, label: &str, r: RECT, style: TextStyle, ink: Ink) {
        let r = rect(
            r.left.max(0),
            r.top.max(0),
            r.right.min(self.width),
            r.bottom.min(self.height),
        );
        if width(r) <= 0 || height(r) <= 0 || label.is_empty() {
            return;
        }
        self.pixels().fill(0);
        let mut font = LOGFONTW {
            lfHeight: -style.size.round().max(1.0) as i32,
            lfWeight: 400,
            lfQuality: ANTIALIASED_QUALITY,
            ..Default::default()
        };
        // Asking Segoe UI for a heavier weight gives its much wider bold.
        let face = if style.bold {
            "Segoe UI Semibold"
        } else {
            "Segoe UI"
        };
        for (d, s) in font.lfFaceName.iter_mut().zip(face.encode_utf16()) {
            *d = s;
        }
        let mut utf16: Vec<u16> = label.encode_utf16().collect();
        let mut bounds = r;
        // SAFETY: the font is deselected before it is deleted.
        unsafe {
            let font = CreateFontIndirectW(&font);
            let old = SelectObject(
                self.dc,
                if font.0.is_null() {
                    GetStockObject(DEFAULT_GUI_FONT)
                } else {
                    HGDIOBJ(font.0)
                },
            );
            DrawTextW(
                self.dc,
                &mut utf16,
                &mut bounds,
                style.align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            if !font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
        }
        let stride = self.width;
        let mask = self.pixels();
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                let coverage = (mask[(y * stride + x) as usize] >> 8) & 0xff;
                canvas.blend(x, y, ink, coverage as f32 / 255.0);
            }
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

#[derive(Clone, Copy)]
struct TextStyle {
    size: f32,
    bold: bool,
    align: DRAW_TEXT_FORMAT,
}

fn draw(content: &Content, hovered: Option<Hit>, glass: bool, surface: &mut Surface) -> Canvas {
    let l = &content.layout;
    let s = l.scale;
    let ink = colors(content.light);
    let mut canvas = Canvas::new(width(l.local) as usize, height(l.local) as usize);
    let c = &mut canvas;
    let text = |size: f32, bold: bool, align| TextStyle {
        size: size * s,
        bold,
        align,
    };
    let panel = area(l.local);
    c.fill(
        panel,
        PANEL_RADIUS * s,
        if glass { ink.glass } else { ink.solid },
    );
    c.stroke(panel, PANEL_RADIUS * s, s.max(1.0), ink.rim);

    match &content.artwork {
        Some((large, _)) => c.image(l.app_icon.left, l.app_icon.top, large),
        None => c.fill(area(l.app_icon), 7.0 * s, ink.control_hover),
    }
    surface.text(
        c,
        &content.name,
        l.app_name,
        text(14.0, true, DT_LEFT),
        ink.text,
    );
    let count = content.windows.len();
    let label = format!("{count} window{}", if count == 1 { "" } else { "s" });
    surface.text(
        c,
        &label,
        l.window_count,
        text(12.0, false, DT_LEFT),
        ink.subtle,
    );
    if let Some(r) = l.close_all {
        let hot = hovered == Some(Hit::CloseAll);
        let fg = if hot { WHITE } else { ink.text };
        c.fill(
            area(r),
            10.0 * s,
            if hot { ink.danger } else { ink.control },
        );
        c.glyph(
            Glyph::CloseAll,
            r.left as f32 + 18.0 * s,
            center(r).1,
            16.0 * s,
            fg,
        );
        let label = rect(r.left + (32.0 * s) as i32, r.top, r.right, r.bottom);
        surface.text(c, "Close all", label, text(12.0, true, DT_LEFT), fg);
    }

    for (i, window) in content.visible().iter().enumerate() {
        let r = l.cards[i];
        let close_hot = hovered == Some(Hit::Close(window.hwnd));
        let minimize_hot = hovered == Some(Hit::Minimize(window.hwnd));
        let hot = close_hot || minimize_hot || hovered == Some(Hit::Window(window.hwnd));
        let radius = CARD_RADIUS * s;
        c.fill(area(r), radius, if hot { ink.card_hover } else { ink.card });
        if hot {
            c.stroke(area(r), radius, 1.5 * s, ink.accent);
        } else {
            c.stroke(area(r), radius, s.max(1.0), ink.card_edge);
        }

        let title = l.titles[i];
        if let Some((_, small)) = &content.artwork {
            let y = center(title).1 - small.height() as f32 / 2.0;
            c.image(l.images[i].left, y.round() as i32, small);
        }
        surface.text(c, &window.title, title, text(13.0, true, DT_LEFT), ink.text);

        let quiet = if hot { ink.text } else { ink.subtle };
        let (minimize, close) = (l.minimize_buttons[i], l.close_buttons[i]);
        if minimize_hot {
            c.fill(area(minimize), 8.0 * s, ink.control_hover);
        }
        if close_hot {
            c.fill(area(close), 8.0 * s, ink.danger);
        }
        let (x, y) = center(minimize);
        c.glyph(Glyph::Minimize, x, y, 16.0 * s, quiet);
        let (x, y) = center(close);
        c.glyph(
            Glyph::Close,
            x,
            y,
            16.0 * s,
            if close_hot { WHITE } else { quiet },
        );

        let image = l.images[i];
        c.fill(area(image), PICTURE_RADIUS * s, ink.picture);
        let (cx, cy) = center(image);
        if !content.available.get(i).copied().unwrap_or(false) {
            c.glyph(Glyph::NoPreview, cx, cy - 12.0 * s, 26.0 * s, ink.subtle);
            let label = rect(
                image.left + 4,
                (cy + 4.0 * s) as i32,
                image.right - 4,
                (cy + 28.0 * s) as i32,
            );
            let message = if window.current_desktop {
                "Preview unavailable"
            } else {
                "On another virtual desktop"
            };
            surface.text(c, message, label, text(12.0, false, DT_CENTER), ink.subtle);
        } else if window.minimized {
            let label = minimized_label(image, s);
            c.fill(area(label), 13.0 * s, Ink(15, 18, 26, 0.86));
            c.glyph(
                Glyph::Minimized,
                label.left as f32 + 18.0 * s,
                cy,
                14.0 * s,
                WHITE,
            );
            let words = rect(
                label.left + (30.0 * s) as i32,
                label.top,
                label.right,
                label.bottom,
            );
            surface.text(c, "Minimized", words, text(12.0, true, DT_LEFT), WHITE);
        }
    }

    if l.pages > 1 {
        for (r, hit, glyph, enabled) in [
            (l.previous, Hit::Previous, Glyph::Previous, content.page > 0),
            (l.next, Hit::Next, Glyph::Next, content.page + 1 < l.pages),
        ] {
            if enabled {
                let hot = hovered == Some(hit);
                let fill = if hot { ink.control_hover } else { ink.control };
                c.fill(area(r), 8.0 * s, fill);
            }
            let (x, y) = center(r);
            let mut fg = ink.text;
            if !enabled {
                fg.3 *= 0.35;
            }
            c.glyph(glyph, x, y, 16.0 * s, fg);
        }
        if l.pages > MAX_DOTS {
            let label = format!("{} / {}", content.page + 1, l.pages);
            surface.text(
                c,
                &label,
                l.page_label,
                text(12.0, false, DT_CENTER),
                ink.subtle,
            );
        } else {
            let cy = center(l.page_label).1;
            let mut x = l.page_label.left as f32;
            for page in 0..l.pages {
                let current = page == content.page;
                let w = if current { 18.0 * s } else { 6.0 * s };
                let mut fill = if current { ink.accent } else { ink.subtle };
                if !current {
                    fill.3 *= 0.55;
                }
                c.fill(Area(x, cy - 3.0 * s, x + w, cy + 3.0 * s), 3.0 * s, fill);
                x += w + 6.0 * s;
            }
        }
    }
    canvas
}

/// Discard the finished drawing and paint again.
fn redraw(hwnd: HWND, state: &State) {
    if let Ok(mut drawing) = state.drawing.try_borrow_mut() {
        *drawing = None;
    }
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Hide the preview and its glass in the same moment.
unsafe fn conceal(hwnd: HWND, state: &State) {
    let _ = ShowWindow(hwnd, SW_HIDE);
    if let Some(glass) = state.glass.get() {
        let _ = ShowWindow(glass, SW_HIDE);
    }
}

unsafe fn paint(hwnd: HWND, state: &State) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    if let (Ok(content), Ok(mut drawing)) =
        (state.content.try_borrow(), state.drawing.try_borrow_mut())
    {
        if let Some(c) = content.as_ref() {
            let (w, h) = (width(c.layout.local), height(c.layout.local));
            if let Some(mut surface) = Surface::new(dc, w, h) {
                let canvas = drawing.get_or_insert_with(|| {
                    draw(
                        c,
                        state.hovered.get(),
                        state.glass.get().is_some(),
                        &mut surface,
                    )
                });
                let pixels = canvas.faded(state.opacity.get());
                surface.pixels().copy_from_slice(&pixels);
                let _ = BitBlt(dc, 0, 0, w, h, surface.dc, 0, 0, SRCCOPY);
            }
        }
    }
    let _ = EndPaint(hwnd, &ps);
}

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
    if let Some(state) = ptr.as_ref() {
        let hit = || {
            if state.closing.get() {
                return None;
            }
            state
                .content
                .try_borrow()
                .ok()
                .and_then(|c| c.as_ref().and_then(|c| c.hit(point(lparam))))
        };
        match msg {
            WM_PAINT => {
                paint(hwnd, state);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let next = hit();
                if state.hovered.replace(next) != next {
                    redraw(hwnd, state);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                state.pressed.set(hit());
                redraw(hwnd, state);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let selected = state.pressed.take();
                if selected.is_some() && selected == hit() {
                    let window = match selected {
                        Some(Hit::Close(target) | Hit::Minimize(target) | Hit::Window(target)) => {
                            state.content.try_borrow().ok().and_then(|content| {
                                content.as_ref().and_then(|c| {
                                    c.visible().iter().find(|w| w.hwnd == target).cloned()
                                })
                            })
                        }
                        _ => None,
                    };
                    match selected {
                        Some(Hit::Close(_)) => {
                            // Normal WM_CLOSE: the application can prompt to
                            // save changes. Never kill the process or activate
                            // the window as a side effect of the close click.
                            if let Some(window) = window.as_ref() {
                                super::shell::close_window(window);
                            }
                            // Keep the other previews open; the existing
                            // window snapshot refresh removes the closed card.
                        }
                        Some(Hit::CloseAll) => {
                            // The same normal close request for each window of
                            // this app; any of them may ask to save first.
                            let all = state
                                .content
                                .try_borrow()
                                .ok()
                                .and_then(|c| c.as_ref().map(|c| c.windows.clone()));
                            for window in all.iter().flatten() {
                                super::shell::close_window(window);
                            }
                        }
                        Some(Hit::Minimize(_)) => {
                            if let Some(window) = window.as_ref() {
                                super::shell::minimize_window(window);
                            }
                        }
                        Some(Hit::Window(_)) => {
                            state.event.set(selected);
                            // Activate on the actual click, retaining foreground
                            // activation permission from Windows.
                            conceal(hwnd, state);
                            if let Some(window) = window.as_ref() {
                                super::shell::activate_window(window);
                            }
                        }
                        Some(Hit::Previous | Hit::Next) => state.event.set(selected),
                        None => {}
                    }
                }
                redraw(hwnd, state);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = (wparam.0 >> 16) as i16;
                if delta != 0 {
                    state
                        .event
                        .set(Some(if delta > 0 { Hit::Previous } else { Hit::Next }));
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                // This tool window is owned by the dock and is only hidden here.
                conceal(hwnd, state);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Coordinates are physical screen pixels, including negative monitor origins.
pub struct Target<'a> {
    pub key: &'a str,
    pub name: &'a str,
    /// Premultiplied app icon.
    pub artwork: Option<&'a Arc<RgbaImage>>,
    pub windows: &'a [AppWindow],
    pub icon: RECT,
    pub anchor: RECT,
    pub edge: crate::settings::DockEdge,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub light: bool,
    pub blur: bool,
    pub animate: bool,
}

pub struct Preview {
    hwnd: HWND,
    glass: AcrylicBackdrop,
    style: Style,
    fade_started: Option<Instant>,
    state: Box<State>,
    thumbnails: Vec<Thumbnail>,
    group: Option<String>,
    pending: Option<(String, Instant)>,
    requested: Option<String>,
    blocked: Option<String>,
    last_inside: Instant,
}
impl Preview {
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(),
            glass: AcrylicBackdrop::with_wallpaper(super::appearance::PANEL_WALLPAPER_SHARE),
            style: Style {
                light: false,
                blur: false,
                animate: false,
            },
            fade_started: None,
            state: Box::new(State::default()),
            thumbnails: Vec::new(),
            group: None,
            pending: None,
            requested: None,
            blocked: None,
            last_inside: Instant::now(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.group.is_some()
    }

    pub fn request(&mut self, key: &str) {
        self.requested = Some(key.to_owned());
        self.blocked = None;
    }

    pub fn dismiss(&mut self) {
        if let Some(key) = self
            .group
            .clone()
            .or_else(|| self.pending.as_ref().map(|(k, _)| k.clone()))
        {
            self.blocked = Some(key);
        }
        self.pending = None;
        self.requested = None;
        self.hide();
    }

    fn hide(&mut self) {
        if !self.hwnd.0.is_null() && unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.glass.hide();
        self.fade_started = None;
        self.state.closing.set(false);
        self.state.glass.set(None);
        *self.state.drawing.borrow_mut() = None;
        self.thumbnails.clear();
        self.group = None;
        *self.state.content.borrow_mut() = None;
        self.state.hovered.set(None);
        self.state.pressed.set(None);
        self.state.event.set(None);
    }

    /// True while fading, when frames should follow the display's pace.
    pub fn fading(&self) -> bool {
        self.fade_started.is_some()
    }

    /// Fade out what is on screen. It stops reacting to the mouse at once.
    fn close(&mut self) {
        if !self.style.animate || !self.is_open() {
            self.hide();
            return;
        }
        self.group = None;
        self.state.closing.set(true);
        self.state.hovered.set(None);
        self.state.pressed.set(None);
        self.fade_started = Some(Instant::now());
    }

    fn step_fade(&mut self) {
        let Some(started) = self.fade_started else {
            return;
        };
        let t = (started.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
        let closing = self.state.closing.get();
        if t >= 1.0 && closing {
            self.hide();
            return;
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        self.set_opacity(if closing { 1.0 - eased } else { eased });
        if t >= 1.0 {
            self.fade_started = None;
        }
    }

    /// Pictures, controls and glass always change together.
    fn set_opacity(&mut self, opacity: f32) {
        self.state.opacity.set(opacity);
        for thumbnail in &self.thumbnails {
            thumbnail.fade(opacity);
        }
        self.place_glass();
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
            let _ = UpdateWindow(self.hwnd);
        }
    }

    /// Keep the frosted glass right behind this window.
    fn place_glass(&mut self) {
        let place = self
            .state
            .content
            .borrow()
            .as_ref()
            .map(|c| (c.layout.popup, c.layout.scale, c.light));
        let shown = match place {
            Some((popup, scale, light)) if self.style.blur => {
                self.glass.set_tint(crate::controls::QUICK_TINT);
                self.glass
                    .set_blur_sigma(Some(crate::controls::QUICK_BLUR_SIGMA));
                self.glass
                    .set_opacity(self.state.opacity.get() * crate::controls::QUICK_BLUR);
                self.glass.show(
                    self.hwnd,
                    popup.left,
                    popup.top,
                    width(popup),
                    height(popup),
                    (2.0 * PANEL_RADIUS * scale).round() as i32,
                    light,
                )
            }
            _ => {
                self.glass.hide();
                false
            }
        };
        let glass = self.glass.window().filter(|_| shown);
        if self.state.glass.replace(glass) != glass {
            // Without glass the panel paints itself nearly solid instead.
            redraw(self.hwnd, &self.state);
        }
    }

    fn ensure_window(&mut self, dock: HWND) -> bool {
        if !self.hwnd.0.is_null() {
            return true;
        }
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return false;
            };
            let instance = HINSTANCE(module.0);
            let class = w!("DesktopUI.LiveWindowPreviews");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class,
                w!("DesktopUI window previews"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                dock,
                None,
                instance,
                None,
            ) else {
                return false;
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*self.state as *const State) as isize);
            self.hwnd = hwnd;
            // The panel paints its own smooth corners.
            let square = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&square as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            // An empty blur region adds no blur, but makes DWM respect the
            // transparency of the painted pixels.
            let nothing = CreateRectRgn(0, 0, -1, -1);
            let _ = DwmEnableBlurBehindWindow(
                hwnd,
                &DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                    fEnable: BOOL(1),
                    hRgnBlur: nothing,
                    fTransitionOnMaximized: BOOL(0),
                },
            );
            let _ = DeleteObject(HGDIOBJ(nothing.0));
        }
        true
    }

    fn show(
        &mut self,
        dock: HWND,
        target: &Target<'_>,
        windows: Vec<AppWindow>,
        layout: Layout,
        page: usize,
    ) -> bool {
        if !self.ensure_window(dock) {
            return false;
        }
        // Only a newly opened preview fades in; changing pages does not.
        let opening = !self.is_open();
        if opening {
            self.hide();
        }
        self.thumbnails.clear();
        self.state.hovered.set(None);
        self.state.pressed.set(None);
        let page = page.min(layout.pages - 1);
        let start = page * layout.per_page;
        let count = (windows.len() - start).min(layout.per_page);
        let popup = layout.popup;
        // Size the real, non-layered destination before registering its live images.
        if unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                popup.left,
                popup.top,
                width(popup),
                height(popup),
                SWP_NOACTIVATE,
            )
        }
        .is_err()
        {
            self.hide();
            return false;
        }
        let mut available = Vec::with_capacity(count);
        for (i, window) in windows[start..start + count].iter().enumerate() {
            let image = layout.images[i];
            let parts = if window.current_desktop && super::shell::window_matches(window) {
                Thumbnail::window(
                    self.hwnd,
                    window.hwnd,
                    image,
                    (PICTURE_RADIUS * layout.scale).round() as i32,
                    window
                        .minimized
                        .then(|| minimized_label(image, layout.scale)),
                    if window.minimized { 0.4 } else { 1.0 },
                )
            } else {
                Vec::new()
            };
            available.push(!parts.is_empty());
            self.thumbnails.extend(parts);
        }
        let artwork = target.artwork.map(|art| {
            let size = |r: RECT| {
                let edge = width(r).max(1) as u32;
                imageops::resize(&**art, edge, edge, imageops::FilterType::Triangle)
            };
            let small = (18.0 * layout.scale).round() as i32;
            (size(layout.app_icon), size(rect(0, 0, small, small)))
        });
        *self.state.content.borrow_mut() = Some(Content {
            layout,
            windows,
            available,
            page,
            light: self.style.light,
            name: target.name.to_owned(),
            artwork,
        });
        self.group = Some(target.key.to_owned());
        self.pending = None;
        self.last_inside = Instant::now();
        *self.state.drawing.borrow_mut() = None;
        let fade = opening && self.style.animate;
        if fade {
            self.fade_started = Some(Instant::now());
        }
        self.state.opacity.set(if fade { 0.0 } else { 1.0 });
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.set_opacity(self.state.opacity.get());
        true
    }

    /// Returns true only while a hover delay or an open popup needs polling.
    pub fn update(
        &mut self,
        dock: HWND,
        targets: &[Target<'_>],
        bounds: RECT,
        scale: f32,
        style: Style,
        hover_delay_ms: u32,
    ) -> bool {
        self.style = style;
        let active = self.follow_pointer(dock, targets, bounds, scale, hover_delay_ms);
        if self.is_open() && !self.fading() {
            self.place_glass();
        }
        self.step_fade();
        active || self.fading()
    }

    fn follow_pointer(
        &mut self,
        dock: HWND,
        targets: &[Target<'_>],
        bounds: RECT,
        scale: f32,
        hover_delay_ms: u32,
    ) -> bool {
        let light = self.style.light;
        let now = Instant::now();
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            self.dismiss();
            return false;
        }
        let under_cursor = unsafe { WindowFromPoint(cursor) };
        let hovered = if under_cursor == dock {
            targets.iter().find(|target| contains(target.icon, cursor))
        } else {
            None
        };
        let hovered_key = hovered.map(|target| target.key);
        if self.blocked.as_deref() != hovered_key {
            self.blocked = None;
        }
        let event = self.state.event.take();
        if matches!(event, Some(Hit::Window(_))) {
            self.dismiss();
            return false;
        }
        if let Some(key) = self.requested.take() {
            if let Some(target) = targets.iter().find(|t| t.key == key.as_str()) {
                if self.group.as_deref() == Some(target.key) {
                    self.last_inside = now;
                    return true;
                }
                self.hide();
                let opened = Layout::for_edge(
                    bounds,
                    target.anchor,
                    target.windows.len(),
                    scale,
                    target.edge,
                )
                .is_some_and(|layout| self.show(dock, target, target.windows.to_vec(), layout, 0));
                if !opened {
                    // Even if native preview creation fails, grouped click is a
                    // window picker, not the old arbitrary cycling behavior.
                    let entries: Vec<_> = target
                        .windows
                        .iter()
                        .map(|w| (w.title.clone(), w.clone()))
                        .collect();
                    if let Some(window) = super::menu::popup(dock, &entries) {
                        super::shell::activate_window(&window);
                    }
                    self.blocked = Some(key);
                }
                return opened;
            }
        }

        if self.is_open() && !unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            self.dismiss();
            return false;
        }
        if let Some(key) = self.group.clone() {
            let current = targets.iter().find(|t| t.key == key.as_str());
            let over_popup = under_cursor == self.hwnd;
            if let Some(target) = current {
                if over_popup || hovered_key == Some(key.as_str()) {
                    self.last_inside = now;
                    if !over_popup && self.state.hovered.take().is_some() {
                        redraw(self.hwnd, &self.state);
                    }
                    let (mut windows, mut layout, mut page, previous_light, reflow) = {
                        let c = self.state.content.borrow();
                        let c = c.as_ref().expect("open preview has content");
                        let reflow = c.needs_reflow(bounds, target.windows.len(), scale);
                        let navigation = matches!(event, Some(Hit::Previous | Hit::Next));
                        // DWM provides live imagery itself. The unchanged case
                        // needs no window/title or card copies and no thumbnail
                        // re-registration; only the pointer grace timer runs.
                        if !reflow
                            && !navigation
                            && c.light == light
                            && c.matches_windows(target.windows)
                        {
                            return true;
                        }
                        (c.windows.clone(), c.layout.clone(), c.page, c.light, reflow)
                    };
                    // Keep the cards in the same order when z-order changes.
                    windows.retain(|w| target.windows.iter().any(|new| new.hwnd == w.hwnd));
                    for w in &mut windows {
                        if let Some(new) = target.windows.iter().find(|new| new.hwnd == w.hwnd) {
                            *w = new.clone();
                        }
                    }
                    for w in target.windows {
                        if !windows.iter().any(|existing| existing.hwnd == w.hwnd) {
                            windows.push(w.clone());
                        }
                    }
                    let (changed, same_handles) = {
                        let content = self.state.content.borrow();
                        let c = content.as_ref().expect("open preview has content");
                        (
                            c.windows != windows,
                            c.windows.len() == windows.len()
                                && c.windows
                                    .iter()
                                    .zip(&windows)
                                    .all(|(old, new)| old.same_native_window(new)),
                        )
                    };
                    if reflow {
                        let Some(next) = Layout::for_edge(
                            bounds,
                            target.anchor,
                            windows.len(),
                            scale,
                            target.edge,
                        ) else {
                            self.hide();
                            return false;
                        };
                        layout = next;
                        page = page.min(layout.pages - 1);
                    }
                    let next_page = match event {
                        Some(Hit::Previous) => page.saturating_sub(1),
                        Some(Hit::Next) => (page + 1).min(layout.pages - 1),
                        _ => page,
                    };
                    if reflow || !same_handles || page != next_page {
                        if !self.show(dock, target, windows, layout, next_page) {
                            self.hide();
                            return false;
                        }
                    } else if changed || light != previous_light {
                        // Title/focus changes do not require re-registering live DWM sources.
                        self.state.pressed.set(None);
                        if let Some(c) = self.state.content.borrow_mut().as_mut() {
                            c.windows = windows;
                            c.light = light;
                        }
                        redraw(self.hwnd, &self.state);
                    }
                    return true;
                }
                // A short grace period bridges the gap from the icon to the popup.
                if hovered.is_none() && now.duration_since(self.last_inside) < LEAVE_DELAY {
                    if self.state.hovered.take().is_some() {
                        redraw(self.hwnd, &self.state);
                    }
                    return true;
                }
            }
            self.close();
        }

        let Some(target) = hovered else {
            self.pending = None;
            return false;
        };
        if self.blocked.as_deref() == Some(target.key) {
            return false;
        }
        if self
            .pending
            .as_ref()
            .is_none_or(|(key, _)| key.as_str() != target.key)
        {
            self.pending = Some((target.key.to_owned(), now));
        }
        if self.pending.as_ref().is_some_and(|(_, started)| {
            now.duration_since(*started) >= Duration::from_millis(u64::from(hover_delay_ms))
        }) {
            let opened = Layout::for_edge(
                bounds,
                target.anchor,
                target.windows.len(),
                scale,
                target.edge,
            )
            .is_some_and(|layout| self.show(dock, target, target.windows.to_vec(), layout, 0));
            if !opened {
                self.pending = None;
                self.blocked = Some(target.key.to_owned());
            }
            return opened;
        }
        true
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.hide();
        if !self.hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_windows_fit_side_by_side_and_flip_at_top() {
        for scale in [1., 1.25, 1.5, 2.] {
            let screen = rect(-2560, 0, 0, 1440);
            for anchor in [rect(-1400, 1350, -1300, 1420), rect(-1400, 8, -1300, 78)] {
                let l = Layout::new(screen, anchor, 2, scale).unwrap();
                assert_eq!(l.per_page, 2);
                assert_eq!(l.pages, 1);
                assert!(l.cards[0].right < l.cards[1].left);
                assert!(l.popup.bottom <= anchor.top || l.popup.top >= anchor.bottom);
                assert!(l.popup.left >= screen.left && l.popup.right <= screen.right);
            }
        }
    }

    #[test]
    fn vertical_dock_previews_open_inward() {
        use crate::settings::DockEdge;
        let screen = rect(-1920, 0, 0, 1080);
        for (edge, anchor) in [
            (DockEdge::Left, rect(-1914, 500, -1830, 580)),
            (DockEdge::Right, rect(-90, 500, -6, 580)),
        ] {
            let l = Layout::for_edge(screen, anchor, 6, 1.25, edge).unwrap();
            assert!(l.popup.left >= screen.left && l.popup.right <= screen.right);
            assert!(l.popup.top >= screen.top && l.popup.bottom <= screen.bottom);
            assert!(l.popup.left > anchor.right || l.popup.right < anchor.left);
        }
    }

    #[test]
    fn many_windows_are_paginated_with_distinct_click_targets() {
        let layout = Layout::new(rect(0, 0, 800, 600), rect(400, 520, 470, 580), 11, 1.).unwrap();
        assert!(layout.pages > 1);
        assert!(layout.per_page * layout.pages >= 11);
        let windows = (1..=11)
            .map(|n| AppWindow {
                hwnd: n,
                owner_pid: 1,
                owner_thread: 1,
                monitor_handle: 0,
                current_desktop: true,
                title: format!("Window {n}"),
                exe: "test.exe".into(),
                app_id: None,
                minimized: false,
            })
            .collect();
        let c = Content {
            layout,
            windows,
            available: vec![],
            page: 1,
            light: false,
            name: String::new(),
            artwork: None,
        };
        for (card, w) in c.layout.cards.iter().zip(c.visible()) {
            assert_eq!(
                c.hit(POINT {
                    x: card.left + 1,
                    y: card.top + 1
                }),
                Some(Hit::Window(w.hwnd))
            );
        }
        let prev = c.layout.previous;
        assert_eq!(
            c.hit(POINT {
                x: prev.left + 1,
                y: prev.top + 1
            }),
            Some(Hit::Previous)
        );
    }

    #[test]
    fn stable_preview_does_not_need_to_reflow_or_reorder() {
        let bounds = rect(0, 0, 1920, 1080);
        let layout = Layout::new(bounds, rect(900, 1000, 960, 1074), 2, 1.0).unwrap();
        let windows: Vec<_> = [100, 200]
            .into_iter()
            .map(|hwnd| AppWindow {
                hwnd,
                owner_pid: 1,
                owner_thread: 1,
                monitor_handle: 0,
                current_desktop: true,
                title: format!("Window {hwnd}"),
                exe: "test.exe".into(),
                app_id: None,
                minimized: false,
            })
            .collect();
        let c = Content {
            layout,
            windows: windows.clone(),
            available: vec![true, true],
            page: 0,
            light: false,
            name: String::new(),
            artwork: None,
        };
        assert!(c.matches_windows(&windows));
        let mut reordered = windows.clone();
        reordered.reverse();
        assert!(c.matches_windows(&reordered));
        reordered[0].title.push('!');
        assert!(!c.matches_windows(&reordered));
        assert!(!c.needs_reflow(bounds, 2, 1.0));
        assert!(c.needs_reflow(bounds, 3, 1.0));
        assert!(c.needs_reflow(bounds, 2, 1.25));
        assert!(c.needs_reflow(rect(0, 0, 1280, 720), 2, 1.0));
    }

    #[test]
    fn left_and_right_cards_activate_their_own_windows() {
        let layout =
            Layout::new(rect(0, 0, 1920, 1080), rect(900, 1000, 960, 1074), 2, 1.).unwrap();
        let windows = [100, 200]
            .into_iter()
            .map(|hwnd| AppWindow {
                hwnd,
                owner_pid: 1,
                owner_thread: 1,
                monitor_handle: 0,
                current_desktop: true,
                title: format!("Window {hwnd}"),
                exe: "test.exe".into(),
                app_id: None,
                minimized: hwnd == 200,
            })
            .collect();
        let c = Content {
            layout,
            windows,
            available: vec![true, false],
            page: 0,
            light: true,
            name: String::new(),
            artwork: None,
        };
        for (i, expected) in [100, 200].into_iter().enumerate() {
            let image = c.layout.images[i];
            assert_eq!(
                c.hit(POINT {
                    x: image.left + 2,
                    y: image.top + 2
                }),
                Some(Hit::Window(expected)),
            );
            let title = c.layout.titles[i];
            assert_eq!(
                c.hit(POINT {
                    x: title.left + 1,
                    y: title.top + 1
                }),
                Some(Hit::Window(expected)),
            );
        }
    }

    #[test]
    fn close_buttons_target_only_their_own_window_at_every_scale_and_page() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let layout =
                Layout::new(rect(0, 0, 1920, 1080), rect(900, 960, 970, 1040), 12, scale).unwrap();
            let windows = (1..=12)
                .map(|hwnd| AppWindow {
                    hwnd,
                    owner_pid: 1,
                    owner_thread: 1,
                    monitor_handle: 0,
                    current_desktop: true,
                    title: format!("Window {hwnd}"),
                    exe: "test.exe".into(),
                    app_id: None,
                    minimized: hwnd % 2 == 0,
                })
                .collect::<Vec<_>>();
            for page in 0..layout.pages {
                let content = Content {
                    layout: layout.clone(),
                    windows: windows.clone(),
                    available: vec![],
                    page,
                    light: page % 2 == 0,
                    name: String::new(),
                    artwork: None,
                };
                for (i, window) in content.visible().iter().enumerate() {
                    let close = layout.close_buttons[i];
                    let title = layout.titles[i];
                    let image = layout.images[i];
                    let card = layout.cards[i];
                    let center = |r: RECT| POINT {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    };
                    assert!(close.left >= title.right);
                    assert!(close.bottom <= image.top);
                    assert!(close.right <= card.right);
                    assert_eq!(content.hit(center(close)), Some(Hit::Close(window.hwnd)));
                    assert_eq!(
                        content.hit(center(content.layout.minimize_buttons[i])),
                        Some(Hit::Minimize(window.hwnd))
                    );
                    assert_eq!(content.hit(center(title)), Some(Hit::Window(window.hwnd)));
                    assert_eq!(content.hit(center(image)), Some(Hit::Window(window.hwnd)));
                }
            }
        }
    }

    #[test]
    fn thumbnail_fits_without_stretching() {
        let image = rect(10, 20, 210, 220);
        let result = fit(image, SIZE { cx: 1600, cy: 900 });
        assert_eq!(width(result), 200);
        assert_eq!(height(result), 113);
        assert!(result.top > image.top && result.bottom < image.bottom);
    }

    #[test]
    fn close_all_is_offered_only_for_several_windows() {
        let at = |count| {
            Layout::new(
                rect(0, 0, 1920, 1080),
                rect(900, 960, 970, 1040),
                count,
                1.25,
            )
            .unwrap()
        };
        assert!(at(1).close_all.is_none());
        for count in [2, 12, 40] {
            let l = at(count);
            let all = l.close_all.unwrap();
            assert!(all.bottom <= l.cards[0].top && all.left > l.app_name.right);
            assert!(l.pages == 1 || l.previous.right < l.page_label.left);
            assert!(l.pages == 1 || l.next.right <= width(l.local));
        }
    }

    #[test]
    fn picture_pieces_cover_everything_but_corners_and_label_once() {
        let area = rect(10, 20, 250, 155);
        let hole = rect(80, 70, 180, 96);
        let parts = pieces(area, 8, Some(hole));
        let count = |x, y| {
            parts
                .iter()
                .filter(|p| contains(**p, POINT { x, y }))
                .count()
        };
        assert_eq!(count(10, 20), 0);
        assert_eq!(count(249, 154), 0);
        for y in 28..147 {
            for x in 10..250 {
                assert_eq!(count(x, y), usize::from(!contains(hole, POINT { x, y })));
            }
        }
        assert_eq!(pieces(area, 0, None), vec![area]);
    }
}
